use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::application_capability_resolution;
use crate::application_evidence_collection;
use crate::database::models::ScanStateRecord;
use crate::database::{DatabaseResult, Repository};
use crate::detected_application_sync;
use crate::platform::{ApplicationDiscoveryReport, PlatformAdapter, ScanWarningSummary};
use crate::scan_diagnostics::{self, ScanCacheDiagnostic, ScanCacheStatus, ScanDiagnostics};

pub const SCAN_CACHE_VERSION: i64 = 1;
pub const SCAN_CACHE_REFRESH_INTERVAL_SECONDS: i64 = 24 * 60 * 60;

static SCAN_GUARD: OnceLock<Mutex<()>> = OnceLock::new();

pub fn load_cached_scan_diagnostics(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;

    scan_diagnostics::load_scan_diagnostics(repository, platform, scan_cache, None, None)
}

pub fn ensure_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let _guard = acquire_scan_guard()?;
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;

    if scan_cache.status == ScanCacheStatus::Fresh {
        return scan_diagnostics::load_scan_diagnostics(
            repository, platform, scan_cache, None, None,
        );
    }

    let previous_cache_exists = scan_cache.last_successful_scan_at.is_some();

    match run_full_device_analysis(repository, adapter) {
        Ok(run_result) => {
            load_scan_diagnostics_with_warnings(repository, adapter, run_result.warnings)
        }
        Err(error) if previous_cache_exists => {
            let preserved_cache = scan_cache_diagnostic(repository, platform)?;

            scan_diagnostics::load_scan_diagnostics(
                repository,
                platform,
                preserved_cache,
                Some(error.to_string()),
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
    S: FnOnce(String),
{
    let platform = adapter.platform().as_str().to_string();
    let diagnostics = ensure_device_analysis(repository, adapter)?;

    schedule_local_ai_enrichment_if_base_ready(
        &platform,
        &diagnostics,
        schedule_local_ai_enrichment,
    );

    Ok(diagnostics)
}

pub fn force_refresh_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<ScanDiagnostics> {
    let _guard = acquire_scan_guard()?;

    let run_result = run_full_device_analysis(repository, adapter)?;

    load_scan_diagnostics_with_warnings(repository, adapter, run_result.warnings)
}

pub fn force_refresh_device_analysis_with_local_ai_enrichment<S>(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
    schedule_local_ai_enrichment: S,
) -> DatabaseResult<ScanDiagnostics>
where
    S: FnOnce(String),
{
    let platform = adapter.platform().as_str().to_string();
    let diagnostics = force_refresh_device_analysis(repository, adapter)?;

    schedule_local_ai_enrichment_if_base_ready(
        &platform,
        &diagnostics,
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

fn run_full_device_analysis(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
) -> DatabaseResult<DeviceAnalysisRunResult> {
    let platform = adapter.platform().as_str().to_string();
    let discovery_report = adapter.discover_applications_with_warnings()?;

    repository.begin_immediate_transaction()?;

    let result = run_device_analysis_pipeline(repository, &platform, discovery_report);

    match result {
        Ok(run_result) => {
            repository.commit_transaction()?;

            Ok(run_result)
        }
        Err(error) => {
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
    discovery_report: ApplicationDiscoveryReport,
) -> DatabaseResult<DeviceAnalysisRunResult> {
    let ApplicationDiscoveryReport {
        applications: discovered_applications,
        mut warnings,
    } = discovery_report;
    let persisted_applications =
        detected_application_sync::sync_discovered_applications_for_platform(
            repository,
            platform,
            discovered_applications,
        )?;

    repository.delete_collected_application_data_for_platform(platform)?;

    let evidence_summary = application_evidence_collection::collect_detected_application_evidence(
        repository,
        &persisted_applications,
    )?;
    warnings.merge(&evidence_summary.warnings);
    let capability_resolution_summary =
        application_capability_resolution::resolve_detected_application_capabilities(
            repository,
            &persisted_applications,
        )?;
    let scan_completed_at = repository.current_timestamp()?;

    repository.upsert_scan_state(&ScanStateRecord {
        platform: platform.to_string(),
        last_successful_scan_at: scan_completed_at,
        scanner_version: SCAN_CACHE_VERSION,
    })?;

    #[cfg(debug_assertions)]
    {
        let matched_count = persisted_applications
            .iter()
            .filter(|application| application.catalog_application.is_some())
            .count();

        eprintln!(
            "[device-analysis] full scan persisted {} applications ({} matched)",
            persisted_applications.len(),
            matched_count
        );
        eprintln!(
            "[device-analysis] collected evidence for {} applications ({} with readable metadata, {} metadata records, {} documentation sources)",
            evidence_summary.inspected_applications,
            evidence_summary.metadata_readable_applications,
            evidence_summary.metadata_records,
            evidence_summary.documentation_sources
        );
        eprintln!(
            "[device-analysis] resolved capability evidence for {} applications ({} records: curated={}, metadata_rule={}, documentation_rule={})",
            capability_resolution_summary.detected_applications_considered,
            capability_resolution_summary.evidence_records,
            capability_resolution_summary.curated_records,
            capability_resolution_summary.metadata_rule_records,
            capability_resolution_summary.documentation_rule_records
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

    Ok(DeviceAnalysisRunResult { warnings })
}

fn load_scan_diagnostics_with_warnings(
    repository: &Repository,
    adapter: &dyn PlatformAdapter,
    warnings: ScanWarningSummary,
) -> DatabaseResult<ScanDiagnostics> {
    let platform = adapter.platform().as_str();
    let scan_cache = scan_cache_diagnostic(repository, platform)?;

    scan_diagnostics::load_scan_diagnostics(repository, platform, scan_cache, None, Some(warnings))
}

fn schedule_local_ai_enrichment_if_base_ready<S>(
    platform: &str,
    diagnostics: &ScanDiagnostics,
    schedule_local_ai_enrichment: S,
) where
    S: FnOnce(String),
{
    if diagnostics.refresh_error.is_none() {
        schedule_local_ai_enrichment(platform.to_string());
    }
}

struct DeviceAnalysisRunResult {
    warnings: ScanWarningSummary,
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

    use crate::database::models::{
        ApplicationCapabilityRecord, ApplicationMetadataRecord, ApplicationRecord,
        CapabilityRecord, DetectedApplicationRecord,
    };
    use crate::platform::{
        DiscoveredApplication, LaunchTarget, PlatformError, PlatformKind, PlatformResult,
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
    fn fresh_cache_skips_scanner() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;

        let diagnostics = ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 0);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(diagnostics.detected_application_count, 1);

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
        let scheduled_platform_for_closure = Rc::clone(&scheduled_platform);

        let diagnostics =
            ensure_device_analysis_with_local_ai_enrichment(&repository, &adapter, |platform| {
                *scheduled_platform_for_closure.borrow_mut() = Some(platform);
            })?;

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

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn fresh_cache_schedules_enrichment_without_rescanning() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;
        let scheduled = Rc::new(Cell::new(false));
        let scheduled_for_closure = Rc::clone(&scheduled);

        let diagnostics =
            ensure_device_analysis_with_local_ai_enrichment(&repository, &adapter, |_| {
                scheduled_for_closure.set(true)
            })?;

        assert_eq!(adapter.call_count(), 0);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert!(scheduled.get());

        Ok(())
    }

    #[test]
    fn base_analysis_failure_does_not_schedule_local_ai() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::failing(PlatformKind::Macos);
        let scheduled = Rc::new(Cell::new(false));
        let scheduled_for_closure = Rc::clone(&scheduled);

        let result = ensure_device_analysis_with_local_ai_enrichment(&repository, &adapter, |_| {
            scheduled_for_closure.set(true)
        });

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
    fn current_version_reuses_fresh_cache() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![]);
        repository.upsert_detected_application(&detected_application("detected-preview"))?;
        let fresh_timestamp = repository.current_timestamp()?;
        repository.upsert_scan_state(&scan_state("macos", &fresh_timestamp, SCAN_CACHE_VERSION))?;

        ensure_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 0);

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
    fn manual_force_runs_even_when_cache_is_fresh() -> DatabaseResult<()> {
        let repository = seeded_repository()?;
        let adapter = FakePlatformAdapter::new(vec![discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        )]);
        repository.upsert_scan_state(&scan_state(
            "macos",
            "2026-08-08 09:00:00",
            SCAN_CACHE_VERSION,
        ))?;

        let diagnostics = force_refresh_device_analysis(&repository, &adapter)?;

        assert_eq!(adapter.call_count(), 1);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(diagnostics.detected_application_count, 1);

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

        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        let force_start = Instant::now();
        let forced_diagnostics = force_refresh_device_analysis(&repository, &MacOsPlatformAdapter)?;
        let force_duration = force_start.elapsed();
        let first_scan_state = repository
            .get_scan_state("macos")?
            .expect("forced scan should record scan state");

        let failing_adapter = FakePlatformAdapter::failing(PlatformKind::Macos);
        let ensure_start = Instant::now();
        let cached_diagnostics = ensure_device_analysis(&repository, &failing_adapter)?;
        let ensure_duration = ensure_start.elapsed();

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
        assert_eq!(failing_adapter.call_count(), 0);
        assert_eq!(
            forced_diagnostics.detected_application_count,
            cached_diagnostics.detected_application_count
        );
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
