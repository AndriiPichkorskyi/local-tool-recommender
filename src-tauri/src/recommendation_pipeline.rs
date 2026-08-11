use std::error::Error;
use std::fmt;

use serde::Serialize;

use crate::candidate_resolution::{self, CandidateResolutionError};
use crate::database::models::{CapabilityExampleRecord, CapabilityRecord};
use crate::database::Repository;
use crate::keyword_intent_engine::{
    IntentClassification, IntentClassificationStatus, IntentExample, KeywordIntentEngine,
    KeywordIntentEngineError,
};
use crate::local_model_intent::{self, LocalModelProvider, OllamaProvider};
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
    let provider = OllamaProvider::default();

    get_recommendations_for_query_with_provider(repository, platform, query, &provider)
}

pub(crate) fn get_recommendations_for_query_with_provider<P>(
    repository: &Repository,
    platform: &str,
    query: &str,
    local_model_provider: &P,
) -> RecommendationPipelineResultValue<RecommendationPipelineResult>
where
    P: LocalModelProvider,
{
    let normalized_query = normalize_query(query);
    let capabilities = repository.list_capabilities()?;
    let intent_engine = keyword_intent_engine_from_repository(repository, &capabilities)?;
    let local_model_status =
        local_model_intent::local_model_runtime_status(repository, local_model_provider)?;
    let intent = local_model_intent::classify_intent_with_local_model_fallback(
        local_model_provider,
        local_model_status.selected_model.as_deref(),
        &normalized_query,
        &capabilities,
        &intent_engine,
    );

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
        .expect("matched intent includes a capability id");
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
    capabilities: &[CapabilityRecord],
) -> RecommendationPipelineResultValue<KeywordIntentEngine> {
    let capability_ids = capabilities
        .iter()
        .map(|capability| capability.id.clone())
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
    use crate::local_model_intent::{
        self, LocalModelClassification, LocalModelClassificationRequest, LocalModelInfo,
        LocalModelProvider, LocalModelProviderError, LocalModelProviderResult,
        LocalModelProviderStatus, OllamaProvider, KEYWORD_FALLBACK_INTENT_METHOD,
        LOCAL_MODEL_INTENT_METHOD, LOCAL_MODEL_SELECTED_SETTING_KEY, OLLAMA_PROVIDER_NAME,
        RECOMMENDED_LOCAL_INTENT_MODEL_ID,
    };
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

        let result = run_pipeline(&repository, "merge pdf files")?;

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

        let result = run_pipeline(&repository, "Об'єднати кілька PDF в один файл")?;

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

        let result = run_pipeline(&repository, "Take a screenshot of the active window")?;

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

        let result = run_pipeline(&repository, "What should I cook tonight?")?;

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

        let result = run_pipeline(&repository, "compress video")?;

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

        let result = run_pipeline(&repository, "record my screen")?;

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

        let result = run_pipeline(&repository, "take a screenshot")?;

        assert_eq!(result.intent.method, KEYWORD_FALLBACK_INTENT_METHOD);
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

        let result = run_pipeline(&repository, "Unpack this zip archive")?;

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

        let result = run_pipeline(&repository, "take a screenshot")?;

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

        let unknown = run_pipeline(&repository, "What should I cook tonight?")?;
        let no_candidates = run_pipeline(&repository, "compress video")?;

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

        let error = run_pipeline(&repository, "merge pdf")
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

        let first = run_pipeline(&repository, "merge pdf files")?;
        let second = run_pipeline(&repository, "merge pdf files")?;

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

        let result = run_pipeline(&repository, "merge pdf")?;

        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));

        Ok(())
    }

    #[test]
    fn valid_local_model_intent_enters_normal_candidate_and_ranking_pipeline() -> DatabaseResult<()>
    {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;
        let provider = ReadyLocalModelProvider {
            capability_id: Some("pdf.merge".to_string()),
            confidence: 0.88,
        };

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "combine documents",
            &provider,
        )?;

        assert_eq!(result.intent.method, LOCAL_MODEL_INTENT_METHOD);
        assert_eq!(result.intent.capability_id.as_deref(), Some("pdf.merge"));
        assert_eq!(result.status, RecommendationPipelineStatus::Recommendations);
        assert_eq!(
            result.recommendations[0].candidate.detected_application.id,
            "detected-preview"
        );
        assert!(result.recommendations[0].ranking_score > 0.0);

        Ok(())
    }

    #[test]
    fn local_model_does_not_make_unbacked_candidate_eligible() -> DatabaseResult<()> {
        let repository = seeded_repository_with_candidate(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
            "pdf.merge",
            0.85,
        )?;
        let provider = ReadyLocalModelProvider {
            capability_id: Some("video.compress".to_string()),
            confidence: 0.91,
        };

        let result = get_recommendations_for_query_with_provider(
            &repository,
            PLATFORM,
            "make this file smaller",
            &provider,
        )?;

        assert_eq!(result.intent.method, LOCAL_MODEL_INTENT_METHOD);
        assert_eq!(
            result.intent.capability_id.as_deref(),
            Some("video.compress")
        );
        assert_eq!(result.status, RecommendationPipelineStatus::NoCandidates);
        assert_eq!(result.candidate_count, 0);
        assert!(result.recommendations.is_empty());

        Ok(())
    }

    #[ignore = "requires a running local Ollama service and an installed evaluated model"]
    #[test]
    fn real_ollama_recommendation_pipeline_smoke() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let provider = OllamaProvider::default();
        let status = local_model_intent::local_model_runtime_status(&repository, &provider)?;

        if !status.available {
            eprintln!("real Ollama pipeline smoke skipped: Ollama is not available");
            return Ok(());
        }

        let selected_model = status
            .selected_model
            .clone()
            .unwrap_or_else(|| RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string());
        let selected_model_available = status.models.iter().any(|model| {
            model.compatible && (model.model == selected_model || model.name == selected_model)
        });

        if !selected_model_available {
            eprintln!(
                "real Ollama pipeline smoke skipped: evaluated model '{selected_model}' is not installed"
            );
            return Ok(());
        }

        repository.upsert_application_setting(LOCAL_MODEL_SELECTED_SETTING_KEY, &selected_model)?;

        let mut local_model_results = 0;
        for query in [
            "record my screen",
            "merge several pdf files",
            "compress this video",
            "extract text from image",
            "потрібно записати екран",
            "створити архів",
            "витягнути текст із фото",
            "What should I cook tonight?",
        ] {
            let result = get_recommendations_for_query(&repository, PLATFORM, query)?;
            eprintln!(
                "real Ollama pipeline smoke query='{query}' method={} status={:?} intent={:?} confidence={:.3}",
                result.intent.method,
                result.status,
                result.intent.capability_id,
                result.intent.confidence
            );

            if result.intent.method == LOCAL_MODEL_INTENT_METHOD {
                local_model_results += 1;
            }
        }

        assert!(
            local_model_results > 0,
            "at least one representative query should complete through the real local model"
        );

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
            match run_pipeline(&repository, query) {
                Ok(result) => eprintln!("{}", pipeline_smoke_summary(query, &result)),
                Err(error) => eprintln!("pipeline smoke '{query}' failed: {error}"),
            }
        }
    }

    fn run_pipeline(
        repository: &Repository,
        query: &str,
    ) -> RecommendationPipelineResultValue<RecommendationPipelineResult> {
        let provider = UnavailableLocalModelProvider;

        get_recommendations_for_query_with_provider(repository, PLATFORM, query, &provider)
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

    struct UnavailableLocalModelProvider;

    impl LocalModelProvider for UnavailableLocalModelProvider {
        fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
            Err(LocalModelProviderError::Unavailable {
                message: "Ollama is not running".to_string(),
            })
        }

        fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
            self.status().map(|status| status.models)
        }

        fn classify(
            &self,
            _request: LocalModelClassificationRequest,
        ) -> LocalModelProviderResult<LocalModelClassification> {
            Err(LocalModelProviderError::Unavailable {
                message: "Ollama is not running".to_string(),
            })
        }

        fn pull_model(
            &self,
            model_id: &str,
        ) -> LocalModelProviderResult<crate::local_model_intent::LocalModelPullResult> {
            Ok(crate::local_model_intent::LocalModelPullResult {
                model_id: model_id.to_string(),
                status: "unused".to_string(),
            })
        }
    }

    struct ReadyLocalModelProvider {
        capability_id: Option<String>,
        confidence: f64,
    }

    impl LocalModelProvider for ReadyLocalModelProvider {
        fn status(&self) -> LocalModelProviderResult<LocalModelProviderStatus> {
            Ok(LocalModelProviderStatus {
                provider: OLLAMA_PROVIDER_NAME.to_string(),
                available: true,
                models: vec![LocalModelInfo {
                    name: RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string(),
                    model: RECOMMENDED_LOCAL_INTENT_MODEL_ID.to_string(),
                    modified_at: None,
                    size_bytes: Some(523_000_000),
                    digest: Some("fixture".to_string()),
                    family: Some("qwen3".to_string()),
                    parameter_size: Some("752M".to_string()),
                    quantization_level: Some("Q4_K_M".to_string()),
                    evaluated: true,
                    compatible: true,
                    recommended: true,
                    selected: true,
                }],
                version: Some("0.23.3-rc1".to_string()),
            })
        }

        fn list_models(&self) -> LocalModelProviderResult<Vec<LocalModelInfo>> {
            self.status().map(|status| status.models)
        }

        fn classify(
            &self,
            _request: LocalModelClassificationRequest,
        ) -> LocalModelProviderResult<LocalModelClassification> {
            Ok(LocalModelClassification {
                capability_id: self.capability_id.clone(),
                confidence: self.confidence,
                alternatives: Vec::new(),
                raw_response: "{}".to_string(),
                metrics: None,
            })
        }

        fn pull_model(
            &self,
            model_id: &str,
        ) -> LocalModelProviderResult<crate::local_model_intent::LocalModelPullResult> {
            Ok(crate::local_model_intent::LocalModelPullResult {
                model_id: model_id.to_string(),
                status: "unused".to_string(),
            })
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
