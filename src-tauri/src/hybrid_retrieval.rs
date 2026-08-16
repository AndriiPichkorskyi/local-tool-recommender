// File overview: Fuses lexical, document-vector, and capability-vector retrieval into one ranked list via Reciprocal Rank Fusion.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::capability_discovery::{
    semantic_retrieve, CapabilityDiscoveryResult, CapabilityEmbeddingProvider,
    CapabilityEmbeddingRequest, SemanticCapabilityMatch, CAPABILITY_EMBEDDING_MODEL_ID,
    SEMANTIC_MIN_SCORE,
};
use crate::database::models::{
    CapabilityRecord, DetectedApplicationRecord, DocumentationSourceRecord,
};
use crate::database::Repository;
use crate::document_knowledge::{
    fts5_prefix_match_query, normalize_bm25_score, retrieve_document_chunks_lexical,
    retrieve_document_chunks_with_embedding, DocumentChunkMatch,
};
use crate::query_normalization::NormalizedQuery;
use crate::vector_math::normalize_vector;

/// Standard RRF constant: `score = sum(1 / (k + rank))` across the channels a
/// candidate appears in. `k = 60` is the conventional default (Cormack et
/// al.) and is a plain algorithm parameter, so hardcoding it is acceptable
/// under AGENTS.md §26.1.
const RRF_K: f64 = 60.0;

/// Each channel is asked for more candidates than the final fused `limit`,
/// since fusing three independently-truncated top-`limit` lists can drop
/// items that would have ranked well combined but weren't top-`limit` under
/// any single channel. This is a fan-out size, not a relevance judgment: a
/// channel can legally fill all `channel_limit` slots with nearest-available
/// candidates even when none of them are actually relevant to the query (a
/// vector search always returns its top-K regardless of how far the nearest
/// neighbor actually is). `MIN_LEXICAL_SCORE`/`MIN_VECTOR_SCORE` below are
/// the actual relevance gate.
const CHANNEL_CANDIDATE_MULTIPLIER: usize = 4;
const MIN_CHANNEL_CANDIDATES: usize = 20;

/// Per-channel relevance floor applied before a candidate is allowed to
/// contribute to RRF fusion. Without this, a channel with no real match for
/// the query still contributes its top-K *nearest available* candidates --
/// e.g. `мікрофон` on a corpus with no audio-related content returning
/// whatever happens to be closest in vector space (pgAdmin, GitHub Desktop,
/// Keynote), which is worse than returning nothing: it looks like a real
/// answer. A candidate that fails its channel's floor is dropped from that
/// channel entirely rather than down-weighted, so a query with no channel
/// clearing its floor correctly fuses to an empty result.
///
/// `MIN_LEXICAL_SCORE` is 0.0: `document_knowledge::normalize_bm25_score`
/// (`-bm25_score`) is non-negative only when FTS5 actually matched a query
/// token, so this is the natural "a match occurred at all" boundary, not a
/// guess -- lexical hits are already real token matches by construction.
///
/// `MIN_VECTOR_SCORE` reuses `SEMANTIC_MIN_SCORE`, the existing, evaluated
/// cosine-similarity acceptance floor `classify_intent_with_semantic_retrieval`
/// already uses for capability matches. Both the document-chunk and
/// capability-vector channels are cosine similarity (dot product of
/// `vector_math::normalize_vector`-normalized vectors) on the same
/// `CAPABILITY_EMBEDDING_MODEL_ID`, so the same floor applies without
/// inventing a second, untested number.
const MIN_LEXICAL_SCORE: f64 = 0.0;
const MIN_VECTOR_SCORE: f64 = SEMANTIC_MIN_SCORE;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RetrievalChannel {
    Lexical,
    VectorChunks,
    VectorCapabilities,
    LexicalCapabilities,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FusedMatch {
    pub detected_application_id: String,
    pub document_chunk_id: Option<String>,
    pub capability_id: Option<String>,
    pub score: f64,
    pub channels: Vec<RetrievalChannel>,
}

/// Result of `hybrid_retrieve`. `matches` is the RRF-fused, per-application
/// ranked list (see `FusedMatch`). `applications`/`snippets` hydrate those
/// bare ids back into displayable records for callers building an API
/// response, keyed by `detected_application_id`; `snippets` is populated
/// only for applications a document/metadata channel actually matched.
/// `vector_channels_available` distinguishes "the embedding provider was
/// down, so this is lexical-only" from a silent partial result: per the
/// Phase 2a brief, that must be a visible degraded state, not just a
/// shorter list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HybridRetrievalOutcome {
    pub matches: Vec<FusedMatch>,
    pub applications: BTreeMap<String, DetectedApplicationRecord>,
    pub snippets: BTreeMap<String, DocumentChunkMatch>,
    pub vector_channels_available: bool,
}

impl HybridRetrievalOutcome {
    fn empty(vector_channels_available: bool) -> Self {
        Self {
            matches: Vec::new(),
            applications: BTreeMap::new(),
            snippets: BTreeMap::new(),
            vector_channels_available,
        }
    }

    /// Hydrates the fused, per-application match list into the API-facing
    /// `DocumentMatch` shape. A `FusedMatch` backed only by the capability
    /// channel (an application with `capability_evidence` for a
    /// semantically close capability, but no matching document/metadata
    /// text) is dropped here: `DocumentMatch` is specifically evidence that
    /// *text* was found, which is what makes an out-of-catalog query like
    /// `мікрофон` return something concrete instead of a bare capability
    /// guess.
    pub(crate) fn document_matches(&self) -> Vec<DocumentMatch> {
        self.matches
            .iter()
            .filter_map(|fused| {
                let snippet_match = self.snippets.get(&fused.detected_application_id)?;

                Some(DocumentMatch {
                    detected_application: snippet_match.detected_application.clone(),
                    documentation_source: snippet_match.documentation_source.clone(),
                    snippet: snippet_match.snippet.clone(),
                    score: fused.score,
                    capability_id: fused.capability_id.clone(),
                    channels: fused.channels.clone(),
                })
            })
            .collect()
    }
}

/// API-facing hydration of a `FusedMatch`: an application with actual
/// matching document or metadata text, plus enough context (source,
/// snippet, contributing channels) to explain why it ranked where it did.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentMatch {
    pub detected_application: DetectedApplicationRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub snippet: String,
    pub score: f64,
    pub capability_id: Option<String>,
    pub channels: Vec<RetrievalChannel>,
}

/// Wraps lexical-only results (no RRF fusion, single channel) in the same
/// `DocumentMatch` shape `HybridRetrievalOutcome::document_matches` produces,
/// for callers that skip the vector channels entirely (see
/// `recommendation_pipeline::document_matches_for_query`).
pub(crate) fn document_matches_from_lexical(
    matches: Vec<DocumentChunkMatch>,
) -> Vec<DocumentMatch> {
    matches
        .into_iter()
        .map(|chunk_match| DocumentMatch {
            detected_application: chunk_match.detected_application,
            documentation_source: chunk_match.documentation_source,
            snippet: chunk_match.snippet,
            score: chunk_match.score,
            capability_id: None,
            channels: vec![RetrievalChannel::Lexical],
        })
        .collect()
}

struct CapabilityApplicationMatch {
    detected_application: DetectedApplicationRecord,
    capability_id: String,
    score: f64,
}

#[derive(Default)]
struct FusionAccumulator {
    score: f64,
    document_chunk_id: Option<String>,
    capability_id: Option<String>,
    channels: Vec<RetrievalChannel>,
}

/// Runs all four retrieval channels and fuses them with RRF:
///
/// 1. lexical (FTS5/BM25) over document chunk text + application metadata
/// 2. vector search over `document_chunk_embeddings`
/// 3. vector search over `capability_embeddings`, expanded to the detected
///    applications that back each matched capability
/// 4. lexical (FTS5/BM25) over `capabilities_fts` -- canonical capability
///    name/description, `capability_localizations`, and `capability_examples`
///    keywords (see `docs/os-derived-capability-catalog.md` §5.3) -- expanded
///    to backing applications the same way channel 3 is
///
/// Channels 2 and 3 depend on the local embedding provider; if it is
/// unavailable they are skipped (matching the existing convention in
/// `classify_intent_with_semantic_retrieval_outcome`, which also treats any
/// semantic-retrieval failure as "unavailable" rather than partitioning by
/// error kind) and `vector_channels_available` is set to `false`. Channels 1
/// and 4 have no model dependency and always run, so hybrid retrieval keeps
/// working with the local model provider down -- this is what lets a
/// capability whose OS-shipped locale matches the query lexically (e.g. a
/// `uk.lproj` Automator localization) surface even with Ollama unreachable.
pub(crate) fn hybrid_retrieve<M>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    platform: &str,
    detected_application_id: Option<&str>,
    limit: usize,
    embedder: &M,
) -> CapabilityDiscoveryResult<HybridRetrievalOutcome>
where
    M: CapabilityEmbeddingProvider,
{
    if limit == 0 {
        return Ok(HybridRetrievalOutcome::empty(true));
    }

    let channel_limit = (limit * CHANNEL_CANDIDATE_MULTIPLIER).max(MIN_CHANNEL_CANDIDATES);
    let mut lexical_matches = retrieve_document_chunks_lexical(
        repository,
        query,
        detected_application_id,
        channel_limit,
    )?;
    lexical_matches.retain(|candidate| candidate.score >= MIN_LEXICAL_SCORE);
    let lexical_capability_application_matches = run_lexical_capability_channel(
        repository,
        query,
        platform,
        detected_application_id,
        channel_limit,
    )?;
    let (vector_chunk_matches, capability_application_matches, vector_channels_available) =
        match run_vector_channels(
            repository,
            query,
            capabilities,
            platform,
            detected_application_id,
            channel_limit,
            embedder,
        ) {
            Ok((chunks, capabilities)) => (chunks, capabilities, true),
            Err(_) => (Vec::new(), Vec::new(), false),
        };

    let mut accumulators = BTreeMap::<String, FusionAccumulator>::new();
    let mut applications = BTreeMap::<String, DetectedApplicationRecord>::new();
    let mut snippets = BTreeMap::<String, DocumentChunkMatch>::new();

    accumulate_document_channel(
        &mut accumulators,
        &mut applications,
        &mut snippets,
        &lexical_matches,
        RetrievalChannel::Lexical,
    );
    accumulate_document_channel(
        &mut accumulators,
        &mut applications,
        &mut snippets,
        &vector_chunk_matches,
        RetrievalChannel::VectorChunks,
    );
    accumulate_capability_channel(
        &mut accumulators,
        &mut applications,
        &lexical_capability_application_matches,
        RetrievalChannel::LexicalCapabilities,
    );
    accumulate_capability_channel(
        &mut accumulators,
        &mut applications,
        &capability_application_matches,
        RetrievalChannel::VectorCapabilities,
    );

    let mut matches = accumulators
        .into_iter()
        .map(|(detected_application_id, accumulator)| FusedMatch {
            detected_application_id,
            document_chunk_id: accumulator.document_chunk_id,
            capability_id: accumulator.capability_id,
            score: accumulator.score,
            channels: accumulator.channels,
        })
        .collect::<Vec<_>>();

    matches.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.detected_application_id
                    .cmp(&right.detected_application_id)
            })
    });
    matches.truncate(limit);

    Ok(HybridRetrievalOutcome {
        matches,
        applications,
        snippets,
        vector_channels_available,
    })
}

fn run_vector_channels<M>(
    repository: &Repository,
    query: &NormalizedQuery,
    capabilities: &[CapabilityRecord],
    platform: &str,
    detected_application_id: Option<&str>,
    channel_limit: usize,
    embedder: &M,
) -> CapabilityDiscoveryResult<(Vec<DocumentChunkMatch>, Vec<CapabilityApplicationMatch>)>
where
    M: CapabilityEmbeddingProvider,
{
    let query_embedding = embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: vec![query.normalized.clone()],
    })?;
    let query_vector = query_embedding
        .embeddings
        .into_iter()
        .next()
        .map(normalize_vector)
        .unwrap_or_default();

    let mut chunk_matches = retrieve_document_chunks_with_embedding(
        repository,
        &query_vector,
        detected_application_id,
        channel_limit,
    )?;
    chunk_matches.retain(|candidate| candidate.score >= MIN_VECTOR_SCORE);

    let mut capability_matches = semantic_retrieve(repository, query, capabilities, embedder)?;
    capability_matches.retain(|candidate| candidate.score >= MIN_VECTOR_SCORE);
    let capability_application_matches = expand_capability_matches_to_applications(
        repository,
        platform,
        detected_application_id,
        &capability_matches,
    )?;

    Ok((chunk_matches, capability_application_matches))
}

/// A capability match is not itself tied to one application; it is expanded
/// to the detected applications that have `capability_evidence` for it (the
/// same lookup `candidate_resolution` uses), keeping only the
/// highest-scoring capability per application so each application ranks
/// once in this channel.
fn expand_capability_matches_to_applications(
    repository: &Repository,
    platform: &str,
    detected_application_id: Option<&str>,
    capability_matches: &[SemanticCapabilityMatch],
) -> CapabilityDiscoveryResult<Vec<CapabilityApplicationMatch>> {
    let mut best_per_application = BTreeMap::<String, CapabilityApplicationMatch>::new();

    for capability_match in capability_matches {
        let candidates = repository
            .list_candidate_evidence_for_capability(&capability_match.capability_id, platform)?;

        for candidate in candidates {
            if detected_application_id
                .is_some_and(|filter_id| filter_id != candidate.detected_application.id)
            {
                continue;
            }

            best_per_application
                .entry(candidate.detected_application.id.clone())
                .and_modify(|existing| {
                    if capability_match.score > existing.score {
                        existing.score = capability_match.score;
                        existing.capability_id = capability_match.capability_id.clone();
                    }
                })
                .or_insert_with(|| CapabilityApplicationMatch {
                    detected_application: candidate.detected_application.clone(),
                    capability_id: capability_match.capability_id.clone(),
                    score: capability_match.score,
                });
        }
    }

    let mut matches = best_per_application.into_values().collect::<Vec<_>>();
    matches.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.detected_application
                    .id
                    .cmp(&right.detected_application.id)
            })
    });

    Ok(matches)
}

/// Folds an already score-sorted `DocumentChunkMatch` list into per-application
/// RRF contributions. Multiple chunks from the same application collapse to
/// that application's single best (first-seen, since the input is sorted)
/// rank in this channel, matching FusedMatch's per-application granularity.
fn accumulate_document_channel(
    accumulators: &mut BTreeMap<String, FusionAccumulator>,
    applications: &mut BTreeMap<String, DetectedApplicationRecord>,
    snippets: &mut BTreeMap<String, DocumentChunkMatch>,
    matches: &[DocumentChunkMatch],
    channel: RetrievalChannel,
) {
    let mut ranked_applications = Vec::new();

    for candidate in matches {
        let application_id = candidate.detected_application.id.clone();

        applications
            .entry(application_id.clone())
            .or_insert_with(|| candidate.detected_application.clone());
        snippets
            .entry(application_id.clone())
            .or_insert_with(|| candidate.clone());

        if ranked_applications.contains(&application_id) {
            continue;
        }
        ranked_applications.push(application_id.clone());

        let rank = ranked_applications.len();
        let accumulator = accumulators.entry(application_id).or_default();
        accumulator.score += rrf_contribution(rank);
        accumulator.channels.push(channel);
        if accumulator.document_chunk_id.is_none() {
            accumulator.document_chunk_id = Some(candidate.chunk.id.clone());
        }
    }
}

fn accumulate_capability_channel(
    accumulators: &mut BTreeMap<String, FusionAccumulator>,
    applications: &mut BTreeMap<String, DetectedApplicationRecord>,
    matches: &[CapabilityApplicationMatch],
    channel: RetrievalChannel,
) {
    for (index, candidate) in matches.iter().enumerate() {
        let application_id = candidate.detected_application.id.clone();

        applications
            .entry(application_id.clone())
            .or_insert_with(|| candidate.detected_application.clone());

        let rank = index + 1;
        let accumulator = accumulators.entry(application_id).or_default();
        accumulator.score += rrf_contribution(rank);
        accumulator.channels.push(channel);
        if accumulator.capability_id.is_none() {
            accumulator.capability_id = Some(candidate.capability_id.clone());
        }
    }
}

/// Lexical counterpart to the capability half of `run_vector_channels`: FTS5
/// search over `capabilities_fts` (see `docs/os-derived-capability-catalog.md`
/// §5.3), scored and floored the same way `retrieve_document_chunks_lexical`
/// scores document/metadata hits, then expanded to backing applications via
/// the same `expand_capability_matches_to_applications` the vector
/// capability channel uses. Has no embedding-provider dependency, so it runs
/// unconditionally alongside the always-on document lexical channel.
fn run_lexical_capability_channel(
    repository: &Repository,
    query: &NormalizedQuery,
    platform: &str,
    detected_application_id: Option<&str>,
    channel_limit: usize,
) -> CapabilityDiscoveryResult<Vec<CapabilityApplicationMatch>> {
    let Some(fts_match_query) = fts5_prefix_match_query(&query.tokens) else {
        return Ok(Vec::new());
    };

    let mut capability_matches = repository
        .search_capabilities_fts(&fts_match_query, channel_limit)?
        .into_iter()
        .map(|hit| SemanticCapabilityMatch {
            capability_id: hit.capability_id,
            name: hit.name,
            description: hit.description,
            score: normalize_bm25_score(hit.bm25_score),
        })
        .collect::<Vec<_>>();
    capability_matches.retain(|candidate| candidate.score >= MIN_LEXICAL_SCORE);

    expand_capability_matches_to_applications(
        repository,
        platform,
        detected_application_id,
        &capability_matches,
    )
}

fn rrf_contribution(rank_one_based: usize) -> f64 {
    1.0 / (RRF_K + rank_one_based as f64)
}

#[cfg(test)]
mod tests {
    use crate::capability_discovery::{
        CapabilityDiscoveryError, CapabilityDiscoveryResult, CapabilityEmbeddingBatch,
        CapabilityEmbeddingProvider, CapabilityEmbeddingRequest,
    };
    use crate::database::models::{
        CapabilityEmbeddingRecord, CapabilityEvidenceRecord, CapabilityLocalizationRecord,
        CapabilityRecord, DetectedApplicationRecord, DocumentChunkEmbeddingRecord,
        DocumentChunkRecord, DocumentationSourceRecord,
    };
    use crate::database::{DatabaseResult, Repository};
    use crate::query_normalization::QueryLanguage;

    use super::*;

    const PLATFORM: &str = "macos";

    #[test]
    fn fuses_lexical_and_vector_chunk_hits_for_the_same_application() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        repository.upsert_documentation_source(&documentation_source("detected-preview"))?;
        let chunk = document_chunk(
            "detected-preview",
            "Record audio from the built-in microphone.",
        );
        repository.upsert_document_chunk(&chunk)?;
        repository.upsert_document_chunk_embedding(&DocumentChunkEmbeddingRecord {
            document_chunk_id: chunk.id.clone(),
            embedding_model: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: vec![1.0, 0.0],
            source_text_hash: chunk.text_hash.clone(),
            updated_at: repository.current_timestamp()?,
        })?;

        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["microphone"]),
            &[],
            PLATFORM,
            None,
            5,
            &FixtureEmbedder::matching(),
        )
        .expect("hybrid retrieval should succeed");

        assert!(outcome.vector_channels_available);
        assert_eq!(outcome.matches.len(), 1);
        let fused = &outcome.matches[0];
        assert_eq!(fused.detected_application_id, "detected-preview");
        assert_eq!(fused.document_chunk_id.as_deref(), Some(chunk.id.as_str()));
        assert!(fused.channels.contains(&RetrievalChannel::Lexical));
        assert!(fused.channels.contains(&RetrievalChannel::VectorChunks));
        assert_eq!(fused.score, 2.0 / (RRF_K + 1.0));
        assert!(outcome.snippets.contains_key("detected-preview"));
        assert!(outcome.applications.contains_key("detected-preview"));

        Ok(())
    }

    #[test]
    fn capability_channel_expands_to_backing_applications() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "audio.record".to_string(),
            name: "Record audio".to_string(),
            description: "Record audio from a microphone.".to_string(),
        })?;
        repository.upsert_capability_embedding(&CapabilityEmbeddingRecord {
            capability_id: "audio.record".to_string(),
            embedding_model: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: vec![1.0, 0.0],
            source_text_hash: "hash-audio-record".to_string(),
            updated_at: repository.current_timestamp()?,
        })?;
        repository.upsert_detected_application(&detected_application("detected-quicktime"))?;
        repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
            id: "evidence-quicktime-audio".to_string(),
            detected_application_id: "detected-quicktime".to_string(),
            capability_id: "audio.record".to_string(),
            source_type: "metadata".to_string(),
            source_reference: "NSMicrophoneUsageDescription".to_string(),
            evidence_text: "QuickTime Player needs microphone access.".to_string(),
            confidence: 0.9,
            inference_method: "metadata_rule".to_string(),
            collected_at: repository.current_timestamp()?,
        })?;
        let capabilities = repository.list_capabilities()?;

        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["microphone"]),
            &capabilities,
            PLATFORM,
            None,
            5,
            &FixtureEmbedder::matching(),
        )
        .expect("hybrid retrieval should succeed");

        assert_eq!(outcome.matches.len(), 1);
        let fused = &outcome.matches[0];
        assert_eq!(fused.detected_application_id, "detected-quicktime");
        assert_eq!(fused.capability_id.as_deref(), Some("audio.record"));
        assert!(fused
            .channels
            .contains(&RetrievalChannel::VectorCapabilities));

        Ok(())
    }

    /// Per `docs/os-derived-capability-catalog.md` §5.3: a capability whose
    /// only textual match is a localized (non-English) name/description must
    /// still resolve to its backing application via the lexical capability
    /// channel, and it must do so with no embedding provider at all -- this
    /// is what makes a `uk.lproj` Automator localization findable even with
    /// Ollama unreachable, unlike the vector capability channel above.
    #[test]
    fn lexical_capability_channel_matches_via_localized_text_without_an_embedder(
    ) -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "audio.record".to_string(),
            name: "Record audio".to_string(),
            description: "Record audio from a microphone.".to_string(),
        })?;
        repository.upsert_capability_localization(&CapabilityLocalizationRecord {
            capability_id: "audio.record".to_string(),
            locale: "uk".to_string(),
            name: "Записати звук".to_string(),
            description: "Записує звук із мікрофона.".to_string(),
        })?;
        repository.upsert_detected_application(&detected_application("detected-quicktime"))?;
        repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
            id: "evidence-quicktime-audio".to_string(),
            detected_application_id: "detected-quicktime".to_string(),
            capability_id: "audio.record".to_string(),
            source_type: "metadata".to_string(),
            source_reference: "NSMicrophoneUsageDescription".to_string(),
            evidence_text: "QuickTime Player needs microphone access.".to_string(),
            confidence: 0.9,
            inference_method: "metadata_rule".to_string(),
            collected_at: repository.current_timestamp()?,
        })?;
        let capabilities = repository.list_capabilities()?;

        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["мікрофон"]),
            &capabilities,
            PLATFORM,
            None,
            5,
            &UnavailableEmbedder,
        )
        .expect("lexical channels should still succeed when embeddings are unavailable");

        assert!(!outcome.vector_channels_available);
        assert_eq!(outcome.matches.len(), 1);
        let fused = &outcome.matches[0];
        assert_eq!(fused.detected_application_id, "detected-quicktime");
        assert_eq!(fused.capability_id.as_deref(), Some("audio.record"));
        assert_eq!(fused.channels, vec![RetrievalChannel::LexicalCapabilities]);

        Ok(())
    }

    #[test]
    fn embedding_provider_unavailable_degrades_to_lexical_only() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        repository.upsert_documentation_source(&documentation_source("detected-preview"))?;
        repository.upsert_document_chunk(&document_chunk(
            "detected-preview",
            "Record audio from the built-in microphone.",
        ))?;

        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["microphone"]),
            &[],
            PLATFORM,
            None,
            5,
            &UnavailableEmbedder,
        )
        .expect("lexical channel should still succeed when embeddings are unavailable");

        assert!(!outcome.vector_channels_available);
        assert_eq!(outcome.matches.len(), 1);
        assert_eq!(
            outcome.matches[0].detected_application_id,
            "detected-preview"
        );
        assert_eq!(outcome.matches[0].channels, vec![RetrievalChannel::Lexical]);

        Ok(())
    }

    #[test]
    fn below_floor_vector_matches_are_dropped_instead_of_returned_as_top_k() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application("detected-unrelated"))?;
        repository.upsert_documentation_source(&documentation_source("detected-unrelated"))?;
        let chunk = document_chunk(
            "detected-unrelated",
            "Manage spreadsheets and export CSV reports.",
        );
        repository.upsert_document_chunk(&chunk)?;
        repository.upsert_document_chunk_embedding(&DocumentChunkEmbeddingRecord {
            document_chunk_id: chunk.id.clone(),
            embedding_model: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: vec![1.0, 0.0],
            source_text_hash: chunk.text_hash.clone(),
            updated_at: repository.current_timestamp()?,
        })?;
        repository.upsert_capability(&CapabilityRecord {
            id: "files.archive".to_string(),
            name: "Archive files".to_string(),
            description: "Compress files into an archive.".to_string(),
        })?;
        repository.upsert_capability_embedding(&CapabilityEmbeddingRecord {
            capability_id: "files.archive".to_string(),
            embedding_model: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: super::CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: vec![1.0, 0.0],
            source_text_hash: "hash-files-archive".to_string(),
            updated_at: repository.current_timestamp()?,
        })?;
        let capabilities = repository.list_capabilities()?;

        // The fixture embedder returns a query vector orthogonal to every
        // stored embedding above (cosine similarity 0.0), and the query
        // token shares nothing with the unrelated chunk text, so neither
        // channel should clear its floor -- this is the "мікрофон returns
        // pgAdmin/GitHub Desktop/Keynote" bug: a channel with no real match
        // must not fall back to its nearest available candidates.
        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["мікрофон"]),
            &capabilities,
            PLATFORM,
            None,
            5,
            &FixtureEmbedder::orthogonal(),
        )
        .expect("hybrid retrieval should succeed");

        assert!(outcome.vector_channels_available);
        assert!(
            outcome.matches.is_empty(),
            "a query with nothing clearing any channel's relevance floor should return nothing, \
             not the nearest available candidates: {:?}",
            outcome.matches
        );

        Ok(())
    }

    #[test]
    fn zero_limit_returns_empty_outcome() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let outcome = hybrid_retrieve(
            &repository,
            &fixture_query(&["microphone"]),
            &[],
            PLATFORM,
            None,
            0,
            &FixtureEmbedder::matching(),
        )
        .expect("hybrid retrieval should succeed");

        assert!(outcome.matches.is_empty());

        Ok(())
    }

    fn fixture_query(tokens: &[&str]) -> NormalizedQuery {
        NormalizedQuery {
            original: tokens.join(" "),
            normalized: tokens.join(" "),
            language: QueryLanguage::Unknown,
            tokens: tokens.iter().map(|token| token.to_string()).collect(),
        }
    }

    fn detected_application(id: &str) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: None,
            identifier: Some(format!("com.example.{id}")),
            match_method: "unmatched".to_string(),
            name: id.replace('-', " "),
            path: format!("/Applications/{id}.app"),
            version: Some("1.0".to_string()),
            platform: PLATFORM.to_string(),
            detected_at: "2026-08-14 10:00:00".to_string(),
        }
    }

    fn documentation_source(detected_application_id: &str) -> DocumentationSourceRecord {
        DocumentationSourceRecord {
            id: format!("source-{detected_application_id}"),
            detected_application_id: detected_application_id.to_string(),
            source_type: "local_html".to_string(),
            source_reference: format!("/Applications/{detected_application_id}.app/help.html"),
            title: None,
            collected_at: "2026-08-14 10:00:00".to_string(),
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
            created_at: "2026-08-14 10:00:00".to_string(),
        }
    }

    struct FixtureEmbedder {
        vector: Vec<f32>,
    }

    impl FixtureEmbedder {
        fn matching() -> Self {
            Self {
                vector: vec![1.0, 0.0],
            }
        }

        fn orthogonal() -> Self {
            Self {
                vector: vec![0.0, 1.0],
            }
        }
    }

    impl CapabilityEmbeddingProvider for FixtureEmbedder {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            Ok(CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request.texts.iter().map(|_| self.vector.clone()).collect(),
                elapsed_ms: 1,
            })
        }
    }

    struct UnavailableEmbedder;

    impl CapabilityEmbeddingProvider for UnavailableEmbedder {
        fn embed_texts(
            &self,
            _request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<CapabilityEmbeddingBatch> {
            Err(CapabilityDiscoveryError::EmbeddingUnavailable {
                message: "fixture embedder unavailable".to_string(),
            })
        }
    }
}
