// File overview: Tracks Device Knowledge enrichment state, progress, cancellation, and background worker execution.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::capability_discovery::{
    self, CapabilityAnalysisControl, CapabilityAnalysisSummary, CapabilityDiscoveryError,
    CapabilityEmbeddingProvider, CapabilityExtractionProvider, CAPABILITY_EMBEDDING_MODEL_ID,
    CAPABILITY_EXTRACTION_MODEL_ID,
};
use crate::database::Repository;
use crate::local_ai::{self, LocalModelProviderError, LocalModelRuntimeStatus};
use serde::Serialize;

static LOCAL_AI_ENRICHMENT_STATE: OnceLock<Mutex<BTreeMap<String, RuntimeEnrichmentState>>> =
    OnceLock::new();
static LOCAL_AI_ENRICHMENT_CANCELLATION: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKnowledgeCompleteness {
    Ready,
    Indexing,
    Partial,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalAiEnrichmentStatus {
    Scheduled,
    Running,
    Ready,
    Degraded,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceKnowledgeDiagnostic {
    pub completeness: DeviceKnowledgeCompleteness,
    pub enrichment_status: LocalAiEnrichmentStatus,
    pub reason: Option<String>,
    pub last_updated_at: Option<String>,
    pub last_summary: Option<CapabilityAnalysisSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalAiEnrichmentScheduleResult {
    pub diagnostic: DeviceKnowledgeDiagnostic,
    pub scheduled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalAiReadiness {
    known: bool,
    available: bool,
    ready: bool,
    embedding_ready: bool,
    error: Option<String>,
}

impl LocalAiReadiness {
    pub fn unknown() -> Self {
        Self {
            known: false,
            available: false,
            ready: false,
            embedding_ready: false,
            error: None,
        }
    }

    pub fn from_runtime_status(status: &LocalModelRuntimeStatus) -> Self {
        Self {
            known: true,
            available: status.available,
            ready: status.ready,
            embedding_ready: status.embedding_ready,
            error: status.error.clone(),
        }
    }
}

pub fn run_local_ai_enrichment_for_platform<E, M>(
    repository: &Repository,
    platform: &str,
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
) -> Result<CapabilityAnalysisSummary, CapabilityDiscoveryError>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    run_local_ai_enrichment(platform, |control| {
        capability_discovery::analyze_dynamic_capabilities_for_platform_with_control(
            repository,
            platform,
            extractor,
            embedder,
            max_sources,
            control,
        )
    })
}

pub fn run_local_ai_enrichment_for_detected_applications<E, M>(
    repository: &Repository,
    platform: &str,
    detected_application_ids: &[String],
    extractor: &E,
    embedder: &M,
    max_sources: Option<usize>,
) -> Result<CapabilityAnalysisSummary, CapabilityDiscoveryError>
where
    E: CapabilityExtractionProvider,
    M: CapabilityEmbeddingProvider,
{
    run_local_ai_enrichment(platform, |control| {
        capability_discovery::analyze_dynamic_capabilities_for_detected_applications_with_control(
            repository,
            platform,
            detected_application_ids,
            extractor,
            embedder,
            max_sources,
            control,
        )
    })
}

fn run_local_ai_enrichment<F>(
    platform: &str,
    analyze: F,
) -> Result<CapabilityAnalysisSummary, CapabilityDiscoveryError>
where
    F: FnOnce(
        CapabilityAnalysisControl,
    ) -> Result<CapabilityAnalysisSummary, CapabilityDiscoveryError>,
{
    let Some(_guard) = LocalAiEnrichmentRun::try_acquire(platform)? else {
        return Ok(already_running_summary(platform));
    };

    if local_ai_enrichment_cancellation_requested(platform) {
        let summary = cancelled_summary();
        clear_local_ai_enrichment_cancellation(platform);
        finish_local_ai_enrichment(platform, LocalAiEnrichmentStatus::Cancelled, &summary);

        return Ok(summary);
    }

    let result = analyze(analysis_control(platform));
    clear_local_ai_enrichment_cancellation(platform);

    match &result {
        Ok(summary) => finish_local_ai_enrichment(platform, status_from_summary(summary), summary),
        Err(error) => fail_local_ai_enrichment(platform, error),
    }

    result
}

pub fn request_local_ai_enrichment_cancellation(platform: &str) -> DeviceKnowledgeDiagnostic {
    let mut should_request_cancellation = false;

    set_runtime_state_if(platform, |current| {
        let current = current?;

        if !matches!(
            current.status,
            LocalAiEnrichmentStatus::Scheduled | LocalAiEnrichmentStatus::Running
        ) {
            return Some(current);
        }

        should_request_cancellation = true;

        Some(RuntimeEnrichmentState {
            status: current.status,
            reason: Some("Stopping Local AI documentation analysis.".to_string()),
            updated_at: Some(runtime_timestamp()),
            summary: current.summary,
        })
    });

    if should_request_cancellation {
        set_local_ai_enrichment_cancellation(platform);
        local_ai::notify_local_ai_inference_gate();
    } else {
        clear_local_ai_enrichment_cancellation(platform);
    }

    runtime_diagnostic(platform).unwrap_or_else(default_ready_diagnostic)
}

pub fn try_mark_local_ai_enrichment_scheduled(platform: &str) -> LocalAiEnrichmentScheduleResult {
    let mut scheduled = false;

    set_runtime_state_if(platform, |current| {
        if current.as_ref().is_some_and(|state| {
            matches!(
                state.status,
                LocalAiEnrichmentStatus::Scheduled | LocalAiEnrichmentStatus::Running
            )
        }) {
            return current;
        }

        scheduled = true;

        Some(RuntimeEnrichmentState {
            status: LocalAiEnrichmentStatus::Scheduled,
            reason: Some("Local AI enrichment has been scheduled.".to_string()),
            updated_at: Some(runtime_timestamp()),
            summary: None,
        })
    });

    LocalAiEnrichmentScheduleResult {
        diagnostic: runtime_diagnostic(platform).unwrap_or_else(default_ready_diagnostic),
        scheduled,
    }
}

pub fn device_knowledge_diagnostic(
    repository: &Repository,
    platform: &str,
    readiness: &LocalAiReadiness,
) -> rusqlite::Result<DeviceKnowledgeDiagnostic> {
    let persisted = persisted_analysis_snapshot(repository, platform)?;

    Ok(derive_device_knowledge_diagnostic(
        runtime_state(platform).as_ref(),
        &persisted,
        readiness,
    ))
}

fn already_running_summary(platform: &str) -> CapabilityAnalysisSummary {
    CapabilityAnalysisSummary {
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        errors: vec![format!(
            "local AI enrichment already running for platform '{platform}'"
        )],
        ..CapabilityAnalysisSummary::default()
    }
}

fn finish_local_ai_enrichment(
    platform: &str,
    status: LocalAiEnrichmentStatus,
    summary: &CapabilityAnalysisSummary,
) {
    let reason = match status {
        LocalAiEnrichmentStatus::Ready => {
            Some("Local AI enrichment completed successfully.".to_string())
        }
        LocalAiEnrichmentStatus::Degraded => Some(
            "Local AI enrichment is unavailable; base Device Knowledge remains usable.".to_string(),
        ),
        LocalAiEnrichmentStatus::Failed => {
            Some("Local AI enrichment failed; base Device Knowledge remains usable.".to_string())
        }
        LocalAiEnrichmentStatus::Cancelled => {
            Some("Analysis was stopped; completed Device Knowledge remains usable.".to_string())
        }
        LocalAiEnrichmentStatus::Scheduled | LocalAiEnrichmentStatus::Running => None,
    };

    set_runtime_state(
        platform,
        RuntimeEnrichmentState {
            status,
            reason,
            updated_at: Some(runtime_timestamp()),
            summary: Some(summary.clone()),
        },
    );
}

fn fail_local_ai_enrichment(platform: &str, error: &CapabilityDiscoveryError) {
    let status = if error_is_degraded(error) {
        LocalAiEnrichmentStatus::Degraded
    } else {
        LocalAiEnrichmentStatus::Failed
    };
    let reason = if status == LocalAiEnrichmentStatus::Degraded {
        "Local AI enrichment is unavailable; base Device Knowledge remains usable."
    } else {
        "Local AI enrichment failed; base Device Knowledge remains usable."
    };

    set_runtime_state(
        platform,
        RuntimeEnrichmentState {
            status,
            reason: Some(reason.to_string()),
            updated_at: Some(runtime_timestamp()),
            summary: None,
        },
    );
}

fn status_from_summary(summary: &CapabilityAnalysisSummary) -> LocalAiEnrichmentStatus {
    if summary.cancelled {
        return LocalAiEnrichmentStatus::Cancelled;
    }

    if summary.sources_failed == 0 && summary.errors.is_empty() {
        return LocalAiEnrichmentStatus::Ready;
    }

    if !summary.errors.is_empty()
        && summary
            .errors
            .iter()
            .all(|error| error_message_is_degraded(error))
    {
        return LocalAiEnrichmentStatus::Degraded;
    }

    LocalAiEnrichmentStatus::Failed
}

fn analysis_control(platform: &str) -> CapabilityAnalysisControl {
    let cancellation_platform = platform.to_string();
    let progress_platform = platform.to_string();

    CapabilityAnalysisControl::new(
        Arc::new(move || local_ai_enrichment_cancellation_requested(&cancellation_platform)),
        Arc::new(move |summary| update_local_ai_enrichment_progress(&progress_platform, summary)),
    )
}

fn cancelled_summary() -> CapabilityAnalysisSummary {
    CapabilityAnalysisSummary {
        extraction_model: CAPABILITY_EXTRACTION_MODEL_ID.to_string(),
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        cancelled: true,
        ..CapabilityAnalysisSummary::default()
    }
}

fn update_local_ai_enrichment_progress(platform: &str, summary: &CapabilityAnalysisSummary) {
    let reason = if local_ai_enrichment_cancellation_requested(platform) {
        "Stopping Local AI documentation analysis."
    } else {
        "Local AI enrichment is running."
    };

    set_runtime_state_if(platform, |current| {
        let current = current?;

        if current.status != LocalAiEnrichmentStatus::Running {
            return Some(current);
        }

        Some(RuntimeEnrichmentState {
            status: LocalAiEnrichmentStatus::Running,
            reason: Some(reason.to_string()),
            updated_at: Some(runtime_timestamp()),
            summary: Some(summary.clone()),
        })
    });
}

struct LocalAiEnrichmentRun {
    platform: String,
}

impl LocalAiEnrichmentRun {
    fn try_acquire(platform: &str) -> Result<Option<Self>, CapabilityDiscoveryError> {
        let mut states = LOCAL_AI_ENRICHMENT_STATE
            .get_or_init(|| Mutex::new(BTreeMap::new()))
            .lock()
            .map_err(|_| CapabilityDiscoveryError::Repository {
                message: "local AI enrichment guard is poisoned".to_string(),
            })?;

        if states
            .get(platform)
            .is_some_and(|state| state.status == LocalAiEnrichmentStatus::Running)
        {
            return Ok(None);
        }

        states.insert(
            platform.to_string(),
            RuntimeEnrichmentState {
                status: LocalAiEnrichmentStatus::Running,
                reason: Some("Local AI enrichment is running.".to_string()),
                updated_at: Some(runtime_timestamp()),
                summary: None,
            },
        );

        Ok(Some(Self {
            platform: platform.to_string(),
        }))
    }
}

impl Drop for LocalAiEnrichmentRun {
    fn drop(&mut self) {
        if let Ok(mut states) = LOCAL_AI_ENRICHMENT_STATE
            .get_or_init(|| Mutex::new(BTreeMap::new()))
            .lock()
        {
            if states
                .get(&self.platform)
                .is_some_and(|state| state.status == LocalAiEnrichmentStatus::Running)
            {
                states.insert(
                    self.platform.clone(),
                    RuntimeEnrichmentState {
                        status: LocalAiEnrichmentStatus::Failed,
                        reason: Some(
                            "Local AI enrichment stopped before reporting a result.".to_string(),
                        ),
                        updated_at: Some(runtime_timestamp()),
                        summary: None,
                    },
                );
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RuntimeEnrichmentState {
    status: LocalAiEnrichmentStatus,
    reason: Option<String>,
    updated_at: Option<String>,
    summary: Option<CapabilityAnalysisSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PersistedAnalysisSnapshot {
    sources: usize,
    succeeded: usize,
    failed: usize,
    tracked: usize,
}

fn persisted_analysis_snapshot(
    repository: &Repository,
    platform: &str,
) -> rusqlite::Result<PersistedAnalysisSnapshot> {
    let applications = repository.list_persisted_detected_applications_for_platform(platform)?;
    let application_ids = applications
        .iter()
        .map(|application| application.detected_application.id.clone())
        .collect::<BTreeSet<_>>();
    let sources = applications
        .iter()
        .map(|application| {
            repository
                .list_documentation_sources(&application.detected_application.id)
                .map(|sources| sources.len())
        })
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .sum();
    let states = repository.list_documentation_analysis_states()?;
    let platform_states = states
        .into_iter()
        .filter(|state| application_ids.contains(&state.detected_application_id))
        .collect::<Vec<_>>();

    Ok(PersistedAnalysisSnapshot {
        sources,
        succeeded: platform_states
            .iter()
            .filter(|state| state.status == "succeeded")
            .count(),
        failed: platform_states
            .iter()
            .filter(|state| state.status == "failed")
            .count(),
        tracked: platform_states.len(),
    })
}

fn derive_device_knowledge_diagnostic(
    runtime: Option<&RuntimeEnrichmentState>,
    persisted: &PersistedAnalysisSnapshot,
    readiness: &LocalAiReadiness,
) -> DeviceKnowledgeDiagnostic {
    if let Some(runtime) = runtime {
        if matches!(
            runtime.status,
            LocalAiEnrichmentStatus::Scheduled | LocalAiEnrichmentStatus::Running
        ) {
            return diagnostic(
                DeviceKnowledgeCompleteness::Indexing,
                runtime.status.clone(),
                runtime.reason.clone(),
                runtime.updated_at.clone(),
                runtime.summary.clone(),
            );
        }
    }

    if let Some(runtime) = runtime {
        if runtime.status == LocalAiEnrichmentStatus::Cancelled {
            return diagnostic(
                DeviceKnowledgeCompleteness::Partial,
                LocalAiEnrichmentStatus::Cancelled,
                runtime.reason.clone(),
                runtime.updated_at.clone(),
                runtime.summary.clone(),
            );
        }
    }

    if let Some(reason) = degraded_readiness_reason(readiness) {
        return diagnostic(
            DeviceKnowledgeCompleteness::Partial,
            LocalAiEnrichmentStatus::Degraded,
            Some(reason),
            runtime.and_then(|state| state.updated_at.clone()),
            runtime.and_then(|state| state.summary.clone()),
        );
    }

    if let Some(runtime) = runtime {
        return diagnostic(
            completeness_for_terminal_status(&runtime.status),
            runtime.status.clone(),
            runtime.reason.clone(),
            runtime.updated_at.clone(),
            runtime.summary.clone(),
        );
    }

    if persisted.sources > persisted.tracked {
        return diagnostic(
            DeviceKnowledgeCompleteness::Partial,
            LocalAiEnrichmentStatus::Degraded,
            Some(
                "Local AI enrichment has not completed for all collected documentation sources."
                    .to_string(),
            ),
            None,
            None,
        );
    }

    if persisted.failed > 0 && persisted.succeeded == 0 {
        return diagnostic(
            DeviceKnowledgeCompleteness::Partial,
            LocalAiEnrichmentStatus::Failed,
            Some(
                "Local AI enrichment previously failed; base Device Knowledge remains usable."
                    .to_string(),
            ),
            None,
            None,
        );
    }

    default_ready_diagnostic()
}

fn diagnostic(
    completeness: DeviceKnowledgeCompleteness,
    enrichment_status: LocalAiEnrichmentStatus,
    reason: Option<String>,
    last_updated_at: Option<String>,
    last_summary: Option<CapabilityAnalysisSummary>,
) -> DeviceKnowledgeDiagnostic {
    DeviceKnowledgeDiagnostic {
        completeness,
        enrichment_status,
        reason,
        last_updated_at,
        last_summary,
    }
}

fn default_ready_diagnostic() -> DeviceKnowledgeDiagnostic {
    diagnostic(
        DeviceKnowledgeCompleteness::Ready,
        LocalAiEnrichmentStatus::Ready,
        Some("Device Knowledge is ready for the current persisted state.".to_string()),
        None,
        None,
    )
}

fn runtime_diagnostic(platform: &str) -> Option<DeviceKnowledgeDiagnostic> {
    runtime_state(platform).map(|state| {
        diagnostic(
            completeness_for_terminal_status(&state.status),
            state.status,
            state.reason,
            state.updated_at,
            state.summary,
        )
    })
}

fn completeness_for_terminal_status(
    status: &LocalAiEnrichmentStatus,
) -> DeviceKnowledgeCompleteness {
    match status {
        LocalAiEnrichmentStatus::Scheduled | LocalAiEnrichmentStatus::Running => {
            DeviceKnowledgeCompleteness::Indexing
        }
        LocalAiEnrichmentStatus::Ready => DeviceKnowledgeCompleteness::Ready,
        LocalAiEnrichmentStatus::Degraded
        | LocalAiEnrichmentStatus::Failed
        | LocalAiEnrichmentStatus::Cancelled => DeviceKnowledgeCompleteness::Partial,
    }
}

fn degraded_readiness_reason(readiness: &LocalAiReadiness) -> Option<String> {
    if !readiness.known {
        return None;
    }

    if !readiness.available {
        return Some(
            "Local AI provider is unavailable; base Device Knowledge remains usable.".to_string(),
        );
    }

    if !readiness.ready {
        let reason = if readiness.error.is_some() {
            "Selected Local AI model is not ready; keyword-supported tasks remain usable."
        } else {
            "Local AI generative model is not ready; keyword-supported tasks remain usable."
        };

        return Some(reason.to_string());
    }

    if !readiness.embedding_ready {
        return Some(
            "Local AI embedding model is not ready; semantic coverage is partial.".to_string(),
        );
    }

    None
}

fn set_runtime_state(platform: &str, state: RuntimeEnrichmentState) {
    set_runtime_state_if(platform, |_| Some(state));
}

fn set_runtime_state_if(
    platform: &str,
    update: impl FnOnce(Option<RuntimeEnrichmentState>) -> Option<RuntimeEnrichmentState>,
) {
    if let Ok(mut states) = LOCAL_AI_ENRICHMENT_STATE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
    {
        let current = states.get(platform).cloned();

        if let Some(next) = update(current) {
            states.insert(platform.to_string(), next);
        }
    }
}

fn runtime_state(platform: &str) -> Option<RuntimeEnrichmentState> {
    LOCAL_AI_ENRICHMENT_STATE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .ok()
        .and_then(|states| states.get(platform).cloned())
}

fn set_local_ai_enrichment_cancellation(platform: &str) {
    if let Ok(mut cancellations) = LOCAL_AI_ENRICHMENT_CANCELLATION
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
    {
        cancellations.insert(platform.to_string());
    }
}

fn clear_local_ai_enrichment_cancellation(platform: &str) {
    if let Ok(mut cancellations) = LOCAL_AI_ENRICHMENT_CANCELLATION
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
    {
        cancellations.remove(platform);
    }
}

fn local_ai_enrichment_cancellation_requested(platform: &str) -> bool {
    LOCAL_AI_ENRICHMENT_CANCELLATION
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .is_ok_and(|cancellations| cancellations.contains(platform))
}

#[cfg(test)]
fn clear_runtime_state(platform: &str) {
    if let Ok(mut states) = LOCAL_AI_ENRICHMENT_STATE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
    {
        states.remove(platform);
    }
    clear_local_ai_enrichment_cancellation(platform);
}

fn runtime_timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

fn error_is_degraded(error: &CapabilityDiscoveryError) -> bool {
    match error {
        CapabilityDiscoveryError::Provider(provider_error) => {
            provider_error_is_degraded(provider_error)
        }
        CapabilityDiscoveryError::EmbeddingUnavailable { .. } => true,
        CapabilityDiscoveryError::Repository { .. }
        | CapabilityDiscoveryError::InvalidProviderResponse { .. } => false,
    }
}

fn provider_error_is_degraded(error: &LocalModelProviderError) -> bool {
    matches!(
        error,
        LocalModelProviderError::Unavailable { .. }
            | LocalModelProviderError::Timeout { .. }
            | LocalModelProviderError::HttpStatus { .. }
            | LocalModelProviderError::Request { .. }
            | LocalModelProviderError::UnsupportedModel { .. }
            | LocalModelProviderError::ModelMissing { .. }
    )
}

fn error_message_is_degraded(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();

    lower.contains("local model provider unavailable")
        || lower.contains("timed out")
        || lower.contains("not installed in ollama")
        || lower.contains("has not been evaluated")
        || lower.contains("embedding")
        || lower.contains("provider request failed")
        || lower.contains("http ")
}

#[cfg(test)]
mod tests;
