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
        | CapabilityDiscoveryError::InvalidProviderResponse { .. }
        | CapabilityDiscoveryError::EmbeddingDimensionMismatch { .. } => false,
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
mod tests {
    use std::cell::Cell;
    use std::fs;

    use crate::capability_discovery::{
        CapabilityEmbeddingBatch, CapabilityEmbeddingRequest, CapabilityExtractionRequest,
        CapabilityExtractionResponse, CapabilityProposal,
    };
    use crate::database::models::{
        ApplicationMetadataRecord, CapabilityRecord, DetectedApplicationRecord,
        DocumentationSourceRecord,
    };
    use crate::database::{DatabaseResult, Repository};
    use crate::local_ai::LocalModelProviderError;

    use super::*;

    #[test]
    fn local_ai_enrichment_status_transitions_from_scheduled_to_ready() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-ready";
        let repository = repository_with_documentation("status-ready-docs", platform)?;
        let scheduled = try_mark_local_ai_enrichment_scheduled(platform);

        assert!(scheduled.scheduled);
        assert_eq!(
            scheduled.diagnostic.enrichment_status,
            LocalAiEnrichmentStatus::Scheduled
        );
        assert_eq!(
            scheduled.diagnostic.completeness,
            DeviceKnowledgeCompleteness::Indexing
        );

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::successful(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("enrichment should succeed");
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_eq!(summary.sources_analyzed, 1);
        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Ready);
        assert_eq!(
            status
                .last_summary
                .as_ref()
                .map(|summary| summary.sources_analyzed),
            Some(1)
        );

        Ok(())
    }

    #[test]
    fn explicit_platform_enrichment_treats_max_sources_as_batch_size() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-explicit-batch-size";
        let repository =
            repository_with_documentation_sources("explicit-batch-size-docs", platform, 9)?;
        let extractor = RecordingExtractor::successful();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &CountingEmbedder::default(),
            Some(8),
        )
        .expect("explicit enrichment should drain past one batch");

        assert_eq!(summary.sources_analyzed, 9);
        assert_eq!(summary.analysis_batches, 2);
        assert_eq!(summary.max_batch_sources, 8);
        assert_eq!(extractor.calls.get(), 9);

        Ok(())
    }

    #[test]
    fn local_ai_enrichment_stays_running_until_bounded_drain_finishes() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-batch-drain";
        let repository = repository_with_documentation_sources("status-drain-docs", platform, 9)?;
        let extractor = StatusCheckingExtractor {
            repository: &repository,
            platform,
            calls: Cell::new(0),
            checked_running: Cell::new(false),
        };

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &CountingEmbedder::default(),
            Some(8),
        )
        .expect("enrichment should drain all batches");
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_eq!(summary.sources_analyzed, 9);
        assert_eq!(summary.analysis_batches, 2);
        assert_eq!(summary.max_batch_sources, 8);
        assert_eq!(extractor.calls.get(), 9);
        assert!(extractor.checked_running.get());
        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Ready);

        Ok(())
    }

    #[test]
    fn duplicate_enrichment_reports_running_status_without_starting_again() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-duplicate";
        let _guard = LocalAiEnrichmentRun::try_acquire(platform)
            .expect("guard acquisition should not fail")
            .expect("first acquisition should start");
        let repository = repository_with_documentation("status-duplicate-docs", platform)?;
        let extractor = RecordingExtractor::successful();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("duplicate enrichment should be a no-op summary");
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_eq!(summary.sources_considered, 0);
        assert_eq!(extractor.calls.get(), 0);
        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Indexing);

        Ok(())
    }

    #[test]
    fn provider_unavailable_sets_degraded_status_without_deleting_valid_knowledge(
    ) -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-degraded";
        let repository = repository_with_documentation("status-degraded-docs", platform)?;

        run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::successful(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("first enrichment should persist evidence");
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: "status-degraded-docs".to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "local_help".to_string(),
            source_reference: write_fixture_document(
                "status-degraded-docs",
                "Fixture App updated OCR documentation can recognize text in images.",
            )?,
            title: Some("Fixture App updated OCR documentation.".to_string()),
            collected_at: "2026-08-13 10:00:00".to_string(),
        })?;

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::timeout(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("provider failures should be summarized");
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_eq!(summary.sources_failed, 1);
        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Degraded);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
        assert_eq!(repository.count_capability_evidence()?, 1);

        Ok(())
    }

    #[test]
    fn processing_failure_sets_failed_status_without_deleting_previous_evidence(
    ) -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-failed";
        let repository = repository_with_documentation("status-failed-docs", platform)?;

        run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::successful(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("first enrichment should persist evidence");
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: "status-failed-docs".to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "local_help".to_string(),
            source_reference: write_fixture_document(
                "status-failed-docs",
                "Fixture App updated local image text help can recognize text in images.",
            )?,
            title: Some("Fixture App updated local image text help.".to_string()),
            collected_at: "2026-08-13 10:00:00".to_string(),
        })?;

        run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::invalid_response(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("source-level invalid responses should be summarized");
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Failed);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
        assert_eq!(repository.count_capability_evidence()?, 1);

        Ok(())
    }

    #[test]
    fn provider_readiness_degrades_without_invalidating_persisted_knowledge() -> DatabaseResult<()>
    {
        let platform = "macos-device-knowledge-status-readiness";
        let repository = repository_with_documentation("status-readiness-docs", platform)?;

        run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::successful(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("enrichment should succeed");
        let status = device_knowledge_diagnostic(&repository, platform, &unavailable_readiness())?;

        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Degraded);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);
        assert_eq!(repository.count_capability_evidence()?, 1);

        Ok(())
    }

    #[test]
    fn transient_running_state_is_not_reconstructed_after_restart() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-status-restart";
        let repository = repository_with_documentation("status-restart-docs", platform)?;
        let _guard = LocalAiEnrichmentRun::try_acquire(platform)
            .expect("guard acquisition should not fail")
            .expect("first acquisition should start");

        clear_runtime_state(platform);
        let status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert_ne!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
        assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Partial);

        Ok(())
    }

    #[test]
    fn local_ai_enrichment_persists_evidence_and_analysis_state() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-persist";
        let repository = repository_with_documentation("first-run-docs", platform)?;
        let extractor = RecordingExtractor::successful();
        let embedder = CountingEmbedder::default();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
        .expect("local AI enrichment should complete");

        assert_eq!(summary.sources_analyzed, 1);
        assert_eq!(summary.evidence_records, 1);
        assert_eq!(
            repository.count_documentation_analysis_states_by_status("succeeded")?,
            1
        );
        assert_eq!(repository.count_capability_evidence()?, 1);
        assert!(repository.count_capabilities_by_origin("discovered")? <= 1);

        Ok(())
    }

    #[test]
    fn local_ai_enrichment_reuses_existing_successful_analysis_state() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-idempotent";
        let repository = repository_with_documentation("idempotent-docs", platform)?;
        let extractor = RecordingExtractor::successful();
        let embedder = CountingEmbedder::default();

        run_local_ai_enrichment_for_platform(&repository, platform, &extractor, &embedder, Some(1))
            .expect("first enrichment should complete");
        let second = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
        .expect("second enrichment should reuse state");

        assert_eq!(second.sources_skipped, 1);
        assert_eq!(extractor.calls.get(), 1);
        assert_eq!(repository.count_capability_evidence()?, 1);

        Ok(())
    }

    #[test]
    fn local_ai_enrichment_failure_is_recoverable() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-failure";
        let repository = repository_with_documentation("failed-docs", platform)?;
        let extractor = RecordingExtractor::timeout();
        let embedder = CountingEmbedder::default();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
        .expect("source-level provider failures should be summarized");

        assert_eq!(summary.sources_failed, 1);
        assert_eq!(
            repository.count_documentation_analysis_states_by_status("failed")?,
            1
        );
        assert_eq!(repository.count_capability_evidence()?, 0);

        Ok(())
    }

    #[test]
    fn local_ai_enrichment_guard_prevents_duplicate_platform_runs() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-duplicate";
        let _guard = LocalAiEnrichmentRun::try_acquire(platform)
            .expect("guard acquisition should not fail")
            .expect("first acquisition should start");
        let repository = repository_with_documentation("duplicate-docs", platform)?;
        let extractor = RecordingExtractor::successful();
        let embedder = CountingEmbedder::default();

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &extractor,
            &embedder,
            Some(1),
        )
        .expect("duplicate enrichment should be a recoverable no-op");

        assert_eq!(summary.sources_considered, 0);
        assert_eq!(extractor.calls.get(), 0);
        assert!(summary
            .errors
            .iter()
            .any(|error| error.contains("already running")));

        Ok(())
    }

    #[test]
    fn cancellation_stops_enrichment_and_continue_resumes_pending_sources() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-cancel-continue";
        let repository =
            repository_with_documentation_sources("cancel-continue-docs", platform, 3)?;
        let canceling_extractor = CancelDuringSecondExtractor {
            platform,
            calls: Cell::new(0),
        };

        let cancelled = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &canceling_extractor,
            &CountingEmbedder::default(),
            Some(2),
        )
        .expect("cancellation should finish cleanly");
        let cancelled_status =
            device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert!(cancelled.cancelled);
        assert_eq!(cancelled.sources_considered, 3);
        assert_eq!(cancelled.sources_analyzed, 1);
        assert_eq!(cancelled.sources_failed, 0);
        assert_eq!(canceling_extractor.calls.get(), 2);
        assert_eq!(
            repository.count_documentation_analysis_states_by_status("succeeded")?,
            1
        );
        assert_eq!(
            repository.count_documentation_analysis_states_by_status("failed")?,
            0
        );
        assert_eq!(repository.count_capability_evidence()?, 1);
        assert_eq!(
            cancelled_status.enrichment_status,
            LocalAiEnrichmentStatus::Cancelled
        );
        assert_eq!(
            cancelled_status.completeness,
            DeviceKnowledgeCompleteness::Partial
        );

        let continue_extractor = RecordingExtractor::successful();
        let continued = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &continue_extractor,
            &CountingEmbedder::default(),
            Some(2),
        )
        .expect("continued enrichment should process pending sources");
        let ready_status = device_knowledge_diagnostic(&repository, platform, &ready_readiness())?;

        assert!(!continued.cancelled);
        assert_eq!(continued.sources_considered, 3);
        assert_eq!(continued.sources_skipped, 1);
        assert_eq!(continued.sources_analyzed, 2);
        assert_eq!(continue_extractor.calls.get(), 2);
        assert_eq!(
            repository.count_documentation_analysis_states_by_status("succeeded")?,
            3
        );
        assert_eq!(
            ready_status.enrichment_status,
            LocalAiEnrichmentStatus::Ready
        );
        assert_eq!(
            ready_status.completeness,
            DeviceKnowledgeCompleteness::Ready
        );

        Ok(())
    }

    #[test]
    fn stop_without_active_enrichment_does_not_cancel_next_run() -> DatabaseResult<()> {
        let platform = "macos-device-knowledge-stop-without-active-run";
        let repository = repository_with_documentation("stop-without-active-docs", platform)?;

        let status = request_local_ai_enrichment_cancellation(platform);
        assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Ready);

        let summary = run_local_ai_enrichment_for_platform(
            &repository,
            platform,
            &RecordingExtractor::successful(),
            &CountingEmbedder::default(),
            Some(1),
        )
        .expect("next enrichment should not inherit a stale cancellation request");

        assert!(!summary.cancelled);
        assert_eq!(summary.sources_analyzed, 1);

        Ok(())
    }

    fn repository_with_documentation(
        source_id: &str,
        platform: &str,
    ) -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "image.ocr".to_string(),
            name: "Extract text from images".to_string(),
            description: "Recognize text in image files.".to_string(),
        })?;
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-device-knowledge-fixture".to_string(),
            application_id: None,
            identifier: Some("com.example.device-knowledge-fixture".to_string()),
            match_method: "unmatched".to_string(),
            name: "Fixture App".to_string(),
            path: "/Applications/Fixture App.app".to_string(),
            version: Some("1.0".to_string()),
            platform: platform.to_string(),
            detected_at: "2026-08-13 09:00:00".to_string(),
        })?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-device-knowledge-fixture".to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "info_plist".to_string(),
            metadata_key: "CFBundleName".to_string(),
            metadata_value: "Fixture App".to_string(),
            collected_at: "2026-08-13 09:00:00".to_string(),
        })?;
        let source_reference = write_fixture_document(
            source_id,
            "Fixture App can recognize text in local image files.",
        )?;
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: source_id.to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "local_help".to_string(),
            source_reference,
            title: Some("Fixture App Help".to_string()),
            collected_at: "2026-08-13 09:00:00".to_string(),
        })?;

        Ok(repository)
    }

    fn repository_with_documentation_sources(
        source_prefix: &str,
        platform: &str,
        source_count: usize,
    ) -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "image.ocr".to_string(),
            name: "Extract text from images".to_string(),
            description: "Recognize text in image files.".to_string(),
        })?;
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-device-knowledge-fixture".to_string(),
            application_id: None,
            identifier: Some("com.example.device-knowledge-fixture".to_string()),
            match_method: "unmatched".to_string(),
            name: "Fixture App".to_string(),
            path: "/Applications/Fixture App.app".to_string(),
            version: Some("1.0".to_string()),
            platform: platform.to_string(),
            detected_at: "2026-08-13 09:00:00".to_string(),
        })?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-device-knowledge-fixture".to_string(),
            detected_application_id: "detected-device-knowledge-fixture".to_string(),
            source_type: "info_plist".to_string(),
            metadata_key: "CFBundleName".to_string(),
            metadata_value: "Fixture App".to_string(),
            collected_at: "2026-08-13 09:00:00".to_string(),
        })?;

        for index in 0..source_count {
            let source_id = format!("{source_prefix}-{index:02}");
            let source_reference = write_fixture_document(
                &source_id,
                "Fixture App can recognize text in local image files.",
            )?;
            repository.upsert_documentation_source(&DocumentationSourceRecord {
                id: source_id.clone(),
                detected_application_id: "detected-device-knowledge-fixture".to_string(),
                source_type: "local_help".to_string(),
                source_reference,
                title: Some(format!("Fixture App Help {index}")),
                collected_at: "2026-08-13 09:00:00".to_string(),
            })?;
        }

        Ok(repository)
    }

    fn write_fixture_document(source_id: &str, content: &str) -> DatabaseResult<String> {
        let directory = std::env::temp_dir().join(format!(
            "local-tool-recommender-device-knowledge-fixtures-{}",
            std::process::id()
        ));
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{}.txt", safe_fixture_file_name(source_id)));
        fs::write(&path, meaningful_fixture_text(content))?;

        Ok(path.to_string_lossy().to_string())
    }

    fn meaningful_fixture_text(content: &str) -> String {
        if content.chars().count() >= 40 {
            content.to_string()
        } else {
            format!("{content} This local help page explicitly describes user task support.")
        }
    }

    fn safe_fixture_file_name(value: &str) -> String {
        value
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .collect()
    }

    struct RecordingExtractor {
        calls: Cell<usize>,
        mode: RecordingExtractorMode,
    }

    impl RecordingExtractor {
        fn successful() -> Self {
            Self {
                calls: Cell::new(0),
                mode: RecordingExtractorMode::Successful,
            }
        }

        fn timeout() -> Self {
            Self {
                calls: Cell::new(0),
                mode: RecordingExtractorMode::Timeout,
            }
        }

        fn invalid_response() -> Self {
            Self {
                calls: Cell::new(0),
                mode: RecordingExtractorMode::InvalidResponse,
            }
        }
    }

    struct StatusCheckingExtractor<'a> {
        repository: &'a Repository,
        platform: &'a str,
        calls: Cell<usize>,
        checked_running: Cell<bool>,
    }

    impl CapabilityExtractionProvider for StatusCheckingExtractor<'_> {
        fn extract_capabilities(
            &self,
            request: CapabilityExtractionRequest,
        ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
            let next_call = self.calls.get() + 1;
            self.calls.set(next_call);

            if next_call == 9 {
                let status =
                    device_knowledge_diagnostic(self.repository, self.platform, &ready_readiness())
                        .expect("diagnostic should be readable while enrichment is running");

                assert_eq!(status.enrichment_status, LocalAiEnrichmentStatus::Running);
                assert_eq!(status.completeness, DeviceKnowledgeCompleteness::Indexing);
                self.checked_running.set(true);
            }

            Ok(CapabilityExtractionResponse {
                proposals: vec![CapabilityProposal {
                    name: "Extract text from images".to_string(),
                    description: "Recognize text in local image files.".to_string(),
                    evidence_summary: "The source says local image text can be recognized."
                        .to_string(),
                    source_id: request.documentation_source.id,
                }],
                metrics: None,
            })
        }
    }

    struct CancelDuringSecondExtractor<'a> {
        platform: &'a str,
        calls: Cell<usize>,
    }

    impl CapabilityExtractionProvider for CancelDuringSecondExtractor<'_> {
        fn extract_capabilities(
            &self,
            request: CapabilityExtractionRequest,
        ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
            let next_call = self.calls.get() + 1;
            self.calls.set(next_call);

            if next_call == 2 {
                request_local_ai_enrichment_cancellation(self.platform);
            }

            Ok(CapabilityExtractionResponse {
                proposals: vec![CapabilityProposal {
                    name: "Extract text from images".to_string(),
                    description: "Recognize text in local image files.".to_string(),
                    evidence_summary: "The source says local image text can be recognized."
                        .to_string(),
                    source_id: request.documentation_source.id,
                }],
                metrics: None,
            })
        }
    }

    enum RecordingExtractorMode {
        Successful,
        Timeout,
        InvalidResponse,
    }

    impl CapabilityExtractionProvider for RecordingExtractor {
        fn extract_capabilities(
            &self,
            request: CapabilityExtractionRequest,
        ) -> Result<CapabilityExtractionResponse, CapabilityDiscoveryError> {
            self.calls.set(self.calls.get() + 1);

            match self.mode {
                RecordingExtractorMode::Successful => {}
                RecordingExtractorMode::Timeout => {
                    return Err(CapabilityDiscoveryError::Provider(
                        LocalModelProviderError::Timeout {
                            operation: "fixture extraction".to_string(),
                        },
                    ))
                }
                RecordingExtractorMode::InvalidResponse => {
                    return Err(CapabilityDiscoveryError::InvalidProviderResponse {
                        message: "fixture JSON did not match schema".to_string(),
                    });
                }
            }

            Ok(CapabilityExtractionResponse {
                proposals: vec![CapabilityProposal {
                    name: "Extract text from images".to_string(),
                    description: "Recognize text in local image files.".to_string(),
                    evidence_summary: "The source says local image text can be recognized."
                        .to_string(),
                    source_id: request.documentation_source.id,
                }],
                metrics: None,
            })
        }
    }

    #[derive(Default)]
    struct CountingEmbedder {
        calls: Cell<usize>,
    }

    impl CapabilityEmbeddingProvider for CountingEmbedder {
        fn embed_texts(
            &self,
            request: CapabilityEmbeddingRequest,
        ) -> Result<CapabilityEmbeddingBatch, CapabilityDiscoveryError> {
            self.calls.set(self.calls.get() + 1);

            Ok(CapabilityEmbeddingBatch {
                model_version: request.model_id,
                embeddings: request
                    .texts
                    .iter()
                    .map(|_| vec![1.0, 0.0, 0.0, 0.0])
                    .collect(),
                elapsed_ms: 1,
            })
        }
    }

    fn ready_readiness() -> LocalAiReadiness {
        LocalAiReadiness {
            known: true,
            available: true,
            ready: true,
            embedding_ready: true,
            error: None,
        }
    }

    fn unavailable_readiness() -> LocalAiReadiness {
        LocalAiReadiness {
            known: true,
            available: false,
            ready: false,
            embedding_ready: false,
            error: Some("fixture provider unavailable".to_string()),
        }
    }
}
