use std::collections::BTreeSet;

use super::canonicalization::canonicalize_capability_proposal;
use super::constants::{
    CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID, DEFAULT_ANALYSIS_SOURCE_LIMIT,
    LOCAL_AI_DOCUMENTATION_CONFIDENCE, LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD, MAX_METADATA_CHARS,
    MAX_SOURCE_CHARS,
};
use super::document_text::{
    bounded_documentation_text, bounded_evidence_text, bounded_metadata_summary,
    source_content_hash,
};
use super::embeddings::ensure_capability_embeddings;
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityAnalysisControl, CapabilityAnalysisSummary, CapabilityExtractionRequest,
    CapabilityProposal,
};
use super::types::{CapabilityEmbeddingProvider, CapabilityExtractionProvider};
use super::util::stable_record_id;
use crate::database::models::{
    CapabilityEvidenceRecord, DocumentationAnalysisRecord, DocumentationSourceRecord,
    PersistedDetectedApplicationRecord,
};
use crate::database::Repository;
use crate::local_ai::{self, LocalModelProviderError};

#[cfg(test)]
pub fn analyze_dynamic_capabilities_for_platform<E, M>(
    repository: &Repository,
    platform: &str,
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
) -> CapabilityDiscoveryResult<CapabilityAnalysisSummary>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let applications = repository.list_persisted_detected_applications_for_platform(platform)?;

    analyze_dynamic_capabilities_for_applications(
        repository,
        applications,
        extractor,
        embedder,
        max_sources,
        CapabilityAnalysisControl::default(),
    )
}

pub(crate) fn analyze_dynamic_capabilities_for_platform_with_control<E, M>(
    repository: &Repository,
    platform: &str,
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
    control: CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<CapabilityAnalysisSummary>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let applications = repository.list_persisted_detected_applications_for_platform(platform)?;

    analyze_dynamic_capabilities_for_applications(
        repository,
        applications,
        extractor,
        embedder,
        max_sources,
        control,
    )
}

#[cfg(test)]
pub fn analyze_dynamic_capabilities_for_detected_applications<E, M>(
    repository: &Repository,
    platform: &str,
    detected_application_ids: &[String],
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
) -> CapabilityDiscoveryResult<CapabilityAnalysisSummary>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let requested_ids = detected_application_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let applications = repository
        .list_persisted_detected_applications_for_platform(platform)?
        .into_iter()
        .filter(|application| requested_ids.contains(application.detected_application.id.as_str()))
        .collect::<Vec<_>>();

    analyze_dynamic_capabilities_for_applications(
        repository,
        applications,
        extractor,
        embedder,
        max_sources,
        CapabilityAnalysisControl::default(),
    )
}

pub(crate) fn analyze_dynamic_capabilities_for_detected_applications_with_control<E, M>(
    repository: &Repository,
    platform: &str,
    detected_application_ids: &[String],
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
    control: CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<CapabilityAnalysisSummary>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let requested_ids = detected_application_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let applications = repository
        .list_persisted_detected_applications_for_platform(platform)?
        .into_iter()
        .filter(|application| requested_ids.contains(application.detected_application.id.as_str()))
        .collect::<Vec<_>>();

    analyze_dynamic_capabilities_for_applications(
        repository,
        applications,
        extractor,
        embedder,
        max_sources,
        control,
    )
}

fn analyze_dynamic_capabilities_for_applications<E, M>(
    repository: &Repository,
    applications: Vec<PersistedDetectedApplicationRecord>,
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
    control: CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<CapabilityAnalysisSummary>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let batch_size = max_sources.unwrap_or(DEFAULT_ANALYSIS_SOURCE_LIMIT);
    let mut summary = CapabilityAnalysisSummary {
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        ..CapabilityAnalysisSummary::default()
    };

    if batch_size == 0 {
        control.report_progress(&summary);
        return Ok(summary);
    }

    let pending_sources = pending_analysis_sources(repository, applications, &mut summary)?;
    control.report_progress(&summary);

    for batch in pending_sources.chunks(batch_size) {
        if control.should_cancel() {
            summary.cancelled = true;
            control.report_progress(&summary);
            break;
        }

        if batch.is_empty() {
            continue;
        }

        summary.analysis_batches += 1;
        summary.max_batch_sources = summary.max_batch_sources.max(batch.len());

        if analyze_pending_source_batch(
            repository,
            batch,
            extractor,
            embedder,
            &mut summary,
            &control,
        )? {
            break;
        }

        if control.should_cancel() {
            summary.cancelled = true;
            control.report_progress(&summary);
            break;
        }
    }

    Ok(summary)
}

struct PendingAnalysisSource {
    application: PersistedDetectedApplicationRecord,
    source: DocumentationSourceRecord,
    bounded_text: String,
    metadata_summary: String,
    content_hash: String,
}

fn pending_analysis_sources(
    repository: &Repository,
    applications: Vec<PersistedDetectedApplicationRecord>,
    summary: &mut CapabilityAnalysisSummary,
) -> CapabilityDiscoveryResult<Vec<PendingAnalysisSource>> {
    let mut pending = Vec::new();

    for application in applications {
        let sources =
            repository.list_documentation_sources(&application.detected_application.id)?;
        let metadata_summary = bounded_metadata_summary(
            repository,
            &application.detected_application.id,
            MAX_METADATA_CHARS,
        )?;

        for source in sources {
            summary.sources_considered += 1;
            let bounded_text = bounded_documentation_text(&source, MAX_SOURCE_CHARS);
            let content_hash = source_content_hash(&source, &bounded_text, &metadata_summary);

            if documentation_analysis_is_fresh(repository, &source, &content_hash)? {
                summary.sources_skipped += 1;
                continue;
            }

            pending.push(PendingAnalysisSource {
                application: application.clone(),
                source,
                bounded_text,
                metadata_summary: metadata_summary.clone(),
                content_hash,
            });
        }
    }

    Ok(pending)
}

fn analyze_pending_source_batch<E, M>(
    repository: &Repository,
    batch: &[PendingAnalysisSource],
    extractor: &E,
    embedder: &M,
    summary: &mut CapabilityAnalysisSummary,
    control: &CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<bool>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    for pending_source in batch {
        if control.should_cancel() {
            summary.cancelled = true;
            control.report_progress(summary);
            return Ok(true);
        }

        if analyze_pending_source(
            repository,
            pending_source,
            extractor,
            embedder,
            summary,
            control,
        )? {
            return Ok(true);
        }
    }

    Ok(false)
}

fn analyze_pending_source<E, M>(
    repository: &Repository,
    pending_source: &PendingAnalysisSource,
    extractor: &E,
    embedder: &M,
    summary: &mut CapabilityAnalysisSummary,
    control: &CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<bool>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let request = CapabilityExtractionRequest {
        detected_application: pending_source.application.detected_application.clone(),
        documentation_source: pending_source.source.clone(),
        bounded_text: pending_source.bounded_text.clone(),
        metadata_summary: pending_source.metadata_summary.clone(),
    };

    if control.should_cancel() {
        summary.cancelled = true;
        control.report_progress(summary);
        return Ok(true);
    }

    match local_ai::with_local_ai_cancellation_check(control.cancellation_check(), || {
        extractor.extract_capabilities(request)
    }) {
        Ok(response) => {
            if control.should_cancel() {
                summary.cancelled = true;
                control.report_progress(summary);
                return Ok(true);
            }

            let proposal_count = response.proposals.len();
            summary.proposals += proposal_count;
            let mut evidence_for_source = 0;

            for proposal in &response.proposals {
                if control.should_cancel() {
                    summary.cancelled = true;
                    control.report_progress(summary);
                    return Ok(true);
                }

                let accepted = match local_ai::with_local_ai_cancellation_check(
                    control.cancellation_check(),
                    || {
                        accept_capability_proposal(
                            repository,
                            &pending_source.application,
                            &pending_source.source,
                            proposal,
                            embedder,
                        )
                    },
                ) {
                    Ok(accepted) => accepted,
                    Err(CapabilityDiscoveryError::Provider(
                        LocalModelProviderError::Cancelled { .. },
                    )) => {
                        summary.cancelled = true;
                        control.report_progress(summary);
                        return Ok(true);
                    }
                    Err(error) => return Err(error),
                };
                evidence_for_source += 1;
                summary.evidence_records += 1;

                if accepted.created {
                    summary.capabilities_created += 1;
                } else {
                    summary.capabilities_reused += 1;
                }

                if accepted.embedding_written {
                    summary.embeddings_written += 1;
                }

                if control.should_cancel() {
                    summary.cancelled = true;
                    control.report_progress(summary);
                    return Ok(true);
                }
            }

            summary.sources_analyzed += 1;
            persist_analysis_state(
                repository,
                &pending_source.source,
                &pending_source.content_hash,
                AnalysisStateUpdate {
                    status: "succeeded",
                    error: None,
                    proposal_count: proposal_count as i64,
                    evidence_count: evidence_for_source,
                },
            )?;

            if control.should_cancel() {
                summary.cancelled = true;
            }
            control.report_progress(summary);

            if summary.cancelled {
                return Ok(true);
            }

            Ok(false)
        }
        Err(CapabilityDiscoveryError::Provider(LocalModelProviderError::Cancelled { .. })) => {
            summary.cancelled = true;
            control.report_progress(summary);

            Ok(true)
        }
        Err(error) => {
            summary.sources_failed += 1;
            summary
                .errors
                .push(format!("{}: {error}", pending_source.source.id));
            persist_analysis_state(
                repository,
                &pending_source.source,
                &pending_source.content_hash,
                AnalysisStateUpdate {
                    status: "failed",
                    error: Some(error.to_string()),
                    proposal_count: 0,
                    evidence_count: 0,
                },
            )?;

            control.report_progress(summary);

            Ok(source_error_stops_current_drain(&error))
        }
    }
}

fn source_error_stops_current_drain(error: &super::error::CapabilityDiscoveryError) -> bool {
    matches!(
        error,
        super::error::CapabilityDiscoveryError::Provider(
            crate::local_ai::LocalModelProviderError::Unavailable { .. }
                | crate::local_ai::LocalModelProviderError::UnsupportedModel { .. }
                | crate::local_ai::LocalModelProviderError::ModelMissing { .. }
        ) | super::error::CapabilityDiscoveryError::EmbeddingUnavailable { .. }
    )
}

struct AcceptedCapability {
    created: bool,
    embedding_written: bool,
}

fn accept_capability_proposal<M>(
    repository: &Repository,
    application: &PersistedDetectedApplicationRecord,
    source: &DocumentationSourceRecord,
    proposal: &CapabilityProposal,
    embedder: &M,
) -> CapabilityDiscoveryResult<AcceptedCapability>
where
    M: CapabilityEmbeddingProvider,
{
    let resolution = canonicalize_capability_proposal(repository, proposal, embedder)?;
    let collected_at = repository.current_timestamp()?;

    repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
        id: stable_record_id(
            "capability-evidence",
            &[
                &application.detected_application.id,
                &resolution.capability.id,
                &source.source_type,
                &source.source_reference,
                LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD,
            ],
        ),
        detected_application_id: application.detected_application.id.clone(),
        capability_id: resolution.capability.id.clone(),
        source_type: source.source_type.clone(),
        source_reference: source.source_reference.clone(),
        evidence_text: bounded_evidence_text(proposal),
        confidence: LOCAL_AI_DOCUMENTATION_CONFIDENCE,
        inference_method: LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD.to_string(),
        collected_at,
    })?;

    let embedding_summary =
        ensure_capability_embeddings(repository, &[resolution.capability], embedder)?;

    Ok(AcceptedCapability {
        created: resolution.created,
        embedding_written: embedding_summary.embeddings_written > 0,
    })
}

fn documentation_analysis_is_fresh(
    repository: &Repository,
    source: &DocumentationSourceRecord,
    content_hash: &str,
) -> CapabilityDiscoveryResult<bool> {
    let Some(state) = repository.get_documentation_analysis_state(&source.id)? else {
        return Ok(false);
    };

    Ok(state.status == "succeeded"
        && state.source_content_hash == content_hash
        && state.extraction_model == CAPABILITY_EXTRACTION_MODEL_ID
        && state.embedding_model == CAPABILITY_EMBEDDING_MODEL_ID)
}

struct AnalysisStateUpdate {
    status: &'static str,
    error: Option<String>,
    proposal_count: i64,
    evidence_count: i64,
}

fn persist_analysis_state(
    repository: &Repository,
    source: &DocumentationSourceRecord,
    content_hash: &str,
    update: AnalysisStateUpdate,
) -> CapabilityDiscoveryResult<()> {
    let analyzed_at = repository.current_timestamp()?;

    repository.upsert_documentation_analysis_state(&DocumentationAnalysisRecord {
        documentation_source_id: source.id.clone(),
        detected_application_id: source.detected_application_id.clone(),
        source_content_hash: content_hash.to_string(),
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        status: update.status.to_string(),
        error: update.error,
        analyzed_at,
        proposal_count: update.proposal_count,
        evidence_count: update.evidence_count,
    })?;

    Ok(())
}
