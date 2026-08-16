// File overview: Runs the production recommendation flow from query normalization through intent, candidates, ranking, and explanations.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

use serde::Serialize;

use crate::candidate_resolution::{self, CandidateResolutionError};
use crate::capability_discovery::{
    self, CapabilityDiscoveryError, CapabilityEmbeddingProvider, SemanticRejectionReason,
    SemanticShortlistResolverProvider, SEEDED_CAPABILITY_ORIGIN,
};
use crate::database::models::{CapabilityExampleRecord, CapabilityRecord};
use crate::database::Repository;
use crate::hybrid_retrieval::{document_matches_from_lexical, hybrid_retrieve, DocumentMatch};
use crate::keyword_intent_engine::{
    IntentClassification, IntentClassificationStatus, IntentExample, KeywordIntentEngine,
    KeywordIntentEngineError, KEYWORD_FAST_PATH_INTENT_METHOD,
};
use crate::local_ai::OllamaProvider;
use crate::query_normalization::{normalize_query, QueryLanguage};
use crate::recommendation_explanation::{self, ExplainedRecommendation};
use crate::recommendation_ranking;

pub type RecommendationPipelineResultValue<T> = Result<T, RecommendationPipelineError>;

/// Document/metadata evidence found for this query, independent of whether
/// a capability was resolved. See `hybrid_retrieval::hybrid_retrieve`.
const DOCUMENT_MATCH_LIMIT: usize = 5;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationPipelineResult {
    pub original_query: String,
    pub normalized_query: String,
    pub language: QueryLanguage,
    pub tokens: Vec<String>,
    pub intent: IntentClassification,
    pub capability: Option<CapabilityRecord>,
    pub status: RecommendationPipelineStatus,
    pub candidate_count: usize,
    pub recommendations: Vec<ExplainedRecommendation>,
    /// Which stage rejected the query, when `status` is not `Recommendations`.
    /// One of `gate_rejected`, `below_min_score`, `no_candidates`,
    /// `semantic_unavailable`, `documents_found`, or `None` when the query
    /// matched.
    pub rejection_reason: Option<String>,
    /// Document/application-metadata evidence from hybrid retrieval,
    /// additive to `recommendations`. Populated whenever hybrid retrieval
    /// finds matching text, including when `status` is not
    /// `Recommendations` -- this is what lets an out-of-catalog query like
    /// `мікрофон` return something even though no capability matches it.
    pub document_matches: Vec<DocumentMatch>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecommendationPipelineStatus {
    Recommendations,
    UnknownIntent,
    NoCandidates,
    SemanticUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecommendationPipelineError {
    Repository { message: String },
    IntentEngine { message: String },
    CandidateResolution(CandidateResolutionError),
}

impl fmt::Display for RecommendationPipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository { message } => formatter.write_str(message),
            Self::IntentEngine { message } => formatter.write_str(message),
            Self::CandidateResolution(error) => error.fmt(formatter),
        }
    }
}

impl Error for RecommendationPipelineError {}

impl From<rusqlite::Error> for RecommendationPipelineError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

impl From<KeywordIntentEngineError> for RecommendationPipelineError {
    fn from(error: KeywordIntentEngineError) -> Self {
        Self::IntentEngine {
            message: error.to_string(),
        }
    }
}

impl From<CandidateResolutionError> for RecommendationPipelineError {
    fn from(error: CandidateResolutionError) -> Self {
        Self::CandidateResolution(error)
    }
}

impl From<CapabilityDiscoveryError> for RecommendationPipelineError {
    fn from(error: CapabilityDiscoveryError) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

pub(crate) fn get_recommendations_for_query(
    repository: &Repository,
    platform: &str,
    query: &str,
) -> RecommendationPipelineResultValue<RecommendationPipelineResult> {
    let provider = OllamaProvider::default();

    get_recommendations_for_query_with_provider(repository, platform, query, &provider)
}

pub(crate) fn get_recommendations_for_query_with_provider<P>(
    repository: &Repository,
    platform: &str,
    query: &str,
    local_model_provider: &P,
) -> RecommendationPipelineResultValue<RecommendationPipelineResult>
where
    P: CapabilityEmbeddingProvider + SemanticShortlistResolverProvider,
{
    let normalized_query = normalize_query(query);
    let capabilities = repository.list_capabilities()?;
    let keyword_engine = keyword_intent_engine_from_repository(repository)?;
    let resolved_intent = resolve_intent(
        repository,
        &normalized_query,
        &capabilities,
        &keyword_engine,
        local_model_provider,
    );
    let intent = resolved_intent.intent;
    let document_matches = document_matches_for_query(
        repository,
        &normalized_query,
        &capabilities,
        platform,
        &intent,
        local_model_provider,
    )?;

    if intent.status == IntentClassificationStatus::Unknown {
        let (status, rejection_reason) = if resolved_intent.semantic_unavailable {
            (
                RecommendationPipelineStatus::SemanticUnavailable,
                Some(SEMANTIC_UNAVAILABLE_REJECTION_REASON.to_string()),
            )
        } else if !document_matches.is_empty() {
            (
                RecommendationPipelineStatus::UnknownIntent,
                Some(DOCUMENTS_FOUND_REJECTION_REASON.to_string()),
            )
        } else {
            (
                RecommendationPipelineStatus::UnknownIntent,
                Some(
                    resolved_intent
                        .rejection_reason
                        .map(SemanticRejectionReason::as_str)
                        .unwrap_or(BELOW_MIN_SCORE_REJECTION_REASON)
                        .to_string(),
                ),
            )
        };

        return Ok(RecommendationPipelineResult {
            original_query: normalized_query.original,
            normalized_query: normalized_query.normalized,
            language: normalized_query.language,
            tokens: normalized_query.tokens,
            intent,
            capability: None,
            status,
            candidate_count: 0,
            recommendations: Vec::new(),
            rejection_reason,
            document_matches,
        });
    }

    let capability_id = intent
        .capability_id
        .as_deref()
        .expect("matched intent includes a capability id");
    let capability = capability_context(&capabilities, capability_id);
    let candidates = candidate_resolution::resolve_candidates(repository, platform, capability_id)?;
    let candidate_count = candidates.len();

    if candidates.is_empty() {
        return Ok(RecommendationPipelineResult {
            original_query: normalized_query.original,
            normalized_query: normalized_query.normalized,
            language: normalized_query.language,
            tokens: normalized_query.tokens,
            intent,
            capability,
            status: RecommendationPipelineStatus::NoCandidates,
            candidate_count,
            recommendations: Vec::new(),
            rejection_reason: Some(NO_CANDIDATES_REJECTION_REASON.to_string()),
            document_matches,
        });
    }

    let ranked_recommendations = recommendation_ranking::rank_candidates(capability_id, candidates);
    let recommendations = recommendation_explanation::explain_ranked_recommendations(
        ranked_recommendations,
        normalized_query.language,
    );
    let (status, rejection_reason) = if recommendations.is_empty() {
        (
            RecommendationPipelineStatus::NoCandidates,
            Some(NO_CANDIDATES_REJECTION_REASON.to_string()),
        )
    } else {
        (RecommendationPipelineStatus::Recommendations, None)
    };

    Ok(RecommendationPipelineResult {
        original_query: normalized_query.original,
        normalized_query: normalized_query.normalized,
        language: normalized_query.language,
        tokens: normalized_query.tokens,
        intent,
        capability,
        status,
        candidate_count,
        recommendations,
        rejection_reason,
        document_matches,
    })
}

/// Populates `document_matches`. When a capability already resolved
/// (keyword fast path or semantic match), only the cheap, model-free
/// lexical channel runs: that query already has a confident answer, so
/// document evidence is a nice-to-have, not worth a second round of
/// embedding calls on top of what `resolve_intent` already paid for one
/// value, or the fast path's deliberately zero-cost invariant (see
/// `keyword_fast_path_does_not_call_embedding_or_qwen`).
///
/// When intent resolution came back `Unknown`, full hybrid retrieval (all
/// three channels) runs: this is the case the Phase 2a brief targets --
/// `мікрофон` has no capability to match, so document/metadata evidence is
/// the only thing that can make the query return anything at all. If the
/// embedding provider is down, `hybrid_retrieve` degrades to lexical-only on
/// its own (matching `classify_intent_with_semantic_retrieval_outcome`'s
/// existing convention of treating any semantic-retrieval failure as
/// "unavailable" rather than a hard error).
fn document_matches_for_query<P>(
    repository: &Repository,
    normalized_query: &crate::query_normalization::NormalizedQuery,
    capabilities: &[CapabilityRecord],
    platform: &str,
    intent: &IntentClassification,
    local_model_provider: &P,
) -> RecommendationPipelineResultValue<Vec<DocumentMatch>>
where
    P: CapabilityEmbeddingProvider,
{
    if intent.status != IntentClassificationStatus::Unknown {
        let chunk_matches = crate::document_knowledge::retrieve_document_chunks_lexical(
            repository,
            normalized_query,
            None,
            DOCUMENT_MATCH_LIMIT,
        )?;

        return Ok(document_matches_from_lexical(chunk_matches));
    }

    let outcome = hybrid_retrieve(
        repository,
        normalized_query,
        capabilities,
        platform,
        None,
        DOCUMENT_MATCH_LIMIT,
        local_model_provider,
    )?;

    Ok(outcome.document_matches())
}

const NO_CANDIDATES_REJECTION_REASON: &str = "no_candidates";
const SEMANTIC_UNAVAILABLE_REJECTION_REASON: &str = "semantic_unavailable";
const BELOW_MIN_SCORE_REJECTION_REASON: &str = "below_min_score";
/// No capability resolved, but hybrid retrieval found matching document or
/// application-metadata evidence anyway -- `document_matches` is non-empty.
const DOCUMENTS_FOUND_REJECTION_REASON: &str = "documents_found";

#[derive(Clone, Debug, PartialEq)]
struct ResolvedIntent {
    intent: IntentClassification,
    semantic_unavailable: bool,
    rejection_reason: Option<SemanticRejectionReason>,
}

struct SeededKeywordIntentEngine {
    engine: KeywordIntentEngine,
    seeded_capability_ids: BTreeSet<String>,
}

fn keyword_intent_engine_from_repository(
    repository: &Repository,
) -> RecommendationPipelineResultValue<SeededKeywordIntentEngine> {
    let seeded_capability_ids = repository
        .list_capability_details()?
        .iter()
        .filter(|capability| capability.origin == SEEDED_CAPABILITY_ORIGIN)
        .map(|capability| capability.id.clone())
        .collect::<BTreeSet<_>>();
    let examples = repository
        .list_capability_examples()?
        .into_iter()
        .filter(|record| seeded_capability_ids.contains(&record.capability_id))
        .map(intent_example_from_record)
        .collect::<Vec<_>>();

    Ok(SeededKeywordIntentEngine {
        engine: KeywordIntentEngine::new(seeded_capability_ids.iter().cloned(), examples)?,
        seeded_capability_ids,
    })
}

fn resolve_intent<P>(
    repository: &Repository,
    normalized_query: &crate::query_normalization::NormalizedQuery,
    capabilities: &[CapabilityRecord],
    keyword_engine: &SeededKeywordIntentEngine,
    local_model_provider: &P,
) -> ResolvedIntent
where
    P: CapabilityEmbeddingProvider + SemanticShortlistResolverProvider,
{
    let keyword_intent = keyword_engine.engine.classify(normalized_query);

    if keyword_fast_path_is_eligible(
        &keyword_intent,
        capabilities,
        &keyword_engine.seeded_capability_ids,
    ) {
        return ResolvedIntent {
            intent: keyword_fast_path_intent(keyword_intent),
            semantic_unavailable: false,
            rejection_reason: None,
        };
    }

    let outcome = capability_discovery::classify_intent_with_semantic_retrieval_outcome(
        repository,
        normalized_query,
        capabilities,
        &keyword_engine.engine,
        local_model_provider,
        local_model_provider,
    );

    ResolvedIntent {
        intent: outcome.intent,
        semantic_unavailable: outcome.semantic_unavailable,
        rejection_reason: outcome.rejection_reason,
    }
}

fn capability_context(
    capabilities: &[CapabilityRecord],
    capability_id: &str,
) -> Option<CapabilityRecord> {
    capabilities
        .iter()
        .find(|capability| capability.id == capability_id)
        .cloned()
}

fn keyword_fast_path_is_eligible(
    intent: &IntentClassification,
    capabilities: &[CapabilityRecord],
    seeded_capability_ids: &BTreeSet<String>,
) -> bool {
    if intent.status != IntentClassificationStatus::Matched {
        return false;
    }

    let Some(capability_id) = intent.capability_id.as_deref() else {
        return false;
    };

    seeded_capability_ids.contains(capability_id)
        && capabilities
            .iter()
            .any(|capability| capability.id == capability_id)
}

fn keyword_fast_path_intent(mut intent: IntentClassification) -> IntentClassification {
    intent.method = KEYWORD_FAST_PATH_INTENT_METHOD.to_string();
    intent
}

fn intent_example_from_record(record: CapabilityExampleRecord) -> IntentExample {
    IntentExample::with_id(
        record.id,
        record.capability_id,
        record.text,
        record.language,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    #[cfg(target_os = "macos")]
    use std::path::PathBuf;

    use serde::Deserialize;

    use crate::application_capability_resolution::resolve_detected_application_capabilities;
    use crate::capability_discovery::{
        CapabilityDiscoveryError, CapabilityDiscoveryResult, CapabilityEmbeddingBatch,
        CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, SemanticShortlistResolverProvider,
        SemanticShortlistResolverRequest, SemanticShortlistResolverResponse,
        DISCOVERED_CAPABILITY_ORIGIN, SEMANTIC_INTENT_METHOD, SEMANTIC_SHORTLIST_RESOLVER_METHOD,
    };
    use crate::database::models::{
        ApplicationMetadataRecord, CapabilityEvidenceRecord, CapabilityRecord,
        DetectedApplicationRecord, DocumentChunkRecord, DocumentationSourceRecord,
    };
    use crate::database::{seed_initial_data, DatabaseResult, Repository};
    use crate::keyword_intent_engine::KEYWORD_FAST_PATH_INTENT_METHOD;
    use crate::local_ai::{
        self, LocalModelInfo, LocalModelProvider, LocalModelProviderError,
        LocalModelProviderResult, LocalModelProviderStatus, OllamaProvider,
        KEYWORD_FALLBACK_INTENT_METHOD, LOCAL_MODEL_SELECTED_SETTING_KEY,
        RECOMMENDED_LOCAL_INTENT_MODEL_ID,
    };
    use crate::recommendation_explanation::{ExplainedRecommendation, ExplanationReasonKind};

    use super::*;

    const PLATFORM: &str = "macos";
    const ALL_CAPABILITY_IDS: &[&str] = &[
        "screen.capture",
        "screen.record",
        "image.ocr",
        "image.resize",
        "image.convert",
        "video.compress",
        "video.convert",
        "pdf.merge",
        "pdf.split",
        "files.batch_rename",
        "files.archive",
        "system.info",
    ];
    const SUPPORTED_INTENT_DATASET_JSON: &str =
        include_str!("../../evaluation/intent-dataset/queries.json");

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct SupportedIntentRecord {
        #[serde(rename = "id")]
        _id: String,
        #[serde(rename = "language")]
        _language: String,
        query: String,
        capability_id: String,
    }

    /// Raw shape of every record in `evaluation/intent-dataset/queries.json`,
    /// including the Phase 2a §2.5 `intent-doc-*` document-match regression
    /// additions (e.g. `мікрофон`), which have no capability in the seeded
    /// catalog and so no `capabilityId` -- see
    /// `evaluation/intent-dataset/README.md`. Used only to filter the
    /// original 120-query supported set out of the full dataset for
    /// `hybrid_router_keeps_seeded_dataset_on_keyword_fast_path`, which
    /// specifically asserts that every one of those (and only those)
    /// queries is resolved without ever calling the embedding/local-model
    /// provider.
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct RawIntentDatasetRecord {
        id: String,
        #[serde(rename = "language")]
        _language: String,
        query: String,
        capability_id: Option<String>,
        #[allow(dead_code)]
        expected_application_identifier: Option<String>,
    }

    #[test]
    fn recognizable_query_returns_ranked_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let result = run_pipeline(&repository, "merge pdf files")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.candidate_count, 1);
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-preview"
        );

        Ok(())
    }

    #[test]
    fn ukrainian_recognizable_query_returns_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let result = run_pipeline(&repository, "Об'єднати кілька PDF в один файл")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.language, QueryLanguage::Ukrainian);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].explanation.language,
            QueryLanguage::Ukrainian
        );

        Ok(())
    }

    #[test]
    fn english_recognizable_query_returns_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = run_pipeline(&repository, "Take a screenshot of the active window")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.language, QueryLanguage::English);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].explanation.language,
            QueryLanguage::English
        );

        Ok(())
    }

    #[test]
    fn keyword_fast_path_does_not_call_embedding_or_qwen() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;
        let provider = PanicSemanticProvider;

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "зробити скріншот",
            &provider,
        )?;

        assert_eq!(result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.candidate_count, 1);

        Ok(())
    }

    #[test]
    fn keyword_fast_path_with_no_candidates_does_not_reinterpret_semantically() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;
        let provider = PanicSemanticProvider;

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "compress video",
            &provider,
        )?;

        assert_eq!(result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("video.compress")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn local_ai_unavailable_does_not_break_keyword_supported_queries() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = run_pipeline(&repository, "take a screenshot")?;

        assert_eq!(result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD);
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );

        Ok(())
    }

    #[test]
    fn unknown_query_returns_unknown_intent_without_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = LowRelevanceSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "What should I cook tonight?",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.status, IntentClassificationStatus::Unknown);
        assert_eq!(result.intent.capability_id, None);
        assert_eq!(result.capability, None);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(result.rejection_reason.as_deref(), Some("below_min_score"));

        Ok(())
    }

    #[test]
    fn cooking_water_regression_returns_unknown_intent() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = LowRelevanceSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "приготувати воду",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.status, IntentClassificationStatus::Unknown);
        assert_eq!(result.intent.capability_id, None);
        assert_ne!(
            result.intent.capability_id.as_deref(),
            Some("files.archive")
        );
        assert_eq!(result.capability, None);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(result.rejection_reason.as_deref(), Some("below_min_score"));

        Ok(())
    }

    #[test]
    fn unknown_intent_with_metadata_evidence_reports_documents_found() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        repository.upsert_detected_application(&detected_application(
            "detected-quicktime",
            "QuickTime Player",
            None,
        ))?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-quicktime-mic".to_string(),
            detected_application_id: "detected-quicktime".to_string(),
            source_type: "info_plist".to_string(),
            metadata_key: "NSMicrophoneUsageDescription".to_string(),
            metadata_value: "QuickTime Player needs microphone access to record audio.".to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        })?;
        let provider = LowRelevanceSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "microphone",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.capability_id, None);
        assert_eq!(result.rejection_reason.as_deref(), Some("documents_found"));
        assert_eq!(result.document_matches.len(), 1);
        assert_eq!(
            result.document_matches[0].detected_application.id,
            "detected-quicktime"
        );
        assert!(result.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn keyword_fast_path_result_still_surfaces_lexical_document_matches() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;
        repository.upsert_detected_application(&detected_application(
            "detected-quicktime",
            "QuickTime Player",
            None,
        ))?;
        repository.upsert_documentation_source(&documentation_source("detected-quicktime"))?;
        repository.upsert_document_chunk(&document_chunk(
            "detected-quicktime",
            "Take a screenshot of your Mac using the QuickTime menu bar item.",
        ))?;
        let provider = PanicSemanticProvider;

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "take a screenshot",
            &provider,
        )?;

        assert_eq!(result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD);
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.document_matches.len(), 1);
        assert_eq!(
            result.document_matches[0].detected_application.id,
            "detected-quicktime"
        );
        assert_eq!(
            result.document_matches[0].channels,
            vec![crate::hybrid_retrieval::RetrievalChannel::Lexical]
        );

        Ok(())
    }

    #[test]
    fn semantic_unavailable_still_surfaces_lexical_document_matches() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        repository.upsert_detected_application(&detected_application(
            "detected-quicktime",
            "QuickTime Player",
            None,
        ))?;
        repository.upsert_documentation_source(&documentation_source("detected-quicktime"))?;
        repository.upsert_document_chunk(&document_chunk(
            "detected-quicktime",
            "Record audio from the built-in microphone.",
        ))?;

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "microphone",
            &UnavailableLocalModelProvider,
        )?;

        assert_eq!(
            result.status,
            RecommendationPipelineStatus::SemanticUnavailable
        );
        assert_eq!(result.document_matches.len(), 1);
        assert_eq!(
            result.document_matches[0].detected_application.id,
            "detected-quicktime"
        );

        Ok(())
    }

    #[test]
    fn recognized_capability_without_local_candidates_returns_no_candidates() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;

        let result = run_pipeline(&repository, "compress video")?;

        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("video.compress")
        );
        assert_eq!(
            result
                .capability
                .as_ref()
                .map(|capability| capability.id.as_str()),
            Some("video.compress")
        );
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(result.rejection_reason.as_deref(), Some("no_candidates"));

        Ok(())
    }

    #[test]
    fn successful_result_contains_at_most_three_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository()?;

        for index in 0..4 {
            let detected_application_id = format!("detected-recorder-{index}");
            repository.upsert_detected_application(&detected_application(
                &detected_application_id,
                &format!("Recorder {index}"),
                None,
            ))?;
            repository.upsert_capability_evidence(&capability_evidence(
                &format!("evidence-recorder-{index}"),
                &detected_application_id,
                "screen.record",
                0.95 - (index as f64 * 0.05),
            ))?;
        }

        let result = run_pipeline(&repository, "record my screen")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.candidate_count, 4);
        assert_eq!(result.recommendations.len(), 3);

        Ok(())
    }

    #[test]
    fn intent_confidence_method_and_alternatives_are_preserved() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = run_pipeline(&repository, "take a screenshot")?;

        assert_eq!(result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD);
        assert!(result.intent.confidence > 0.0);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );
        assert!(result.intent.alternatives.len() <= 3);

        Ok(())
    }

    #[test]
    fn ranking_score_and_factors_are_preserved() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-archive",
            "Archive Utility",
            Some("macos-archive-utility"),
            "files.archive",
            0.95,
        )?;

        let result = run_pipeline(&repository, "Unpack this zip archive")?;

        let recommendation = result
            .recommendations
            .first()
            .expect("pipeline should return a ranked recommendation");

        assert!(recommendation.ranking_score > 0.0);
        assert!(!recommendation.factors.is_empty());

        Ok(())
    }

    #[test]
    fn successful_pipeline_recommendations_include_explanations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = run_pipeline(&repository, "take a screenshot")?;

        let recommendation = result
            .recommendations
            .first()
            .expect("pipeline should return an explained recommendation");

        assert!(!recommendation.explanation.reasons.is_empty());
        assert_eq!(recommendation.explanation.language, QueryLanguage::English);
        assert!(recommendation
            .explanation
            .reasons
            .iter()
            .any(|reason| reason.kind == ExplanationReasonKind::CapabilityEvidence));

        Ok(())
    }

    #[test]
    fn preview_ocr_queries_return_evidence_backed_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_preview_ocr_candidate()?;

        for (query, expected_language) in [
            ("extract text from image", QueryLanguage::English),
            ("copy text from a photo", QueryLanguage::English),
            ("витягнути текст із зображення", QueryLanguage::Ukrainian),
            ("скопіювати текст з фото", QueryLanguage::Ukrainian),
        ] {
            let result = run_pipeline(&repository, query)?;

            assert_eq!(
                result.status,
                RecommendationPipelineStatus::Recommendations,
                "{query}"
            );
            assert_eq!(result.language, expected_language, "{query}");
            assert_eq!(
                result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD,
                "{query}"
            );
            assert_eq!(result.intent.capability_id.as_deref(), Some("image.ocr"));
            assert_eq!(result.candidate_count, 1);

            let recommendation = result
                .recommendations
                .first()
                .expect("Preview should be recommended for OCR");

            assert_eq!(
                recommendation.candidate.detected_application.name,
                "Preview"
            );
            assert_eq!(
                recommendation
                    .candidate
                    .catalog_application
                    .as_ref()
                    .map(|application| application.id.as_str()),
                Some("macos-preview")
            );
            assert_eq!(
                recommendation.candidate.strongest_evidence.source_reference,
                "application_capabilities:macos-preview:image.ocr"
            );
            assert_eq!(
                recommendation.candidate.strongest_evidence.inference_method,
                "curated"
            );
            assert_eq!(recommendation.ranking_score, 84.5);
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
            assert!(recommendation
                .explanation
                .reasons
                .iter()
                .any(|reason| reason.kind == ExplanationReasonKind::SystemTool));
        }

        Ok(())
    }

    #[test]
    fn unknown_and_no_candidate_pipeline_states_do_not_fabricate_explanations() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;
        let provider = LowRelevanceSemanticProvider::default();

        let unknown = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "What should I cook tonight?",
            &provider,
        )?;
        let no_candidates = run_pipeline(&repository, "compress video")?;

        assert_eq!(unknown.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(unknown.intent.capability_id, None);
        assert_eq!(unknown.capability, None);
        assert!(unknown.recommendations.is_empty());
        assert_eq!(
            no_candidates.status,
            RecommendationPipelineStatus::NoCandidates
        );
        assert_eq!(
            no_candidates
                .capability
                .as_ref()
                .map(|capability| capability.id.as_str()),
            Some("video.compress")
        );
        assert!(no_candidates.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn invalid_pipeline_setup_returns_structured_error() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let error = run_pipeline(&repository, "merge pdf")
            .expect_err("empty capability catalog should be an infrastructure error");

        assert!(matches!(
            error,
            RecommendationPipelineError::IntentEngine { .. }
        ));

        Ok(())
    }

    #[test]
    fn same_query_and_device_state_are_deterministic() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let first = run_pipeline(&repository, "merge pdf files")?;
        let second = run_pipeline(&repository, "merge pdf files")?;

        assert_eq!(first, second);

        Ok(())
    }

    #[test]
    fn runtime_pipeline_does_not_require_evaluation_dataset() -> DatabaseResult<()> {
        let repository = repository_with_capabilities_only()?;
        assert_eq!(repository.count_capability_examples()?, 0);
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-tool",
            "PDF Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pdf-tool",
            "detected-pdf-tool",
            "pdf.merge",
            0.85,
        ))?;

        let result = run_pipeline(&repository, "merge pdf")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));

        Ok(())
    }

    #[test]
    fn hybrid_router_keeps_seeded_dataset_on_keyword_fast_path() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = PanicSemanticProvider;
        let records =
            serde_json::from_str::<Vec<RawIntentDatasetRecord>>(SUPPORTED_INTENT_DATASET_JSON)
                .expect("supported intent fixture should parse")
                .into_iter()
                .filter(|record| !record.id.starts_with("intent-doc-"))
                .map(|record| SupportedIntentRecord {
                    _id: record.id,
                    _language: record._language,
                    query: record.query,
                    capability_id: record
                        .capability_id
                        .expect("non intent-doc-* dataset records must have a capabilityId"),
                })
                .collect::<Vec<_>>();

        assert_eq!(records.len(), 120);

        for record in records {
            let result = get_recommendations_for_query_with_provider(
                &repository,
                PLATFORM,
                &record.query,
                &provider,
            )?;

            assert_eq!(
                result.intent.method, KEYWORD_FAST_PATH_INTENT_METHOD,
                "seeded query should use keyword fast path: {}",
                record.query
            );
            assert_eq!(
                result.intent.capability_id.as_deref(),
                Some(record.capability_id.as_str()),
                "seeded query mapped unexpectedly: {}",
                record.query
            );
        }

        Ok(())
    }

    #[test]
    fn semantic_fallback_enters_normal_candidate_and_ranking_pipeline() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;
        let provider = FixtureSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "staple these documents together",
            &provider,
        )?;

        assert!(matches!(
            result.intent.method.as_str(),
            SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD
        ));
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-preview"
        );
        assert!(result.recommendations[0].ranking_score > 0.0);
        assert!(provider.embedding_calls.get() > 0);
        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn semantic_intent_does_not_make_unbacked_candidate_eligible() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;
        let provider = FixtureSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "make this file smaller",
            &provider,
        )?;

        assert!(matches!(
            result.intent.method.as_str(),
            SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD
        ));
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("video.compress")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(
            result
                .capability
                .as_ref()
                .map(|capability| capability.id.as_str()),
            Some("video.compress")
        );
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(provider.embedding_calls.get(), 2);
        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn semantic_discovered_capability_without_candidates_returns_no_candidates(
    ) -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        repository.upsert_capability_with_origin(
            &CapabilityRecord {
                id: "discovered.database_backup".to_string(),
                name: "Database backup".to_string(),
                description: "Create a backup of a PostgreSQL database.".to_string(),
            },
            DISCOVERED_CAPABILITY_ORIGIN,
        )?;
        let mut linux_application =
            detected_application("detected-linux-pgadmin", "pgAdmin 4", None);
        linux_application.platform = "linux".to_string();
        repository.upsert_detected_application(&linux_application)?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-linux-pgadmin-database-backup",
            "detected-linux-pgadmin",
            "discovered.database_backup",
            0.72,
        ))?;
        let provider = FixtureSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "backup a postgres database",
            &provider,
        )?;

        assert!(matches!(
            result.intent.method.as_str(),
            SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD
        ));
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("discovered.database_backup")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(
            result
                .capability
                .as_ref()
                .map(|capability| capability.name.as_str()),
            Some("Database backup")
        );
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(provider.embedding_calls.get(), 2);
        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn semantic_fallback_can_select_discovered_capability_without_keyword_rule(
    ) -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        repository.upsert_capability_with_origin(
            &CapabilityRecord {
                id: "discovered.database_backup".to_string(),
                name: "Database backup".to_string(),
                description: "Create a backup of a PostgreSQL database.".to_string(),
            },
            DISCOVERED_CAPABILITY_ORIGIN,
        )?;
        repository.upsert_detected_application(&detected_application(
            "detected-pgadmin",
            "pgAdmin 4",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pgadmin-database-backup",
            "detected-pgadmin",
            "discovered.database_backup",
            0.72,
        ))?;
        let keyword_engine = keyword_intent_engine_from_repository(&repository)?;
        let keyword_result = keyword_engine
            .engine
            .classify(&normalize_query("backup a postgres database"));
        let provider = FixtureSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "backup a postgres database",
            &provider,
        )?;

        assert_eq!(keyword_result.status, IntentClassificationStatus::Unknown);
        assert!(matches!(
            result.intent.method.as_str(),
            SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD
        ));
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("discovered.database_backup")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-pgadmin"
        );
        assert!(provider.embedding_calls.get() > 0);
        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn vague_queries_return_unknown_intent_with_noisy_discovered_catalog() -> DatabaseResult<()> {
        let repository = noisy_discovered_catalog_repository()?;
        let provider = NoisyDiscoveredSemanticProvider::default();

        for query in [
            "test",
            "hello",
            "app",
            "do something",
            "help",
            "database",
            "quick search",
        ] {
            let result = get_recommendations_for_query_with_provider(
                &repository,
                PLATFORM,
                query,
                &provider,
            )?;

            assert_eq!(
                result.status,
                RecommendationPipelineStatus::UnknownIntent,
                "{query}"
            );
            assert_eq!(result.intent.capability_id, None, "{query}");
            assert_eq!(result.candidate_count, 0, "{query}");
        }

        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn specific_discovered_query_reaches_candidate_resolver() -> DatabaseResult<()> {
        let repository = noisy_discovered_catalog_repository()?;
        let provider = NoisyDiscoveredSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "search objects in database",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("discovered.search_objects")
        );
        assert!(matches!(
            result.intent.method.as_str(),
            SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD
        ));
        assert_eq!(result.candidate_count, 1);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-pgadmin"
        );

        Ok(())
    }

    #[test]
    fn concise_seeded_action_query_is_not_rejected_by_specificity_gate() -> DatabaseResult<()> {
        let repository = noisy_discovered_catalog_repository()?;
        let provider = NoisyDiscoveredSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "archive",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("files.archive")
        );

        Ok(())
    }

    #[test]
    fn ambiguous_semantic_fallback_invokes_qwen_shortlist_resolver() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = AmbiguousPdfSemanticProvider::returning(Some("pdf.split"));

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "pdf pages",
            &provider,
        )?;

        assert_eq!(result.intent.method, SEMANTIC_SHORTLIST_RESOLVER_METHOD);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.split"));
        assert_eq!(provider.embedding_calls.get(), 2);
        assert_eq!(provider.resolver_calls.get(), 1);
        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);

        Ok(())
    }

    #[test]
    fn shortlist_resolver_declining_every_candidate_is_gate_rejected() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = AmbiguousPdfSemanticProvider::returning(None);

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "pdf pages",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.capability_id, None);
        assert_eq!(provider.resolver_calls.get(), 1);
        assert_eq!(result.rejection_reason.as_deref(), Some("gate_rejected"));

        Ok(())
    }

    #[test]
    fn low_relevance_semantic_fallback_returns_unknown_intent() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = LowRelevanceSemanticProvider::default();

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "приготувати воду",
            &provider,
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.method, SEMANTIC_INTENT_METHOD);
        assert_eq!(result.intent.capability_id, None);
        assert_ne!(
            result.intent.capability_id.as_deref(),
            Some("files.archive")
        );
        assert_eq!(provider.resolver_calls.get(), 0);

        Ok(())
    }

    #[test]
    fn semantic_infrastructure_failure_after_keyword_miss_does_not_recommend() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;
        repository.upsert_capability_with_origin(
            &CapabilityRecord {
                id: "discovered.database_backup".to_string(),
                name: "Database backup".to_string(),
                description: "Create a backup of a PostgreSQL database.".to_string(),
            },
            DISCOVERED_CAPABILITY_ORIGIN,
        )?;
        repository.upsert_detected_application(&detected_application(
            "detected-pgadmin",
            "pgAdmin 4",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pgadmin-database-backup",
            "detected-pgadmin",
            "discovered.database_backup",
            0.72,
        ))?;

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "backup a postgres database",
            &UnavailableLocalModelProvider,
        )?;

        assert_eq!(
            result.status,
            RecommendationPipelineStatus::SemanticUnavailable
        );
        assert_eq!(result.intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
        assert_eq!(result.intent.capability_id, None);
        assert_eq!(result.capability, None);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());
        assert_eq!(
            result.rejection_reason.as_deref(),
            Some("semantic_unavailable")
        );

        Ok(())
    }

    #[test]
    fn keyword_confidence_does_not_affect_ranking_score() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;
        let provider = PanicSemanticProvider;

        let phrase_result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "screenshot",
            &provider,
        )?;
        let token_result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "grab a screen image",
            &provider,
        )?;

        assert_ne!(
            phrase_result.intent.confidence,
            token_result.intent.confidence
        );
        assert_eq!(
            phrase_result.recommendations[0].ranking_score,
            token_result.recommendations[0].ranking_score
        );

        Ok(())
    }

    #[ignore = "requires a running local Ollama service and an installed evaluated model"]
    #[test]
    fn real_ollama_recommendation_pipeline_smoke() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = OllamaProvider::default();
        let status = local_ai::local_model_runtime_status(&repository, &provider)?;

        if !status.available {
            eprintln!("real Ollama pipeline smoke skipped: Ollama is not available");
            return Ok(());
        }

        let selected_model = status
            .selected_model
            .clone()
            .unwrap_or_else(|| RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string());
        let selected_model_available = status.models.iter().any(|model| {
            model.compatible && (model.model == selected_model || model.name == selected_model)
        });

        if !selected_model_available {
            eprintln!(
                "real Ollama pipeline smoke skipped: evaluated model '{selected_model}' is not installed"
            );
            return Ok(());
        }

        if !status.embedding_ready {
            eprintln!(
                "real Ollama pipeline smoke skipped: embedding model '{}' is not installed",
                crate::capability_discovery::CAPABILITY_EMBEDDING_MODEL_ID
            );
            return Ok(());
        }

        repository.upsert_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY, &selected_model)?;

        let mut keyword_fast_path_results = 0;
        let mut semantic_results = 0;
        let mut unknown_results = 0;
        for query in [
            "record my screen",
            "merge several pdf files",
            "compress this video",
            "extract text from image",
            "потрібно записати екран",
            "створити архів",
            "витягнути текст із фото",
            "What should I cook tonight?",
        ] {
            let result = get_recommendations_for_query(&repository, PLATFORM, query)?;
            eprintln!(
                "real Ollama pipeline smoke query='{query}' method={} status={:?} intent={:?} confidence={:.3}",
                result.intent.method,
                result.status,
                result.intent.capability_id,
                result.intent.confidence
            );

            match result.intent.method.as_str() {
                KEYWORD_FAST_PATH_INTENT_METHOD => keyword_fast_path_results += 1,
                SEMANTIC_INTENT_METHOD | SEMANTIC_SHORTLIST_RESOLVER_METHOD => {
                    semantic_results += 1
                }
                _ => {}
            }

            if result.status == RecommendationPipelineStatus::UnknownIntent {
                unknown_results += 1;
            }
        }

        assert!(
            keyword_fast_path_results >= 7,
            "seeded representative queries should use the keyword fast path"
        );
        assert!(
            semantic_results + unknown_results > 0,
            "keyword-miss/OOD query should still exercise the fallback side of the router"
        );

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_persisted_database_read_only_pipeline_smoke() {
        let Some(database_path) = runtime_database_path() else {
            eprintln!("read-only pipeline smoke skipped: HOME is not set");
            return;
        };

        if !database_path.exists() {
            eprintln!(
                "read-only pipeline smoke skipped: runtime database does not exist at {}",
                database_path.display()
            );
            return;
        }

        let repository = match Repository::open_existing_read_only(&database_path) {
            Ok(repository) => repository,
            Err(error) => {
                eprintln!(
                    "read-only pipeline smoke skipped: could not open {} read-only: {error}",
                    database_path.display()
                );
                return;
            }
        };

        for query in [
            "merge several pdf files",
            "зробити скріншот",
            "record my screen",
            "показати інформацію про систему",
            "створити архів",
            "What should I cook tonight?",
            "extract text from image",
        ] {
            match run_pipeline(&repository, query) {
                Ok(result) => eprintln!("{}", pipeline_smoke_summary(query, &result)),
                Err(error) => eprintln!("pipeline smoke '{query}' failed: {error}"),
            }
        }
    }

    fn run_pipeline(
        repository: &Repository,
        query: &str,
    ) -> RecommendationPipelineResultValue<RecommendationPipelineResult> {
        let provider = UnavailableLocalModelProvider;

        get_recommendations_for_query_with_provider(repository, PLATFORM, query, &provider)
    }

    fn seeded_repository() -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        Ok(repository)
    }

    fn seeded_repository_with_candidate(
        detected_application_id: &str,
        name: &str,
        application_id: Option<&str>,
        capability_id: &str,
        confidence: f64,
    ) -> DatabaseResult<Repository> {
        let repository = seeded_repository()?;

        repository.upsert_detected_application(&detected_application(
            detected_application_id,
            name,
            application_id,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            &format!("evidence-{detected_application_id}-{capability_id}"),
            detected_application_id,
            capability_id,
            confidence,
        ))?;

        Ok(repository)
    }

    fn seeded_repository_with_preview_ocr_candidate() -> DatabaseResult<Repository> {
        let repository = seeded_repository()?;

        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        resolve_detected_application_capabilities(&repository, &applications)?;

        Ok(repository)
    }

    fn noisy_discovered_catalog_repository() -> DatabaseResult<Repository> {
        let repository = seeded_repository_with_candidate(
            "detected-archive-tool",
            "Archive Tool",
            None,
            "files.archive",
            0.85,
        )?;
        repository.upsert_detected_application(&detected_application(
            "detected-pgadmin",
            "pgAdmin 4",
            None,
        ))?;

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
            repository.upsert_capability_evidence(&capability_evidence(
                &format!("evidence-{id}"),
                "detected-pgadmin",
                id,
                0.72,
            ))?;
        }

        Ok(repository)
    }

    fn repository_with_capabilities_only() -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;

        for capability_id in ALL_CAPABILITY_IDS {
            repository.upsert_capability(&CapabilityRecord {
                id: capability_id.to_string(),
                name: capability_id.to_string(),
                description: format!("{capability_id} capability"),
            })?;
        }

        Ok(repository)
    }

    fn detected_application(
        id: &str,
        name: &str,
        application_id: Option<&str>,
    ) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: application_id.map(str::to_string),
            identifier: Some(format!("com.example.{id}")),
            match_method: if application_id.is_some() {
                "identifier".to_string()
            } else {
                "unmatched".to_string()
            },
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: Some("1.0".to_string()),
            platform: PLATFORM.to_string(),
            detected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn capability_evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        confidence: f64,
    ) -> CapabilityEvidenceRecord {
        CapabilityEvidenceRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            capability_id: capability_id.to_string(),
            source_type: "curated_catalog".to_string(),
            source_reference: format!("application_capabilities:{detected_application_id}"),
            evidence_text: format!("Fixture evidence for {capability_id}."),
            confidence,
            inference_method: "curated".to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn documentation_source(detected_application_id: &str) -> DocumentationSourceRecord {
        DocumentationSourceRecord {
            id: format!("source-{detected_application_id}"),
            detected_application_id: detected_application_id.to_string(),
            source_type: "local_html".to_string(),
            source_reference: format!("/Applications/{detected_application_id}.app/help.html"),
            title: None,
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn document_chunk(detected_application_id: &str, text: &str) -> DocumentChunkRecord {
        DocumentChunkRecord {
            id: format!("chunk-{detected_application_id}"),
            documentation_source_id: format!("source-{detected_application_id}"),
            detected_application_id: detected_application_id.to_string(),
            chunk_index: 0,
            text: text.to_string(),
            text_hash: format!("hash-{detected_application_id}"),
            parser_version: "test-parser-v1".to_string(),
            chunker_version: "test-chunker-v1".to_string(),
            created_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    struct UnavailableLocalModelProvider;

    impl LocalModelProvider for UnavailableLocalModelProvider {
        fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
            Err(LocalModelProviderError::Unavailable {
                message: "Ollama is not running".to_string(),
            })
        }

        fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
            self.status().map(|status| status.models)
        }

        fn pull_model(
            &self,
            model_id: &str,
        ) -> LocalModelProviderResult<crate::local_ai::LocalModelPullResult> {
            Ok(crate::local_ai::LocalModelPullResult {
                model_id: model_id.to_string(),
                status: "unused".to_string(),
            })
        }
    }

    impl CapabilityEmbeddingProvider for UnavailableLocalModelProvider {
        fn embed_texts(
            &self,
            _request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            Err(CapabilityDiscoveryError::EmbeddingUnavailable {
                message: "fixture semantic provider unavailable".to_string(),
            })
        }
    }

    impl SemanticShortlistResolverProvider for UnavailableLocalModelProvider {
        fn resolve_semantic_shortlist(
            &self,
            _request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            Err(CapabilityDiscoveryError::EmbeddingUnavailable {
                message: "fixture semantic resolver unavailable".to_string(),
            })
        }
    }

    #[derive(Default)]
    struct FixtureSemanticProvider {
        embedding_calls: Cell<usize>,
        resolver_calls: Cell<usize>,
    }

    impl CapabilityEmbeddingProvider for FixtureSemanticProvider {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            self.embedding_calls.set(self.embedding_calls.get() + 1);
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

    impl SemanticShortlistResolverProvider for FixtureSemanticProvider {
        fn resolve_semantic_shortlist(
            &self,
            request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            self.resolver_calls.set(self.resolver_calls.get() + 1);
            Ok(SemanticShortlistResolverResponse {
                capability_id: request
                    .candidates
                    .first()
                    .map(|candidate| candidate.capability_id.clone()),
                metrics: None,
            })
        }
    }

    struct PanicSemanticProvider;

    impl CapabilityEmbeddingProvider for PanicSemanticProvider {
        fn embed_texts(
            &self,
            _request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            panic!("keyword fast path should not request embeddings");
        }
    }

    impl SemanticShortlistResolverProvider for PanicSemanticProvider {
        fn resolve_semantic_shortlist(
            &self,
            _request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            panic!("keyword fast path should not invoke Qwen shortlist resolution");
        }
    }

    #[derive(Default)]
    struct LowRelevanceSemanticProvider {
        resolver_calls: Cell<usize>,
    }

    impl CapabilityEmbeddingProvider for LowRelevanceSemanticProvider {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            Ok(CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request.texts.iter().map(|_| vec![0.0; 6]).collect(),
                elapsed_ms: 1,
            })
        }
    }

    impl SemanticShortlistResolverProvider for LowRelevanceSemanticProvider {
        fn resolve_semantic_shortlist(
            &self,
            _request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            self.resolver_calls.set(self.resolver_calls.get() + 1);
            Ok(SemanticShortlistResolverResponse {
                capability_id: None,
                metrics: None,
            })
        }
    }

    struct AmbiguousPdfSemanticProvider {
        selected_capability_id: Option<String>,
        embedding_calls: Cell<usize>,
        resolver_calls: Cell<usize>,
    }

    impl AmbiguousPdfSemanticProvider {
        fn returning(selected_capability_id: Option<&str>) -> Self {
            Self {
                selected_capability_id: selected_capability_id.map(str::to_string),
                embedding_calls: Cell::new(0),
                resolver_calls: Cell::new(0),
            }
        }
    }

    impl CapabilityEmbeddingProvider for AmbiguousPdfSemanticProvider {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            self.embedding_calls.set(self.embedding_calls.get() + 1);
            Ok(CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request
                    .texts
                    .iter()
                    .map(|text| {
                        let normalized = text.to_ascii_lowercase();
                        if normalized.contains("merge pdf") || normalized.contains("merge pdfs") {
                            vec![1.0, 0.0, 0.0]
                        } else if normalized.contains("split a pdf")
                            || normalized.contains("split pdf")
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

    impl SemanticShortlistResolverProvider for AmbiguousPdfSemanticProvider {
        fn resolve_semantic_shortlist(
            &self,
            _request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            self.resolver_calls.set(self.resolver_calls.get() + 1);
            Ok(SemanticShortlistResolverResponse {
                capability_id: self.selected_capability_id.clone(),
                metrics: None,
            })
        }
    }

    #[derive(Default)]
    struct NoisyDiscoveredSemanticProvider {
        resolver_calls: Cell<usize>,
    }

    impl CapabilityEmbeddingProvider for NoisyDiscoveredSemanticProvider {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            Ok(CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request
                    .texts
                    .iter()
                    .map(|text| noisy_discovered_embedding(text))
                    .collect(),
                elapsed_ms: 1,
            })
        }
    }

    impl SemanticShortlistResolverProvider for NoisyDiscoveredSemanticProvider {
        fn resolve_semantic_shortlist(
            &self,
            request: SemanticShortlistResolverRequest,
        ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
            self.resolver_calls.set(self.resolver_calls.get() + 1);
            Ok(SemanticShortlistResolverResponse {
                capability_id: request
                    .candidates
                    .first()
                    .map(|candidate| candidate.capability_id.clone()),
                metrics: None,
            })
        }
    }

    fn fixture_embedding(text: &str) -> Vec<f32> {
        let normalized = text.to_ascii_lowercase();

        if normalized.contains("screenshot") || normalized.contains("screen capture") {
            return vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        }

        if normalized.contains("record") && normalized.contains("screen") {
            return vec![0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        }

        if normalized.contains("extract text")
            || normalized.contains("recognize readable text")
            || normalized.contains("ocr")
        {
            return vec![0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        }

        if (normalized.contains("merge") || normalized.contains("combine"))
            && normalized.contains("pdf")
            || normalized.contains("staple these documents together")
        {
            return vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        }

        if normalized.contains("video")
            && (normalized.contains("compress")
                || normalized.contains("reduce")
                || normalized.contains("smaller"))
            || normalized.contains("make this file smaller")
        {
            return vec![0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        }

        if normalized.contains("database backup")
            || normalized.contains("postgres")
            || normalized.contains("postgresql")
        {
            return vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        }

        vec![0.01, 0.01, 0.01, 0.01, 0.01, 0.01]
    }

    fn noisy_discovered_embedding(text: &str) -> Vec<f32> {
        let normalized = text.to_ascii_lowercase();

        if normalized.contains("search objects")
            || normalized.contains("objects in database")
            || normalized.contains("database using the")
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

    #[cfg(target_os = "macos")]
    fn pipeline_smoke_summary(query: &str, result: &RecommendationPipelineResult) -> String {
        format!(
            "pipeline smoke query='{query}' normalized='{}' status={:?} intent={:?} intentConfidence={:.2} candidates={} ranked={}",
            result.normalized_query,
            result.status,
            result.intent.capability_id,
            result.intent.confidence,
            result.candidate_count,
            ranked_summary(&result.recommendations)
        )
    }

    #[cfg(target_os = "macos")]
    fn ranked_summary(recommendations: &[ExplainedRecommendation]) -> String {
        if recommendations.is_empty() {
            return "none".to_string();
        }

        recommendations
            .iter()
            .map(|recommendation| {
                format!(
                    "{} {:.2} lang={:?} reasons=[{}]",
                    recommendation.candidate.detected_application.name,
                    recommendation.ranking_score,
                    recommendation.explanation.language,
                    recommendation
                        .explanation
                        .reasons
                        .iter()
                        .map(|reason| format!("{:?}:{}", reason.kind, reason.text))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[cfg(target_os = "macos")]
    fn runtime_database_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
    }
}
