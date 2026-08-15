// File overview: Reconciles scanned application inventory with persisted detected-application state.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::application_matching::{self, ApplicationMatchMethod, DetectedApplicationMatch};
use crate::database::models::{DetectedApplicationRecord, PersistedDetectedApplicationRecord};
use crate::database::{DatabaseResult, Repository};
use crate::platform::DiscoveredApplication;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ApplicationReconciliationSummary {
    pub unchanged_count: usize,
    pub new_count: usize,
    pub updated_count: usize,
    pub removed_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApplicationUpdate {
    pub previous: PersistedDetectedApplicationRecord,
    pub current: PersistedDetectedApplicationRecord,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApplicationReconciliationPlan {
    pub unchanged: Vec<PersistedDetectedApplicationRecord>,
    pub new: Vec<PersistedDetectedApplicationRecord>,
    pub updated: Vec<ApplicationUpdate>,
    pub removed: Vec<PersistedDetectedApplicationRecord>,
}

impl ApplicationReconciliationPlan {
    pub fn summary(&self) -> ApplicationReconciliationSummary {
        ApplicationReconciliationSummary {
            unchanged_count: self.unchanged.len(),
            new_count: self.new.len(),
            updated_count: self.updated.len(),
            removed_count: self.removed.len(),
        }
    }

    #[cfg(test)]
    pub fn current_detected_application_ids(&self) -> Vec<String> {
        self.unchanged
            .iter()
            .map(|application| application.detected_application.id.clone())
            .chain(
                self.new
                    .iter()
                    .map(|application| application.detected_application.id.clone()),
            )
            .chain(
                self.updated
                    .iter()
                    .map(|update| update.current.detected_application.id.clone()),
            )
            .collect()
    }

    pub fn changed_current_applications(&self) -> Vec<PersistedDetectedApplicationRecord> {
        self.new
            .iter()
            .cloned()
            .chain(self.updated.iter().map(|update| update.current.clone()))
            .collect()
    }
}

#[cfg(test)]
pub fn sync_discovered_applications(
    repository: &Repository,
    discovered_applications: Vec<DiscoveredApplication>,
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    let platform = discovered_applications
        .first()
        .map(|application| application.platform.clone())
        .unwrap_or_else(|| "unknown".to_string());

    sync_discovered_applications_for_platform(repository, &platform, discovered_applications)
}

#[cfg(test)]
pub fn sync_discovered_applications_for_platform(
    repository: &Repository,
    platform: &str,
    discovered_applications: Vec<DiscoveredApplication>,
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    let plan = reconcile_discovered_applications_for_platform(
        repository,
        platform,
        discovered_applications,
    )?;

    apply_reconciliation_plan(repository, platform, &plan)
}

#[cfg(test)]
pub fn sync_detected_application_matches(
    repository: &Repository,
    application_matches: &[DetectedApplicationMatch],
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    let platform = application_matches
        .first()
        .map(|application_match| application_match.discovered_application.platform.as_str())
        .unwrap_or("unknown");

    sync_detected_application_matches_for_platform(repository, platform, application_matches)
}

#[cfg(test)]
pub fn sync_detected_application_matches_for_platform(
    repository: &Repository,
    platform: &str,
    application_matches: &[DetectedApplicationMatch],
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    let current_applications =
        persisted_detected_applications_from_matches(repository, application_matches)?;
    let persisted_applications =
        repository.list_persisted_detected_applications_for_platform(platform)?;
    let plan = reconcile_application_inventory(persisted_applications, current_applications);

    apply_reconciliation_plan(repository, platform, &plan)?;

    Ok(repository.list_persisted_detected_applications_for_platform(platform)?)
}

pub fn reconcile_discovered_applications_for_platform(
    repository: &Repository,
    platform: &str,
    discovered_applications: Vec<DiscoveredApplication>,
) -> DatabaseResult<ApplicationReconciliationPlan> {
    let catalog_applications = repository.list_applications()?;
    let application_matches = application_matching::match_discovered_applications(
        discovered_applications,
        &catalog_applications,
    );
    let current_applications =
        persisted_detected_applications_from_matches(repository, &application_matches)?;
    let persisted_applications =
        repository.list_persisted_detected_applications_for_platform(platform)?;

    Ok(reconcile_application_inventory(
        persisted_applications,
        current_applications,
    ))
}

#[cfg(test)]
pub fn apply_reconciliation_plan(
    repository: &Repository,
    platform: &str,
    plan: &ApplicationReconciliationPlan,
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    for application in plan
        .new
        .iter()
        .chain(plan.updated.iter().map(|update| &update.current))
    {
        repository.upsert_detected_application(&application.detected_application)?;
    }

    repository
        .delete_detected_applications_except(platform, &plan.current_detected_application_ids())?;

    Ok(repository.list_persisted_detected_applications_for_platform(platform)?)
}

pub fn reconcile_application_inventory(
    persisted_applications: Vec<PersistedDetectedApplicationRecord>,
    current_applications: Vec<PersistedDetectedApplicationRecord>,
) -> ApplicationReconciliationPlan {
    let mut persisted_by_id = persisted_applications
        .into_iter()
        .map(|application| (application.detected_application.id.clone(), application))
        .collect::<BTreeMap<_, _>>();
    let mut current_by_id = BTreeMap::new();

    for application in current_applications {
        current_by_id
            .entry(application.detected_application.id.clone())
            .or_insert(application);
    }

    let mut plan = ApplicationReconciliationPlan::default();

    for (id, current) in current_by_id {
        if let Some(previous) = persisted_by_id.remove(&id) {
            if detected_application_relevant_state_changed(&previous, &current) {
                plan.updated.push(ApplicationUpdate { previous, current });
            } else {
                plan.unchanged.push(previous);
            }
        } else {
            plan.new.push(current);
        }
    }

    plan.removed = persisted_by_id.into_values().collect();
    sort_reconciliation_plan(&mut plan);

    plan
}

#[cfg(test)]
pub fn detected_application_record_for_discovered_application(
    discovered_application: &DiscoveredApplication,
    detected_at: &str,
) -> DetectedApplicationRecord {
    let application_match = DetectedApplicationMatch {
        catalog_application: None,
        discovered_application: discovered_application.clone(),
        match_method: ApplicationMatchMethod::Unmatched,
    };

    detected_application_record_from_match(&application_match, detected_at)
}

fn persisted_detected_applications_from_matches(
    repository: &Repository,
    application_matches: &[DetectedApplicationMatch],
) -> DatabaseResult<Vec<PersistedDetectedApplicationRecord>> {
    let detected_at = repository.current_timestamp()?;

    Ok(application_matches
        .iter()
        .map(|application_match| {
            let detected_application =
                detected_application_record_from_match(application_match, &detected_at);
            let catalog_application = detected_application
                .application_id
                .as_ref()
                .and_then(|_| application_match.catalog_application.clone());

            PersistedDetectedApplicationRecord {
                detected_application,
                catalog_application,
            }
        })
        .collect())
}

fn detected_application_record_from_match(
    application_match: &DetectedApplicationMatch,
    detected_at: &str,
) -> DetectedApplicationRecord {
    let discovered_application = &application_match.discovered_application;

    DetectedApplicationRecord {
        id: detected_application_id(discovered_application),
        application_id: catalog_application_id_for_match(application_match),
        identifier: discovered_application.identifier.clone(),
        match_method: application_match
            .match_method
            .as_storage_value()
            .to_string(),
        name: discovered_application.name.clone(),
        path: discovered_application.path.to_string_lossy().to_string(),
        version: discovered_application.version.clone(),
        platform: discovered_application.platform.clone(),
        detected_at: detected_at.to_string(),
    }
}

fn detected_application_relevant_state_changed(
    previous: &PersistedDetectedApplicationRecord,
    current: &PersistedDetectedApplicationRecord,
) -> bool {
    previous.detected_application.application_id != current.detected_application.application_id
        || normalized_optional_identifier(previous.detected_application.identifier.as_deref())
            != normalized_optional_identifier(current.detected_application.identifier.as_deref())
        || previous.detected_application.match_method != current.detected_application.match_method
        || previous.detected_application.name != current.detected_application.name
        || previous.detected_application.path != current.detected_application.path
        || previous.detected_application.version != current.detected_application.version
        || previous.detected_application.platform != current.detected_application.platform
}

fn normalized_optional_identifier(identifier: Option<&str>) -> Option<String> {
    identifier
        .map(str::trim)
        .filter(|identifier| !identifier.is_empty())
        .map(str::to_ascii_lowercase)
}

fn sort_reconciliation_plan(plan: &mut ApplicationReconciliationPlan) {
    plan.unchanged
        .sort_by(|left, right| application_sort_key(left).cmp(&application_sort_key(right)));
    plan.new
        .sort_by(|left, right| application_sort_key(left).cmp(&application_sort_key(right)));
    plan.updated.sort_by(|left, right| {
        application_sort_key(&left.current).cmp(&application_sort_key(&right.current))
    });
    plan.removed
        .sort_by(|left, right| application_sort_key(left).cmp(&application_sort_key(right)));
}

fn application_sort_key(application: &PersistedDetectedApplicationRecord) -> (&str, &str, &str) {
    (
        application.detected_application.name.as_str(),
        application.detected_application.path.as_str(),
        application.detected_application.id.as_str(),
    )
}

fn catalog_application_id_for_match(
    application_match: &DetectedApplicationMatch,
) -> Option<String> {
    if matches!(
        application_match.match_method,
        ApplicationMatchMethod::Identifier | ApplicationMatchMethod::NormalizedName
    ) {
        return application_match
            .catalog_application
            .as_ref()
            .map(|application| application.id.clone());
    }

    None
}

fn detected_application_id(discovered_application: &DiscoveredApplication) -> String {
    let (identity_kind, identity_value) = detected_application_identity(discovered_application);

    format!(
        "detected:{}:{}:{}",
        discovered_application.platform,
        identity_kind,
        hex_encode(identity_value.as_bytes())
    )
}

fn detected_application_identity(
    discovered_application: &DiscoveredApplication,
) -> (&'static str, String) {
    if let Some(identifier) = discovered_application
        .identifier
        .as_deref()
        .map(str::trim)
        .filter(|identifier| !identifier.is_empty())
    {
        return ("identifier", identifier.to_ascii_lowercase());
    }

    ("path", stable_path_string(&discovered_application.path))
}

fn stable_path_string(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| PathBuf::from(path))
        .to_string_lossy()
        .to_string()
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
    use std::path::PathBuf;

    use crate::application_matching::ApplicationMatchMethod;
    use crate::database::models::ApplicationRecord;
    use crate::platform::{DiscoveredApplication, LaunchTarget};

    use super::*;

    #[test]
    fn first_sync_creates_detected_application() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview", "macos"))?;

        let persisted = sync_discovered_applications(
            &repository,
            vec![discovered_application(
                "Preview",
                Some("com.apple.Preview"),
                "/Applications/Preview.app",
            )],
        )?;

        assert_eq!(persisted.len(), 1);
        assert_eq!(repository.count_detected_applications()?, 1);
        assert_eq!(persisted[0].detected_application.name, "Preview");

        Ok(())
    }

    #[test]
    fn repeated_sync_updates_without_creating_duplicate() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let first_discovery = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        );
        let mut second_discovery = first_discovery.clone();
        second_discovery.version = Some("2.0".to_string());

        sync_discovered_applications(&repository, vec![first_discovery])?;
        let persisted = sync_discovered_applications(&repository, vec![second_discovery])?;

        assert_eq!(repository.count_detected_applications()?, 1);
        assert_eq!(persisted.len(), 1);
        assert_eq!(
            persisted[0].detected_application.version.as_deref(),
            Some("2.0")
        );

        Ok(())
    }

    #[test]
    fn unique_catalog_match_persists_catalog_reference() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview", "macos"))?;

        let persisted = sync_discovered_applications(
            &repository,
            vec![discovered_application(
                "Preview",
                None,
                "/Applications/Preview.app",
            )],
        )?;

        assert_eq!(
            persisted[0].detected_application.application_id.as_deref(),
            Some("macos-preview")
        );
        assert_eq!(
            persisted[0]
                .catalog_application
                .as_ref()
                .map(|application| application.id.as_str()),
            Some("macos-preview")
        );
        assert_eq!(
            persisted[0].detected_application.match_method,
            "normalizedName"
        );

        Ok(())
    }

    #[test]
    fn identifier_match_persists_catalog_reference() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let catalog_application =
            catalog_application("catalog-by-identifier", "Other Name", "macos");
        repository.upsert_application(&catalog_application)?;
        let application_match = DetectedApplicationMatch {
            catalog_application: Some(catalog_application),
            discovered_application: discovered_application(
                "Preview",
                Some("com.example.preview"),
                "/Applications/Preview.app",
            ),
            match_method: ApplicationMatchMethod::Identifier,
        };

        let persisted = sync_detected_application_matches(&repository, &[application_match])?;

        assert_eq!(
            persisted[0].detected_application.application_id.as_deref(),
            Some("catalog-by-identifier")
        );
        assert_eq!(persisted[0].detected_application.match_method, "identifier");

        Ok(())
    }

    #[test]
    fn unmatched_application_persists_without_catalog_reference() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        let persisted = sync_discovered_applications(
            &repository,
            vec![discovered_application(
                "Unknown Tool",
                None,
                "/Applications/Unknown Tool.app",
            )],
        )?;

        assert!(persisted[0].detected_application.application_id.is_none());
        assert!(persisted[0].catalog_application.is_none());
        assert_eq!(persisted[0].detected_application.match_method, "unmatched");

        Ok(())
    }

    #[test]
    fn ambiguous_match_does_not_persist_random_catalog_reference() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_application(&catalog_application("aaa-preview", "Preview", "macos"))?;
        repository.upsert_application(&catalog_application("zzz-preview", "Preview", "macos"))?;

        let persisted = sync_discovered_applications(
            &repository,
            vec![discovered_application(
                "Preview",
                None,
                "/Applications/Preview.app",
            )],
        )?;

        assert!(persisted[0].detected_application.application_id.is_none());
        assert!(persisted[0].catalog_application.is_none());
        assert_eq!(persisted[0].detected_application.match_method, "ambiguous");

        Ok(())
    }

    #[test]
    fn persisted_detected_applications_are_read_through_repository() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview", "macos"))?;

        sync_discovered_applications(
            &repository,
            vec![discovered_application(
                "Preview",
                None,
                "/Applications/Preview.app",
            )],
        )?;

        let persisted = repository.list_persisted_detected_applications()?;

        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].detected_application.name, "Preview");
        assert_eq!(
            persisted[0]
                .catalog_application
                .as_ref()
                .map(|application| application.name.as_str()),
            Some("Preview")
        );

        Ok(())
    }

    #[test]
    fn backend_orchestration_returns_persisted_state() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview", "macos"))?;

        let returned_state = sync_discovered_applications(
            &repository,
            vec![
                discovered_application("Preview", None, "/Applications/Preview.app"),
                discovered_application("Unknown", None, "/Applications/Unknown.app"),
            ],
        )?;
        let persisted_state = repository.list_persisted_detected_applications()?;

        assert_eq!(returned_state, persisted_state);
        assert_eq!(returned_state.len(), 2);
        assert!(returned_state.iter().any(|application| {
            application.detected_application.match_method == "normalizedName"
        }));
        assert!(returned_state
            .iter()
            .any(|application| application.detected_application.match_method == "unmatched"));

        Ok(())
    }

    #[test]
    fn successful_sync_prunes_applications_missing_from_latest_snapshot() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        sync_discovered_applications_for_platform(
            &repository,
            "macos",
            vec![
                discovered_application("Preview", None, "/Applications/Preview.app"),
                discovered_application("Old Tool", None, "/Applications/Old Tool.app"),
            ],
        )?;
        let persisted = sync_discovered_applications_for_platform(
            &repository,
            "macos",
            vec![discovered_application(
                "Preview",
                None,
                "/Applications/Preview.app",
            )],
        )?;

        assert_eq!(persisted.len(), 1);
        assert_eq!(repository.count_detected_applications()?, 1);
        assert_eq!(persisted[0].detected_application.name, "Preview");

        Ok(())
    }

    #[test]
    fn empty_successful_sync_clears_only_the_current_platform_snapshot() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;

        sync_discovered_applications_for_platform(
            &repository,
            "macos",
            vec![discovered_application(
                "Preview",
                None,
                "/Applications/Preview.app",
            )],
        )?;
        let mut windows_application =
            discovered_application("Paint", None, "C:\\Program Files\\Paint\\Paint.exe");
        windows_application.platform = "windows".to_string();
        sync_discovered_applications_for_platform(
            &repository,
            "windows",
            vec![windows_application],
        )?;

        let persisted = sync_discovered_applications_for_platform(&repository, "macos", vec![])?;
        let windows_applications =
            repository.list_persisted_detected_applications_for_platform("windows")?;

        assert!(persisted.is_empty());
        assert_eq!(repository.count_detected_applications()?, 1);
        assert_eq!(windows_applications[0].detected_application.name, "Paint");

        Ok(())
    }

    #[test]
    fn reconciliation_empty_persisted_marks_all_current_new() {
        let current = vec![persisted_detected_application(discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        ))];

        let plan = reconcile_application_inventory(Vec::new(), current);

        assert_eq!(plan.summary().new_count, 1);
        assert_eq!(plan.summary().unchanged_count, 0);
        assert_eq!(plan.summary().updated_count, 0);
        assert_eq!(plan.summary().removed_count, 0);
    }

    #[test]
    fn reconciliation_same_identifier_version_and_path_is_unchanged() {
        let persisted = persisted_detected_application(discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        ));
        let current = persisted.clone();

        let plan = reconcile_application_inventory(vec![persisted.clone()], vec![current]);

        assert_eq!(plan.summary().unchanged_count, 1);
        assert_eq!(
            plan.unchanged[0].detected_application.id,
            persisted.detected_application.id
        );
    }

    #[test]
    fn reconciliation_same_stable_identifier_changed_version_is_updated() {
        let persisted = persisted_detected_application(discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        ));
        let mut current = persisted.clone();
        current.detected_application.version = Some("2.0".to_string());
        current.detected_application.detected_at = "2026-08-08 10:00:00".to_string();

        let plan = reconcile_application_inventory(vec![persisted.clone()], vec![current.clone()]);

        assert_eq!(plan.summary().updated_count, 1);
        assert_eq!(
            plan.updated[0].previous.detected_application.id,
            persisted.detected_application.id
        );
        assert_eq!(
            plan.updated[0].current.detected_application.id,
            persisted.detected_application.id
        );
        assert_eq!(
            plan.updated[0]
                .current
                .detected_application
                .version
                .as_deref(),
            Some("2.0")
        );
    }

    #[test]
    fn reconciliation_same_stable_identifier_changed_path_is_updated() {
        let persisted = persisted_detected_application(discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        ));
        let current = persisted_detected_application(discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Volumes/External/Preview.app",
        ));

        let plan = reconcile_application_inventory(vec![persisted.clone()], vec![current.clone()]);

        assert_eq!(plan.summary().updated_count, 1);
        assert_eq!(
            plan.updated[0].previous.detected_application.id,
            persisted.detected_application.id
        );
        assert_eq!(
            plan.updated[0].current.detected_application.id,
            persisted.detected_application.id
        );
        assert_eq!(
            plan.updated[0].current.detected_application.path,
            "/Volumes/External/Preview.app"
        );
    }

    #[test]
    fn reconciliation_absent_persisted_application_is_removed() {
        let persisted = persisted_detected_application(discovered_application(
            "Old Tool",
            Some("com.example.old-tool"),
            "/Applications/Old Tool.app",
        ));

        let plan = reconcile_application_inventory(vec![persisted.clone()], Vec::new());

        assert_eq!(plan.summary().removed_count, 1);
        assert_eq!(
            plan.removed[0].detected_application.id,
            persisted.detected_application.id
        );
    }

    #[test]
    fn reconciliation_missing_identifier_uses_path_without_fuzzy_name_merge() {
        let persisted = persisted_detected_application(discovered_application(
            "Document Tool",
            None,
            "/Applications/Document Tool.app",
        ));
        let current_same_path = persisted_detected_application(discovered_application(
            "Renamed Document Tool",
            None,
            "/Applications/Document Tool.app",
        ));
        let current_different_path = persisted_detected_application(discovered_application(
            "Document Tool",
            None,
            "/Applications/Document Tool Copy.app",
        ));

        let same_path_plan =
            reconcile_application_inventory(vec![persisted.clone()], vec![current_same_path]);
        let different_path_plan =
            reconcile_application_inventory(vec![persisted], vec![current_different_path]);

        assert_eq!(same_path_plan.summary().updated_count, 1);
        assert_eq!(different_path_plan.summary().new_count, 1);
        assert_eq!(different_path_plan.summary().removed_count, 1);
    }

    #[test]
    fn identity_prefers_identifier_over_path() {
        let first = discovered_application(
            "Preview",
            Some("com.apple.Preview"),
            "/Applications/Preview.app",
        );
        let second = discovered_application(
            "Preview Copy",
            Some("com.apple.preview"),
            "/Different/Preview.app",
        );

        assert_eq!(
            detected_application_id(&first),
            detected_application_id(&second)
        );
    }

    #[test]
    fn identity_falls_back_to_path_without_using_display_name() {
        let first = discovered_application("First Name", None, "/Applications/Stable.app");
        let second = discovered_application("Second Name", None, "/Applications/Stable.app");

        assert_eq!(
            detected_application_id(&first),
            detected_application_id(&second)
        );
    }

    fn persisted_detected_application(
        discovered_application: DiscoveredApplication,
    ) -> PersistedDetectedApplicationRecord {
        PersistedDetectedApplicationRecord {
            detected_application: detected_application_record_for_discovered_application(
                &discovered_application,
                "2026-08-08 09:00:00",
            ),
            catalog_application: None,
        }
    }

    fn catalog_application(id: &str, name: &str, platform: &str) -> ApplicationRecord {
        ApplicationRecord {
            id: id.to_string(),
            identifier: None,
            name: name.to_string(),
            platform: platform.to_string(),
            is_system: true,
            is_free: true,
            is_local: true,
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
}
