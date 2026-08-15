// File overview: Normalizes user queries into deterministic text, language, and token signals.

use icu_normalizer::ComposingNormalizerBorrowed;
use rust_stemmers::{Algorithm, Stemmer};
use serde::Serialize;
use whatlang::{Detector, Lang};

const MIN_LANGUAGE_ALPHABETIC_CHARS: usize = 6;
const FALLBACK_CONFIDENCE_THRESHOLD: f64 = 0.50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedQuery {
    pub original: String,
    pub normalized: String,
    pub language: QueryLanguage,
    pub tokens: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum QueryLanguage {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "uk")]
    Ukrainian,
    #[serde(rename = "unknown")]
    Unknown,
}

pub fn normalize_query(query: &str) -> NormalizedQuery {
    let normalized = normalize_query_text(query);
    let language = detect_query_language(&normalized);
    let tokens = normalize_word_forms(&normalized, language);

    NormalizedQuery {
        original: query.to_string(),
        normalized,
        language,
        tokens,
    }
}

fn normalize_query_text(query: &str) -> String {
    let unicode_normalized = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(query)
        .into_owned();
    let apostrophes_normalized = normalize_apostrophes(&unicode_normalized);
    let lowercased = apostrophes_normalized.to_lowercase();
    let punctuation_cleaned = cleanup_punctuation(&lowercased);

    normalize_whitespace(&punctuation_cleaned)
}

fn normalize_apostrophes(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\'' | '’' | 'ʼ' | '‘' => '\'',
            _ => character,
        })
        .collect()
}

fn cleanup_punctuation(value: &str) -> String {
    let characters = value.chars().collect::<Vec<_>>();
    let mut cleaned = String::new();

    for (index, character) in characters.iter().copied().enumerate() {
        if should_keep_character(character, &characters, index) {
            cleaned.push(character);
        } else {
            cleaned.push(' ');
        }
    }

    cleaned
}

fn should_keep_character(character: char, characters: &[char], index: usize) -> bool {
    character.is_alphanumeric()
        || character.is_whitespace()
        || (character == '\'' && is_between_letters(characters, index))
        || (character == '.' && is_useful_dot(characters, index))
}

fn is_between_letters(characters: &[char], index: usize) -> bool {
    index > 0
        && index + 1 < characters.len()
        && characters[index - 1].is_alphabetic()
        && characters[index + 1].is_alphabetic()
}

fn is_useful_dot(characters: &[char], index: usize) -> bool {
    let previous = index
        .checked_sub(1)
        .and_then(|previous| characters.get(previous));
    let next = characters.get(index + 1);

    match (previous, next) {
        (Some(previous), Some(next)) if previous.is_alphanumeric() && next.is_alphanumeric() => {
            true
        }
        (Some(previous), Some(next)) if previous.is_whitespace() && next.is_alphanumeric() => true,
        (None, Some(next)) if next.is_alphanumeric() => true,
        _ => false,
    }
}

fn normalize_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn detect_query_language(normalized: &str) -> QueryLanguage {
    let alphabetic_count = normalized
        .chars()
        .filter(|character| character.is_alphabetic())
        .count();

    if alphabetic_count < MIN_LANGUAGE_ALPHABETIC_CHARS {
        return QueryLanguage::Unknown;
    }

    let detector = Detector::with_allowlist(vec![Lang::Eng, Lang::Ukr]);
    let Some(info) = detector.detect(normalized) else {
        return QueryLanguage::Unknown;
    };

    let language = match info.lang() {
        Lang::Eng => QueryLanguage::English,
        Lang::Ukr => QueryLanguage::Ukrainian,
        _ => QueryLanguage::Unknown,
    };

    if language == QueryLanguage::Unknown {
        return QueryLanguage::Unknown;
    }

    if info.is_reliable() || info.confidence() >= FALLBACK_CONFIDENCE_THRESHOLD {
        language
    } else {
        QueryLanguage::Unknown
    }
}

fn normalize_word_forms(normalized: &str, language: QueryLanguage) -> Vec<String> {
    let tokens = normalized
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();

    if language != QueryLanguage::English {
        return tokens;
    }

    let stemmer = Stemmer::create(Algorithm::English);

    tokens
        .into_iter()
        .map(|token| {
            if is_plain_alphabetic_latin_token(&token) {
                stemmer.stem(&token).into_owned()
            } else {
                token
            }
        })
        .collect()
}

fn is_plain_alphabetic_latin_token(token: &str) -> bool {
    token
        .chars()
        .all(|character| character.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_unicode_normalization() {
        let result = normalize_query("Cafe\u{301}");

        assert_eq!(result.normalized, "café");
    }

    #[test]
    fn lowercases_english_with_unicode_aware_logic() {
        let result = normalize_query("Compress VIDEO");

        assert_eq!(result.normalized, "compress video");
    }

    #[test]
    fn lowercases_ukrainian_with_unicode_aware_logic() {
        let result = normalize_query("ОБ’ЄДНАТИ PDF");

        assert_eq!(result.normalized, "об'єднати pdf");
    }

    #[test]
    fn normalizes_repeated_whitespace() {
        let result = normalize_query("compress     video");

        assert_eq!(result.normalized, "compress video");
    }

    #[test]
    fn trims_leading_and_trailing_whitespace() {
        let result = normalize_query("   compress video   ");

        assert_eq!(result.normalized, "compress video");
    }

    #[test]
    fn removes_unnecessary_punctuation() {
        let result = normalize_query("Compress video!!!");

        assert_eq!(result.normalized, "compress video");
    }

    #[test]
    fn normalizes_ukrainian_apostrophe_variants() {
        let ascii = normalize_query("об'єднати pdf");
        let right_quote = normalize_query("об’єднати pdf");
        let modifier = normalize_query("обʼєднати pdf");

        assert_eq!(ascii.normalized, "об'єднати pdf");
        assert_eq!(right_quote.normalized, ascii.normalized);
        assert_eq!(modifier.normalized, ascii.normalized);
    }

    #[test]
    fn detects_english_language() {
        let result = normalize_query("How can I compress this video file?");

        assert_eq!(result.language, QueryLanguage::English);
    }

    #[test]
    fn detects_ukrainian_language() {
        let result = normalize_query("Як стиснути це відео перед надсиланням?");

        assert_eq!(result.language, QueryLanguage::Ukrainian);
    }

    #[test]
    fn leaves_short_uncertain_input_unknown() {
        let result = normalize_query("PDF");

        assert_eq!(result.normalized, "pdf");
        assert_eq!(result.language, QueryLanguage::Unknown);
    }

    #[test]
    fn handles_empty_input() {
        let result = normalize_query("");

        assert_eq!(result.original, "");
        assert_eq!(result.normalized, "");
        assert_eq!(result.language, QueryLanguage::Unknown);
        assert!(result.tokens.is_empty());
    }

    #[test]
    fn handles_punctuation_only_input() {
        let result = normalize_query("?!...");

        assert_eq!(result.normalized, "");
        assert_eq!(result.language, QueryLanguage::Unknown);
        assert!(result.tokens.is_empty());
    }

    #[test]
    fn preserves_technical_tokens() {
        let result = normalize_query("Convert PDF to MP4 or .zip");

        assert_eq!(result.normalized, "convert pdf to mp4 or .zip");
        assert!(result.tokens.contains(&"pdf".to_string()));
        assert!(result.tokens.contains(&"mp4".to_string()));
        assert!(result.tokens.contains(&".zip".to_string()));
    }

    #[test]
    fn stems_english_word_forms_in_tokens() {
        let result = normalize_query("Several files are running locally");

        assert_eq!(result.language, QueryLanguage::English);
        assert!(result.tokens.contains(&"file".to_string()));
        assert!(result.tokens.contains(&"run".to_string()));
    }

    #[test]
    fn preserves_ukrainian_word_forms_conservatively() {
        let result = normalize_query("Файли займають забагато місця");

        assert_eq!(result.language, QueryLanguage::Ukrainian);
        assert_eq!(
            result.tokens,
            vec!["файли", "займають", "забагато", "місця"]
        );
    }

    #[test]
    fn equivalent_english_surface_variants_match() {
        let variants = [
            normalize_query("Compress VIDEO!!!"),
            normalize_query(" compress   video "),
            normalize_query("COMPRESS video"),
        ];

        assert!(variants
            .iter()
            .all(|variant| variant.normalized == "compress video"));
    }

    #[test]
    fn equivalent_ukrainian_surface_variants_match() {
        let first = normalize_query("Об’єднати PDF!");
        let second = normalize_query(" ОБ'ЄДНАТИ   PDF ");

        assert_eq!(first.normalized, "об'єднати pdf");
        assert_eq!(second.normalized, first.normalized);
    }

    #[test]
    fn does_not_return_capability_labels() {
        let result = normalize_query("make my video smaller");

        assert_ne!(result.normalized, "video.compress");
        assert!(result
            .tokens
            .iter()
            .all(|token| !token.contains("video.compress")));
    }
}
