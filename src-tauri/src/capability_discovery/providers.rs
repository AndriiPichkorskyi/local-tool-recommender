// File overview: Adapts the local Ollama provider to extraction, embedding, and shortlist resolver traits.

use super::constants::{
    CAPABILITY_EMBEDDING_MODEL_ID, CAPABILITY_EXTRACTION_MODEL_ID, EXTRACTION_NUM_PREDICT,
    EXTRACTION_PROMPT_SOURCE_ID, EXTRACTION_TIMEOUT, SHORTLIST_RESOLVER_NUM_PREDICT,
    SHORTLIST_RESOLVER_TIMEOUT,
};
use super::error::{CapabilityDiscoveryError, CapabilityDiscoveryResult};
use super::prompts::{
    build_extraction_json_schema, build_extraction_prompt, build_shortlist_resolver_json_schema,
    build_shortlist_resolver_prompt, parse_extraction_response, parse_shortlist_resolver_response,
};
use super::types::{
    CapabilityEmbeddingBatch, CapabilityEmbeddingProvider, CapabilityEmbeddingRequest,
    CapabilityExtractionProvider, CapabilityExtractionRequest, CapabilityExtractionResponse,
    SemanticShortlistResolverProvider, SemanticShortlistResolverRequest,
    SemanticShortlistResolverResponse,
};
use crate::local_ai::OllamaProvider;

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
            proposal.source_id = request.document_chunk.id.clone();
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
