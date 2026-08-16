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
mod tests;
