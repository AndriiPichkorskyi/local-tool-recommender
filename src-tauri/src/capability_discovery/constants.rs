use std::time::Duration;

use crate::local_ai::{RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID, RECOMMENDED_LOCAL_INTENT_MODEL_ID};

pub const DISCOVERED_CAPABILITY_ORIGIN: &str = "discovered";
pub const SEEDED_CAPABILITY_ORIGIN: &str = "seeded";
pub const LOCAL_AI_DOCUMENTATION_INFERENCE_METHOD: &str = "local_ai_documentation";
pub const SEMANTIC_INTENT_METHOD: &str = "semantic";
pub const SEMANTIC_SHORTLIST_RESOLVER_METHOD: &str = "semanticShortlistResolver";
pub const CAPABILITY_EXTRACTION_MODEL_ID: &str = RECOMMENDED_LOCAL_INTENT_MODEL_ID;
pub const CAPABILITY_EMBEDDING_MODEL_ID: &str = RECOMMENDED_LOCAL_EMBEDDING_MODEL_ID;

pub(super) const EXTRACTION_PROMPT_SOURCE_ID: &str = "source";
pub(crate) const MAX_SOURCE_CHARS: usize = 900;
pub(crate) const MAX_METADATA_CHARS: usize = 300;
pub(super) const MAX_PROPOSALS_PER_SOURCE: usize = 1;
pub(super) const MAX_DOCUMENT_FILES_PER_SOURCE: usize = 8;
pub(super) const MAX_DOCUMENTATION_DEPTH: usize = 4;
pub(super) const MAX_DOCUMENT_BYTES: usize = 128 * 1024;
pub(super) const DEFAULT_ANALYSIS_SOURCE_LIMIT: usize = 8;
pub(super) const EXTRACTION_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const SHORTLIST_RESOLVER_TIMEOUT: Duration = Duration::from_secs(12);
pub(super) const EXTRACTION_NUM_PREDICT: u64 = 256;
pub(super) const SHORTLIST_RESOLVER_NUM_PREDICT: u64 = 96;
pub(super) const SEMANTIC_TOP_K: usize = 5;
pub(super) const SEMANTIC_MIN_SCORE: f64 = 0.46;
pub(super) const SEMANTIC_FAST_PATH_SCORE: f64 = 0.68;
pub(super) const SEMANTIC_CLEAR_MARGIN: f64 = 0.08;
pub(super) const CANONICAL_TOKEN_REUSE_SCORE: f64 = 0.72;
pub(super) const CANONICAL_SEMANTIC_REUSE_SCORE: f64 = 0.82;
pub(super) const LOCAL_AI_DOCUMENTATION_CONFIDENCE: f64 = 0.72;
