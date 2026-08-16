// File overview: Defines persisted SQLite domain records used across the backend.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityRecord {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityDetailRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub origin: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A capability sourced from an OS-declared Automator action (see
/// `docs/os-derived-capability-catalog.md` §5). `name`/`description` are the
/// canonical English strings; `source_application` and `category` are the
/// raw `AMApplication`/`AMCategory` values.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomatorCapabilityRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source_application: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CapabilityIoDirection {
    Accepts,
    Provides,
}

impl CapabilityIoDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepts => "accepts",
            Self::Provides => "provides",
        }
    }
}

/// One `AMAccepts`/`AMProvides` typed edge for a capability -- the UTI type
/// a capability consumes or produces.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityIoRecord {
    pub capability_id: String,
    pub direction: CapabilityIoDirection,
    pub uti_type: String,
}

/// A capability's name/description translated into one additional locale
/// beyond the canonical English `capabilities.name`/`description`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityLocalizationRecord {
    pub capability_id: String,
    pub locale: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationRecord {
    pub id: String,
    pub identifier: Option<String>,
    pub name: String,
    pub platform: String,
    pub is_system: bool,
    pub is_free: bool,
    pub is_local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedApplicationRecord {
    pub id: String,
    pub application_id: Option<String>,
    pub identifier: Option<String>,
    pub match_method: String,
    pub name: String,
    pub path: String,
    pub version: Option<String>,
    pub platform: String,
    pub detected_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedDetectedApplicationRecord {
    pub detected_application: DetectedApplicationRecord,
    pub catalog_application: Option<ApplicationRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationCapabilityRecord {
    pub application_id: String,
    pub capability_id: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityExampleRecord {
    pub id: String,
    pub capability_id: String,
    pub text: String,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationInstructionRecord {
    pub id: String,
    pub application_id: String,
    pub capability_id: String,
    pub language: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationMetadataRecord {
    pub id: String,
    pub detected_application_id: String,
    pub source_type: String,
    pub metadata_key: String,
    pub metadata_value: String,
    pub collected_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentationSourceRecord {
    pub id: String,
    pub detected_application_id: String,
    pub source_type: String,
    pub source_reference: String,
    pub title: Option<String>,
    pub collected_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentChunkRecord {
    pub id: String,
    pub documentation_source_id: String,
    pub detected_application_id: String,
    pub chunk_index: i64,
    pub text: String,
    pub text_hash: String,
    pub parser_version: String,
    pub chunker_version: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentChunkEmbeddingRecord {
    pub document_chunk_id: String,
    pub embedding_model: String,
    pub model_version: String,
    pub embedding: Vec<f32>,
    pub source_text_hash: String,
    pub updated_at: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentChunkEmbeddingJoinRecord {
    pub chunk: DocumentChunkRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub detected_application: DetectedApplicationRecord,
    pub embedding: DocumentChunkEmbeddingRecord,
}

/// A `document_chunks_fts` hit joined back to its chunk, source, and
/// detected application. `bm25_score` is the raw SQLite bm25() value: more
/// negative is a better match. `snippet` is FTS5's `snippet()` output around
/// the actual matched passage (not the start of `chunk.text`), so a hit deep
/// in a long chunk shows the matching text instead of unrelated boilerplate.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentChunkFtsMatchRecord {
    pub chunk: DocumentChunkRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub detected_application: DetectedApplicationRecord,
    pub bm25_score: f64,
    pub snippet: String,
}

/// An `application_metadata_fts` hit joined back to its metadata row and
/// detected application. Same bm25 sign convention and `snippet()` sourcing
/// as `DocumentChunkFtsMatchRecord`.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationMetadataFtsMatchRecord {
    pub metadata: ApplicationMetadataRecord,
    pub detected_application: DetectedApplicationRecord,
    pub bm25_score: f64,
    pub snippet: String,
}

/// A `capabilities_fts` hit aggregated back to one row per capability (see
/// `Repository::search_capabilities_fts`). `name`/`description` are always
/// the canonical `capabilities` row, not whichever localization or keyword
/// text actually matched -- the match may have come from a
/// `capability_localizations` or `capability_examples` row, but a capability
/// should still rank once, under its canonical identity, in the lexical
/// capability channel.
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityFtsMatchRecord {
    pub capability_id: String,
    pub name: String,
    pub description: String,
    pub bm25_score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityEvidenceRecord {
    pub id: String,
    pub detected_application_id: String,
    pub capability_id: String,
    pub source_type: String,
    pub source_reference: String,
    pub evidence_text: String,
    pub confidence: f64,
    pub inference_method: String,
    pub collected_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityEmbeddingRecord {
    pub capability_id: String,
    pub embedding_model: String,
    pub model_version: String,
    pub embedding: Vec<f32>,
    pub source_text_hash: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentationAnalysisRecord {
    pub documentation_source_id: String,
    pub detected_application_id: String,
    pub source_content_hash: String,
    pub extraction_model: String,
    pub embedding_model: String,
    pub status: String,
    pub error: Option<String>,
    pub analyzed_at: String,
    pub proposal_count: i64,
    pub evidence_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateEvidenceJoinRecord {
    pub detected_application: DetectedApplicationRecord,
    pub catalog_application: Option<ApplicationRecord>,
    pub evidence: CapabilityEvidenceRecord,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStateRecord {
    pub platform: String,
    pub last_successful_scan_at: String,
    pub scanner_version: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestRecommendationRecord {
    pub application: ApplicationRecord,
    pub capability_id: String,
    pub confidence: f64,
    pub instruction_content: Option<String>,
}
