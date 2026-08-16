// File overview: Collects the capability discovery submodules and exposes their public API.

mod analysis;
mod canonicalization;
mod constants;
mod document_text;
mod embeddings;
mod error;
mod prompts;
mod providers;
mod semantic_retrieval;
mod types;
mod util;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use analysis::{
    analyze_dynamic_capabilities_for_detected_applications,
    analyze_dynamic_capabilities_for_platform,
};
pub(crate) use analysis::{
    analyze_dynamic_capabilities_for_detected_applications_with_control,
    analyze_dynamic_capabilities_for_platform_with_control,
};
pub(crate) use constants::CAPABILITY_EXTRACTION_MODEL_ID;
pub(crate) use constants::SEMANTIC_MIN_SCORE;
pub use constants::{
    CAPABILITY_EMBEDDING_MODEL_ID, DISCOVERED_CAPABILITY_ORIGIN, SEEDED_CAPABILITY_ORIGIN,
};
#[cfg(test)]
pub(crate) use constants::{
    LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD, MAX_METADATA_CHARS, SEMANTIC_INTENT_METHOD,
    SEMANTIC_SHORTLIST_RESOLVER_METHOD,
};
#[cfg(test)]
pub(crate) use embeddings::drop_embeddings_with_mismatched_dimension;
#[cfg(test)]
pub(crate) use embeddings::ensure_capability_embeddings;
pub use error::CapabilityDiscoveryError;
pub(crate) use error::CapabilityDiscoveryResult;
pub(crate) use semantic_retrieval::classify_intent_with_semantic_retrieval_outcome;
pub(crate) use semantic_retrieval::semantic_retrieve;
#[cfg(test)]
pub(crate) use semantic_retrieval::{
    classify_intent_with_semantic_retrieval, classify_intent_with_semantic_retrieval_trace,
    semantic_intent_thresholds,
};
pub(crate) use types::CapabilityAnalysisControl;
pub(crate) use types::SemanticRejectionReason;
pub use types::{
    CapabilityAnalysisSummary, CapabilityEmbeddingProvider, CapabilityExtractionProvider,
    SemanticShortlistResolverProvider,
};
pub(crate) use types::{
    CapabilityEmbeddingBatch, CapabilityEmbeddingRequest, SemanticCapabilityMatch,
};
#[cfg(test)]
pub(crate) use types::{
    CapabilityExtractionRequest, CapabilityExtractionResponse, CapabilityProposal,
    SemanticIntentThresholds, SemanticShortlistResolverRequest, SemanticShortlistResolverResponse,
    TracedSemanticIntentClassification,
};

#[cfg(test)]
use canonicalization::canonicalize_capability_proposal;
#[cfg(test)]
pub(crate) use document_text::bounded_metadata_summary;
#[cfg(test)]
use prompts::{parse_extraction_response, parse_shortlist_resolver_response};
#[cfg(test)]
use util::stable_hash;
