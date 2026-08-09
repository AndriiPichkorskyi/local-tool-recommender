use std::error::Error;
use std::fmt;

use serde::Serialize;

use crate::candidate_resolution::{self, CandidateResolutionError};
use crate::database::models::CapabilityExampleRecord;
use crate::database::Repository;
use crate::keyword_intent_engine::{
    IntentClassification, IntentClassificationStatus, IntentExample, KeywordIntentEngine,
    KeywordIntentEngineError,
};
use crate::query_normalization::{normalize_query, QueryLanguage};
use crate::recommendation_explanation::{self, ExplainedRecommendation};
use crate::recommendation_ranking;

pub type RecommendationPipelineResultValue<T> = Result<T, RecommendationPipelineError>;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationPipelineResult {
    pub original_query: String,
    pub normalized_query: String,
    pub language: QueryLanguage,
    pub tokens: Vec<String>,
    pub intent: IntentClassification,
    pub status: RecommendationPipelineStatus,
    pub candidate_count: usize,
    pub recommendations: Vec<ExplainedRecommendation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecommendationPipelineStatus {
    Recommendations,
    UnknownIntent,
    NoCandidates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecommendationPipelineError {
    Repository { message: String },
    IntentEngine { message: String },
    CandidateResolution(CandidateResolutionError),
}

impl fmt::Display for RecommendationPipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository { message } => formatter.write_str(message),
            Self::IntentEngine { message } => formatter.write_str(message),
            Self::CandidateResolution(error) => error.fmt(formatter),
        }
    }
}

impl Error for RecommendationPipelineError {}

impl From<rusqlite::Error> for RecommendationPipelineError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

impl From<KeywordIntentEngineError> for RecommendationPipelineError {
    fn from(error: KeywordIntentEngineError) -> Self {
        Self::IntentEngine {
            message: error.to_string(),
        }
    }
}

impl From<CandidateResolutionError> for RecommendationPipelineError {
    fn from(error: CandidateResolutionError) -> Self {
        Self::CandidateResolution(error)
    }
}

pub(crate) fn get_recommendations_for_query(
    repository: &Repository,
    platform: &str,
    query: &str,
) -> RecommendationPipelineResultValue<RecommendationPipelineResult> {
    let normalized_query = normalize_query(query);
    let intent_engine = keyword_intent_engine_from_repository(repository)?;
    let intent = intent_engine.classify(&normalized_query);

    if intent.status == IntentClassificationStatus::Unknown {
        return Ok(RecommendationPipelineResult {
            original_query: normalized_query.original,
            normalized_query: normalized_query.normalized,
            language: normalized_query.language,
            tokens: normalized_query.tokens,
            intent,
            status: RecommendationPipelineStatus::UnknownIntent,
            candidate_count: 0,
            recommendations: Vec::new(),
        });
    }

    let capability_id = intent
        .capability_id
        .as_deref()
        .expect("matched keyword intent includes a capability id");
    let candidates = candidate_resolution::resolve_candidates(repository, platform, capability_id)?;
    let candidate_count = candidates.len();

    if candidates.is_empty() {
        return Ok(RecommendationPipelineResult {
            original_query: normalized_query.original,
            normalized_query: normalized_query.normalized,
            language: normalized_query.language,
            tokens: normalized_query.tokens,
            intent,
            status: RecommendationPipelineStatus::NoCandidates,
            candidate_count,
            recommendations: Vec::new(),
        });
    }

    let ranked_recommendations = recommendation_ranking::rank_candidates(capability_id, candidates);
    let recommendations = recommendation_explanation::explain_ranked_recommendations(
        ranked_recommendations,
        normalized_query.language,
    );
    let status = if recommendations.is_empty() {
        RecommendationPipelineStatus::NoCandidates
    } else {
        RecommendationPipelineStatus::Recommendations
    };

    Ok(RecommendationPipelineResult {
        original_query: normalized_query.original,
        normalized_query: normalized_query.normalized,
        language: normalized_query.language,
        tokens: normalized_query.tokens,
        intent,
        status,
        candidate_count,
        recommendations,
    })
}

fn keyword_intent_engine_from_repository(
    repository: &Repository,
) -> RecommendationPipelineResultValue<KeywordIntentEngine> {
    let capability_ids = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<Vec<_>>();
    let examples = repository
        .list_capability_examples()?
        .into_iter()
        .map(intent_example_from_record)
        .collect::<Vec<_>>();

    Ok(KeywordIntentEngine::new(capability_ids, examples)?)
}

fn intent_example_from_record(record: CapabilityExampleRecord) -> IntentExample {
    IntentExample::with_id(
        record.id,
        record.capability_id,
        record.text,
        record.language,
    )
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use std::path::PathBuf;

    use crate::database::models::{
        CapabilityEvidenceRecord, CapabilityRecord, DetectedApplicationRecord,
    };
    use crate::database::{seed_initial_data, DatabaseResult, Repository};
    use crate::keyword_intent_engine::KEYWORD_INTENT_METHOD;
    use crate::recommendation_explanation::{ExplainedRecommendation, ExplanationReasonKind};

    use super::*;

    const PLATFORM: &str = "macos";
    const ALL_CAPABILITY_IDS: &[&str] = &[
        "screen.capture",
        "screen.record",
        "image.ocr",
        "image.resize",
        "image.convert",
        "video.compress",
        "video.convert",
        "pdf.merge",
        "pdf.split",
        "files.batch_rename",
        "files.archive",
        "system.info",
    ];

    #[test]
    fn recognizable_query_returns_ranked_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let result = get_recommendations_for_query(&repository, PLATFORM, "merge pdf files")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.candidate_count, 1);
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-preview"
        );

        Ok(())
    }

    #[test]
    fn ukrainian_recognizable_query_returns_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let result = get_recommendations_for_query(
            &repository,
            PLATFORM,
            "Об'єднати кілька PDF в один файл",
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.language, QueryLanguage::Ukrainian);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].explanation.language,
            QueryLanguage::Ukrainian
        );

        Ok(())
    }

    #[test]
    fn english_recognizable_query_returns_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = get_recommendations_for_query(
            &repository,
            PLATFORM,
            "Take a screenshot of the active window",
        )?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.language, QueryLanguage::English);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );
        assert_eq!(result.recommendations.len(), 1);
        assert_eq!(
            result.recommendations[0].explanation.language,
            QueryLanguage::English
        );

        Ok(())
    }

    #[test]
    fn unknown_query_returns_unknown_intent_without_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository()?;

        let result =
            get_recommendations_for_query(&repository, PLATFORM, "What should I cook tonight?")?;

        assert_eq!(result.status, RecommendationPipelineStatus::UnknownIntent);
        assert_eq!(result.intent.status, IntentClassificationStatus::Unknown);
        assert_eq!(result.intent.capability_id, None);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn recognized_capability_without_local_candidates_returns_no_candidates() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;

        let result = get_recommendations_for_query(&repository, PLATFORM, "compress video")?;

        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("video.compress")
        );
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn successful_result_contains_at_most_three_recommendations() -> DatabaseResult<()> {
        let repository = seeded_repository()?;

        for index in 0..4 {
            let detected_application_id = format!("detected-recorder-{index}");
            repository.upsert_detected_application(&detected_application(
                &detected_application_id,
                &format!("Recorder {index}"),
                None,
            ))?;
            repository.upsert_capability_evidence(&capability_evidence(
                &format!("evidence-recorder-{index}"),
                &detected_application_id,
                "screen.record",
                0.95 - (index as f64 * 0.05),
            ))?;
        }

        let result = get_recommendations_for_query(&repository, PLATFORM, "record my screen")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.candidate_count, 4);
        assert_eq!(result.recommendations.len(), 3);

        Ok(())
    }

    #[test]
    fn intent_confidence_method_and_alternatives_are_preserved() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = get_recommendations_for_query(&repository, PLATFORM, "take a screenshot")?;

        assert_eq!(result.intent.method, KEYWORD_INTENT_METHOD);
        assert!(result.intent.confidence > 0.0);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("screen.capture")
        );
        assert!(result.intent.alternatives.len() <= 3);

        Ok(())
    }

    #[test]
    fn ranking_score_and_factors_are_preserved() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-archive",
            "Archive Utility",
            Some("macos-archive-utility"),
            "files.archive",
            0.95,
        )?;

        let result =
            get_recommendations_for_query(&repository, PLATFORM, "Unpack this zip archive")?;

        let recommendation = result
            .recommendations
            .first()
            .expect("pipeline should return a ranked recommendation");

        assert!(recommendation.ranking_score > 0.0);
        assert!(!recommendation.factors.is_empty());

        Ok(())
    }

    #[test]
    fn successful_pipeline_recommendations_include_explanations() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
            "screen.capture",
            0.95,
        )?;

        let result = get_recommendations_for_query(&repository, PLATFORM, "take a screenshot")?;

        let recommendation = result
            .recommendations
            .first()
            .expect("pipeline should return an explained recommendation");

        assert!(!recommendation.explanation.reasons.is_empty());
        assert_eq!(recommendation.explanation.language, QueryLanguage::English);
        assert!(recommendation
            .explanation
            .reasons
            .iter()
            .any(|reason| reason.kind == ExplanationReasonKind::CapabilityEvidence));

        Ok(())
    }

    #[test]
    fn unknown_and_no_candidate_pipeline_states_do_not_fabricate_explanations() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;

        let unknown =
            get_recommendations_for_query(&repository, PLATFORM, "What should I cook tonight?")?;
        let no_candidates = get_recommendations_for_query(&repository, PLATFORM, "compress video")?;

        assert_eq!(unknown.status, RecommendationPipelineStatus::UnknownIntent);
        assert!(unknown.recommendations.is_empty());
        assert_eq!(
            no_candidates.status,
            RecommendationPipelineStatus::NoCandidates
        );
        assert!(no_candidates.recommendations.is_empty());

        Ok(())
    }

    #[test]
    fn invalid_pipeline_setup_returns_structured_error() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let error = get_recommendations_for_query(&repository, PLATFORM, "merge pdf")
            .expect_err("empty capability catalog should be an infrastructure error");

        assert!(matches!(
            error,
            RecommendationPipelineError::IntentEngine { .. }
        ));

        Ok(())
    }

    #[test]
    fn same_query_and_device_state_are_deterministic() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;

        let first = get_recommendations_for_query(&repository, PLATFORM, "merge pdf files")?;
        let second = get_recommendations_for_query(&repository, PLATFORM, "merge pdf files")?;

        assert_eq!(first, second);

        Ok(())
    }

    #[test]
    fn runtime_pipeline_does_not_require_evaluation_dataset() -> DatabaseResult<()> {
        let repository = repository_with_capabilities_only()?;
        assert_eq!(repository.count_capability_examples()?, 0);
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-tool",
            "PDF Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pdf-tool",
            "detected-pdf-tool",
            "pdf.merge",
            0.85,
        ))?;

        let result = get_recommendations_for_query(&repository, PLATFORM, "merge pdf")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_persisted_database_read_only_pipeline_smoke() {
        let Some(database_path) = runtime_database_path() else {
            eprintln!("read-only pipeline smoke skipped: HOME is not set");
            return;
        };

        if !database_path.exists() {
            eprintln!(
                "read-only pipeline smoke skipped: runtime database does not exist at {}",
                database_path.display()
            );
            return;
        }

        let repository = match Repository::open_existing_read_only(&database_path) {
            Ok(repository) => repository,
            Err(error) => {
                eprintln!(
                    "read-only pipeline smoke skipped: could not open {} read-only: {error}",
                    database_path.display()
                );
                return;
            }
        };

        for query in [
            "merge several pdf files",
            "зробити скріншот",
            "record my screen",
            "показати інформацію про систему",
            "створити архів",
            "What should I cook tonight?",
            "extract text from image",
        ] {
            match get_recommendations_for_query(&repository, PLATFORM, query) {
                Ok(result) => eprintln!("{}", pipeline_smoke_summary(query, &result)),
                Err(error) => eprintln!("pipeline smoke '{query}' failed: {error}"),
            }
        }
    }

    fn seeded_repository() -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        Ok(repository)
    }

    fn seeded_repository_with_candidate(
        detected_application_id: &str,
        name: &str,
        application_id: Option<&str>,
        capability_id: &str,
        confidence: f64,
    ) -> DatabaseResult<Repository> {
        let repository = seeded_repository()?;

        repository.upsert_detected_application(&detected_application(
            detected_application_id,
            name,
            application_id,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            &format!("evidence-{detected_application_id}-{capability_id}"),
            detected_application_id,
            capability_id,
            confidence,
        ))?;

        Ok(repository)
    }

    fn repository_with_capabilities_only() -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;

        for capability_id in ALL_CAPABILITY_IDS {
            repository.upsert_capability(&CapabilityRecord {
                id: capability_id.to_string(),
                name: capability_id.to_string(),
                description: format!("{capability_id} capability"),
            })?;
        }

        Ok(repository)
    }

    fn detected_application(
        id: &str,
        name: &str,
        application_id: Option<&str>,
    ) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: application_id.map(str::to_string),
            identifier: Some(format!("com.example.{id}")),
            match_method: if application_id.is_some() {
                "identifier".to_string()
            } else {
                "unmatched".to_string()
            },
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: Some("1.0".to_string()),
            platform: PLATFORM.to_string(),
            detected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn capability_evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        confidence: f64,
    ) -> CapabilityEvidenceRecord {
        CapabilityEvidenceRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            capability_id: capability_id.to_string(),
            source_type: "curated_catalog".to_string(),
            source_reference: format!("application_capabilities:{detected_application_id}"),
            evidence_text: format!("Fixture evidence for {capability_id}."),
            confidence,
            inference_method: "curated".to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    #[cfg(target_os = "macos")]
    fn pipeline_smoke_summary(query: &str, result: &RecommendationPipelineResult) -> String {
        format!(
            "pipeline smoke query='{query}' normalized='{}' status={:?} intent={:?} intentConfidence={:.2} candidates={} ranked={}",
            result.normalized_query,
            result.status,
            result.intent.capability_id,
            result.intent.confidence,
            result.candidate_count,
            ranked_summary(&result.recommendations)
        )
    }

    #[cfg(target_os = "macos")]
    fn ranked_summary(recommendations: &[ExplainedRecommendation]) -> String {
        if recommendations.is_empty() {
            return "none".to_string();
        }

        recommendations
            .iter()
            .map(|recommendation| {
                format!(
                    "{} {:.2} lang={:?} reasons=[{}]",
                    recommendation.candidate.detected_application.name,
                    recommendation.ranking_score,
                    recommendation.explanation.language,
                    recommendation
                        .explanation
                        .reasons
                        .iter()
                        .map(|reason| format!("{:?}:{}", reason.kind, reason.text))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[cfg(target_os = "macos")]
    fn runtime_database_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
    }
}
