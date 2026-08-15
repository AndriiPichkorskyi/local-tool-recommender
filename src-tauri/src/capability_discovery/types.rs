// File overview: Defines shared data structures and provider traits for capability discovery.

use std::sync::Arc;

use serde::Serialize;

use crate::database::models::{
    DetectedApplicationRecord, DocumentChunkRecord, DocumentationSourceRecord,
};
use crate::keyword_intent_engine::IntentClassification;
use crate::local_ai::LocalAiCancellationCheck;
use crate::local_ai::LocalModelGenerationMetrics;
use crate::query_normalization::NormalizedQuery;

use super::error::CapabilityDiscoveryResult;

pub struct CapabilityExtractionRequest {
    pub detected_application: DetectedApplicationRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub document_chunk: DocumentChunkRecord,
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

/// Why semantic retrieval did not accept a capability match. Lets the
/// pipeline (and, through it, the UI) distinguish "nothing scored high
/// enough" from "something scored high enough but was rejected" instead of
/// collapsing both into a single opaque Unknown state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SemanticRejectionReason {
    /// The best candidate (after any quality filtering) still scored below
    /// the acceptance threshold for this query.
    BelowMinScore,
    /// A candidate scored high enough to be considered, but was discarded:
    /// either by the capability-data-quality filter for short queries, or
    /// by the local-AI shortlist resolver explicitly declining every
    /// candidate.
    GateRejected,
}

impl SemanticRejectionReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::BelowMinScore => "below_min_score",
            Self::GateRejected => "gate_rejected",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SemanticIntentClassificationOutcome {
    pub intent: IntentClassification,
    pub semantic_unavailable: bool,
    pub rejection_reason: Option<SemanticRejectionReason>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityAnalysisSummary {
    pub sources_considered: usize,
    pub sources_analyzed: usize,
    pub sources_skipped: usize,
    pub sources_failed: usize,
    pub sources_without_readable_text: usize,
    pub document_chunks_indexed: usize,
    pub document_chunks_reused: usize,
    pub document_chunks_removed: usize,
    pub document_chunks_analyzed: usize,
    pub document_chunks_embedded: usize,
    pub document_chunk_embeddings_reused: usize,
    pub cancelled: bool,
    pub analysis_batches: usize,
    pub max_batch_sources: usize,
    pub proposals: usize,
    pub evidence_records: usize,
    pub capabilities_created: usize,
    pub capabilities_reused: usize,
    pub embeddings_written: usize,
    pub extraction_model: String,
    pub embedding_model: String,
    pub errors: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct CapabilityAnalysisControl {
    should_cancel: LocalAiCancellationCheck,
    on_progress: Arc<dyn Fn(&CapabilityAnalysisSummary) + Send + Sync>,
}

impl CapabilityAnalysisControl {
    pub(crate) fn new(
        should_cancel: LocalAiCancellationCheck,
        on_progress: Arc<dyn Fn(&CapabilityAnalysisSummary) + Send + Sync>,
    ) -> Self {
        Self {
            should_cancel,
            on_progress,
        }
    }

    pub(crate) fn should_cancel(&self) -> bool {
        (self.should_cancel)()
    }

    pub(crate) fn cancellation_check(&self) -> LocalAiCancellationCheck {
        Arc::clone(&self.should_cancel)
    }

    pub(crate) fn report_progress(&self, summary: &CapabilityAnalysisSummary) {
        (self.on_progress)(summary);
    }
}

impl Default for CapabilityAnalysisControl {
    fn default() -> Self {
        Self {
            should_cancel: Arc::new(|| false),
            on_progress: Arc::new(|_| {}),
        }
    }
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
