// File overview: Creates and reuses capability embeddings for semantic intent retrieval.

use super::constants::CAPABILITY_EMBEDDING_MODEL_ID;
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, EmbeddingIndexSummary,
};
use super::util::stable_hash;
use crate::database::models::{CapabilityEmbeddingRecord, CapabilityRecord};
use crate::database::Repository;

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

pub(super) fn capability_semantic_text(capability: &CapabilityRecord) -> String {
    format!(
        "{}\n{}",
        capability.name.trim(),
        capability.description.trim()
    )
}

pub(super) fn normalize_vector(vector: Vec<f32>) -> Vec<f32> {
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

/// Computes a dot product, rejecting mismatched-length vectors instead of
/// silently zipping to the shorter length. A silent truncation would still
/// produce a plausible-looking score, masking cases where the embedding
/// model (and therefore its output dimension) changed underneath stale
/// persisted vectors.
pub(crate) fn dot_product(left: &[f32], right: &[f32]) -> CapabilityDiscoveryResult<f64> {
    if left.len() != right.len() {
        return Err(CapabilityDiscoveryError::EmbeddingDimensionMismatch {
            expected: left.len(),
            actual: right.len(),
        });
    }

    Ok(left
        .iter()
        .zip(right.iter())
        .map(|(left, right)| f64::from(*left) * f64::from(*right))
        .sum())
}

/// Drops any loaded embedding whose stored vector length does not match
/// `expected_dimension` (the dimension of the vector it will be compared
/// against). Persisted embeddings are keyed by `embedding_model` and
/// `model_version` strings, which is not a hard structural guarantee that
/// their vectors share the query's dimension — e.g. after an embedding
/// provider change that reuses the same model identifier. Filtering here,
/// before any `dot_product` call, keeps a handful of stale/corrupt rows
/// from being silently scored instead of surfacing (or crashing on) the
/// mismatch.
pub(crate) fn drop_embeddings_with_mismatched_dimension(
    embeddings: Vec<CapabilityEmbeddingRecord>,
    expected_dimension: usize,
) -> Vec<CapabilityEmbeddingRecord> {
    embeddings
        .into_iter()
        .filter(|embedding| embedding.embedding.len() == expected_dimension)
        .collect()
}
