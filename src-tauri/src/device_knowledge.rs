use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use crate::capability_discovery::{
    self, CapabilityAnalysisSummary, CapabilityDiscoveryError, CapabilityEmbeddingProvider,
    CapabilityExtractionProvider, CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID,
};
use crate::database::Repository;

static LOCAL_AI_ENRICHMENT_GUARD: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();

pub fn run_local_ai_enrichment_for_platform<E, M>(
    repository: &Repository,
    platform: &str,
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
) -> Result<CapabilityAnalysisSummary, CapabilityDiscoveryError>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    let Some(_guard) = LocalAiEnrichmentRun::try_acquire(platform)? else {
        return Ok(already_running_summary(platform));
    };

    capability_discovery::analyze_dynamic_capabilities_for_platform(
        repository,
        platform,
        extractor,
        embedder,
        max_sources,
    )
}

fn already_running_summary(platform: &str) -> CapabilityAnalysisSummary {
    CapabilityAnalysisSummary {
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        errors: vec![format!(
            "local AI enrichment already running for platform '{platform}'"
        )],
        ..CapabilityAnalysisSummary::default()
    }
}

struct LocalAiEnrichmentRun {
    platform: String,
}

impl LocalAiEnrichmentRun {
    fn try_acquire(platform: &str) -> Result<Option<Self>, CapabilityDiscoveryError> {
        let mut active_platforms = LOCAL_AI_ENRICHMENT_GUARD
            .get_or_init(|| Mutex::new(BTreeSet::new()))
            .lock()
            .map_err(|_| CapabilityDiscoveryError::Repository {
                message: "local AI enrichment guard is poisoned".to_string(),
            })?;

        if active_platforms.contains(platform) {
            return Ok(None);
        }

        active_platforms.insert(platform.to_string());

        Ok(Some(Self {
            platform: platform.to_string(),
        }))
    }
}

impl Drop for LocalAiEnrichmentRun {
    fn drop(&mut self) {
        if let Ok(mut active_platforms) = LOCAL_AI_ENRICHMENT_GUARD
            .get_or_init(|| Mutex::new(BTreeSet::new()))
            .lock()
        {
            active_platforms.remove(&self.platform);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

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
    fn local_ai_enrichment_persists_evidence_and_analysis_state() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-persist";
        let repository = repository_with_documentation("first-run-docs", platform)?;
        let extractor = RecordingExtractor::successful();
        let embedder = CountingEmbedder::default();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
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
        let second = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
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
        let extractor = RecordingExtractor::failing();
        let embedder = CountingEmbedder::default();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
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

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
        .expect("duplicate enrichment should be a recoverable no-op");

        assert_eq!(summary.sources_considered, 0);
        assert_eq!(extractor.calls.get(), 0);
        assert!(summary
            .errors
            .iter()
            .any(|error| error.contains("already running")));

        Ok(())
    }

    fn repository_with_documentation(
        source_id: &str,
        platform: &str,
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
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: source_id.to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "local_help".to_string(),
            source_reference: source_id.to_string(),
            title: Some("Fixture App can recognize text in local image files.".to_string()),
            collected_at: "2026-08-13 09:00:00".to_string(),
        })?;

        Ok(repository)
    }

    struct RecordingExtractor {
        calls: Cell<usize>,
        fail: bool,
    }

    impl RecordingExtractor {
        fn successful() -> Self {
            Self {
                calls: Cell::new(0),
                fail: false,
            }
        }

        fn failing() -> Self {
            Self {
                calls: Cell::new(0),
                fail: true,
            }
        }
    }

    impl CapabilityExtractionProvider for RecordingExtractor {
        fn extract_capabilities(
            &self,
            request: CapabilityExtractionRequest,
        ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
            self.calls.set(self.calls.get() + 1);

            if self.fail {
                return Err(CapabilityDiscoveryError::Provider(
                    LocalModelProviderError::Timeout {
                        operation: "fixture extraction".to_string(),
                    },
                ));
            }

            Ok(CapabilityExtractionResponse {
                proposals: vec![CapabilityProposal {
                    name: "Extract text from images".to_string(),
                    description: "Recognize text in local image files.".to_string(),
                    evidence_summary: "The source says local image text can be recognized."
                        .to_string(),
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
}
