// File overview: Tests capability discovery, evidence validation, semantic retrieval, and dynamic capability behavior.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use crate::candidate_resolution;
use crate::database::models::{
    ApplicationMetadataRecord, CapabilityEmbeddingRecord, CapabilityEvidenceRecord,
    CapabilityExampleRecord, CapabilityLocalizationRecord, CapabilityRecord,
    DetectedApplicationRecord, DocumentationAnalysisRecord, DocumentationSourceRecord,
};
use crate::database::{seed_initial_data, DatabaseResult, Repository};
use crate::keyword_intent_engine::{
    IntentClassificationStatus, IntentExample, KeywordIntentEngine, UNKNOWN_CONFIDENCE_THRESHOLD,
};
use crate::local_ai::{LocalModelProviderError, KEYWORD_FALLBACK_INTENT_METHOD};
use crate::query_normalization::normalize_query;
use crate::recommendation_ranking;

use super::*;

const PLATFORM: &str = "macos";

#[test]
fn extraction_response_returns_structured_source_proposals() -> CapabilityDiscoveryResult<()> {
    let response = parse_extraction_response(
        r#"{"proposals":[{"name":"Extract text from images","description":"Recognize text in image files.","evidenceSummary":"The help page says recognized text can be copied from an image.","sourceId":"docs-preview"}]}"#,
        "docs-preview",
        None,
    )?;

    assert_eq!(response.proposals.len(), 1);
    assert_eq!(response.proposals[0].name, "Extract text from images");
    assert_eq!(response.proposals[0].source_id, "docs-preview");
    assert!(response.proposals[0]
        .evidence_summary
        .contains("recognized text"));

    Ok(())
}

#[test]
fn extraction_rejects_model_assigned_persistent_ids() {
    let error = parse_extraction_response(
            r#"{"proposals":[{"id":"image.ocr","name":"Extract text from images","description":"Recognize text in image files.","evidenceSummary":"OCR text is supported.","sourceId":"docs-preview"}]}"#,
            "docs-preview",
            None,
        )
        .expect_err("provider JSON with model-assigned id should be rejected");

    assert!(matches!(
        error,
        CapabilityDiscoveryError::InvalidProviderResponse { .. }
    ));
}

#[test]
fn proposal_source_id_must_match_documentation_source() -> CapabilityDiscoveryResult<()> {
    let response = parse_extraction_response(
        r#"{"proposals":[{"name":"Extract text from images","description":"Recognize text in image files.","evidenceSummary":"OCR text is supported.","sourceId":"wrong-source"}]}"#,
        "docs-preview",
        None,
    )?;

    assert!(response.proposals.is_empty());

    Ok(())
}

#[test]
fn evaluation_dataset_is_not_needed_for_runtime_discovery(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = repository_with_capabilities_only(&["image.ocr"])?;
    assert_eq!(repository.count_capability_examples()?, 0);
    insert_detected_application_with_documentation(
        &repository,
        "detected-audio",
        "Audio Notes",
        "docs-audio",
        "Audio Notes can transcribe spoken audio into editable text.",
    )?;
    let extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Transcribe audio",
            "Convert spoken audio into text.",
            "The source says spoken audio can be transcribed into editable text.",
            "docs-audio",
        )])]);
    let embedder = CountingEmbeddingProvider::default();

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &embedder,
        Some(1),
    )?;

    assert_eq!(summary.capabilities_created, 1);
    assert_eq!(repository.count_capability_examples()?, 0);
    assert_eq!(repository.count_capabilities_by_origin("discovered")?, 1);

    Ok(())
}

#[test]
fn near_duplicate_image_text_proposal_reuses_seeded_ocr_capability(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let proposal = proposal(
        "copy text from picture",
        "Recognize and copy textual content contained in photos.",
        "The source says text can be copied from a picture.",
        "docs-preview",
    );
    let resolution = canonicalize_capability_proposal(
        &repository,
        &proposal,
        &CountingEmbeddingProvider::default(),
    )?;

    assert_eq!(resolution.capability.id, "image.ocr");
    assert!(!resolution.created);
    assert_eq!(repository.count_capabilities()?, 12);

    Ok(())
}

#[test]
fn unrelated_proposal_creates_backend_owned_discovered_capability(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let proposal = proposal(
        "Transcribe audio",
        "Convert spoken audio into text.",
        "The source says spoken audio can be transcribed.",
        "docs-audio",
    );

    let resolution = canonicalize_capability_proposal(
        &repository,
        &proposal,
        &CountingEmbeddingProvider::default(),
    )?;

    assert!(resolution.created);
    assert!(resolution.capability.id.starts_with("discovered."));
    assert_ne!(resolution.capability.id, "Transcribe audio");
    assert_eq!(repository.count_capabilities_by_origin("discovered")?, 1);

    Ok(())
}

#[test]
fn seeded_capability_ids_remain_stable_after_dynamic_analysis(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-audio",
        "Audio Notes",
        "docs-audio",
        "Audio Notes can transcribe spoken audio into editable text.",
    )?;
    let extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Transcribe audio",
            "Convert spoken audio into text.",
            "The source says spoken audio can be transcribed.",
            "docs-audio",
        )])]);

    analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    let capability_ids = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<HashSet<_>>();

    assert!(capability_ids.contains("image.ocr"));
    assert!(capability_ids.contains("files.archive"));
    assert!(capability_ids.contains("pdf.merge"));
    assert_eq!(repository.count_capabilities_by_origin("seeded")?, 12);

    Ok(())
}

#[test]
fn unchanged_documentation_source_is_not_reanalyzed() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-preview",
        "Preview",
        "docs-preview",
        "Preview can recognize text in images and copy it.",
    )?;
    let extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The source says image text can be recognized.",
            "docs-preview",
        )])]);

    let first = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    let second = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;

    assert_eq!(first.sources_analyzed, 1);
    assert_eq!(second.sources_skipped, 1);
    assert_eq!(extractor.calls.get(), 1);

    Ok(())
}

#[test]
fn pending_sources_are_drained_in_bounded_batches() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-many-docs",
        "Many Docs",
        20,
    )?;
    let extractor = SequenceExtractor::with_responses(Vec::new());

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;
    let second = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_considered, 20);
    assert_eq!(summary.sources_analyzed, 20);
    assert_eq!(summary.analysis_batches, 3);
    assert_eq!(summary.max_batch_sources, 8);
    assert_eq!(extractor.calls.get(), 20);
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        20
    );
    assert_eq!(repository.count_capability_evidence()?, 20);
    assert_eq!(second.sources_skipped, 20);
    assert_eq!(second.sources_analyzed, 0);
    assert_eq!(second.analysis_batches, 0);
    assert_eq!(extractor.calls.get(), 20);
    assert_eq!(repository.count_capability_evidence()?, 20);

    Ok(())
}

#[test]
fn nine_pending_sources_continue_into_second_batch() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-nine-docs",
        "Nine Docs",
        9,
    )?;
    let extractor = SequenceExtractor::with_responses(Vec::new());

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_analyzed, 9);
    assert_eq!(summary.analysis_batches, 2);
    assert_eq!(summary.max_batch_sources, 8);
    assert_eq!(extractor.calls.get(), 9);

    Ok(())
}

#[test]
fn fresh_sources_do_not_consume_batch_quota() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-fresh-before-pending",
        "Fresh Before Pending",
        9,
    )?;
    for index in 0..8 {
        persist_fresh_documentation_analysis_state(
            &repository,
            "detected-fresh-before-pending",
            &format!("docs-detected-fresh-before-pending-{index:02}"),
        )?;
    }
    let extractor = SequenceExtractor::with_responses(Vec::new());

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_considered, 9);
    assert_eq!(summary.sources_skipped, 8);
    assert_eq!(summary.sources_analyzed, 1);
    assert_eq!(summary.analysis_batches, 1);
    assert_eq!(summary.max_batch_sources, 1);
    assert_eq!(extractor.calls.get(), 1);
    assert!(repository
        .get_documentation_analysis_state("docs-detected-fresh-before-pending-08")?
        .is_some_and(|state| state.status == "succeeded"));

    Ok(())
}

#[test]
fn all_fresh_sources_make_zero_model_calls() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-all-fresh",
        "All Fresh",
        9,
    )?;
    for index in 0..9 {
        persist_fresh_documentation_analysis_state(
            &repository,
            "detected-all-fresh",
            &format!("docs-detected-all-fresh-{index:02}"),
        )?;
    }
    let extractor = SequenceExtractor::with_responses(Vec::new());

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_considered, 9);
    assert_eq!(summary.sources_skipped, 9);
    assert_eq!(summary.sources_analyzed, 0);
    assert_eq!(summary.analysis_batches, 0);
    assert_eq!(extractor.calls.get(), 0);

    Ok(())
}

#[test]
fn failed_source_is_attempted_once_and_later_sources_continue(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-failed-then-pending",
        "Failed Then Pending",
        3,
    )?;
    let extractor = SequenceExtractor::with_responses(vec![FakeExtraction::Error("model timeout")]);

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_failed, 1);
    assert_eq!(summary.sources_analyzed, 2);
    assert_eq!(extractor.calls.get(), 3);
    assert_eq!(
        repository
            .get_documentation_analysis_state("docs-detected-failed-then-pending-00")?
            .map(|state| state.status),
        Some("failed".to_string())
    );
    assert_eq!(
        repository.count_documentation_analysis_states_by_status("succeeded")?,
        2
    );

    Ok(())
}

#[test]
fn targeted_application_analysis_reaches_new_source_despite_old_global_sources(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-old",
        "A Old Tool",
        "docs-old",
        "Old Tool can recognize text in images.",
    )?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-new",
        "Z New Tool",
        "docs-new",
        "New Tool can recognize text in images.",
    )?;
    let old_extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The old source says image text can be recognized.",
            "docs-old",
        )])]);
    analyze_dynamic_capabilities_for_detected_applications(
        &repository,
        PLATFORM,
        &["detected-old".to_string()],
        &old_extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    let new_extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The new source says image text can be recognized.",
            "docs-new",
        )])]);

    let summary = analyze_dynamic_capabilities_for_detected_applications(
        &repository,
        PLATFORM,
        &["detected-new".to_string()],
        &new_extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;

    assert_eq!(summary.sources_considered, 1);
    assert_eq!(summary.sources_analyzed, 1);
    assert_eq!(summary.sources_skipped, 0);
    assert_eq!(new_extractor.calls.get(), 1);

    Ok(())
}

#[test]
fn targeted_application_analysis_drains_more_than_one_batch_without_old_sources(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-old-many-docs",
        "A Old Many Docs",
        20,
    )?;
    insert_detected_application_with_documentation_sources(
        &repository,
        "detected-new-many-docs",
        "Z New Many Docs",
        9,
    )?;
    let extractor = SequenceExtractor::with_responses(Vec::new());

    let summary = analyze_dynamic_capabilities_for_detected_applications(
        &repository,
        PLATFORM,
        &["detected-new-many-docs".to_string()],
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(8),
    )?;

    assert_eq!(summary.sources_considered, 9);
    assert_eq!(summary.sources_analyzed, 9);
    assert_eq!(summary.analysis_batches, 2);
    assert_eq!(summary.max_batch_sources, 8);
    assert_eq!(extractor.calls.get(), 9);
    assert!(repository
        .get_documentation_analysis_state("docs-detected-old-many-docs-00")?
        .is_none());

    Ok(())
}

#[test]
fn changed_documentation_source_is_eligible_for_reanalysis(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (repository, path, _guard) = repository_with_file_documentation(
        "docs-preview-changed",
        "Preview can recognize text in images.",
    )?;
    let extractor = SequenceExtractor::with_responses(vec![
        FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The first source says image text can be recognized.",
            "docs-preview-changed",
        )]),
        FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The changed source says image text can be recognized.",
            "docs-preview-changed",
        )]),
    ]);

    analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    fs::write(
        &path,
        "Updated Preview help can recognize and copy text in images.",
    )?;
    reindex_documentation_source(&repository, "detected-preview", "docs-preview-changed")?;
    let second = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;

    assert_eq!(second.sources_analyzed, 1);
    assert_eq!(extractor.calls.get(), 2);

    Ok(())
}

#[test]
fn extraction_failure_preserves_previous_accepted_evidence(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (repository, path, _guard) = repository_with_file_documentation(
        "docs-preview-failure",
        "Preview can recognize text in images.",
    )?;
    let extractor = SequenceExtractor::with_responses(vec![
        FakeExtraction::Proposals(vec![proposal(
            "Extract text from images",
            "Recognize text contained in images.",
            "The source says image text can be recognized.",
            "docs-preview-failure",
        )]),
        FakeExtraction::Error("model timeout"),
    ]);

    analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    fs::write(
        &path,
        "Updated Preview OCR help says the app can recognize text in images.",
    )?;
    reindex_documentation_source(&repository, "detected-preview", "docs-preview-failure")?;
    let second = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;
    let evidence = repository.list_capability_evidence("detected-preview")?;
    let state = repository
        .get_documentation_analysis_state("docs-preview-failure")?
        .expect("failed analysis state should be recorded");

    assert_eq!(second.sources_failed, 1);
    assert!(evidence.iter().any(|record| {
        record.capability_id == "image.ocr"
            && record.inference_method == LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD
    }));
    assert_eq!(state.status, "failed");

    Ok(())
}

#[test]
fn capability_embeddings_are_cached() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = repository_with_capabilities_only(&["image.ocr"])?;
    let capabilities = repository.list_capabilities()?;
    let embedder = CountingEmbeddingProvider::default();

    let first = ensure_capability_embeddings(&repository, &capabilities, &embedder)?;
    let second = ensure_capability_embeddings(&repository, &capabilities, &embedder)?;

    assert_eq!(first.embeddings_written, 1);
    assert_eq!(second.embeddings_written, 0);
    assert_eq!(embedder.calls.get(), 1);

    Ok(())
}

#[test]
fn drop_embeddings_with_mismatched_dimension_keeps_only_matching_vectors() {
    let embeddings = vec![
        capability_embedding_fixture("a", vec![1.0, 0.0, 0.0, 0.0]),
        capability_embedding_fixture("b", vec![1.0, 0.0]),
        capability_embedding_fixture("c", vec![0.0, 1.0, 0.0, 0.0]),
    ];

    let kept = drop_embeddings_with_mismatched_dimension(embeddings, 4);
    let kept_ids = kept
        .iter()
        .map(|embedding| embedding.capability_id.as_str())
        .collect::<Vec<_>>();

    assert_eq!(kept_ids, vec!["a", "c"]);
}

#[test]
fn stale_dimension_embedding_is_excluded_instead_of_corrupting_scores(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let embedder = CountingEmbeddingProvider::default();

    // Populate real (4-dim, per `fixture_embedding`) embeddings for every
    // seeded capability, then corrupt one row's vector in place (keeping its
    // real `source_text_hash` so the cache-freshness check in
    // `ensure_capability_embeddings` does not just rewrite it), as if it had
    // been written by a provider with a different output dimension (e.g.
    // after a model swap that reused the same `embedding_model`/
    // `model_version` identifiers).
    ensure_capability_embeddings(&repository, &capabilities, &embedder)?;
    let cached = repository
        .get_capability_embedding(
            "image.ocr",
            CAPABILITY_EMBEDDING_MODEL_ID,
            CAPABILITY_EMBEDDING_MODEL_ID,
        )?
        .expect("image.ocr embedding was just written");
    repository.upsert_capability_embedding(&CapabilityEmbeddingRecord {
        embedding: vec![1.0, 0.0],
        ..cached
    })?;

    let matches = semantic_retrieve(
        &repository,
        &normalize_query("extract text from image"),
        &capabilities,
        &embedder,
    )?;

    assert!(
        !matches
            .iter()
            .any(|candidate| candidate.capability_id == "image.ocr"),
        "a capability with a dimension-mismatched stored embedding must not be scored"
    );
    assert!(
        !matches.is_empty(),
        "unrelated capabilities with valid embeddings must still be retrievable"
    );

    Ok(())
}

fn capability_embedding_fixture(
    capability_id: &str,
    embedding: Vec<f32>,
) -> CapabilityEmbeddingRecord {
    CapabilityEmbeddingRecord {
        capability_id: capability_id.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        embedding,
        source_text_hash: "fixture-hash".to_string(),
        updated_at: "2026-01-01 00:00:00".to_string(),
    }
}

#[test]
fn changed_canonical_capability_text_rebuilds_embedding() -> Result<(), Box<dyn Error + Send + Sync>>
{
    let repository = repository_with_capabilities_only(&["image.ocr"])?;
    let embedder = CountingEmbeddingProvider::default();
    let capabilities = repository.list_capabilities()?;

    ensure_capability_embeddings(&repository, &capabilities, &embedder)?;
    repository.upsert_capability(&CapabilityRecord {
        id: "image.ocr".to_string(),
        name: "Extract text from images".to_string(),
        description: "Recognize text in local image files.".to_string(),
    })?;
    let changed = repository.list_capabilities()?;
    let summary = ensure_capability_embeddings(&repository, &changed, &embedder)?;

    assert_eq!(summary.embeddings_written, 1);
    assert_eq!(embedder.calls.get(), 2);

    Ok(())
}

#[test]
fn localization_and_keyword_changes_are_folded_into_the_embedded_text(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = repository_with_capabilities_only(&["image.ocr"])?;
    let capabilities = repository.list_capabilities()?;
    let embedder = RecordingEmbeddingProvider::default();

    ensure_capability_embeddings(&repository, &capabilities, &embedder)?;
    assert!(
        !embedder
            .last_texts()
            .iter()
            .any(|text| text.contains("Розпізнати")),
        "no localization exists yet, so it should not appear in the embedded text"
    );

    // Per docs/os-derived-capability-catalog.md §5.3, a capability's
    // embedding must fold in every locale the OS ships and every keyword,
    // not just the canonical English name/description, so a query in a
    // locale the OS does not ship for *this* capability can still match via
    // vector similarity to a locale it does ship for a related capability.
    repository.upsert_capability_localization(&CapabilityLocalizationRecord {
        capability_id: "image.ocr".to_string(),
        locale: "uk".to_string(),
        name: "Розпізнати текст на зображенні".to_string(),
        description: "Розпізнає текст на локальних зображеннях.".to_string(),
    })?;
    let localized_summary = ensure_capability_embeddings(&repository, &capabilities, &embedder)?;

    assert_eq!(
        localized_summary.embeddings_written, 1,
        "adding a localization must invalidate the cached embedding"
    );
    assert!(embedder
        .last_texts()
        .iter()
        .any(|text| text.contains("Розпізнати текст на зображенні")));

    repository.upsert_capability_example(&CapabilityExampleRecord {
        id: "example-ocr-keyword".to_string(),
        capability_id: "image.ocr".to_string(),
        text: "сканувати".to_string(),
        language: "uk".to_string(),
    })?;
    let keyword_summary = ensure_capability_embeddings(&repository, &capabilities, &embedder)?;

    assert_eq!(
        keyword_summary.embeddings_written, 1,
        "adding a keyword must invalidate the cached embedding"
    );
    assert!(embedder
        .last_texts()
        .iter()
        .any(|text| text.contains("сканувати")));

    let stable_summary = ensure_capability_embeddings(&repository, &capabilities, &embedder)?;
    assert_eq!(
        stable_summary.cached_embeddings, 1,
        "an unchanged capability, localization, and keyword set should stay cached"
    );

    Ok(())
}

#[test]
fn semantic_search_returns_nearest_relevant_capabilities(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let matches = semantic_retrieve(
        &repository,
        &normalize_query("extract text from image"),
        &capabilities,
        &CountingEmbeddingProvider::default(),
    )?;

    assert_eq!(matches[0].capability_id, "image.ocr");
    assert!(matches[0].score >= UNKNOWN_CONFIDENCE_THRESHOLD);

    Ok(())
}

#[test]
fn low_semantic_relevance_returns_unknown_for_cooking_water_fixture(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("приготувати воду"),
        &capabilities,
        &keyword_engine,
        &LowRelevanceEmbeddingProvider,
        &RecordingResolver::returning(None),
    );

    assert_eq!(intent.status, IntentClassificationStatus::Unknown);
    assert_eq!(intent.capability_id, None);
    assert_ne!(intent.capability_id.as_deref(), Some("files.archive"));

    Ok(())
}

#[test]
fn semantic_shortlist_passed_to_resolver_contains_only_retrieved_candidates(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let resolver = RecordingResolver::returning(Some("pdf.merge"));
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("pdf pages"),
        &capabilities,
        &keyword_engine,
        &AmbiguousPdfEmbeddingProvider,
        &resolver,
    );
    let request = resolver
        .last_request
        .borrow()
        .clone()
        .expect("ambiguous semantic result should invoke resolver");
    let candidate_ids = request
        .candidates
        .iter()
        .map(|candidate| candidate.capability_id.as_str())
        .collect::<Vec<_>>();

    assert_eq!(intent.method, SEMANTIC_SHORTLIST_RESOLVER_METHOD);
    assert!(candidate_ids.contains(&"pdf.merge"));
    assert!(candidate_ids.contains(&"pdf.split"));
    assert!(candidate_ids.len() <= 5);
    assert!(!candidate_ids.contains(&"files.archive"));

    Ok(())
}

#[test]
fn qwen_shortlist_resolver_may_return_null() -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("pdf pages"),
        &capabilities,
        &keyword_engine,
        &AmbiguousPdfEmbeddingProvider,
        &RecordingResolver::returning(None),
    );

    assert_eq!(intent.method, SEMANTIC_SHORTLIST_RESOLVER_METHOD);
    assert_eq!(intent.status, IntentClassificationStatus::Unknown);
    assert_eq!(intent.capability_id, None);

    Ok(())
}

#[test]
fn vague_queries_do_not_bind_to_noisy_discovered_catalog(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = noisy_discovered_catalog_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let resolver = RecordingResolver::returning(Some("discovered.multi_word_search"));

    for query in [
        "test",
        "hello",
        "app",
        "do something",
        "help",
        "database",
        "quick search",
    ] {
        let intent = classify_intent_with_semantic_retrieval(
            &repository,
            &normalize_query(query),
            &capabilities,
            &keyword_engine,
            &NoisyCatalogEmbeddingProvider,
            &resolver,
        );

        assert_eq!(
            intent.status,
            IntentClassificationStatus::Unknown,
            "{query}"
        );
        assert_eq!(intent.capability_id, None, "{query}");
    }

    assert!(
        resolver.last_request.borrow().is_none(),
        "weak OOD queries should be rejected before Qwen shortlist resolution"
    );

    Ok(())
}

#[test]
fn specific_discovered_task_still_uses_semantic_fast_path(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = noisy_discovered_catalog_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let resolver = RecordingResolver::returning(None);
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("search objects in database"),
        &capabilities,
        &keyword_engine,
        &NoisyCatalogEmbeddingProvider,
        &resolver,
    );

    assert_eq!(intent.status, IntentClassificationStatus::Matched);
    assert_eq!(
        intent.capability_id.as_deref(),
        Some("discovered.search_objects")
    );
    assert_eq!(intent.method, SEMANTIC_INTENT_METHOD);
    assert!(resolver.last_request.borrow().is_none());

    Ok(())
}

#[test]
fn concise_action_query_is_not_rejected_only_for_being_one_token(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = noisy_discovered_catalog_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("archive"),
        &capabilities,
        &keyword_engine,
        &NoisyCatalogEmbeddingProvider,
        &RecordingResolver::returning(None),
    );

    assert_eq!(intent.status, IntentClassificationStatus::Matched);
    assert_eq!(intent.capability_id.as_deref(), Some("files.archive"));

    Ok(())
}

#[test]
fn concise_noun_query_is_not_rejected_for_lacking_a_hardcoded_action_word(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = noisy_discovered_catalog_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("objects"),
        &capabilities,
        &keyword_engine,
        &NoisyCatalogEmbeddingProvider,
        &RecordingResolver::returning(None),
    );

    assert_eq!(intent.status, IntentClassificationStatus::Matched);
    assert_eq!(
        intent.capability_id.as_deref(),
        Some("discovered.search_objects")
    );

    Ok(())
}

#[test]
fn discovered_capability_without_evidence_is_not_semantic_target(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    repository.upsert_capability_with_origin(
        &CapabilityRecord {
            id: "discovered.quick_search".to_string(),
            name: "Quick search".to_string(),
            description: "Quick search".to_string(),
        },
        DISCOVERED_CAPABILITY_ORIGIN,
    )?;
    let capabilities = repository.list_capabilities()?;
    let matches = semantic_retrieve(
        &repository,
        &normalize_query("quick search"),
        &capabilities,
        &NoisyCatalogEmbeddingProvider,
    )?;

    assert!(!matches
        .iter()
        .any(|candidate| candidate.capability_id == "discovered.quick_search"));

    Ok(())
}

#[test]
fn weak_title_only_proposal_is_rejected_without_removing_existing_evidence_on_failure(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-docs",
        "Docs",
        "docs-quick-search",
        "Licence Quick search Navigation index next previous Copyright documentation footer.",
    )?;
    let extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Quick search",
            "Quick search",
            "Quick search appears in the footer navigation.",
            "docs-quick-search",
        )])]);

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;

    assert_eq!(summary.sources_analyzed, 1);
    assert_eq!(summary.proposals, 1);
    assert_eq!(summary.evidence_records, 0);
    assert_eq!(repository.count_capabilities_by_origin("discovered")?, 0);
    assert_eq!(repository.count_capability_evidence()?, 0);

    Ok(())
}

#[test]
fn concise_name_with_substantive_evidence_is_accepted() -> Result<(), Box<dyn Error + Send + Sync>>
{
    let repository = seeded_repository()?;
    insert_detected_application_with_documentation(
        &repository,
        "detected-search",
        "Search Tool",
        "docs-search",
        "Search can find multiple words and show matches containing all words in the local document index.",
    )?;
    let extractor =
        SequenceExtractor::with_responses(vec![FakeExtraction::Proposals(vec![proposal(
            "Search",
            "Find matching documents by words.",
            "The source says search can find multiple words and show matching results.",
            "docs-search",
        )])]);

    let summary = analyze_dynamic_capabilities_for_platform(
        &repository,
        PLATFORM,
        &extractor,
        &CountingEmbeddingProvider::default(),
        Some(1),
    )?;

    assert_eq!(summary.evidence_records, 1);
    assert_eq!(repository.count_capability_evidence()?, 1);

    Ok(())
}

#[test]
fn shortlist_resolver_response_cannot_return_outside_shortlist() {
    let candidates = vec![SemanticCapabilityMatch {
        capability_id: "pdf.merge".to_string(),
        name: "Merge PDFs".to_string(),
        description: "Combine PDF files.".to_string(),
        score: 0.72,
    }];
    let error =
        parse_shortlist_resolver_response(r#"{"capabilityId":"files.archive"}"#, &candidates, None)
            .expect_err("resolver output outside shortlist should be rejected");

    assert!(matches!(
        error,
        CapabilityDiscoveryError::InvalidProviderResponse { .. }
    ));
}

#[test]
fn semantic_infrastructure_failure_uses_keyword_fallback(
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository, &capabilities)?;
    let intent = classify_intent_with_semantic_retrieval(
        &repository,
        &normalize_query("Unpack this zip archive"),
        &capabilities,
        &keyword_engine,
        &FailingEmbeddingProvider,
        &RecordingResolver::returning(None),
    );

    assert_eq!(intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
    assert_eq!(intent.capability_id.as_deref(), Some("files.archive"));

    Ok(())
}

#[test]
fn candidate_resolver_still_requires_persisted_evidence() -> Result<(), Box<dyn Error + Send + Sync>>
{
    let repository = seeded_repository()?;
    repository.upsert_detected_application(&detected_application("detected-preview", "Preview"))?;

    let candidates = candidate_resolution::resolve_candidates(&repository, PLATFORM, "image.ocr")?;

    assert!(candidates.is_empty());

    Ok(())
}

#[test]
fn ranking_is_independent_of_semantic_score() {
    let candidates = vec![
        recommendation_candidate("candidate-weak", "Weak Tool", 0.6),
        recommendation_candidate("candidate-strong", "Strong Tool", 0.9),
    ];

    let ranked = recommendation_ranking::rank_candidates("image.ocr", candidates);

    assert_eq!(
        ranked[0].candidate.detected_application.id,
        "candidate-strong"
    );
    assert!(ranked[0].ranking_score > ranked[1].ranking_score);
}

#[derive(Clone, Debug)]
enum FakeExtraction {
    Proposals(Vec<CapabilityProposal>),
    Error(&'static str),
}

struct SequenceExtractor {
    responses: RefCell<VecDeque<FakeExtraction>>,
    calls: Cell<usize>,
}

impl SequenceExtractor {
    fn with_responses(responses: Vec<FakeExtraction>) -> Self {
        Self {
            responses: RefCell::new(VecDeque::from(responses)),
            calls: Cell::new(0),
        }
    }
}

impl CapabilityExtractionProvider for SequenceExtractor {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> CapabilityDiscoveryResult<CapabilityExtractionResponse> {
        self.calls.set(self.calls.get() + 1);
        match self.responses.borrow_mut().pop_front() {
            Some(FakeExtraction::Proposals(proposals)) => Ok(CapabilityExtractionResponse {
                proposals,
                metrics: None,
            }),
            Some(FakeExtraction::Error(message)) => Err(CapabilityDiscoveryError::Provider(
                LocalModelProviderError::Timeout {
                    operation: message.to_string(),
                },
            )),
            None => Ok(CapabilityExtractionResponse {
                proposals: vec![proposal(
                    "Extract text from images",
                    "Recognize text contained in images.",
                    "The source says text can be recognized.",
                    &request.documentation_source.id,
                )],
                metrics: None,
            }),
        }
    }
}

#[derive(Default)]
struct CountingEmbeddingProvider {
    calls: Cell<usize>,
}

impl CapabilityEmbeddingProvider for CountingEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        self.calls.set(self.calls.get() + 1);
        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings: request
                .texts
                .iter()
                .map(|text| fixture_embedding(text))
                .collect(),
            elapsed_ms: 1,
        })
    }
}

/// Like `CountingEmbeddingProvider`, but also records the texts of the most
/// recent `embed_texts` call, so a test can assert on exactly what got
/// embedded (e.g. that localized text/keywords were folded in) rather than
/// only on the resulting vector.
#[derive(Default)]
struct RecordingEmbeddingProvider {
    last_texts: RefCell<Vec<String>>,
}

impl RecordingEmbeddingProvider {
    fn last_texts(&self) -> Vec<String> {
        self.last_texts.borrow().clone()
    }
}

impl CapabilityEmbeddingProvider for RecordingEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        *self.last_texts.borrow_mut() = request.texts.clone();

        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings: request
                .texts
                .iter()
                .map(|text| fixture_embedding(text))
                .collect(),
            elapsed_ms: 1,
        })
    }
}

struct LowRelevanceEmbeddingProvider;

impl CapabilityEmbeddingProvider for LowRelevanceEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        let is_query = request.texts.len() == 1 && request.texts[0].contains("приготувати");
        let embeddings = request
            .texts
            .iter()
            .map(|text| {
                if is_query {
                    vec![0.0, 0.0, 0.0, 0.0]
                } else {
                    fixture_embedding(text)
                }
            })
            .collect();

        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings,
            elapsed_ms: 1,
        })
    }
}

struct AmbiguousPdfEmbeddingProvider;

impl CapabilityEmbeddingProvider for AmbiguousPdfEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings: request
                .texts
                .iter()
                .map(|text| {
                    let normalized = text.to_ascii_lowercase();
                    if normalized.contains("merge pdf") || normalized.contains("merge pdfs") {
                        vec![1.0, 0.0, 0.0]
                    } else if normalized.contains("split a pdf") || normalized.contains("split pdf")
                    {
                        vec![0.996, 0.004, 0.0]
                    } else if normalized.contains("pdf pages") {
                        vec![1.0, 0.0, 0.0]
                    } else {
                        vec![0.0, 0.0, 1.0]
                    }
                })
                .collect(),
            elapsed_ms: 1,
        })
    }
}

struct NoisyCatalogEmbeddingProvider;

impl CapabilityEmbeddingProvider for NoisyCatalogEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        Ok(CapabilityEmbeddingBatch {
            model_version: request.model_id,
            embeddings: request
                .texts
                .iter()
                .map(|text| noisy_catalog_embedding(text))
                .collect(),
            elapsed_ms: 1,
        })
    }
}

struct FailingEmbeddingProvider;

impl CapabilityEmbeddingProvider for FailingEmbeddingProvider {
    fn embed_texts(
        &self,
        _request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        Err(CapabilityDiscoveryError::EmbeddingUnavailable {
            message: "embedding fixture unavailable".to_string(),
        })
    }
}

struct RecordingResolver {
    result: Option<String>,
    last_request: RefCell<Option<SemanticShortlistResolverRequest>>,
}

impl RecordingResolver {
    fn returning(result: Option<&str>) -> Self {
        Self {
            result: result.map(str::to_string),
            last_request: RefCell::new(None),
        }
    }
}

impl SemanticShortlistResolverProvider for RecordingResolver {
    fn resolve_semantic_shortlist(
        &self,
        request: SemanticShortlistResolverRequest,
    ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
        *self.last_request.borrow_mut() = Some(request);
        Ok(SemanticShortlistResolverResponse {
            capability_id: self.result.clone(),
            metrics: None,
        })
    }
}

fn fixture_embedding(text: &str) -> Vec<f32> {
    let normalized = text.to_ascii_lowercase();

    if normalized.contains("extract text")
        || normalized.contains("recognize text")
        || normalized.contains("recognize readable text")
        || normalized.contains("copy text")
    {
        return vec![1.0, 0.0, 0.0, 0.0];
    }

    if normalized.contains("archive") || normalized.contains("zip") {
        return vec![0.0, 1.0, 0.0, 0.0];
    }

    if normalized.contains("transcribe audio") || normalized.contains("spoken audio") {
        return vec![0.0, 0.0, 1.0, 0.0];
    }

    if (normalized.contains("merge") || normalized.contains("combine"))
        && normalized.contains("pdf")
    {
        return vec![0.0, 0.0, 0.0, 1.0];
    }

    vec![0.02, 0.02, 0.02, 0.02]
}

fn noisy_catalog_embedding(text: &str) -> Vec<f32> {
    let normalized = text.to_ascii_lowercase();

    if normalized.contains("search objects")
        || normalized.contains("objects in database")
        || normalized.contains("database using the")
        || normalized == "objects"
    {
        return vec![0.0, 1.0, 0.0, 0.0, 0.0];
    }

    if normalized.contains("archive") || normalized.contains("zip") {
        return vec![0.0, 0.0, 1.0, 0.0, 0.0];
    }

    if normalized.contains("quick search")
        || normalized.contains("multi word search")
        || normalized.contains("query tool")
        || normalized == "test"
        || normalized == "hello"
        || normalized == "do something"
        || normalized == "help"
        || normalized == "app"
        || normalized == "database"
    {
        // A meaningless/vague query carries no real semantic signal, so
        // give it a zero vector: `dot_product` then scores it 0 against
        // every capability, regardless of which one-hot bucket that
        // capability happens to land in. (Any nonzero one-hot position
        // here would risk an accidental collision with one of
        // `fixture_embedding`'s unrelated one-hot buckets once
        // `dot_product` zips vectors of different lengths together.)
        return vec![0.0, 0.0, 0.0, 0.0, 0.0];
    }

    fixture_embedding(text)
}

fn seeded_repository() -> DatabaseResult<Repository> {
    let repository = Repository::open_in_memory()?;
    seed_initial_data(&repository)?;

    Ok(repository)
}

fn repository_with_capabilities_only(ids: &[&str]) -> DatabaseResult<Repository> {
    let repository = Repository::open_in_memory()?;

    for id in ids {
        repository.upsert_capability(&CapabilityRecord {
            id: (*id).to_string(),
            name: capability_name(id),
            description: capability_description(id),
        })?;
    }

    Ok(repository)
}

fn noisy_discovered_catalog_repository() -> DatabaseResult<Repository> {
    let repository = seeded_repository()?;
    repository
        .upsert_detected_application(&detected_application("detected-pgadmin", "pgAdmin 4"))?;

    for (id, name, description) in [
        ("discovered.quick_search", "Quick search", "Quick search"),
        (
            "discovered.multi_word_search",
            "Multi-word Search",
            "Search can find multiple words and show matches containing all words.",
        ),
        (
            "discovered.change_password_in_app",
            "Change Password in App",
            "Allow changing user password without leaving the app.",
        ),
        (
            "discovered.database_size_in_mb",
            "Database size in MB",
            "Displays the size of the selected database in megabytes.",
        ),
        (
            "discovered.help_menu_access",
            "Help Menu Access",
            "Open Help Menu to access online help documents.",
        ),
        (
            "discovered.search_objects",
            "Search Objects",
            "Search for objects in a database using the Search objects feature.",
        ),
    ] {
        repository.upsert_capability_with_origin(
            &CapabilityRecord {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
            },
            DISCOVERED_CAPABILITY_ORIGIN,
        )?;
        repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
            id: format!("evidence-{id}"),
            detected_application_id: "detected-pgadmin".to_string(),
            capability_id: id.to_string(),
            source_type: "document_chunk".to_string(),
            source_reference: format!("source-{id}"),
            evidence_text: "Fixture document evidence.".to_string(),
            confidence: 0.72,
            inference_method: LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD.to_string(),
            collected_at: "2026-08-11 12:00:00".to_string(),
        })?;
    }

    Ok(repository)
}

fn keyword_engine(
    repository: &Repository,
    capabilities: &[CapabilityRecord],
) -> Result<KeywordIntentEngine, Box<dyn Error + Send + Sync>> {
    let examples = repository
        .list_capability_examples()?
        .into_iter()
        .map(IntentExample::from_capability_example_record)
        .collect::<Vec<_>>();

    Ok(KeywordIntentEngine::new(
        capabilities
            .iter()
            .map(|capability| capability.id.clone())
            .collect::<Vec<_>>(),
        examples,
    )?)
}

fn insert_detected_application_with_documentation(
    repository: &Repository,
    detected_application_id: &str,
    application_name: &str,
    source_id: &str,
    document_text: &str,
) -> DatabaseResult<()> {
    repository.upsert_detected_application(&DetectedApplicationRecord {
        name: application_name.to_string(),
        ..detected_application(detected_application_id, application_name)
    })?;
    repository.upsert_application_metadata(&ApplicationMetadataRecord {
        id: format!("metadata-{detected_application_id}"),
        detected_application_id: detected_application_id.to_string(),
        source_type: "info_plist".to_string(),
        metadata_key: "CFBundleName".to_string(),
        metadata_value: application_name.to_string(),
        collected_at: "2026-08-11 12:00:00".to_string(),
    })?;
    let source_reference = write_fixture_document(source_id, document_text)?;
    let source = DocumentationSourceRecord {
        id: source_id.to_string(),
        detected_application_id: detected_application_id.to_string(),
        source_type: "local_help".to_string(),
        source_reference,
        title: Some(format!("{application_name} Help")),
        collected_at: "2026-08-11 12:00:00".to_string(),
    };
    repository.upsert_documentation_source(&source)?;
    // Chunking now happens as part of the device-analysis scan step rather
    // than inside LLM analysis; fixtures must index the source themselves to
    // stand in for that step.
    crate::document_knowledge::ensure_document_index_for_source(repository, &source, None)?;

    Ok(())
}

fn insert_detected_application_with_documentation_sources(
    repository: &Repository,
    detected_application_id: &str,
    application_name: &str,
    source_count: usize,
) -> DatabaseResult<()> {
    repository.upsert_detected_application(&DetectedApplicationRecord {
        name: application_name.to_string(),
        ..detected_application(detected_application_id, application_name)
    })?;
    repository.upsert_application_metadata(&ApplicationMetadataRecord {
        id: format!("metadata-{detected_application_id}"),
        detected_application_id: detected_application_id.to_string(),
        source_type: "info_plist".to_string(),
        metadata_key: "CFBundleName".to_string(),
        metadata_value: application_name.to_string(),
        collected_at: "2026-08-11 12:00:00".to_string(),
    })?;

    for index in 0..source_count {
        let source_id = format!("docs-{detected_application_id}-{index:02}");
        let document_text = format!(
            "{application_name} documentation source {index} can recognize text in images."
        );
        let source_reference = write_fixture_document(&source_id, &document_text)?;
        let source = DocumentationSourceRecord {
            id: source_id.clone(),
            detected_application_id: detected_application_id.to_string(),
            source_type: "local_help".to_string(),
            source_reference,
            title: Some(format!("{application_name} Help {index}")),
            collected_at: "2026-08-11 12:00:00".to_string(),
        };
        repository.upsert_documentation_source(&source)?;
        // Chunking now happens as part of the device-analysis scan step
        // rather than inside LLM analysis; fixtures must index the source
        // themselves to stand in for that step.
        crate::document_knowledge::ensure_document_index_for_source(repository, &source, None)?;
    }

    Ok(())
}

fn persist_fresh_documentation_analysis_state(
    repository: &Repository,
    detected_application_id: &str,
    source_id: &str,
) -> CapabilityDiscoveryResult<()> {
    let source = repository
        .list_documentation_sources(detected_application_id)?
        .into_iter()
        .find(|source| source.id == source_id)
        .expect("fixture source should exist");
    let metadata_summary = super::document_text::bounded_metadata_summary(
        repository,
        detected_application_id,
        super::constants::MAX_METADATA_CHARS,
    )?;
    let application = repository
        .list_persisted_detected_applications_for_platform(PLATFORM)?
        .into_iter()
        .find(|application| application.detected_application.id == detected_application_id)
        .expect("fixture detected application should exist");
    let chunks = crate::document_knowledge::ensure_document_index_for_source(
        repository,
        &source,
        Some(&application.detected_application),
    )?
    .chunks;
    let content_hash = crate::document_knowledge::source_analysis_content_hash(
        &source,
        &chunks,
        &metadata_summary,
    );

    repository.upsert_documentation_analysis_state(&DocumentationAnalysisRecord {
        documentation_source_id: source.id,
        detected_application_id: detected_application_id.to_string(),
        source_content_hash: content_hash,
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        status: "succeeded".to_string(),
        error: None,
        analyzed_at: "2026-08-11 13:00:00".to_string(),
        proposal_count: 1,
        evidence_count: 1,
    })?;

    Ok(())
}

fn write_fixture_document(source_id: &str, content: &str) -> DatabaseResult<String> {
    let directory = std::env::temp_dir().join(format!(
        "local-tool-recommender-discovery-fixtures-{}",
        std::process::id()
    ));
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{}.txt", safe_fixture_file_name(source_id)));
    fs::write(&path, meaningful_fixture_text(content))?;

    Ok(path.to_string_lossy().to_string())
}

fn repository_with_file_documentation(
    source_id: &str,
    content: &str,
) -> Result<(Repository, PathBuf, TempDirGuard), Box<dyn Error + Send + Sync>> {
    let repository = seeded_repository()?;
    let directory = std::env::temp_dir().join(format!(
        "local-tool-recommender-discovery-test-{}",
        stable_hash(source_id)
    ));
    fs::create_dir_all(&directory)?;
    let path = directory.join("help.txt");
    fs::write(&path, meaningful_fixture_text(content))?;
    repository.upsert_detected_application(&detected_application("detected-preview", "Preview"))?;
    let source = DocumentationSourceRecord {
        id: source_id.to_string(),
        detected_application_id: "detected-preview".to_string(),
        source_type: "local_help".to_string(),
        source_reference: path.to_string_lossy().to_string(),
        title: Some("Preview Help".to_string()),
        collected_at: "2026-08-11 12:00:00".to_string(),
    };
    repository.upsert_documentation_source(&source)?;
    // Chunking now happens as part of the device-analysis scan step rather
    // than inside LLM analysis; fixtures must index the source themselves to
    // stand in for that step.
    crate::document_knowledge::ensure_document_index_for_source(&repository, &source, None)?;

    Ok((repository, path, TempDirGuard { directory }))
}

/// Re-indexes a documentation source in place, standing in for the
/// device-analysis rescan that now owns chunking (see
/// `document_knowledge::ensure_document_index_for_applications`). Tests that
/// change a fixture file's content after the first analysis pass must call
/// this before the next analysis pass, since analysis itself no longer
/// re-chunks on read.
fn reindex_documentation_source(
    repository: &Repository,
    detected_application_id: &str,
    source_id: &str,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let source = repository
        .list_documentation_sources(detected_application_id)?
        .into_iter()
        .find(|source| source.id == source_id)
        .expect("fixture source should exist");

    crate::document_knowledge::ensure_document_index_for_source(repository, &source, None)?;

    Ok(())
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

struct TempDirGuard {
    directory: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn detected_application(id: &str, name: &str) -> DetectedApplicationRecord {
    DetectedApplicationRecord {
        id: id.to_string(),
        application_id: None,
        identifier: Some(format!("com.example.{id}")),
        match_method: "unmatched".to_string(),
        name: name.to_string(),
        path: format!("/Applications/{name}.app"),
        version: Some("1.0".to_string()),
        platform: PLATFORM.to_string(),
        detected_at: "2026-08-11 12:00:00".to_string(),
    }
}

fn proposal(
    name: &str,
    description: &str,
    evidence_summary: &str,
    source_id: &str,
) -> CapabilityProposal {
    CapabilityProposal {
        name: name.to_string(),
        description: description.to_string(),
        evidence_summary: evidence_summary.to_string(),
        source_id: source_id.to_string(),
    }
}

fn capability_name(id: &str) -> String {
    match id {
        "image.ocr" => "Extract text from an image".to_string(),
        "files.archive" => "Create or extract archives".to_string(),
        "pdf.merge" => "Merge PDFs".to_string(),
        "pdf.split" => "Split a PDF".to_string(),
        _ => id.to_string(),
    }
}

fn capability_description(id: &str) -> String {
    match id {
        "image.ocr" => "Recognize readable text from an image file.".to_string(),
        "files.archive" => "Create compressed archives or extract archived files.".to_string(),
        "pdf.merge" => "Combine multiple PDF files or pages into one document.".to_string(),
        "pdf.split" => "Extract pages or split a PDF into smaller documents.".to_string(),
        _ => format!("{id} capability"),
    }
}

fn recommendation_candidate(
    id: &str,
    name: &str,
    confidence: f64,
) -> candidate_resolution::RecommendationCandidate {
    let evidence = candidate_resolution::CandidateEvidence {
        id: format!("evidence-{id}"),
        detected_application_id: id.to_string(),
        capability_id: "image.ocr".to_string(),
        source_type: "documentation".to_string(),
        source_reference: format!("source-{id}"),
        evidence_text: "Fixture evidence.".to_string(),
        confidence,
        inference_method: "documentation_rule".to_string(),
        collected_at: "2026-08-11 12:00:00".to_string(),
    };

    candidate_resolution::RecommendationCandidate {
        detected_application: candidate_resolution::CandidateDetectedApplication {
            id: id.to_string(),
            application_id: None,
            identifier: None,
            match_method: "unmatched".to_string(),
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: None,
            platform: PLATFORM.to_string(),
            detected_at: "2026-08-11 12:00:00".to_string(),
        },
        catalog_application: None,
        capability_id: "image.ocr".to_string(),
        evidence: vec![evidence.clone()],
        strongest_evidence: evidence,
        system_tool: false,
        launch_availability: candidate_resolution::CandidateLaunchAvailability {
            status: candidate_resolution::CandidateLaunchAvailabilityStatus::Unknown,
            reason: "fixture".to_string(),
        },
    }
}
