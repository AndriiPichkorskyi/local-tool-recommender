// File overview: Runs bounded Local AI documentation analysis and persists validated capability evidence.

use std::collections::BTreeSet;

use super::canonicalization::canonicalize_capability_proposal;
use super::constants::{
    CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID, DEFAULT_ANALYSIS_SOURCE_LIMIT,
    LOCAL_AI_DOCUMENTATION_CONFIDENCE, LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD, MAX_METADATA_CHARS,
};
use super::document_text::{bounded_evidence_text, bounded_metadata_summary};
use super::embeddings::ensure_capability_embeddings;
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityAnalysisControl, CapabilityAnalysisSummary, CapabilityExtractionRequest,
    CapabilityProposal,
};
use super::types::{CapabilityEmbeddingProvider, CapabilityExtractionProvider};
use super::util::{normalize_text, stable_record_id, token_set};
use crate::database::models::{
    CapabilityEvidenceRecord, DocumentChunkRecord, DocumentationAnalysisRecord,
    DocumentationSourceRecord, PersistedDetectedApplicationRecord,
};
use crate::database::Repository;
use crate::document_knowledge;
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
    chunks: Vec<DocumentChunkRecord>,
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
            let index_result = document_knowledge::ensure_document_index_for_source(
                repository,
                &source,
                Some(&application.detected_application),
            )?;
            summary.document_chunks_indexed += index_result.summary.chunks_total;
            summary.document_chunks_reused += index_result.summary.chunks_reused;
            summary.document_chunks_removed += index_result.summary.chunks_removed;

            let content_hash = document_knowledge::source_analysis_content_hash(
                &source,
                &index_result.chunks,
                &metadata_summary,
            );

            if documentation_analysis_is_fresh(repository, &source, &content_hash)? {
                summary.sources_skipped += 1;
                continue;
            }

            if index_result.chunks.is_empty() {
                summary.sources_without_readable_text += 1;
                repository.delete_local_ai_document_chunk_evidence_for_source(
                    &source.id,
                    LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD,
                )?;
                repository.delete_discovered_capabilities_without_evidence()?;
                persist_analysis_state(
                    repository,
                    &source,
                    &content_hash,
                    AnalysisStateUpdate {
                        status: "skipped",
                        error: None,
                        proposal_count: 0,
                        evidence_count: 0,
                    },
                )?;
                continue;
            }

            pending.push(PendingAnalysisSource {
                application: application.clone(),
                source,
                chunks: index_result.chunks,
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
    if control.should_cancel() {
        summary.cancelled = true;
        control.report_progress(summary);
        return Ok(true);
    }

    match analyze_pending_source_chunks(
        repository,
        pending_source,
        extractor,
        embedder,
        summary,
        control,
    ) {
        Ok(Some(completed)) => {
            if control.should_cancel() {
                summary.cancelled = true;
                control.report_progress(summary);
                return Ok(true);
            }

            repository.delete_local_ai_document_chunk_evidence_for_source(
                &pending_source.source.id,
                LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD,
            )?;
            for evidence in completed.evidence {
                repository.upsert_capability_evidence(&evidence)?;
            }
            repository.delete_discovered_capabilities_without_evidence()?;

            summary.sources_analyzed += 1;
            persist_analysis_state(
                repository,
                &pending_source.source,
                &pending_source.content_hash,
                AnalysisStateUpdate {
                    status: "succeeded",
                    error: None,
                    proposal_count: completed.proposal_count as i64,
                    evidence_count: completed.evidence_count as i64,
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
        Ok(None) => Ok(true),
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

struct CompletedSourceAnalysis {
    proposal_count: usize,
    evidence_count: usize,
    evidence: Vec<CapabilityEvidenceRecord>,
}

fn analyze_pending_source_chunks<E, M>(
    repository: &Repository,
    pending_source: &PendingAnalysisSource,
    extractor: &E,
    embedder: &M,
    summary: &mut CapabilityAnalysisSummary,
    control: &CapabilityAnalysisControl,
) -> CapabilityDiscoveryResult<Option<CompletedSourceAnalysis>>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let embedding_summary =
        local_ai::with_local_ai_cancellation_check(control.cancellation_check(), || {
            document_knowledge::ensure_document_chunk_embeddings(
                repository,
                &pending_source.chunks,
                embedder,
            )
        })?;
    summary.document_chunks_embedded += embedding_summary.embeddings_written;
    summary.document_chunk_embeddings_reused += embedding_summary.cached_embeddings;

    let mut proposal_count = 0;
    let mut evidence = Vec::new();

    for chunk in &pending_source.chunks {
        if control.should_cancel() {
            summary.cancelled = true;
            control.report_progress(summary);
            return Ok(None);
        }

        summary.document_chunks_analyzed += 1;
        let request = CapabilityExtractionRequest {
            detected_application: pending_source.application.detected_application.clone(),
            documentation_source: pending_source.source.clone(),
            document_chunk: chunk.clone(),
            metadata_summary: pending_source.metadata_summary.clone(),
        };
        let response =
            local_ai::with_local_ai_cancellation_check(control.cancellation_check(), || {
                extractor.extract_capabilities(request)
            })?;

        if control.should_cancel() {
            summary.cancelled = true;
            control.report_progress(summary);
            return Ok(None);
        }

        proposal_count += response.proposals.len();
        summary.proposals += response.proposals.len();

        for proposal in response.proposals {
            let mut proposal = proposal;
            proposal.source_id = chunk.id.clone();

            if !capability_proposal_has_substantive_support(&proposal, chunk) {
                continue;
            }

            if control.should_cancel() {
                summary.cancelled = true;
                control.report_progress(summary);
                return Ok(None);
            }

            let accepted =
                local_ai::with_local_ai_cancellation_check(control.cancellation_check(), || {
                    accept_capability_proposal(
                        repository,
                        &pending_source.application,
                        &pending_source.source,
                        chunk,
                        &proposal,
                        embedder,
                    )
                })?;
            summary.evidence_records += 1;

            if accepted.created {
                summary.capabilities_created += 1;
            } else {
                summary.capabilities_reused += 1;
            }

            if accepted.embedding_written {
                summary.embeddings_written += 1;
            }

            evidence.push(accepted.evidence);
        }
    }

    Ok(Some(CompletedSourceAnalysis {
        proposal_count,
        evidence_count: evidence.len(),
        evidence,
    }))
}

fn capability_proposal_has_substantive_support(
    proposal: &CapabilityProposal,
    chunk: &DocumentChunkRecord,
) -> bool {
    let name = normalize_text(&proposal.name);
    let description = normalize_text(&proposal.description);
    let evidence = normalize_text(&proposal.evidence_summary);
    let chunk_text = normalize_text(&chunk.text);

    if name.is_empty() || description.is_empty() || evidence.is_empty() {
        return false;
    }

    let proposal_tokens = token_set(&format!("{name} {description}"));
    let evidence_tokens = token_set(&format!("{evidence} {chunk_text}"));

    if proposal_tokens.is_empty() || evidence_tokens.len() < 4 {
        return false;
    }

    let weak_label = name == description && proposal_tokens.len() <= 2;
    let boilerplate_context = looks_like_documentation_chrome(&chunk_text);

    if weak_label && (boilerplate_context || evidence_tokens.len() < 8) {
        return false;
    }

    if boilerplate_context && !has_user_task_context(&chunk_text) {
        return false;
    }

    proposal_tokens
        .iter()
        .any(|token| evidence_tokens.contains(token))
        && (has_user_task_context(&chunk_text) || !weak_label)
}

fn looks_like_documentation_chrome(text: &str) -> bool {
    let tokens = token_set(text);

    if tokens.is_empty() {
        return true;
    }

    let chrome_hits = [
        "breadcrumb",
        "contents",
        "copyright",
        "footer",
        "header",
        "index",
        "licence",
        "license",
        "navigation",
        "next",
        "previous",
        "release",
        "sidebar",
    ]
    .iter()
    .filter(|token| tokens.contains(**token))
    .count();

    chrome_hits >= 3 && tokens.len() <= 48
}

fn has_user_task_context(text: &str) -> bool {
    let tokens = token_set(text);

    if tokens.len() < 6 {
        return false;
    }

    [
        "access",
        "add",
        "backup",
        "change",
        "configure",
        "convert",
        "copy",
        "create",
        "delete",
        "edit",
        "enable",
        "export",
        "extract",
        "filter",
        "generate",
        "manage",
        "open",
        "record",
        "recognize",
        "restore",
        "save",
        "search",
        "select",
        "split",
        "створити",
        "змінити",
        "знайти",
        "керувати",
        "налаштувати",
        "обрати",
        "пошук",
        "розпізнати",
    ]
    .iter()
    .any(|token| tokens.contains(*token))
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
    evidence: CapabilityEvidenceRecord,
}

fn accept_capability_proposal<M>(
    repository: &Repository,
    application: &PersistedDetectedApplicationRecord,
    source: &DocumentationSourceRecord,
    chunk: &DocumentChunkRecord,
    proposal: &CapabilityProposal,
    embedder: &M,
) -> CapabilityDiscoveryResult<AcceptedCapability>
where
    M: CapabilityEmbeddingProvider,
{
    let resolution = canonicalize_capability_proposal(repository, proposal, embedder)?;
    let collected_at = repository.current_timestamp()?;
    let source_reference = document_knowledge::chunk_source_reference(source, chunk);
    let evidence = CapabilityEvidenceRecord {
        id: stable_record_id(
            "capability-evidence",
            &[
                &application.detected_application.id,
                &resolution.capability.id,
                "document_chunk",
                &source_reference,
                LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD,
            ],
        ),
        detected_application_id: application.detected_application.id.clone(),
        capability_id: resolution.capability.id.clone(),
        source_type: "document_chunk".to_string(),
        source_reference,
        evidence_text: bounded_evidence_text(proposal),
        confidence: LOCAL_AI_DOCUMENTATION_CONFIDENCE,
        inference_method: LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD.to_string(),
        collected_at,
    };

    let embedding_summary =
        ensure_capability_embeddings(repository, &[resolution.capability], embedder)?;

    Ok(AcceptedCapability {
        created: resolution.created,
        embedding_written: embedding_summary.embeddings_written > 0,
        evidence,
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

    Ok(matches!(state.status.as_str(), "succeeded" | "skipped")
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
