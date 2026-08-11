use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::database::models::{
    CapabilityEmbeddingRecord, CapabilityEvidenceRecord, CapabilityRecord,
    DetectedApplicationRecord, DocumentationAnalysisRecord, DocumentationSourceRecord,
    PersistedDetectedApplicationRecord,
};
use crate::database::Repository;
use crate::keyword_intent_engine::{
    IntentAlternative, IntentClassification, IntentClassificationStatus, IntentMatch,
    IntentMatchKind, KeywordIntentEngine,
};
use crate::local_model_intent::{
    LocalModelGenerationMetrics, LocalModelProviderError, OllamaProvider,
    KEYWORD_FALLBACK_INTENT_METHOD, RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID,
    RECOMMENDED_LOCAL_INTENT_MODEL_ID,
};
use crate::query_normalization::NormalizedQuery;

pub const DISCOVERED_CAPABILITY_ORIGIN: &str = "discovered";
pub const SEEDED_CAPABILITY_ORIGIN: &str = "seeded";
pub const LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD: &str = "local_ai_documentation";
pub const SEMANTIC_INTENT_METHOD: &str = "semantic";
pub const SEMANTIC_SHORTLIST_RESOLVER_METHOD: &str = "semanticShortlistResolver";
pub const CAPABILITY_EXTRACTION_MODEL_ID: &str = RECOMMENDED_LOCAL_INTENT_MODEL_ID;
pub const CAPABILITY_EMBEDDING_MODEL_ID: &str = RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID;

const EXTRACTION_PROMPT_SOURCE_ID: &str = "source";
const MAX_SOURCE_CHARS: usize = 900;
const MAX_METADATA_CHARS: usize = 300;
const MAX_PROPOSALS_PER_SOURCE: usize = 1;
const MAX_DOCUMENT_FILES_PER_SOURCE: usize = 8;
const MAX_DOCUMENTATION_DEPTH: usize = 4;
const MAX_DOCUMENT_BYTES: usize = 128 * 1024;
const DEFAULT_ANALYSIS_SOURCE_LIMIT: usize = 8;
const EXTRACTION_TIMEOUT: Duration = Duration::from_secs(30);
const SHORTLIST_RESOLVER_TIMEOUT: Duration = Duration::from_secs(12);
const EXTRACTION_NUM_PREDICT: u64 = 256;
const SHORTLIST_RESOLVER_NUM_PREDICT: u64 = 96;
const SEMANTIC_TOP_K: usize = 5;
const SEMANTIC_MIN_SCORE: f64 = 0.46;
const SEMANTIC_FAST_PATH_SCORE: f64 = 0.68;
const SEMANTIC_CLEAR_MARGIN: f64 = 0.08;
const CANONICAL_TOKEN_REUSE_SCORE: f64 = 0.72;
const CANONICAL_SEMANTIC_REUSE_SCORE: f64 = 0.82;
const LOCAL_AI_DOCUMENTATION_CONFIDENCE: f64 = 0.72;

pub type CapabilityDiscoveryResult<T> = Result<T, CapabilityDiscoveryError>;

#[derive(Debug)]
pub enum CapabilityDiscoveryError {
    Repository { message: String },
    Provider(LocalModelProviderError),
    InvalidProviderResponse { message: String },
    EmbeddingUnavailable { message: String },
}

impl fmt::Display for CapabilityDiscoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository { message } => formatter.write_str(message),
            Self::Provider(error) => error.fmt(formatter),
            Self::InvalidProviderResponse { message } => formatter.write_str(message),
            Self::EmbeddingUnavailable { message } => formatter.write_str(message),
        }
    }
}

impl Error for CapabilityDiscoveryError {}

impl From<rusqlite::Error> for CapabilityDiscoveryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

impl From<LocalModelProviderError> for CapabilityDiscoveryError {
    fn from(error: LocalModelProviderError) -> Self {
        Self::Provider(error)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityExtractionRequest {
    pub detected_application: DetectedApplicationRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub bounded_text: String,
    pub metadata_summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityProposal {
    pub name: String,
    pub description: String,
    pub evidence_summary: String,
    pub source_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityExtractionResponse {
    pub proposals: Vec<CapabilityProposal>,
    pub metrics: Option<LocalModelGenerationMetrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityEmbeddingRequest {
    pub model_id: String,
    pub texts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityEmbeddingBatch {
    pub model_version: String,
    pub embeddings: Vec<Vec<f32>>,
    pub elapsed_ms: u128,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticShortlistResolverRequest {
    pub model_id: String,
    pub query: NormalizedQuery,
    pub candidates: Vec<SemanticCapabilityMatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticShortlistResolverResponse {
    pub capability_id: Option<String>,
    pub metrics: Option<LocalModelGenerationMetrics>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticCapabilityMatch {
    pub capability_id: String,
    pub name: String,
    pub description: String,
    pub score: f64,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SemanticIntentThresholds {
    pub top_k: usize,
    pub min_score: f64,
    pub fast_path_score: f64,
    pub clear_margin: f64,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TracedSemanticIntentClassification {
    pub intent: IntentClassification,
    pub semantic_retrieval_elapsed_ms: u128,
    pub qwen_resolver_elapsed_ms: Option<u128>,
    pub resolver_attempted: bool,
    pub resolver_candidate_count: usize,
    pub keyword_fallback_used: bool,
    pub provider_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SemanticIntentClassificationOutcome {
    pub intent: IntentClassification,
    pub semantic_unavailable: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityAnalysisSummary {
    pub sources_considered: usize,
    pub sources_analyzed: usize,
    pub sources_skipped: usize,
    pub sources_failed: usize,
    pub proposals: usize,
    pub evidence_records: usize,
    pub capabilities_created: usize,
    pub capabilities_reused: usize,
    pub embeddings_written: usize,
    pub extraction_model: String,
    pub embedding_model: String,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingIndexSummary {
    pub total_capabilities: usize,
    pub cached_embeddings: usize,
    pub embeddings_written: usize,
    pub embedding_model: String,
    pub model_version: String,
}

pub trait CapabilityExtractionProvider {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> CapabilityDiscoveryResult<CapabilityExtractionResponse>;
}

pub trait CapabilityEmbeddingProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch>;
}

pub trait SemanticShortlistResolverProvider {
    fn resolve_semantic_shortlist(
        &self,
        request: SemanticShortlistResolverRequest,
    ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse>;
}

impl CapabilityExtractionProvider for OllamaProvider {
    fn extract_capabilities(
        &self,
        request: CapabilityExtractionRequest,
    ) -> CapabilityDiscoveryResult<CapabilityExtractionResponse> {
        let schema = build_extraction_json_schema();
        let prompt = build_extraction_prompt(&request);
        let generation = self.generate_structured_json(
            CAPABILITY_EXTRACTION_MODEL_ID,
            &prompt,
            schema,
            "extract_capabilities",
            EXTRACTION_TIMEOUT,
            EXTRACTION_NUM_PREDICT,
        )?;

        let mut extraction = parse_extraction_response(
            &generation.response,
            EXTRACTION_PROMPT_SOURCE_ID,
            generation.metrics,
        )?;

        for proposal in &mut extraction.proposals {
            proposal.source_id = request.documentation_source.id.clone();
        }

        Ok(extraction)
    }
}

impl CapabilityEmbeddingProvider for OllamaProvider {
    fn embed_texts(
        &self,
        request: CapabilityEmbeddingRequest,
    ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
        if request.model_id != CAPABILITY_EMBEDDING_MODEL_ID {
            return Err(CapabilityDiscoveryError::EmbeddingUnavailable {
                message: format!("unsupported embedding model '{}'", request.model_id),
            });
        }

        let response = self.embed_texts(&request.model_id, &request.texts)?;

        Ok(CapabilityEmbeddingBatch {
            model_version: response.model_version,
            embeddings: response.embeddings,
            elapsed_ms: response.elapsed_ms,
        })
    }
}

impl SemanticShortlistResolverProvider for OllamaProvider {
    fn resolve_semantic_shortlist(
        &self,
        request: SemanticShortlistResolverRequest,
    ) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
        if request.model_id != CAPABILITY_EXTRACTION_MODEL_ID {
            return Err(CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!(
                    "unsupported shortlist resolver model '{}'",
                    request.model_id
                ),
            });
        }

        let schema = build_shortlist_resolver_json_schema(&request.candidates);
        let prompt = build_shortlist_resolver_prompt(&request);
        let generation = self.generate_structured_json(
            CAPABILITY_EXTRACTION_MODEL_ID,
            &prompt,
            schema,
            "resolve_semantic_shortlist",
            SHORTLIST_RESOLVER_TIMEOUT,
            SHORTLIST_RESOLVER_NUM_PREDICT,
        )?;

        parse_shortlist_resolver_response(
            &generation.response,
            &request.candidates,
            generation.metrics,
        )
    }
}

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
    let source_limit = max_sources.unwrap_or(DEFAULT_ANALYSIS_SOURCE_LIMIT);
    let mut summary = CapabilityAnalysisSummary {
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        ..CapabilityAnalysisSummary::default()
    };
    let applications = repository.list_persisted_detected_applications_for_platform(platform)?;

    for application in applications {
        if summary.sources_considered >= source_limit {
            break;
        }

        let sources =
            repository.list_documentation_sources(&application.detected_application.id)?;
        let metadata_summary = bounded_metadata_summary(
            repository,
            &application.detected_application.id,
            MAX_METADATA_CHARS,
        )?;

        for source in sources {
            if summary.sources_considered >= source_limit {
                break;
            }

            summary.sources_considered += 1;
            let bounded_text = bounded_documentation_text(&source, MAX_SOURCE_CHARS);
            let content_hash = source_content_hash(&source, &bounded_text, &metadata_summary);

            if documentation_analysis_is_fresh(repository, &source, &content_hash)? {
                summary.sources_skipped += 1;
                continue;
            }

            let request = CapabilityExtractionRequest {
                detected_application: application.detected_application.clone(),
                documentation_source: source.clone(),
                bounded_text,
                metadata_summary: metadata_summary.clone(),
            };

            match extractor.extract_capabilities(request) {
                Ok(response) => {
                    summary.sources_analyzed += 1;
                    let proposal_count = response.proposals.len();
                    summary.proposals += proposal_count;
                    let mut evidence_for_source = 0;

                    for proposal in &response.proposals {
                        let accepted = accept_capability_proposal(
                            repository,
                            &application,
                            &source,
                            proposal,
                            embedder,
                        )?;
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
                    }

                    persist_analysis_state(
                        repository,
                        &source,
                        &content_hash,
                        AnalysisStateUpdate {
                            status: "succeeded",
                            error: None,
                            proposal_count: proposal_count as i64,
                            evidence_count: evidence_for_source,
                        },
                    )?;
                }
                Err(error) => {
                    summary.sources_failed += 1;
                    summary.errors.push(format!("{}: {error}", source.id));
                    persist_analysis_state(
                        repository,
                        &source,
                        &content_hash,
                        AnalysisStateUpdate {
                            status: "failed",
                            error: Some(error.to_string()),
                            proposal_count: 0,
                            evidence_count: 0,
                        },
                    )?;
                }
            }
        }
    }

    Ok(summary)
}

pub fn ensure_capability_embeddings<M>(
    repository: &Repository,
    capabilities: &[CapabilityRecord],
    embedder: &M,
) -> CapabilityDiscoveryResult<EmbeddingIndexSummary>
where
    M: CapabilityEmbeddingProvider,
{
    let mut pending = Vec::new();
    let mut cached_embeddings = 0;

    for capability in capabilities {
        let semantic_text = capability_semantic_text(capability);
        let source_text_hash = stable_hash(&semantic_text);
        let cached = repository.get_capability_embedding(
            &capability.id,
            CAPABILITY_EMBEDDING_MODEL_ID,
            CAPABILITY_EMBEDDING_MODEL_ID,
        )?;

        if cached
            .as_ref()
            .is_some_and(|record| record.source_text_hash == source_text_hash)
        {
            cached_embeddings += 1;
            continue;
        }

        pending.push((capability.clone(), semantic_text, source_text_hash));
    }

    if pending.is_empty() {
        return Ok(EmbeddingIndexSummary {
            total_capabilities: capabilities.len(),
            cached_embeddings,
            embeddings_written: 0,
            embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        });
    }

    let texts = pending
        .iter()
        .map(|(_, text, _)| text.clone())
        .collect::<Vec<_>>();
    let batch = embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts,
    })?;

    if batch.embeddings.len() != pending.len() {
        return Err(CapabilityDiscoveryError::InvalidProviderResponse {
            message: format!(
                "embedding provider returned {} vectors for {} texts",
                batch.embeddings.len(),
                pending.len()
            ),
        });
    }

    let updated_at = repository.current_timestamp()?;

    let embeddings_written = batch.embeddings.len();

    for ((capability, _, source_text_hash), embedding) in pending.into_iter().zip(batch.embeddings)
    {
        repository.upsert_capability_embedding(&CapabilityEmbeddingRecord {
            capability_id: capability.id,
            embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: normalize_vector(embedding),
            source_text_hash,
            updated_at: updated_at.clone(),
        })?;
    }

    Ok(EmbeddingIndexSummary {
        total_capabilities: capabilities.len(),
        cached_embeddings,
        embeddings_written,
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        model_version: batch.model_version,
    })
}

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
    ensure_capability_embeddings(repository, capabilities, embedder)?;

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
    let capabilities_by_id = capabilities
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

#[derive(Clone, Debug, PartialEq)]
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

#[derive(Clone, Debug, PartialEq)]
struct CanonicalCapabilityResolution {
    capability: CapabilityRecord,
    created: bool,
}

fn canonicalize_capability_proposal<M>(
    repository: &Repository,
    proposal: &CapabilityProposal,
    embedder: &M,
) -> CapabilityDiscoveryResult<CanonicalCapabilityResolution>
where
    M: CapabilityEmbeddingProvider,
{
    let capabilities = repository.list_capabilities()?;

    if let Some(existing) = exact_or_near_text_match(proposal, &capabilities) {
        return Ok(CanonicalCapabilityResolution {
            capability: existing,
            created: false,
        });
    }

    if let Some(existing) = semantic_canonical_match(repository, proposal, &capabilities, embedder)?
    {
        return Ok(CanonicalCapabilityResolution {
            capability: existing,
            created: false,
        });
    }

    let capability = CapabilityRecord {
        id: discovered_capability_id(repository, proposal)?,
        name: proposal.name.trim().to_string(),
        description: proposal.description.trim().to_string(),
    };

    repository.upsert_capability_with_origin(&capability, DISCOVERED_CAPABILITY_ORIGIN)?;

    Ok(CanonicalCapabilityResolution {
        capability,
        created: true,
    })
}

fn semantic_canonical_match<M>(
    repository: &Repository,
    proposal: &CapabilityProposal,
    capabilities: &[CapabilityRecord],
    embedder: &M,
) -> CapabilityDiscoveryResult<Option<CapabilityRecord>>
where
    M: CapabilityEmbeddingProvider,
{
    if capabilities.is_empty() {
        return Ok(None);
    }

    if ensure_capability_embeddings(repository, capabilities, embedder).is_err() {
        return Ok(None);
    }

    let proposal_text = proposal_semantic_text(proposal);
    let proposal_embedding = match embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: vec![proposal_text],
    }) {
        Ok(batch) => batch.embeddings.first().cloned(),
        Err(_) => None,
    };
    let Some(proposal_embedding) = proposal_embedding else {
        return Ok(None);
    };
    let proposal_embedding = normalize_vector(proposal_embedding);
    let existing_embeddings = repository.list_capability_embeddings_for_model(
        CAPABILITY_EMBEDDING_MODEL_ID,
        CAPABILITY_EMBEDDING_MODEL_ID,
    )?;
    let capabilities_by_id = capabilities
        .iter()
        .map(|capability| (capability.id.as_str(), capability))
        .collect::<BTreeMap<_, _>>();

    let best_match = existing_embeddings
        .into_iter()
        .filter_map(|embedding| {
            let capability = capabilities_by_id.get(embedding.capability_id.as_str())?;
            Some((
                dot_product(&proposal_embedding, &embedding.embedding),
                (*capability).clone(),
            ))
        })
        .max_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(Ordering::Equal));

    Ok(best_match.and_then(|(score, capability)| {
        (score >= CANONICAL_SEMANTIC_REUSE_SCORE).then_some(capability)
    }))
}

fn exact_or_near_text_match(
    proposal: &CapabilityProposal,
    capabilities: &[CapabilityRecord],
) -> Option<CapabilityRecord> {
    let proposal_name = normalize_text(&proposal.name);
    let proposal_text = normalize_text(&proposal_semantic_text(proposal));
    let proposal_tokens = token_set(&proposal_text);

    if looks_like_image_text_extraction(&proposal_tokens) {
        if let Some(capability) = capabilities
            .iter()
            .find(|capability| capability.id == "image.ocr")
        {
            return Some(capability.clone());
        }
    }

    capabilities
        .iter()
        .find(|capability| {
            let capability_name = normalize_text(&capability.name);
            let capability_text = normalize_text(&capability_semantic_text(capability));

            capability_name == proposal_name
                || capability_text == proposal_text
                || jaccard(&proposal_tokens, &token_set(&capability_text))
                    >= CANONICAL_TOKEN_REUSE_SCORE
        })
        .cloned()
}

fn discovered_capability_id(
    repository: &Repository,
    proposal: &CapabilityProposal,
) -> CapabilityDiscoveryResult<String> {
    let slug = slugify(&proposal.name);
    let base_id = format!("discovered.{slug}");

    if !repository.capability_exists(&base_id)? {
        return Ok(base_id);
    }

    let hash = stable_hash(&proposal_semantic_text(proposal));
    let fallback_id = format!("discovered.{slug}.{}", &hash[..12.min(hash.len())]);

    Ok(fallback_id)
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

fn build_extraction_prompt(request: &CapabilityExtractionRequest) -> String {
    format!(
        "You extract local tool capabilities from one bounded source.\n\
Use only facts explicitly supported by the provided source text or metadata.\n\
Do not use general knowledge about the application. Do not infer unsupported behavior.\n\
Do not invent capabilities. Keep capability names and descriptions application-independent.\n\
Keep every JSON string concise: one short phrase for name and one sentence for description/evidence.\n\
Return structured JSON only. Do not assign persistent IDs.\n\
Return at most {MAX_PROPOSALS_PER_SOURCE} proposals. If the source does not explicitly support any user-task capability, return an empty proposals array.\n\n\
Source id: {}\n\
Source type: {}\n\
Source title: {}\n\
Detected application name: {}\n\
Bounded metadata:\n{}\n\n\
Bounded source text:\n{}",
        EXTRACTION_PROMPT_SOURCE_ID,
        request.documentation_source.source_type,
        request
            .documentation_source
            .title
            .as_deref()
            .unwrap_or("untitled"),
        request.detected_application.name,
        request.metadata_summary,
        request.bounded_text
    )
}

fn build_extraction_json_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "proposals": {
                "type": "array",
                "maxItems": MAX_PROPOSALS_PER_SOURCE,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "name": { "type": "string", "maxLength": 80 },
                        "description": { "type": "string", "maxLength": 220 },
                        "evidenceSummary": { "type": "string", "maxLength": 260 },
                        "sourceId": { "type": "string" }
                    },
                    "required": ["name", "description", "evidenceSummary", "sourceId"]
                }
            }
        },
        "required": ["proposals"]
    })
}

fn parse_extraction_response(
    response: &str,
    expected_source_id: &str,
    metrics: Option<LocalModelGenerationMetrics>,
) -> CapabilityDiscoveryResult<CapabilityExtractionResponse> {
    let parsed =
        serde_json::from_str::<ModelCapabilityExtractionResponse>(response).map_err(|error| {
            CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!("invalid extraction JSON: {error}"),
            }
        })?;
    let proposals = parsed
        .proposals
        .into_iter()
        .filter_map(|proposal| validated_proposal(proposal, expected_source_id))
        .take(MAX_PROPOSALS_PER_SOURCE)
        .collect::<Vec<_>>();

    Ok(CapabilityExtractionResponse { proposals, metrics })
}

fn validated_proposal(
    proposal: ModelCapabilityProposal,
    expected_source_id: &str,
) -> Option<CapabilityProposal> {
    let name = compact_whitespace(&proposal.name);
    let description = compact_whitespace(&proposal.description);
    let evidence_summary = compact_whitespace(&proposal.evidence_summary);
    let source_id = compact_whitespace(&proposal.source_id);

    if name.is_empty()
        || description.is_empty()
        || evidence_summary.is_empty()
        || source_id != expected_source_id
    {
        return None;
    }

    Some(CapabilityProposal {
        name,
        description,
        evidence_summary,
        source_id,
    })
}

fn build_shortlist_resolver_prompt(request: &SemanticShortlistResolverRequest) -> String {
    let candidates = request
        .candidates
        .iter()
        .map(|candidate| {
            format!(
                "- {}: {} {}",
                candidate.capability_id, candidate.name, candidate.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        "You resolve a user query against only the provided semantic shortlist.\n\
Choose one capabilityId from the shortlist only when it clearly matches, otherwise return null.\n\
Do not invent capabilities. Do not use application data. Return JSON only.\n\n\
Original query: {}\n\
Normalized query: {}\n\
Detected language: {:?}\n\n\
Shortlist:\n{}",
        request.query.original, request.query.normalized, request.query.language, candidates
    )
}

fn build_shortlist_resolver_json_schema(candidates: &[SemanticCapabilityMatch]) -> Value {
    let candidate_ids = candidates
        .iter()
        .map(|candidate| candidate.capability_id.clone())
        .collect::<Vec<_>>();

    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "capabilityId": {
                "anyOf": [
                    { "type": "string", "enum": candidate_ids },
                    { "type": "null" }
                ]
            }
        },
        "required": ["capabilityId"]
    })
}

fn parse_shortlist_resolver_response(
    response: &str,
    candidates: &[SemanticCapabilityMatch],
    metrics: Option<LocalModelGenerationMetrics>,
) -> CapabilityDiscoveryResult<SemanticShortlistResolverResponse> {
    let parsed =
        serde_json::from_str::<ModelShortlistResolverResponse>(response).map_err(|error| {
            CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!("invalid shortlist resolver JSON: {error}"),
            }
        })?;
    let candidate_ids = candidates
        .iter()
        .map(|candidate| candidate.capability_id.as_str())
        .collect::<HashSet<_>>();

    if let Some(capability_id) = parsed.capability_id.as_deref() {
        if !candidate_ids.contains(capability_id) {
            return Err(CapabilityDiscoveryError::InvalidProviderResponse {
                message: format!(
                    "shortlist resolver returned capability outside shortlist: {capability_id}"
                ),
            });
        }
    }

    Ok(SemanticShortlistResolverResponse {
        capability_id: parsed.capability_id,
        metrics,
    })
}

fn bounded_documentation_text(source: &DocumentationSourceRecord, limit: usize) -> String {
    let source_path = PathBuf::from(&source.source_reference);
    let text = if source_path.is_file() {
        read_text_file(&source_path).unwrap_or_default()
    } else if source_path.is_dir() {
        read_text_files_in_directory(&source_path)
    } else {
        source.title.clone().unwrap_or_default()
    };

    limit_chars(&compact_whitespace(&text), limit)
}

fn read_text_files_in_directory(directory: &Path) -> String {
    let mut text = String::new();
    let mut visited_files = 0;

    collect_text_files(directory, 0, &mut visited_files, &mut text);

    text
}

fn collect_text_files(
    directory: &Path,
    depth: usize,
    visited_files: &mut usize,
    text: &mut String,
) {
    if depth > MAX_DOCUMENTATION_DEPTH || *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        if *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
            return;
        }

        let path = entry.path();

        if path.is_dir() {
            collect_text_files(&path, depth + 1, visited_files, text);
            continue;
        }

        if let Some(file_text) = read_text_file(&path) {
            text.push(' ');
            text.push_str(&file_text);
            *visited_files += 1;
        }
    }
}

fn read_text_file(path: &Path) -> Option<String> {
    if !is_supported_text_path(path) {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    let bytes = if bytes.len() > MAX_DOCUMENT_BYTES {
        &bytes[..MAX_DOCUMENT_BYTES]
    } else {
        &bytes
    };
    let text = String::from_utf8_lossy(bytes);

    Some(strip_html_tags(&text))
}

fn is_supported_text_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "html" | "htm" | "txt" | "md"
            )
        })
}

fn strip_html_tags(value: &str) -> String {
    let mut text = String::new();
    let mut inside_tag = false;

    for character in value.chars() {
        match character {
            '<' => {
                inside_tag = true;
                text.push(' ');
            }
            '>' => {
                inside_tag = false;
                text.push(' ');
            }
            _ if !inside_tag => text.push(character),
            _ => {}
        }
    }

    text
}

fn bounded_metadata_summary(
    repository: &Repository,
    detected_application_id: &str,
    limit: usize,
) -> CapabilityDiscoveryResult<String> {
    let metadata = repository.list_application_metadata(detected_application_id)?;
    let joined = metadata
        .into_iter()
        .map(|item| {
            format!(
                "{}.{}={}",
                item.source_type, item.metadata_key, item.metadata_value
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    Ok(limit_chars(&joined, limit))
}

fn source_content_hash(
    source: &DocumentationSourceRecord,
    bounded_text: &str,
    metadata_summary: &str,
) -> String {
    stable_hash(&format!(
        "{}\0{}\0{}\0{}\0{}",
        source.id,
        source.source_type,
        source.title.as_deref().unwrap_or_default(),
        bounded_text,
        metadata_summary
    ))
}

fn bounded_evidence_text(proposal: &CapabilityProposal) -> String {
    limit_chars(
        &format!(
            "Local AI extraction with {CAPABILITY_EXTRACTION_MODEL_ID} from source {}: {}",
            proposal.source_id, proposal.evidence_summary
        ),
        600,
    )
}

fn capability_semantic_text(capability: &CapabilityRecord) -> String {
    format!(
        "{}\n{}",
        capability.name.trim(),
        capability.description.trim()
    )
}

fn proposal_semantic_text(proposal: &CapabilityProposal) -> String {
    format!("{}\n{}", proposal.name.trim(), proposal.description.trim())
}

fn normalize_text(value: &str) -> String {
    compact_whitespace(
        &value
            .chars()
            .flat_map(char::to_lowercase)
            .map(|character| {
                if character.is_alphanumeric() {
                    character
                } else {
                    ' '
                }
            })
            .collect::<String>(),
    )
}

fn token_set(value: &str) -> BTreeSet<String> {
    normalize_text(value)
        .split_whitespace()
        .filter(|token| token.len() > 2)
        .map(str::to_string)
        .collect()
}

fn looks_like_image_text_extraction(tokens: &BTreeSet<String>) -> bool {
    let has_text_action = tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "ocr" | "recognize" | "recognise" | "extract" | "copy" | "розпізнати" | "витягти"
        )
    });
    let has_text_object = tokens
        .iter()
        .any(|token| matches!(token.as_str(), "text" | "текст"));
    let has_image_object = tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "image"
                | "images"
                | "picture"
                | "pictures"
                | "photo"
                | "photos"
                | "зображення"
                | "фото"
        )
    });

    has_text_action && has_text_object && has_image_object
}

fn jaccard(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }

    let intersection = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;

    intersection / union
}

fn slugify(value: &str) -> String {
    let mut slug = String::new();
    let mut last_was_separator = true;

    for character in value.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
            last_was_separator = false;
            continue;
        }

        if !last_was_separator {
            slug.push('_');
            last_was_separator = true;
        }
    }

    let slug = slug.trim_matches('_');

    if slug.is_empty() {
        "capability".to_string()
    } else {
        slug.chars().take(48).collect()
    }
}

fn stable_record_id(prefix: &str, parts: &[&str]) -> String {
    let mut bytes = Vec::new();

    for part in parts {
        bytes.extend_from_slice(part.as_bytes());
        bytes.push(0);
    }

    format!("{prefix}:{}", hex_encode(&bytes))
}

fn stable_hash(value: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;

    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }

    format!("{hash:016x}")
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

fn limit_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

fn compact_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_vector(vector: Vec<f32>) -> Vec<f32> {
    let magnitude = vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt();

    if magnitude == 0.0 {
        return vector;
    }

    vector
        .into_iter()
        .map(|value| (f64::from(value) / magnitude) as f32)
        .collect()
}

fn dot_product(left: &[f32], right: &[f32]) -> f64 {
    left.iter()
        .zip(right.iter())
        .map(|(left, right)| f64::from(*left) * f64::from(*right))
        .sum()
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelCapabilityExtractionResponse {
    #[serde(default)]
    proposals: Vec<ModelCapabilityProposal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelCapabilityProposal {
    name: String,
    description: String,
    evidence_summary: String,
    source_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelShortlistResolverResponse {
    capability_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::error::Error;
    use std::time::Instant;

    use crate::candidate_resolution;
    use crate::database::models::ApplicationMetadataRecord;
    use crate::database::{seed_initial_data, DatabaseResult};
    use crate::keyword_intent_engine::{
        IntentExample, KEYWORD_FAST_PATH_INTENT_METHOD, UNKNOWN_CONFIDENCE_THRESHOLD,
    };
    use crate::query_normalization::normalize_query;
    use crate::recommendation_pipeline::{self, RecommendationPipelineStatus};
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
    fn unchanged_documentation_source_is_not_reanalyzed() -> Result<(), Box<dyn Error + Send + Sync>>
    {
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
    fn changed_canonical_capability_text_rebuilds_embedding(
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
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
    fn shortlist_resolver_response_cannot_return_outside_shortlist() {
        let candidates = vec![SemanticCapabilityMatch {
            capability_id: "pdf.merge".to_string(),
            name: "Merge PDFs".to_string(),
            description: "Combine PDF files.".to_string(),
            score: 0.72,
        }];
        let error = parse_shortlist_resolver_response(
            r#"{"capabilityId":"files.archive"}"#,
            &candidates,
            None,
        )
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
    fn candidate_resolver_still_requires_persisted_evidence(
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        let repository = seeded_repository()?;
        repository
            .upsert_detected_application(&detected_application("detected-preview", "Preview"))?;

        let candidates =
            candidate_resolution::resolve_candidates(&repository, PLATFORM, "image.ocr")?;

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

    #[ignore = "requires a running local Ollama service, qwen3:1.7b, and qwen3-embedding:0.6b"]
    #[test]
    fn real_ollama_dynamic_capability_discovery_smoke() -> Result<(), Box<dyn Error + Send + Sync>>
    {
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
        let copied_sources =
            copy_runtime_documentation_subset(&runtime_repository, &repository, 3)?;

        if copied_sources == 0 {
            eprintln!("real dynamic capability smoke skipped: no readable runtime documentation");
            return Ok(());
        }

        let provider = OllamaProvider::default();
        let status =
            match crate::local_model_intent::local_model_runtime_status(&repository, &provider) {
                Ok(status) => status,
                Err(error) => {
                    eprintln!(
                        "real dynamic capability smoke skipped: Ollama status failed: {error}"
                    );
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
        title: &str,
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
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: source_id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            source_type: "local_help".to_string(),
            source_reference: source_id.to_string(),
            title: Some(title.to_string()),
            collected_at: "2026-08-11 12:00:00".to_string(),
        })?;

        Ok(())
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
        fs::write(&path, content)?;
        repository
            .upsert_detected_application(&detected_application("detected-preview", "Preview"))?;
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: source_id.to_string(),
            detected_application_id: "detected-preview".to_string(),
            source_type: "local_help".to_string(),
            source_reference: path.to_string_lossy().to_string(),
            title: Some("Preview Help".to_string()),
            collected_at: "2026-08-11 12:00:00".to_string(),
        })?;

        Ok((repository, path, TempDirGuard { directory }))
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

    #[derive(Clone)]
    struct RuntimeDocumentationCandidate {
        application: PersistedDetectedApplicationRecord,
        source: DocumentationSourceRecord,
        priority: i32,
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
            for source in runtime_repository
                .list_documentation_sources(&application.detected_application.id)?
            {
                let text_preview = bounded_documentation_text(&source, 1_200);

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

    fn runtime_database_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
    }
}
