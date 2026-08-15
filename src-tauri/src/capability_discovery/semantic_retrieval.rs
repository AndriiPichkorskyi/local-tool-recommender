// File overview: Retrieves semantic capability matches and applies OOD safeguards before optional shortlist resolution.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::time::Instant;

use super::constants::{
    CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID, DISCOVERED_CAPABILITY_ORIGIN,
    SEEDED_CAPABILITY_ORIGIN, SEMANTIC_CLEAR_MARGIN, SEMANTIC_FAST_PATH_SCORE,
    SEMANTIC_INTENT_METHOD, SEMANTIC_MIN_SCORE, SEMANTIC_SHORTLIST_RESOLVER_METHOD, SEMANTIC_TOP_K,
};
use super::embeddings::{dot_product, ensure_capability_embeddings, normalize_vector};
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, SemanticCapabilityMatch,
    SemanticIntentClassificationOutcome, SemanticShortlistResolverProvider,
    SemanticShortlistResolverRequest,
};
#[cfg(test)]
use super::types::{SemanticIntentThresholds, TracedSemanticIntentClassification};
use crate::database::models::CapabilityRecord;
use crate::database::Repository;
use crate::keyword_intent_engine::{
    IntentAlternative, IntentClassification, IntentClassificationStatus, IntentMatch,
    IntentMatchKind, KeywordIntentEngine,
};
use crate::local_ai::KEYWORD_FALLBACK_INTENT_METHOD;
use crate::query_normalization::NormalizedQuery;

#[cfg(test)]
pub(crate) fn classify_intent_with_semantic_retrieval<M, R>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    embedder: &M,
    resolver: &R,
) -> IntentClassification
where
    M: CapabilityEmbeddingProvider,
    R: SemanticShortlistResolverProvider,
{
    classify_intent_with_semantic_retrieval_outcome(
        repository,
        query,
        capabilities,
        keyword_engine,
        embedder,
        resolver,
    )
    .intent
}

pub(crate) fn classify_intent_with_semantic_retrieval_outcome<M, R>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    embedder: &M,
    resolver: &R,
) -> SemanticIntentClassificationOutcome
where
    M: CapabilityEmbeddingProvider,
    R: SemanticShortlistResolverProvider,
{
    let semantic = semantic_retrieve(repository, query, capabilities, embedder);
    let matches = match semantic {
        Ok(matches) => matches,
        Err(error) => {
            return semantic_unavailable_outcome(keyword_engine, query, error);
        }
    };

    let Some(top) = matches.first() else {
        return semantic_available_outcome(unknown_semantic_intent());
    };

    if top.score < SEMANTIC_MIN_SCORE {
        return semantic_available_outcome(unknown_semantic_intent_with_matches(matches));
    }

    let second_score = matches
        .get(1)
        .map(|candidate| candidate.score)
        .unwrap_or(0.0);
    let clear_margin = top.score - second_score >= SEMANTIC_CLEAR_MARGIN;

    if !query_is_specific_enough_for_semantic_acceptance(query, top, clear_margin) {
        return semantic_available_outcome(unknown_semantic_intent_with_matches(matches));
    }

    if top.score >= SEMANTIC_FAST_PATH_SCORE && clear_margin {
        return semantic_available_outcome(matched_semantic_intent(top.clone(), matches));
    }

    let candidates = matches
        .iter()
        .filter(|candidate| candidate.score >= SEMANTIC_MIN_SCORE)
        .take(SEMANTIC_TOP_K)
        .cloned()
        .collect::<Vec<_>>();

    if candidates.is_empty() {
        return semantic_available_outcome(unknown_semantic_intent());
    }

    match resolver.resolve_semantic_shortlist(SemanticShortlistResolverRequest {
        model_id: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        query: query.clone(),
        candidates: candidates.clone(),
    }) {
        Ok(response) => {
            let Some(capability_id) = response.capability_id else {
                return semantic_available_outcome(unknown_shortlist_intent(candidates));
            };
            let Some(selected) = candidates
                .iter()
                .find(|candidate| candidate.capability_id == capability_id)
                .cloned()
            else {
                return semantic_available_outcome(unknown_shortlist_intent(candidates));
            };

            semantic_available_outcome(matched_shortlist_intent(selected, candidates))
        }
        Err(error) => semantic_unavailable_outcome(keyword_engine, query, error),
    }
}

#[cfg(test)]
pub(crate) fn semantic_intent_thresholds() -> SemanticIntentThresholds {
    SemanticIntentThresholds {
        top_k: SEMANTIC_TOP_K,
        min_score: SEMANTIC_MIN_SCORE,
        fast_path_score: SEMANTIC_FAST_PATH_SCORE,
        clear_margin: SEMANTIC_CLEAR_MARGIN,
    }
}

#[cfg(test)]
pub(crate) fn classify_intent_with_semantic_retrieval_trace<M, R>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    keyword_engine: &KeywordIntentEngine,
    embedder: &M,
    resolver: &R,
) -> TracedSemanticIntentClassification
where
    M: CapabilityEmbeddingProvider,
    R: SemanticShortlistResolverProvider,
{
    let semantic_started = Instant::now();
    let semantic = semantic_retrieve(repository, query, capabilities, embedder);
    let semantic_retrieval_elapsed_ms = semantic_started.elapsed().as_millis();
    let matches = match semantic {
        Ok(matches) => matches,
        Err(error) => {
            return TracedSemanticIntentClassification {
                intent: keyword_fallback_intent(keyword_engine, query),
                semantic_retrieval_elapsed_ms,
                qwen_resolver_elapsed_ms: None,
                resolver_attempted: false,
                resolver_candidate_count: 0,
                keyword_fallback_used: true,
                provider_error: Some(error.to_string()),
            };
        }
    };

    let Some(top) = matches.first() else {
        return TracedSemanticIntentClassification {
            intent: unknown_semantic_intent(),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms: None,
            resolver_attempted: false,
            resolver_candidate_count: 0,
            keyword_fallback_used: false,
            provider_error: None,
        };
    };

    if top.score < SEMANTIC_MIN_SCORE {
        return TracedSemanticIntentClassification {
            intent: unknown_semantic_intent_with_matches(matches),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms: None,
            resolver_attempted: false,
            resolver_candidate_count: 0,
            keyword_fallback_used: false,
            provider_error: None,
        };
    }

    let second_score = matches
        .get(1)
        .map(|candidate| candidate.score)
        .unwrap_or(0.0);
    let clear_margin = top.score - second_score >= SEMANTIC_CLEAR_MARGIN;

    if !query_is_specific_enough_for_semantic_acceptance(query, top, clear_margin) {
        return TracedSemanticIntentClassification {
            intent: unknown_semantic_intent_with_matches(matches),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms: None,
            resolver_attempted: false,
            resolver_candidate_count: 0,
            keyword_fallback_used: false,
            provider_error: None,
        };
    }

    if top.score >= SEMANTIC_FAST_PATH_SCORE && clear_margin {
        return TracedSemanticIntentClassification {
            intent: matched_semantic_intent(top.clone(), matches),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms: None,
            resolver_attempted: false,
            resolver_candidate_count: 0,
            keyword_fallback_used: false,
            provider_error: None,
        };
    }

    let candidates = matches
        .iter()
        .filter(|candidate| candidate.score >= SEMANTIC_MIN_SCORE)
        .take(SEMANTIC_TOP_K)
        .cloned()
        .collect::<Vec<_>>();

    if candidates.is_empty() {
        return TracedSemanticIntentClassification {
            intent: unknown_semantic_intent(),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms: None,
            resolver_attempted: false,
            resolver_candidate_count: 0,
            keyword_fallback_used: false,
            provider_error: None,
        };
    }

    let resolver_started = Instant::now();
    let resolver_result = resolver.resolve_semantic_shortlist(SemanticShortlistResolverRequest {
        model_id: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        query: query.clone(),
        candidates: candidates.clone(),
    });
    let qwen_resolver_elapsed_ms = Some(resolver_started.elapsed().as_millis());
    let resolver_candidate_count = candidates.len();

    match resolver_result {
        Ok(response) => {
            let Some(capability_id) = response.capability_id else {
                return TracedSemanticIntentClassification {
                    intent: unknown_shortlist_intent(candidates),
                    semantic_retrieval_elapsed_ms,
                    qwen_resolver_elapsed_ms,
                    resolver_attempted: true,
                    resolver_candidate_count,
                    keyword_fallback_used: false,
                    provider_error: None,
                };
            };
            let Some(selected) = candidates
                .iter()
                .find(|candidate| candidate.capability_id == capability_id)
                .cloned()
            else {
                return TracedSemanticIntentClassification {
                    intent: unknown_shortlist_intent(candidates),
                    semantic_retrieval_elapsed_ms,
                    qwen_resolver_elapsed_ms,
                    resolver_attempted: true,
                    resolver_candidate_count,
                    keyword_fallback_used: false,
                    provider_error: None,
                };
            };

            TracedSemanticIntentClassification {
                intent: matched_shortlist_intent(selected, candidates),
                semantic_retrieval_elapsed_ms,
                qwen_resolver_elapsed_ms,
                resolver_attempted: true,
                resolver_candidate_count,
                keyword_fallback_used: false,
                provider_error: None,
            }
        }
        Err(error) => TracedSemanticIntentClassification {
            intent: keyword_fallback_intent(keyword_engine, query),
            semantic_retrieval_elapsed_ms,
            qwen_resolver_elapsed_ms,
            resolver_attempted: true,
            resolver_candidate_count,
            keyword_fallback_used: true,
            provider_error: Some(error.to_string()),
        },
    }
}

pub fn semantic_retrieve<M>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    embedder: &M,
) -> CapabilityDiscoveryResult<Vec<SemanticCapabilityMatch>>
where
    M: CapabilityEmbeddingProvider,
{
    let searchable_capabilities = searchable_capabilities(repository, capabilities)?;
    ensure_capability_embeddings(repository, &searchable_capabilities, embedder)?;

    let query_embedding = embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: vec![query.normalized.clone()],
    })?;
    let query_vector = query_embedding.embeddings.first().cloned().ok_or_else(|| {
        CapabilityDiscoveryError::InvalidProviderResponse {
            message: "embedding provider returned no query vector".to_string(),
        }
    })?;
    let capability_embeddings = repository.list_capability_embeddings_for_model(
        CAPABILITY_EMBEDDING_MODEL_ID,
        CAPABILITY_EMBEDDING_MODEL_ID,
    )?;
    let capabilities_by_id = searchable_capabilities
        .iter()
        .map(|capability| (capability.id.as_str(), capability))
        .collect::<BTreeMap<_, _>>();
    let query_vector = normalize_vector(query_vector);
    let mut matches = capability_embeddings
        .into_iter()
        .filter_map(|embedding| {
            let capability = capabilities_by_id.get(embedding.capability_id.as_str())?;
            Some(SemanticCapabilityMatch {
                capability_id: capability.id.clone(),
                name: capability.name.clone(),
                description: capability.description.clone(),
                score: round_score(dot_product(&query_vector, &embedding.embedding)),
            })
        })
        .collect::<Vec<_>>();

    matches.sort_by(compare_semantic_matches);
    matches.truncate(SEMANTIC_TOP_K);

    Ok(matches)
}

fn searchable_capabilities(
    repository: &Repository,
    capabilities: &[CapabilityRecord],
) -> CapabilityDiscoveryResult<Vec<CapabilityRecord>> {
    let origins = repository
        .list_capability_details()?
        .into_iter()
        .map(|capability| (capability.id, capability.origin))
        .collect::<BTreeMap<_, _>>();
    let mut searchable = Vec::new();

    for capability in capabilities {
        match origins.get(&capability.id).map(String::as_str) {
            Some(SEEDED_CAPABILITY_ORIGIN) => searchable.push(capability.clone()),
            Some(DISCOVERED_CAPABILITY_ORIGIN)
                if repository.capability_has_evidence(&capability.id)? =>
            {
                searchable.push(capability.clone());
            }
            Some(DISCOVERED_CAPABILITY_ORIGIN) => {}
            _ => searchable.push(capability.clone()),
        }
    }

    Ok(searchable)
}

fn query_is_specific_enough_for_semantic_acceptance(
    query: &NormalizedQuery,
    top: &SemanticCapabilityMatch,
    _clear_margin: bool,
) -> bool {
    let query_tokens = meaningful_query_tokens(&query.tokens);

    if query_tokens.len() >= 3 {
        return true;
    }

    let capability_is_substantive = capability_match_is_substantive(top);
    let strong_score = top.score >= SEMANTIC_FAST_PATH_SCORE;
    if query_tokens.len() == 2 {
        return strong_score
            && capability_is_substantive
            && (query_tokens.iter().any(|token| token_is_action_like(token))
                || query_tokens_are_covered_by_capability(&query_tokens, top));
    }

    let Some(token) = query_tokens.first() else {
        return false;
    };

    strong_score && capability_is_substantive && token_is_action_like(token)
}

fn meaningful_query_tokens(tokens: &[String]) -> Vec<String> {
    tokens
        .iter()
        .map(|token| normalized_token(token))
        .filter(|token| token.chars().count() > 1)
        .collect()
}

fn capability_match_is_substantive(candidate: &SemanticCapabilityMatch) -> bool {
    let name = normalized_text(&candidate.name);
    let description = normalized_text(&candidate.description);
    let tokens = token_set_from_text(&format!("{name} {description}"));

    !(name == description && tokens.len() <= 2) && tokens.len() >= 3
}

fn query_tokens_are_covered_by_capability(
    query_tokens: &[String],
    candidate: &SemanticCapabilityMatch,
) -> bool {
    let capability_tokens =
        token_set_from_text(&format!("{} {}", candidate.name, candidate.description));

    query_tokens.iter().all(|token| {
        capability_tokens
            .iter()
            .any(|capability_token| tokens_are_compatible(token, capability_token))
    })
}

fn token_is_action_like(token: &str) -> bool {
    let token = normalized_token(token);

    [
        "archive",
        "backup",
        "capture",
        "compress",
        "convert",
        "copy",
        "create",
        "export",
        "extract",
        "find",
        "merge",
        "ocr",
        "record",
        "rename",
        "resize",
        "restore",
        "search",
        "split",
        "translate",
        "zip",
        "архів",
        "запис",
        "знайти",
        "пошук",
        "стиснути",
    ]
    .iter()
    .any(|action| tokens_are_compatible(&token, action))
}

fn normalized_text(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalized_token(value: &str) -> String {
    normalized_text(value)
}

fn token_set_from_text(value: &str) -> BTreeSet<String> {
    normalized_text(value)
        .split_whitespace()
        .filter(|token| token.chars().count() > 2)
        .map(str::to_string)
        .collect()
}

fn tokens_are_compatible(left: &str, right: &str) -> bool {
    let left = left.trim_end_matches('s');
    let right = right.trim_end_matches('s');

    left == right
        || (left.chars().count() >= 4 && right.starts_with(left))
        || (right.chars().count() >= 4 && left.starts_with(right))
}

fn keyword_fallback_intent(
    keyword_engine: &KeywordIntentEngine,
    query: &NormalizedQuery,
) -> IntentClassification {
    let mut intent = keyword_engine.classify(query);
    intent.method = KEYWORD_FALLBACK_INTENT_METHOD.to_string();
    intent
}

fn semantic_available_outcome(intent: IntentClassification) -> SemanticIntentClassificationOutcome {
    SemanticIntentClassificationOutcome {
        intent,
        semantic_unavailable: false,
    }
}

fn semantic_unavailable_outcome(
    keyword_engine: &KeywordIntentEngine,
    query: &NormalizedQuery,
    _error: CapabilityDiscoveryError,
) -> SemanticIntentClassificationOutcome {
    SemanticIntentClassificationOutcome {
        intent: keyword_fallback_intent(keyword_engine, query),
        semantic_unavailable: true,
    }
}

fn matched_semantic_intent(
    selected: SemanticCapabilityMatch,
    matches: Vec<SemanticCapabilityMatch>,
) -> IntentClassification {
    IntentClassification {
        status: IntentClassificationStatus::Matched,
        capability_id: Some(selected.capability_id.clone()),
        confidence: selected.score,
        alternatives: alternatives_from_matches(&matches, Some(selected.capability_id.as_str())),
        method: SEMANTIC_INTENT_METHOD.to_string(),
        matches: intent_matches_from_semantic_matches(matches, IntentMatchKind::SemanticSimilarity),
    }
}

fn matched_shortlist_intent(
    selected: SemanticCapabilityMatch,
    candidates: Vec<SemanticCapabilityMatch>,
) -> IntentClassification {
    IntentClassification {
        status: IntentClassificationStatus::Matched,
        capability_id: Some(selected.capability_id.clone()),
        confidence: selected.score,
        alternatives: alternatives_from_matches(&candidates, Some(selected.capability_id.as_str())),
        method: SEMANTIC_SHORTLIST_RESOLVER_METHOD.to_string(),
        matches: intent_matches_from_semantic_matches(
            candidates,
            IntentMatchKind::SemanticShortlistResolver,
        ),
    }
}

fn unknown_semantic_intent() -> IntentClassification {
    unknown_semantic_intent_with_matches(Vec::new())
}

fn unknown_semantic_intent_with_matches(
    matches: Vec<SemanticCapabilityMatch>,
) -> IntentClassification {
    IntentClassification {
        status: IntentClassificationStatus::Unknown,
        capability_id: None,
        confidence: matches
            .first()
            .map(|candidate| candidate.score)
            .unwrap_or(0.0),
        alternatives: alternatives_from_matches(&matches, None),
        method: SEMANTIC_INTENT_METHOD.to_string(),
        matches: intent_matches_from_semantic_matches(matches, IntentMatchKind::SemanticSimilarity),
    }
}

fn unknown_shortlist_intent(candidates: Vec<SemanticCapabilityMatch>) -> IntentClassification {
    IntentClassification {
        status: IntentClassificationStatus::Unknown,
        capability_id: None,
        confidence: candidates
            .first()
            .map(|candidate| candidate.score)
            .unwrap_or(0.0),
        alternatives: alternatives_from_matches(&candidates, None),
        method: SEMANTIC_SHORTLIST_RESOLVER_METHOD.to_string(),
        matches: intent_matches_from_semantic_matches(
            candidates,
            IntentMatchKind::SemanticShortlistResolver,
        ),
    }
}

fn alternatives_from_matches(
    matches: &[SemanticCapabilityMatch],
    primary_capability_id: Option<&str>,
) -> Vec<IntentAlternative> {
    matches
        .iter()
        .filter(|candidate| primary_capability_id != Some(candidate.capability_id.as_str()))
        .take(3)
        .map(|candidate| IntentAlternative {
            capability_id: candidate.capability_id.clone(),
            confidence: candidate.score,
        })
        .collect()
}

fn intent_matches_from_semantic_matches(
    matches: Vec<SemanticCapabilityMatch>,
    kind: IntentMatchKind,
) -> Vec<IntentMatch> {
    matches
        .into_iter()
        .map(|candidate| IntentMatch {
            capability_id: candidate.capability_id,
            kind,
            value: candidate.name,
            score: candidate.score,
        })
        .collect()
}

fn compare_semantic_matches(
    left: &SemanticCapabilityMatch,
    right: &SemanticCapabilityMatch,
) -> Ordering {
    right
        .score
        .partial_cmp(&left.score)
        .unwrap_or(Ordering::Equal)
        .then_with(|| left.capability_id.cmp(&right.capability_id))
}

fn round_score(score: f64) -> f64 {
    ((score * 1000.0).round()) / 1000.0
}
