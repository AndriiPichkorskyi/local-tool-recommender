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
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use crate::candidate_resolution;
    use crate::database::models::{
        ApplicationCapabilityRecord, ApplicationMetadataRecord, ApplicationRecord,
        CapabilityEvidenceRecord, CapabilityRecord, DetectedApplicationRecord,
    };
    use crate::platform::{
        ApplicationDiscoveryReport, DiscoveredApplication, LaunchTarget, PlatformError,
        PlatformKind, PlatformResult,
    };

    use super::*;

    #[derive(Clone)]
    struct FakePlatformAdapter {
        platform: PlatformKind,
        discoveries: Vec<DiscoveredApplication>,
        warnings: ScanWarningSummary,
        call_count: Rc<Cell<usize>>,
        should_fail: bool,
    }

    impl FakePlatformAdapter {
        fn new(discoveries: Vec<DiscoveredApplication>) -> Self {
            Self {
                platform: PlatformKind::Macos,
                discoveries,
                warnings: ScanWarningSummary::default(),
                call_count: Rc::new(Cell::new(0)),
                should_fail: false,
            }
        }

        fn failing(platform: PlatformKind) -> Self {
            Self {
                platform,
                discoveries: Vec::new(),
                warnings: ScanWarningSummary::default(),
                call_count: Rc::new(Cell::new(0)),
                should_fail: true,
            }
        }

        fn with_warnings(mut self, warnings: ScanWarningSummary) -> Self {
            self.warnings = warnings;
            self
        }

        fn call_count(&self) -> usize {
            self.call_count.get()
        }
    }

    impl PlatformAdapter for FakePlatformAdapter {
        fn platform(&self) -> PlatformKind {
            self.platform
        }

        fn discover_applications_with_warnings(
            &self,
        ) -> PlatformResult<ApplicationDiscoveryReport> {
            self.call_count.set(self.call_count.get() + 1);

            if self.should_fail {
                return Err(PlatformError::not_implemented(
                    self.platform().as_str(),
                    "discover_applications",
                ));
            }

            Ok(ApplicationDiscoveryReport::new(
                self.discoveries.clone(),
                self.warnings.clone(),
            ))
        }
    }

    #[test]
    fn fresh_cache_runs_inventory_check_without_reindexing_unchanged_app() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let discovered_preview = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        );
        let adapter = FakePlatformAdapter::new(vec![discovered_preview.clone()]);
        let detected_preview = matched_detected_application(&discovered_preview);
        repository.upsert_detected_application(&detected_preview)?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-preview-bundle-id".to_string(),
            detected_application_id: detected_preview.id.clone(),
            source_type: "info_plist".to_string(),
            metadata_key: "CFBundleIdentifier".to_string(),
            metadata_value: "com.apple.Preview".to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        })?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-preview-image-convert",
            &detected_preview.id,
            "image.convert",
            "curated",
        ))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;

        let diagnostics = ensure_device_analysis(&repository, &adapter)?;
        let persisted_preview = repository
            .list_persisted_detected_applications_for_platform("macos")?
            .into_iter()
            .find(|application| application.detected_application.id == detected_preview.id)
            .expect("unchanged application should remain detected");

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(
            diagnostics
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.unchanged_count),
            Some(1)
        );
        assert_eq!(diagnostics.detected_application_count, 1);
        assert_eq!(repository.count_application_metadata()?, 1);
        assert_eq!(repository.count_capability_evidence()?, 1);
        assert_eq!(
            persisted_preview.detected_application.detected_at,
            detected_preview.detected_at
        );

        Ok(())
    }

    #[test]
    fn missing_cache_runs_scanner_and_records_scan_state() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);

        let diagnostics = ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(
            diagnostics.device_analysis_phase.phase,
            DeviceAnalysisPhaseStatus::Idle
        );
        assert_eq!(repository.count_scan_state()?, 1);
        assert_eq!(repository.count_detected_applications()?, 1);

        Ok(())
    }

    #[test]
    fn clean_first_run_builds_base_device_knowledge_and_schedules_local_ai() -> DatabaseResult<()> {
        let root = unique_test_directory("first-run-device-knowledge");
        let app_path = root.join("Preview.app");
        let repository = seeded_repository()?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.convert".to_string(),
            confidence: 0.95,
        })?;
        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.apple.Preview</string>
  <key>CFBundleName</key>
  <string>Preview</string>
  <key>CFBundleHelpBookFolder</key>
  <string>Preview Help</string>
  <key>CFBundleHelpBookName</key>
  <string>Preview Help</string>
</dict>
</plist>
"#,
        );
        fs::create_dir_all(
            app_path
                .join("Contents")
                .join("Resources")
                .join("Preview Help"),
        )
        .expect("fixture help book should be created");
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &app_path.to_string_lossy(),
        )]);
        let scheduled_platform = Rc::new(RefCell::new(None));
        let scheduled_ids = Rc::new(RefCell::new(Vec::new()));
        let scheduled_platform_for_closure = Rc::clone(&scheduled_platform);
        let scheduled_ids_for_closure = Rc::clone(&scheduled_ids);

        let diagnostics = ensure_device_analysis_with_local_ai_enrichment(
            &repository,
            &adapter,
            |platform, detected_application_ids| {
                *scheduled_platform_for_closure.borrow_mut() = Some(platform);
                *scheduled_ids_for_closure.borrow_mut() = detected_application_ids;
            },
        )?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(diagnostics.detected_application_count, 1);
        assert_eq!(repository.count_scan_state()?, 1);
        assert_eq!(repository.count_detected_applications()?, 1);
        assert!(repository.count_application_metadata()? > 0);
        assert!(repository.count_documentation_sources()? > 0);
        assert!(repository.count_capability_evidence()? > 0);
        assert_eq!(
            scheduled_platform.borrow().as_deref(),
            Some(PlatformKind::Macos.as_str())
        );
        assert_eq!(scheduled_ids.borrow().len(), 1);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn unchanged_inventory_does_not_schedule_local_ai_enrichment() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let discovered_preview = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        );
        let adapter = FakePlatformAdapter::new(vec![discovered_preview.clone()]);
        repository
            .upsert_detected_application(&matched_detected_application(&discovered_preview))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;
        let scheduled = Rc::new(Cell::new(false));
        let scheduled_for_closure = Rc::clone(&scheduled);

        let diagnostics = ensure_device_analysis_with_local_ai_enrichment(
            &repository,
            &adapter,
            |_platform, _detected_application_ids| scheduled_for_closure.set(true),
        )?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert!(!scheduled.get());

        Ok(())
    }

    #[test]
    fn unchanged_application_materializes_new_curated_catalog_evidence() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "image.ocr".to_string(),
            name: "Extract text from image".to_string(),
            description: "Recognize readable text from an image file.".to_string(),
        })?;
        let discovered_preview = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        );
        let adapter = FakePlatformAdapter::new(vec![discovered_preview.clone()]);
        let detected_preview = matched_detected_application(&discovered_preview);
        let preview_id = detected_preview.id.clone();
        repository.upsert_detected_application(&detected_preview)?;
        repository.upsert_scan_state(&scan_state(
            "macos",
            &repository.current_timestamp()?,
            SCAN_CACHE_VERSION,
        ))?;

        assert!(
            candidate_resolution::resolve_candidates(&repository, "macos", "image.ocr")
                .expect("seeded capability should resolve")
                .is_empty()
        );

        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.ocr".to_string(),
            confidence: 0.85,
        })?;

        let diagnostics = ensure_device_analysis(&repository, &adapter)?;
        let preview_evidence = repository.list_capability_evidence(&preview_id)?;

        assert_eq!(
            diagnostics
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.unchanged_count),
            Some(1)
        );
        assert_eq!(repository.count_application_metadata()?, 0);
        assert_eq!(repository.count_documentation_sources()?, 0);
        assert!(preview_evidence.iter().any(|evidence| {
            evidence.capability_id == "image.ocr"
                && evidence.source_type == "curated_catalog"
                && evidence.source_reference == "application_capabilities:macos-preview:image.ocr"
                && evidence.inference_method == "curated"
                && evidence.confidence == 0.85
        }));
        assert_eq!(
            candidate_resolution::resolve_candidates(&repository, "macos", "image.ocr")
                .expect("seeded capability should resolve")
                .len(),
            1
        );

        Ok(())
    }

    #[test]
    fn base_analysis_failure_does_not_schedule_local_ai() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::failing(PlatformKind::Macos);
        let scheduled = Rc::new(Cell::new(false));
        let scheduled_for_closure = Rc::clone(&scheduled);

        let result = ensure_device_analysis_with_local_ai_enrichment(
            &repository,
            &adapter,
            |_platform, _detected_application_ids| scheduled_for_closure.set(true),
        );

        assert!(result.is_err());
        assert_eq!(adapter.call_count(), 1);
        assert_eq!(repository.count_scan_state()?, 0);
        assert!(!scheduled.get());

        Ok(())
    }

    #[test]
    fn expired_cache_runs_scanner() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);
        repository.upsert_scan_state(&scan_state(
            "macos",
            "2000-01-01 00:00:00",
            SCAN_CACHE_VERSION,
        ))?;

        ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);

        Ok(())
    }

    #[test]
    fn exact_ttl_boundary_is_stale() {
        let diagnostic = scan_cache_diagnostic_for_state(
            "macos",
            Some(scan_state(
                "macos",
                "2026-08-08 00:00:00",
                SCAN_CACHE_VERSION,
            )),
            "2026-08-09 00:00:00",
            SCAN_CACHE_VERSION,
            SCAN_CACHE_REFRESH_INTERVAL_SECONDS,
        );

        assert_eq!(diagnostic.status, ScanCacheStatus::Stale);
        assert_eq!(diagnostic.reason.as_deref(), Some("refreshIntervalExpired"));
    }

    #[test]
    fn version_mismatch_runs_scanner() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);
        repository.upsert_scan_state(&scan_state("macos", "2026-08-08 09:00:00", 0))?;

        ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(
            repository
                .get_scan_state("macos")?
                .expect("scan state should be refreshed")
                .scanner_version,
            SCAN_CACHE_VERSION
        );

        Ok(())
    }

    #[test]
    fn fresh_cache_inventory_check_detects_removed_applications() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;

        ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(repository.count_detected_applications()?, 0);

        Ok(())
    }

    #[test]
    fn failed_auto_refresh_preserves_previous_cache_without_recording_success() -> DatabaseResult<()>
    {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::failing(PlatformKind::Macos);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-preview-bundle-id".to_string(),
            detected_application_id: "detected-preview".to_string(),
            source_type: "info_plist".to_string(),
            metadata_key: "CFBundleIdentifier".to_string(),
            metadata_value: "com.apple.Preview".to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        })?;
        repository.upsert_scan_state(&scan_state(
            "macos",
            "2000-01-01 00:00:00",
            SCAN_CACHE_VERSION,
        ))?;

        let diagnostics = ensure_device_analysis(&repository, &adapter)?;
        let scan_state = repository
            .get_scan_state("macos")?
            .expect("previous scan state should remain");

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(scan_state.last_successful_scan_at, "2000-01-01 00:00:00");
        assert_eq!(repository.count_detected_applications()?, 1);
        assert_eq!(repository.count_application_metadata()?, 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Stale);
        assert_eq!(
            diagnostics.device_analysis_phase.phase,
            DeviceAnalysisPhaseStatus::Failed
        );
        assert!(diagnostics.refresh_error.is_some());

        Ok(())
    }

    #[test]
    fn failed_refresh_without_previous_cache_does_not_mark_cache_fresh() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::failing(PlatformKind::Macos);

        let result = ensure_device_analysis(&repository, &adapter);

        assert!(result.is_err());
        assert_eq!(adapter.call_count(), 1);
        assert_eq!(repository.count_scan_state()?, 0);
        assert_eq!(repository.count_detected_applications()?, 0);

        Ok(())
    }

    #[test]
    fn successful_scan_with_recoverable_warnings_completes() -> DatabaseResult<()> {
        let root = unique_test_directory("recoverable-warning-scan");
        let app_path = root.join("Preview.app");
        let repository = seeded_repository()?;
        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.apple.Preview</string>
  <key>CFBundleName</key>
  <string>Preview</string>
</dict>
</plist>
"#,
        );
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &app_path.to_string_lossy(),
        )])
        .with_warnings(ScanWarningSummary {
            skipped_entries: 1,
            unavailable_metadata: 1,
            ..ScanWarningSummary::default()
        });

        let diagnostics = force_refresh_device_analysis(&repository, &adapter)?;
        let warnings = diagnostics
            .scan_warnings
            .as_ref()
            .expect("fresh scan diagnostics should include warning summary");

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(diagnostics.detected_application_count, 1);
        assert_eq!(warnings.skipped_entries, 1);
        assert_eq!(warnings.unavailable_metadata, 1);
        assert_eq!(warnings.total(), 2);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn updated_application_refreshes_only_affected_derived_state_and_preserves_id(
    ) -> DatabaseResult<()> {
        let root = unique_test_directory("updated-app-refresh");
        let app_path = root.join("Preview.app");
        let repository = seeded_repository()?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.convert".to_string(),
            confidence: 0.95,
        })?;
        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.apple.Preview</string>
  <key>CFBundleName</key>
  <string>Preview</string>
  <key>CFBundleShortVersionString</key>
  <string>2.0</string>
</dict>
</plist>
"#,
        );
        let mut current_preview = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &app_path.to_string_lossy(),
        );
        current_preview.version = Some("2.0".to_string());
        let mut previous_preview = matched_detected_application(&current_preview);
        previous_preview.version = Some("1.0".to_string());
        let preview_id = previous_preview.id.clone();
        let other_discovery = discovered_application(
            "Other Tool",
            Some("com.example.other-tool"),
            "/Applications/Other Tool.app",
        );
        let other_application = unmatched_detected_application(&other_discovery);
        let other_id = other_application.id.clone();
        repository.upsert_detected_application(&previous_preview)?;
        repository.upsert_detected_application(&other_application)?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-preview-old".to_string(),
            detected_application_id: preview_id.clone(),
            source_type: "test".to_string(),
            metadata_key: "OldKey".to_string(),
            metadata_value: "old".to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        })?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-other".to_string(),
            detected_application_id: other_id.clone(),
            source_type: "test".to_string(),
            metadata_key: "KeepKey".to_string(),
            metadata_value: "keep".to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        })?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-preview-old",
            &preview_id,
            "image.convert",
            "test_previous",
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-other",
            &other_id,
            "image.convert",
            "test_previous",
        ))?;
        let adapter = FakePlatformAdapter::new(vec![current_preview, other_discovery]);

        let diagnostics = force_refresh_device_analysis(&repository, &adapter)?;
        let persisted_preview = repository
            .list_persisted_detected_applications_for_platform("macos")?
            .into_iter()
            .find(|application| application.detected_application.id == preview_id)
            .expect("updated application should preserve its detected row id");
        let preview_metadata = repository.list_application_metadata(&preview_id)?;
        let other_metadata = repository.list_application_metadata(&other_id)?;
        let preview_evidence = repository.list_capability_evidence(&preview_id)?;
        let other_evidence = repository.list_capability_evidence(&other_id)?;

        assert_eq!(
            diagnostics
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.updated_count),
            Some(1)
        );
        assert_eq!(
            diagnostics
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.unchanged_count),
            Some(1)
        );
        assert_eq!(
            persisted_preview.detected_application.version.as_deref(),
            Some("2.0")
        );
        assert!(preview_metadata
            .iter()
            .all(|metadata| metadata.metadata_key != "OldKey"));
        assert!(preview_metadata
            .iter()
            .any(|metadata| metadata.metadata_key == "CFBundleIdentifier"));
        assert_eq!(other_metadata.len(), 1);
        assert!(preview_evidence
            .iter()
            .all(|evidence| evidence.inference_method != "test_previous"));
        assert_eq!(other_evidence.len(), 1);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn updated_application_collection_failure_preserves_previous_valid_knowledge(
    ) -> DatabaseResult<()> {
        let root = unique_test_directory("updated-app-stale");
        let old_app_path = root.join("Preview.app");
        let stale_app_path = root.join("Moved Preview.app");
        let repository = seeded_repository()?;
        write_app_bundle(
            &old_app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.apple.Preview</string>
  <key>CFBundleName</key>
  <string>Preview</string>
</dict>
</plist>
"#,
        );
        let old_discovery = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &old_app_path.to_string_lossy(),
        );
        let mut current_discovery = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &stale_app_path.to_string_lossy(),
        );
        current_discovery.version = Some("2.0".to_string());
        let previous_preview = matched_detected_application(&old_discovery);
        let preview_id = previous_preview.id.clone();
        repository.upsert_detected_application(&previous_preview)?;
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: "metadata-preview-previous".to_string(),
            detected_application_id: preview_id.clone(),
            source_type: "test".to_string(),
            metadata_key: "PreviousKey".to_string(),
            metadata_value: "previous".to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        })?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-preview-previous",
            &preview_id,
            "image.convert",
            "test_previous",
        ))?;
        let adapter = FakePlatformAdapter::new(vec![current_discovery]);

        let diagnostics = force_refresh_device_analysis(&repository, &adapter)?;
        let persisted_preview = repository
            .list_persisted_detected_applications_for_platform("macos")?
            .into_iter()
            .find(|application| application.detected_application.id == preview_id)
            .expect("unsafe updated application should keep previous row");

        assert_eq!(
            diagnostics
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.updated_count),
            Some(1)
        );
        assert_eq!(
            diagnostics
                .scan_warnings
                .as_ref()
                .map(|warnings| warnings.stale_paths),
            Some(1)
        );
        assert_eq!(
            persisted_preview.detected_application.version.as_deref(),
            Some("1.0")
        );
        assert_eq!(
            persisted_preview.detected_application.path,
            old_app_path.to_string_lossy()
        );
        assert_eq!(repository.count_application_metadata()?, 1);
        assert_eq!(repository.count_capability_evidence()?, 1);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn manual_force_uses_reconciliation_without_reindexing_unchanged_inventory(
    ) -> DatabaseResult<()> {
        let root = unique_test_directory("manual-unchanged-rescan");
        let app_path = root.join("Preview.app");
        let repository = seeded_repository()?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.convert".to_string(),
            confidence: 0.95,
        })?;
        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.apple.Preview</string>
  <key>CFBundleName</key>
  <string>Preview</string>
</dict>
</plist>
"#,
        );
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            &app_path.to_string_lossy(),
        )]);

        let first = force_refresh_device_analysis(&repository, &adapter)?;
        let metadata_count = repository.count_application_metadata()?;
        let documentation_count = repository.count_documentation_sources()?;
        let evidence_count = repository.count_capability_evidence()?;
        let second = force_refresh_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 2);
        assert_eq!(first.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(second.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(second.detected_application_count, 1);
        assert_eq!(
            second
                .inventory_reconciliation
                .as_ref()
                .map(|reconciliation| reconciliation.unchanged_count),
            Some(1)
        );
        assert_eq!(repository.count_application_metadata()?, metadata_count);
        assert_eq!(
            repository.count_documentation_sources()?,
            documentation_count
        );
        assert_eq!(repository.count_capability_evidence()?, evidence_count);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn zero_application_scan_is_successful_and_prunes_platform_state() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;

        let diagnostics = force_refresh_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.detected_application_count, 0);
        assert_eq!(repository.count_detected_applications()?, 0);
        assert_eq!(repository.count_scan_state()?, 1);

        Ok(())
    }

    #[test]
    fn removed_application_is_no_longer_candidate_resolver_eligible() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-preview-image-convert",
            "detected-preview",
            "image.convert",
            "curated",
        ))?;
        assert_eq!(
            candidate_resolution::resolve_candidates(&repository, "macos", "image.convert")
                .expect("seeded capability should resolve")
                .len(),
            1
        );

        force_refresh_device_analysis(&repository, &adapter)?;

        assert!(
            candidate_resolution::resolve_candidates(&repository, "macos", "image.convert")
                .expect("seeded capability should resolve")
                .is_empty()
        );

        Ok(())
    }

    #[test]
    fn platform_mismatch_is_not_treated_as_fresh() {
        let diagnostic = scan_cache_diagnostic_for_state(
            "macos",
            Some(scan_state(
                "windows",
                "2026-08-08 09:00:00",
                SCAN_CACHE_VERSION,
            )),
            "2026-08-08 10:00:00",
            SCAN_CACHE_VERSION,
            SCAN_CACHE_REFRESH_INTERVAL_SECONDS,
        );

        assert_eq!(diagnostic.status, ScanCacheStatus::Missing);
        assert_eq!(diagnostic.reason.as_deref(), Some("platformMismatch"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_device_analysis_cache_smoke() -> DatabaseResult<()> {
        use std::time::{Duration, Instant};

        use crate::database::seed_initial_data;
        use crate::platform::MacOsPlatformAdapter;
        use crate::recommendation_pipeline::{self, RecommendationPipelineStatus};

        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        let force_start = Instant::now();
        let forced_diagnostics = force_refresh_device_analysis(&repository, &MacOsPlatformAdapter)?;
        let force_duration = force_start.elapsed();
        let first_scan_state = repository
            .get_scan_state("macos")?
            .expect("forced scan should record scan state");
        let metadata_count_after_first = repository.count_application_metadata()?;
        let documentation_count_after_first = repository.count_documentation_sources()?;
        let evidence_count_after_first = repository.count_capability_evidence()?;

        let ensure_start = Instant::now();
        let cached_diagnostics = ensure_device_analysis(&repository, &MacOsPlatformAdapter)?;
        let ensure_duration = ensure_start.elapsed();
        let unchanged_reconciliation = cached_diagnostics
            .inventory_reconciliation
            .as_ref()
            .expect("second real inventory check should report reconciliation counts");

        std::thread::sleep(Duration::from_secs(1));

        let second_force_start = Instant::now();
        let second_forced_diagnostics =
            force_refresh_device_analysis(&repository, &MacOsPlatformAdapter)?;
        let second_force_duration = second_force_start.elapsed();
        let second_scan_state = repository
            .get_scan_state("macos")?
            .expect("manual force with fresh cache should record scan state");

        eprintln!(
            "real macOS scan cache smoke: forced scan {:?}, cached ensure {:?}, manual force with fresh cache {:?}, {} detected, {} matched, cache {:?} v{:?}",
            force_duration,
            ensure_duration,
            second_force_duration,
            forced_diagnostics.detected_application_count,
            forced_diagnostics
                .applications
                .iter()
                .filter(|application| application.catalog_application.is_some())
                .count(),
            cached_diagnostics.scan_cache.status,
            cached_diagnostics.scan_cache.scanner_version
        );
        eprintln!(
            "real macOS scan cache matched samples: {}",
            forced_diagnostics
                .applications
                .iter()
                .filter_map(|application| {
                    Some(format!(
                        "{} -> {} via {}",
                        application.detected_application.name,
                        application.catalog_application.as_ref()?.name,
                        application.detected_application.match_method
                    ))
                })
                .take(6)
                .collect::<Vec<_>>()
                .join(", ")
        );
        eprintln!(
            "real macOS scan cache unmatched samples: {}",
            forced_diagnostics
                .applications
                .iter()
                .filter(|application| application.catalog_application.is_none())
                .map(|application| application.detected_application.name.clone())
                .take(6)
                .collect::<Vec<_>>()
                .join(", ")
        );

        assert!(forced_diagnostics.detected_application_count > 0);
        assert_eq!(first_scan_state.scanner_version, SCAN_CACHE_VERSION);
        assert_eq!(cached_diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(
            forced_diagnostics.detected_application_count,
            cached_diagnostics.detected_application_count
        );
        assert_eq!(
            unchanged_reconciliation.unchanged_count,
            forced_diagnostics.detected_application_count
        );
        assert_eq!(unchanged_reconciliation.new_count, 0);
        assert_eq!(unchanged_reconciliation.updated_count, 0);
        assert_eq!(unchanged_reconciliation.removed_count, 0);
        assert_eq!(
            repository.count_application_metadata()?,
            metadata_count_after_first
        );
        assert_eq!(
            repository.count_documentation_sources()?,
            documentation_count_after_first
        );
        assert_eq!(
            repository.count_capability_evidence()?,
            evidence_count_after_first
        );
        let recommendation_result = recommendation_pipeline::get_recommendations_for_query(
            &repository,
            "macos",
            "How can I convert this image to another format?",
        )
        .expect("existing seeded recommendation should still work after reconciliation");
        assert_eq!(
            recommendation_result.status,
            RecommendationPipelineStatus::Recommendations
        );
        assert!(!recommendation_result.recommendations.is_empty());
        assert_eq!(second_scan_state.scanner_version, SCAN_CACHE_VERSION);
        assert!(
            second_scan_state.last_successful_scan_at >= first_scan_state.last_successful_scan_at
        );
        assert!(second_forced_diagnostics.detected_application_count > 0);

        Ok(())
    }

    fn seeded_repository() -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&CapabilityRecord {
            id: "image.convert".to_string(),
            name: "Convert image".to_string(),
            description: "Convert image formats.".to_string(),
        })?;
        repository.upsert_application(&ApplicationRecord {
            id: "macos-preview".to_string(),
            identifier: Some("com.apple.Preview".to_string()),
            name: "Preview".to_string(),
            platform: "macos".to_string(),
            is_system: true,
            is_free: true,
            is_local: true,
        })?;

        Ok(repository)
    }

    fn scan_state(
        platform: &str,
        last_successful_scan_at: &str,
        scanner_version: i64,
    ) -> ScanStateRecord {
        ScanStateRecord {
            platform: platform.to_string(),
            last_successful_scan_at: last_successful_scan_at.to_string(),
            scanner_version,
        }
    }

    fn detected_application(id: &str) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: None,
            identifier: Some("com.apple.Preview".to_string()),
            match_method: "identifier".to_string(),
            name: "Preview".to_string(),
            path: "/Applications/Preview.app".to_string(),
            version: Some("1.0".to_string()),
            platform: "macos".to_string(),
            detected_at: "2026-08-08 09:00:00".to_string(),
        }
    }

    fn matched_detected_application(
        discovered_application: &DiscoveredApplication,
    ) -> DetectedApplicationRecord {
        let mut detected_application =
            detected_application_sync::detected_application_record_for_discovered_application(
                discovered_application,
                "2026-08-08 09:00:00",
            );

        detected_application.application_id = Some("macos-preview".to_string());
        detected_application.match_method = "identifier".to_string();
        detected_application
    }

    fn unmatched_detected_application(
        discovered_application: &DiscoveredApplication,
    ) -> DetectedApplicationRecord {
        detected_application_sync::detected_application_record_for_discovered_application(
            discovered_application,
            "2026-08-08 09:00:00",
        )
    }

    fn capability_evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        inference_method: &str,
    ) -> CapabilityEvidenceRecord {
        CapabilityEvidenceRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            capability_id: capability_id.to_string(),
            source_type: "test".to_string(),
            source_reference: "test-source".to_string(),
            evidence_text: "test evidence".to_string(),
            confidence: 0.9,
            inference_method: inference_method.to_string(),
            collected_at: "2026-08-08 09:00:00".to_string(),
        }
    }

    fn discovered_application(
        name: &str,
        identifier: Option<&str>,
        path: &str,
    ) -> DiscoveredApplication {
        let path = PathBuf::from(path);

        DiscoveredApplication {
            catalog_application_id: None,
            identifier: identifier.map(str::to_string),
            launch_target: LaunchTarget::ApplicationPath(path.clone()),
            name: name.to_string(),
            path,
            platform: "macos".to_string(),
            version: Some("1.0".to_string()),
        }
    }

    fn write_app_bundle(app_path: &Path, info_plist: &str) {
        let contents_path = app_path.join("Contents");

        fs::create_dir_all(&contents_path).expect("fixture app Contents should be created");
        fs::write(contents_path.join("Info.plist"), info_plist)
            .expect("fixture Info.plist should be written");
    }

    fn unique_test_directory(label: &str) -> PathBuf {
        let unique_suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after UNIX epoch")
            .as_nanos();

        std::env::temp_dir().join(format!("local-tool-recommender-{label}-{unique_suffix}"))
    }

    fn remove_test_directory(path: &Path) {
        if path.exists() {
            fs::remove_dir_all(path).expect("fixture root should be removed");
        }
    }
}
