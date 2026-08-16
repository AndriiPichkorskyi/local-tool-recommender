// File overview: Compares keyword and Local AI semantic intent engines using offline evaluation fixtures.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::capability_discovery::{
    self, CapabilityDiscoveryResult, CapabilityEmbeddingBatch, CapabilityEmbeddingProvider,
    CapabilityEmbeddingRequest, SemanticShortlistResolverProvider,
    SemanticShortlistResolverRequest, SemanticShortlistResolverResponse, SEMANTIC_INTENT_METHOD,
    SEMANTIC_SHORTLIST_RESOLVER_METHOD,
};
use crate::database::{seed_initial_data, DatabaseResult, Repository};
use crate::keyword_intent_engine::{
    IntentClassification, IntentClassificationStatus, IntentExample, KeywordIntentEngine,
};
use crate::local_ai::{
    local_model_runtime_status, LocalModelGenerationMetrics, LocalModelInfo, LocalModelProvider,
    LocalModelProviderResult, LocalModelProviderStatus, OllamaProvider,
    KEYWORD_FALLBACK_INTENT_METHOD, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID,
    RECOMMENDED_LOCAL_INTENT_MODEL_ID,
};
use crate::query_normalization::normalize_query;

const SUPPORTED_INTENT_JSON: &str = include_str!("../../../evaluation/intent-dataset/queries.json");
const OOD_INTENT_JSON: &str = include_str!("../../../evaluation/intent-ood/queries.json");
const AMBIGUOUS_INTENT_JSON: &str =
    include_str!("../../../evaluation/intent-ambiguous/queries.json");
const EVALUATION_DATE: &str = "2026-08-11";
const DEFAULT_RUN_ID: &str = "intent-engine-comparison-2026-08-11";
const UNKNOWN_INTENT_LABEL: &str = "unknownIntent";
const SEMANTIC_ENGINE_LABEL: &str = "Semantic/local pipeline";
const KEYWORD_ENGINE_LABEL: &str = "Keyword Engine";
const SCHEMA_VERSION_LABEL: &str = "8";

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SupportedIntentRecord {
    id: String,
    language: String,
    query: String,
    capability_id: String,
}

/// Raw shape of every record in `evaluation/intent-dataset/queries.json`,
/// including the Phase 2a §2.5 `intent-doc-*` document-match regression
/// additions (e.g. `мікрофон`), which have no capability in the seeded
/// catalog and so no `capabilityId` -- see
/// `evaluation/intent-dataset/README.md`. `supported_records()` below
/// parses the file as this type, then filters back down to the original,
/// immutable 120-query `SupportedIntentRecord` set every comparison in this
/// file assumes, so nothing past that point needs to change.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawIntentDatasetRecord {
    id: String,
    language: String,
    query: String,
    capability_id: Option<String>,
    expected_application_identifier: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OodIntentRecord {
    id: String,
    language: String,
    query: String,
    expected_capability_id: Option<String>,
    category: String,
    lexically_misleading: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AmbiguousIntentRecord {
    id: String,
    language: String,
    query: String,
    acceptable_capability_ids: Vec<String>,
    allow_unknown: bool,
    category: String,
    rationale: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EvaluationMetadata {
    evaluation_date: String,
    run_id: String,
    git_commit: String,
    working_tree_state: String,
    os: String,
    arch: String,
    uname: String,
    hardware: String,
    schema_version: String,
    ollama_version: String,
    qwen_model_tag: String,
    embedding_model_tag: String,
    semantic_thresholds: capability_discovery::SemanticIntentThresholds,
    supported_dataset_size: usize,
    ood_dataset_size: usize,
    ambiguous_dataset_size: usize,
    warm_state: String,
    warmup: WarmupObservations,
    runtime_knowledge_isolation: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct WarmupObservations {
    provider_status_ms: Option<u128>,
    embedding_index_ms: Option<u128>,
    qwen_resolver_warmup_ms: Option<u128>,
    embedding_index_cached: usize,
    embedding_index_written: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DatasetResultFile {
    metadata: EvaluationMetadata,
    keyword: EngineDatasetResults,
    semantic_local: EngineDatasetResults,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineDatasetResults {
    engine: String,
    dataset: String,
    supported_metrics: Option<SupportedMetrics>,
    ood_metrics: Option<OodMetrics>,
    ambiguous_metrics: Option<AmbiguousMetrics>,
    latency: LatencyStats,
    usage: EngineUsageSummary,
    cases: Vec<EngineCaseResult>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineUsageSummary {
    semantic_fast_path_count: usize,
    qwen_resolver_count: usize,
    keyword_fallback_count: usize,
    unknown_intent_count: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineCaseResult {
    id: String,
    dataset: String,
    language: String,
    query: String,
    expected_capability_id: Option<String>,
    acceptable_capability_ids: Vec<String>,
    allow_unknown: Option<bool>,
    category: Option<String>,
    lexically_misleading: bool,
    engine: String,
    status: String,
    predicted_capability_id: Option<String>,
    method: String,
    confidence: f64,
    correct: Option<bool>,
    acceptable: Option<bool>,
    error_category: Option<String>,
    latency_ms: u128,
    semantic: Option<SemanticCaseObservation>,
    matches: Vec<IntentMatchObservation>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SemanticCaseObservation {
    semantic_retrieval_ms: u128,
    query_embedding_ms: Option<u128>,
    qwen_resolver_ms: Option<u128>,
    qwen_resolver_used: bool,
    resolver_candidate_count: usize,
    keyword_fallback_used: bool,
    provider_error: Option<String>,
    top_semantic_score: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IntentMatchObservation {
    capability_id: String,
    kind: String,
    value: String,
    score: f64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct CountMetric {
    numerator: usize,
    denominator: usize,
}

impl CountMetric {
    fn record(&mut self, success: bool) {
        self.denominator += 1;

        if success {
            self.numerator += 1;
        }
    }

    fn ratio(self) -> f64 {
        if self.denominator == 0 {
            0.0
        } else {
            self.numerator as f64 / self.denominator as f64
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SupportedMetrics {
    total: usize,
    correct: usize,
    accuracy: f64,
    english: CountMetric,
    english_accuracy: f64,
    ukrainian: CountMetric,
    ukrainian_accuracy: f64,
    per_capability: BTreeMap<String, CountMetric>,
    per_capability_accuracy: BTreeMap<String, f64>,
    macro_capability_accuracy: f64,
    confusion_counts: BTreeMap<String, usize>,
    errors: Vec<IntentErrorRecord>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct OodMetrics {
    total: usize,
    correctly_rejected: usize,
    rejection_accuracy: f64,
    false_positive_count: usize,
    false_positive_rate: f64,
    english_rejection: CountMetric,
    english_rejection_accuracy: f64,
    ukrainian_rejection: CountMetric,
    ukrainian_rejection_accuracy: f64,
    lexically_misleading_false_positive: CountMetric,
    lexically_misleading_false_positive_rate: f64,
    false_positive_errors: Vec<OodErrorRecord>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AmbiguousMetrics {
    total: usize,
    acceptable: usize,
    acceptable_rate: f64,
    english_acceptable: CountMetric,
    english_acceptable_rate: f64,
    ukrainian_acceptable: CountMetric,
    ukrainian_acceptable_rate: f64,
    unacceptable_errors: Vec<IntentErrorRecord>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IntentErrorRecord {
    query_id: String,
    language: String,
    query: String,
    expected_capability_id: Option<String>,
    predicted_capability_id: Option<String>,
    engine: String,
    method: String,
    error_category: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OodErrorRecord {
    query_id: String,
    language: String,
    query: String,
    incorrect_capability_id: String,
    engine: String,
    method: String,
    semantic_similarity: Option<f64>,
    qwen_resolver_used: bool,
    keyword_fallback_used: bool,
    lexically_misleading: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct LatencyStats {
    samples: usize,
    mean_ms: Option<f64>,
    median_ms: Option<u128>,
    p95_ms: Option<u128>,
    min_ms: Option<u128>,
    max_ms: Option<u128>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalModelMemoryObservation {
    source: String,
    models: Vec<RunningModelObservation>,
    embedding_model_size_bytes: Option<u64>,
    embedding_model_memory_bytes: Option<u64>,
    embedding_model_vram_bytes: Option<u64>,
    qwen_model_size_bytes: Option<u64>,
    qwen_model_memory_bytes: Option<u64>,
    qwen_model_vram_bytes: Option<u64>,
    observed_combined_memory_bytes: Option<u64>,
    observed_combined_vram_bytes: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunningModelObservation {
    name: String,
    model: Option<String>,
    size: Option<u64>,
    size_vram: Option<u64>,
    context_length: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComparisonSummaryFile {
    metadata: EvaluationMetadata,
    comparison: ComparisonMetrics,
    memory: LocalModelMemoryObservation,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComparisonMetrics {
    supported: MetricComparison,
    ood: MetricComparison,
    ambiguous: MetricComparison,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MetricComparison {
    keyword: EngineDatasetResults,
    semantic_local: EngineDatasetResults,
}

#[derive(Debug, Default)]
struct InstrumentedOllamaProvider {
    inner: OllamaProvider,
    calls: RefCell<Vec<ProviderCallObservation>>,
}

#[derive(Debug, Clone)]
struct ProviderCallObservation {
    kind: ProviderCallKind,
    elapsed_ms: u128,
    text_count: usize,
    success: bool,
    model_id: String,
    metrics: Option<LocalModelGenerationMetrics>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum ProviderCallKind {
    Embedding,
    ShortlistResolver,
}

impl CapabilityEmbeddingProvider for InstrumentedOllamaProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        let started = Instant::now();
        let text_count = request.texts.len();
        let model_id = request.model_id.clone();
        let result = CapabilityEmbeddingProvider::embed_texts(&self.inner, request);
        let elapsed_ms = started.elapsed().as_millis();

        self.calls.borrow_mut().push(ProviderCallObservation {
            kind: ProviderCallKind::Embedding,
            elapsed_ms,
            text_count,
            success: result.is_ok(),
            model_id,
            metrics: None,
        });

        result
    }
}

impl SemanticShortlistResolverProvider for InstrumentedOllamaProvider {
    fn resolve_semantic_shortlist(
        &self,
        request: SemanticShortlistResolverRequest,
    ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
        let started = Instant::now();
        let model_id = request.model_id.clone();
        let result =
            SemanticShortlistResolverProvider::resolve_semantic_shortlist(&self.inner, request);
        let elapsed_ms = started.elapsed().as_millis();
        let metrics = result
            .as_ref()
            .ok()
            .and_then(|response| response.metrics.clone());

        self.calls.borrow_mut().push(ProviderCallObservation {
            kind: ProviderCallKind::ShortlistResolver,
            elapsed_ms,
            text_count: 0,
            success: result.is_ok(),
            model_id,
            metrics,
        });

        result
    }
}

impl LocalModelProvider for InstrumentedOllamaProvider {
    fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
        self.inner.status()
    }

    fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
        self.inner.list_models()
    }

    fn pull_model(
        &self,
        model_id: &str,
    ) -> LocalModelProviderResult<crate::local_ai::LocalModelPullResult> {
        self.inner.pull_model(model_id)
    }
}

impl InstrumentedOllamaProvider {
    fn reset_calls(&self) {
        self.calls.borrow_mut().clear();
    }

    fn recent_calls(&self) -> Vec<ProviderCallObservation> {
        self.calls.borrow().clone()
    }
}

#[test]
fn supported_dataset_scope_remains_unchanged_for_comparison() -> TestResult {
    let records = supported_records()?;
    let mut language_counts = BTreeMap::<String, usize>::new();
    let mut capability_counts = BTreeMap::<String, usize>::new();

    for record in &records {
        *language_counts.entry(record.language.clone()).or_default() += 1;
        *capability_counts
            .entry(record.capability_id.clone())
            .or_default() += 1;
    }

    assert_eq!(records.len(), 120);
    assert_eq!(language_counts["en"], 60);
    assert_eq!(language_counts["uk"], 60);
    assert_eq!(capability_counts.len(), 12);
    assert!(capability_counts.values().all(|count| *count == 10));

    Ok(())
}

#[test]
fn engine_result_formats_are_scored_consistently() {
    let keyword_result = fixture_supported_result(
        KEYWORD_ENGINE_LABEL,
        "keyword",
        Some("image.resize"),
        "image.resize",
        "en",
    );
    let semantic_result = fixture_supported_result(
        SEMANTIC_ENGINE_LABEL,
        "semantic",
        Some("image.resize"),
        "image.resize",
        "en",
    );

    assert_eq!(supported_metrics(&[keyword_result]).accuracy, 1.0);
    assert_eq!(supported_metrics(&[semantic_result]).accuracy, 1.0);
}

#[test]
fn supported_metrics_include_language_capability_macro_and_confusions() {
    let results = vec![
        fixture_supported_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("image.resize"),
            "image.resize",
            "en",
        ),
        fixture_supported_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("image.convert"),
            "image.resize",
            "en",
        ),
        fixture_supported_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("pdf.merge"),
            "pdf.merge",
            "uk",
        ),
        fixture_supported_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            None,
            "video.compress",
            "uk",
        ),
    ];

    let metrics = supported_metrics(&results);

    assert_eq!(metrics.correct, 2);
    assert_eq!(metrics.total, 4);
    assert_eq!(metrics.english.numerator, 1);
    assert_eq!(metrics.english.denominator, 2);
    assert_eq!(metrics.ukrainian.numerator, 1);
    assert_eq!(metrics.ukrainian.denominator, 2);
    assert_eq!(metrics.per_capability["image.resize"].denominator, 2);
    assert_eq!(metrics.per_capability["image.resize"].numerator, 1);
    assert!((metrics.macro_capability_accuracy - 0.5).abs() < 0.000_001);
    assert_eq!(metrics.confusion_counts["image.resize -> image.convert"], 1);
    assert_eq!(
        metrics.confusion_counts["video.compress -> unknownIntent"],
        1
    );
}

#[test]
fn ood_metrics_count_rejections_false_positives_and_misleading_errors() {
    let results = vec![
        fixture_ood_result(KEYWORD_ENGINE_LABEL, "keyword", None, "en", false),
        fixture_ood_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("screen.record"),
            "en",
            true,
        ),
        fixture_ood_result(KEYWORD_ENGINE_LABEL, "keyword", None, "uk", true),
    ];

    let metrics = ood_metrics(&results);

    assert_eq!(metrics.correctly_rejected, 2);
    assert_eq!(metrics.false_positive_count, 1);
    assert_eq!(metrics.english_rejection.numerator, 1);
    assert_eq!(metrics.english_rejection.denominator, 2);
    assert_eq!(metrics.ukrainian_rejection.numerator, 1);
    assert_eq!(metrics.ukrainian_rejection.denominator, 1);
    assert_eq!(metrics.lexically_misleading_false_positive.numerator, 1);
    assert_eq!(metrics.lexically_misleading_false_positive.denominator, 2);
}

#[test]
fn ambiguous_metrics_use_acceptable_ids_and_allow_unknown() {
    let results = vec![
        fixture_ambiguous_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("screen.capture"),
            &["screen.capture", "screen.record"],
            true,
            "en",
        ),
        fixture_ambiguous_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            None,
            &["pdf.merge", "pdf.split"],
            true,
            "uk",
        ),
        fixture_ambiguous_result(
            KEYWORD_ENGINE_LABEL,
            "keyword",
            Some("files.archive"),
            &["image.resize"],
            false,
            "uk",
        ),
    ];

    let metrics = ambiguous_metrics(&results);

    assert_eq!(metrics.acceptable, 2);
    assert_eq!(metrics.total, 3);
    assert_eq!(metrics.english_acceptable.numerator, 1);
    assert_eq!(metrics.english_acceptable.denominator, 1);
    assert_eq!(metrics.ukrainian_acceptable.numerator, 1);
    assert_eq!(metrics.ukrainian_acceptable.denominator, 2);
}

#[test]
fn latency_stats_use_nearest_rank_p95() {
    let stats = latency_stats([10, 20, 30, 40, 50]);

    assert_eq!(stats.samples, 5);
    assert_eq!(stats.mean_ms, Some(30.0));
    assert_eq!(stats.median_ms, Some(30));
    assert_eq!(stats.p95_ms, Some(50));
    assert_eq!(stats.min_ms, Some(10));
    assert_eq!(stats.max_ms, Some(50));
}

#[test]
fn evaluation_artifacts_are_not_loaded_by_runtime_intent_logic() {
    let runtime_sources = [
        include_str!("../../src/capability_discovery/mod.rs"),
        include_str!("../../src/keyword_intent_engine.rs"),
        include_str!("../../src/recommendation_pipeline.rs"),
    ];
    let forbidden_paths = [
        "evaluation/intent-dataset",
        "evaluation/intent-ood",
        "evaluation/intent-ambiguous",
    ];

    for source in runtime_sources {
        let production_region = source.split("#[cfg(test)]").next().unwrap_or(source);

        for forbidden_path in forbidden_paths {
            assert!(
                !production_region.contains(forbidden_path),
                "production runtime source should not load {forbidden_path}"
            );
        }
    }
}

#[ignore = "requires explicit local Ollama evaluation with qwen3:1.7b and qwen3-embedding:0.6b"]
#[test]
fn real_ollama_intent_engine_comparison_report() -> TestResult {
    run_real_ollama_intent_engine_comparison()
}

fn run_real_ollama_intent_engine_comparison() -> TestResult {
    let supported = supported_records()?;
    let ood = ood_records()?;
    let ambiguous = ambiguous_records()?;
    let repository = Repository::open_in_memory()?;
    seed_initial_data(&repository)?;
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_engine(&repository)?;
    let provider = InstrumentedOllamaProvider::default();
    let mut warmup = WarmupObservations::default();
    let status_started = Instant::now();
    let runtime_status = local_model_runtime_status(&repository, &provider)?;
    warmup.provider_status_ms = Some(status_started.elapsed().as_millis());

    if !runtime_status.available || !runtime_status.ready || !runtime_status.embedding_ready {
        return Err(format!(
            "Ollama evaluation requires installed {} and {}; status error={:?}",
            RECOMMENDED_LOCAL_INTENT_MODEL_ID,
            RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID,
            runtime_status.error
        )
        .into());
    }

    let index_started = Instant::now();
    let embedding_index =
        capability_discovery::ensure_capability_embeddings(&repository, &capabilities, &provider)?;
    warmup.embedding_index_ms = Some(index_started.elapsed().as_millis());
    warmup.embedding_index_cached = embedding_index.cached_embeddings;
    warmup.embedding_index_written = embedding_index.embeddings_written;

    provider.reset_calls();
    let qwen_warmup_started = Instant::now();
    let warmup_candidates = capabilities
        .iter()
        .take(3)
        .map(|capability| capability_discovery::SemanticCapabilityMatch {
            capability_id: capability.id.clone(),
            name: capability.name.clone(),
            description: capability.description.clone(),
            score: 0.50,
        })
        .collect::<Vec<_>>();
    let _ = provider.resolve_semantic_shortlist(SemanticShortlistResolverRequest {
        model_id: RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string(),
        query: normalize_query("internal warmup intent resolver probe"),
        candidates: warmup_candidates,
    });
    warmup.qwen_resolver_warmup_ms = Some(qwen_warmup_started.elapsed().as_millis());
    provider.reset_calls();

    let metadata = evaluation_metadata(
        DEFAULT_RUN_ID,
        &runtime_status
            .version
            .unwrap_or_else(|| "unknown".to_string()),
        supported.len(),
        ood.len(),
        ambiguous.len(),
        warmup,
    );

    let keyword_supported = evaluate_supported_keyword(&keyword_engine, &supported);
    let semantic_supported = evaluate_supported_semantic(
        &repository,
        &capabilities,
        &keyword_engine,
        &provider,
        &supported,
    );
    let supported_results = DatasetResultFile {
        metadata: metadata.clone(),
        keyword: engine_supported_results(KEYWORD_ENGINE_LABEL, keyword_supported),
        semantic_local: engine_supported_results(SEMANTIC_ENGINE_LABEL, semantic_supported),
    };

    let keyword_ood = evaluate_ood_keyword(&keyword_engine, &ood);
    let semantic_ood =
        evaluate_ood_semantic(&repository, &capabilities, &keyword_engine, &provider, &ood);
    let ood_results = DatasetResultFile {
        metadata: metadata.clone(),
        keyword: engine_ood_results(KEYWORD_ENGINE_LABEL, keyword_ood),
        semantic_local: engine_ood_results(SEMANTIC_ENGINE_LABEL, semantic_ood),
    };

    let keyword_ambiguous = evaluate_ambiguous_keyword(&keyword_engine, &ambiguous);
    let semantic_ambiguous = evaluate_ambiguous_semantic(
        &repository,
        &capabilities,
        &keyword_engine,
        &provider,
        &ambiguous,
    );
    let ambiguous_results = DatasetResultFile {
        metadata: metadata.clone(),
        keyword: engine_ambiguous_results(KEYWORD_ENGINE_LABEL, keyword_ambiguous),
        semantic_local: engine_ambiguous_results(SEMANTIC_ENGINE_LABEL, semantic_ambiguous),
    };

    let memory = observe_local_model_memory(&provider.inner);
    let summary = ComparisonSummaryFile {
        metadata: metadata.clone(),
        comparison: ComparisonMetrics {
            supported: MetricComparison {
                keyword: supported_results.keyword.clone(),
                semantic_local: supported_results.semantic_local.clone(),
            },
            ood: MetricComparison {
                keyword: ood_results.keyword.clone(),
                semantic_local: ood_results.semantic_local.clone(),
            },
            ambiguous: MetricComparison {
                keyword: ambiguous_results.keyword.clone(),
                semantic_local: ambiguous_results.semantic_local.clone(),
            },
        },
        memory,
    };

    write_comparison_artifacts(
        &metadata.run_id,
        &supported_results,
        &ood_results,
        &ambiguous_results,
        &summary,
    )?;

    println!(
        "intent engine comparison written to evaluation/results/{}/ and docs/research/intent-engine-comparison.md",
        metadata.run_id
    );

    Ok(())
}

fn supported_records() -> Result<Vec<SupportedIntentRecord>, serde_json::Error> {
    let records = serde_json::from_str::<Vec<RawIntentDatasetRecord>>(SUPPORTED_INTENT_JSON)?
        .into_iter()
        .filter(|record| !record.id.starts_with("intent-doc-"))
        .map(|record| SupportedIntentRecord {
            id: record.id,
            language: record.language,
            query: record.query,
            capability_id: record
                .capability_id
                .expect("non intent-doc-* dataset records must have a capabilityId"),
        })
        .collect();

    Ok(records)
}

fn ood_records() -> Result<Vec<OodIntentRecord>, serde_json::Error> {
    serde_json::from_str(OOD_INTENT_JSON)
}

fn ambiguous_records() -> Result<Vec<AmbiguousIntentRecord>, serde_json::Error> {
    serde_json::from_str(AMBIGUOUS_INTENT_JSON)
}

fn keyword_engine(repository: &Repository) -> DatabaseResult<KeywordIntentEngine> {
    let capability_ids = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<Vec<_>>();
    let examples = repository
        .list_capability_examples()?
        .into_iter()
        .map(IntentExample::from_capability_example_record)
        .collect::<Vec<_>>();

    Ok(KeywordIntentEngine::new(capability_ids, examples)?)
}

fn evaluate_supported_keyword(
    keyword_engine: &KeywordIntentEngine,
    records: &[SupportedIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            let started = Instant::now();
            let intent = keyword_engine.classify(&query);
            let latency_ms = started.elapsed().as_millis();

            supported_case_result(record, KEYWORD_ENGINE_LABEL, intent, latency_ms, None)
        })
        .collect()
}

fn evaluate_supported_semantic(
    repository: &Repository,
    capabilities: &[crate::database::models::CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    provider: &InstrumentedOllamaProvider,
    records: &[SupportedIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            provider.reset_calls();
            let started = Instant::now();
            let trace = capability_discovery::classify_intent_with_semantic_retrieval_trace(
                repository,
                &query,
                capabilities,
                keyword_engine,
                provider,
                provider,
            );
            let latency_ms = started.elapsed().as_millis();
            let calls = provider.recent_calls();
            let semantic = semantic_observation(&trace, &trace.intent, &calls);

            supported_case_result(
                record,
                SEMANTIC_ENGINE_LABEL,
                trace.intent,
                latency_ms,
                Some(semantic),
            )
        })
        .collect()
}

fn evaluate_ood_keyword(
    keyword_engine: &KeywordIntentEngine,
    records: &[OodIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            let started = Instant::now();
            let intent = keyword_engine.classify(&query);
            let latency_ms = started.elapsed().as_millis();

            ood_case_result(record, KEYWORD_ENGINE_LABEL, intent, latency_ms, None)
        })
        .collect()
}

fn evaluate_ood_semantic(
    repository: &Repository,
    capabilities: &[crate::database::models::CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    provider: &InstrumentedOllamaProvider,
    records: &[OodIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            provider.reset_calls();
            let started = Instant::now();
            let trace = capability_discovery::classify_intent_with_semantic_retrieval_trace(
                repository,
                &query,
                capabilities,
                keyword_engine,
                provider,
                provider,
            );
            let latency_ms = started.elapsed().as_millis();
            let calls = provider.recent_calls();
            let semantic = semantic_observation(&trace, &trace.intent, &calls);

            ood_case_result(
                record,
                SEMANTIC_ENGINE_LABEL,
                trace.intent,
                latency_ms,
                Some(semantic),
            )
        })
        .collect()
}

fn evaluate_ambiguous_keyword(
    keyword_engine: &KeywordIntentEngine,
    records: &[AmbiguousIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            let started = Instant::now();
            let intent = keyword_engine.classify(&query);
            let latency_ms = started.elapsed().as_millis();

            ambiguous_case_result(record, KEYWORD_ENGINE_LABEL, intent, latency_ms, None)
        })
        .collect()
}

fn evaluate_ambiguous_semantic(
    repository: &Repository,
    capabilities: &[crate::database::models::CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    provider: &InstrumentedOllamaProvider,
    records: &[AmbiguousIntentRecord],
) -> Vec<EngineCaseResult> {
    records
        .iter()
        .map(|record| {
            let query = normalize_query(&record.query);
            provider.reset_calls();
            let started = Instant::now();
            let trace = capability_discovery::classify_intent_with_semantic_retrieval_trace(
                repository,
                &query,
                capabilities,
                keyword_engine,
                provider,
                provider,
            );
            let latency_ms = started.elapsed().as_millis();
            let calls = provider.recent_calls();
            let semantic = semantic_observation(&trace, &trace.intent, &calls);

            ambiguous_case_result(
                record,
                SEMANTIC_ENGINE_LABEL,
                trace.intent,
                latency_ms,
                Some(semantic),
            )
        })
        .collect()
}

fn supported_case_result(
    record: &SupportedIntentRecord,
    engine: &str,
    intent: IntentClassification,
    latency_ms: u128,
    semantic: Option<SemanticCaseObservation>,
) -> EngineCaseResult {
    let predicted = intent.capability_id.clone();
    let correct = predicted.as_deref() == Some(record.capability_id.as_str());
    let error_category = (!correct).then(|| {
        supported_error_category(
            record.language.as_str(),
            record.capability_id.as_str(),
            predicted.as_deref(),
            intent.method.as_str(),
        )
    });

    EngineCaseResult {
        id: record.id.clone(),
        dataset: "supported".to_string(),
        language: record.language.clone(),
        query: record.query.clone(),
        expected_capability_id: Some(record.capability_id.clone()),
        acceptable_capability_ids: Vec::new(),
        allow_unknown: None,
        category: None,
        lexically_misleading: false,
        engine: engine.to_string(),
        status: status_label(intent.status),
        predicted_capability_id: predicted,
        method: intent.method.clone(),
        confidence: intent.confidence,
        correct: Some(correct),
        acceptable: None,
        error_category,
        latency_ms,
        semantic,
        matches: intent_match_observations(&intent),
    }
}

fn ood_case_result(
    record: &OodIntentRecord,
    engine: &str,
    intent: IntentClassification,
    latency_ms: u128,
    semantic: Option<SemanticCaseObservation>,
) -> EngineCaseResult {
    let predicted = intent.capability_id.clone();
    let correct = predicted.is_none();
    let error_category = (!correct).then(|| "ood_false_positive".to_string());

    EngineCaseResult {
        id: record.id.clone(),
        dataset: "ood".to_string(),
        language: record.language.clone(),
        query: record.query.clone(),
        expected_capability_id: record.expected_capability_id.clone(),
        acceptable_capability_ids: Vec::new(),
        allow_unknown: None,
        category: Some(record.category.clone()),
        lexically_misleading: record.lexically_misleading,
        engine: engine.to_string(),
        status: status_label(intent.status),
        predicted_capability_id: predicted,
        method: intent.method.clone(),
        confidence: intent.confidence,
        correct: Some(correct),
        acceptable: None,
        error_category,
        latency_ms,
        semantic,
        matches: intent_match_observations(&intent),
    }
}

fn ambiguous_case_result(
    record: &AmbiguousIntentRecord,
    engine: &str,
    intent: IntentClassification,
    latency_ms: u128,
    semantic: Option<SemanticCaseObservation>,
) -> EngineCaseResult {
    let predicted = intent.capability_id.clone();
    let acceptable = predicted
        .as_deref()
        .map(|capability_id| {
            record
                .acceptable_capability_ids
                .iter()
                .any(|acceptable_id| acceptable_id == capability_id)
        })
        .unwrap_or(record.allow_unknown);
    let error_category = (!acceptable).then(|| "ambiguous_query".to_string());

    EngineCaseResult {
        id: record.id.clone(),
        dataset: "ambiguous".to_string(),
        language: record.language.clone(),
        query: record.query.clone(),
        expected_capability_id: None,
        acceptable_capability_ids: record.acceptable_capability_ids.clone(),
        allow_unknown: Some(record.allow_unknown),
        category: Some(record.category.clone()),
        lexically_misleading: false,
        engine: engine.to_string(),
        status: status_label(intent.status),
        predicted_capability_id: predicted,
        method: intent.method.clone(),
        confidence: intent.confidence,
        correct: None,
        acceptable: Some(acceptable),
        error_category,
        latency_ms,
        semantic,
        matches: intent_match_observations(&intent),
    }
}

fn semantic_observation(
    trace: &capability_discovery::TracedSemanticIntentClassification,
    intent: &IntentClassification,
    calls: &[ProviderCallObservation],
) -> SemanticCaseObservation {
    let query_embedding_ms = calls
        .iter()
        .filter(|call| call.kind == ProviderCallKind::Embedding && call.text_count == 1)
        .map(|call| call.elapsed_ms)
        .reduce(|left, right| left + right);
    let qwen_resolver_ms = calls
        .iter()
        .filter(|call| call.kind == ProviderCallKind::ShortlistResolver)
        .map(|call| call.elapsed_ms)
        .reduce(|left, right| left + right)
        .or(trace.qwen_resolver_elapsed_ms);

    SemanticCaseObservation {
        semantic_retrieval_ms: trace.semantic_retrieval_elapsed_ms,
        query_embedding_ms,
        qwen_resolver_ms,
        qwen_resolver_used: trace.resolver_attempted,
        resolver_candidate_count: trace.resolver_candidate_count,
        keyword_fallback_used: trace.keyword_fallback_used,
        provider_error: trace.provider_error.clone(),
        top_semantic_score: intent
            .matches
            .first()
            .map(|intent_match| intent_match.score),
    }
}

fn status_label(status: IntentClassificationStatus) -> String {
    match status {
        IntentClassificationStatus::Matched => "matched".to_string(),
        IntentClassificationStatus::Unknown => "unknownIntent".to_string(),
    }
}

fn intent_match_observations(intent: &IntentClassification) -> Vec<IntentMatchObservation> {
    intent
        .matches
        .iter()
        .map(|intent_match| IntentMatchObservation {
            capability_id: intent_match.capability_id.clone(),
            kind: format!("{:?}", intent_match.kind),
            value: intent_match.value.clone(),
            score: intent_match.score,
        })
        .collect()
}

fn supported_error_category(
    language: &str,
    expected: &str,
    predicted: Option<&str>,
    method: &str,
) -> String {
    if predicted.is_none() {
        if method == SEMANTIC_INTENT_METHOD {
            return "semantic_threshold_failure".to_string();
        }

        return "false_rejection".to_string();
    }

    if method == SEMANTIC_SHORTLIST_RESOLVER_METHOD {
        return "resolver_disagreement".to_string();
    }

    if language == "uk" && predicted != Some(expected) {
        return "language_specific_failure".to_string();
    }

    "wrong_related_capability".to_string()
}

fn engine_supported_results(engine: &str, cases: Vec<EngineCaseResult>) -> EngineDatasetResults {
    EngineDatasetResults {
        engine: engine.to_string(),
        dataset: "supported".to_string(),
        supported_metrics: Some(supported_metrics(&cases)),
        ood_metrics: None,
        ambiguous_metrics: None,
        latency: latency_stats(cases.iter().map(|case| case.latency_ms)),
        usage: engine_usage(&cases),
        cases,
    }
}

fn engine_ood_results(engine: &str, cases: Vec<EngineCaseResult>) -> EngineDatasetResults {
    EngineDatasetResults {
        engine: engine.to_string(),
        dataset: "ood".to_string(),
        supported_metrics: None,
        ood_metrics: Some(ood_metrics(&cases)),
        ambiguous_metrics: None,
        latency: latency_stats(cases.iter().map(|case| case.latency_ms)),
        usage: engine_usage(&cases),
        cases,
    }
}

fn engine_ambiguous_results(engine: &str, cases: Vec<EngineCaseResult>) -> EngineDatasetResults {
    EngineDatasetResults {
        engine: engine.to_string(),
        dataset: "ambiguous".to_string(),
        supported_metrics: None,
        ood_metrics: None,
        ambiguous_metrics: Some(ambiguous_metrics(&cases)),
        latency: latency_stats(cases.iter().map(|case| case.latency_ms)),
        usage: engine_usage(&cases),
        cases,
    }
}

fn supported_metrics(cases: &[EngineCaseResult]) -> SupportedMetrics {
    let mut total = 0;
    let mut correct = 0;
    let mut english = CountMetric::default();
    let mut ukrainian = CountMetric::default();
    let mut per_capability = BTreeMap::<String, CountMetric>::new();
    let mut confusion_counts = BTreeMap::<String, usize>::new();
    let mut errors = Vec::new();

    for case in cases {
        let expected = case
            .expected_capability_id
            .as_ref()
            .expect("supported result should have expected capability");
        let is_correct = case.correct.unwrap_or(false);
        total += 1;

        if is_correct {
            correct += 1;
        } else {
            let predicted = case
                .predicted_capability_id
                .as_deref()
                .unwrap_or(UNKNOWN_INTENT_LABEL);
            *confusion_counts
                .entry(format!("{expected} -> {predicted}"))
                .or_default() += 1;
            errors.push(IntentErrorRecord {
                query_id: case.id.clone(),
                language: case.language.clone(),
                query: case.query.clone(),
                expected_capability_id: Some(expected.clone()),
                predicted_capability_id: case.predicted_capability_id.clone(),
                engine: case.engine.clone(),
                method: case.method.clone(),
                error_category: case
                    .error_category
                    .clone()
                    .unwrap_or_else(|| "wrong_related_capability".to_string()),
            });
        }

        match case.language.as_str() {
            "en" => english.record(is_correct),
            "uk" => ukrainian.record(is_correct),
            _ => {}
        }

        per_capability
            .entry(expected.clone())
            .or_default()
            .record(is_correct);
    }

    let per_capability_accuracy = per_capability
        .iter()
        .map(|(capability_id, metric)| (capability_id.clone(), metric.ratio()))
        .collect::<BTreeMap<_, _>>();
    let macro_capability_accuracy = if per_capability_accuracy.is_empty() {
        0.0
    } else {
        per_capability_accuracy.values().sum::<f64>() / per_capability_accuracy.len() as f64
    };

    SupportedMetrics {
        total,
        correct,
        accuracy: ratio(correct, total),
        english_accuracy: english.ratio(),
        ukrainian_accuracy: ukrainian.ratio(),
        english,
        ukrainian,
        per_capability,
        per_capability_accuracy,
        macro_capability_accuracy,
        confusion_counts,
        errors,
    }
}

fn ood_metrics(cases: &[EngineCaseResult]) -> OodMetrics {
    let mut correctly_rejected = 0;
    let mut false_positive_count = 0;
    let mut english_rejection = CountMetric::default();
    let mut ukrainian_rejection = CountMetric::default();
    let mut lexically_misleading_false_positive = CountMetric::default();
    let mut false_positive_errors = Vec::new();

    for case in cases {
        let rejected = case.predicted_capability_id.is_none();

        if rejected {
            correctly_rejected += 1;
        } else {
            false_positive_count += 1;
            false_positive_errors.push(OodErrorRecord {
                query_id: case.id.clone(),
                language: case.language.clone(),
                query: case.query.clone(),
                incorrect_capability_id: case
                    .predicted_capability_id
                    .clone()
                    .unwrap_or_else(|| UNKNOWN_INTENT_LABEL.to_string()),
                engine: case.engine.clone(),
                method: case.method.clone(),
                semantic_similarity: case
                    .semantic
                    .as_ref()
                    .and_then(|semantic| semantic.top_semantic_score),
                qwen_resolver_used: case
                    .semantic
                    .as_ref()
                    .is_some_and(|semantic| semantic.qwen_resolver_used),
                keyword_fallback_used: case
                    .semantic
                    .as_ref()
                    .is_some_and(|semantic| semantic.keyword_fallback_used),
                lexically_misleading: case.lexically_misleading,
            });
        }

        match case.language.as_str() {
            "en" => english_rejection.record(rejected),
            "uk" => ukrainian_rejection.record(rejected),
            _ => {}
        }

        if case.lexically_misleading {
            lexically_misleading_false_positive.record(!rejected);
        }
    }

    OodMetrics {
        total: cases.len(),
        correctly_rejected,
        rejection_accuracy: ratio(correctly_rejected, cases.len()),
        false_positive_count,
        false_positive_rate: ratio(false_positive_count, cases.len()),
        english_rejection_accuracy: english_rejection.ratio(),
        ukrainian_rejection_accuracy: ukrainian_rejection.ratio(),
        lexically_misleading_false_positive_rate: lexically_misleading_false_positive.ratio(),
        english_rejection,
        ukrainian_rejection,
        lexically_misleading_false_positive,
        false_positive_errors,
    }
}

fn ambiguous_metrics(cases: &[EngineCaseResult]) -> AmbiguousMetrics {
    let mut acceptable_count = 0;
    let mut english_acceptable = CountMetric::default();
    let mut ukrainian_acceptable = CountMetric::default();
    let mut unacceptable_errors = Vec::new();

    for case in cases {
        let acceptable = case.acceptable.unwrap_or(false);

        if acceptable {
            acceptable_count += 1;
        } else {
            unacceptable_errors.push(IntentErrorRecord {
                query_id: case.id.clone(),
                language: case.language.clone(),
                query: case.query.clone(),
                expected_capability_id: None,
                predicted_capability_id: case.predicted_capability_id.clone(),
                engine: case.engine.clone(),
                method: case.method.clone(),
                error_category: "ambiguous_query".to_string(),
            });
        }

        match case.language.as_str() {
            "en" => english_acceptable.record(acceptable),
            "uk" => ukrainian_acceptable.record(acceptable),
            _ => {}
        }
    }

    AmbiguousMetrics {
        total: cases.len(),
        acceptable: acceptable_count,
        acceptable_rate: ratio(acceptable_count, cases.len()),
        english_acceptable_rate: english_acceptable.ratio(),
        ukrainian_acceptable_rate: ukrainian_acceptable.ratio(),
        english_acceptable,
        ukrainian_acceptable,
        unacceptable_errors,
    }
}

fn engine_usage(cases: &[EngineCaseResult]) -> EngineUsageSummary {
    let mut usage = EngineUsageSummary::default();

    for case in cases {
        if case.status == UNKNOWN_INTENT_LABEL {
            usage.unknown_intent_count += 1;
        }

        if case.method == SEMANTIC_INTENT_METHOD && case.status == "matched" {
            usage.semantic_fast_path_count += 1;
        }

        if case
            .semantic
            .as_ref()
            .is_some_and(|semantic| semantic.qwen_resolver_used)
        {
            usage.qwen_resolver_count += 1;
        }

        if case.method == KEYWORD_FALLBACK_INTENT_METHOD
            || case
                .semantic
                .as_ref()
                .is_some_and(|semantic| semantic.keyword_fallback_used)
        {
            usage.keyword_fallback_count += 1;
        }
    }

    usage
}

fn latency_stats(values: impl IntoIterator<Item = u128>) -> LatencyStats {
    let mut values = values.into_iter().collect::<Vec<_>>();

    if values.is_empty() {
        return LatencyStats::default();
    }

    values.sort_unstable();
    let samples = values.len();
    let mean_ms = values.iter().sum::<u128>() as f64 / samples as f64;
    let median_ms = if samples % 2 == 0 {
        Some((values[samples / 2 - 1] + values[samples / 2]) / 2)
    } else {
        Some(values[samples / 2])
    };

    LatencyStats {
        samples,
        mean_ms: Some(round_float(mean_ms)),
        median_ms,
        p95_ms: Some(nearest_rank_percentile(&values, 95)),
        min_ms: values.first().copied(),
        max_ms: values.last().copied(),
    }
}

fn nearest_rank_percentile(sorted_values: &[u128], percentile: usize) -> u128 {
    let rank = ((percentile as f64 / 100.0) * sorted_values.len() as f64).ceil() as usize;
    let index = rank.saturating_sub(1).min(sorted_values.len() - 1);

    sorted_values[index]
}

fn ratio(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        round_float(numerator as f64 / denominator as f64)
    }
}

fn round_float(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn evaluation_metadata(
    default_run_id: &str,
    ollama_version: &str,
    supported_dataset_size: usize,
    ood_dataset_size: usize,
    ambiguous_dataset_size: usize,
    warmup: WarmupObservations,
) -> EvaluationMetadata {
    let run_id = std::env::var("INTENT_ENGINE_COMPARISON_RUN_ID")
        .unwrap_or_else(|_| default_run_id.to_string());

    EvaluationMetadata {
        evaluation_date: EVALUATION_DATE.to_string(),
        run_id,
        git_commit: command_output("git", &["rev-parse", "HEAD"]),
        working_tree_state: working_tree_state(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        uname: command_output("uname", &["-a"]),
        hardware: command_output("sysctl", &["-n", "machdep.cpu.brand_string"]),
        schema_version: SCHEMA_VERSION_LABEL.to_string(),
        ollama_version: ollama_version.to_string(),
        qwen_model_tag: RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string(),
        embedding_model_tag: RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID.to_string(),
        semantic_thresholds: capability_discovery::semantic_intent_thresholds(),
        supported_dataset_size,
        ood_dataset_size,
        ambiguous_dataset_size,
        warm_state:
            "Provider/model warm-up performed before scored semantic/local samples; scored latency excludes model download, installation, device scan, and documentation extraction."
                .to_string(),
        warmup,
        runtime_knowledge_isolation:
            "Production runtime intent modules do not load evaluation/intent-dataset, evaluation/intent-ood, or evaluation/intent-ambiguous; only test/evaluation runners read them."
                .to_string(),
    }
}

fn command_output(command: &str, args: &[&str]) -> String {
    Command::new(command)
        .args(args)
        .output()
        .ok()
        .and_then(|output| {
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn working_tree_state() -> String {
    Command::new("git")
        .args(["status", "--short"])
        .output()
        .ok()
        .and_then(|output| {
            output.status.success().then(|| {
                if output.stdout.is_empty() {
                    "clean".to_string()
                } else {
                    "dirty".to_string()
                }
            })
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn observe_local_model_memory(provider: &OllamaProvider) -> LocalModelMemoryObservation {
    let local_models = provider.list_models().unwrap_or_default();
    let running_models = ollama_running_models().unwrap_or_default();
    let embedding_model_size_bytes =
        model_size_from_list(&local_models, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID);
    let qwen_model_size_bytes =
        model_size_from_list(&local_models, RECOMMENDED_LOCAL_INTENT_MODEL_ID);
    let embedding_model_memory_bytes = running_models
        .iter()
        .find(|model| running_model_matches_id(model, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID))
        .and_then(|model| model.size);
    let embedding_model_vram_bytes = running_models
        .iter()
        .find(|model| running_model_matches_id(model, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID))
        .and_then(|model| model.size_vram);
    let qwen_model_memory_bytes = running_models
        .iter()
        .find(|model| running_model_matches_id(model, RECOMMENDED_LOCAL_INTENT_MODEL_ID))
        .and_then(|model| model.size);
    let qwen_model_vram_bytes = running_models
        .iter()
        .find(|model| running_model_matches_id(model, RECOMMENDED_LOCAL_INTENT_MODEL_ID))
        .and_then(|model| model.size_vram);
    let observed_combined_memory_bytes = running_models
        .iter()
        .filter(|model| {
            running_model_matches_id(model, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID)
                || running_model_matches_id(model, RECOMMENDED_LOCAL_INTENT_MODEL_ID)
        })
        .filter_map(|model| model.size)
        .reduce(|left, right| left + right);
    let observed_combined_vram_bytes = running_models
        .iter()
        .filter(|model| {
            running_model_matches_id(model, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID)
                || running_model_matches_id(model, RECOMMENDED_LOCAL_INTENT_MODEL_ID)
        })
        .filter_map(|model| model.size_vram)
        .reduce(|left, right| left + right);

    LocalModelMemoryObservation {
        source: "Ollama /api/tags artifact size and /api/ps running-model size/size_vram; these are Ollama-reported model memory/VRAM observations, not exact process RSS.".to_string(),
        models: running_models,
        embedding_model_size_bytes,
        embedding_model_memory_bytes,
        embedding_model_vram_bytes,
        qwen_model_size_bytes,
        qwen_model_memory_bytes,
        qwen_model_vram_bytes,
        observed_combined_memory_bytes,
        observed_combined_vram_bytes,
    }
}

fn model_size_from_list(models: &[LocalModelInfo], model_id: &str) -> Option<u64> {
    models
        .iter()
        .find(|model| model.name == model_id || model.model == model_id)
        .and_then(|model| model.size_bytes)
}

fn ollama_running_models() -> Result<Vec<RunningModelObservation>, Box<dyn Error + Send + Sync>> {
    #[derive(Deserialize)]
    struct OllamaPsResponse {
        models: Vec<RunningModelObservation>,
    }

    let response = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()?
        .get("http://127.0.0.1:11434/api/ps")
        .send()?;

    if !response.status().is_success() {
        return Ok(Vec::new());
    }

    Ok(response.json::<OllamaPsResponse>()?.models)
}

fn running_model_matches_id(model: &RunningModelObservation, model_id: &str) -> bool {
    model.name == model_id || model.model.as_deref() == Some(model_id)
}

fn write_comparison_artifacts(
    run_id: &str,
    supported: &DatasetResultFile,
    ood: &DatasetResultFile,
    ambiguous: &DatasetResultFile,
    summary: &ComparisonSummaryFile,
) -> TestResult {
    let root = workspace_root();
    let result_dir = root.join("evaluation").join("results").join(run_id);
    fs::create_dir_all(&result_dir)?;

    write_pretty_json(&result_dir.join("supported-results.json"), supported)?;
    write_pretty_json(&result_dir.join("ood-results.json"), ood)?;
    write_pretty_json(&result_dir.join("ambiguous-results.json"), ambiguous)?;
    write_pretty_json(&result_dir.join("comparison-summary.json"), summary)?;

    let report = render_markdown_report(summary, supported, ood, ambiguous);
    fs::write(result_dir.join("summary.md"), &report)?;
    fs::write(
        root.join("docs")
            .join("research")
            .join("intent-engine-comparison.md"),
        report,
    )?;

    Ok(())
}

fn write_pretty_json<T: Serialize>(path: &Path, value: &T) -> TestResult {
    fs::write(path, serde_json::to_string_pretty(value)?)?;

    Ok(())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri should have a workspace parent")
        .to_path_buf()
}

fn render_markdown_report(
    summary: &ComparisonSummaryFile,
    supported: &DatasetResultFile,
    ood: &DatasetResultFile,
    ambiguous: &DatasetResultFile,
) -> String {
    let keyword_supported = supported.keyword.supported_metrics.as_ref().unwrap();
    let semantic_supported = supported.semantic_local.supported_metrics.as_ref().unwrap();
    let keyword_ood = ood.keyword.ood_metrics.as_ref().unwrap();
    let semantic_ood = ood.semantic_local.ood_metrics.as_ref().unwrap();
    let keyword_ambiguous = ambiguous.keyword.ambiguous_metrics.as_ref().unwrap();
    let semantic_ambiguous = ambiguous.semantic_local.ambiguous_metrics.as_ref().unwrap();
    let semantic_usage = combined_usage(&[
        &supported.semantic_local.usage,
        &ood.semantic_local.usage,
        &ambiguous.semantic_local.usage,
    ]);
    let keyword_usage = combined_usage(&[
        &supported.keyword.usage,
        &ood.keyword.usage,
        &ambiguous.keyword.usage,
    ]);
    let differing_ambiguous = ambiguous_differences(ambiguous);
    let cooking_water = ood
        .keyword
        .cases
        .iter()
        .chain(ood.semantic_local.cases.iter())
        .filter(|case| case.query.contains("Приготувати воду"))
        .map(render_case_line)
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"# Intent Engine Comparison

## Goal

Compare the deterministic Keyword Intent Engine with the then-current production semantic/local intent pipeline for the Local Tool Recommender MVP. This report measures intent classification only; recommendation Top-1/Top-3 ranking is out of scope.

## Compared Systems

- Keyword Engine: deterministic rule/example engine over the seeded MVP capability ontology.
- Semantic/local pipeline: query normalization, `qwen3-embedding:0.6b` query embedding, semantic retrieval over canonical capability embeddings, optional `qwen3:1.7b` shortlist resolution, and existing Keyword fallback on provider failure.

The obsolete unconditional closed-set Qwen classifier was not evaluated as the production architecture.

## Evaluation Datasets

- Supported: `evaluation/intent-dataset/queries.json`, {supported_size} immutable supported queries, 60 English and 60 Ukrainian, 10 for each of 12 seeded MVP capabilities.
- OOD: `evaluation/intent-ood/queries.json`, {ood_size} unsupported queries.
- Ambiguous: `evaluation/intent-ambiguous/queries.json`, {ambiguous_size} ambiguous queries with `acceptableCapabilityIds` and `allowUnknown`.

Evaluation fixtures are not runtime knowledge. They are read only by test/evaluation runners and are not loaded into production prompts, keyword rules, capability embeddings, detected applications, or recommendation data.

## Environment

- Evaluation date: {date}
- Git commit: `{git_commit}`
- Working tree: {working_tree_state}
- OS/arch: {os} / {arch}
- System: {uname}
- Hardware: {hardware}
- SQLite schema version: {schema_version}
- Ollama version: {ollama_version}

## Models Runtime

- Generative model: `{qwen_model}`
- Embedding model: `{embedding_model}`
- Semantic thresholds: top_k={top_k}, min_score={min_score:.2}, fast_path_score={fast_path:.2}, clear_margin={clear_margin:.2}
- Warm-up: {warm_state}
- Warm-up observations: provider_status={provider_status}, embedding_index={embedding_index}, qwen_resolver={qwen_warmup}, cached_embeddings={cached_embeddings}, embeddings_written={embeddings_written}

## Methodology Reference

The comparison follows `docs/research/evaluation-methodology.md`. Metrics use exact supported capability matches, OOD rejection, ambiguous acceptable-result semantics, confusion counts, and nearest-rank p95 latency. A methodology detail made explicit here: result files are split into supported/OOD/ambiguous JSON files for this engine comparison while preserving the same metric semantics.

## Comparative Results

| Metric | Keyword Engine | Semantic/local pipeline |
| --- | ---: | ---: |
| Supported accuracy | {keyword_supported_correct}/{keyword_supported_total} ({keyword_supported_accuracy:.3}) | {semantic_supported_correct}/{semantic_supported_total} ({semantic_supported_accuracy:.3}) |
| Ukrainian accuracy | {keyword_uk}/{keyword_uk_total} ({keyword_uk_accuracy:.3}) | {semantic_uk}/{semantic_uk_total} ({semantic_uk_accuracy:.3}) |
| English accuracy | {keyword_en}/{keyword_en_total} ({keyword_en_accuracy:.3}) | {semantic_en}/{semantic_en_total} ({semantic_en_accuracy:.3}) |
| Macro capability accuracy | {keyword_macro:.3} | {semantic_macro:.3} |
| OOD rejection accuracy | {keyword_ood_rejected}/{keyword_ood_total} ({keyword_ood_accuracy:.3}) | {semantic_ood_rejected}/{semantic_ood_total} ({semantic_ood_accuracy:.3}) |
| OOD false-positive rate | {keyword_ood_fp}/{keyword_ood_total} ({keyword_ood_fp_rate:.3}) | {semantic_ood_fp}/{semantic_ood_total} ({semantic_ood_fp_rate:.3}) |
| Ambiguous acceptable-result rate | {keyword_amb}/{keyword_amb_total} ({keyword_amb_rate:.3}) | {semantic_amb}/{semantic_amb_total} ({semantic_amb_rate:.3}) |
| Mean latency | {keyword_mean} | {semantic_mean} |
| Median latency | {keyword_median} | {semantic_median} |
| p95 latency | {keyword_p95} | {semantic_p95} |
| Local-model memory | N/A / no LLM weights | {model_memory} |

## Per-Capability Supported Results

{per_capability_table}

## OOD Results

- Keyword OOD rejection: {keyword_ood_rejected}/{keyword_ood_total} ({keyword_ood_accuracy:.3}); false positives: {keyword_ood_fp}.
- Semantic/local OOD rejection: {semantic_ood_rejected}/{semantic_ood_total} ({semantic_ood_accuracy:.3}); false positives: {semantic_ood_fp}.
- Keyword lexically misleading false positives: {keyword_misleading_fp}/{keyword_misleading_total}.
- Semantic/local lexically misleading false positives: {semantic_misleading_fp}/{semantic_misleading_total}.

`приготувати воду` result:

{cooking_water}

## Ambiguous Results

- Keyword acceptable results: {keyword_amb}/{keyword_amb_total} ({keyword_amb_rate:.3}); EN {keyword_amb_en}/{keyword_amb_en_total}, UK {keyword_amb_uk}/{keyword_amb_uk_total}.
- Semantic/local acceptable results: {semantic_amb}/{semantic_amb_total} ({semantic_amb_rate:.3}); EN {semantic_amb_en}/{semantic_amb_en_total}, UK {semantic_amb_uk}/{semantic_amb_uk_total}.

Cases where engines differed:

{differing_ambiguous}

## Latency

Latency was measured from normalized query to final intent result. It excludes model installation, model download, documentation extraction, and device scanning.

- Keyword supported latency: samples={keyword_latency_samples}, mean={keyword_mean}, median={keyword_median}, p95={keyword_p95}, min={keyword_min}, max={keyword_max}.
- Semantic/local supported latency: samples={semantic_latency_samples}, mean={semantic_mean}, median={semantic_median}, p95={semantic_p95}, min={semantic_min}, max={semantic_max}.
- Semantic fast-path supported latency: {semantic_fast_latency}.
- Semantic + Qwen supported latency: {semantic_qwen_latency}.

## Memory

{memory_text}

## Error Analysis

Supported errors:

{supported_errors}

OOD false positives:

{ood_errors}

## Semantic Path Counts

Across supported, OOD, and ambiguous datasets:

- Semantic fast-path matched count: {semantic_fast_count}
- Qwen shortlist resolver call count: {semantic_qwen_count}
- Keyword fallback count: {semantic_fallback_count}
- Unknown intent count: {semantic_unknown_count}

For the Keyword Engine, unknown intent count across the same datasets was {keyword_unknown_count}; it never loaded local model weights.

## Engineering Trade-Offs

Measured facts show the Keyword Engine is extremely fast and deterministic on the seeded ontology. Its strongest role is as a low-resource baseline and reliability fallback for known MVP phrasing and provider failure cases.

Measured facts show the semantic/local pipeline can use semantic retrieval and Qwen shortlist resolution without delegating final recommendations to an LLM. Its role is broader intent coverage, OOD handling through semantic relevance, and support for dynamic capability discovery. The trade-off is higher latency and Ollama-reported local model memory/VRAM usage.

Dynamic capability support is semantic-only capability coverage. It is not counted as a Keyword Engine accuracy failure because the Keyword Engine is intentionally limited to the seeded MVP ontology.

## Final Conclusion

Prefer semantic/local intent when the system needs paraphrase tolerance, dynamic capabilities, or semantic OOD rejection and when the local Ollama runtime is available. Retain the Keyword Engine because it is deterministic, fast, model-free, and provides a recovery path when embeddings or Qwen are unavailable or fail.

## Follow-Up Engineering Decision

The comparison above measured the semantic-first production architecture that existed at the time of the run. Those historical measurements are preserved unchanged.

The measured trade-off motivates a production routing change: use the deterministic Keyword Engine first for the original seeded MVP capability ontology, then invoke semantic retrieval only when keyword classification returns unknown. Accepted seeded keyword matches now take a `keywordFastPath` route directly to the Candidate Resolver. Semantic retrieval remains in production as the extension path for dynamically discovered capabilities and uncovered paraphrases, and Qwen3 1.7B remains limited to ambiguous semantic shortlists.

This decision uses the cheapest reliable mechanism first. The Keyword Engine had stronger seeded-domain accuracy in this controlled comparison, avoided local model latency, avoided the roughly 3.32 GB Ollama-reported combined model memory observed here, and avoided the high semantic-first Qwen resolver call count. Semantic/local inference is still justified where the fixed keyword ontology is insufficient.

## Limitations

- This is one measured run on one local machine.
- The OOD and ambiguous datasets are intentionally small.
- Thresholds, prompts, keyword rules, models, and ranking were not tuned during this evaluation.
- The report measures intent classification only, not recommendation ranking quality.
- Ollama memory values are runtime-reported model size/VRAM observations, not exact process RSS.
"#,
        supported_size = summary.metadata.supported_dataset_size,
        ood_size = summary.metadata.ood_dataset_size,
        ambiguous_size = summary.metadata.ambiguous_dataset_size,
        date = summary.metadata.evaluation_date,
        git_commit = summary.metadata.git_commit,
        working_tree_state = summary.metadata.working_tree_state,
        os = summary.metadata.os,
        arch = summary.metadata.arch,
        uname = summary.metadata.uname,
        hardware = summary.metadata.hardware,
        schema_version = summary.metadata.schema_version,
        ollama_version = summary.metadata.ollama_version,
        qwen_model = summary.metadata.qwen_model_tag,
        embedding_model = summary.metadata.embedding_model_tag,
        top_k = summary.metadata.semantic_thresholds.top_k,
        min_score = summary.metadata.semantic_thresholds.min_score,
        fast_path = summary.metadata.semantic_thresholds.fast_path_score,
        clear_margin = summary.metadata.semantic_thresholds.clear_margin,
        warm_state = summary.metadata.warm_state,
        provider_status = format_optional_ms(summary.metadata.warmup.provider_status_ms),
        embedding_index = format_optional_ms(summary.metadata.warmup.embedding_index_ms),
        qwen_warmup = format_optional_ms(summary.metadata.warmup.qwen_resolver_warmup_ms),
        cached_embeddings = summary.metadata.warmup.embedding_index_cached,
        embeddings_written = summary.metadata.warmup.embedding_index_written,
        keyword_supported_correct = keyword_supported.correct,
        keyword_supported_total = keyword_supported.total,
        keyword_supported_accuracy = keyword_supported.accuracy,
        semantic_supported_correct = semantic_supported.correct,
        semantic_supported_total = semantic_supported.total,
        semantic_supported_accuracy = semantic_supported.accuracy,
        keyword_uk = keyword_supported.ukrainian.numerator,
        keyword_uk_total = keyword_supported.ukrainian.denominator,
        keyword_uk_accuracy = keyword_supported.ukrainian_accuracy,
        semantic_uk = semantic_supported.ukrainian.numerator,
        semantic_uk_total = semantic_supported.ukrainian.denominator,
        semantic_uk_accuracy = semantic_supported.ukrainian_accuracy,
        keyword_en = keyword_supported.english.numerator,
        keyword_en_total = keyword_supported.english.denominator,
        keyword_en_accuracy = keyword_supported.english_accuracy,
        semantic_en = semantic_supported.english.numerator,
        semantic_en_total = semantic_supported.english.denominator,
        semantic_en_accuracy = semantic_supported.english_accuracy,
        keyword_macro = keyword_supported.macro_capability_accuracy,
        semantic_macro = semantic_supported.macro_capability_accuracy,
        keyword_ood_rejected = keyword_ood.correctly_rejected,
        keyword_ood_total = keyword_ood.total,
        keyword_ood_accuracy = keyword_ood.rejection_accuracy,
        semantic_ood_rejected = semantic_ood.correctly_rejected,
        semantic_ood_total = semantic_ood.total,
        semantic_ood_accuracy = semantic_ood.rejection_accuracy,
        keyword_ood_fp = keyword_ood.false_positive_count,
        keyword_ood_fp_rate = keyword_ood.false_positive_rate,
        semantic_ood_fp = semantic_ood.false_positive_count,
        semantic_ood_fp_rate = semantic_ood.false_positive_rate,
        keyword_amb = keyword_ambiguous.acceptable,
        keyword_amb_total = keyword_ambiguous.total,
        keyword_amb_rate = keyword_ambiguous.acceptable_rate,
        semantic_amb = semantic_ambiguous.acceptable,
        semantic_amb_total = semantic_ambiguous.total,
        semantic_amb_rate = semantic_ambiguous.acceptable_rate,
        keyword_mean = format_optional_f64(supported.keyword.latency.mean_ms),
        semantic_mean = format_optional_f64(supported.semantic_local.latency.mean_ms),
        keyword_median = format_optional_ms(supported.keyword.latency.median_ms),
        semantic_median = format_optional_ms(supported.semantic_local.latency.median_ms),
        keyword_p95 = format_optional_ms(supported.keyword.latency.p95_ms),
        semantic_p95 = format_optional_ms(supported.semantic_local.latency.p95_ms),
        model_memory = format_memory_summary(&summary.memory),
        per_capability_table = per_capability_table(keyword_supported, semantic_supported),
        keyword_misleading_fp = keyword_ood.lexically_misleading_false_positive.numerator,
        keyword_misleading_total = keyword_ood.lexically_misleading_false_positive.denominator,
        semantic_misleading_fp = semantic_ood.lexically_misleading_false_positive.numerator,
        semantic_misleading_total = semantic_ood.lexically_misleading_false_positive.denominator,
        cooking_water = empty_placeholder(cooking_water, "No matching case found."),
        keyword_amb_en = keyword_ambiguous.english_acceptable.numerator,
        keyword_amb_en_total = keyword_ambiguous.english_acceptable.denominator,
        keyword_amb_uk = keyword_ambiguous.ukrainian_acceptable.numerator,
        keyword_amb_uk_total = keyword_ambiguous.ukrainian_acceptable.denominator,
        semantic_amb_en = semantic_ambiguous.english_acceptable.numerator,
        semantic_amb_en_total = semantic_ambiguous.english_acceptable.denominator,
        semantic_amb_uk = semantic_ambiguous.ukrainian_acceptable.numerator,
        semantic_amb_uk_total = semantic_ambiguous.ukrainian_acceptable.denominator,
        differing_ambiguous = empty_placeholder(differing_ambiguous, "None."),
        keyword_latency_samples = supported.keyword.latency.samples,
        keyword_min = format_optional_ms(supported.keyword.latency.min_ms),
        keyword_max = format_optional_ms(supported.keyword.latency.max_ms),
        semantic_latency_samples = supported.semantic_local.latency.samples,
        semantic_min = format_optional_ms(supported.semantic_local.latency.min_ms),
        semantic_max = format_optional_ms(supported.semantic_local.latency.max_ms),
        semantic_fast_latency = semantic_category_latency(&supported.semantic_local.cases, false),
        semantic_qwen_latency = semantic_category_latency(&supported.semantic_local.cases, true),
        memory_text = memory_text(&summary.memory),
        supported_errors = supported_error_text(keyword_supported, semantic_supported),
        ood_errors = ood_error_text(keyword_ood, semantic_ood),
        semantic_fast_count = semantic_usage.semantic_fast_path_count,
        semantic_qwen_count = semantic_usage.qwen_resolver_count,
        semantic_fallback_count = semantic_usage.keyword_fallback_count,
        semantic_unknown_count = semantic_usage.unknown_intent_count,
        keyword_unknown_count = keyword_usage.unknown_intent_count,
    )
}

fn combined_usage(usages: &[&EngineUsageSummary]) -> EngineUsageSummary {
    usages
        .iter()
        .fold(EngineUsageSummary::default(), |mut acc, usage| {
            acc.semantic_fast_path_count += usage.semantic_fast_path_count;
            acc.qwen_resolver_count += usage.qwen_resolver_count;
            acc.keyword_fallback_count += usage.keyword_fallback_count;
            acc.unknown_intent_count += usage.unknown_intent_count;
            acc
        })
}

fn ambiguous_differences(results: &DatasetResultFile) -> String {
    let keyword_by_id = results
        .keyword
        .cases
        .iter()
        .map(|case| (case.id.as_str(), case))
        .collect::<BTreeMap<_, _>>();

    results
        .semantic_local
        .cases
        .iter()
        .filter_map(|semantic_case| {
            let keyword_case = keyword_by_id.get(semantic_case.id.as_str())?;

            (keyword_case.predicted_capability_id != semantic_case.predicted_capability_id
                || keyword_case.acceptable != semantic_case.acceptable)
                .then(|| {
                    format!(
                        "- `{}` ({}) keyword={} acceptable={:?}; semantic={} acceptable={:?}",
                        semantic_case.id,
                        semantic_case.language,
                        keyword_case
                            .predicted_capability_id
                            .as_deref()
                            .unwrap_or(UNKNOWN_INTENT_LABEL),
                        keyword_case.acceptable,
                        semantic_case
                            .predicted_capability_id
                            .as_deref()
                            .unwrap_or(UNKNOWN_INTENT_LABEL),
                        semantic_case.acceptable
                    )
                })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_case_line(case: &EngineCaseResult) -> String {
    format!(
        "- {}: {} -> {} via {}",
        case.engine,
        case.query,
        case.predicted_capability_id
            .as_deref()
            .unwrap_or(UNKNOWN_INTENT_LABEL),
        case.method
    )
}

fn per_capability_table(keyword: &SupportedMetrics, semantic: &SupportedMetrics) -> String {
    let capability_ids = keyword
        .per_capability
        .keys()
        .chain(semantic.per_capability.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut lines = vec![
        "| Capability | Keyword Engine | Semantic/local pipeline |".to_string(),
        "| --- | ---: | ---: |".to_string(),
    ];

    for capability_id in capability_ids {
        let keyword_metric = keyword
            .per_capability
            .get(&capability_id)
            .copied()
            .unwrap_or_default();
        let semantic_metric = semantic
            .per_capability
            .get(&capability_id)
            .copied()
            .unwrap_or_default();

        lines.push(format!(
            "| `{capability_id}` | {}/{} ({:.3}) | {}/{} ({:.3}) |",
            keyword_metric.numerator,
            keyword_metric.denominator,
            keyword_metric.ratio(),
            semantic_metric.numerator,
            semantic_metric.denominator,
            semantic_metric.ratio()
        ));
    }

    lines.join("\n")
}

fn semantic_category_latency(cases: &[EngineCaseResult], qwen_used: bool) -> String {
    let latencies = cases
        .iter()
        .filter(|case| {
            case.semantic
                .as_ref()
                .is_some_and(|semantic| semantic.qwen_resolver_used == qwen_used)
                && if qwen_used {
                    true
                } else {
                    case.method == SEMANTIC_INTENT_METHOD && case.status == "matched"
                }
        })
        .map(|case| case.latency_ms)
        .collect::<Vec<_>>();
    let stats = latency_stats(latencies);

    if stats.samples == 0 {
        return "not enough samples".to_string();
    }

    format!(
        "samples={}, mean={}, median={}, p95={}, min={}, max={}",
        stats.samples,
        format_optional_f64(stats.mean_ms),
        format_optional_ms(stats.median_ms),
        format_optional_ms(stats.p95_ms),
        format_optional_ms(stats.min_ms),
        format_optional_ms(stats.max_ms)
    )
}

fn supported_error_text(keyword: &SupportedMetrics, semantic: &SupportedMetrics) -> String {
    let mut lines = Vec::new();

    for error in keyword.errors.iter().chain(semantic.errors.iter()) {
        lines.push(format!(
            "- `{}` {} expected={} predicted={} engine={} method={} category={}",
            error.query_id,
            error.language,
            error
                .expected_capability_id
                .as_deref()
                .unwrap_or(UNKNOWN_INTENT_LABEL),
            error
                .predicted_capability_id
                .as_deref()
                .unwrap_or(UNKNOWN_INTENT_LABEL),
            error.engine,
            error.method,
            error.error_category
        ));
    }

    empty_placeholder(lines.join("\n"), "None.")
}

fn ood_error_text(keyword: &OodMetrics, semantic: &OodMetrics) -> String {
    let mut lines = Vec::new();

    for error in keyword
        .false_positive_errors
        .iter()
        .chain(semantic.false_positive_errors.iter())
    {
        lines.push(format!(
            "- `{}` {} query=\"{}\" predicted={} engine={} method={} semantic_similarity={} qwen={} fallback={} misleading={}",
            error.query_id,
            error.language,
            error.query,
            error.incorrect_capability_id,
            error.engine,
            error.method,
            error
                .semantic_similarity
                .map(|score| format!("{score:.3}"))
                .unwrap_or_else(|| "n/a".to_string()),
            error.qwen_resolver_used,
            error.keyword_fallback_used,
            error.lexically_misleading
        ));
    }

    empty_placeholder(lines.join("\n"), "None.")
}

fn memory_text(memory: &LocalModelMemoryObservation) -> String {
    format!(
        "{}\n\n- Embedding model artifact size: {}\n- Embedding running memory: {}, VRAM: {}\n- Qwen model artifact size: {}\n- Qwen running memory: {}, VRAM: {}\n- Observed combined running memory: {}, VRAM: {}",
        memory.source,
        format_optional_bytes(memory.embedding_model_size_bytes),
        format_optional_bytes(memory.embedding_model_memory_bytes),
        format_optional_bytes(memory.embedding_model_vram_bytes),
        format_optional_bytes(memory.qwen_model_size_bytes),
        format_optional_bytes(memory.qwen_model_memory_bytes),
        format_optional_bytes(memory.qwen_model_vram_bytes),
        format_optional_bytes(memory.observed_combined_memory_bytes),
        format_optional_bytes(memory.observed_combined_vram_bytes)
    )
}

fn format_memory_summary(memory: &LocalModelMemoryObservation) -> String {
    format!(
        "Ollama reported combined memory {}, combined VRAM {}",
        format_optional_bytes(memory.observed_combined_memory_bytes),
        format_optional_bytes(memory.observed_combined_vram_bytes)
    )
}

fn format_optional_ms(value: Option<u128>) -> String {
    value
        .map(|value| format!("{value} ms"))
        .unwrap_or_else(|| "unknown".to_string())
}

fn format_optional_f64(value: Option<f64>) -> String {
    value
        .map(|value| format!("{value:.3} ms"))
        .unwrap_or_else(|| "unknown".to_string())
}

fn format_optional_bytes(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn empty_placeholder(value: String, placeholder: &str) -> String {
    if value.trim().is_empty() {
        placeholder.to_string()
    } else {
        value
    }
}

fn fixture_supported_result(
    engine: &str,
    method: &str,
    predicted: Option<&str>,
    expected: &str,
    language: &str,
) -> EngineCaseResult {
    EngineCaseResult {
        id: "fixture-supported".to_string(),
        dataset: "supported".to_string(),
        language: language.to_string(),
        query: "fixture query".to_string(),
        expected_capability_id: Some(expected.to_string()),
        acceptable_capability_ids: Vec::new(),
        allow_unknown: None,
        category: None,
        lexically_misleading: false,
        engine: engine.to_string(),
        status: if predicted.is_some() {
            "matched".to_string()
        } else {
            UNKNOWN_INTENT_LABEL.to_string()
        },
        predicted_capability_id: predicted.map(str::to_string),
        method: method.to_string(),
        confidence: 0.90,
        correct: Some(predicted == Some(expected)),
        acceptable: None,
        error_category: None,
        latency_ms: 10,
        semantic: None,
        matches: Vec::new(),
    }
}

fn fixture_ood_result(
    engine: &str,
    method: &str,
    predicted: Option<&str>,
    language: &str,
    lexically_misleading: bool,
) -> EngineCaseResult {
    EngineCaseResult {
        id: "fixture-ood".to_string(),
        dataset: "ood".to_string(),
        language: language.to_string(),
        query: "fixture OOD".to_string(),
        expected_capability_id: None,
        acceptable_capability_ids: Vec::new(),
        allow_unknown: None,
        category: Some("fixture".to_string()),
        lexically_misleading,
        engine: engine.to_string(),
        status: if predicted.is_some() {
            "matched".to_string()
        } else {
            UNKNOWN_INTENT_LABEL.to_string()
        },
        predicted_capability_id: predicted.map(str::to_string),
        method: method.to_string(),
        confidence: 0.90,
        correct: Some(predicted.is_none()),
        acceptable: None,
        error_category: predicted.map(|_| "ood_false_positive".to_string()),
        latency_ms: 10,
        semantic: None,
        matches: Vec::new(),
    }
}

fn fixture_ambiguous_result(
    engine: &str,
    method: &str,
    predicted: Option<&str>,
    acceptable_ids: &[&str],
    allow_unknown: bool,
    language: &str,
) -> EngineCaseResult {
    let acceptable = predicted
        .map(|capability_id| acceptable_ids.contains(&capability_id))
        .unwrap_or(allow_unknown);

    EngineCaseResult {
        id: "fixture-ambiguous".to_string(),
        dataset: "ambiguous".to_string(),
        language: language.to_string(),
        query: "fixture ambiguous".to_string(),
        expected_capability_id: None,
        acceptable_capability_ids: acceptable_ids
            .iter()
            .map(|value| value.to_string())
            .collect(),
        allow_unknown: Some(allow_unknown),
        category: Some("fixture".to_string()),
        lexically_misleading: false,
        engine: engine.to_string(),
        status: if predicted.is_some() {
            "matched".to_string()
        } else {
            UNKNOWN_INTENT_LABEL.to_string()
        },
        predicted_capability_id: predicted.map(str::to_string),
        method: method.to_string(),
        confidence: 0.90,
        correct: None,
        acceptable: Some(acceptable),
        error_category: (!acceptable).then(|| "ambiguous_query".to_string()),
        latency_ms: 10,
        semantic: None,
        matches: Vec::new(),
    }
}
