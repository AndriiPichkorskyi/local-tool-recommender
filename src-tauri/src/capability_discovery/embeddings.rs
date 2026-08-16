// File overview: Creates and reuses capability embeddings for semantic intent retrieval.

use std::collections::BTreeMap;

use super::constants::CAPABILITY_EMBEDDING_MODEL_ID;
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{
    CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, EmbeddingIndexSummary,
};
use super::util::stable_hash;
use crate::database::models::{
    CapabilityEmbeddingRecord, CapabilityExampleRecord, CapabilityLocalizationRecord,
    CapabilityRecord,
};
use crate::database::Repository;
use crate::vector_math::normalize_vector;

pub fn ensure_capability_embeddings<M>(
    repository: &Repository,
    capabilities: &[CapabilityRecord],
    embedder: &M,
) -> CapabilityDiscoveryResult<EmbeddingIndexSummary>
where
    M: CapabilityEmbeddingProvider,
{
    let localizations_by_capability = group_localizations_by_capability(repository)?;
    let examples_by_capability = group_examples_by_capability(repository)?;
    let mut pending = Vec::new();
    let mut cached_embeddings = 0;

    for capability in capabilities {
        let semantic_text = capability_embedding_text(
            capability,
            localizations_by_capability
                .get(capability.id.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default(),
            examples_by_capability
                .get(capability.id.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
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

/// The text actually embedded for a capability: the canonical English
/// name/description (`capability_semantic_text`) plus every
/// `capability_localizations` name/description and every
/// `capability_examples` keyword on record for it. Per
/// `docs/os-derived-capability-catalog.md` §5.3, this is what lets a query
/// in a locale the OS does not ship still match via the vector channel --
/// the embedding is not limited to whichever single locale the OS happened
/// to report at collection time (see `automator_catalog::additional_locale_to_collect`),
/// so a capability with e.g. only a Ukrainian localization on this machine
/// still has that Ukrainian text folded into the one embedding compared
/// against every query, regardless of the query's language.
fn capability_embedding_text(
    capability: &CapabilityRecord,
    localizations: &[CapabilityLocalizationRecord],
    examples: &[CapabilityExampleRecord],
) -> String {
    let mut text = capability_semantic_text(capability);

    for localization in localizations {
        text.push('\n');
        text.push_str(localization.name.trim());
        text.push('\n');
        text.push_str(localization.description.trim());
    }

    for example in examples {
        text.push('\n');
        text.push_str(example.text.trim());
    }

    text
}

fn group_localizations_by_capability(
    repository: &Repository,
) -> CapabilityDiscoveryResult<BTreeMap<String, Vec<CapabilityLocalizationRecord>>> {
    let mut grouped = BTreeMap::<String, Vec<CapabilityLocalizationRecord>>::new();

    for localization in repository.list_all_capability_localizations()? {
        grouped
            .entry(localization.capability_id.clone())
            .or_default()
            .push(localization);
    }

    Ok(grouped)
}

fn group_examples_by_capability(
    repository: &Repository,
) -> CapabilityDiscoveryResult<BTreeMap<String, Vec<CapabilityExampleRecord>>> {
    let mut grouped = BTreeMap::<String, Vec<CapabilityExampleRecord>>::new();

    for example in repository.list_capability_examples()? {
        grouped
            .entry(example.capability_id.clone())
            .or_default()
            .push(example);
    }

    Ok(grouped)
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
