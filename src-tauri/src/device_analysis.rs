// File overview: Coordinates device scanning, reconciliation, evidence collection, and background knowledge enrichment scheduling.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::application_capability_resolution;
use crate::application_evidence_collection::{
    self, CollectedApplicationEvidence, CollectedApplicationEvidenceBatch,
};
use crate::database::models::ScanStateRecord;
use crate::database::{DatabaseResult, Repository};
use crate::detected_application_sync::{
    self, ApplicationReconciliationPlan, ApplicationReconciliationSummary,
};
use crate::document_knowledge;
use crate::platform::{PlatformAdapter, ScanWarningSummary};
use crate::scan_diagnostics::{
    self, DeviceAnalysisPhaseDiagnostic, DeviceAnalysisPhaseStatus, ScanCacheDiagnostic,
    ScanCacheStatus, ScanDiagnostics,
};

pub const SCAN_CACHE_VERSION: i64 = 1;
pub const SCAN_CACHE_REFRESH_INTERVAL_SECONDS: i64 = 24 * 60 * 60;

static SCAN_GUARD: OnceLock<Mutex<()>> = OnceLock::new();
static DEVICE_ANALYSIS_PHASE_STATE: OnceLock<Mutex<BTreeMap<String, RuntimeDeviceAnalysisPhase>>> =
    OnceLock::new();

#[derive(Clone, Debug, Eq, PartialEq)]
struct RuntimeDeviceAnalysisPhase {
    phase: DeviceAnalysisPhaseStatus,
    reason: Option<String>,
    updated_at: Option<String>,
}

pub fn device_analysis_phase_diagnostic(platform: &str) -> DeviceAnalysisPhaseDiagnostic {
    let Some(phase_state) = DEVICE_ANALYSIS_PHASE_STATE.get() else {
        return DeviceAnalysisPhaseDiagnostic::idle();
    };
    let Ok(phase_state) = phase_state.lock() else {
        return DeviceAnalysisPhaseDiagnostic {
            phase: DeviceAnalysisPhaseStatus::Failed,
            reason: Some("device analysis phase state is unavailable".to_string()),
            updated_at: Some(runtime_timestamp()),
        };
    };

    phase_state
        .get(platform)
        .map(|phase| DeviceAnalysisPhaseDiagnostic {
            phase: phase.phase.clone(),
            reason: phase.reason.clone(),
            updated_at: phase.updated_at.clone(),
        })
        .unwrap_or_else(DeviceAnalysisPhaseDiagnostic::idle)
}

fn set_device_analysis_phase(
    platform: &str,
    phase: DeviceAnalysisPhaseStatus,
    reason: Option<String>,
) {
    let Ok(mut phase_state) = DEVICE_ANALYSIS_PHASE_STATE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
    else {
        return;
    };

    phase_state.insert(
        platform.to_string(),
        RuntimeDeviceAnalysisPhase {
            phase,
            reason,
            updated_at: Some(runtime_timestamp()),
        },
    );
}

fn mark_device_analysis_failed(platform: &str) {
    set_device_analysis_phase(
        platform,
        DeviceAnalysisPhaseStatus::Failed,
        Some(
            "Device Knowledge could not be refreshed; previously indexed recommendations may still be available."
                .to_string(),
        ),
    );
}

pub fn load_cached_scan_diagnostics(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;

    scan_diagnostics::load_scan_diagnostics(
        repository,
        platform,
        scan_cache,
        device_analysis_phase_diagnostic(platform),
        None,
        None,
        None,
    )
}

#[cfg(test)]
pub fn ensure_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let _guard = acquire_scan_guard()?;
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;
    let previous_cache_exists = scan_cache.last_successful_scan_at.is_some();

    match run_incremental_device_analysis(repository, adapter) {
        Ok(run_result) => load_scan_diagnostics_with_run_result(repository, adapter, &run_result),
        Err(error) if previous_cache_exists => {
            let preserved_cache = scan_cache_diagnostic(repository, platform)?;

            scan_diagnostics::load_scan_diagnostics(
                repository,
                platform,
                preserved_cache,
                device_analysis_phase_diagnostic(platform),
                Some(error.to_string()),
                None,
                None,
            )
        }
        Err(error) => Err(error),
    }
}

pub fn ensure_device_analysis_with_local_ai_enrichment<S>(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
    schedule_local_ai_enrichment: S,
) -> DatabaseResult<ScanDiagnostics>
where
    S: FnOnce(String, Vec<String>),
{
    let platform = adapter.platform().as_str().to_string();
    let _guard = acquire_scan_guard()?;
    let scan_cache = scan_cache_diagnostic(repository, platform.as_str())?;
    let previous_cache_exists = scan_cache.last_successful_scan_at.is_some();

    match run_incremental_device_analysis(repository, adapter) {
        Ok(run_result) => {
            let diagnostics =
                load_scan_diagnostics_with_run_result(repository, adapter, &run_result)?;
            schedule_local_ai_enrichment_if_base_ready(
                &platform,
                &diagnostics,
                run_result.local_ai_detected_application_ids,
                schedule_local_ai_enrichment,
            );

            Ok(diagnostics)
        }
        Err(error) if previous_cache_exists => {
            let preserved_cache = scan_cache_diagnostic(repository, platform.as_str())?;
            let diagnostics = scan_diagnostics::load_scan_diagnostics(
                repository,
                platform.as_str(),
                preserved_cache,
                device_analysis_phase_diagnostic(platform.as_str()),
                Some(error.to_string()),
                None,
                None,
            )?;

            Ok(diagnostics)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub fn force_refresh_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let _guard = acquire_scan_guard()?;

    let run_result = run_incremental_device_analysis(repository, adapter)?;

    load_scan_diagnostics_with_run_result(repository, adapter, &run_result)
}

pub fn force_refresh_device_analysis_with_local_ai_enrichment<S>(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
    schedule_local_ai_enrichment: S,
) -> DatabaseResult<ScanDiagnostics>
where
    S: FnOnce(String, Vec<String>),
{
    let platform = adapter.platform().as_str().to_string();
    let _guard = acquire_scan_guard()?;
    let run_result = run_incremental_device_analysis(repository, adapter)?;
    let diagnostics = load_scan_diagnostics_with_run_result(repository, adapter, &run_result)?;

    schedule_local_ai_enrichment_if_base_ready(
        &platform,
        &diagnostics,
        run_result.local_ai_detected_application_ids,
        schedule_local_ai_enrichment,
    );

    Ok(diagnostics)
}

pub fn scan_cache_diagnostic(
    repository: &Repository,
    platform: &str,
) -> DatabaseResult<ScanCacheDiagnostic> {
    let scan_state = repository.get_scan_state(platform)?;
    let current_timestamp = repository.current_timestamp()?;

    Ok(scan_cache_diagnostic_for_state(
        platform,
        scan_state,
        &current_timestamp,
        SCAN_CACHE_VERSION,
        SCAN_CACHE_REFRESH_INTERVAL_SECONDS,
    ))
}

fn run_incremental_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<DeviceAnalysisRunResult> {
    let platform = adapter.platform().as_str().to_string();
    set_device_analysis_phase(
        &platform,
        DeviceAnalysisPhaseStatus::ScanningApplications,
        Some("Checking installed applications.".to_string()),
    );

    let discovery_report = match adapter.discover_applications_with_warnings() {
        Ok(discovery_report) => discovery_report,
        Err(error) => {
            mark_device_analysis_failed(&platform);
            return Err(error.into());
        }
    };
    let plan = match detected_application_sync::reconcile_discovered_applications_for_platform(
        repository,
        &platform,
        discovery_report.applications,
    ) {
        Ok(plan) => plan,
        Err(error) => {
            mark_device_analysis_failed(&platform);
            return Err(error);
        }
    };
    let changed_applications = plan.changed_current_applications();
    if !changed_applications.is_empty() {
        set_device_analysis_phase(
            &platform,
            DeviceAnalysisPhaseStatus::CollectingKnowledge,
            Some("Collecting metadata and local documentation.".to_string()),
        );
    }
    let evidence_batch =
        application_evidence_collection::collect_local_application_evidence(&changed_applications);

    if let Err(error) = repository.begin_immediate_transaction() {
        mark_device_analysis_failed(&platform);
        return Err(error.into());
    }

    let result = run_device_analysis_pipeline(
        repository,
        &platform,
        discovery_report.warnings,
        plan,
        evidence_batch,
    );

    match result {
        Ok(run_result) => {
            if let Err(error) = repository.commit_transaction() {
                mark_device_analysis_failed(&platform);
                return Err(error.into());
            }

            set_device_analysis_phase(&platform, DeviceAnalysisPhaseStatus::Idle, None);

            Ok(run_result)
        }
        Err(error) => {
            mark_device_analysis_failed(&platform);
            if let Err(rollback_error) = repository.rollback_transaction() {
                return Err(std::io::Error::other(format!(
                    "device analysis failed: {error}; rollback failed: {rollback_error}",
                ))
                .into());
            }

            Err(error)
        }
    }
}

fn run_device_analysis_pipeline(
    repository: &Repository,
    platform: &str,
    scanner_warnings: ScanWarningSummary,
    plan: ApplicationReconciliationPlan,
    evidence_batch: CollectedApplicationEvidenceBatch,
) -> DatabaseResult<DeviceAnalysisRunResult> {
    let reconciliation = plan.summary();
    let safe_changed_application_ids = safe_changed_application_ids(&plan, &evidence_batch);
    let safe_changed_applications =
        safe_changed_applications(&plan, safe_changed_application_ids.as_slice());
    let mut warnings = scanner_warnings;
    warnings.merge(&evidence_batch.summary.warnings);

    for application in &plan.new {
        repository.upsert_detected_application(&application.detected_application)?;
    }
    for update in &plan.updated {
        if safe_changed_application_ids.contains(&update.current.detected_application.id) {
            repository.upsert_detected_application(&update.current.detected_application)?;
        }
    }
    repository.delete_detected_applications_for_platform_by_ids(
        platform,
        &plan
            .removed
            .iter()
            .map(|application| application.detected_application.id.clone())
            .collect::<Vec<_>>(),
    )?;
    repository.delete_collected_application_data_for_detected_applications(
        &safe_changed_application_ids,
    )?;
    application_evidence_collection::persist_collected_application_evidence(
        repository,
        &repository.current_timestamp()?,
        &safe_collected_application_evidence(&evidence_batch, &safe_changed_application_ids),
    )?;
    let document_index_summary = document_knowledge::ensure_document_index_for_applications(
        repository,
        &safe_changed_applications,
    )?;
    let changed_capability_resolution_summary =
        application_capability_resolution::resolve_detected_application_capabilities(
            repository,
            &safe_changed_applications,
        )?;
    let unchanged_curated_refresh_summary =
        application_capability_resolution::refresh_curated_application_capability_evidence(
            repository,
            &plan.unchanged,
        )?;
    let scan_completed_at = repository.current_timestamp()?;

    repository.upsert_scan_state(&ScanStateRecord {
        platform: platform.to_string(),
        last_successful_scan_at: scan_completed_at,
        scanner_version: SCAN_CACHE_VERSION,
    })?;

    #[cfg(debug_assertions)]
    {
        eprintln!(
            "[device-analysis] inventory reconciliation unchanged={}, new={}, updated={}, removed={}",
            reconciliation.unchanged_count,
            reconciliation.new_count,
            reconciliation.updated_count,
            reconciliation.removed_count
        );
        let persisted_applications =
            repository.list_persisted_detected_applications_for_platform(platform)?;
        let matched_count = persisted_applications
            .iter()
            .filter(|application| application.catalog_application.is_some())
            .count();
        eprintln!(
            "[device-analysis] inventory has {} applications ({} matched)",
            persisted_applications.len(),
            matched_count
        );
        eprintln!(
            "[device-analysis] collected evidence for {} applications ({} with readable metadata, {} metadata records, {} documentation sources)",
            evidence_batch.summary.inspected_applications,
            evidence_batch.summary.metadata_readable_applications,
            evidence_batch.summary.metadata_records,
            evidence_batch.summary.documentation_sources
        );
        eprintln!(
            "[device-analysis] indexed {} documentation sources into {} document chunks ({} written, {} reused, {} removed)",
            document_index_summary.sources_indexed,
            document_index_summary.chunks_total,
            document_index_summary.chunks_written,
            document_index_summary.chunks_reused,
            document_index_summary.chunks_removed
        );
        eprintln!(
            "[device-analysis] resolved capability evidence for {} applications ({} records: curated={}, metadata_rule={}, documentation_rule={})",
            changed_capability_resolution_summary.detected_applications_considered,
            changed_capability_resolution_summary.evidence_records,
            changed_capability_resolution_summary.curated_records,
            changed_capability_resolution_summary.metadata_rule_records,
            changed_capability_resolution_summary.documentation_rule_records
        );
        eprintln!(
            "[device-analysis] refreshed curated evidence for {} unchanged applications ({} records)",
            unchanged_curated_refresh_summary.detected_applications_considered,
            unchanged_curated_refresh_summary.curated_records
        );
        eprintln!(
            "[device-analysis] scan warnings: {} total ({} inaccessible locations, {} skipped entries, {} malformed entries, {} unavailable metadata, {} stale paths)",
            warnings.total(),
            warnings.inaccessible_locations,
            warnings.skipped_entries,
            warnings.malformed_entries,
            warnings.unavailable_metadata,
            warnings.stale_paths
        );
    }

    Ok(DeviceAnalysisRunResult {
        warnings,
        reconciliation,
        local_ai_detected_application_ids: local_ai_detected_application_ids(
            &safe_changed_applications,
            repository,
        )?,
    })
}

fn safe_changed_application_ids(
    plan: &ApplicationReconciliationPlan,
    evidence_batch: &CollectedApplicationEvidenceBatch,
) -> Vec<String> {
    let unsafe_updated_application_ids = plan
        .updated
        .iter()
        .filter_map(|update| {
            let id = &update.current.detected_application.id;
            let collected = evidence_batch
                .applications
                .iter()
                .find(|application| application.detected_application_id == *id)?;

            if updated_application_replacement_is_safe(collected) {
                None
            } else {
                Some(id.clone())
            }
        })
        .collect::<BTreeSet<_>>();

    plan.changed_current_applications()
        .into_iter()
        .map(|application| application.detected_application.id)
        .filter(|id| !unsafe_updated_application_ids.contains(id))
        .collect()
}

fn safe_changed_applications(
    plan: &ApplicationReconciliationPlan,
    safe_changed_application_ids: &[String],
) -> Vec<crate::database::models::PersistedDetectedApplicationRecord> {
    let safe_ids = safe_changed_application_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();

    plan.changed_current_applications()
        .into_iter()
        .filter(|application| safe_ids.contains(application.detected_application.id.as_str()))
        .collect()
}

fn safe_collected_application_evidence(
    evidence_batch: &CollectedApplicationEvidenceBatch,
    safe_changed_application_ids: &[String],
) -> Vec<CollectedApplicationEvidence> {
    let safe_ids = safe_changed_application_ids
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();

    evidence_batch
        .applications
        .iter()
        .filter(|application| safe_ids.contains(application.detected_application_id.as_str()))
        .cloned()
        .collect()
}

fn updated_application_replacement_is_safe(application: &CollectedApplicationEvidence) -> bool {
    if application.platform != "macos" {
        return true;
    }

    application.evidence.metadata_readable
        || (application.evidence.warnings.stale_paths == 0
            && application.evidence.warnings.malformed_entries == 0
            && application.evidence.warnings.unavailable_metadata == 0)
}

fn local_ai_detected_application_ids(
    applications: &[crate::database::models::PersistedDetectedApplicationRecord],
    repository: &Repository,
) -> DatabaseResult<Vec<String>> {
    let mut ids = Vec::new();

    for application in applications {
        if !repository
            .list_documentation_sources(&application.detected_application.id)?
            .is_empty()
        {
            ids.push(application.detected_application.id.clone());
        }
    }

    Ok(ids)
}

fn load_scan_diagnostics_with_run_result(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
    run_result: &DeviceAnalysisRunResult,
) -> DatabaseResult<ScanDiagnostics> {
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;

    scan_diagnostics::load_scan_diagnostics(
        repository,
        platform,
        scan_cache,
        device_analysis_phase_diagnostic(platform),
        None,
        Some(run_result.warnings.clone()),
        Some(
            scan_diagnostics::InventoryReconciliationDiagnostic::from_summary(
                &run_result.reconciliation,
            ),
        ),
    )
}

fn schedule_local_ai_enrichment_if_base_ready<S>(
    platform: &str,
    diagnostics: &ScanDiagnostics,
    detected_application_ids: Vec<String>,
    schedule_local_ai_enrichment: S,
) where
    S: FnOnce(String, Vec<String>),
{
    if diagnostics.refresh_error.is_none() && !detected_application_ids.is_empty() {
        schedule_local_ai_enrichment(platform.to_string(), detected_application_ids);
    }
}

struct DeviceAnalysisRunResult {
    warnings: ScanWarningSummary,
    reconciliation: ApplicationReconciliationSummary,
    local_ai_detected_application_ids: Vec<String>,
}

fn scan_cache_diagnostic_for_state(
    platform: &str,
    scan_state: Option<ScanStateRecord>,
    current_timestamp: &str,
    current_scanner_version: i64,
    refresh_interval_seconds: i64,
) -> ScanCacheDiagnostic {
    let Some(scan_state) = scan_state else {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at: None,
            scanner_version: None,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::Missing,
            reason: Some("noScanState".to_string()),
        };
    };

    let last_successful_scan_at = Some(scan_state.last_successful_scan_at.clone());
    let scanner_version = Some(scan_state.scanner_version);

    if scan_state.platform != platform {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at,
            scanner_version,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::Missing,
            reason: Some("platformMismatch".to_string()),
        };
    }

    if scan_state.scanner_version != current_scanner_version {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at,
            scanner_version,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::VersionMismatch,
            reason: Some("scannerVersionMismatch".to_string()),
        };
    }

    let Some(last_scan_seconds) = timestamp_seconds(&scan_state.last_successful_scan_at) else {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at,
            scanner_version,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::Stale,
            reason: Some("invalidScanTimestamp".to_string()),
        };
    };
    let Some(current_seconds) = timestamp_seconds(current_timestamp) else {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at,
            scanner_version,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::Stale,
            reason: Some("invalidCurrentTimestamp".to_string()),
        };
    };
    let age_seconds = current_seconds - last_scan_seconds;

    if age_seconds >= refresh_interval_seconds {
        return ScanCacheDiagnostic {
            platform: platform.to_string(),
            last_successful_scan_at,
            scanner_version,
            current_scanner_version,
            refresh_interval_seconds,
            status: ScanCacheStatus::Stale,
            reason: Some("refreshIntervalExpired".to_string()),
        };
    }

    ScanCacheDiagnostic {
        platform: platform.to_string(),
        last_successful_scan_at,
        scanner_version,
        current_scanner_version,
        refresh_interval_seconds,
        status: ScanCacheStatus::Fresh,
        reason: None,
    }
}

fn acquire_scan_guard() -> DatabaseResult<MutexGuard<'static, ()>> {
    SCAN_GUARD
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| std::io::Error::other("device analysis scan guard is poisoned").into())
}

fn runtime_timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

fn timestamp_seconds(value: &str) -> Option<i64> {
    let normalized = value.trim().trim_end_matches('Z').replace('T', " ");
    let timestamp = normalized.get(0..19)?;
    let year = parse_i64(timestamp.get(0..4)?)?;
    let month = parse_i64(timestamp.get(5..7)?)?;
    let day = parse_i64(timestamp.get(8..10)?)?;
    let hour = parse_i64(timestamp.get(11..13)?)?;
    let minute = parse_i64(timestamp.get(14..16)?)?;
    let second = parse_i64(timestamp.get(17..19)?)?;

    if timestamp.get(4..5)? != "-"
        || timestamp.get(7..8)? != "-"
        || timestamp.get(10..11)? != " "
        || timestamp.get(13..14)? != ":"
        || timestamp.get(16..17)? != ":"
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn parse_i64(value: &str) -> Option<i64> {
    value.parse().ok()
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests;
