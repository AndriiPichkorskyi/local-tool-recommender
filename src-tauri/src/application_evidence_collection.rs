// File overview: Collects metadata and local documentation sources for detected applications.

use std::path::PathBuf;

use crate::database::models::{
    ApplicationMetadataRecord, DocumentationSourceRecord, PersistedDetectedApplicationRecord,
};
use crate::database::{DatabaseResult, Repository};
use crate::platform::macos_metadata::MacOsApplicationEvidenceCollector;
use crate::platform::{
    LocalApplicationEvidence, LocalDocumentationSource, LocalMetadataItem, ScanWarningSummary,
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ApplicationEvidenceCollectionSummary {
    pub inspected_applications: usize,
    pub metadata_readable_applications: usize,
    pub applications_with_document_metadata: usize,
    pub applications_with_url_schemes: usize,
    pub applications_with_documentation_sources: usize,
    pub metadata_records: usize,
    pub documentation_sources: usize,
    pub warnings: ScanWarningSummary,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectedApplicationEvidence {
    pub detected_application_id: String,
    pub platform: String,
    pub evidence: LocalApplicationEvidence,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CollectedApplicationEvidenceBatch {
    pub summary: ApplicationEvidenceCollectionSummary,
    pub applications: Vec<CollectedApplicationEvidence>,
}

#[cfg(test)]
pub fn collect_detected_application_evidence(
    repository: &Repository,
    applications: &[PersistedDetectedApplicationRecord],
) -> DatabaseResult<ApplicationEvidenceCollectionSummary> {
    let batch = collect_local_application_evidence(applications);
    let collected_at = repository.current_timestamp()?;

    persist_collected_application_evidence(repository, &collected_at, &batch.applications)?;

    Ok(batch.summary)
}

/// One-time backfill for detected applications that predate the Tier-0
/// evidence collector (`NS*UsageDescription`/`LSApplicationCategoryType`
/// pattern collection, see `docs/week5-retrieval-rework-plan.md` §2 "Tier
/// 0"). `device_analysis::run_incremental_device_analysis` only collects
/// metadata/documentation evidence for applications the reconciliation plan
/// marks `changed` (new or updated) -- an application that was already
/// `unchanged` before this collector existed is never re-evaluated, so it
/// is stuck with zero `application_metadata` rows indefinitely, even across
/// repeated rescans. Called once at startup (see `lib.rs`), scoped to
/// applications with no metadata rows at all, so this is a cheap read-only
/// query and a no-op for every application once its first backfill has run.
pub fn backfill_missing_application_metadata(
    repository: &Repository,
) -> DatabaseResult<ApplicationEvidenceCollectionSummary> {
    let applications = repository.list_persisted_detected_applications()?;
    let covered = repository.list_detected_application_ids_with_application_metadata()?;
    let missing = applications
        .into_iter()
        .filter(|application| !covered.contains(&application.detected_application.id))
        .collect::<Vec<_>>();

    if missing.is_empty() {
        return Ok(ApplicationEvidenceCollectionSummary::default());
    }

    let batch = collect_local_application_evidence(&missing);
    let collected_at = repository.current_timestamp()?;

    persist_collected_application_evidence(repository, &collected_at, &batch.applications)?;

    Ok(batch.summary)
}

pub fn collect_local_application_evidence(
    applications: &[PersistedDetectedApplicationRecord],
) -> CollectedApplicationEvidenceBatch {
    let mut summary = ApplicationEvidenceCollectionSummary {
        inspected_applications: applications.len(),
        ..ApplicationEvidenceCollectionSummary::default()
    };
    let applications = applications
        .iter()
        .map(|application| {
            let evidence = collect_evidence_for_application(application);

            update_summary(&mut summary, &evidence);

            CollectedApplicationEvidence {
                detected_application_id: application.detected_application.id.clone(),
                platform: application.detected_application.platform.clone(),
                evidence,
            }
        })
        .collect();

    CollectedApplicationEvidenceBatch {
        summary,
        applications,
    }
}

pub fn persist_collected_application_evidence(
    repository: &Repository,
    collected_at: &str,
    applications: &[CollectedApplicationEvidence],
) -> DatabaseResult<()> {
    for application in applications {
        persist_metadata(
            repository,
            &application.detected_application_id,
            collected_at,
            application.evidence.metadata.clone(),
        )?;
        persist_documentation_sources(
            repository,
            &application.detected_application_id,
            collected_at,
            application.evidence.documentation_sources.clone(),
        )?;
    }

    Ok(())
}

fn collect_evidence_for_application(
    application: &PersistedDetectedApplicationRecord,
) -> LocalApplicationEvidence {
    if application.detected_application.platform != "macos" {
        return LocalApplicationEvidence::default();
    }

    let path = PathBuf::from(&application.detected_application.path);

    MacOsApplicationEvidenceCollector.collect(&path)
}

fn persist_metadata(
    repository: &Repository,
    detected_application_id: &str,
    collected_at: &str,
    metadata_items: Vec<LocalMetadataItem>,
) -> DatabaseResult<()> {
    for item in metadata_items {
        repository.upsert_application_metadata(&ApplicationMetadataRecord {
            id: stable_record_id(
                "metadata",
                &[
                    detected_application_id,
                    &item.source_type,
                    &item.metadata_key,
                ],
            ),
            detected_application_id: detected_application_id.to_string(),
            source_type: item.source_type,
            metadata_key: item.metadata_key,
            metadata_value: item.metadata_value,
            collected_at: collected_at.to_string(),
        })?;
    }

    Ok(())
}

fn persist_documentation_sources(
    repository: &Repository,
    detected_application_id: &str,
    collected_at: &str,
    documentation_sources: Vec<LocalDocumentationSource>,
) -> DatabaseResult<()> {
    for source in documentation_sources {
        repository.upsert_documentation_source(&DocumentationSourceRecord {
            id: stable_record_id(
                "documentation",
                &[
                    detected_application_id,
                    &source.source_type,
                    &source.source_reference,
                ],
            ),
            detected_application_id: detected_application_id.to_string(),
            source_type: source.source_type,
            source_reference: source.source_reference,
            title: source.title,
            collected_at: collected_at.to_string(),
        })?;
    }

    Ok(())
}

fn update_summary(
    summary: &mut ApplicationEvidenceCollectionSummary,
    evidence: &LocalApplicationEvidence,
) {
    if evidence.metadata_readable {
        summary.metadata_readable_applications += 1;
    }

    if evidence.metadata.iter().any(is_document_metadata) {
        summary.applications_with_document_metadata += 1;
    }

    if evidence.metadata.iter().any(is_url_scheme_metadata) {
        summary.applications_with_url_schemes += 1;
    }

    if !evidence.documentation_sources.is_empty() {
        summary.applications_with_documentation_sources += 1;
    }

    summary.warnings.merge(&evidence.warnings);
    summary.metadata_records += evidence.metadata.len();
    summary.documentation_sources += evidence.documentation_sources.len();
}

fn is_document_metadata(metadata: &LocalMetadataItem) -> bool {
    metadata.metadata_key.starts_with("CFBundleDocumentTypes.")
        || metadata
            .metadata_key
            .starts_with("UTExportedTypeDeclarations.")
        || metadata
            .metadata_key
            .starts_with("UTImportedTypeDeclarations.")
}

fn is_url_scheme_metadata(metadata: &LocalMetadataItem) -> bool {
    metadata.metadata_key.starts_with("CFBundleURLTypes.")
}

fn stable_record_id(prefix: &str, parts: &[&str]) -> String {
    let mut bytes = Vec::new();

    for part in parts {
        bytes.extend_from_slice(part.as_bytes());
        bytes.push(0);
    }

    format!("{prefix}:{}", hex_encode(&bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::database::models::{ApplicationMetadataRecord, DetectedApplicationRecord};

    use super::*;

    #[test]
    fn collection_persists_metadata_and_documentation_for_unknown_detected_application(
    ) -> DatabaseResult<()> {
        let root = unique_test_directory("unknown-detected-evidence");
        let app_path = root.join("UnknownFixture.app");
        let repository = Repository::open_in_memory()?;

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.example.unknown-fixture</string>
  <key>CFBundleShortVersionString</key>
  <string>2.0</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.png</string>
      </array>
    </dict>
  </array>
  <key>CFBundleHelpBookFolder</key>
  <string>Unknown Help</string>
  <key>CFBundleHelpBookName</key>
  <string>Unknown Fixture Help</string>
</dict>
</plist>
"#,
        );
        fs::create_dir_all(
            app_path
                .join("Contents")
                .join("Resources")
                .join("Unknown Help"),
        )
        .expect("help book fixture should be created");
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-unknown-fixture".to_string(),
            application_id: None,
            identifier: None,
            match_method: "unmatched".to_string(),
            name: "Unknown Fixture".to_string(),
            path: app_path.to_string_lossy().to_string(),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-07T12:00:00Z".to_string(),
        })?;

        let applications = repository.list_persisted_detected_applications()?;
        let first_summary = collect_detected_application_evidence(&repository, &applications)?;
        let second_summary = collect_detected_application_evidence(&repository, &applications)?;
        let metadata = repository.list_application_metadata("detected-unknown-fixture")?;
        let documentation_sources =
            repository.list_documentation_sources("detected-unknown-fixture")?;

        assert_eq!(first_summary, second_summary);
        assert_eq!(first_summary.inspected_applications, 1);
        assert_eq!(first_summary.metadata_readable_applications, 1);
        assert_eq!(first_summary.applications_with_document_metadata, 1);
        assert_eq!(first_summary.applications_with_documentation_sources, 1);
        assert!(metadata.iter().any(|metadata| {
            metadata.source_type == "info_plist"
                && metadata.metadata_key == "CFBundleIdentifier"
                && metadata.metadata_value == "com.example.unknown-fixture"
        }));
        assert!(documentation_sources.iter().any(|source| {
            source.source_type == "macos_help_book"
                && source.title.as_deref() == Some("Unknown Fixture Help")
        }));
        assert_eq!(
            repository.count_application_metadata()?,
            metadata.len() as i64
        );
        assert_eq!(
            repository.count_documentation_sources()?,
            documentation_sources.len() as i64
        );

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn backfill_collects_metadata_only_for_applications_missing_it() -> DatabaseResult<()> {
        let root = unique_test_directory("backfill-missing-metadata");
        let app_path = root.join("BackfillFixture.app");
        let repository = Repository::open_in_memory()?;

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.example.backfill-fixture</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>Needs the microphone to record audio.</string>
</dict>
</plist>
"#,
        );
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-backfill-fixture".to_string(),
            application_id: None,
            identifier: None,
            match_method: "unmatched".to_string(),
            name: "Backfill Fixture".to_string(),
            path: app_path.to_string_lossy().to_string(),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-14T12:00:00Z".to_string(),
        })?;

        // Simulates an application that predates the Tier-0 collector: it
        // is `detected_applications`, unchanged across scans, but has never
        // had `application_metadata` collected for it.
        let first_summary = backfill_missing_application_metadata(&repository)?;
        let metadata = repository.list_application_metadata("detected-backfill-fixture")?;
        let second_summary = backfill_missing_application_metadata(&repository)?;

        assert_eq!(first_summary.inspected_applications, 1);
        assert!(metadata
            .iter()
            .any(|item| item.metadata_key == "NSMicrophoneUsageDescription"
                && item.metadata_value == "Needs the microphone to record audio."));
        assert_eq!(
            second_summary.inspected_applications, 0,
            "an application that already has metadata rows must not be re-collected on every startup"
        );

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn non_macos_applications_do_not_enter_macos_metadata_collection() -> DatabaseResult<()> {
        let root = unique_test_directory("non-macos-noop");
        let app_path = root.join("LooksLikeMac.app");
        let repository = Repository::open_in_memory()?;

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.example.should-not-collect</string>
</dict>
</plist>
"#,
        );
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-linux-app".to_string(),
            application_id: None,
            identifier: Some("linux.desktop:looks-like-mac.desktop".to_string()),
            match_method: "unmatched".to_string(),
            name: "Looks Like Mac".to_string(),
            path: app_path.to_string_lossy().to_string(),
            version: None,
            platform: "linux".to_string(),
            detected_at: "2026-08-08T12:00:00Z".to_string(),
        })?;

        let applications = repository.list_persisted_detected_applications()?;
        let summary = collect_detected_application_evidence(&repository, &applications)?;

        assert_eq!(summary.inspected_applications, 1);
        assert_eq!(summary.metadata_records, 0);
        assert_eq!(repository.count_application_metadata()?, 0);
        assert_eq!(repository.count_documentation_sources()?, 0);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn stale_macos_path_does_not_abort_evidence_collection_for_other_apps() -> DatabaseResult<()> {
        let root = unique_test_directory("stale-path-collection");
        let valid_app_path = root.join("Valid.app");
        let stale_app_path = root.join("Deleted.app");
        let repository = Repository::open_in_memory()?;

        write_app_bundle(
            &valid_app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.example.valid</string>
</dict>
</plist>
"#,
        );
        fs::create_dir_all(&stale_app_path).expect("stale fixture should be created");
        fs::remove_dir_all(&stale_app_path).expect("stale fixture should be removed");

        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-valid".to_string(),
            application_id: None,
            identifier: Some("com.example.valid".to_string()),
            match_method: "unmatched".to_string(),
            name: "Valid".to_string(),
            path: valid_app_path.to_string_lossy().to_string(),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-08T12:00:00Z".to_string(),
        })?;
        repository.upsert_detected_application(&DetectedApplicationRecord {
            id: "detected-stale".to_string(),
            application_id: None,
            identifier: Some("com.example.deleted".to_string()),
            match_method: "unmatched".to_string(),
            name: "Deleted".to_string(),
            path: stale_app_path.to_string_lossy().to_string(),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-08T12:00:00Z".to_string(),
        })?;

        let applications = repository.list_persisted_detected_applications()?;
        let summary = collect_detected_application_evidence(&repository, &applications)?;
        let valid_metadata = repository.list_application_metadata("detected-valid")?;
        let stale_metadata = repository.list_application_metadata("detected-stale")?;

        assert_eq!(summary.inspected_applications, 2);
        assert_eq!(summary.metadata_readable_applications, 1);
        assert_eq!(summary.warnings.stale_paths, 1);
        assert!(valid_metadata
            .iter()
            .any(|metadata| metadata.metadata_key == "CFBundleIdentifier"));
        assert!(stale_metadata.is_empty());

        remove_test_directory(&root);

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_evidence_collection_smoke() -> DatabaseResult<()> {
        use crate::database::seed_initial_data;
        use crate::detected_application_sync::sync_discovered_applications;
        use crate::platform::{MacOsPlatformAdapter, PlatformAdapter};

        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        let discovered_applications = MacOsPlatformAdapter
            .discover_applications()
            .expect("macOS application scan should complete");
        let persisted_applications =
            sync_discovered_applications(&repository, discovered_applications)?;
        let summary = collect_detected_application_evidence(&repository, &persisted_applications)?;

        eprintln!(
            "evidence collection inspected {} applications; readable metadata: {}; document metadata: {}; URL schemes: {}; documentation sources: {} across {} applications",
            summary.inspected_applications,
            summary.metadata_readable_applications,
            summary.applications_with_document_metadata,
            summary.applications_with_url_schemes,
            summary.documentation_sources,
            summary.applications_with_documentation_sources
        );
        eprintln!(
            "metadata samples: {}",
            metadata_samples(&repository, &persisted_applications).join(", ")
        );
        eprintln!(
            "system metadata samples: {}",
            metadata_samples_with_path_prefix(&repository, &persisted_applications, "/System/",)
                .join(", ")
        );
        eprintln!(
            "non-system metadata samples: {}",
            metadata_samples_without_path_prefix(&repository, &persisted_applications, "/System/",)
                .join(", ")
        );
        eprintln!(
            "document metadata samples: {}",
            metadata_samples_with_key_fragment(
                &repository,
                &persisted_applications,
                "DocumentTypes",
            )
            .join(", ")
        );
        eprintln!(
            "URL scheme samples: {}",
            metadata_samples_with_key_fragment(
                &repository,
                &persisted_applications,
                "CFBundleURLTypes",
            )
            .join(", ")
        );
        eprintln!(
            "documentation samples: {}",
            documentation_samples(&repository, &persisted_applications).join(", ")
        );

        assert!(!persisted_applications.is_empty());
        assert!(summary.metadata_readable_applications > 0);
        assert_eq!(
            repository.count_application_metadata()? as usize,
            summary.metadata_records
        );
        assert_eq!(
            repository.count_documentation_sources()? as usize,
            summary.documentation_sources
        );

        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn metadata_samples(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
    ) -> Vec<String> {
        applications
            .iter()
            .filter_map(|application| {
                let metadata = repository
                    .list_application_metadata(&application.detected_application.id)
                    .ok()?;
                let item = metadata.first()?;

                Some(format!(
                    "{}: {}={}",
                    application.detected_application.name, item.metadata_key, item.metadata_value
                ))
            })
            .take(5)
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn metadata_samples_with_path_prefix(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
        path_prefix: &str,
    ) -> Vec<String> {
        metadata_samples_matching(repository, applications, |application, _metadata| {
            application
                .detected_application
                .path
                .starts_with(path_prefix)
        })
    }

    #[cfg(target_os = "macos")]
    fn metadata_samples_without_path_prefix(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
        path_prefix: &str,
    ) -> Vec<String> {
        metadata_samples_matching(repository, applications, |application, _metadata| {
            !application
                .detected_application
                .path
                .starts_with(path_prefix)
        })
    }

    #[cfg(target_os = "macos")]
    fn metadata_samples_with_key_fragment(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
        key_fragment: &str,
    ) -> Vec<String> {
        metadata_samples_matching(repository, applications, |_application, metadata| {
            metadata.metadata_key.contains(key_fragment)
        })
    }

    #[cfg(target_os = "macos")]
    fn metadata_samples_matching(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
        predicate: impl Fn(&PersistedDetectedApplicationRecord, &ApplicationMetadataRecord) -> bool,
    ) -> Vec<String> {
        applications
            .iter()
            .filter_map(|application| {
                let metadata = repository
                    .list_application_metadata(&application.detected_application.id)
                    .ok()?;
                let item = metadata
                    .iter()
                    .find(|metadata| predicate(application, metadata))?;

                Some(format!(
                    "{}: {}={}",
                    application.detected_application.name, item.metadata_key, item.metadata_value
                ))
            })
            .take(5)
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn documentation_samples(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
    ) -> Vec<String> {
        applications
            .iter()
            .filter_map(|application| {
                let sources = repository
                    .list_documentation_sources(&application.detected_application.id)
                    .ok()?;
                let source = sources.first()?;

                Some(format!(
                    "{}: {} -> {}",
                    application.detected_application.name,
                    source.source_type,
                    source.source_reference
                ))
            })
            .take(5)
            .collect()
    }

    fn write_app_bundle(app_path: &Path, info_plist: &str) {
        let contents_path = app_path.join("Contents");

        fs::create_dir_all(&contents_path).expect("fixture app Contents should be created");
        fs::write(contents_path.join("Info.plist"), info_plist)
            .expect("fixture Info.plist should be written");
    }

    fn unique_test_directory(label: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after UNIX epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "local-tool-recommender-{label}-{}-{timestamp}",
            std::process::id()
        ));

        fs::create_dir_all(&path).expect("fixture root should be created");

        path
    }

    fn remove_test_directory(path: &Path) {
        fs::remove_dir_all(path).expect("fixture root should be removed");
    }
}
