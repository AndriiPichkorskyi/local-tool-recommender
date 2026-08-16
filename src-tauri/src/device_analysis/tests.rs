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
    ApplicationDiscoveryReport, DiscoveredApplication, LaunchTarget, PlatformError, PlatformKind,
    PlatformResult,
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

    fn discover_applications_with_warnings(&self) -> PlatformResult<ApplicationDiscoveryReport> {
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
    repository.upsert_detected_application(&matched_detected_application(&discovered_preview))?;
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
fn failed_auto_refresh_preserves_previous_cache_without_recording_success() -> DatabaseResult<()> {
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
fn updated_application_refreshes_only_affected_derived_state_and_preserves_id() -> DatabaseResult<()>
{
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
fn updated_application_collection_failure_preserves_previous_valid_knowledge() -> DatabaseResult<()>
{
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
fn manual_force_uses_reconciliation_without_reindexing_unchanged_inventory() -> DatabaseResult<()> {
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
    let document_chunk_count_after_first = repository.count_document_chunks()?;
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
        "real macOS scan cache document index: {} documentation sources, {} document chunks after a fresh in-memory scan (no LLM enrichment run)",
        documentation_count_after_first, document_chunk_count_after_first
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
    // Chunking and FTS indexing must happen as part of the scan itself,
    // independent of LLM enrichment (which this test never runs) -- a
    // fresh scan that finds documentation sources but produces zero
    // document chunks means the lexical/vector document channels would
    // have nothing to search until enrichment eventually finishes.
    if documentation_count_after_first > 0 {
        assert!(
            document_chunk_count_after_first > 0,
            "expected a fresh scan to index {documentation_count_after_first} documentation \
             sources into document chunks without running LLM enrichment, but found 0 chunks"
        );
    }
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
    assert!(second_scan_state.last_successful_scan_at >= first_scan_state.last_successful_scan_at);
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
