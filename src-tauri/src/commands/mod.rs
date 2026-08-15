// File overview: Defines Tauri IPC commands that bridge the frontend to backend services.

use std::error::Error;
use std::fmt;

use crate::candidate_resolution::{self, CandidateResolutionError, RecommendationCandidate};
use crate::capability_discovery::CapabilityAnalysisSummary;
use crate::database;
use crate::database::models::PersistedDetectedApplicationRecord;
use crate::database::Repository;
use crate::device_analysis;
use crate::device_knowledge;
use crate::local_ai::{self, LocalModelRuntimeStatus, LocalModelSelectionError, OllamaProvider};
#[cfg(test)]
use crate::platform::DiscoveredApplication;
use crate::platform::{self, OsInfo, PlatformError, PlatformErrorKind};
use crate::recommendation_pipeline::{
    self, RecommendationPipelineError, RecommendationPipelineResult,
};
use crate::recommendation_ranking::{self, RankedRecommendation};
use crate::scan_diagnostics::{self, ScanDiagnostics};
use serde::Serialize;
use tauri::AppHandle;

pub type CommandResult<T> = Result<T, CommandError>;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub kind: CommandErrorKind,
    pub message: String,
    pub operation: Option<String>,
    pub platform: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandErrorKind {
    Backend,
    UnsupportedOperation,
    NotImplemented,
    PermissionDenied,
    DiscoveryFailed,
    LaunchFailed,
    InvalidTarget,
    UnknownCapability,
}

impl CommandError {
    fn backend(error: impl fmt::Display) -> Self {
        Self {
            kind: CommandErrorKind::Backend,
            message: error.to_string(),
            operation: None,
            platform: None,
        }
    }

    fn from_backend_error(error: Box<dyn Error + Send + Sync>) -> Self {
        if let Some(platform_error) = error.downcast_ref::<PlatformError>() {
            return Self::from_platform_error(platform_error);
        }

        Self::backend(error)
    }

    fn from_platform_error(error: &PlatformError) -> Self {
        Self {
            kind: command_error_kind(error.kind),
            message: error.message.clone(),
            operation: Some(error.operation.to_string()),
            platform: Some(error.platform.clone()),
        }
    }

    fn from_candidate_resolution_error(error: CandidateResolutionError, operation: &str) -> Self {
        match error {
            CandidateResolutionError::UnknownCapability { capability_id } => Self {
                kind: CommandErrorKind::UnknownCapability,
                message: format!("Unknown capability '{capability_id}'."),
                operation: Some(operation.to_string()),
                platform: None,
            },
            CandidateResolutionError::Repository { message } => Self {
                kind: CommandErrorKind::Backend,
                message,
                operation: Some(operation.to_string()),
                platform: None,
            },
        }
    }

    fn from_recommendation_pipeline_error(
        error: RecommendationPipelineError,
        operation: &str,
    ) -> Self {
        match error {
            RecommendationPipelineError::CandidateResolution(error) => {
                Self::from_candidate_resolution_error(error, operation)
            }
            RecommendationPipelineError::Repository { message }
            | RecommendationPipelineError::IntentEngine { message } => Self {
                kind: CommandErrorKind::Backend,
                message,
                operation: Some(operation.to_string()),
                platform: None,
            },
        }
    }

    fn from_local_model_selection_error(error: LocalModelSelectionError, operation: &str) -> Self {
        Self {
            kind: CommandErrorKind::Backend,
            message: error.to_string(),
            operation: Some(operation.to_string()),
            platform: None,
        }
    }
}

fn command_error_kind(kind: PlatformErrorKind) -> CommandErrorKind {
    match kind {
        PlatformErrorKind::UnsupportedOperation => CommandErrorKind::UnsupportedOperation,
        PlatformErrorKind::NotImplemented => CommandErrorKind::NotImplemented,
        PlatformErrorKind::PermissionDenied => CommandErrorKind::PermissionDenied,
        PlatformErrorKind::DiscoveryFailed => CommandErrorKind::DiscoveryFailed,
        PlatformErrorKind::LaunchFailed => CommandErrorKind::LaunchFailed,
        PlatformErrorKind::InvalidTarget => CommandErrorKind::InvalidTarget,
    }
}

#[cfg(debug_assertions)]
fn log_command(command_name: &str) {
    eprintln!("[ipc] {command_name} command invoked");
}

#[cfg(not(debug_assertions))]
fn log_command(_command_name: &str) {}

fn open_repository(app_handle: &AppHandle) -> CommandResult<Repository> {
    let database_path = database::database_path(app_handle).map_err(CommandError::backend)?;

    database::initialize_database(&database_path).map_err(CommandError::from_backend_error)
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum LocalAiEnrichmentScope {
    Platform,
    DetectedApplications(Vec<String>),
}

impl LocalAiEnrichmentScope {
    fn label(&self) -> &'static str {
        match self {
            Self::Platform => "manual platform",
            Self::DetectedApplications(_) => "automatic detected applications",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LocalAiEnrichmentJob {
    platform: String,
    scope: LocalAiEnrichmentScope,
    max_sources: Option<usize>,
}

fn schedule_automatic_local_ai_enrichment(
    app_handle: &AppHandle,
    platform: String,
    detected_application_ids: Vec<String>,
) {
    schedule_local_ai_enrichment_for_platform(
        app_handle,
        LocalAiEnrichmentJob {
            platform,
            scope: LocalAiEnrichmentScope::DetectedApplications(detected_application_ids),
            max_sources: None,
        },
    );
}

#[cfg(debug_assertions)]
fn log_scheduled_local_ai_enrichment_result(
    platform: &str,
    scope_label: &str,
    result: Result<CapabilityAnalysisSummary, String>,
) {
    match result {
        Ok(summary) => eprintln!(
            "[device-knowledge] {scope_label} local AI enrichment for {platform}: considered={}, analyzed={}, skipped={}, failed={}, batches={}, max_batch={}, evidence={}, embeddings={}",
            summary.sources_considered,
            summary.sources_analyzed,
            summary.sources_skipped,
            summary.sources_failed,
            summary.analysis_batches,
            summary.max_batch_sources,
            summary.evidence_records,
            summary.embeddings_written
        ),
        Err(error) => {
            eprintln!(
                "[device-knowledge] {scope_label} local AI enrichment for {platform} failed: {error}"
            )
        }
    }
}

fn schedule_local_ai_enrichment_for_platform(
    app_handle: &AppHandle,
    job: LocalAiEnrichmentJob,
) -> device_knowledge::DeviceKnowledgeDiagnostic {
    let app_handle = app_handle.clone();

    schedule_local_ai_enrichment_job(job, |job| {
        tauri::async_runtime::spawn_blocking(move || {
            let platform = job.platform.clone();
            let scope_label = job.scope.label();
            let result = run_scheduled_local_ai_enrichment(app_handle, job);

            #[cfg(not(debug_assertions))]
            {
                let _ = result;
            }

            #[cfg(debug_assertions)]
            {
                log_scheduled_local_ai_enrichment_result(&platform, scope_label, result);
            }
        });
    })
}

fn schedule_local_ai_enrichment_job(
    job: LocalAiEnrichmentJob,
    spawn_worker: impl FnOnce(LocalAiEnrichmentJob),
) -> device_knowledge::DeviceKnowledgeDiagnostic {
    let schedule_result = device_knowledge::try_mark_local_ai_enrichment_scheduled(&job.platform);

    if schedule_result.scheduled {
        spawn_worker(job);
    }

    schedule_result.diagnostic
}

fn run_scheduled_local_ai_enrichment(
    app_handle: AppHandle,
    job: LocalAiEnrichmentJob,
) -> Result<CapabilityAnalysisSummary, String> {
    let repository = open_repository(&app_handle).map_err(|error| error.message)?;
    let provider = OllamaProvider::default();

    match job.scope {
        LocalAiEnrichmentScope::Platform => device_knowledge::run_local_ai_enrichment_for_platform(
            &repository,
            &job.platform,
            &provider,
            &provider,
            job.max_sources,
        ),
        LocalAiEnrichmentScope::DetectedApplications(detected_application_ids) => {
            device_knowledge::run_local_ai_enrichment_for_detected_applications(
                &repository,
                &job.platform,
                &detected_application_ids,
                &provider,
                &provider,
                job.max_sources,
            )
        }
    }
    .map_err(|error| error.to_string())
}

fn with_device_knowledge_diagnostic(
    repository: &Repository,
    platform: &str,
    diagnostics: ScanDiagnostics,
) -> CommandResult<ScanDiagnostics> {
    let provider = OllamaProvider::default();
    let runtime_status = local_ai::local_model_runtime_status(repository, &provider)
        .map_err(CommandError::backend)?;
    let readiness = device_knowledge::LocalAiReadiness::from_runtime_status(&runtime_status);

    scan_diagnostics::with_device_knowledge_diagnostic(
        repository,
        platform,
        diagnostics,
        &readiness,
    )
    .map_err(CommandError::backend)
}

#[tauri::command]
pub fn get_os_info() -> CommandResult<OsInfo> {
    log_command("get_os_info");

    platform::current_platform_adapter()
        .os_info()
        .map_err(|error| CommandError::from_platform_error(&error))
}

#[cfg(test)]
pub fn scan_installed_applications_for_test() -> Result<Vec<DiscoveredApplication>, String> {
    log_command("scan_installed_applications_for_test");

    let applications = platform::current_platform_adapter()
        .discover_applications()
        .map_err(|error| error.to_string())?;

    #[cfg(debug_assertions)]
    eprintln!(
        "[test] scan_installed_applications_for_test returned {} applications",
        applications.len()
    );

    Ok(applications)
}

#[tauri::command]
pub fn get_detected_applications(
    app_handle: AppHandle,
) -> CommandResult<Vec<PersistedDetectedApplicationRecord>> {
    log_command("get_detected_applications");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    repository
        .list_persisted_detected_applications_for_platform(adapter.platform().as_str())
        .map_err(CommandError::backend)
}

#[tauri::command]
pub fn get_scan_diagnostics(app_handle: AppHandle) -> CommandResult<ScanDiagnostics> {
    log_command("get_scan_diagnostics");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    let diagnostics = device_analysis::load_cached_scan_diagnostics(&repository, adapter.as_ref())
        .map_err(CommandError::from_backend_error)?;

    with_device_knowledge_diagnostic(&repository, adapter.platform().as_str(), diagnostics)
}

#[tauri::command]
pub fn ensure_device_analysis(app_handle: AppHandle) -> CommandResult<ScanDiagnostics> {
    log_command("ensure_device_analysis");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    let diagnostics = device_analysis::ensure_device_analysis_with_local_ai_enrichment(
        &repository,
        adapter.as_ref(),
        |platform, detected_application_ids| {
            schedule_automatic_local_ai_enrichment(&app_handle, platform, detected_application_ids)
        },
    )
    .map_err(CommandError::from_backend_error)?;

    with_device_knowledge_diagnostic(&repository, adapter.platform().as_str(), diagnostics)
}

#[tauri::command]
pub fn force_device_analysis_rescan(app_handle: AppHandle) -> CommandResult<ScanDiagnostics> {
    log_command("force_device_analysis_rescan");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    let diagnostics = device_analysis::force_refresh_device_analysis_with_local_ai_enrichment(
        &repository,
        adapter.as_ref(),
        |platform, detected_application_ids| {
            schedule_automatic_local_ai_enrichment(&app_handle, platform, detected_application_ids)
        },
    )
    .map_err(CommandError::from_backend_error)?;

    with_device_knowledge_diagnostic(&repository, adapter.platform().as_str(), diagnostics)
}

#[tauri::command]
pub fn resolve_recommendation_candidates(
    app_handle: AppHandle,
    capability_id: String,
) -> CommandResult<Vec<RecommendationCandidate>> {
    log_command("resolve_recommendation_candidates");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    candidate_resolution::resolve_candidates(
        &repository,
        adapter.platform().as_str(),
        &capability_id,
    )
    .map_err(|error| {
        CommandError::from_candidate_resolution_error(error, "resolve_recommendation_candidates")
    })
}

#[tauri::command]
pub fn rank_recommendations_for_capability(
    app_handle: AppHandle,
    capability_id: String,
) -> CommandResult<Vec<RankedRecommendation>> {
    log_command("rank_recommendations_for_capability");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    recommendation_ranking::resolve_and_rank_candidates(
        &repository,
        adapter.platform().as_str(),
        &capability_id,
    )
    .map_err(|error| {
        CommandError::from_candidate_resolution_error(error, "rank_recommendations_for_capability")
    })
}

#[tauri::command]
pub fn get_recommendations_for_query(
    app_handle: AppHandle,
    query: String,
) -> CommandResult<RecommendationPipelineResult> {
    log_command("get_recommendations_for_query");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    recommendation_pipeline::get_recommendations_for_query(
        &repository,
        adapter.platform().as_str(),
        &query,
    )
    .map_err(|error| {
        CommandError::from_recommendation_pipeline_error(error, "get_recommendations_for_query")
    })
}

#[tauri::command]
pub fn get_local_model_runtime_status(
    app_handle: AppHandle,
) -> CommandResult<LocalModelRuntimeStatus> {
    log_command("get_local_model_runtime_status");

    let repository = open_repository(&app_handle)?;
    let provider = OllamaProvider::default();

    local_ai::local_model_runtime_status(&repository, &provider).map_err(CommandError::backend)
}

#[tauri::command]
pub fn select_local_intent_model(
    app_handle: AppHandle,
    model_id: String,
) -> CommandResult<LocalModelRuntimeStatus> {
    log_command("select_local_intent_model");

    let repository = open_repository(&app_handle)?;
    let provider = OllamaProvider::default();

    local_ai::select_local_intent_model(&repository, &provider, &model_id).map_err(|error| {
        CommandError::from_local_model_selection_error(error, "select_local_intent_model")
    })
}

#[tauri::command]
pub fn pull_local_intent_model(
    app_handle: AppHandle,
    model_id: String,
) -> CommandResult<LocalModelRuntimeStatus> {
    log_command("pull_local_intent_model");

    let repository = open_repository(&app_handle)?;
    let provider = OllamaProvider::default();

    local_ai::pull_and_select_local_intent_model(&repository, &provider, &model_id).map_err(
        |error| CommandError::from_local_model_selection_error(error, "pull_local_intent_model"),
    )
}

#[tauri::command]
pub fn pull_local_embedding_model(app_handle: AppHandle) -> CommandResult<LocalModelRuntimeStatus> {
    log_command("pull_local_embedding_model");

    let repository = open_repository(&app_handle)?;
    let provider = OllamaProvider::default();

    local_ai::pull_recommended_local_embedding_model(&repository, &provider).map_err(|error| {
        CommandError::from_local_model_selection_error(error, "pull_local_embedding_model")
    })
}

#[tauri::command]
pub fn analyze_dynamic_capabilities(
    app_handle: AppHandle,
    max_sources: Option<usize>,
) -> CommandResult<ScanDiagnostics> {
    log_command("analyze_dynamic_capabilities");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();
    let platform = adapter.platform();

    schedule_local_ai_enrichment_for_platform(
        &app_handle,
        LocalAiEnrichmentJob {
            platform: platform.to_string(),
            scope: LocalAiEnrichmentScope::Platform,
            max_sources,
        },
    );

    let diagnostics = device_analysis::load_cached_scan_diagnostics(&repository, adapter.as_ref())
        .map_err(CommandError::from_backend_error)?;

    with_device_knowledge_diagnostic(&repository, platform.as_str(), diagnostics)
}

#[tauri::command]
pub fn stop_local_ai_enrichment(app_handle: AppHandle) -> CommandResult<ScanDiagnostics> {
    log_command("stop_local_ai_enrichment");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();
    let platform = adapter.platform();

    device_knowledge::request_local_ai_enrichment_cancellation(platform.as_str());

    let diagnostics = device_analysis::load_cached_scan_diagnostics(&repository, adapter.as_ref())
        .map_err(CommandError::from_backend_error)?;

    with_device_knowledge_diagnostic(&repository, platform.as_str(), diagnostics)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;

    use crate::application_matching;
    use crate::device_knowledge::LocalAiEnrichmentStatus;
    use crate::recommendation_pipeline::RecommendationPipelineError;

    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn scan_installed_applications_test_helper_returns_real_macos_results() {
        let applications = scan_installed_applications_for_test()
            .expect("scan_installed_applications_for_test should complete");

        eprintln!(
            "scan_installed_applications_for_test returned {} applications",
            applications.len()
        );

        assert!(!applications.is_empty());
        assert!(applications
            .iter()
            .all(|application| application.platform == "macos"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn application_matching_backend_path_matches_seed_catalog() {
        let repository = crate::database::Repository::open_in_memory()
            .expect("in-memory repository should open");
        crate::database::seed_initial_data(&repository).expect("seed data should load");

        let catalog_applications = repository
            .list_applications()
            .expect("catalog applications should read");
        let discovered_applications = platform::current_platform_adapter()
            .discover_applications()
            .expect("macOS application scan should complete");
        let matches = application_matching::match_discovered_applications(
            discovered_applications,
            &catalog_applications,
        );
        let matched_count = matches
            .iter()
            .filter(|application_match| application_match.catalog_application.is_some())
            .count();

        eprintln!(
            "application matching backend path matched {} of {} applications",
            matched_count,
            matches.len()
        );

        assert!(!matches.is_empty());
        assert!(matched_count > 0);
    }

    #[test]
    fn recommendation_pipeline_failures_use_structured_ipc_error_model() {
        let error = CommandError::from_recommendation_pipeline_error(
            RecommendationPipelineError::IntentEngine {
                message: "keyword intent engine requires a capability catalog".to_string(),
            },
            "get_recommendations_for_query",
        );

        assert!(matches!(error.kind, CommandErrorKind::Backend));
        assert_eq!(
            error.operation.as_deref(),
            Some("get_recommendations_for_query")
        );
        assert_eq!(error.platform, None);
    }

    #[test]
    fn manual_scheduler_returns_before_background_worker_completes() {
        let platform = "macos-command-manual-scheduler-nonblocking".to_string();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (completed_tx, completed_rx) = mpsc::channel();

        let diagnostic = schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform,
                scope: LocalAiEnrichmentScope::Platform,
                max_sources: Some(8),
            },
            move |job| {
                std::thread::spawn(move || {
                    started_tx
                        .send(job)
                        .expect("fake worker start should be observable");
                    release_rx
                        .recv()
                        .expect("fake worker should wait for the test release signal");
                    completed_tx
                        .send(())
                        .expect("fake worker completion should be observable");
                });
            },
        );

        assert_eq!(
            diagnostic.enrichment_status,
            LocalAiEnrichmentStatus::Scheduled
        );
        let started_job = started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("fake worker should be spawned");
        assert_eq!(started_job.scope, LocalAiEnrichmentScope::Platform);
        assert_eq!(started_job.max_sources, Some(8));
        assert!(completed_rx.try_recv().is_err());

        release_tx
            .send(())
            .expect("fake worker release signal should send");
        completed_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("fake worker should complete after release");
    }

    #[test]
    fn shared_scheduler_handles_manual_and_automatic_scopes() {
        let jobs = Arc::new(Mutex::new(Vec::new()));

        let manual_jobs = Arc::clone(&jobs);
        schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform: "macos-command-shared-scheduler-manual".to_string(),
                scope: LocalAiEnrichmentScope::Platform,
                max_sources: Some(8),
            },
            move |job| {
                manual_jobs
                    .lock()
                    .expect("recorded jobs should be writable")
                    .push(job);
            },
        );

        let automatic_jobs = Arc::clone(&jobs);
        schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform: "macos-command-shared-scheduler-automatic".to_string(),
                scope: LocalAiEnrichmentScope::DetectedApplications(vec![
                    "detected-app-a".to_string()
                ]),
                max_sources: None,
            },
            move |job| {
                automatic_jobs
                    .lock()
                    .expect("recorded jobs should be writable")
                    .push(job);
            },
        );

        let jobs = jobs.lock().expect("recorded jobs should be readable");
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].scope, LocalAiEnrichmentScope::Platform);
        assert_eq!(
            jobs[1].scope,
            LocalAiEnrichmentScope::DetectedApplications(vec!["detected-app-a".to_string()])
        );
    }

    #[test]
    fn repeated_manual_scheduler_trigger_spawns_only_one_worker() {
        let platform = "macos-command-manual-scheduler-duplicate".to_string();
        let spawn_count = Arc::new(AtomicUsize::new(0));

        let first_count = Arc::clone(&spawn_count);
        let first = schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform: platform.clone(),
                scope: LocalAiEnrichmentScope::Platform,
                max_sources: Some(8),
            },
            move |_| {
                first_count.fetch_add(1, Ordering::SeqCst);
            },
        );
        let second_count = Arc::clone(&spawn_count);
        let second = schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform,
                scope: LocalAiEnrichmentScope::Platform,
                max_sources: Some(8),
            },
            move |_| {
                second_count.fetch_add(1, Ordering::SeqCst);
            },
        );

        assert_eq!(first.enrichment_status, LocalAiEnrichmentStatus::Scheduled);
        assert_eq!(second.enrichment_status, LocalAiEnrichmentStatus::Scheduled);
        assert_eq!(spawn_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stop_can_be_requested_after_manual_scheduler_returns() {
        let platform = "macos-command-manual-scheduler-stop".to_string();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        schedule_local_ai_enrichment_job(
            LocalAiEnrichmentJob {
                platform: platform.clone(),
                scope: LocalAiEnrichmentScope::Platform,
                max_sources: Some(8),
            },
            move |_| {
                std::thread::spawn(move || {
                    started_tx
                        .send(())
                        .expect("fake worker start should be observable");
                    release_rx
                        .recv()
                        .expect("fake worker should wait for the test release signal");
                });
            },
        );
        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("fake worker should be spawned");

        let stopped = device_knowledge::request_local_ai_enrichment_cancellation(&platform);
        assert_eq!(
            stopped.enrichment_status,
            LocalAiEnrichmentStatus::Scheduled
        );
        assert_eq!(
            stopped.reason.as_deref(),
            Some("Stopping Local AI documentation analysis.")
        );

        release_tx
            .send(())
            .expect("fake worker release signal should send");
    }
}
