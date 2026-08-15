// File overview: Provides text normalization, tokenization, IDs, and helper utilities for capability discovery.

use std::collections::BTreeSet;

use super::types::CapabilityProposal;

pub(super) fn proposal_semantic_text(proposal: &CapabilityProposal) -> String {
    format!("{}\n{}", proposal.name.trim(), proposal.description.trim())
}

pub(super) fn normalize_text(value: &str) -> String {
    compact_whitespace(
        &value
            .chars()
            .flat_map(char::to_lowercase)
            .map(|character| {
                if character.is_alphanumeric() {
                    character
                } else {
                    ' '
                }
            })
            .collect::<String>(),
    )
}

pub(super) fn token_set(value: &str) -> BTreeSet<String> {
    normalize_text(value)
        .split_whitespace()
        .filter(|token| token.len() > 2)
        .map(str::to_string)
        .collect()
}

pub(super) fn looks_like_image_text_extraction(tokens: &BTreeSet<String>) -> bool {
    let has_text_action = tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "ocr" | "recognize" | "recognise" | "extract" | "copy" | "розпізнати" | "витягти"
        )
    });
    let has_text_object = tokens
        .iter()
        .any(|token| matches!(token.as_str(), "text" | "текст"));
    let has_image_object = tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "image"
                | "images"
                | "picture"
                | "pictures"
                | "photo"
                | "photos"
                | "зображення"
                | "фото"
        )
    });

    has_text_action && has_text_object && has_image_object
}

pub(super) fn jaccard(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }

    let intersection = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;

    intersection / union
}

pub(super) fn slugify(value: &str) -> String {
    let mut slug = String::new();
    let mut last_was_separator = true;

    for character in value.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
            last_was_separator = false;
            continue;
        }

        if !last_was_separator {
            slug.push('_');
            last_was_separator = true;
        }
    }

    let slug = slug.trim_matches('_');

    if slug.is_empty() {
        "capability".to_string()
    } else {
        slug.chars().take(48).collect()
    }
}

pub(super) fn stable_record_id(prefix: &str, parts: &[&str]) -> String {
    let mut bytes = Vec::new();

    for part in parts {
        bytes.extend_from_slice(part.as_bytes());
        bytes.push(0);
    }

    format!("{prefix}:{}", hex_encode(&bytes))
}

pub(super) fn stable_hash(value: &str) -> String {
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

pub(super) fn limit_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

pub(super) fn compact_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}
