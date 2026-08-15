// File overview: Loads and validates structured intent evaluation fixture data.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::database::{seed_initial_data, DatabaseResult, Repository};

const DATASET_JSON: &str = include_str!("../../../evaluation/intent-dataset/queries.json");
const MIN_LABELED_QUERY_COUNT: usize = 100;
const MIN_QUERIES_PER_CAPABILITY: usize = 5;
const SUPPORTED_LANGUAGES: [&str; 2] = ["en", "uk"];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntentDatasetRecord {
    id: String,
    language: String,
    query: String,
    capability_id: String,
}

#[test]
fn intent_evaluation_dataset_matches_seeded_capability_catalog() -> DatabaseResult<()> {
    let repository = Repository::open_in_memory()?;
    seed_initial_data(&repository)?;

    let capability_ids = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<HashSet<_>>();

    let records = serde_json::from_str::<Vec<IntentDatasetRecord>>(DATASET_JSON)?;

    assert!(
        records.len() >= MIN_LABELED_QUERY_COUNT,
        "intent evaluation dataset should contain at least {MIN_LABELED_QUERY_COUNT} records"
    );

    let mut ids = HashSet::new();
    let mut queries = HashSet::new();
    let mut represented_languages = HashSet::new();
    let mut coverage_by_capability = HashMap::<&str, usize>::new();

    for record in &records {
        assert!(
            ids.insert(record.id.as_str()),
            "duplicate dataset id: {}",
            record.id
        );

        let query = record.query.trim();
        assert!(!query.is_empty(), "empty query for id {}", record.id);
        assert!(
            queries.insert(query),
            "duplicate dataset query text: {query}"
        );

        assert!(
            SUPPORTED_LANGUAGES.contains(&record.language.as_str()),
            "unsupported language '{}' for id {}",
            record.language,
            record.id
        );
        represented_languages.insert(record.language.as_str());

        assert!(
            capability_ids.contains(record.capability_id.as_str()),
            "unknown capabilityId '{}' for id {}",
            record.capability_id,
            record.id
        );

        *coverage_by_capability
            .entry(record.capability_id.as_str())
            .or_default() += 1;
    }

    for language in SUPPORTED_LANGUAGES {
        assert!(
            represented_languages.contains(language),
            "dataset should include {language} examples"
        );
    }

    for capability_id in &capability_ids {
        let query_count = coverage_by_capability
            .get(capability_id.as_str())
            .copied()
            .unwrap_or_default();

        assert!(
            query_count >= MIN_QUERIES_PER_CAPABILITY,
            "capability '{capability_id}' has only {query_count} evaluation examples"
        );
    }

    Ok(())
}
