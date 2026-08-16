// File overview: Implements the deterministic Keyword Fast Path for seeded/reference capability intent detection.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

use serde::Serialize;

#[cfg(test)]
use crate::database::models::CapabilityExampleRecord;
use crate::query_normalization::{normalize_query, NormalizedQuery, QueryLanguage};

pub const KEYWORD_INTENT_METHOD: &str = "keyword";
pub const KEYWORD_FAST_PATH_INTENT_METHOD: &str = "keywordFastPath";
pub const UNKNOWN_CONFIDENCE_THRESHOLD: f64 = 0.55;

const ALTERNATIVE_CONFIDENCE_THRESHOLD: f64 = 0.40;
const MAX_ALTERNATIVES: usize = 3;
const MAX_CONFIDENCE: f64 = 0.99;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentExample {
    pub id: Option<String>,
    pub capability_id: String,
    pub text: String,
    pub language: String,
}

impl IntentExample {
    pub fn new(
        capability_id: impl Into<String>,
        text: impl Into<String>,
        language: impl Into<String>,
    ) -> Self {
        Self {
            id: None,
            capability_id: capability_id.into(),
            text: text.into(),
            language: language.into(),
        }
    }

    pub fn with_id(
        id: impl Into<String>,
        capability_id: impl Into<String>,
        text: impl Into<String>,
        language: impl Into<String>,
    ) -> Self {
        Self {
            id: Some(id.into()),
            capability_id: capability_id.into(),
            text: text.into(),
            language: language.into(),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_capability_example_record(record: CapabilityExampleRecord) -> Self {
        Self::with_id(
            record.id,
            record.capability_id,
            record.text,
            record.language,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeywordIntentEngineError {
    EmptyCapabilityCatalog,
    UnknownRuleCapability {
        capability_id: String,
    },
    UnknownExampleCapability {
        capability_id: String,
        example_id: Option<String>,
    },
}

impl fmt::Display for KeywordIntentEngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyCapabilityCatalog => {
                write!(
                    formatter,
                    "keyword intent engine requires a capability catalog"
                )
            }
            Self::UnknownRuleCapability { capability_id } => write!(
                formatter,
                "keyword rule references unknown capability '{capability_id}'"
            ),
            Self::UnknownExampleCapability {
                capability_id,
                example_id,
            } => {
                if let Some(example_id) = example_id {
                    write!(
                        formatter,
                        "capability example '{example_id}' references unknown capability '{capability_id}'"
                    )
                } else {
                    write!(
                        formatter,
                        "capability example references unknown capability '{capability_id}'"
                    )
                }
            }
        }
    }
}

impl std::error::Error for KeywordIntentEngineError {}

#[derive(Debug, Clone)]
pub struct KeywordIntentEngine {
    examples: Vec<NormalizedIntentExample>,
    phrase_rules: Vec<CompiledPhraseRule>,
    token_rules: Vec<CompiledTokenRule>,
}

impl KeywordIntentEngine {
    pub fn new(
        capability_ids: impl IntoIterator<Item = String>,
        examples: impl IntoIterator<Item = IntentExample>,
    ) -> Result<Self, KeywordIntentEngineError> {
        let capability_ids = capability_ids.into_iter().collect::<BTreeSet<_>>();

        if capability_ids.is_empty() {
            return Err(KeywordIntentEngineError::EmptyCapabilityCatalog);
        }

        for capability_id in rule_capability_ids() {
            if !capability_ids.contains(capability_id) {
                return Err(KeywordIntentEngineError::UnknownRuleCapability {
                    capability_id: capability_id.to_string(),
                });
            }
        }

        let examples = examples.into_iter().collect::<Vec<_>>();

        for example in &examples {
            if !capability_ids.contains(&example.capability_id) {
                return Err(KeywordIntentEngineError::UnknownExampleCapability {
                    capability_id: example.capability_id.clone(),
                    example_id: example.id.clone(),
                });
            }
        }

        Ok(Self {
            examples: examples
                .into_iter()
                .map(NormalizedIntentExample::from_example)
                .collect(),
            phrase_rules: compile_phrase_rules(),
            token_rules: compile_token_rules(),
        })
    }

    pub fn classify(&self, query: &NormalizedQuery) -> IntentClassification {
        if query.normalized.is_empty() {
            return IntentClassification::unknown(0.0, Vec::new());
        }

        let mut scores = BTreeMap::<String, CapabilityScore>::new();

        self.score_examples(query, &mut scores);
        self.score_phrase_rules(query, &mut scores);
        self.score_token_rules(query, &mut scores);

        let mut candidates = scores
            .into_iter()
            .map(|(capability_id, score)| IntentCandidate {
                capability_id,
                confidence: round_confidence(score.score.min(MAX_CONFIDENCE)),
                matches: sorted_matches(score.matches),
            })
            .collect::<Vec<_>>();

        candidates.sort_by(compare_candidates);

        let Some(primary) = candidates.first() else {
            return IntentClassification::unknown(0.0, Vec::new());
        };

        if primary.confidence < UNKNOWN_CONFIDENCE_THRESHOLD {
            return IntentClassification::unknown(primary.confidence, primary.matches.clone());
        }

        let alternatives = candidates
            .iter()
            .skip(1)
            .filter(|candidate| candidate.confidence >= ALTERNATIVE_CONFIDENCE_THRESHOLD)
            .take(MAX_ALTERNATIVES)
            .map(|candidate| IntentAlternative {
                capability_id: candidate.capability_id.clone(),
                confidence: candidate.confidence,
            })
            .collect();

        IntentClassification {
            status: IntentClassificationStatus::Matched,
            capability_id: Some(primary.capability_id.clone()),
            confidence: primary.confidence,
            alternatives,
            method: KEYWORD_INTENT_METHOD.to_string(),
            matches: primary.matches.clone(),
        }
    }

    fn score_examples(
        &self,
        query: &NormalizedQuery,
        scores: &mut BTreeMap<String, CapabilityScore>,
    ) {
        let query_tokens = meaningful_token_set(&query.tokens);

        for example in &self.examples {
            if !languages_are_compatible(query.language, example.language) {
                continue;
            }

            if query.normalized == example.normalized {
                add_score(
                    scores,
                    &example.capability_id,
                    0.95,
                    IntentMatchKind::ExactExample,
                    example.text.clone(),
                );
                continue;
            }

            if query_tokens.len() < 2 || example.meaningful_tokens.len() < 2 {
                continue;
            }

            let overlap_count = query_tokens
                .intersection(&example.meaningful_tokens)
                .count();

            if overlap_count < 2 {
                continue;
            }

            let denominator = query_tokens.len().min(example.meaningful_tokens.len()) as f64;
            let overlap_ratio = overlap_count as f64 / denominator;

            if overlap_ratio < 0.50 {
                continue;
            }

            let score = 0.30 + (overlap_ratio * 0.22);

            add_score(
                scores,
                &example.capability_id,
                score,
                IntentMatchKind::ExampleOverlap,
                example.text.clone(),
            );
        }
    }

    fn score_phrase_rules(
        &self,
        query: &NormalizedQuery,
        scores: &mut BTreeMap<String, CapabilityScore>,
    ) {
        for rule in &self.phrase_rules {
            if contains_normalized_phrase(&query.normalized, &rule.phrase) {
                add_score(
                    scores,
                    rule.capability_id,
                    rule.score,
                    IntentMatchKind::Phrase,
                    rule.label.to_string(),
                );
            }
        }
    }

    fn score_token_rules(
        &self,
        query: &NormalizedQuery,
        scores: &mut BTreeMap<String, CapabilityScore>,
    ) {
        for rule in &self.token_rules {
            if rule
                .required
                .iter()
                .all(|pattern| pattern.matches(&query.tokens))
            {
                add_score(
                    scores,
                    rule.capability_id,
                    rule.score,
                    IntentMatchKind::TokenSet,
                    rule.label.to_string(),
                );
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentClassification {
    pub status: IntentClassificationStatus,
    pub capability_id: Option<String>,
    pub confidence: f64,
    pub alternatives: Vec<IntentAlternative>,
    pub method: String,
    pub matches: Vec<IntentMatch>,
}

impl IntentClassification {
    fn unknown(confidence: f64, matches: Vec<IntentMatch>) -> Self {
        Self {
            status: IntentClassificationStatus::Unknown,
            capability_id: None,
            confidence,
            alternatives: Vec::new(),
            method: KEYWORD_INTENT_METHOD.to_string(),
            matches,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntentClassificationStatus {
    Matched,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentAlternative {
    pub capability_id: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentMatch {
    pub capability_id: String,
    pub kind: IntentMatchKind,
    pub value: String,
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntentMatchKind {
    ExactExample,
    Phrase,
    TokenSet,
    ExampleOverlap,
    LocalModel,
    SemanticSimilarity,
    SemanticShortlistResolver,
}

#[derive(Debug, Clone)]
struct NormalizedIntentExample {
    capability_id: String,
    text: String,
    normalized: String,
    language: QueryLanguage,
    meaningful_tokens: HashSet<String>,
}

impl NormalizedIntentExample {
    fn from_example(example: IntentExample) -> Self {
        let normalized = normalize_query(&example.text);

        Self {
            capability_id: example.capability_id,
            text: example.text,
            normalized: normalized.normalized,
            language: language_from_code(&example.language),
            meaningful_tokens: meaningful_token_set(&normalized.tokens),
        }
    }
}

#[derive(Debug, Clone)]
struct CompiledPhraseRule {
    capability_id: &'static str,
    phrase: String,
    score: f64,
    label: &'static str,
}

#[derive(Debug, Clone)]
struct CompiledTokenRule {
    capability_id: &'static str,
    required: Vec<TokenPattern>,
    score: f64,
    label: &'static str,
}

#[derive(Debug, Clone)]
enum TokenPattern {
    Exact(String),
    Prefix(String),
}

impl TokenPattern {
    fn from_spec(spec: &str) -> Self {
        if let Some(prefix) = spec.strip_suffix('*') {
            Self::Prefix(prefix.to_string())
        } else {
            Self::Exact(spec.to_string())
        }
    }

    fn matches(&self, tokens: &[String]) -> bool {
        match self {
            Self::Exact(expected) => tokens.iter().any(|token| token == expected),
            Self::Prefix(prefix) => tokens.iter().any(|token| token.starts_with(prefix)),
        }
    }
}

#[derive(Debug)]
struct CapabilityScore {
    score: f64,
    matches: Vec<IntentMatch>,
}

#[derive(Debug)]
struct IntentCandidate {
    capability_id: String,
    confidence: f64,
    matches: Vec<IntentMatch>,
}

#[derive(Debug, Clone, Copy)]
struct PhraseRuleSpec {
    capability_id: &'static str,
    phrase: &'static str,
    score: f64,
    label: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct TokenRuleSpec {
    capability_id: &'static str,
    required: &'static [&'static str],
    score: f64,
    label: &'static str,
}

fn compile_phrase_rules() -> Vec<CompiledPhraseRule> {
    PHRASE_RULE_SPECS
        .iter()
        .map(|rule| CompiledPhraseRule {
            capability_id: rule.capability_id,
            phrase: normalize_query(rule.phrase).normalized,
            score: rule.score,
            label: rule.label,
        })
        .collect()
}

fn compile_token_rules() -> Vec<CompiledTokenRule> {
    TOKEN_RULE_SPECS
        .iter()
        .map(|rule| CompiledTokenRule {
            capability_id: rule.capability_id,
            required: rule
                .required
                .iter()
                .map(|pattern| TokenPattern::from_spec(pattern))
                .collect(),
            score: rule.score,
            label: rule.label,
        })
        .collect()
}

fn rule_capability_ids() -> BTreeSet<&'static str> {
    PHRASE_RULE_SPECS
        .iter()
        .map(|rule| rule.capability_id)
        .chain(TOKEN_RULE_SPECS.iter().map(|rule| rule.capability_id))
        .collect()
}

fn add_score(
    scores: &mut BTreeMap<String, CapabilityScore>,
    capability_id: &str,
    score: f64,
    kind: IntentMatchKind,
    value: String,
) {
    let score = round_confidence(score);
    let capability_score =
        scores
            .entry(capability_id.to_string())
            .or_insert_with(|| CapabilityScore {
                score: 0.0,
                matches: Vec::new(),
            });

    capability_score.score += score;
    capability_score.matches.push(IntentMatch {
        capability_id: capability_id.to_string(),
        kind,
        value,
        score,
    });
}

fn sorted_matches(mut matches: Vec<IntentMatch>) -> Vec<IntentMatch> {
    matches.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.capability_id.cmp(&right.capability_id))
            .then_with(|| format!("{:?}", left.kind).cmp(&format!("{:?}", right.kind)))
            .then_with(|| left.value.cmp(&right.value))
    });

    matches
}

fn compare_candidates(left: &IntentCandidate, right: &IntentCandidate) -> std::cmp::Ordering {
    right
        .confidence
        .partial_cmp(&left.confidence)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| left.capability_id.cmp(&right.capability_id))
}

fn round_confidence(confidence: f64) -> f64 {
    ((confidence.min(MAX_CONFIDENCE) * 1000.0).round()) / 1000.0
}

fn contains_normalized_phrase(text: &str, phrase: &str) -> bool {
    if text == phrase {
        return true;
    }

    let padded_text = format!(" {text} ");
    let padded_phrase = format!(" {phrase} ");

    padded_text.contains(&padded_phrase)
}

fn language_from_code(language: &str) -> QueryLanguage {
    match language {
        "en" => QueryLanguage::English,
        "uk" => QueryLanguage::Ukrainian,
        _ => QueryLanguage::Unknown,
    }
}

fn languages_are_compatible(
    query_language: QueryLanguage,
    example_language: QueryLanguage,
) -> bool {
    query_language == QueryLanguage::Unknown
        || example_language == QueryLanguage::Unknown
        || query_language == example_language
}

fn meaningful_token_set(tokens: &[String]) -> HashSet<String> {
    tokens
        .iter()
        .filter(|token| token.len() > 1)
        .filter(|token| !EXAMPLE_OVERLAP_IGNORED_TOKENS.contains(&token.as_str()))
        .cloned()
        .collect()
}

const PHRASE_RULE_SPECS: &[PhraseRuleSpec] = &[
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "screenshot",
        score: 0.82,
        label: "screenshot",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "screen shot",
        score: 0.82,
        label: "screen shot",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "still image",
        score: 0.70,
        label: "still image",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "знімок екрана",
        score: 0.85,
        label: "знімок екрана",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "скриншот",
        score: 0.85,
        label: "скриншот",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "скріншот",
        score: 0.85,
        label: "скріншот",
    },
    PhraseRuleSpec {
        capability_id: "screen.capture",
        phrase: "скрін",
        score: 0.78,
        label: "скрін",
    },
    PhraseRuleSpec {
        capability_id: "screen.record",
        phrase: "screen recording",
        score: 0.84,
        label: "screen recording",
    },
    PhraseRuleSpec {
        capability_id: "screen.record",
        phrase: "as a recording",
        score: 0.78,
        label: "as a recording",
    },
    PhraseRuleSpec {
        capability_id: "screen.record",
        phrase: "video of this app window",
        score: 0.80,
        label: "video of app window",
    },
    PhraseRuleSpec {
        capability_id: "screen.record",
        phrase: "запис екрана",
        score: 0.86,
        label: "запис екрана",
    },
    PhraseRuleSpec {
        capability_id: "screen.record",
        phrase: "відеозапис",
        score: 0.82,
        label: "відеозапис",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "extract text",
        score: 0.84,
        label: "extract text",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "read the text",
        score: 0.78,
        label: "read text",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "selectable text",
        score: 0.76,
        label: "selectable text",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "recognize text",
        score: 0.84,
        label: "recognize text",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "розпізнати текст",
        score: 0.86,
        label: "розпізнати текст",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "прочитай текст",
        score: 0.78,
        label: "прочитай текст",
    },
    PhraseRuleSpec {
        capability_id: "image.ocr",
        phrase: "скан сторінки на текст",
        score: 0.78,
        label: "скан у текст",
    },
    PhraseRuleSpec {
        capability_id: "image.resize",
        phrase: "resize this image",
        score: 0.84,
        label: "resize image",
    },
    PhraseRuleSpec {
        capability_id: "image.resize",
        phrase: "change the size",
        score: 0.80,
        label: "change size",
    },
    PhraseRuleSpec {
        capability_id: "image.resize",
        phrase: "width and height",
        score: 0.80,
        label: "width and height",
    },
    PhraseRuleSpec {
        capability_id: "image.resize",
        phrase: "змінити розмір",
        score: 0.86,
        label: "змінити розмір",
    },
    PhraseRuleSpec {
        capability_id: "image.resize",
        phrase: "меншого розміру",
        score: 0.74,
        label: "менший розмір",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "different format",
        score: 0.78,
        label: "different format",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "another format",
        score: 0.78,
        label: "another format",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "exported as png",
        score: 0.80,
        label: "export image format",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "png as a jpeg",
        score: 0.86,
        label: "png to jpeg",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "змінити формат",
        score: 0.84,
        label: "змінити формат",
    },
    PhraseRuleSpec {
        capability_id: "image.convert",
        phrase: "іншому форматі",
        score: 0.78,
        label: "інший формат",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "compress video",
        score: 0.84,
        label: "compress video",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "too heavy to send",
        score: 0.78,
        label: "too heavy",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "smaller copy",
        score: 0.74,
        label: "smaller copy",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "file size",
        score: 0.44,
        label: "file size",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "стиснути відео",
        score: 0.86,
        label: "стиснути відео",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "зменшити розмір відео",
        score: 0.86,
        label: "зменшити розмір відео",
    },
    PhraseRuleSpec {
        capability_id: "video.compress",
        phrase: "займало менше місця",
        score: 0.76,
        label: "менше місця",
    },
    PhraseRuleSpec {
        capability_id: "video.convert",
        phrase: "convert video",
        score: 0.84,
        label: "convert video",
    },
    PhraseRuleSpec {
        capability_id: "video.convert",
        phrase: "another file type",
        score: 0.76,
        label: "another file type",
    },
    PhraseRuleSpec {
        capability_id: "video.convert",
        phrase: "playable as avi",
        score: 0.82,
        label: "playable avi",
    },
    PhraseRuleSpec {
        capability_id: "video.convert",
        phrase: "конвертувати відео",
        score: 0.86,
        label: "конвертувати відео",
    },
    PhraseRuleSpec {
        capability_id: "video.convert",
        phrase: "формат відеофайлу",
        score: 0.90,
        label: "формат відеофайлу",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "merge pdf",
        score: 0.86,
        label: "merge pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "combine several",
        score: 0.76,
        label: "combine several",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "one document",
        score: 0.72,
        label: "one document",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "single pdf",
        score: 0.72,
        label: "single pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "об'єднати pdf",
        score: 0.86,
        label: "об'єднати pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.merge",
        phrase: "один pdf",
        score: 0.74,
        label: "один pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "split pdf",
        score: 0.86,
        label: "split pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "extract pages",
        score: 0.82,
        label: "extract pages",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "separate file",
        score: 0.72,
        label: "separate file",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "page ranges",
        score: 0.78,
        label: "page ranges",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "page range",
        score: 0.76,
        label: "page range",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "розділити pdf",
        score: 0.86,
        label: "розділити pdf",
    },
    PhraseRuleSpec {
        capability_id: "pdf.split",
        phrase: "діапазонами сторінок",
        score: 0.78,
        label: "діапазони сторінок",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "batch rename",
        score: 0.86,
        label: "batch rename",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "bulk rename",
        score: 0.86,
        label: "bulk rename",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "rename many",
        score: 0.82,
        label: "rename many",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "same pattern",
        score: 0.72,
        label: "same pattern",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "масово перейменувати",
        score: 0.88,
        label: "масово перейменувати",
    },
    PhraseRuleSpec {
        capability_id: "files.batch_rename",
        phrase: "за одним шаблоном",
        score: 0.74,
        label: "шаблон назв",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "zip this",
        score: 0.84,
        label: "zip",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "unpack",
        score: 0.80,
        label: "unpack",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "extract the contents",
        score: 0.78,
        label: "extract contents",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "compressed file",
        score: 0.76,
        label: "compressed file",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "розпакувати",
        score: 0.84,
        label: "розпакувати",
    },
    PhraseRuleSpec {
        capability_id: "files.archive",
        phrase: "заархівувати",
        score: 0.84,
        label: "заархівувати",
    },
    PhraseRuleSpec {
        capability_id: "system.info",
        phrase: "system information",
        score: 0.86,
        label: "system information",
    },
    PhraseRuleSpec {
        capability_id: "system.info",
        phrase: "operating system information",
        score: 0.88,
        label: "operating system information",
    },
    PhraseRuleSpec {
        capability_id: "system.info",
        phrase: "system specs",
        score: 0.84,
        label: "system specs",
    },
    PhraseRuleSpec {
        capability_id: "system.info",
        phrase: "інформацію про систему",
        score: 0.88,
        label: "інформацію про систему",
    },
    PhraseRuleSpec {
        capability_id: "system.info",
        phrase: "параметри системи",
        score: 0.82,
        label: "параметри системи",
    },
];

const TOKEN_RULE_SPECS: &[TokenRuleSpec] = &[
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["grab", "screen", "imag*"],
        score: 0.76,
        label: "grab screen image",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["save", "screen", "imag*"],
        score: 0.74,
        label: "save screen image",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["pictur*", "desktop"],
        score: 0.72,
        label: "picture desktop",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["captur*", "screen"],
        score: 0.70,
        label: "capture screen",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["snap", "screen"],
        score: 0.70,
        label: "snap screen",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["збереж*", "екран*", "картин*"],
        score: 0.76,
        label: "зберегти екран як картинку",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["сфотограф*", "екран*"],
        score: 0.78,
        label: "сфотографувати екран",
    },
    TokenRuleSpec {
        capability_id: "screen.capture",
        required: &["захоп*", "екран*"],
        score: 0.72,
        label: "захопити екран",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["record", "screen"],
        score: 0.76,
        label: "record screen",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["record", "display"],
        score: 0.72,
        label: "record display",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["video", "window"],
        score: 0.70,
        label: "video window",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["film", "screen"],
        score: 0.74,
        label: "film screen",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["запис*", "екран*"],
        score: 0.78,
        label: "записати екран",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["запис*", "диспле*"],
        score: 0.74,
        label: "записати дисплей",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["запиш*", "диспле*"],
        score: 0.74,
        label: "запиши дисплей",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["запис*", "відео"],
        score: 0.72,
        label: "записати відео",
    },
    TokenRuleSpec {
        capability_id: "screen.record",
        required: &["зня*", "екран*"],
        score: 0.72,
        label: "зняти екран",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["text", "photo"],
        score: 0.76,
        label: "text photo",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["text", "imag*"],
        score: 0.76,
        label: "text image",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["scan", "text"],
        score: 0.76,
        label: "scan text",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["word", "imag*"],
        score: 0.70,
        label: "words image",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["receipt", "text"],
        score: 0.74,
        label: "receipt text",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["текст", "фото"],
        score: 0.76,
        label: "текст на фото",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["текст", "зображен*"],
        score: 0.76,
        label: "текст із зображення",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["слова", "картин*"],
        score: 0.72,
        label: "слова з картинки",
    },
    TokenRuleSpec {
        capability_id: "image.ocr",
        required: &["напис", "зображен*"],
        score: 0.74,
        label: "напис на зображенні",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["imag*", "pixel"],
        score: 0.74,
        label: "image pixels",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["photo", "dimens*"],
        score: 0.76,
        label: "photo dimensions",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["scale", "pictur*"],
        score: 0.74,
        label: "scale picture",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["width", "height"],
        score: 0.76,
        label: "width height",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["зменш*", "розмір*", "фото*"],
        score: 0.78,
        label: "зменшити розміри фото",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["зменш*", "розмір*", "зображен*"],
        score: 0.78,
        label: "зменшити розмір зображення",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["піксел*", "картин*"],
        score: 0.76,
        label: "картинка у пікселях",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["ширин*", "висот*"],
        score: 0.76,
        label: "ширина висота",
    },
    TokenRuleSpec {
        capability_id: "image.resize",
        required: &["масштаб*", "зображен*"],
        score: 0.78,
        label: "масштабувати зображення",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["png", "jpeg"],
        score: 0.82,
        label: "png jpeg",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["png", "jpg"],
        score: 0.82,
        label: "png jpg",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["heic", "jpg"],
        score: 0.82,
        label: "heic jpg",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["imag*", "webp"],
        score: 0.78,
        label: "image webp",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["photo", "format"],
        score: 0.70,
        label: "photo format",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["export", "png"],
        score: 0.76,
        label: "export png",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["heic", "фото", "jpg"],
        score: 0.82,
        label: "heic фото jpg",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["формат", "картин*"],
        score: 0.78,
        label: "формат картинки",
    },
    TokenRuleSpec {
        capability_id: "image.convert",
        required: &["експорт*", "png"],
        score: 0.76,
        label: "експортувати png",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["compress", "video"],
        score: 0.70,
        label: "compress video tokens",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["reduc*", "mp4"],
        score: 0.74,
        label: "reduce mp4",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["smaller", "movi*"],
        score: 0.72,
        label: "smaller movie",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["footag*", "upload"],
        score: 0.70,
        label: "footage upload",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["video", "size"],
        score: 0.72,
        label: "video size",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["відео", "завелик*"],
        score: 0.78,
        label: "відео завелике",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["стисн*", "ролик*"],
        score: 0.78,
        label: "стиснути ролик",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["менш*", "коп*", "відеофайл*"],
        score: 0.74,
        label: "менша копія відеофайлу",
    },
    TokenRuleSpec {
        capability_id: "video.compress",
        required: &["зменш*", "ваг*", "mp4"],
        score: 0.76,
        label: "зменшити вагу mp4",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["convert", "video"],
        score: 0.70,
        label: "convert video tokens",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["mov", "mp4"],
        score: 0.82,
        label: "mov mp4",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["clip", "webm"],
        score: 0.78,
        label: "clip webm",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["record", "avi"],
        score: 0.78,
        label: "recording avi",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["footag*", "mp4"],
        score: 0.74,
        label: "footage mp4",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["перетвор*", "mov", "mp4"],
        score: 0.82,
        label: "перетворити mov mp4",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["перетвор*", "відео", "формат"],
        score: 0.82,
        label: "перетворити відео формат",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["кліп", "webm"],
        score: 0.78,
        label: "кліп webm",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["запис", "avi"],
        score: 0.78,
        label: "запис avi",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["формат", "відеофайл*"],
        score: 0.86,
        label: "формат відеофайлу",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["конверт*", "відео", "mp4"],
        score: 0.86,
        label: "конвертувати відео mp4",
    },
    TokenRuleSpec {
        capability_id: "video.convert",
        required: &["конверт*", "відео"],
        score: 0.78,
        label: "конвертувати відео",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["combin*", "pdf*"],
        score: 0.78,
        label: "combine pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["merg*", "pdf*"],
        score: 0.84,
        label: "merge pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["pdf", "one", "document"],
        score: 0.78,
        label: "pdf one document",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["join", "page", "pdf"],
        score: 0.76,
        label: "join pages pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["append", "pdf"],
        score: 0.76,
        label: "append pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["separ", "file", "pdf"],
        score: 0.70,
        label: "separate files to pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["зібр*", "pdf", "один"],
        score: 0.78,
        label: "зібрати pdf в один",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["склас*", "сторін*", "pdf"],
        score: 0.76,
        label: "скласти сторінки pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["додати", "pdf", "після"],
        score: 0.76,
        label: "додати pdf після",
    },
    TokenRuleSpec {
        capability_id: "pdf.merge",
        required: &["об'єдн*", "pdf"],
        score: 0.84,
        label: "об'єднати pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["extract", "page", "pdf"],
        score: 0.82,
        label: "extract pages pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["section", "pdf", "separ"],
        score: 0.76,
        label: "section separate pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["break", "pdf"],
        score: 0.76,
        label: "break pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["pull", "page", "pdf"],
        score: 0.78,
        label: "pull page pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["separ", "pdf", "page"],
        score: 0.78,
        label: "separate pdf pages",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["витяг*", "сторін*", "pdf"],
        score: 0.82,
        label: "витягнути сторінки pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["зберег*", "частин*", "pdf"],
        score: 0.76,
        label: "зберегти частину pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["розбит*", "pdf"],
        score: 0.78,
        label: "розбити pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["поділ*", "pdf"],
        score: 0.78,
        label: "поділити pdf",
    },
    TokenRuleSpec {
        capability_id: "pdf.split",
        required: &["дістат*", "сторін*", "pdf"],
        score: 0.78,
        label: "дістати сторінку pdf",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["renam*", "pattern"],
        score: 0.78,
        label: "rename pattern",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["number", "file"],
        score: 0.74,
        label: "number files",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["name", "document"],
        score: 0.70,
        label: "document names",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["date", "prefix", "file"],
        score: 0.78,
        label: "date prefix files",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["переймен*", "шаблон*"],
        score: 0.78,
        label: "перейменувати шаблон",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["переймен*", "багато", "файл*"],
        score: 0.80,
        label: "перейменувати багато файлів",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["пронумер*", "файл*"],
        score: 0.76,
        label: "пронумерувати файли",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["назв*", "документ*"],
        score: 0.72,
        label: "назви документів",
    },
    TokenRuleSpec {
        capability_id: "files.batch_rename",
        required: &["дат*", "початок", "файл*"],
        score: 0.78,
        label: "дата на початок файлів",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["zip", "folder"],
        score: 0.82,
        label: "zip folder",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["archiv*", "download"],
        score: 0.74,
        label: "downloaded archive",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["compress", "document"],
        score: 0.74,
        label: "compressed documents",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["7z", "file"],
        score: 0.78,
        label: "7z file",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["archiv*", "file"],
        score: 0.72,
        label: "archive files",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["zip", "документ*"],
        score: 0.82,
        label: "zip документи",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["архів", "файл*"],
        score: 0.72,
        label: "архів файлів",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["створ*", "архів*"],
        score: 0.80,
        label: "створити архів",
    },
    TokenRuleSpec {
        capability_id: "files.archive",
        required: &["витяг*", "вміст", "7z"],
        score: 0.78,
        label: "витягнути вміст 7z",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["detail", "comput*"],
        score: 0.76,
        label: "computer details",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["maco*", "version", "hardwar*"],
        score: 0.82,
        label: "macos hardware",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["processor", "memori"],
        score: 0.82,
        label: "processor memory",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["local", "system", "spec"],
        score: 0.82,
        label: "local system specs",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["відом*", "комп'ютер"],
        score: 0.76,
        label: "відомості про комп'ютер",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["верс*", "macos", "характерист*"],
        score: 0.82,
        label: "версія macos характеристики",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["процесор", "пам'ят*"],
        score: 0.82,
        label: "процесор пам'ять",
    },
    TokenRuleSpec {
        capability_id: "system.info",
        required: &["операційн*", "систем*"],
        score: 0.82,
        label: "операційна система",
    },
];

const EXAMPLE_OVERLAP_IGNORED_TOKENS: &[&str] = &[
    "a",
    "about",
    "all",
    "an",
    "and",
    "another",
    "as",
    "at",
    "can",
    "file",
    "for",
    "from",
    "how",
    "i",
    "image",
    "in",
    "into",
    "is",
    "local",
    "many",
    "my",
    "of",
    "or",
    "pdf",
    "screen",
    "system",
    "text",
    "the",
    "thi",
    "this",
    "to",
    "video",
    "view",
    "what",
    "with",
    "як",
    "або",
    "багато",
    "багатьох",
    "в",
    "відео",
    "екран",
    "екрана",
    "з",
    "зображення",
    "і",
    "інший",
    "інформацію",
    "на",
    "одразу",
    "потрібно",
    "про",
    "систему",
    "текст",
    "у",
    "файл",
    "файли",
    "файлів",
    "це",
    "цей",
    "цю",
];

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use serde::Deserialize;

    use super::*;
    use crate::database::{seed_initial_data, DatabaseResult, Repository};

    const DATASET_JSON: &str = include_str!("../../evaluation/intent-dataset/queries.json");

    #[test]
    fn classifies_every_supported_capability_in_english_and_ukrainian() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let cases = [
            ("Take a screenshot of the active window", "screen.capture"),
            ("Зроби скрін активного вікна", "screen.capture"),
            ("Record my screen for a tutorial", "screen.record"),
            ("Записати відео з екрана", "screen.record"),
            ("Extract text from this photo", "image.ocr"),
            ("Розпізнати текст на фото", "image.ocr"),
            ("Resize this image to 800 pixels", "image.resize"),
            ("Зменшити розмір фото", "image.resize"),
            ("Save this HEIC picture as JPG", "image.convert"),
            ("Змінити формат зображення на WebP", "image.convert"),
            ("Compress this video before upload", "video.compress"),
            ("Стиснути відео перед надсиланням", "video.compress"),
            ("Convert this MOV video to MP4", "video.convert"),
            ("Конвертувати відео у MP4", "video.convert"),
            ("Combine these PDFs into one file", "pdf.merge"),
            ("Об'єднати кілька PDF в один файл", "pdf.merge"),
            ("Extract pages from this PDF", "pdf.split"),
            ("Витягнути сторінки з PDF", "pdf.split"),
            ("Bulk rename these files", "files.batch_rename"),
            ("Масово перейменувати файли", "files.batch_rename"),
            ("Unpack this zip archive", "files.archive"),
            ("Розпакувати zip архів", "files.archive"),
            ("Show operating system information", "system.info"),
            ("Показати інформацію про систему", "system.info"),
        ];

        for (query, expected_capability_id) in cases {
            assert_classifies(&engine, query, expected_capability_id);
        }

        Ok(())
    }

    #[test]
    fn classifies_common_ukrainian_mvp_phrasing() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let cases = [
            ("зробити скріншот", "screen.capture"),
            ("зняти скріншот", "screen.capture"),
            ("записати екран", "screen.record"),
            ("витягнути текст із фото", "image.ocr"),
            ("зменшити розмір зображення", "image.resize"),
            ("перетворити png у jpg", "image.convert"),
            ("стиснути відео", "video.compress"),
            ("перетворити відео в інший формат", "video.convert"),
            ("об'єднати pdf", "pdf.merge"),
            ("розділити pdf", "pdf.split"),
            ("перейменувати багато файлів", "files.batch_rename"),
            ("створити архів", "files.archive"),
            ("показати інформацію про систему", "system.info"),
        ];

        for (query, expected_capability_id) in cases {
            assert_classifies(&engine, query, expected_capability_id);
        }

        Ok(())
    }

    #[test]
    fn returns_unknown_for_unrelated_query() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let result = classify_raw(&engine, "What should I cook tonight?");

        assert_eq!(result.status, IntentClassificationStatus::Unknown);
        assert_eq!(result.capability_id, None);
        assert_eq!(result.confidence, 0.0);

        Ok(())
    }

    #[test]
    fn weak_generic_tokens_do_not_classify() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        for query in [
            "video",
            "pdf file",
            "екран",
            "архів",
            "відео",
            "pdf",
            "файли",
            "файл",
        ] {
            let result = classify_raw(&engine, query);

            assert_eq!(result.status, IntentClassificationStatus::Unknown);
            assert_eq!(result.capability_id, None);
        }

        Ok(())
    }

    #[test]
    fn ukrainian_conflict_cases_remain_specific() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        assert_classifies(&engine, "зняти скріншот", "screen.capture");
        assert_classifies(&engine, "записати екран", "screen.record");
        assert_classifies(&engine, "зменшити розмір зображення", "image.resize");
        assert_classifies(&engine, "перетворити png у jpg", "image.convert");
        assert_classifies(&engine, "стиснути відео", "video.compress");
        assert_classifies(&engine, "перетворити відео в інший формат", "video.convert");
        assert_classifies(&engine, "об'єднати pdf", "pdf.merge");
        assert_classifies(&engine, "розділити pdf", "pdf.split");

        Ok(())
    }

    #[test]
    fn resolves_compress_and_convert_conflicts() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        assert_classifies(
            &engine,
            "Lower the video file size without changing format",
            "video.compress",
        );
        assert_classifies(&engine, "Convert this video to MP4", "video.convert");

        Ok(())
    }

    #[test]
    fn resolves_resize_and_convert_conflicts() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        assert_classifies(
            &engine,
            "Change the size of this PNG without changing format",
            "image.resize",
        );
        assert_classifies(
            &engine,
            "Save this PNG as JPEG without resizing",
            "image.convert",
        );

        Ok(())
    }

    #[test]
    fn resolves_merge_and_split_conflicts() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        assert_classifies(&engine, "Merge two PDFs into one report", "pdf.merge");
        assert_classifies(&engine, "Split this PDF by page range", "pdf.split");

        Ok(())
    }

    #[test]
    fn resolves_capture_and_record_conflicts() -> DatabaseResult<()> {
        let engine = seeded_engine()?;

        assert_classifies(
            &engine,
            "Capture the screen as a still image",
            "screen.capture",
        );
        assert_classifies(
            &engine,
            "Capture the screen as a recording",
            "screen.record",
        );

        Ok(())
    }

    #[test]
    fn alternatives_are_sorted_and_exclude_primary() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let result = classify_raw(&engine, "Compress and convert this video");

        assert_eq!(result.capability_id.as_deref(), Some("video.compress"));
        assert_eq!(result.alternatives.len(), 1);
        assert_eq!(result.alternatives[0].capability_id, "video.convert");
        assert!(result.confidence >= result.alternatives[0].confidence);

        Ok(())
    }

    #[test]
    fn confidence_is_deterministic() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let first = classify_raw(&engine, "Compress this video before upload");
        let second = classify_raw(&engine, "Compress this video before upload");

        assert_eq!(first.confidence, second.confidence);
        assert_eq!(first, second);

        Ok(())
    }

    #[test]
    fn ukrainian_apostrophe_and_case_variants_match() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let first = classify_raw(&engine, "ОБ’ЄДНАТИ PDF ФАЙЛИ");
        let second = classify_raw(&engine, "об'єднати pdf файли");

        assert_eq!(first.capability_id, Some("pdf.merge".to_string()));
        assert_eq!(second.capability_id, first.capability_id);
        assert_eq!(second.confidence, first.confidence);

        Ok(())
    }

    #[test]
    fn repeated_classification_of_same_normalized_input_is_deterministic() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        let normalized = normalize_query("Extract pages from this PDF");
        let first = engine.classify(&normalized);
        let second = engine.classify(&normalized);

        assert_eq!(first, second);

        Ok(())
    }

    #[test]
    fn rules_reference_only_seeded_capabilities() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        let seeded_capability_ids = repository
            .list_capabilities()?
            .into_iter()
            .map(|capability| capability.id)
            .collect::<HashSet<_>>();

        for capability_id in rule_capability_ids() {
            assert!(
                seeded_capability_ids.contains(capability_id),
                "keyword rule references unknown capability {capability_id}"
            );
        }

        Ok(())
    }

    #[test]
    fn loads_examples_from_seeded_repository() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        let examples = repository.list_capability_examples()?;

        assert_eq!(examples.len(), 24);
        assert!(examples
            .iter()
            .any(|example| example.capability_id == "video.compress" && example.language == "uk"));

        Ok(())
    }

    #[test]
    fn keyword_intent_engine_evaluation_dataset_report() -> DatabaseResult<()> {
        let engine = seeded_engine()?;
        // The `intent-doc-*` records (Phase 2a §2.5) are additions to the
        // original, immutable 120-query supported set this report's exact
        // totals lock down; see `evaluation/intent-dataset/README.md`.
        let records = serde_json::from_str::<Vec<IntentDatasetRecord>>(DATASET_JSON)?
            .into_iter()
            .filter(|record| !record.id.starts_with("intent-doc-"))
            .collect::<Vec<_>>();
        let report = evaluate_dataset(&engine, &records);

        println!("{}", report.render());

        assert_eq!(report.total, 120);
        assert_eq!(
            report.by_language.get("en").map(|count| count.total),
            Some(60)
        );
        assert_eq!(
            report.by_language.get("uk").map(|count| count.total),
            Some(60)
        );

        Ok(())
    }

    fn assert_classifies(engine: &KeywordIntentEngine, query: &str, expected_capability_id: &str) {
        let result = classify_raw(engine, query);

        assert_eq!(
            result.capability_id.as_deref(),
            Some(expected_capability_id),
            "query '{query}' should classify as {expected_capability_id}; got {result:?}"
        );
        assert_eq!(result.status, IntentClassificationStatus::Matched);
        assert!(result.confidence >= UNKNOWN_CONFIDENCE_THRESHOLD);
    }

    fn classify_raw(engine: &KeywordIntentEngine, query: &str) -> IntentClassification {
        let normalized = normalize_query(query);

        engine.classify(&normalized)
    }

    fn seeded_engine() -> DatabaseResult<KeywordIntentEngine> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        let capability_ids = repository
            .list_capabilities()?
            .into_iter()
            .map(|capability| capability.id)
            .collect::<Vec<_>>();
        let examples = repository
            .list_capability_examples()?
            .into_iter()
            .map(IntentExample::from_capability_example_record)
            .collect::<Vec<_>>();

        Ok(KeywordIntentEngine::new(capability_ids, examples)?)
    }

    /// `capability_id` is `None` for the Phase 2a §2.5 document-match
    /// regression additions (e.g. `мікрофон`), which have no capability in
    /// the seeded catalog by design -- see
    /// `evaluation/intent-dataset/README.md`.
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct IntentDatasetRecord {
        id: String,
        language: String,
        query: String,
        capability_id: Option<String>,
        #[allow(dead_code)]
        expected_application_identifier: Option<String>,
    }

    #[derive(Debug, Default)]
    struct EvaluationCount {
        total: usize,
        correct: usize,
    }

    impl EvaluationCount {
        fn record(&mut self, correct: bool) {
            self.total += 1;
            if correct {
                self.correct += 1;
            }
        }

        fn accuracy(&self) -> f64 {
            if self.total == 0 {
                0.0
            } else {
                self.correct as f64 / self.total as f64
            }
        }
    }

    #[derive(Debug)]
    struct EvaluationMiss {
        id: String,
        language: String,
        expected: String,
        actual: String,
        query: String,
    }

    #[derive(Debug, Default)]
    struct EvaluationReport {
        total: usize,
        correct: usize,
        by_language: BTreeMap<String, EvaluationCount>,
        by_capability: BTreeMap<String, EvaluationCount>,
        confusions: BTreeMap<(String, String), usize>,
        misses: Vec<EvaluationMiss>,
    }

    impl EvaluationReport {
        fn record(&mut self, record: &IntentDatasetRecord, actual: Option<&str>) {
            let actual = actual.unwrap_or("unknown");
            // `evaluate_dataset` only ever passes records with a capabilityId
            // (see the filter in `keyword_intent_engine_evaluation_dataset_report`),
            // so this expect only fires if that filter is removed.
            let expected = record
                .capability_id
                .as_deref()
                .expect("dataset report records must have a capabilityId");
            let correct = actual == expected;

            self.total += 1;
            if correct {
                self.correct += 1;
            } else {
                *self
                    .confusions
                    .entry((expected.to_string(), actual.to_string()))
                    .or_default() += 1;
                self.misses.push(EvaluationMiss {
                    id: record.id.clone(),
                    language: record.language.clone(),
                    expected: expected.to_string(),
                    actual: actual.to_string(),
                    query: record.query.clone(),
                });
            }

            self.by_language
                .entry(record.language.clone())
                .or_default()
                .record(correct);
            self.by_capability
                .entry(expected.to_string())
                .or_default()
                .record(correct);
        }

        fn accuracy(&self) -> f64 {
            if self.total == 0 {
                0.0
            } else {
                self.correct as f64 / self.total as f64
            }
        }

        fn render(&self) -> String {
            let mut output = Vec::new();

            output.push(format!(
                "keyword intent evaluation: total={} correct={} incorrect={} accuracy={:.3}",
                self.total,
                self.correct,
                self.total - self.correct,
                self.accuracy()
            ));
            output.push("by language:".to_string());
            for (language, count) in &self.by_language {
                output.push(format!(
                    "  {language}: {}/{} ({:.3})",
                    count.correct,
                    count.total,
                    count.accuracy()
                ));
            }
            output.push("by capability:".to_string());
            for (capability_id, count) in &self.by_capability {
                output.push(format!(
                    "  {capability_id}: {}/{} ({:.3})",
                    count.correct,
                    count.total,
                    count.accuracy()
                ));
            }

            if self.confusions.is_empty() {
                output.push("confusions: none".to_string());
            } else {
                output.push("confusions:".to_string());
                for ((expected, actual), count) in &self.confusions {
                    output.push(format!("  {expected} -> {actual}: {count}"));
                }
            }

            if !self.misses.is_empty() {
                output.push("misses:".to_string());
                for miss in self.misses.iter().take(20) {
                    output.push(format!(
                        "  {} [{}] expected={} actual={} query={}",
                        miss.id, miss.language, miss.expected, miss.actual, miss.query
                    ));
                }
            }

            output.join("\n")
        }
    }

    fn evaluate_dataset(
        engine: &KeywordIntentEngine,
        records: &[IntentDatasetRecord],
    ) -> EvaluationReport {
        let mut report = EvaluationReport::default();

        for record in records {
            let result = classify_raw(engine, &record.query);
            report.record(record, result.capability_id.as_deref());
        }

        report
    }
}
