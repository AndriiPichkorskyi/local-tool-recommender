use crate::application_capability_resolution;
use crate::application_evidence_collection;
use crate::application_matching::{self, DetectedApplicationMatch};
use crate::database;
use crate::database::models::PersistedDetectedApplicationRecord;
use crate::database::Repository;
use crate::detected_application_sync;
use crate::platform::{self, DiscoveredApplication, OsInfo};
use crate::scan_diagnostics::{self, ScanDiagnostics};
use tauri::AppHandle;

#[cfg(debug_assertions)]
fn log_command(command_name: &str) {
    eprintln!("[ipc] {command_name} command invoked");
}

#[cfg(not(debug_assertions))]
fn log_command(_command_name: &str) {}

fn open_repository(app_handle: &AppHandle) -> Result<Repository, String> {
    let database_path = database::database_path(app_handle).map_err(|error| error.to_string())?;

    database::initialize_database(&database_path).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_os_info() -> Result<OsInfo, String> {
    log_command("get_os_info");

    platform::current_platform_adapter()
        .os_info()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn scan_installed_applications() -> Result<Vec<DiscoveredApplication>, String> {
    log_command("scan_installed_applications");

    let applications = platform::current_platform_adapter()
        .discover_applications()
        .map_err(|error| error.to_string())?;

    #[cfg(debug_assertions)]
    eprintln!(
        "[ipc] scan_installed_applications returned {} applications",
        applications.len()
    );

    Ok(applications)
}

#[tauri::command]
pub fn match_installed_applications(
    app_handle: AppHandle,
) -> Result<Vec<DetectedApplicationMatch>, String> {
    log_command("match_installed_applications");

    let repository = open_repository(&app_handle)?;
    let catalog_applications = repository
        .list_applications()
        .map_err(|error| error.to_string())?;
    let discovered_applications = platform::current_platform_adapter()
        .discover_applications()
        .map_err(|error| error.to_string())?;
    let matches = application_matching::match_discovered_applications(
        discovered_applications,
        &catalog_applications,
    );

    #[cfg(debug_assertions)]
    {
        let matched_count = matches
            .iter()
            .filter(|application_match| application_match.catalog_application.is_some())
            .count();

        eprintln!(
            "[ipc] match_installed_applications matched {} of {} applications",
            matched_count,
            matches.len()
        );
    }

    Ok(matches)
}

#[tauri::command]
pub fn sync_detected_applications(
    app_handle: AppHandle,
) -> Result<Vec<PersistedDetectedApplicationRecord>, String> {
    log_command("sync_detected_applications");

    let repository = open_repository(&app_handle)?;
    let discovered_applications = platform::current_platform_adapter()
        .discover_applications()
        .map_err(|error| error.to_string())?;
    let persisted_applications = detected_application_sync::sync_discovered_applications(
        &repository,
        discovered_applications,
    )
    .map_err(|error| error.to_string())?;
    let evidence_summary = application_evidence_collection::collect_detected_application_evidence(
        &repository,
        &persisted_applications,
    )
    .map_err(|error| error.to_string())?;
    let capability_resolution_summary =
        application_capability_resolution::resolve_detected_application_capabilities(
            &repository,
            &persisted_applications,
        )
        .map_err(|error| error.to_string())?;

    #[cfg(not(debug_assertions))]
    drop(capability_resolution_summary);
    #[cfg(not(debug_assertions))]
    drop(evidence_summary);

    #[cfg(debug_assertions)]
    {
        let matched_count = persisted_applications
            .iter()
            .filter(|application| application.catalog_application.is_some())
            .count();

        eprintln!(
            "[ipc] sync_detected_applications persisted {} applications ({} matched)",
            persisted_applications.len(),
            matched_count
        );
        eprintln!(
            "[ipc] collected application evidence for {} applications ({} with readable metadata, {} metadata records, {} documentation sources)",
            evidence_summary.inspected_applications,
            evidence_summary.metadata_readable_applications,
            evidence_summary.metadata_records,
            evidence_summary.documentation_sources
        );
        eprintln!(
            "[ipc] resolved capability evidence for {} applications ({} records: curated={}, metadata_rule={}, documentation_rule={})",
            capability_resolution_summary.detected_applications_considered,
            capability_resolution_summary.evidence_records,
            capability_resolution_summary.curated_records,
            capability_resolution_summary.metadata_rule_records,
            capability_resolution_summary.documentation_rule_records
        );
    }

    Ok(persisted_applications)
}

#[tauri::command]
pub fn get_detected_applications(
    app_handle: AppHandle,
) -> Result<Vec<PersistedDetectedApplicationRecord>, String> {
    log_command("get_detected_applications");

    let repository = open_repository(&app_handle)?;

    repository
        .list_persisted_detected_applications()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_scan_diagnostics(app_handle: AppHandle) -> Result<ScanDiagnostics, String> {
    log_command("get_scan_diagnostics");

    let repository = open_repository(&app_handle)?;

    scan_diagnostics::load_scan_diagnostics(&repository).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn scan_installed_applications_command_returns_real_macos_results() {
        let applications = scan_installed_applications()
            .expect("scan_installed_applications command should complete");

        eprintln!(
            "scan_installed_applications command returned {} applications",
            applications.len()
        );

        assert!(!applications.is_empty());
        assert!(applications
            .iter()
            .all(|application| application.platform == "macos"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn match_installed_applications_backend_path_matches_seed_catalog() {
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
            "match_installed_applications backend path matched {} of {} applications",
            matched_count,
            matches.len()
        );

        assert!(!matches.is_empty());
        assert!(matched_count > 0);
    }
}
