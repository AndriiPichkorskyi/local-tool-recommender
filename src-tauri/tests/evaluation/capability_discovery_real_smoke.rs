// File overview: Runs ignored real-device Local AI smoke tests for dynamic capability discovery and Device Knowledge.

use std::cell::Cell;
use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

use crate::application_capability_resolution::refresh_curated_application_capability_evidence;
use crate::candidate_resolution;
use crate::capability_discovery::{
    analyze_dynamic_capabilities_for_platform, bounded_metadata_summary, CapabilityDiscoveryResult,
    CapabilityEmbeddingBatch, CapabilityEmbeddingProvider, CapabilityEmbeddingRequest,
    CapabilityExtractionProvider, CapabilityExtractionRequest, CapabilityExtractionResponse,
    CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID, DISCOVERED_CAPABILITY_ORIGIN,
    MAX_METADATA_CHARS, SEEDED_CAPABILITY_ORIGIN, SEMANTIC_INTENT_METHOD,
    SEMANTIC_SHORTLIST_RESOLVER_METHOD,
};
use crate::database::models::{
    DocumentationAnalysisRecord, DocumentationSourceRecord, PersistedDetectedApplicationRecord,
};
use crate::database::{seed_initial_data, DatabaseResult, Repository};
use crate::device_knowledge::{
    self, DeviceKnowledgeCompleteness, LocalAiEnrichmentStatus, LocalAiReadiness,
};
use crate::keyword_intent_engine::{IntentClassificationStatus, KEYWORD_FAST_PATH_INTENT_METHOD};
use crate::local_ai::OllamaProvider;
use crate::recommendation_explanation::ExplanationReasonKind;
use crate::recommendation_pipeline::{self, RecommendationPipelineStatus};

const PLATFORM: &str = "macos";

fn seeded_repository() -> DatabaseResult<Repository> {
    let repository = Repository::open_in_memory()?;
    seed_initial_data(&repository)?;

    Ok(repository)
}

#[ignore = "requires a running local Ollama service, qwen3:1.7b, and qwen3-embedding:0.6b"]
#[test]
fn real_ollama_dynamic_capability_discovery_smoke() -> Result<(), Box<dyn Error + Send + Sync>> {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("real dynamic capability smoke skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "real dynamic capability smoke skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let runtime_repository = match Repository::open_existing_read_only(&database_path) {
        Ok(repository) => repository,
        Err(error) => {
            eprintln!(
                "real dynamic capability smoke skipped: could not open {} read-only: {error}",
                database_path.display()
            );
            return Ok(());
        }
    };
    let repository = seeded_repository()?;
    let copied_sources = copy_runtime_documentation_subset(&runtime_repository, &repository, 3)?;

    if copied_sources == 0 {
        eprintln!("real dynamic capability smoke skipped: no readable runtime documentation");
        return Ok(());
    }

    let provider = OllamaProvider::default();
    let status = match crate::local_ai::local_model_runtime_status(&repository, &provider) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("real dynamic capability smoke skipped: Ollama status failed: {error}");
            return Ok(());
        }
    };

    if !status.available {
        eprintln!("real dynamic capability smoke skipped: Ollama is not available");
        return Ok(());
    }

    let generation_ready = status.models.iter().any(|model| {
        model.compatible
            && (model.model == CAPABILITY_EXTRACTION_MODEL_ID
                || model.name == CAPABILITY_EXTRACTION_MODEL_ID)
    });

    if !generation_ready {
        eprintln!(
            "real dynamic capability smoke skipped: generative model '{}' is not installed",
            CAPABILITY_EXTRACTION_MODEL_ID
        );
        return Ok(());
    }

    if !status.embedding_ready {
        eprintln!(
            "real dynamic capability smoke skipped: embedding model '{}' is not installed",
            CAPABILITY_EMBEDDING_MODEL_ID
        );
        return Ok(());
    }

    let analysis_started = Instant::now();
    let analysis = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &provider,
        &provider,
        Some(copied_sources),
    )?;
    let analysis_elapsed_ms = analysis_started.elapsed().as_millis();

    eprintln!(
            "real dynamic capability smoke analysis: copied_sources={} analyzed={} skipped={} failed={} proposals={} evidence={} created={} reused={} embeddings_written={} elapsed_ms={}",
            copied_sources,
            analysis.sources_analyzed,
            analysis.sources_skipped,
            analysis.sources_failed,
            analysis.proposals,
            analysis.evidence_records,
            analysis.capabilities_created,
            analysis.capabilities_reused,
            analysis.embeddings_written,
            analysis_elapsed_ms
        );
    for error in &analysis.errors {
        eprintln!("real dynamic capability smoke extraction error: {error}");
    }

    assert!(
        analysis.sources_analyzed > 0,
        "at least one copied runtime documentation source should be analyzed"
    );
    assert!(
        analysis.proposals > 0,
        "the small real documentation subset should yield at least one capability proposal"
    );
    assert!(
        analysis.evidence_records > 0,
        "accepted real proposals should create provenance-backed evidence"
    );

    let seeded = repository.count_capabilities_by_origin(SEEDED_CAPABILITY_ORIGIN)?;
    let discovered = repository.count_capabilities_by_origin(DISCOVERED_CAPABILITY_ORIGIN)?;
    eprintln!(
        "real dynamic capability smoke catalog: seeded={} discovered={}",
        seeded, discovered
    );
    assert_eq!(seeded, 12);

    let mut matched_in_domain = 0;
    let mut keyword_fast_path = 0;
    let mut semantic_fast_path = 0;
    let mut shortlist_resolutions = 0;
    let mut ood_unknown = 0;
    let mut dynamic_matched = 0;

    for case in real_smoke_queries() {
        let query_started = Instant::now();
        let result = recommendation_pipeline::get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            case.query,
            &provider,
        )?;
        let query_elapsed_ms = query_started.elapsed().as_millis();

        if !case.expect_unknown && result.intent.status == IntentClassificationStatus::Matched {
            matched_in_domain += 1;
        }

        if case.expect_unknown && result.status == RecommendationPipelineStatus::UnknownIntent {
            ood_unknown += 1;
        }

        match result.intent.method.as_str() {
            KEYWORD_FAST_PATH_INTENT_METHOD => keyword_fast_path += 1,
            SEMANTIC_INTENT_METHOD => semantic_fast_path += 1,
            SEMANTIC_SHORTLIST_RESOLVER_METHOD => shortlist_resolutions += 1,
            _ => {}
        }

        if case.label == "dynamic doc"
            && result.intent.status == IntentClassificationStatus::Matched
        {
            dynamic_matched += 1;
        }

        eprintln!(
                "real dynamic query smoke label={} query='{}' method={} status={:?} capability={:?} match_strength={:.3} candidates={} recommendations={} elapsed_ms={}",
                case.label,
                case.query,
                result.intent.method,
                result.status,
                result.intent.capability_id,
                result.intent.confidence,
                result.candidate_count,
                result.recommendations.len(),
                query_elapsed_ms
            );

        if case.query == "приготувати воду" {
            assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
            assert_ne!(
                result.intent.capability_id.as_deref(),
                Some("files.archive")
            );
        }
    }

    eprintln!(
            "real dynamic query smoke summary: matched_in_domain={} keyword_fast_path={} semantic_fast_path={} shortlist_resolutions={} ood_unknown={} dynamic_matched={}",
            matched_in_domain,
            keyword_fast_path,
            semantic_fast_path,
            shortlist_resolutions,
            ood_unknown,
            dynamic_matched
        );

    assert!(
        keyword_fast_path >= 4,
        "seeded representative queries should use the keyword fast path"
    );
    assert!(
        semantic_fast_path + shortlist_resolutions >= dynamic_matched,
        "dynamic capability queries should remain reachable through semantic fallback"
    );
    assert!(
        ood_unknown >= 3,
        "representative OOD queries should return unknownIntent"
    );

    Ok(())
}

#[ignore = "requires a running local Ollama service, qwen3:1.7b, and qwen3-embedding:0.6b"]
#[test]
fn real_ollama_device_knowledge_status_smoke() -> Result<(), Box<dyn Error + Send + Sync>> {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("real device knowledge status smoke skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "real device knowledge status smoke skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let runtime_repository = match Repository::open_existing_read_only(&database_path) {
        Ok(repository) => repository,
        Err(error) => {
            eprintln!(
                "real device knowledge status smoke skipped: could not open {} read-only: {error}",
                database_path.display()
            );
            return Ok(());
        }
    };
    let repository = seeded_repository()?;
    let copied_sources = copy_runtime_documentation_subset(&runtime_repository, &repository, 1)?;

    if copied_sources == 0 {
        eprintln!("real device knowledge status smoke skipped: no readable runtime documentation");
        return Ok(());
    }

    let provider = OllamaProvider::default();
    let status = match crate::local_ai::local_model_runtime_status(&repository, &provider) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("real device knowledge status smoke skipped: Ollama status failed: {error}");
            return Ok(());
        }
    };

    if !status.available || !status.ready || !status.embedding_ready {
        eprintln!(
            "real device knowledge status smoke skipped: Local AI not ready (available={}, ready={}, embedding_ready={})",
            status.available, status.ready, status.embedding_ready
        );
        return Ok(());
    }

    let readiness = LocalAiReadiness::from_runtime_status(&status);
    let scheduled = device_knowledge::try_mark_local_ai_enrichment_scheduled(PLATFORM);

    assert!(scheduled.scheduled);
    assert_eq!(
        scheduled.diagnostic.enrichment_status,
        LocalAiEnrichmentStatus::Scheduled
    );
    assert_eq!(
        scheduled.diagnostic.completeness,
        DeviceKnowledgeCompleteness::Indexing
    );

    let analysis = device_knowledge::run_local_ai_enrichment_for_platform(
        &repository,
        PLATFORM,
        &provider,
        &provider,
        Some(copied_sources),
    )?;
    let ready = device_knowledge::device_knowledge_diagnostic(&repository, PLATFORM, &readiness)?;

    eprintln!(
        "real device knowledge status smoke: scheduled -> {:?}; analyzed={} failed={} evidence={} final_status={:?} completeness={:?}",
        scheduled.diagnostic.enrichment_status,
        analysis.sources_analyzed,
        analysis.sources_failed,
        analysis.evidence_records,
        ready.enrichment_status,
        ready.completeness
    );

    assert!(
        analysis.sources_analyzed > 0,
        "real status smoke should analyze at least one copied documentation source"
    );
    assert_eq!(ready.enrichment_status, LocalAiEnrichmentStatus::Ready);
    assert_eq!(ready.completeness, DeviceKnowledgeCompleteness::Ready);

    Ok(())
}

#[ignore = "requires a running local Ollama service, qwen3:1.7b, qwen3-embedding:0.6b, and persisted Preview.help"]
#[test]
fn real_ollama_preview_help_batching_smoke() -> Result<(), Box<dyn Error + Send + Sync>> {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("real Preview.help batching smoke skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "real Preview.help batching smoke skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let runtime_repository = match Repository::open_existing_read_only(&database_path) {
        Ok(repository) => repository,
        Err(error) => {
            eprintln!(
                "real Preview.help batching smoke skipped: could not open {} read-only: {error}",
                database_path.display()
            );
            return Ok(());
        }
    };
    let repository = seeded_repository()?;
    let Some(fixture) =
        copy_runtime_preview_help_batching_fixture(&runtime_repository, &repository)?
    else {
        eprintln!("real Preview.help batching smoke skipped: persisted Preview.help was not found after at least 8 earlier documentation sources");
        return Ok(());
    };
    let runtime_preview_status = runtime_repository
        .get_documentation_analysis_state(&fixture.preview_source_id)?
        .map(|state| state.status)
        .unwrap_or_else(|| "none".to_string());
    let provider = CountingOllamaProvider::default();
    let status = match crate::local_ai::local_model_runtime_status(&repository, &provider.inner) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("real Preview.help batching smoke skipped: Ollama status failed: {error}");
            return Ok(());
        }
    };

    if !status.available || !status.ready || !status.embedding_ready {
        eprintln!(
            "real Preview.help batching smoke skipped: Local AI not ready (available={}, ready={}, embedding_ready={})",
            status.available, status.ready, status.embedding_ready
        );
        return Ok(());
    }

    let first = device_knowledge::run_local_ai_enrichment_for_platform(
        &repository,
        PLATFORM,
        &provider,
        &provider,
        Some(8),
    )?;
    let preview_state = repository
        .get_documentation_analysis_state(&fixture.preview_source_id)?
        .expect("Preview.help should receive an analysis state");
    let extraction_calls_after_first = provider.extraction_calls.get();
    let second = device_knowledge::run_local_ai_enrichment_for_platform(
        &repository,
        PLATFORM,
        &provider,
        &provider,
        Some(8),
    )?;

    eprintln!(
        "real Preview.help batching smoke: copied_sources={} sources_before_preview={} runtime_preview_state={} first(analyzed={}, skipped={}, failed={}, batches={}, max_batch={}) preview_state={} second(analyzed={}, skipped={}, failed={}) extraction_calls={}",
        fixture.copied_sources,
        fixture.sources_before_preview,
        runtime_preview_status,
        first.sources_analyzed,
        first.sources_skipped,
        first.sources_failed,
        first.analysis_batches,
        first.max_batch_sources,
        preview_state.status,
        second.sources_analyzed,
        second.sources_skipped,
        second.sources_failed,
        provider.extraction_calls.get()
    );

    assert!(
        fixture.sources_before_preview >= 8,
        "Preview.help should be beyond the first batch in runtime ordering"
    );
    assert_eq!(first.sources_skipped, 8);
    assert_eq!(first.sources_analyzed, 1);
    assert_eq!(first.sources_failed, 0);
    assert_eq!(first.analysis_batches, 1);
    assert_eq!(first.max_batch_sources, 1);
    assert_eq!(preview_state.status, "succeeded");
    assert_eq!(extraction_calls_after_first, 1);
    assert_eq!(second.sources_analyzed, 0);
    assert_eq!(second.sources_failed, 0);
    assert_eq!(second.sources_skipped, fixture.copied_sources);
    assert_eq!(
        provider.extraction_calls.get(),
        extraction_calls_after_first,
        "unchanged succeeded sources should not trigger repeated model extraction"
    );

    Ok(())
}

#[ignore = "mutates the local runtime SQLite database and requires persisted macOS Preview state"]
#[test]
fn real_macos_preview_ocr_evidence_smoke() -> Result<(), Box<dyn Error + Send + Sync>> {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("real Preview OCR evidence smoke skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "real Preview OCR evidence smoke skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let repository = match Repository::open(&database_path) {
        Ok(repository) => repository,
        Err(error) => {
            eprintln!(
                "real Preview OCR evidence smoke skipped: could not open {} writable: {error}",
                database_path.display()
            );
            return Ok(());
        }
    };
    let seed_summary = seed_initial_data(&repository)?;
    let Some(preview) = runtime_preview_application(&repository)? else {
        eprintln!("real Preview OCR evidence smoke skipped: detected Preview was not found");
        return Ok(());
    };
    let preview_id = preview.detected_application.id.clone();
    let sources = repository.list_documentation_sources(&preview_id)?;
    let preview_help = sources
        .iter()
        .find(|source| source.source_reference == "Preview.help");
    let local_evidence_before = repository
        .list_capability_evidence(&preview_id)?
        .into_iter()
        .filter(|evidence| {
            evidence.capability_id == "image.ocr" && evidence.source_type != "curated_catalog"
        })
        .collect::<Vec<_>>();
    let curated_count_before = preview_ocr_curated_evidence_count(&repository, &preview_id)?;

    eprintln!(
        "real Preview OCR evidence smoke initial: db={} seeded_mappings={} preview_id={} docs={} preview_help={} local_ocr_evidence={} curated_ocr_before={}",
        database_path.display(),
        seed_summary.application_capabilities_count,
        preview_id,
        sources.len(),
        preview_help.is_some(),
        local_evidence_before.len(),
        curated_count_before
    );

    if let Some(source) = preview_help {
        if !runtime_documentation_state_is_fresh(
            &repository,
            source,
            &preview.detected_application,
        )? {
            let provider = OllamaProvider::default();
            let status = crate::local_ai::local_model_runtime_status(&repository, &provider)?;

            if !status.available || !status.ready || !status.embedding_ready {
                eprintln!(
                    "real Preview OCR evidence smoke skipped targeted analysis: Local AI not ready (available={}, ready={}, embedding_ready={})",
                    status.available, status.ready, status.embedding_ready
                );
            } else {
                let analysis = device_knowledge::run_local_ai_enrichment_for_detected_applications(
                    &repository,
                    PLATFORM,
                    std::slice::from_ref(&preview_id),
                    &provider,
                    &provider,
                    Some(8),
                )?;

                eprintln!(
                    "real Preview OCR evidence smoke targeted analysis: considered={} analyzed={} skipped={} failed={} proposals={} evidence={} batches={} max_batch={}",
                    analysis.sources_considered,
                    analysis.sources_analyzed,
                    analysis.sources_skipped,
                    analysis.sources_failed,
                    analysis.proposals,
                    analysis.evidence_records,
                    analysis.analysis_batches,
                    analysis.max_batch_sources
                );
            }
        }

        let state = repository.get_documentation_analysis_state(&source.id)?;
        eprintln!(
            "real Preview OCR evidence smoke Preview.help state: {:?}",
            state.as_ref().map(|state| (
                state.status.as_str(),
                state.extraction_model.as_str(),
                state.embedding_model.as_str(),
                state.proposal_count,
                state.evidence_count
            ))
        );
        assert!(
            state
                .as_ref()
                .is_some_and(|state| state.status == "succeeded"),
            "Preview.help should be successfully analyzed before relying on curated fallback"
        );
    } else {
        panic!("detected Preview should have a persisted Preview.help documentation source");
    }

    let first_refresh = refresh_curated_application_capability_evidence(
        &repository,
        std::slice::from_ref(&preview),
    )?;
    let curated_count_after_first = preview_ocr_curated_evidence_count(&repository, &preview_id)?;
    let second_refresh = refresh_curated_application_capability_evidence(
        &repository,
        std::slice::from_ref(&preview),
    )?;
    let curated_count_after_second = preview_ocr_curated_evidence_count(&repository, &preview_id)?;
    let preview_evidence = repository.list_capability_evidence(&preview_id)?;
    let preview_ocr_evidence = preview_evidence
        .iter()
        .find(|evidence| {
            evidence.capability_id == "image.ocr"
                && evidence.source_type == "curated_catalog"
                && evidence.source_reference == "application_capabilities:macos-preview:image.ocr"
                && evidence.inference_method == "curated"
        })
        .expect("Preview OCR curated evidence should be persisted");
    let candidates = candidate_resolution::resolve_candidates(&repository, PLATFORM, "image.ocr")?;

    eprintln!(
        "real Preview OCR evidence smoke evidence: first_refresh_records={} second_refresh_records={} curated_after_first={} curated_after_second={} evidence_confidence={:.2}",
        first_refresh.curated_records,
        second_refresh.curated_records,
        curated_count_after_first,
        curated_count_after_second,
        preview_ocr_evidence.confidence
    );
    eprintln!(
        "real Preview OCR evidence smoke candidates: {}",
        candidates
            .iter()
            .map(|candidate| format!(
                "{} via {} {:.2}",
                candidate.detected_application.name,
                candidate.strongest_evidence.inference_method,
                candidate.strongest_evidence.confidence
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );

    assert!(curated_count_after_first >= 1);
    assert_eq!(curated_count_after_first, curated_count_after_second);
    assert_eq!(preview_ocr_evidence.confidence, 0.85);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].detected_application.name, "Preview");

    for query in [
        "extract text from image",
        "copy text from a photo",
        "витягнути текст із зображення",
        "скопіювати текст з фото",
    ] {
        let result =
            recommendation_pipeline::get_recommendations_for_query(&repository, PLATFORM, query)?;
        let recommendation = result
            .recommendations
            .first()
            .expect("Preview OCR query should return a recommendation");

        eprintln!(
            "real Preview OCR evidence smoke query='{query}' normalized='{}' method={} status={:?} candidate={} score={:.2} reasons={}",
            result.normalized_query,
            result.intent.method,
            result.status,
            recommendation.candidate.detected_application.name,
            recommendation.ranking_score,
            recommendation
                .explanation
                .reasons
                .iter()
                .map(|reason| format!("{:?}:{}", reason.kind, reason.text))
                .collect::<Vec<_>>()
                .join(" | ")
        );

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("image.ocr"));
        assert_eq!(
            recommendation.candidate.detected_application.name,
            "Preview"
        );
        assert!(recommendation
            .explanation
            .reasons
            .iter()
            .any(|reason| reason.kind == ExplanationReasonKind::CapabilityEvidence));
        assert!(recommendation
            .explanation
            .reasons
            .iter()
            .any(|reason| reason.kind == ExplanationReasonKind::EvidenceSource));
    }

    Ok(())
}

struct PreviewBatchingSmokeFixture {
    preview_source_id: String,
    sources_before_preview: usize,
    copied_sources: usize,
}

#[derive(Clone)]
struct RuntimeDocumentationCandidate {
    application: PersistedDetectedApplicationRecord,
    source: DocumentationSourceRecord,
    priority: i32,
}

struct CountingOllamaProvider {
    inner: OllamaProvider,
    extraction_calls: Cell<usize>,
}

impl Default for CountingOllamaProvider {
    fn default() -> Self {
        Self {
            inner: OllamaProvider::default(),
            extraction_calls: Cell::new(0),
        }
    }
}

impl CapabilityExtractionProvider for CountingOllamaProvider {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> CapabilityDiscoveryResult<CapabilityExtractionResponse> {
        self.extraction_calls.set(self.extraction_calls.get() + 1);
        <OllamaProvider as CapabilityExtractionProvider>::extract_capabilities(&self.inner, request)
    }
}

impl CapabilityEmbeddingProvider for CountingOllamaProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        <OllamaProvider as CapabilityEmbeddingProvider>::embed_texts(&self.inner, request)
    }
}

struct RealSmokeQuery {
    label: &'static str,
    query: &'static str,
    expect_unknown: bool,
}

fn real_smoke_queries() -> [RealSmokeQuery; 11] {
    [
        RealSmokeQuery {
            label: "uk screenshot",
            query: "зробити скріншот",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "en screen record",
            query: "record my screen",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "en archive",
            query: "zip these files into an archive",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "en pdf merge",
            query: "merge pdf files",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "semantic paraphrase",
            query: "make this video file smaller",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "uk screen record",
            query: "записати відео з екрана",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "uk image ocr",
            query: "витягнути текст із фото",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "dynamic doc",
            query: "backup a postgres database",
            expect_unknown: false,
        },
        RealSmokeQuery {
            label: "uk ood water",
            query: "приготувати воду",
            expect_unknown: true,
        },
        RealSmokeQuery {
            label: "en ood dinner",
            query: "What should I cook tonight?",
            expect_unknown: true,
        },
        RealSmokeQuery {
            label: "en ood travel",
            query: "book a flight to Warsaw",
            expect_unknown: true,
        },
    ]
}

fn copy_runtime_documentation_subset(
    runtime_repository: &Repository,
    target_repository: &Repository,
    max_sources: usize,
) -> Result<usize, Box<dyn Error + Send + Sync>> {
    let mut candidates = Vec::new();

    for application in
        runtime_repository.list_persisted_detected_applications_for_platform(PLATFORM)?
    {
        for source in
            runtime_repository.list_documentation_sources(&application.detected_application.id)?
        {
            let text_preview = crate::document_knowledge::parse_document_source(
                &source,
                Some(&application.detected_application),
            )
            .normalized_text
            .chars()
            .take(1_200)
            .collect::<String>();

            if text_preview.len() < 120 {
                continue;
            }

            candidates.push(RuntimeDocumentationCandidate {
                priority: runtime_source_priority(&source, &text_preview),
                application: application.clone(),
                source,
            });
        }
    }

    candidates.sort_by(|left, right| {
        left.priority
            .cmp(&right.priority)
            .then_with(|| {
                left.application
                    .detected_application
                    .name
                    .cmp(&right.application.detected_application.name)
            })
            .then_with(|| {
                left.source
                    .source_reference
                    .cmp(&right.source.source_reference)
            })
    });

    let selected = candidates.into_iter().take(max_sources).collect::<Vec<_>>();

    for candidate in &selected {
        if let Some(application) = &candidate.application.catalog_application {
            target_repository.upsert_application(application)?;
        }

        target_repository
            .upsert_detected_application(&candidate.application.detected_application)?;

        for metadata in runtime_repository
            .list_application_metadata(&candidate.application.detected_application.id)?
        {
            target_repository.upsert_application_metadata(&metadata)?;
        }

        target_repository.upsert_documentation_source(&candidate.source)?;

        eprintln!(
            "real dynamic capability smoke copied source app='{}' type={} ref='{}'",
            candidate.application.detected_application.name,
            candidate.source.source_type,
            candidate.source.source_reference
        );
    }

    Ok(selected.len())
}

fn copy_runtime_preview_help_batching_fixture(
    runtime_repository: &Repository,
    target_repository: &Repository,
) -> Result<Option<PreviewBatchingSmokeFixture>, Box<dyn Error + Send + Sync>> {
    let mut selected_before_preview = Vec::new();
    let mut sources_before_preview = 0;
    let mut preview_candidate = None;

    'applications: for application in
        runtime_repository.list_persisted_detected_applications_for_platform(PLATFORM)?
    {
        for source in
            runtime_repository.list_documentation_sources(&application.detected_application.id)?
        {
            if application.detected_application.name == "Preview"
                && source.source_reference == "Preview.help"
            {
                preview_candidate = Some(RuntimeDocumentationCandidate {
                    priority: 0,
                    application: application.clone(),
                    source,
                });
                break 'applications;
            }

            sources_before_preview += 1;

            if selected_before_preview.len() < 8 {
                selected_before_preview.push(RuntimeDocumentationCandidate {
                    priority: 0,
                    application: application.clone(),
                    source,
                });
            }
        }
    }

    if sources_before_preview < 8 || selected_before_preview.len() < 8 {
        return Ok(None);
    }

    let Some(preview_candidate) = preview_candidate else {
        return Ok(None);
    };
    let preview_source_id = preview_candidate.source.id.clone();
    let mut selected = selected_before_preview.clone();
    selected.push(preview_candidate);

    for candidate in &selected {
        copy_runtime_documentation_candidate(runtime_repository, target_repository, candidate)?;
    }

    for candidate in &selected_before_preview {
        persist_fresh_runtime_documentation_state(target_repository, candidate)?;
    }

    Ok(Some(PreviewBatchingSmokeFixture {
        preview_source_id,
        sources_before_preview,
        copied_sources: selected.len(),
    }))
}

fn copy_runtime_documentation_candidate(
    runtime_repository: &Repository,
    target_repository: &Repository,
    candidate: &RuntimeDocumentationCandidate,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if let Some(application) = &candidate.application.catalog_application {
        target_repository.upsert_application(application)?;
    }

    target_repository.upsert_detected_application(&candidate.application.detected_application)?;

    for metadata in runtime_repository
        .list_application_metadata(&candidate.application.detected_application.id)?
    {
        target_repository.upsert_application_metadata(&metadata)?;
    }

    target_repository.upsert_documentation_source(&candidate.source)?;

    eprintln!(
        "real Preview.help batching smoke copied source app='{}' type={} ref='{}'",
        candidate.application.detected_application.name,
        candidate.source.source_type,
        candidate.source.source_reference
    );

    Ok(())
}

fn persist_fresh_runtime_documentation_state(
    repository: &Repository,
    candidate: &RuntimeDocumentationCandidate,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let source = &candidate.source;
    let metadata_summary = bounded_metadata_summary(
        repository,
        &source.detected_application_id,
        MAX_METADATA_CHARS,
    )?;
    let index = crate::document_knowledge::ensure_document_index_for_source(
        repository,
        source,
        Some(&candidate.application.detected_application),
    )?;
    let content_hash = crate::document_knowledge::source_analysis_content_hash(
        source,
        &index.chunks,
        &metadata_summary,
    );
    let status = if index.chunks.is_empty() {
        "skipped"
    } else {
        "succeeded"
    };

    repository.upsert_documentation_analysis_state(&DocumentationAnalysisRecord {
        documentation_source_id: source.id.clone(),
        detected_application_id: source.detected_application_id.clone(),
        source_content_hash: content_hash,
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        status: status.to_string(),
        error: None,
        analyzed_at: "2026-08-13 12:00:00".to_string(),
        proposal_count: 0,
        evidence_count: 0,
    })?;

    Ok(())
}

fn runtime_source_priority(source: &DocumentationSourceRecord, text_preview: &str) -> i32 {
    let reference = source.source_reference.to_ascii_lowercase();
    let title = source.title.as_deref().unwrap_or("").to_ascii_lowercase();
    let text_preview = text_preview.to_ascii_lowercase();
    let is_html_source = source.source_type == "local_html";
    let mentions_backup = reference.contains("backup")
        || reference.contains("restore")
        || title.contains("backup")
        || title.contains("restore")
        || text_preview.contains("backup")
        || text_preview.contains("restore");

    if is_html_source && mentions_backup {
        return 0;
    }

    if is_html_source {
        return 1;
    }

    if mentions_backup {
        return 2;
    }

    if source.source_reference.starts_with('/') {
        return 3;
    }

    4
}

fn runtime_preview_application(
    repository: &Repository,
) -> Result<Option<PersistedDetectedApplicationRecord>, Box<dyn Error + Send + Sync>> {
    Ok(repository
        .list_persisted_detected_applications_for_platform(PLATFORM)?
        .into_iter()
        .find(|application| {
            application.detected_application.identifier.as_deref() == Some("com.apple.Preview")
                || application
                    .catalog_application
                    .as_ref()
                    .is_some_and(|catalog| catalog.id == "macos-preview")
                || application.detected_application.name == "Preview"
        }))
}

fn runtime_documentation_state_is_fresh(
    repository: &Repository,
    source: &DocumentationSourceRecord,
    application: &crate::database::models::DetectedApplicationRecord,
) -> Result<bool, Box<dyn Error + Send + Sync>> {
    let Some(state) = repository.get_documentation_analysis_state(&source.id)? else {
        return Ok(false);
    };
    let metadata_summary = bounded_metadata_summary(
        repository,
        &source.detected_application_id,
        MAX_METADATA_CHARS,
    )?;
    let index = crate::document_knowledge::ensure_document_index_for_source(
        repository,
        source,
        Some(application),
    )?;
    let content_hash = crate::document_knowledge::source_analysis_content_hash(
        source,
        &index.chunks,
        &metadata_summary,
    );

    Ok(state.status == "succeeded"
        && state.source_content_hash == content_hash
        && state.extraction_model == CAPABILITY_EXTRACTION_MODEL_ID
        && state.embedding_model == CAPABILITY_EMBEDDING_MODEL_ID)
}

fn preview_ocr_curated_evidence_count(
    repository: &Repository,
    preview_id: &str,
) -> Result<usize, Box<dyn Error + Send + Sync>> {
    Ok(repository
        .list_capability_evidence(preview_id)?
        .iter()
        .filter(|evidence| {
            evidence.capability_id == "image.ocr"
                && evidence.source_type == "curated_catalog"
                && evidence.source_reference == "application_capabilities:macos-preview:image.ocr"
                && evidence.inference_method == "curated"
        })
        .count())
}

fn runtime_database_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
}
