use std::cell::Cell;
use std::fs;

use crate::capability_discovery::{
    CapabilityEmbeddingBatch, CapabilityEmbeddingRequest, CapabilityExtractionRequest,
    CapabilityExtractionResponse, CapabilityProposal,
};
use crate::database::models::{
    ApplicationMetadataRecord, CapabilityRecord, DetectedApplicationRecord,
    DocumentationSourceRecord,
};
use crate::database::{DatabaseResult, Repository};
use crate::local_ai::LocalModelProviderError;

use super::*;

#[test]
fn local_ai_enrichment_status_transitions_from_scheduled_to_ready() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-status-ready";
    let repository = repository_with_documentation("status-ready-docs", platform)?;
    let scheduled = try_mark_local_ai_enrichment_scheduled(platform);

    assert!(scheduled.scheduled);
    assert_eq!(
        scheduled.diagnostic.enrichment_status,
        LocalAiEnrichmentStatus::Scheduled
    );
    assert_eq!(
        scheduled.diagnostic.completeness,
        DeviceKnowledgeCompleteness::Indexing
    );

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::successful(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("enrichment should succeed");
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_eq!(summary.sources_analyzed, 1);
    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Ready);
    assert_eq!(
        status
            .last_summary
            .as_ref()
            .map(|summary| summary.sources_analyzed),
        Some(1)
    );

    Ok(())
}

#[test]
fn explicit_platform_enrichment_treats_max_sources_as_batch_size() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-explicit-batch-size";
    let repository =
        repository_with_documentation_sources("explicit-batch-size-docs", platform, 9)?;
    let extractor = RecordingExtractor::successful();

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &extractor,
        &CountingEmbedder::default(),
        Some(8),
    )
    .expect("explicit enrichment should drain past one batch");

    assert_eq!(summary.sources_analyzed, 9);
    assert_eq!(summary.analysis_batches, 2);
    assert_eq!(summary.max_batch_sources, 8);
    assert_eq!(extractor.calls.get(), 9);

    Ok(())
}

#[test]
fn local_ai_enrichment_stays_running_until_bounded_drain_finishes() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-status-batch-drain";
    let repository = repository_with_documentation_sources("status-drain-docs", platform, 9)?;
    let extractor = StatusCheckingExtractor {
        repository: &repository,
        platform,
        calls: Cell::new(0),
        checked_running: Cell::new(false),
    };

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &extractor,
        &CountingEmbedder::default(),
        Some(8),
    )
    .expect("enrichment should drain all batches");
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_eq!(summary.sources_analyzed, 9);
    assert_eq!(summary.analysis_batches, 2);
    assert_eq!(summary.max_batch_sources, 8);
    assert_eq!(extractor.calls.get(), 9);
    assert!(extractor.checked_running.get());
    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Ready);

    Ok(())
}

#[test]
fn duplicate_enrichment_reports_running_status_without_starting_again() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-status-duplicate";
    let _guard = LocalAiEnrichmentRun::try_acquire(platform)
        .expect("guard acquisition should not fail")
        .expect("first acquisition should start");
    let repository = repository_with_documentation("status-duplicate-docs", platform)?;
    let extractor = RecordingExtractor::successful();

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &extractor,
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("duplicate enrichment should be a no-op summary");
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_eq!(summary.sources_considered, 0);
    assert_eq!(extractor.calls.get(), 0);
    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Indexing);

    Ok(())
}

#[test]
fn provider_unavailable_sets_degraded_status_without_deleting_valid_knowledge() -> DatabaseResult<()>
{
    let platform = "macos-device-knowledge-status-degraded";
    let repository = repository_with_documentation("status-degraded-docs", platform)?;

    run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::successful(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("first enrichment should persist evidence");
    let updated_source = DocumentationSourceRecord {
        id: "status-degraded-docs".to_string(),
        detected_application_id: "detected-device-knowledge-fixture".to_string(),
        source_type: "local_help".to_string(),
        source_reference: write_fixture_document(
            "status-degraded-docs",
            "Fixture App updated OCR documentation can recognize text in images.",
        )?,
        title: Some("Fixture App updated OCR documentation.".to_string()),
        collected_at: "2026-08-13 10:00:00".to_string(),
    };
    repository.upsert_documentation_source(&updated_source)?;
    // Chunking now happens as part of the device-analysis scan step rather
    // than inside LLM analysis; simulate the rescan picking up the change.
    crate::document_knowledge::ensure_document_index_for_source(
        &repository,
        &updated_source,
        None,
    )?;

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::timeout(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("provider failures should be summarized");
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_eq!(summary.sources_failed, 1);
    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Degraded);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn processing_failure_sets_failed_status_without_deleting_previous_evidence() -> DatabaseResult<()>
{
    let platform = "macos-device-knowledge-status-failed";
    let repository = repository_with_documentation("status-failed-docs", platform)?;

    run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::successful(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("first enrichment should persist evidence");
    let updated_source = DocumentationSourceRecord {
        id: "status-failed-docs".to_string(),
        detected_application_id: "detected-device-knowledge-fixture".to_string(),
        source_type: "local_help".to_string(),
        source_reference: write_fixture_document(
            "status-failed-docs",
            "Fixture App updated local image text help can recognize text in images.",
        )?,
        title: Some("Fixture App updated local image text help.".to_string()),
        collected_at: "2026-08-13 10:00:00".to_string(),
    };
    repository.upsert_documentation_source(&updated_source)?;
    // Chunking now happens as part of the device-analysis scan step rather
    // than inside LLM analysis; simulate the rescan picking up the change.
    crate::document_knowledge::ensure_document_index_for_source(
        &repository,
        &updated_source,
        None,
    )?;

    run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::invalid_response(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("source-level invalid responses should be summarized");
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Failed);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn provider_readiness_degrades_without_invalidating_persisted_knowledge() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-status-readiness";
    let repository = repository_with_documentation("status-readiness-docs", platform)?;

    run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::successful(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("enrichment should succeed");
    let status = device_knowledge_diagnostic(&repository, platform, &unavailable_readiness())?;

    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Degraded);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn transient_running_state_is_not_reconstructed_after_restart() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-status-restart";
    let repository = repository_with_documentation("status-restart-docs", platform)?;
    let _guard = LocalAiEnrichmentRun::try_acquire(platform)
        .expect("guard acquisition should not fail")
        .expect("first acquisition should start");

    clear_runtime_state(platform);
    let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert_ne!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
    assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);

    Ok(())
}

#[test]
fn local_ai_enrichment_persists_evidence_and_analysis_state() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-persist";
    let repository = repository_with_documentation("first-run-docs", platform)?;
    let extractor = RecordingExtractor::successful();
    let embedder = CountingEmbedder::default();

    let summary =
        run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
            .expect("local AI enrichment should complete");

    assert_eq!(summary.sources_analyzed, 1);
    assert_eq!(summary.evidence_records, 1);
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        1
    );
    assert_eq!(repository.count_capability_evidence()?, 1);
    assert!(repository.count_capabilities_by_origin("discovered")? <= 1);

    Ok(())
}

#[test]
fn local_ai_enrichment_reuses_existing_successful_analysis_state() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-idempotent";
    let repository = repository_with_documentation("idempotent-docs", platform)?;
    let extractor = RecordingExtractor::successful();
    let embedder = CountingEmbedder::default();

    run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
        .expect("first enrichment should complete");
    let second =
        run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
            .expect("second enrichment should reuse state");

    assert_eq!(second.sources_skipped, 1);
    assert_eq!(extractor.calls.get(), 1);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn local_ai_enrichment_failure_is_recoverable() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-failure";
    let repository = repository_with_documentation("failed-docs", platform)?;
    let extractor = RecordingExtractor::timeout();
    let embedder = CountingEmbedder::default();

    let summary =
        run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
            .expect("source-level provider failures should be summarized");

    assert_eq!(summary.sources_failed, 1);
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("failed")?,
        1
    );
    assert_eq!(repository.count_capability_evidence()?, 0);

    Ok(())
}

#[test]
fn local_ai_enrichment_guard_prevents_duplicate_platform_runs() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-duplicate";
    let _guard = LocalAiEnrichmentRun::try_acquire(platform)
        .expect("guard acquisition should not fail")
        .expect("first acquisition should start");
    let repository = repository_with_documentation("duplicate-docs", platform)?;
    let extractor = RecordingExtractor::successful();
    let embedder = CountingEmbedder::default();

    let summary =
        run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
            .expect("duplicate enrichment should be a recoverable no-op");

    assert_eq!(summary.sources_considered, 0);
    assert_eq!(extractor.calls.get(), 0);
    assert!(summary
        .errors
        .iter()
        .any(|error| error.contains("already running")));

    Ok(())
}

#[test]
fn cancellation_stops_enrichment_and_continue_resumes_pending_sources() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-cancel-continue";
    let repository = repository_with_documentation_sources("cancel-continue-docs", platform, 3)?;
    let canceling_extractor = CancelDuringSecondExtractor {
        platform,
        calls: Cell::new(0),
    };

    let cancelled = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &canceling_extractor,
        &CountingEmbedder::default(),
        Some(2),
    )
    .expect("cancellation should finish cleanly");
    let cancelled_status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert!(cancelled.cancelled);
    assert_eq!(cancelled.sources_considered, 3);
    assert_eq!(cancelled.sources_analyzed, 1);
    assert_eq!(cancelled.sources_failed, 0);
    assert_eq!(canceling_extractor.calls.get(), 2);
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        1
    );
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("failed")?,
        0
    );
    assert_eq!(repository.count_capability_evidence()?, 1);
    assert_eq!(
        cancelled_status.enrichment_status,
        LocalAiEnrichmentStatus::Cancelled
    );
    assert_eq!(
        cancelled_status.completeness,
        DeviceKnowledgeCompleteness::Partial
    );

    let continue_extractor = RecordingExtractor::successful();
    let continued = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &continue_extractor,
        &CountingEmbedder::default(),
        Some(2),
    )
    .expect("continued enrichment should process pending sources");
    let ready_status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

    assert!(!continued.cancelled);
    assert_eq!(continued.sources_considered, 3);
    assert_eq!(continued.sources_skipped, 1);
    assert_eq!(continued.sources_analyzed, 2);
    assert_eq!(continue_extractor.calls.get(), 2);
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        3
    );
    assert_eq!(
        ready_status.enrichment_status,
        LocalAiEnrichmentStatus::Ready
    );
    assert_eq!(
        ready_status.completeness,
        DeviceKnowledgeCompleteness::Ready
    );

    Ok(())
}

#[test]
fn stop_without_active_enrichment_does_not_cancel_next_run() -> DatabaseResult<()> {
    let platform = "macos-device-knowledge-stop-without-active-run";
    let repository = repository_with_documentation("stop-without-active-docs", platform)?;

    let status = request_local_ai_enrichment_cancellation(platform);
    assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);

    let summary = run_local_ai_enrichment_for_platform(
        &repository,
        platform,
        &RecordingExtractor::successful(),
        &CountingEmbedder::default(),
        Some(1),
    )
    .expect("next enrichment should not inherit a stale cancellation request");

    assert!(!summary.cancelled);
    assert_eq!(summary.sources_analyzed, 1);

    Ok(())
}

fn repository_with_documentation(source_id: &str, platform: &str) -> DatabaseResult<Repository> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_capability(&CapabilityRecord {
        id: "image.ocr".to_string(),
        name: "Extract text from images".to_string(),
        description: "Recognize text in image files.".to_string(),
    })?;
    repository.upsert_detected_application(&DetectedApplicationRecord {
        id: "detected-device-knowledge-fixture".to_string(),
        application_id: None,
        identifier: Some("com.example.device-knowledge-fixture".to_string()),
        match_method: "unmatched".to_string(),
        name: "Fixture App".to_string(),
        path: "/Applications/Fixture App.app".to_string(),
        version: Some("1.0".to_string()),
        platform: platform.to_string(),
        detected_at: "2026-08-13 09:00:00".to_string(),
    })?;
    repository.upsert_application_metadata(&ApplicationMetadataRecord {
        id: "metadata-device-knowledge-fixture".to_string(),
        detected_application_id: "detected-device-knowledge-fixture".to_string(),
        source_type: "info_plist".to_string(),
        metadata_key: "CFBundleName".to_string(),
        metadata_value: "Fixture App".to_string(),
        collected_at: "2026-08-13 09:00:00".to_string(),
    })?;
    let source_reference = write_fixture_document(
        source_id,
        "Fixture App can recognize text in local image files.",
    )?;
    let source = DocumentationSourceRecord {
        id: source_id.to_string(),
        detected_application_id: "detected-device-knowledge-fixture".to_string(),
        source_type: "local_help".to_string(),
        source_reference,
        title: Some("Fixture App Help".to_string()),
        collected_at: "2026-08-13 09:00:00".to_string(),
    };
    repository.upsert_documentation_source(&source)?;
    // Chunking now happens as part of the device-analysis scan step rather
    // than inside LLM analysis; fixtures must index the source themselves to
    // stand in for that step.
    crate::document_knowledge::ensure_document_index_for_source(&repository, &source, None)?;

    Ok(repository)
}

fn repository_with_documentation_sources(
    source_prefix: &str,
    platform: &str,
    source_count: usize,
) -> DatabaseResult<Repository> {
    let repository = Repository::open_in_memory()?;
    repository.upsert_capability(&CapabilityRecord {
        id: "image.ocr".to_string(),
        name: "Extract text from images".to_string(),
        description: "Recognize text in image files.".to_string(),
    })?;
    repository.upsert_detected_application(&DetectedApplicationRecord {
        id: "detected-device-knowledge-fixture".to_string(),
        application_id: None,
        identifier: Some("com.example.device-knowledge-fixture".to_string()),
        match_method: "unmatched".to_string(),
        name: "Fixture App".to_string(),
        path: "/Applications/Fixture App.app".to_string(),
        version: Some("1.0".to_string()),
        platform: platform.to_string(),
        detected_at: "2026-08-13 09:00:00".to_string(),
    })?;
    repository.upsert_application_metadata(&ApplicationMetadataRecord {
        id: "metadata-device-knowledge-fixture".to_string(),
        detected_application_id: "detected-device-knowledge-fixture".to_string(),
        source_type: "info_plist".to_string(),
        metadata_key: "CFBundleName".to_string(),
        metadata_value: "Fixture App".to_string(),
        collected_at: "2026-08-13 09:00:00".to_string(),
    })?;

    for index in 0..source_count {
        let source_id = format!("{source_prefix}-{index:02}");
        let source_reference = write_fixture_document(
            &source_id,
            "Fixture App can recognize text in local image files.",
        )?;
        let source = DocumentationSourceRecord {
            id: source_id.clone(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "local_help".to_string(),
            source_reference,
            title: Some(format!("Fixture App Help {index}")),
            collected_at: "2026-08-13 09:00:00".to_string(),
        };
        repository.upsert_documentation_source(&source)?;
        // Chunking now happens as part of the device-analysis scan step
        // rather than inside LLM analysis; fixtures must index the source
        // themselves to stand in for that step.
        crate::document_knowledge::ensure_document_index_for_source(&repository, &source, None)?;
    }

    Ok(repository)
}

fn write_fixture_document(source_id: &str, content: &str) -> DatabaseResult<String> {
    let directory = std::env::temp_dir().join(format!(
        "local-tool-recommender-device-knowledge-fixtures-{}",
        std::process::id()
    ));
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{}.txt", safe_fixture_file_name(source_id)));
    fs::write(&path, meaningful_fixture_text(content))?;

    Ok(path.to_string_lossy().to_string())
}

fn meaningful_fixture_text(content: &str) -> String {
    if content.chars().count() >= 40 {
        content.to_string()
    } else {
        format!("{content} This local help page explicitly describes user task support.")
    }
}

fn safe_fixture_file_name(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

struct RecordingExtractor {
    calls: Cell<usize>,
    mode: RecordingExtractorMode,
}

impl RecordingExtractor {
    fn successful() -> Self {
        Self {
            calls: Cell::new(0),
            mode: RecordingExtractorMode::Successful,
        }
    }

    fn timeout() -> Self {
        Self {
            calls: Cell::new(0),
            mode: RecordingExtractorMode::Timeout,
        }
    }

    fn invalid_response() -> Self {
        Self {
            calls: Cell::new(0),
            mode: RecordingExtractorMode::InvalidResponse,
        }
    }
}

struct StatusCheckingExtractor<'a> {
    repository: &'a Repository,
    platform: &'a str,
    calls: Cell<usize>,
    checked_running: Cell<bool>,
}

impl CapabilityExtractionProvider for StatusCheckingExtractor<'_> {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
        let next_call = self.calls.get() + 1;
        self.calls.set(next_call);

        if next_call == 9 {
            let status =
                device_knowledge_diagnostic(self.repository, self.platform, &ready_readiness())
                    .expect("diagnostic should be readable while enrichment is running");

            assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
            assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Indexing);
            self.checked_running.set(true);
        }

        Ok(CapabilityExtractionResponse {
            proposals: vec![CapabilityProposal {
                name: "Extract text from images".to_string(),
                description: "Recognize text in local image files.".to_string(),
                evidence_summary: "The source says local image text can be recognized.".to_string(),
                source_id: request.documentation_source.id,
            }],
            metrics: None,
        })
    }
}

struct CancelDuringSecondExtractor<'a> {
    platform: &'a str,
    calls: Cell<usize>,
}

impl CapabilityExtractionProvider for CancelDuringSecondExtractor<'_> {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
        let next_call = self.calls.get() + 1;
        self.calls.set(next_call);

        if next_call == 2 {
            request_local_ai_enrichment_cancellation(self.platform);
        }

        Ok(CapabilityExtractionResponse {
            proposals: vec![CapabilityProposal {
                name: "Extract text from images".to_string(),
                description: "Recognize text in local image files.".to_string(),
                evidence_summary: "The source says local image text can be recognized.".to_string(),
                source_id: request.documentation_source.id,
            }],
            metrics: None,
        })
    }
}

enum RecordingExtractorMode {
    Successful,
    Timeout,
    InvalidResponse,
}

impl CapabilityExtractionProvider for RecordingExtractor {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
        self.calls.set(self.calls.get() + 1);

        match self.mode {
            RecordingExtractorMode::Successful => {}
            RecordingExtractorMode::Timeout => {
                return Err(CapabilityDiscoveryError::Provider(
                    LocalModelProviderError::Timeout {
                        operation: "fixture extraction".to_string(),
                    },
                ))
            }
            RecordingExtractorMode::InvalidResponse => {
                return Err(CapabilityDiscoveryError::InvalidProviderResponse {
                    message: "fixture JSON did not match schema".to_string(),
                });
            }
        }

        Ok(CapabilityExtractionResponse {
            proposals: vec![CapabilityProposal {
                name: "Extract text from images".to_string(),
                description: "Recognize text in local image files.".to_string(),
                evidence_summary: "The source says local image text can be recognized.".to_string(),
                source_id: request.documentation_source.id,
            }],
            metrics: None,
        })
    }
}

#[derive(Default)]
struct CountingEmbedder {
    calls: Cell<usize>,
}

impl CapabilityEmbeddingProvider for CountingEmbedder {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> Result<CapabilityEmbeddingBatch, CapabilityDiscoveryError> {
        self.calls.set(self.calls.get() + 1);

        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings: request
                .texts
                .iter()
                .map(|_| vec![1.0, 0.0, 0.0, 0.0])
                .collect(),
            elapsed_ms: 1,
        })
    }
}

fn ready_readiness() -> LocalAiReadiness {
    LocalAiReadiness {
        known: true,
        available: true,
        ready: true,
        embedding_ready: true,
        error: None,
    }
}

fn unavailable_readiness() -> LocalAiReadiness {
    LocalAiReadiness {
        known: true,
        available: false,
        ready: false,
        embedding_ready: false,
        error: Some("fixture provider unavailable".to_string()),
    }
}
