use crate::database;
use crate::database::models::PersistedDetectedApplicationRecord;
use crate::database::Repository;
use crate::device_analysis;
#[cfg(test)]
use crate::platform::DiscoveredApplication;
use crate::platform::{self, OsInfo};
use crate::scan_diagnostics::ScanDiagnostics;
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
) -> Result<Vec<PersistedDetectedApplicationRecord>, String> {
    log_command("get_detected_applications");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    repository
        .list_persisted_detected_applications_for_platform(adapter.platform().as_str())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_scan_diagnostics(app_handle: AppHandle) -> Result<ScanDiagnostics, String> {
    log_command("get_scan_diagnostics");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    device_analysis::load_cached_scan_diagnostics(&repository, adapter.as_ref())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn ensure_device_analysis(app_handle: AppHandle) -> Result<ScanDiagnostics, String> {
    log_command("ensure_device_analysis");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    device_analysis::ensure_device_analysis(&repository, adapter.as_ref())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn force_device_analysis_rescan(app_handle: AppHandle) -> Result<ScanDiagnostics, String> {
    log_command("force_device_analysis_rescan");

    let repository = open_repository(&app_handle)?;
    let adapter = platform::current_platform_adapter();

    device_analysis::force_refresh_device_analysis(&repository, adapter.as_ref())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use crate::application_matching;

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
}
