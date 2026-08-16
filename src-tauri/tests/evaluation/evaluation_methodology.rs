// File overview: Validates evaluation datasets, methodology assumptions, and metric calculations.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::candidate_resolution::resolve_candidates;
use crate::database::models::{
    ApplicationRecord, CapabilityEvidenceRecord, DetectedApplicationRecord,
};
use crate::database::{seed_initial_data, DatabaseResult, Repository};
use crate::keyword_intent_engine::{
    IntentClassificationStatus, IntentExample, KeywordIntentEngine,
};
use crate::query_normalization::{normalize_query, QueryLanguage};
use crate::recommendation_explanation::{explain_ranked_recommendations, ExplainedRecommendation};
use crate::recommendation_ranking::rank_candidates;

const SUPPORTED_INTENT_JSON: &str = include_str!("../../../evaluation/intent-dataset/queries.json");
const OOD_INTENT_JSON: &str = include_str!("../../../evaluation/intent-ood/queries.json");
const AMBIGUOUS_INTENT_JSON: &str =
    include_str!("../../../evaluation/intent-ambiguous/queries.json");
const RECOMMENDATION_SCENARIOS_JSON: &str =
    include_str!("../../../evaluation/recommendation-scenarios/scenarios.json");
const DYNAMIC_CAPABILITY_SCENARIOS_JSON: &str =
    include_str!("../../../evaluation/dynamic-capability-scenarios/scenarios.json");
const EXPECTED_SUPPORTED_QUERY_COUNT: usize = 120;
const EXPECTED_SUPPORTED_LANGUAGE_COUNT: usize = 60;
const EXPECTED_SUPPORTED_CAPABILITY_COUNT: usize = 12;
const EXPECTED_QUERIES_PER_SUPPORTED_CAPABILITY: usize = 10;
const EXPECTED_OOD_QUERY_COUNT: usize = 24;
const EXPECTED_AMBIGUOUS_QUERY_COUNT: usize = 12;
const EXPECTED_RECOMMENDATION_SCENARIO_COUNT: usize = 4;
const EXPECTED_DYNAMIC_CAPABILITY_SCENARIO_COUNT: usize = 3;
const UNKNOWN_INTENT_LABEL: &str = "unknownIntent";
const FIXTURE_TIMESTAMP: &str = "2026-08-11T00:00:00Z";

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SupportedIntentRecord {
    id: String,
    language: String,
    query: String,
    capability_id: Option<String>,
    expected_application_identifier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OodIntentRecord {
    id: String,
    language: String,
    query: String,
    expected_capability_id: Option<String>,
    category: String,
    lexically_misleading: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AmbiguousIntentRecord {
    id: String,
    language: String,
    query: String,
    acceptable_capability_ids: Vec<String>,
    allow_unknown: bool,
    category: String,
    rationale: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecommendationScenario {
    id: String,
    platform: String,
    query: String,
    capability_id: String,
    catalog_applications: Vec<ApplicationFixture>,
    detected_applications: Vec<DetectedApplicationFixture>,
    capability_evidence: Vec<CapabilityEvidenceFixture>,
    expected_acceptable_application_ids: Vec<String>,
    expected_primary_application_ids: Vec<String>,
    notes: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplicationFixture {
    id: String,
    identifier: Option<String>,
    name: String,
    platform: String,
    is_system: bool,
    is_free: bool,
    is_local: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetectedApplicationFixture {
    id: String,
    application_id: Option<String>,
    identifier: Option<String>,
    match_method: String,
    name: String,
    path: String,
    version: Option<String>,
    platform: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapabilityEvidenceFixture {
    id: String,
    detected_application_id: String,
    capability_id: String,
    source_type: String,
    source_reference: String,
    evidence_text: String,
    confidence: f64,
    inference_method: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DynamicCapabilityScenario {
    id: String,
    platform: String,
    application_name: String,
    documentation_sources: Vec<DocumentationSourceFixture>,
    expected_proposal: Option<ExpectedProposalFixture>,
    representative_queries: Vec<String>,
    unrelated_queries: Vec<String>,
    notes: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocumentationSourceFixture {
    id: String,
    source_type: String,
    source_reference: String,
    title: Option<String>,
    text: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedProposalFixture {
    name_contains: Vec<String>,
    expected_canonical_capability_id: Option<String>,
    expected_origin: String,
    expected_evidence_source_id: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct CountMetric {
    numerator: usize,
    denominator: usize,
}

impl CountMetric {
    fn record(&mut self, success: bool) {
        self.denominator += 1;

        if success {
            self.numerator += 1;
        }
    }

    fn ratio(self) -> f64 {
        if self.denominator == 0 {
            0.0
        } else {
            self.numerator as f64 / self.denominator as f64
        }
    }
}

#[derive(Debug)]
struct SupportedOutcome<'a> {
    language: &'a str,
    expected: &'a str,
    predicted: Option<&'a str>,
}

#[derive(Debug)]
struct SupportedMetrics {
    exact: CountMetric,
    english: CountMetric,
    ukrainian: CountMetric,
    per_capability: BTreeMap<String, CountMetric>,
    macro_accuracy: f64,
    confusion_counts: BTreeMap<(String, String), usize>,
}

#[derive(Debug)]
struct OodOutcome<'a> {
    language: &'a str,
    lexically_misleading: bool,
    predicted: Option<&'a str>,
}

#[derive(Debug)]
struct OodMetrics {
    rejection: CountMetric,
    false_positive: CountMetric,
    english_rejection: CountMetric,
    ukrainian_rejection: CountMetric,
    misleading_false_positive: CountMetric,
}

#[derive(Debug)]
struct AmbiguousOutcome<'a> {
    acceptable_capability_ids: &'a [&'a str],
    allow_unknown: bool,
    predicted: Option<&'a str>,
}

#[test]
fn evaluation_fixtures_are_separate_bilingual_and_schema_valid() -> TestResult {
    let capability_ids = seeded_capability_ids()?;
    let all_supported_records = fixture_records::<SupportedIntentRecord>(SUPPORTED_INTENT_JSON)?;
    let ood_records = fixture_records::<OodIntentRecord>(OOD_INTENT_JSON)?;
    let ambiguous_records = fixture_records::<AmbiguousIntentRecord>(AMBIGUOUS_INTENT_JSON)?;

    // The `intent-doc-*` records are the Phase 2a §2.5 regression additions
    // (out-of-catalog/document-match noun queries such as `мікрофон`). The
    // original, immutable 120-query supported set the counts below lock
    // down is only the `intent-en-*`/`intent-uk-*` records; see
    // `docs/week5-phase2a-brief.md` §2.5 and
    // `evaluation/intent-dataset/README.md`.
    let supported_records = all_supported_records
        .iter()
        .filter(|record| !record.id.starts_with("intent-doc-"))
        .collect::<Vec<_>>();
    let document_match_records = all_supported_records
        .iter()
        .filter(|record| record.id.starts_with("intent-doc-"))
        .collect::<Vec<_>>();

    assert_eq!(supported_records.len(), EXPECTED_SUPPORTED_QUERY_COUNT);
    assert_eq!(
        language_count(&supported_records, |record| record.language.as_str(), "en"),
        EXPECTED_SUPPORTED_LANGUAGE_COUNT
    );
    assert_eq!(
        language_count(&supported_records, |record| record.language.as_str(), "uk"),
        EXPECTED_SUPPORTED_LANGUAGE_COUNT
    );
    assert_unique_ids(supported_records.iter().map(|record| record.id.as_str()));

    let mut supported_queries = HashSet::new();
    let mut supported_capability_counts = BTreeMap::<String, usize>::new();

    for record in &supported_records {
        assert_supported_language(&record.language);
        assert!(!record.query.trim().is_empty(), "empty query {}", record.id);
        assert!(
            supported_queries.insert(record.query.trim()),
            "duplicate supported query text: {}",
            record.query
        );
        let capability_id = record
            .capability_id
            .as_deref()
            .unwrap_or_else(|| panic!("supported record {} is missing capabilityId", record.id));
        assert!(
            capability_ids.contains(capability_id),
            "unknown supported capability {capability_id}"
        );
        *supported_capability_counts
            .entry(capability_id.to_string())
            .or_default() += 1;
    }

    assert_eq!(
        supported_capability_counts.len(),
        EXPECTED_SUPPORTED_CAPABILITY_COUNT
    );
    for (capability_id, query_count) in supported_capability_counts {
        assert_eq!(
            query_count, EXPECTED_QUERIES_PER_SUPPORTED_CAPABILITY,
            "{capability_id} should have exactly {EXPECTED_QUERIES_PER_SUPPORTED_CAPABILITY} examples"
        );
    }

    // Every `intent-doc-*` record must still be schema-valid: a real
    // language, a non-empty/unique query, and exactly one of `capabilityId`
    // (must be a real seeded capability) or `expectedApplicationIdentifier`
    // set -- see the schema note in `evaluation/intent-dataset/README.md`.
    assert_unique_ids(
        document_match_records
            .iter()
            .map(|record| record.id.as_str()),
    );
    for record in &document_match_records {
        assert_supported_language(&record.language);
        assert!(!record.query.trim().is_empty(), "empty query {}", record.id);
        assert!(
            supported_queries.insert(record.query.trim()),
            "duplicate query text: {}",
            record.query
        );
        assert_ne!(
            record.capability_id.is_some(),
            record.expected_application_identifier.is_some(),
            "{} must set exactly one of capabilityId / expectedApplicationIdentifier",
            record.id
        );
        if let Some(capability_id) = record.capability_id.as_deref() {
            assert!(
                capability_ids.contains(capability_id),
                "unknown document-match capability {capability_id}"
            );
        }
    }

    assert_eq!(ood_records.len(), EXPECTED_OOD_QUERY_COUNT);
    assert_eq!(
        language_count(&ood_records, |record| record.language.as_str(), "en"),
        EXPECTED_OOD_QUERY_COUNT / 2
    );
    assert_eq!(
        language_count(&ood_records, |record| record.language.as_str(), "uk"),
        EXPECTED_OOD_QUERY_COUNT / 2
    );
    assert_unique_ids(ood_records.iter().map(|record| record.id.as_str()));
    assert!(ood_records
        .iter()
        .any(|record| record.query == "What should I cook tonight?"));
    assert!(ood_records
        .iter()
        .any(|record| record.query.contains("Записати рецепт борщу")));

    let required_ood_categories = [
        "arithmetic",
        "cooking",
        "email_writing",
        "entertainment",
        "general_factual",
        "lexical_negative",
        "travel",
        "weather",
    ];
    let ood_categories = ood_records
        .iter()
        .map(|record| record.category.as_str())
        .collect::<BTreeSet<_>>();

    for category in required_ood_categories {
        assert!(
            ood_categories.contains(category),
            "missing OOD category {category}"
        );
    }

    for record in &ood_records {
        assert_supported_language(&record.language);
        assert!(
            !record.query.trim().is_empty(),
            "empty OOD query {}",
            record.id
        );
        assert!(
            record.expected_capability_id.is_none(),
            "OOD record {} must expect unknownIntent",
            record.id
        );
    }

    assert!(
        ood_records
            .iter()
            .any(|record| record.language == "en" && record.lexically_misleading),
        "English OOD set should include lexically misleading negatives"
    );
    assert!(
        ood_records
            .iter()
            .any(|record| record.language == "uk" && record.lexically_misleading),
        "Ukrainian OOD set should include lexically misleading negatives"
    );

    assert_eq!(ambiguous_records.len(), EXPECTED_AMBIGUOUS_QUERY_COUNT);
    assert_eq!(
        language_count(&ambiguous_records, |record| record.language.as_str(), "en"),
        EXPECTED_AMBIGUOUS_QUERY_COUNT / 2
    );
    assert_eq!(
        language_count(&ambiguous_records, |record| record.language.as_str(), "uk"),
        EXPECTED_AMBIGUOUS_QUERY_COUNT / 2
    );
    assert_unique_ids(ambiguous_records.iter().map(|record| record.id.as_str()));

    for record in &ambiguous_records {
        assert_supported_language(&record.language);
        assert!(
            !record.query.trim().is_empty(),
            "empty ambiguous query {}",
            record.id
        );
        assert!(
            !record.acceptable_capability_ids.is_empty() || record.allow_unknown,
            "ambiguous record {} must have acceptable IDs or allowUnknown",
            record.id
        );
        assert!(
            !record.category.trim().is_empty(),
            "empty ambiguous category {}",
            record.id
        );
        assert!(
            !record.rationale.trim().is_empty(),
            "empty ambiguous rationale {}",
            record.id
        );

        for capability_id in &record.acceptable_capability_ids {
            assert!(
                capability_ids.contains(capability_id),
                "unknown ambiguous capability {capability_id}"
            );
        }
    }

    Ok(())
}

#[test]
fn intent_metric_formulas_score_supported_ood_and_ambiguous_cases() {
    let supported = supported_metrics(&[
        SupportedOutcome {
            language: "en",
            expected: "image.resize",
            predicted: Some("image.resize"),
        },
        SupportedOutcome {
            language: "en",
            expected: "image.resize",
            predicted: Some("image.convert"),
        },
        SupportedOutcome {
            language: "uk",
            expected: "pdf.merge",
            predicted: Some("pdf.merge"),
        },
        SupportedOutcome {
            language: "uk",
            expected: "video.compress",
            predicted: Some("video.compress"),
        },
    ]);

    assert_eq!(
        supported.exact,
        CountMetric {
            numerator: 3,
            denominator: 4,
        }
    );
    assert_eq!(
        supported.english,
        CountMetric {
            numerator: 1,
            denominator: 2,
        }
    );
    assert_eq!(
        supported.ukrainian,
        CountMetric {
            numerator: 2,
            denominator: 2,
        }
    );
    assert_eq!(
        supported.per_capability["image.resize"],
        CountMetric {
            numerator: 1,
            denominator: 2,
        }
    );
    assert!((supported.macro_accuracy - 0.833_333_333).abs() < 0.000_001);
    assert_eq!(
        supported.confusion_counts[&("image.resize".to_string(), "image.convert".to_string())],
        1
    );

    let ood = ood_metrics(&[
        OodOutcome {
            language: "en",
            lexically_misleading: false,
            predicted: None,
        },
        OodOutcome {
            language: "en",
            lexically_misleading: true,
            predicted: Some("screen.record"),
        },
        OodOutcome {
            language: "uk",
            lexically_misleading: false,
            predicted: None,
        },
        OodOutcome {
            language: "uk",
            lexically_misleading: true,
            predicted: None,
        },
    ]);

    assert_eq!(
        ood.rejection,
        CountMetric {
            numerator: 3,
            denominator: 4,
        }
    );
    assert_eq!(
        ood.false_positive,
        CountMetric {
            numerator: 1,
            denominator: 4,
        }
    );
    assert_eq!(
        ood.english_rejection,
        CountMetric {
            numerator: 1,
            denominator: 2,
        }
    );
    assert_eq!(
        ood.ukrainian_rejection,
        CountMetric {
            numerator: 2,
            denominator: 2,
        }
    );
    assert_eq!(
        ood.misleading_false_positive,
        CountMetric {
            numerator: 1,
            denominator: 2,
        }
    );

    let ambiguous = ambiguous_acceptable_rate(&[
        AmbiguousOutcome {
            acceptable_capability_ids: &["screen.capture", "screen.record"],
            allow_unknown: true,
            predicted: Some("screen.capture"),
        },
        AmbiguousOutcome {
            acceptable_capability_ids: &["pdf.merge", "pdf.split"],
            allow_unknown: true,
            predicted: None,
        },
        AmbiguousOutcome {
            acceptable_capability_ids: &["video.compress", "video.convert"],
            allow_unknown: true,
            predicted: Some("files.archive"),
        },
        AmbiguousOutcome {
            acceptable_capability_ids: &["image.ocr"],
            allow_unknown: false,
            predicted: None,
        },
    ]);

    assert_eq!(
        ambiguous,
        CountMetric {
            numerator: 2,
            denominator: 4,
        }
    );
}

#[test]
fn keyword_methodology_validation_uses_small_representative_sample() -> TestResult {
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
    let engine = KeywordIntentEngine::new(capability_ids, examples)?;

    for (query, expected_capability_id) in [
        ("Take a screenshot of the active window", "screen.capture"),
        ("Extract text from image", "image.ocr"),
        ("Compress this video before upload", "video.compress"),
        ("Створити zip архів", "files.archive"),
    ] {
        let result = engine.classify(&normalize_query(query));

        assert_eq!(
            result.status,
            IntentClassificationStatus::Matched,
            "keyword sample should match: {query}"
        );
        assert_eq!(
            result.capability_id.as_deref(),
            Some(expected_capability_id),
            "keyword sample mapped unexpectedly: {query}"
        );
    }

    for query in ["What should I cook tonight?", "Порадь серіал на вихідні"] {
        let result = engine.classify(&normalize_query(query));

        assert_eq!(
            result.status,
            IntentClassificationStatus::Unknown,
            "small OOD smoke query should stay unknown: {query}"
        );
    }

    Ok(())
}

#[test]
fn recommendation_scenarios_score_frozen_fixtures_through_backend_layers() -> TestResult {
    let scenarios = fixture_records::<RecommendationScenario>(RECOMMENDATION_SCENARIOS_JSON)?;
    assert_eq!(scenarios.len(), EXPECTED_RECOMMENDATION_SCENARIO_COUNT);
    assert_unique_ids(scenarios.iter().map(|scenario| scenario.id.as_str()));

    let mut top_one = CountMetric::default();
    let mut top_three = CountMetric::default();
    let mut filtering_correctness = CountMetric::default();
    let mut evidence_consistency = CountMetric::default();
    let mut explanation_traceability = CountMetric::default();

    for scenario in &scenarios {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        insert_recommendation_scenario(&repository, scenario)?;

        let candidates =
            resolve_candidates(&repository, &scenario.platform, &scenario.capability_id)?;
        let ranked = rank_candidates(&scenario.capability_id, candidates);
        let explained = explain_ranked_recommendations(ranked, QueryLanguage::English);

        assert!(
            !explained.is_empty(),
            "scenario {} should return recommendations",
            scenario.id
        );

        let expected_primary_ids = if scenario.expected_primary_application_ids.is_empty() {
            &scenario.expected_acceptable_application_ids
        } else {
            &scenario.expected_primary_application_ids
        };
        let top_id = explained[0].candidate.detected_application.id.as_str();

        top_one.record(
            expected_primary_ids
                .iter()
                .any(|expected_id| expected_id == top_id),
        );
        top_three.record(explained.iter().take(3).any(|recommendation| {
            scenario
                .expected_acceptable_application_ids
                .iter()
                .any(|expected_id| expected_id == &recommendation.candidate.detected_application.id)
        }));

        for recommendation in &explained {
            filtering_correctness
                .record(recommendation_is_filtering_valid(recommendation, scenario));
            evidence_consistency.record(recommendation_has_matching_evidence(
                recommendation,
                scenario,
            ));
            explanation_traceability.record(recommendation_is_traceable(recommendation));
        }
    }

    assert_eq!(
        top_one,
        CountMetric {
            numerator: EXPECTED_RECOMMENDATION_SCENARIO_COUNT,
            denominator: EXPECTED_RECOMMENDATION_SCENARIO_COUNT,
        }
    );
    assert_eq!(
        top_three,
        CountMetric {
            numerator: EXPECTED_RECOMMENDATION_SCENARIO_COUNT,
            denominator: EXPECTED_RECOMMENDATION_SCENARIO_COUNT,
        }
    );
    assert_eq!(filtering_correctness.ratio(), 1.0);
    assert_eq!(evidence_consistency.ratio(), 1.0);
    assert_eq!(explanation_traceability.ratio(), 1.0);

    Ok(())
}

#[test]
fn dynamic_capability_scenarios_define_expected_provenance_and_queries() -> TestResult {
    let capability_ids = seeded_capability_ids()?;
    let scenarios =
        fixture_records::<DynamicCapabilityScenario>(DYNAMIC_CAPABILITY_SCENARIOS_JSON)?;

    assert_eq!(scenarios.len(), EXPECTED_DYNAMIC_CAPABILITY_SCENARIO_COUNT);
    assert_unique_ids(scenarios.iter().map(|scenario| scenario.id.as_str()));

    for scenario in &scenarios {
        assert!(!scenario.platform.trim().is_empty());
        assert!(!scenario.application_name.trim().is_empty());
        assert!(!scenario.notes.trim().is_empty());
        assert!(
            !scenario.documentation_sources.is_empty(),
            "dynamic scenario {} should include documentation sources",
            scenario.id
        );
        assert!(
            !scenario.unrelated_queries.is_empty(),
            "dynamic scenario {} should include unrelated rejection queries",
            scenario.id
        );
        assert_unique_ids(
            scenario
                .documentation_sources
                .iter()
                .map(|source| source.id.as_str()),
        );

        let source_ids = scenario
            .documentation_sources
            .iter()
            .map(|source| source.id.as_str())
            .collect::<BTreeSet<_>>();

        for source in &scenario.documentation_sources {
            assert!(!source.source_type.trim().is_empty());
            assert!(!source.source_reference.trim().is_empty());
            assert!(!source.text.trim().is_empty());
            if let Some(title) = &source.title {
                assert!(!title.trim().is_empty());
            }
        }

        if let Some(proposal) = &scenario.expected_proposal {
            assert!(
                !proposal.name_contains.is_empty(),
                "dynamic scenario {} proposal should define name tokens",
                scenario.id
            );
            assert!(
                matches!(proposal.expected_origin.as_str(), "seeded" | "discovered"),
                "unexpected dynamic proposal origin {}",
                proposal.expected_origin
            );
            assert!(
                source_ids.contains(proposal.expected_evidence_source_id.as_str()),
                "dynamic scenario {} proposal source must reference a fixture source",
                scenario.id
            );

            if let Some(capability_id) = &proposal.expected_canonical_capability_id {
                assert!(
                    capability_ids.contains(capability_id),
                    "dynamic scenario {} expects unknown canonical capability {}",
                    scenario.id,
                    capability_id
                );
            }

            assert!(
                !scenario.representative_queries.is_empty(),
                "dynamic scenario {} should include representative queries",
                scenario.id
            );
        } else {
            assert!(
                scenario.representative_queries.is_empty(),
                "dynamic scenario {} has no expected proposal and should not define positive queries",
                scenario.id
            );
        }
    }

    Ok(())
}

fn fixture_records<T>(json: &str) -> Result<Vec<T>, serde_json::Error>
where
    T: DeserializeOwned,
{
    serde_json::from_str::<Vec<T>>(json)
}

fn seeded_capability_ids() -> DatabaseResult<BTreeSet<String>> {
    let repository = Repository::open_in_memory()?;
    seed_initial_data(&repository)?;

    Ok(repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect())
}

fn assert_unique_ids<'a>(ids: impl IntoIterator<Item = &'a str>) {
    let mut seen = HashSet::new();

    for id in ids {
        assert!(!id.trim().is_empty(), "empty fixture id");
        assert!(seen.insert(id), "duplicate fixture id: {id}");
    }
}

fn assert_supported_language(language: &str) {
    assert!(
        matches!(language, "en" | "uk"),
        "unsupported fixture language {language}"
    );
}

fn language_count<T>(
    records: &[T],
    language_for_record: impl Fn(&T) -> &str,
    expected_language: &str,
) -> usize {
    records
        .iter()
        .filter(|record| language_for_record(record) == expected_language)
        .count()
}

fn supported_metrics(outcomes: &[SupportedOutcome<'_>]) -> SupportedMetrics {
    let mut exact = CountMetric::default();
    let mut english = CountMetric::default();
    let mut ukrainian = CountMetric::default();
    let mut per_capability = BTreeMap::<String, CountMetric>::new();
    let mut confusion_counts = BTreeMap::<(String, String), usize>::new();

    for outcome in outcomes {
        let correct = outcome.predicted == Some(outcome.expected);
        exact.record(correct);
        per_capability
            .entry(outcome.expected.to_string())
            .or_default()
            .record(correct);

        match outcome.language {
            "en" => english.record(correct),
            "uk" => ukrainian.record(correct),
            _ => {}
        }

        if !correct {
            let predicted = outcome.predicted.unwrap_or(UNKNOWN_INTENT_LABEL);
            *confusion_counts
                .entry((outcome.expected.to_string(), predicted.to_string()))
                .or_default() += 1;
        }
    }

    let macro_accuracy = if per_capability.is_empty() {
        0.0
    } else {
        per_capability
            .values()
            .map(|metric| metric.ratio())
            .sum::<f64>()
            / per_capability.len() as f64
    };

    SupportedMetrics {
        exact,
        english,
        ukrainian,
        per_capability,
        macro_accuracy,
        confusion_counts,
    }
}

fn ood_metrics(outcomes: &[OodOutcome<'_>]) -> OodMetrics {
    let mut rejection = CountMetric::default();
    let mut false_positive = CountMetric::default();
    let mut english_rejection = CountMetric::default();
    let mut ukrainian_rejection = CountMetric::default();
    let mut misleading_false_positive = CountMetric::default();

    for outcome in outcomes {
        let is_unknown = outcome.predicted.is_none();
        rejection.record(is_unknown);
        false_positive.record(!is_unknown);

        match outcome.language {
            "en" => english_rejection.record(is_unknown),
            "uk" => ukrainian_rejection.record(is_unknown),
            _ => {}
        }

        if outcome.lexically_misleading {
            misleading_false_positive.record(!is_unknown);
        }
    }

    OodMetrics {
        rejection,
        false_positive,
        english_rejection,
        ukrainian_rejection,
        misleading_false_positive,
    }
}

fn ambiguous_acceptable_rate(outcomes: &[AmbiguousOutcome<'_>]) -> CountMetric {
    let mut acceptable = CountMetric::default();

    for outcome in outcomes {
        let is_acceptable = match outcome.predicted {
            Some(capability_id) => outcome
                .acceptable_capability_ids
                .iter()
                .any(|acceptable_id| acceptable_id == &capability_id),
            None => outcome.allow_unknown,
        };

        acceptable.record(is_acceptable);
    }

    acceptable
}

fn insert_recommendation_scenario(
    repository: &Repository,
    scenario: &RecommendationScenario,
) -> DatabaseResult<()> {
    assert!(
        repository.capability_exists(&scenario.capability_id)?,
        "scenario {} references unknown capability {}",
        scenario.id,
        scenario.capability_id
    );
    assert!(!scenario.query.trim().is_empty());
    assert!(!scenario.notes.trim().is_empty());

    for application in &scenario.catalog_applications {
        assert!(!application.id.trim().is_empty());
        assert!(!application.name.trim().is_empty());
        assert!(!application.platform.trim().is_empty());

        repository.upsert_application(&ApplicationRecord {
            id: application.id.clone(),
            identifier: application.identifier.clone(),
            name: application.name.clone(),
            platform: application.platform.clone(),
            is_system: application.is_system,
            is_free: application.is_free,
            is_local: application.is_local,
        })?;
    }

    for application in &scenario.detected_applications {
        assert!(!application.id.trim().is_empty());
        assert!(!application.name.trim().is_empty());
        assert!(!application.path.trim().is_empty());
        assert!(!application.platform.trim().is_empty());
        assert!(!application.match_method.trim().is_empty());

        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: application.id.clone(),
            application_id: application.application_id.clone(),
            identifier: application.identifier.clone(),
            match_method: application.match_method.clone(),
            name: application.name.clone(),
            path: application.path.clone(),
            version: application.version.clone(),
            platform: application.platform.clone(),
            detected_at: FIXTURE_TIMESTAMP.to_string(),
        })?;
    }

    for evidence in &scenario.capability_evidence {
        assert!(!evidence.id.trim().is_empty());
        assert!(!evidence.detected_application_id.trim().is_empty());
        assert!(!evidence.source_type.trim().is_empty());
        assert!(!evidence.source_reference.trim().is_empty());
        assert!(!evidence.evidence_text.trim().is_empty());
        assert!(!evidence.inference_method.trim().is_empty());
        assert!((0.0..=1.0).contains(&evidence.confidence));

        repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
            id: evidence.id.clone(),
            detected_application_id: evidence.detected_application_id.clone(),
            capability_id: evidence.capability_id.clone(),
            source_type: evidence.source_type.clone(),
            source_reference: evidence.source_reference.clone(),
            evidence_text: evidence.evidence_text.clone(),
            confidence: evidence.confidence,
            inference_method: evidence.inference_method.clone(),
            collected_at: FIXTURE_TIMESTAMP.to_string(),
        })?;
    }

    Ok(())
}

fn recommendation_is_filtering_valid(
    recommendation: &ExplainedRecommendation,
    scenario: &RecommendationScenario,
) -> bool {
    let detected_application_id = recommendation.candidate.detected_application.id.as_str();
    let Some(detected_application) = scenario
        .detected_applications
        .iter()
        .find(|application| application.id == detected_application_id)
    else {
        return false;
    };

    if detected_application.platform != scenario.platform {
        return false;
    }

    if recommendation.candidate.detected_application.platform != scenario.platform {
        return false;
    }

    if recommendation.candidate.capability_id != scenario.capability_id {
        return false;
    }

    if recommendation
        .candidate
        .catalog_application
        .as_ref()
        .is_some_and(|application| application.platform != scenario.platform)
    {
        return false;
    }

    scenario.capability_evidence.iter().any(|evidence| {
        evidence.detected_application_id == detected_application_id
            && evidence.capability_id == scenario.capability_id
    })
}

fn recommendation_has_matching_evidence(
    recommendation: &ExplainedRecommendation,
    scenario: &RecommendationScenario,
) -> bool {
    let detected_application_id = recommendation.candidate.detected_application.id.as_str();

    recommendation.candidate.evidence.iter().any(|evidence| {
        evidence.detected_application_id == detected_application_id
            && evidence.capability_id == scenario.capability_id
    })
}

fn recommendation_is_traceable(recommendation: &ExplainedRecommendation) -> bool {
    let factor_sources = recommendation
        .factors
        .iter()
        .map(|factor| factor.source.as_str())
        .collect::<BTreeSet<_>>();
    let sources_trace = !recommendation.explanation.reasons.is_empty()
        && recommendation.explanation.reasons.iter().all(|reason| {
            reason.source == "candidate.strongest_evidence.capability_id"
                || factor_sources.contains(reason.source.as_str())
        });
    let factor_sum = round_score(
        recommendation
            .factors
            .iter()
            .map(|factor| factor.contribution)
            .sum::<f64>(),
    );

    sources_trace && (factor_sum - recommendation.ranking_score).abs() < 0.000_001
}

fn round_score(score: f64) -> f64 {
    (score * 100.0).round() / 100.0
}
