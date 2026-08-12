use std::fs;
use std::path::{Path, PathBuf};

use super::constants::{
    CAPABILITY_EXTRACTION_MODEL_ID, MAX_DOCUMENTATION_DEPTH, MAX_DOCUMENT_BYTES,
    MAX_DOCUMENT_FILES_PER_SOURCE,
};
use super::error::CapabilityDiscoveryResult;
use super::types::CapabilityProposal;
use super::util::{compact_whitespace, limit_chars, stable_hash};
use crate::database::models::DocumentationSourceRecord;
use crate::database::Repository;

pub(crate) fn bounded_documentation_text(
    source: &DocumentationSourceRecord,
    limit: usize,
) -> String {
    let source_path = PathBuf::from(&source.source_reference);
    let text = if source_path.is_file() {
        read_text_file(&source_path).unwrap_or_default()
    } else if source_path.is_dir() {
        read_text_files_in_directory(&source_path)
    } else {
        source.title.clone().unwrap_or_default()
    };

    limit_chars(&compact_whitespace(&text), limit)
}

fn read_text_files_in_directory(directory: &Path) -> String {
    let mut text = String::new();
    let mut visited_files = 0;

    collect_text_files(directory, 0, &mut visited_files, &mut text);

    text
}

fn collect_text_files(
    directory: &Path,
    depth: usize,
    visited_files: &mut usize,
    text: &mut String,
) {
    if depth > MAX_DOCUMENTATION_DEPTH || *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        if *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
            return;
        }

        let path = entry.path();

        if path.is_dir() {
            collect_text_files(&path, depth + 1, visited_files, text);
            continue;
        }

        if let Some(file_text) = read_text_file(&path) {
            text.push(' ');
            text.push_str(&file_text);
            *visited_files += 1;
        }
    }
}

fn read_text_file(path: &Path) -> Option<String> {
    if !is_supported_text_path(path) {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    let bytes = if bytes.len() > MAX_DOCUMENT_BYTES {
        &bytes[..MAX_DOCUMENT_BYTES]
    } else {
        &bytes
    };
    let text = String::from_utf8_lossy(bytes);

    Some(strip_html_tags(&text))
}

fn is_supported_text_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "html" | "htm" | "txt" | "md"
            )
        })
}

fn strip_html_tags(value: &str) -> String {
    let mut text = String::new();
    let mut inside_tag = false;

    for character in value.chars() {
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

    text
}

pub(super) fn bounded_metadata_summary(
    repository: &Repository,
    detected_application_id: &str,
    limit: usize,
) -> CapabilityDiscoveryResult<String> {
    let metadata = repository.list_application_metadata(detected_application_id)?;
    let joined = metadata
        .into_iter()
        .map(|item| {
            format!(
                "{}.{}={}",
                item.source_type, item.metadata_key, item.metadata_value
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    Ok(limit_chars(&joined, limit))
}

pub(super) fn source_content_hash(
    source: &DocumentationSourceRecord,
    bounded_text: &str,
    metadata_summary: &str,
) -> String {
    stable_hash(&format!(
        "{}\0{}\0{}\0{}\0{}",
        source.id,
        source.source_type,
        source.title.as_deref().unwrap_or_default(),
        bounded_text,
        metadata_summary
    ))
}

pub(super) fn bounded_evidence_text(proposal: &CapabilityProposal) -> String {
    limit_chars(
        &format!(
            "Local AI extraction with {CAPABILITY_EXTRACTION_MODEL_ID} from source {}: {}",
            proposal.source_id, proposal.evidence_summary
        ),
        600,
    )
}
