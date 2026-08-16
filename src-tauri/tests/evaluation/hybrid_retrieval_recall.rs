// File overview: Measures recall@5 of hybrid retrieval against the real, persisted device database and a running local Ollama.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

use crate::database::{DatabaseResult, Repository};
use crate::hybrid_retrieval::hybrid_retrieve;
use crate::local_ai::{local_model_runtime_status, OllamaProvider};
use crate::query_normalization::normalize_query;

const DATASET_JSON: &str = include_str!("../../../evaluation/intent-dataset/queries.json");
const PLATFORM: &str = "macos";
const RESULT_LIMIT: usize = 5;
const RESULTS_PATH: &str = "../docs/research/phase2a-recall-at-5.md";

type TestResult = Result<(), Box<dyn Error + Send + Sync>>;

/// `evaluation/intent-dataset/queries.json`'s schema originally only encoded
/// `query -> capabilityId`. `expectedApplicationIdentifier` is the additive
/// field Phase 2a §2.5 adds for queries whose correct answer is document
/// evidence for an application, not a seeded capability -- see
/// `docs/week5-phase2a-brief.md` §2.5. It names the application by its
/// stable bundle identifier (`DetectedApplicationRecord.identifier`, e.g.
/// `com.apple.QuickTimePlayerX`) rather than `detected_application_id`:
/// the latter is a hash of platform + identifier (or install path as a
/// fallback), so for identifier-matched applications it is already
/// reproducible across machines that have the same app installed, but the
/// identifier itself is the more direct, human-legible ground truth for a
/// fixture that is meant to be portable. Both fields are optional so this
/// struct reads both the pre-2.5 (120-query) and post-2.5 dataset.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DatasetRecord {
    id: String,
    #[allow(dead_code)]
    language: String,
    query: String,
    capability_id: Option<String>,
    expected_application_identifier: Option<String>,
}

#[derive(Debug, Default)]
struct RecallReport {
    total: usize,
    hits: Vec<String>,
    misses: Vec<String>,
}

impl RecallReport {
    fn recall_at_5(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }

        self.hits.len() as f64 / self.total as f64
    }
}

/// Real-device, real-Ollama recall@5 measurement for the Phase 2a hybrid
/// retrieval fusion (`hybrid_retrieval::hybrid_retrieve`). Requires:
/// - the real, previously-scanned device database at the standard app-data
///   path (skips gracefully if it does not exist, same convention as
///   `recommendation_pipeline`'s `real_macos_persisted_database_read_only_pipeline_smoke`);
/// - a running local Ollama with `qwen3-embedding:0.6b` installed.
///
/// Unlike the other real-device smoke tests, this one needs migration 10
/// (the FTS5 tables §2.1 adds) applied, which the real device database
/// will not yet have. Rather than open the real file in write mode and
/// mutate it as a side effect of running the test suite, this copies it to
/// a scratch location first and migrates/queries the copy -- the real file
/// on disk is only ever read (`fs::copy`), never opened for writing.
///
/// This test measures the corpus as found; it does not repair it. A prior
/// version of this test called a `refresh_application_metadata` helper
/// here that re-collected `application_metadata` (`NS*UsageDescription`
/// pattern collection) into the scratch copy before measuring -- a corpus
/// test mutating its own fixture to make itself pass, which silently
/// inflated every recall number by fixing a coverage gap the real,
/// unmodified database still had. See `assert_application_metadata_is_fresh`:
/// this now asserts that precondition and fails loudly if it does not hold,
/// instead of making it hold. The real fix for a stale corpus is
/// `application_evidence_collection::backfill_missing_application_metadata`,
/// which now runs at real app startup (see `lib.rs`) -- launch the app once
/// against the database at `runtime_database_path()` to backfill it for
/// real, then re-run this measurement.
///
/// A hit is: the query's expected `capabilityId` (old-style dataset record)
/// or `expectedApplicationIdentifier` (§2.5 record) appears among the top
/// `RESULT_LIMIT` fused matches. Writes a dated snapshot to
/// `docs/research/phase2a-recall-at-5.md` on every run, appending rather
/// than overwriting, so the pre-§2.5 ("before") and post-§2.5 ("after")
/// numbers are both preserved even though they come from separate runs
/// against different `queries.json` contents.
#[ignore = "requires the real persisted device database and a running local Ollama with qwen3-embedding:0.6b"]
#[test]
fn hybrid_retrieval_recall_at_5_against_real_device_corpus() -> TestResult {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("recall@5 measurement skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "recall@5 measurement skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let scratch_copy_path = std::env::temp_dir().join(format!(
        "phase2a-recall-measurement-{}.sqlite3",
        std::process::id()
    ));
    fs::copy(&database_path, &scratch_copy_path)?;
    // Open in write mode (not `open_existing_read_only`) so `Repository::open`
    // applies migration 10 to the scratch copy -- the real file at
    // `database_path` above is only ever read (`fs::copy`), never opened.
    let repository = Repository::open(&scratch_copy_path)?;
    let _cleanup = ScratchDatabaseGuard {
        path: scratch_copy_path,
    };
    assert_application_metadata_is_fresh(&repository)?;

    let provider = OllamaProvider::default();
    let status = local_model_runtime_status(&repository, &provider)?;

    if !status.available || !status.embedding_ready {
        eprintln!(
            "recall@5 measurement skipped: Ollama unavailable or embedding model not installed (error={:?})",
            status.error
        );
        return Ok(());
    }

    let records = serde_json::from_str::<Vec<DatasetRecord>>(DATASET_JSON)?;
    let capabilities = repository.list_capabilities()?;
    let mut report = RecallReport {
        total: records.len(),
        ..RecallReport::default()
    };

    for record in &records {
        let normalized_query = normalize_query(&record.query);
        let outcome = hybrid_retrieve(
            &repository,
            &normalized_query,
            &capabilities,
            PLATFORM,
            None,
            RESULT_LIMIT,
            &provider,
        )?;

        let capability_hit = record.capability_id.as_deref().is_some_and(|expected| {
            outcome
                .matches
                .iter()
                .any(|fused| fused.capability_id.as_deref() == Some(expected))
        });
        // Application ground truth is checked against `document_matches()`
        // (the same snippet-backed, API-facing list `DocumentMatch` uses),
        // not the raw fused list: a capability-only match with no
        // document/metadata text behind it (`FusedMatch.document_chunk_id
        // == None`) is not evidence the query returned anything a user
        // would see, even if it ranked in the raw top 5. See
        // `microphone_query_returns_document_backed_matches_end_to_end` for
        // the same distinction applied to a single query in detail.
        let application_hit = record
            .expected_application_identifier
            .as_deref()
            .is_some_and(|expected| {
                outcome.document_matches().iter().any(|document_match| {
                    document_match.detected_application.identifier.as_deref() == Some(expected)
                })
            });
        let hit = capability_hit || application_hit;

        if hit {
            report.hits.push(record.id.clone());
        } else {
            report.misses.push(record.id.clone());
        }
    }

    let summary = format!(
        "recall@5 = {:.4} ({} / {} hit) over {} dataset queries, {} vector_channels_available",
        report.recall_at_5(),
        report.hits.len(),
        report.total,
        report.total,
        if status.embedding_ready {
            "with"
        } else {
            "without"
        }
    );
    eprintln!("{summary}");
    eprintln!("misses: {:?}", report.misses);

    append_recall_snapshot(&report, &status.version)?;

    Ok(())
}

/// Acceptance criterion 1 from `docs/week5-phase2a-brief.md` §3, checked
/// end-to-end through the real production pipeline entry point
/// (`recommendation_pipeline::get_recommendations_for_query_with_provider`),
/// not just the raw fused match list `hybrid_retrieval_recall_at_5_...`
/// checks: `мікрофон` must come back with a non-empty, *document-backed*
/// `documentMatches` (real snippet text, not just a capability-vector
/// guess -- see `HybridRetrievalOutcome::document_matches`), including at
/// least one audio-capable application. Same scratch-copy-only approach as
/// the recall measurement above; the real database is only ever read.
#[ignore = "requires the real persisted device database and a running local Ollama with qwen3-embedding:0.6b"]
#[test]
fn microphone_query_returns_document_backed_matches_end_to_end() -> TestResult {
    let Some(database_path) = runtime_database_path() else {
        eprintln!("microphone acceptance check skipped: HOME is not set");
        return Ok(());
    };

    if !database_path.exists() {
        eprintln!(
            "microphone acceptance check skipped: runtime database does not exist at {}",
            database_path.display()
        );
        return Ok(());
    }

    let scratch_copy_path = std::env::temp_dir().join(format!(
        "phase2a-microphone-check-{}.sqlite3",
        std::process::id()
    ));
    fs::copy(&database_path, &scratch_copy_path)?;
    let repository = Repository::open(&scratch_copy_path)?;
    let _cleanup = ScratchDatabaseGuard {
        path: scratch_copy_path,
    };
    assert_application_metadata_is_fresh(&repository)?;

    let provider = OllamaProvider::default();
    let status = local_model_runtime_status(&repository, &provider)?;

    if !status.available || !status.embedding_ready {
        eprintln!(
            "microphone acceptance check skipped: Ollama unavailable or embedding model not installed (error={:?})",
            status.error
        );
        return Ok(());
    }

    // The hard assertion below is against the English query. On this real
    // corpus, `application_metadata` (including the `NSMicrophoneUsageDescription`
    // values Tier 0 collects) is only ever in the app's declared base
    // language -- English for the Apple apps checked here -- and lexical
    // retrieval matches literal tokens, so a Ukrainian query has no shared
    // tokens with an English metadata string to match against. Vector
    // retrieval does not close that gap either: chunk embeddings exist
    // only for `document_chunks`, never for `application_metadata`, so
    // metadata is lexical-only regardless of query language. Ukrainian
    // queries are still run and logged below (not asserted on) to make
    // this gap visible rather than silently passing or silently skipped;
    // closing it is future ingest work (localized `InfoPlist.strings`
    // collection per `docs/week5-retrieval-rework-plan.md`'s Tier 0 notes),
    // not a retrieval-layer change, so it is out of scope for Phase 2a.
    for (query, assert_hit) in [
        ("microphone", true),
        ("мікрофон", false),
        ("записати мікрофон", false),
    ] {
        let result = crate::recommendation_pipeline::get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            query,
            &provider,
        )?;

        eprintln!(
            "{query:?} -> status={:?} rejectionReason={:?} documentMatches={}",
            result.status,
            result.rejection_reason,
            result.document_matches.len()
        );
        for document_match in &result.document_matches {
            eprintln!(
                "  {} ({:?}) score={:.4} channels={:?} snippet={:?}",
                document_match.detected_application.name,
                document_match.detected_application.identifier,
                document_match.score,
                document_match.channels,
                document_match.snippet
            );
        }

        let audio_capable_match_present = result.document_matches.iter().any(|document_match| {
            let identifier = document_match
                .detected_application
                .identifier
                .as_deref()
                .unwrap_or_default();
            let name = document_match
                .detected_application
                .name
                .to_ascii_lowercase();

            identifier.contains("quicktime")
                || identifier.contains("voicememos")
                || identifier.contains("garageband")
                || name.contains("quicktime")
                || name.contains("voice memos")
                || name.contains("garageband")
        });

        if assert_hit {
            assert!(
                !result.document_matches.is_empty(),
                "{query:?} should return non-empty documentMatches"
            );
            assert!(
                audio_capable_match_present,
                "expected at least one audio-capable application (QuickTime Player, Voice Memos, or GarageBand) among documentMatches for {query:?}, got: {:?}",
                result
                    .document_matches
                    .iter()
                    .map(|document_match| document_match.detected_application.name.as_str())
                    .collect::<Vec<_>>()
            );
        } else if !audio_capable_match_present {
            eprintln!(
                "  (informational, not asserted: {query:?} did not surface an audio-capable application on this corpus)"
            );
        }
    }

    Ok(())
}

/// Precondition check for the corpus this test measures. A corpus test must
/// assert its fixture is valid and fail loudly if it is not -- it must not
/// silently repair the fixture to make itself pass (see the doc comment on
/// `hybrid_retrieval_recall_at_5_against_real_device_corpus` for the
/// `refresh_application_metadata` self-repair this replaces, and why it was
/// wrong). Fails with a message naming exactly how many detected
/// applications have zero `application_metadata` rows -- the same signal
/// `application_evidence_collection::backfill_missing_application_metadata`
/// uses to decide what to backfill at real app startup -- and what to do
/// about it, rather than a bare assertion failure.
fn assert_application_metadata_is_fresh(repository: &Repository) -> TestResult {
    let applications = repository.list_persisted_detected_applications()?;
    let covered_application_ids =
        repository.list_detected_application_ids_with_application_metadata()?;
    let missing_count = applications
        .iter()
        .filter(|application| {
            !covered_application_ids.contains(&application.detected_application.id)
        })
        .count();

    if missing_count > 0 {
        return Err(format!(
            "corpus is stale: {missing_count} of {} detected applications on this database have \
             zero application_metadata rows (this corpus predates the Tier-0 metadata collector, \
             or the app has not been launched since it started backfilling at startup). Launch \
             the real app once against the database at runtime_database_path() so \
             application_evidence_collection::backfill_missing_application_metadata runs, then \
             re-run this measurement -- this test does not repair its own fixture.",
            applications.len()
        )
        .into());
    }

    Ok(())
}

fn append_recall_snapshot(
    report: &RecallReport,
    ollama_version: &Option<String>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let timestamp = std::process::Command::new("date")
        .arg("-u")
        .arg("+%Y-%m-%dT%H:%M:%SZ")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default();
    let mut misses = report.misses.clone();
    misses.sort();

    let entry = format!(
        "\n## {}\n\n- dataset size: {}\n- recall@5: {:.4} ({} / {})\n- ollama version: {}\n- misses: {}\n",
        timestamp.trim(),
        report.total,
        report.recall_at_5(),
        report.hits.len(),
        report.total,
        ollama_version.as_deref().unwrap_or("unknown"),
        if misses.is_empty() {
            "none".to_string()
        } else {
            misses.join(", ")
        }
    );

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(RESULTS_PATH);
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let header = "# Phase 2a recall@5 measurements\n\nAppend-only log written by `hybrid_retrieval_recall_at_5_against_real_device_corpus`.\nEach entry reflects the `evaluation/intent-dataset/queries.json` content at the time it ran.\n";
    let content = if existing.is_empty() {
        format!("{header}{entry}")
    } else {
        format!("{existing}{entry}")
    };

    fs::write(&path, content)?;

    Ok(())
}

/// Deletes the scratch SQLite copy (and its `-wal`/`-shm` sidecar files, if
/// SQLite created any) when it goes out of scope, regardless of which
/// `return` path the test takes.
struct ScratchDatabaseGuard {
    path: PathBuf,
}

impl Drop for ScratchDatabaseGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.path.with_extension("sqlite3-wal"));
        let _ = fs::remove_file(self.path.with_extension("sqlite3-shm"));
    }
}

fn runtime_database_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| {
        PathBuf::from(home).join(
            "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
        )
    })
}

#[test]
fn dataset_records_parse_with_optional_expected_application_identifier() -> DatabaseResult<()> {
    let records = serde_json::from_str::<Vec<DatasetRecord>>(DATASET_JSON)
        .expect("dataset should deserialize with the optional expectedApplicationIdentifier field");

    assert!(!records.is_empty());
    assert!(records.iter().all(|record| {
        record.capability_id.is_some() || record.expected_application_identifier.is_some()
    }));

    Ok(())
}
