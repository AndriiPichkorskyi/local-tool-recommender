// File overview: Canonicalizes Local AI capability proposals into seeded or backend-owned discovered capabilities.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::constants::{
    CANONICAL_SEMANTIC_REUSE_SCORE, CANONICAL_TOKEN_REUSE_SCORE, CAPABILITY_EMBEDDING_MODEL_ID,
    DISCOVERED_CAPABILITY_ORIGIN,
};
use super::embeddings::{
    capability_semantic_text, drop_embeddings_with_mismatched_dimension,
    ensure_capability_embeddings,
};
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::types::{CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, CapabilityProposal};
use super::util::{
    jaccard, looks_like_image_text_extraction, normalize_text, proposal_semantic_text, slugify,
    stable_hash, token_set,
};
use crate::database::models::CapabilityRecord;
use crate::database::Repository;
use crate::local_ai::LocalModelProviderError;
use crate::vector_math::{dot_product, normalize_vector};

pub(super) struct CanonicalCapabilityResolution {
    pub(super) capability: CapabilityRecord,
    pub(super) created: bool,
}

pub(super) fn canonicalize_capability_proposal<M>(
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

    if let Err(error) = ensure_capability_embeddings(repository, capabilities, embedder) {
        if capability_discovery_error_is_cancelled(&error) {
            return Err(error);
        }

        return Ok(None);
    }

    let proposal_text = proposal_semantic_text(proposal);
    let proposal_embedding = match embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: vec![proposal_text],
    }) {
        Ok(batch) => batch.embeddings.first().cloned(),
        Err(error) if capability_discovery_error_is_cancelled(&error) => return Err(error),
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
    let existing_embeddings =
        drop_embeddings_with_mismatched_dimension(existing_embeddings, proposal_embedding.len());
    let capabilities_by_id = capabilities
        .iter()
        .map(|capability| (capability.id.as_str(), capability))
        .collect::<BTreeMap<_, _>>();

    let best_match = existing_embeddings
        .into_iter()
        .filter_map(|embedding| {
            let capability = capabilities_by_id.get(embedding.capability_id.as_str())?;
            let score = dot_product(&proposal_embedding, &embedding.embedding).ok()?;
            Some((score, (*capability).clone()))
        })
        .max_by(|left, right| left.0.partial_cmp(&right.0).unwrap_or(Ordering::Equal));

    Ok(best_match.and_then(|(score, capability)| {
        (score >= CANONICAL_SEMANTIC_REUSE_SCORE).then_some(capability)
    }))
}

fn capability_discovery_error_is_cancelled(error: &CapabilityDiscoveryError) -> bool {
    matches!(
        error,
        CapabilityDiscoveryError::Provider(LocalModelProviderError::Cancelled { .. })
    )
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
