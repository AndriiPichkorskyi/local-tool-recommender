// File overview: Builds the local Document Knowledge Index by resolving, parsing, chunking, and embedding documentation sources.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::capability_discovery::{
    CapabilityDiscoveryError, CapabilityDiscoveryResult, CapabilityEmbeddingBatch,
    CapabilityEmbeddingProvider, CapabilityEmbeddingRequest, CAPABILITY_EMBEDDING_MODEL_ID,
};
use crate::database::models::{
    ApplicationMetadataRecord, DetectedApplicationRecord, DocumentChunkEmbeddingRecord,
    DocumentChunkRecord, DocumentationSourceRecord, PersistedDetectedApplicationRecord,
};
use crate::database::Repository;
use crate::query_normalization::NormalizedQuery;
use crate::vector_math::{dot_product, normalize_vector};

pub(crate) const DOCUMENT_PARSER_VERSION: &str = "document-parser-v1";
pub(crate) const DOCUMENT_CHUNKER_VERSION: &str = "document-chunker-v1";
pub(crate) const DOCUMENT_ANALYSIS_INPUT_VERSION: &str = "document-analysis-input-v3";

/// Synthetic parser/chunker version tag applied to the `DocumentChunkRecord`
/// wrapper built around an `application_metadata` row (see
/// `synthetic_metadata_chunk`), so lexical metadata hits can flow through the
/// same `DocumentChunkMatch` shape as real document chunks.
const METADATA_SYNTHETIC_CHUNK_VERSION: &str = "application-metadata-v1";

const CHUNK_TARGET_CHARS: usize = 1_800;
const CHUNK_OVERLAP_CHARS: usize = 160;
const MIN_MEANINGFUL_TEXT_CHARS: usize = 40;
const MAX_DOCUMENTATION_DEPTH: usize = 8;
const MAX_DOCUMENT_FILES_PER_SOURCE: usize = 96;
const MAX_DOCUMENT_BYTES: usize = 192 * 1024;
const MAX_TOTAL_DOCUMENT_TEXT_CHARS: usize = 160_000;
const RETRIEVAL_SNIPPET_CHARS: usize = 260;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ParsedDocument {
    pub normalized_text: String,
    pub resolved_references: Vec<String>,
    pub parser_version: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DocumentIndexSummary {
    pub chunks_total: usize,
    pub chunks_reused: usize,
    pub chunks_written: usize,
    pub chunks_removed: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DocumentIndexResult {
    pub chunks: Vec<DocumentChunkRecord>,
    pub summary: DocumentIndexSummary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DocumentEmbeddingSummary {
    pub chunks_total: usize,
    pub cached_embeddings: usize,
    pub embeddings_written: usize,
    pub embedding_model: String,
    pub model_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DocumentChunkMatch {
    pub detected_application: DetectedApplicationRecord,
    pub documentation_source: DocumentationSourceRecord,
    pub chunk: DocumentChunkRecord,
    pub snippet: String,
    pub score: f64,
}

pub(crate) fn parse_document_source(
    source: &DocumentationSourceRecord,
    application: Option<&DetectedApplicationRecord>,
) -> ParsedDocument {
    let Some(resolved_path) = resolve_document_source_path(source, application) else {
        return empty_parsed_document();
    };

    let (text, resolved_references) = if resolved_path.is_file() {
        read_supported_document_file(&resolved_path)
            .map(|text| (text, vec![resolved_path.to_string_lossy().to_string()]))
            .unwrap_or_default()
    } else if resolved_path.is_dir() {
        read_supported_documents_in_directory(&resolved_path)
    } else {
        (String::new(), Vec::new())
    };
    let normalized_text = normalize_extracted_text(&text);
    let normalized_text = if normalized_text.chars().count() >= MIN_MEANINGFUL_TEXT_CHARS {
        normalized_text
    } else {
        String::new()
    };

    ParsedDocument {
        normalized_text,
        resolved_references,
        parser_version: DOCUMENT_PARSER_VERSION.to_string(),
    }
}

pub(crate) fn ensure_document_index_for_source(
    repository: &Repository,
    source: &DocumentationSourceRecord,
    application: Option<&DetectedApplicationRecord>,
) -> CapabilityDiscoveryResult<DocumentIndexResult> {
    let parsed = parse_document_source(source, application);
    let created_at = repository.current_timestamp()?;
    let chunks = chunk_document_text(source, &parsed.normalized_text, &created_at);
    let existing = repository
        .list_document_chunks_for_source(&source.id)?
        .into_iter()
        .map(|chunk| (chunk.id.clone(), chunk))
        .collect::<BTreeMap<_, _>>();
    let mut summary = DocumentIndexSummary {
        chunks_total: chunks.len(),
        ..DocumentIndexSummary::default()
    };

    for chunk in &chunks {
        if existing
            .get(&chunk.id)
            .is_some_and(|existing| existing.text_hash == chunk.text_hash)
        {
            summary.chunks_reused += 1;
        } else {
            summary.chunks_written += 1;
        }

        repository.upsert_document_chunk(chunk)?;
    }

    let retained_ids = chunks
        .iter()
        .map(|chunk| chunk.id.clone())
        .collect::<Vec<_>>();
    summary.chunks_removed =
        repository.delete_document_chunks_for_source_except(&source.id, &retained_ids)?;

    Ok(DocumentIndexResult { chunks, summary })
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DocumentIndexRunSummary {
    pub sources_indexed: usize,
    pub chunks_total: usize,
    pub chunks_written: usize,
    pub chunks_reused: usize,
    pub chunks_removed: usize,
}

impl DocumentIndexRunSummary {
    fn add(&mut self, result: &DocumentIndexResult) {
        self.sources_indexed += 1;
        self.chunks_total += result.summary.chunks_total;
        self.chunks_written += result.summary.chunks_written;
        self.chunks_reused += result.summary.chunks_reused;
        self.chunks_removed += result.summary.chunks_removed;
    }
}

/// Chunks and FTS-indexes every documentation source belonging to the given
/// applications. This is the deterministic, LLM-free half of the two-tier
/// ingest pipeline (see `docs/week5-retrieval-rework-plan.md` §2 "Tier 1"):
/// it must run as part of the device-analysis scan step, independent of and
/// ahead of LLM enrichment, so the lexical and vector document channels have
/// content to search even while enrichment is still running or disabled.
pub(crate) fn ensure_document_index_for_applications(
    repository: &Repository,
    applications: &[PersistedDetectedApplicationRecord],
) -> CapabilityDiscoveryResult<DocumentIndexRunSummary> {
    let mut summary = DocumentIndexRunSummary::default();

    for application in applications {
        let sources =
            repository.list_documentation_sources(&application.detected_application.id)?;

        for source in sources {
            let result = ensure_document_index_for_source(
                repository,
                &source,
                Some(&application.detected_application),
            )?;
            summary.add(&result);
        }
    }

    Ok(summary)
}

/// One-time backfill for documentation sources that were persisted before
/// chunking was moved out of LLM analysis and into the device-analysis scan
/// step. `run_device_analysis_pipeline` only indexes sources belonging to
/// applications the reconciliation plan marks `changed`, so a source
/// collected while the old coupled pipeline never got that far (or one that
/// predates this change entirely) would otherwise stay unindexed forever,
/// since nothing about its already-scanned application ever changes again.
/// Scoped to sources with zero `document_chunks` rows, so this is a cheap
/// no-op once every source has been indexed at least once.
pub(crate) fn backfill_missing_document_index(
    repository: &Repository,
) -> CapabilityDiscoveryResult<DocumentIndexRunSummary> {
    let applications = repository.list_persisted_detected_applications()?;
    let indexed_source_ids = repository.list_documentation_source_ids_with_document_chunks()?;
    let mut summary = DocumentIndexRunSummary::default();

    for application in applications {
        let sources =
            repository.list_documentation_sources(&application.detected_application.id)?;

        for source in sources {
            if indexed_source_ids.contains(&source.id) {
                continue;
            }

            let result = ensure_document_index_for_source(
                repository,
                &source,
                Some(&application.detected_application),
            )?;
            summary.add(&result);
        }
    }

    Ok(summary)
}

pub(crate) fn ensure_document_chunk_embeddings<M>(
    repository: &Repository,
    chunks: &[DocumentChunkRecord],
    embedder: &M,
) -> CapabilityDiscoveryResult<DocumentEmbeddingSummary>
where
    M: CapabilityEmbeddingProvider,
{
    let mut pending = Vec::new();
    let mut cached_embeddings = 0;

    for chunk in chunks {
        let cached = repository.get_document_chunk_embedding(
            &chunk.id,
            CAPABILITY_EMBEDDING_MODEL_ID,
            CAPABILITY_EMBEDDING_MODEL_ID,
        )?;

        if cached
            .as_ref()
            .is_some_and(|record| record.source_text_hash == chunk.text_hash)
        {
            cached_embeddings += 1;
            continue;
        }

        pending.push(chunk.clone());
    }

    if pending.is_empty() {
        return Ok(DocumentEmbeddingSummary {
            chunks_total: chunks.len(),
            cached_embeddings,
            embeddings_written: 0,
            embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        });
    }

    let batch = embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: pending.iter().map(|chunk| chunk.text.clone()).collect(),
    })?;

    if batch.embeddings.len() != pending.len() {
        return Err(CapabilityDiscoveryError::InvalidProviderResponse {
            message: format!(
                "embedding provider returned {} document vectors for {} chunks",
                batch.embeddings.len(),
                pending.len()
            ),
        });
    }

    persist_document_chunk_embeddings(repository, pending, batch, cached_embeddings)
}

#[allow(dead_code)]
pub(crate) fn retrieve_document_chunks<M>(
    repository: &Repository,
    query_text: &str,
    detected_application_id: Option<&str>,
    limit: usize,
    embedder: &M,
) -> CapabilityDiscoveryResult<Vec<DocumentChunkMatch>>
where
    M: CapabilityEmbeddingProvider,
{
    if limit == 0 || query_text.trim().is_empty() {
        return Ok(Vec::new());
    }

    let query_embedding = embedder.embed_texts(CapabilityEmbeddingRequest {
        model_id: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        texts: vec![query_text.to_string()],
    })?;
    let query_vector = query_embedding.embeddings.first().cloned().ok_or_else(|| {
        CapabilityDiscoveryError::InvalidProviderResponse {
            message: "embedding provider returned no document query vector".to_string(),
        }
    })?;

    retrieve_document_chunks_with_embedding(
        repository,
        normalize_vector(query_vector).as_slice(),
        detected_application_id,
        limit,
    )
}

#[allow(dead_code)]
pub(crate) fn retrieve_document_chunks_with_embedding(
    repository: &Repository,
    query_vector: &[f32],
    detected_application_id: Option<&str>,
    limit: usize,
) -> CapabilityDiscoveryResult<Vec<DocumentChunkMatch>> {
    if limit == 0 || query_vector.is_empty() {
        return Ok(Vec::new());
    }

    let embeddings = repository.list_document_chunk_embeddings_for_model(
        CAPABILITY_EMBEDDING_MODEL_ID,
        CAPABILITY_EMBEDDING_MODEL_ID,
        detected_application_id,
    )?;
    let mut matches = embeddings
        .into_iter()
        .filter(|record| record.embedding.source_text_hash == record.chunk.text_hash)
        // A stored chunk embedding whose dimension no longer matches the
        // query vector (e.g. after an embedding provider/model change) is
        // dropped rather than silently truncated by `dot_product`.
        .filter(|record| record.embedding.embedding.len() == query_vector.len())
        .filter_map(|record| {
            let score = dot_product(query_vector, &record.embedding.embedding).ok()?;

            Some(DocumentChunkMatch {
                snippet: limit_chars(&record.chunk.text, RETRIEVAL_SNIPPET_CHARS),
                detected_application: record.detected_application,
                documentation_source: record.documentation_source,
                chunk: record.chunk,
                score,
            })
        })
        .collect::<Vec<_>>();

    matches.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.detected_application
                    .name
                    .cmp(&right.detected_application.name)
            })
            .then_with(|| {
                left.documentation_source
                    .id
                    .cmp(&right.documentation_source.id)
            })
            .then_with(|| left.chunk.chunk_index.cmp(&right.chunk.chunk_index))
    });
    matches.truncate(limit);

    Ok(matches)
}

/// Lexical (BM25, FTS5) retrieval over document chunk text and application
/// metadata values, combined into one ranked list. Has no model dependency,
/// so unlike `retrieve_document_chunks`/`retrieve_document_chunks_with_embedding`
/// it keeps working when the embedding provider is unavailable.
///
/// Per AGENTS.md §26.1, this deliberately does not filter tokens against a
/// stopword list: BM25's IDF term already down-weights frequent tokens, which
/// is the data-driven equivalent of a stopword list without hardcoding one.
pub(crate) fn retrieve_document_chunks_lexical(
    repository: &Repository,
    query: &NormalizedQuery,
    detected_application_id: Option<&str>,
    limit: usize,
) -> CapabilityDiscoveryResult<Vec<DocumentChunkMatch>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let Some(fts_match_query) = fts5_prefix_match_query(&query.tokens) else {
        return Ok(Vec::new());
    };

    let chunk_hits =
        repository.search_document_chunks_fts(&fts_match_query, detected_application_id, limit)?;
    let metadata_hits = repository.search_application_metadata_fts(
        &fts_match_query,
        detected_application_id,
        limit,
    )?;

    let mut matches = Vec::with_capacity(chunk_hits.len() + metadata_hits.len());

    matches.extend(chunk_hits.into_iter().map(|hit| DocumentChunkMatch {
        snippet: hit.snippet,
        detected_application: hit.detected_application,
        documentation_source: hit.documentation_source,
        chunk: hit.chunk,
        score: normalize_bm25_score(hit.bm25_score),
    }));

    matches.extend(metadata_hits.into_iter().map(|hit| {
        let (documentation_source, chunk) = synthetic_metadata_chunk(&hit.metadata);

        DocumentChunkMatch {
            snippet: hit.snippet,
            detected_application: hit.detected_application,
            documentation_source,
            chunk,
            score: normalize_bm25_score(hit.bm25_score),
        }
    }));

    matches.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.detected_application
                    .name
                    .cmp(&right.detected_application.name)
            })
            .then_with(|| {
                left.documentation_source
                    .id
                    .cmp(&right.documentation_source.id)
            })
            .then_with(|| left.chunk.chunk_index.cmp(&right.chunk.chunk_index))
    });
    matches.truncate(limit);

    Ok(matches)
}

/// Builds an FTS5 MATCH expression from already-normalized query tokens:
/// each token is quoted (neutralizing FTS5 operator syntax like `AND`/`NOT`/
/// column filters the user might type by accident) and suffixed with `*` for
/// prefix matching, then the terms are joined with `OR` so multi-word queries
/// stay tolerant of partial matches instead of requiring every token to hit.
pub(crate) fn fts5_prefix_match_query(tokens: &[String]) -> Option<String> {
    let terms = tokens
        .iter()
        .map(|token| token.trim())
        .filter(|token| !token.is_empty())
        .map(|token| format!("\"{}\"*", token.replace('"', "\"\"")))
        .collect::<Vec<_>>();

    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// SQLite's `bm25()` returns a more-negative-is-better score. Everything
/// downstream of retrieval (RRF fusion, `DocumentChunkMatch` sort order)
/// expects higher-is-better, so the sign is normalized here at the function
/// boundary rather than leaking SQLite's convention further into the app.
pub(crate) fn normalize_bm25_score(bm25_score: f64) -> f64 {
    -bm25_score
}

/// Wraps an `application_metadata` hit in the same `(DocumentationSourceRecord,
/// DocumentChunkRecord)` shape a real document chunk has, so metadata search
/// hits (e.g. `NSMicrophoneUsageDescription`) can flow through
/// `DocumentChunkMatch` and hybrid retrieval without a second match type.
fn synthetic_metadata_chunk(
    metadata: &ApplicationMetadataRecord,
) -> (DocumentationSourceRecord, DocumentChunkRecord) {
    let documentation_source = DocumentationSourceRecord {
        id: format!(
            "application-metadata-source:{}",
            metadata.detected_application_id
        ),
        detected_application_id: metadata.detected_application_id.clone(),
        source_type: "application_metadata".to_string(),
        source_reference: metadata.metadata_key.clone(),
        title: None,
        collected_at: metadata.collected_at.clone(),
    };
    let chunk = DocumentChunkRecord {
        id: format!("application-metadata-chunk:{}", metadata.id),
        documentation_source_id: documentation_source.id.clone(),
        detected_application_id: metadata.detected_application_id.clone(),
        chunk_index: 0,
        text: metadata.metadata_value.clone(),
        text_hash: stable_hash(&metadata.metadata_value),
        parser_version: METADATA_SYNTHETIC_CHUNK_VERSION.to_string(),
        chunker_version: METADATA_SYNTHETIC_CHUNK_VERSION.to_string(),
        created_at: metadata.collected_at.clone(),
    };

    (documentation_source, chunk)
}

pub(crate) fn structured_metadata_summary(
    repository: &Repository,
    detected_application_id: &str,
    limit: usize,
) -> CapabilityDiscoveryResult<String> {
    let mut metadata = repository.list_application_metadata(detected_application_id)?;

    metadata.sort_by(|left, right| {
        metadata_priority(&left.metadata_key, &left.metadata_value)
            .cmp(&metadata_priority(
                &right.metadata_key,
                &right.metadata_value,
            ))
            .then_with(|| left.source_type.cmp(&right.source_type))
            .then_with(|| left.metadata_key.cmp(&right.metadata_key))
            .then_with(|| left.metadata_value.cmp(&right.metadata_value))
    });

    let lines = metadata
        .into_iter()
        .filter(|item| !metadata_is_noisy_identity_only(&item.metadata_key))
        .map(|item| {
            format!(
                "{}.{}: {}",
                item.source_type,
                item.metadata_key,
                compact_whitespace(&item.metadata_value)
            )
        })
        .collect::<Vec<_>>();

    Ok(limit_chars(&lines.join("\n"), limit))
}

pub(crate) fn source_analysis_content_hash(
    source: &DocumentationSourceRecord,
    chunks: &[DocumentChunkRecord],
    metadata_summary: &str,
) -> String {
    let chunk_hashes = chunks
        .iter()
        .map(|chunk| {
            format!(
                "{}:{}:{}:{}",
                chunk.chunk_index, chunk.text_hash, chunk.parser_version, chunk.chunker_version
            )
        })
        .collect::<Vec<_>>()
        .join("|");

    stable_hash(&format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        DOCUMENT_ANALYSIS_INPUT_VERSION,
        source.id,
        source.source_type,
        source.source_reference,
        source.title.as_deref().unwrap_or_default(),
        metadata_summary,
        chunks.len(),
        chunk_hashes
    ))
}

pub(crate) fn chunk_source_reference(
    source: &DocumentationSourceRecord,
    chunk: &DocumentChunkRecord,
) -> String {
    format!("documentation_source:{}:chunk:{}", source.id, chunk.id)
}

pub(crate) fn normalized_source_text_for_rules(
    source: &DocumentationSourceRecord,
    application: Option<&DetectedApplicationRecord>,
) -> String {
    parse_document_source(source, application).normalized_text
}

fn persist_document_chunk_embeddings(
    repository: &Repository,
    chunks: Vec<DocumentChunkRecord>,
    batch: CapabilityEmbeddingBatch,
    cached_embeddings: usize,
) -> CapabilityDiscoveryResult<DocumentEmbeddingSummary> {
    let updated_at = repository.current_timestamp()?;
    let embeddings_written = batch.embeddings.len();

    for (chunk, embedding) in chunks.into_iter().zip(batch.embeddings) {
        repository.upsert_document_chunk_embedding(&DocumentChunkEmbeddingRecord {
            document_chunk_id: chunk.id,
            embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: normalize_vector(embedding),
            source_text_hash: chunk.text_hash,
            updated_at: updated_at.clone(),
        })?;
    }

    Ok(DocumentEmbeddingSummary {
        chunks_total: cached_embeddings + embeddings_written,
        cached_embeddings,
        embeddings_written,
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        model_version: batch.model_version,
    })
}

fn resolve_document_source_path(
    source: &DocumentationSourceRecord,
    application: Option<&DetectedApplicationRecord>,
) -> Option<PathBuf> {
    let reference_path = PathBuf::from(&source.source_reference);

    if reference_path.exists() {
        return Some(reference_path);
    }

    if source.source_type != "macos_help_book" || reference_path.is_absolute() {
        return None;
    }

    let application = application?;
    if application.platform != "macos" {
        return None;
    }

    let resources_path = PathBuf::from(&application.path)
        .join("Contents")
        .join("Resources");
    let direct = resources_path.join(&source.source_reference);

    if direct.exists() {
        return Some(direct);
    }

    localized_resource_directories(&resources_path)
        .into_iter()
        .map(|directory| directory.join(&source.source_reference))
        .find(|path| path.exists())
}

fn read_supported_documents_in_directory(directory: &Path) -> (String, Vec<String>) {
    let mut paths = Vec::new();

    collect_supported_document_paths(directory, 0, &mut paths);
    paths.sort();
    paths.dedup();
    paths.truncate(MAX_DOCUMENT_FILES_PER_SOURCE);

    let mut total = String::new();
    let mut resolved = Vec::new();

    for path in paths {
        if total.chars().count() >= MAX_TOTAL_DOCUMENT_TEXT_CHARS {
            break;
        }

        let Some(text) = read_supported_document_file(&path) else {
            continue;
        };

        if text.trim().is_empty() {
            continue;
        }

        total.push('\n');
        total.push_str(&text);
        resolved.push(path.to_string_lossy().to_string());

        if total.chars().count() > MAX_TOTAL_DOCUMENT_TEXT_CHARS {
            total = limit_chars(&total, MAX_TOTAL_DOCUMENT_TEXT_CHARS);
            break;
        }
    }

    (total, resolved)
}

fn collect_supported_document_paths(directory: &Path, depth: usize, paths: &mut Vec<PathBuf>) {
    if depth > MAX_DOCUMENTATION_DEPTH || paths.len() >= MAX_DOCUMENT_FILES_PER_SOURCE * 2 {
        return;
    }

    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries = entries
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    entries.sort();

    for path in entries {
        if paths.len() >= MAX_DOCUMENT_FILES_PER_SOURCE * 2 {
            return;
        }

        if path.is_dir() {
            collect_supported_document_paths(&path, depth + 1, paths);
            continue;
        }

        if is_supported_document_path(&path) {
            paths.push(path);
        }
    }
}

fn read_supported_document_file(path: &Path) -> Option<String> {
    if !is_supported_document_path(path) {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    let bytes = if bytes.len() > MAX_DOCUMENT_BYTES {
        &bytes[..MAX_DOCUMENT_BYTES]
    } else {
        &bytes
    };
    let text = String::from_utf8_lossy(bytes);

    if is_html_path(path) {
        Some(strip_html_markup(&text))
    } else {
        Some(text.into_owned())
    }
}

fn is_supported_document_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "html" | "htm" | "txt" | "md"
            )
        })
}

fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "html" | "htm"))
}

fn strip_html_markup(value: &str) -> String {
    let mut cleaned = value.to_string();

    for tag in ["script", "style", "nav", "footer", "header"] {
        cleaned = remove_html_block(&cleaned, tag);
    }

    cleaned = remove_html_elements_with_attribute_markers(&cleaned);

    let mut text = String::new();
    let mut inside_tag = false;

    for character in cleaned.chars() {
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

    decode_basic_html_entities(&text)
}

fn remove_html_block(value: &str, tag: &str) -> String {
    let mut result = String::new();
    let mut rest = value;
    let open = format!("<{tag}");
    let close = format!("</{tag}>");

    loop {
        let Some(start) = rest.to_ascii_lowercase().find(&open) else {
            result.push_str(rest);
            break;
        };
        result.push_str(&rest[..start]);
        let block_rest = &rest[start..];
        let Some(end) = block_rest.to_ascii_lowercase().find(&close) else {
            break;
        };
        rest = &block_rest[end + close.len()..];
    }

    result
}

fn remove_html_elements_with_attribute_markers(value: &str) -> String {
    let mut result = String::new();
    let mut rest = value;

    loop {
        let Some(open_start) = rest.find('<') else {
            result.push_str(rest);
            break;
        };
        result.push_str(&rest[..open_start]);
        let after_open = &rest[open_start..];
        let Some(open_end) = after_open.find('>') else {
            result.push_str(after_open);
            break;
        };
        let opening_tag = &after_open[..=open_end];

        if !html_opening_tag_is_boilerplate_container(opening_tag) {
            result.push_str(opening_tag);
            rest = &after_open[open_end + 1..];
            continue;
        }

        let Some(tag_name) = html_tag_name(opening_tag) else {
            rest = &after_open[open_end + 1..];
            continue;
        };
        let closing = format!("</{tag_name}>");
        let after_tag = &after_open[open_end + 1..];
        let Some(close_start) = after_tag.to_ascii_lowercase().find(&closing) else {
            rest = after_tag;
            continue;
        };
        rest = &after_tag[close_start + closing.len()..];
    }

    result
}

fn html_opening_tag_is_boilerplate_container(opening_tag: &str) -> bool {
    let tag = opening_tag.to_ascii_lowercase();

    if tag.starts_with("</") || tag.starts_with("<!") {
        return false;
    }

    let Some(tag_name) = html_tag_name(&tag) else {
        return false;
    };

    if !matches!(
        tag_name.as_str(),
        "div" | "aside" | "section" | "ul" | "ol" | "form"
    ) {
        return false;
    }

    [
        "breadcrumb",
        "copyright",
        "doc-footer",
        "documentfooter",
        "footer",
        "header",
        "navigation",
        "pager",
        "prevnext",
        "related",
        "searchbox",
        "sidebar",
        "site-nav",
        "toc",
    ]
    .iter()
    .any(|marker| tag.contains(marker))
}

fn html_tag_name(opening_tag: &str) -> Option<String> {
    let trimmed = opening_tag
        .trim_start_matches('<')
        .trim_start_matches('/')
        .trim_start();
    let name = trimmed
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();

    (!name.is_empty()).then_some(name)
}

fn decode_basic_html_entities(value: &str) -> String {
    value
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn normalize_extracted_text(value: &str) -> String {
    compact_whitespace(value)
}

fn chunk_document_text(
    source: &DocumentationSourceRecord,
    normalized_text: &str,
    created_at: &str,
) -> Vec<DocumentChunkRecord> {
    if normalized_text.is_empty() {
        return Vec::new();
    }

    split_text_into_chunks(normalized_text)
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            let text_hash = stable_hash(&text);
            let chunk_index = index as i64;
            let chunk_index_string = chunk_index.to_string();

            DocumentChunkRecord {
                id: stable_record_id(
                    "document-chunk",
                    &[
                        &source.id,
                        DOCUMENT_PARSER_VERSION,
                        DOCUMENT_CHUNKER_VERSION,
                        &chunk_index_string,
                    ],
                ),
                documentation_source_id: source.id.clone(),
                detected_application_id: source.detected_application_id.clone(),
                chunk_index,
                text,
                text_hash,
                parser_version: DOCUMENT_PARSER_VERSION.to_string(),
                chunker_version: DOCUMENT_CHUNKER_VERSION.to_string(),
                created_at: created_at.to_string(),
            }
        })
        .collect()
}

fn split_text_into_chunks(text: &str) -> Vec<String> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    if words.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut current = String::new();

    for word in words {
        let next_len = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };

        if !current.is_empty() && next_len > CHUNK_TARGET_CHARS {
            chunks.push(current.clone());
            current = overlap_suffix(&current);
        }

        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }

    if !current.trim().is_empty() {
        chunks.push(current);
    }

    chunks
}

fn overlap_suffix(chunk: &str) -> String {
    let words = chunk.split_whitespace().rev();
    let mut selected = Vec::new();
    let mut chars = 0;

    for word in words {
        let word_chars = word.chars().count();
        let next = if selected.is_empty() {
            word_chars
        } else {
            chars + 1 + word_chars
        };

        if next > CHUNK_OVERLAP_CHARS {
            break;
        }

        selected.push(word);
        chars = next;
    }

    selected.reverse();
    selected.join(" ")
}

fn metadata_priority(key: &str, value: &str) -> usize {
    if key.starts_with("NSServices.")
        || key.starts_with("CFBundleDocumentTypes.")
        || key.starts_with("UTExportedTypeDeclarations.")
        || key.starts_with("UTImportedTypeDeclarations.")
        || key.starts_with("CFBundleURLTypes.")
    {
        return 0;
    }

    if key == "CFBundleHelpBookFolder" || key == "CFBundleHelpBookName" {
        return 1;
    }

    if key == "CFBundleDisplayName" || key == "CFBundleName" {
        return 2;
    }

    if value.contains('.') || value.contains('/') {
        return 4;
    }

    3
}

fn metadata_is_noisy_identity_only(key: &str) -> bool {
    matches!(
        key,
        "CFBundleIdentifier"
            | "CFBundleShortVersionString"
            | "CFBundleVersion"
            | "CFBundlePackageType"
    )
}

fn localized_resource_directories(resources_path: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(resources_path) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };

    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("lproj"))
        })
        .collect()
}

fn empty_parsed_document() -> ParsedDocument {
    ParsedDocument {
        normalized_text: String::new(),
        resolved_references: Vec::new(),
        parser_version: DOCUMENT_PARSER_VERSION.to_string(),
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use crate::database::models::{
        ApplicationMetadataRecord, DetectedApplicationRecord, DocumentationSourceRecord,
    };
    use crate::database::{DatabaseResult, Repository};

    use super::*;

    #[test]
    fn parses_html_and_text_into_normalized_document_text() {
        let root = unique_test_directory("parse-html-text");
        let html = root.join("help.html");
        fs::write(
            &html,
            "<html><head><style>.x{}</style></head><body><h1>Edit movies</h1><p>Import video clips &amp; trim them.</p></body></html>",
        )
        .expect("fixture should be written");
        let source = documentation_source("docs-html", html.to_string_lossy().as_ref());

        let parsed = parse_document_source(&source, None);

        assert!(parsed.normalized_text.contains("Edit movies"));
        assert!(parsed
            .normalized_text
            .contains("Import video clips & trim them."));
        assert!(!parsed.normalized_text.contains(".x"));

        remove_test_directory(&root);
    }

    #[test]
    fn html_navigation_and_footer_boilerplate_are_suppressed() {
        let root = unique_test_directory("parse-html-boilerplate");
        let html = root.join("help.html");
        fs::write(
            &html,
            r#"
            <html>
              <body>
                <nav>Navigation index next previous Quick search</nav>
                <div class="sphinxsidebar">Table of contents Licence Quick search</div>
                <main>
                  <h1>Search objects</h1>
                  <p>Search for objects in a database by name and open the matching object from the result grid.</p>
                </main>
                <footer>Copyright Licence Navigation index next previous</footer>
              </body>
            </html>
            "#,
        )
        .expect("fixture should be written");
        let source = documentation_source("docs-html-boilerplate", html.to_string_lossy().as_ref());

        let parsed = parse_document_source(&source, None);

        assert!(parsed.normalized_text.contains("Search objects"));
        assert!(parsed
            .normalized_text
            .contains("Search for objects in a database"));
        assert!(!parsed.normalized_text.contains("Quick search"));
        assert!(!parsed
            .normalized_text
            .contains("Navigation index next previous"));

        remove_test_directory(&root);
    }

    #[test]
    fn unresolved_source_is_not_converted_to_title_only_text() {
        let source = DocumentationSourceRecord {
            title: Some("Fixture Help says resize images".to_string()),
            ..documentation_source("docs-missing", "missing-help-folder")
        };

        let parsed = parse_document_source(&source, None);

        assert!(parsed.normalized_text.is_empty());
    }

    #[test]
    fn chunking_is_deterministic_for_same_document() -> DatabaseResult<()> {
        let repository = repository_with_source_text("chunk-deterministic", &repeated_text(420))?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);

        let first = ensure_document_index_for_source(&repository, &source, None)?;
        let second = ensure_document_index_for_source(&repository, &source, None)?;

        assert_eq!(first.chunks, second.chunks);
        assert_eq!(second.summary.chunks_reused, first.chunks.len());
        assert!(first.chunks.len() > 1);

        Ok(())
    }

    #[test]
    fn changed_document_rebuilds_only_changed_chunk_hashes() -> DatabaseResult<()> {
        let (repository, path, _guard) =
            repository_with_file_source("changed-chunk", &repeated_text(420))?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        let first = ensure_document_index_for_source(&repository, &source, None)?;
        fs::write(&path, format!("{} changed tail", repeated_text(420)))
            .expect("fixture should be updated");
        let changed = ensure_document_index_for_source(&repository, &source, None)?;

        assert_eq!(first.chunks.len(), changed.chunks.len());
        assert!(changed.summary.chunks_reused < changed.chunks.len());
        assert!(changed.summary.chunks_written > 0);

        Ok(())
    }

    #[test]
    fn chunk_embedding_cache_reuses_unchanged_text_and_model() -> DatabaseResult<()> {
        let repository = repository_with_source_text("embedding-cache", &repeated_text(180))?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        let chunks = ensure_document_index_for_source(&repository, &source, None)?.chunks;
        let embedder = CountingEmbedder::default();

        let first = ensure_document_chunk_embeddings(&repository, &chunks, &embedder)
            .expect("first embedding should succeed");
        let second = ensure_document_chunk_embeddings(&repository, &chunks, &embedder)
            .expect("second embedding should succeed");

        assert_eq!(first.embeddings_written, chunks.len());
        assert_eq!(second.cached_embeddings, chunks.len());
        assert_eq!(second.embeddings_written, 0);
        assert_eq!(embedder.calls.get(), 1);
        assert_eq!(repository.count_document_chunks()?, chunks.len() as i64);
        assert_eq!(
            repository.count_document_chunk_embeddings_for_model(
                CAPABILITY_EMBEDDING_MODEL_ID,
                CAPABILITY_EMBEDDING_MODEL_ID
            )?,
            chunks.len() as i64
        );

        Ok(())
    }

    #[test]
    fn retrieval_returns_top_relevant_document_chunks() -> DatabaseResult<()> {
        let repository = repository_with_source_text(
            "retrieval",
            "Resize images in a batch with this local tool. Export pictures after editing.",
        )?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        let chunks = ensure_document_index_for_source(&repository, &source, None)?.chunks;
        ensure_document_chunk_embeddings(&repository, &chunks, &KeywordEmbedder)
            .expect("chunk embedding should succeed");

        let matches = retrieve_document_chunks(
            &repository,
            "change picture size",
            Some("detected-fixture"),
            1,
            &KeywordEmbedder,
        )
        .expect("retrieval should succeed");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].detected_application.id, "detected-fixture");
        assert!(matches[0].snippet.contains("Resize images"));

        Ok(())
    }

    #[test]
    fn lexical_retrieval_finds_chunks_with_no_embedding_provider_dependency() -> DatabaseResult<()>
    {
        let repository = repository_with_source_text(
            "lexical",
            "Record audio from the built-in microphone and save it as a file.",
        )?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        ensure_document_index_for_source(&repository, &source, None)?;

        let matches =
            retrieve_document_chunks_lexical(&repository, &fixture_query(&["microphone"]), None, 5)
                .expect("lexical retrieval should succeed");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].detected_application.id, "detected-fixture");
        assert!(matches[0].snippet.contains("microphone"));
        assert!(matches[0].score > 0.0, "bm25 sign should be normalized");

        Ok(())
    }

    #[test]
    fn lexical_retrieval_snippet_shows_the_matching_passage_not_the_chunk_prefix(
    ) -> DatabaseResult<()> {
        // The matched word sits well past `RETRIEVAL_SNIPPET_CHARS` (260)
        // characters in, and well past the FTS5 `snippet()` token window (32
        // tokens, see `FTS_SNIPPET_MAX_TOKENS`), behind boilerplate and
        // filler that never mention it. A naive "first N chars of the
        // chunk" snippet would show only the boilerplate; `snippet()` must
        // show the actual match instead, not just widen the same prefix.
        let boilerplate = "Home Products Support Downloads Menu Navigation Search Site map.";
        let filler = "content ".repeat(40);
        let text = format!(
            "{boilerplate} {filler}Record audio from the built-in microphone and save it as a file."
        );
        assert!(
            text.find("microphone").unwrap_or(0) > RETRIEVAL_SNIPPET_CHARS,
            "fixture setup: the match must be past the naive char-limit snippet window"
        );
        let repository = repository_with_source_text("lexical-snippet", &text)?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        ensure_document_index_for_source(&repository, &source, None)?;

        let matches =
            retrieve_document_chunks_lexical(&repository, &fixture_query(&["microphone"]), None, 5)
                .expect("lexical retrieval should succeed");

        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].snippet.contains("microphone"),
            "snippet should show the matching passage, not unrelated chunk-prefix boilerplate: {:?}",
            matches[0].snippet
        );
        assert!(
            !matches[0].snippet.contains("Navigation"),
            "snippet should not just be the first characters of the chunk: {:?}",
            matches[0].snippet
        );

        Ok(())
    }

    #[test]
    fn lexical_retrieval_matches_word_forms_by_prefix() -> DatabaseResult<()> {
        let repository = repository_with_source_text(
            "lexical-prefix",
            "Список підключених мікрофонів показано в налаштуваннях звуку.",
        )?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        ensure_document_index_for_source(&repository, &source, None)?;

        let matches =
            retrieve_document_chunks_lexical(&repository, &fixture_query(&["мікрофон"]), None, 5)
                .expect("lexical retrieval should succeed");

        assert_eq!(matches.len(), 1);
        assert!(matches[0].snippet.contains("мікрофонів"));

        Ok(())
    }

    #[test]
    fn lexical_retrieval_finds_application_metadata_values() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application())?;
        repository.upsert_application_metadata(&metadata(
            "metadata-mic-usage",
            "NSMicrophoneUsageDescription",
            "QuickTime Player needs microphone access to record audio.",
        ))?;

        let matches =
            retrieve_document_chunks_lexical(&repository, &fixture_query(&["microphone"]), None, 5)
                .expect("lexical retrieval should succeed");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].detected_application.id, "detected-fixture");
        assert_eq!(
            matches[0].documentation_source.source_type,
            "application_metadata"
        );
        assert_eq!(
            matches[0].documentation_source.source_reference,
            "NSMicrophoneUsageDescription"
        );

        Ok(())
    }

    #[test]
    fn lexical_retrieval_joins_multi_token_queries_with_or() -> DatabaseResult<()> {
        let repository = repository_with_source_text(
            "lexical-or",
            "Merge several PDF files into a single document.",
        )?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        ensure_document_index_for_source(&repository, &source, None)?;

        let matches = retrieve_document_chunks_lexical(
            &repository,
            &fixture_query(&["мікрофон", "pdf"]),
            None,
            5,
        )
        .expect("lexical retrieval should succeed");

        assert_eq!(
            matches.len(),
            1,
            "a query should still match on the token that hits, not require every token"
        );

        Ok(())
    }

    #[test]
    fn lexical_retrieval_returns_empty_for_empty_tokens() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let matches = retrieve_document_chunks_lexical(&repository, &fixture_query(&[]), None, 5)
            .expect("lexical retrieval should succeed");

        assert!(matches.is_empty());

        Ok(())
    }

    #[test]
    fn lexical_retrieval_escapes_double_quotes_in_tokens() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let matches = retrieve_document_chunks_lexical(
            &repository,
            &fixture_query(&["\"; DROP TABLE document_chunks_fts; --"]),
            None,
            5,
        )
        .expect("a quote-containing token should not break the FTS5 query");

        assert!(matches.is_empty());
        assert_eq!(repository.count_document_chunks()?, 0);

        Ok(())
    }

    fn fixture_query(tokens: &[&str]) -> crate::query_normalization::NormalizedQuery {
        crate::query_normalization::NormalizedQuery {
            original: tokens.join(" "),
            normalized: tokens.join(" "),
            language: crate::query_normalization::QueryLanguage::Unknown,
            tokens: tokens.iter().map(|token| token.to_string()).collect(),
        }
    }

    #[test]
    fn stale_dimension_chunk_embedding_is_excluded_instead_of_corrupting_scores(
    ) -> DatabaseResult<()> {
        let repository = repository_with_source_text(
            "retrieval-dim-guard",
            "Resize images in a batch with this local tool. Export pictures after editing.",
        )?;
        let source = repository
            .list_documentation_sources("detected-fixture")?
            .remove(0);
        let chunks = ensure_document_index_for_source(&repository, &source, None)?.chunks;
        ensure_document_chunk_embeddings(&repository, &chunks, &KeywordEmbedder)
            .expect("chunk embedding should succeed");

        // Corrupt the stored vector's dimension in place (keeping the real
        // `source_text_hash` so the cache-freshness check does not just
        // rewrite it), as if it had been written by a provider with a
        // different output dimension (`KeywordEmbedder` produces 2-dim
        // vectors).
        let chunk = &chunks[0];
        repository.upsert_document_chunk_embedding(&DocumentChunkEmbeddingRecord {
            document_chunk_id: chunk.id.clone(),
            embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            model_version: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
            embedding: vec![1.0],
            source_text_hash: chunk.text_hash.clone(),
            updated_at: repository.current_timestamp()?,
        })?;

        let matches = retrieve_document_chunks(
            &repository,
            "change picture size",
            Some("detected-fixture"),
            5,
            &KeywordEmbedder,
        )
        .expect("retrieval should succeed");

        assert!(
            matches.is_empty(),
            "a chunk with a dimension-mismatched stored embedding must not be scored"
        );

        Ok(())
    }

    #[test]
    fn structured_metadata_summary_prioritizes_capability_bearing_fields() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application())?;
        repository.upsert_application_metadata(&metadata(
            "metadata-version",
            "CFBundleVersion",
            "9999",
        ))?;
        repository.upsert_application_metadata(&metadata(
            "metadata-service",
            "NSServices.000.NSMenuItem.default",
            "Compress Selected Files",
        ))?;
        repository.upsert_application_metadata(&metadata(
            "metadata-name",
            "CFBundleName",
            "Fixture",
        ))?;

        let summary = structured_metadata_summary(&repository, "detected-fixture", 120)?;

        assert!(summary.starts_with("info_plist.NSServices.000.NSMenuItem.default"));
        assert!(summary.contains("Compress Selected Files"));
        assert!(!summary.contains("CFBundleVersion"));

        Ok(())
    }

    #[test]
    fn macos_help_book_fixture_resolves_localized_html() {
        let root = unique_test_directory("help-book-resolution");
        let app = root.join("Fixture.app");
        let help = app
            .join("Contents")
            .join("Resources")
            .join("en.lproj")
            .join("Fixture.help")
            .join("Contents")
            .join("Resources");
        fs::create_dir_all(&help).expect("help folder should be created");
        fs::write(
            help.join("index.html"),
            "<html><body><h1>Make movies</h1><p>Arrange video clips on a timeline.</p></body></html>",
        )
        .expect("help page should be written");
        let app_record = DetectedApplicationRecord {
            path: app.to_string_lossy().to_string(),
            platform: "macos".to_string(),
            ..detected_application()
        };
        let source = DocumentationSourceRecord {
            source_type: "macos_help_book".to_string(),
            source_reference: "Fixture.help".to_string(),
            title: Some("Fixture Help".to_string()),
            ..documentation_source("docs-help", "Fixture.help")
        };

        let parsed = parse_document_source(&source, Some(&app_record));

        assert!(parsed.normalized_text.contains("Make movies"));
        assert_eq!(parsed.resolved_references.len(), 1);

        remove_test_directory(&root);
    }

    #[cfg(target_os = "macos")]
    #[ignore = "requires an installed /Applications/iMovie.app"]
    #[test]
    fn real_macos_imovie_help_book_indexes_substantive_chunks() -> DatabaseResult<()> {
        let app_path = std::path::Path::new("/Applications/iMovie.app");

        if !app_path.exists() {
            eprintln!("real iMovie document knowledge smoke skipped: iMovie.app is not installed");
            return Ok(());
        }

        let repository = Repository::open_in_memory()?;
        let application = DetectedApplicationRecord {
            id: "real-smoke-imovie".to_string(),
            application_id: None,
            identifier: Some("com.apple.iMovieApp".to_string()),
            match_method: "identifier".to_string(),
            name: "iMovie".to_string(),
            path: app_path.to_string_lossy().to_string(),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-14 10:00:00".to_string(),
        };
        repository.upsert_detected_application(&application)?;
        let source = DocumentationSourceRecord {
            id: "real-smoke-imovie-help".to_string(),
            detected_application_id: application.id.clone(),
            source_type: "macos_help_book".to_string(),
            source_reference: "iMovieApp10.help".to_string(),
            title: Some("iMovieApp.help".to_string()),
            collected_at: "2026-08-14 10:00:00".to_string(),
        };
        repository.upsert_documentation_source(&source)?;

        let parsed = parse_document_source(&source, Some(&application));
        let text_chars = parsed.normalized_text.chars().count();
        let index = ensure_document_index_for_source(&repository, &source, Some(&application))?;
        let metadata_summary = structured_metadata_summary(&repository, &application.id, 10_000)?;
        let content_hash = source_analysis_content_hash(&source, &index.chunks, &metadata_summary);

        eprintln!(
            "real iMovie document knowledge smoke: resolved_files={} text_chars={} chunks={} reused={} written={} removed={} hash={}",
            parsed.resolved_references.len(),
            text_chars,
            index.chunks.len(),
            index.summary.chunks_reused,
            index.summary.chunks_written,
            index.summary.chunks_removed,
            content_hash
        );

        if parsed.resolved_references.is_empty() {
            assert!(
                parsed.normalized_text.is_empty(),
                "unresolved iMovie Help Book should not fall back to title-only text"
            );
            assert!(
                index.chunks.is_empty(),
                "unresolved iMovie Help Book should not create title-only chunks"
            );
            return Ok(());
        }

        assert!(
            parsed
                .resolved_references
                .iter()
                .any(|reference| reference.contains("iMovieApp10.help")),
            "relative iMovie Help Book reference should resolve through the detected app bundle"
        );
        assert!(
            text_chars > 1_000,
            "iMovie Help Book analysis input should be substantive, not title-only"
        );
        assert!(!index.chunks.is_empty());
        assert_eq!(
            repository.count_document_chunks()?,
            index.chunks.len() as i64
        );

        Ok(())
    }

    fn repository_with_source_text(source_id: &str, text: &str) -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application())?;
        let root = unique_test_directory(&format!("{source_id}-persisted"));
        let path = root.join("help.txt");
        fs::write(&path, text)?;
        repository.upsert_documentation_source(&documentation_source(
            source_id,
            path.to_string_lossy().as_ref(),
        ))?;

        Ok(repository)
    }

    fn repository_with_file_source(
        source_id: &str,
        text: &str,
    ) -> Result<(Repository, PathBuf, TempDirGuard), Box<dyn std::error::Error + Send + Sync>> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_detected_application(&detected_application())?;
        let root = unique_test_directory(source_id);
        let path = root.join("help.txt");
        fs::write(&path, text)?;
        repository.upsert_documentation_source(&documentation_source(
            source_id,
            path.to_string_lossy().as_ref(),
        ))?;

        Ok((repository, path, TempDirGuard { directory: root }))
    }

    fn detected_application() -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: "detected-fixture".to_string(),
            application_id: None,
            identifier: Some("com.example.fixture".to_string()),
            match_method: "unmatched".to_string(),
            name: "Fixture".to_string(),
            path: "/Applications/Fixture.app".to_string(),
            version: Some("1.0".to_string()),
            platform: "macos".to_string(),
            detected_at: "2026-08-14 10:00:00".to_string(),
        }
    }

    fn documentation_source(id: &str, reference: &str) -> DocumentationSourceRecord {
        DocumentationSourceRecord {
            id: id.to_string(),
            detected_application_id: "detected-fixture".to_string(),
            source_type: "local_documentation".to_string(),
            source_reference: reference.to_string(),
            title: Some("Fixture Help".to_string()),
            collected_at: "2026-08-14 10:00:00".to_string(),
        }
    }

    fn metadata(id: &str, key: &str, value: &str) -> ApplicationMetadataRecord {
        ApplicationMetadataRecord {
            id: id.to_string(),
            detected_application_id: "detected-fixture".to_string(),
            source_type: "info_plist".to_string(),
            metadata_key: key.to_string(),
            metadata_value: value.to_string(),
            collected_at: "2026-08-14 10:00:00".to_string(),
        }
    }

    #[derive(Default)]
    struct CountingEmbedder {
        calls: Cell<usize>,
    }

    impl CapabilityEmbeddingProvider for CountingEmbedder {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<crate::capability_discovery::CapabilityEmbeddingBatch>
        {
            self.calls.set(self.calls.get() + 1);

            Ok(crate::capability_discovery::CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request.texts.iter().map(|_| vec![1.0, 0.0]).collect(),
                elapsed_ms: 1,
            })
        }
    }

    struct KeywordEmbedder;

    impl CapabilityEmbeddingProvider for KeywordEmbedder {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> CapabilityDiscoveryResult<crate::capability_discovery::CapabilityEmbeddingBatch>
        {
            Ok(crate::capability_discovery::CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request
                    .texts
                    .iter()
                    .map(|text| {
                        let lower = text.to_ascii_lowercase();
                        if lower.contains("resize")
                            || lower.contains("picture")
                            || lower.contains("size")
                        {
                            vec![1.0, 0.0]
                        } else {
                            vec![0.0, 1.0]
                        }
                    })
                    .collect(),
                elapsed_ms: 1,
            })
        }
    }

    fn repeated_text(words: usize) -> String {
        (0..words)
            .map(|index| format!("word{index}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn unique_test_directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "local-tool-recommender-document-knowledge-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("test directory should be created");
        directory
    }

    fn remove_test_directory(path: &Path) {
        let _ = fs::remove_dir_all(path);
    }

    struct TempDirGuard {
        directory: PathBuf,
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }
}
