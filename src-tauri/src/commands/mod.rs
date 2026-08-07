use crate::application_matching::{self, DetectedApplicationMatch};
use crate::database;
use crate::database::models::{ApplicationRecord, TestRecommendationRecord};
use crate::database::Repository;
use crate::platform::{self, DiscoveredApplication, OsInfo};
use serde::Serialize;
use tauri::AppHandle;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Application {
    id: String,
    name: String,
    executable: Option<String>,
    installed: bool,
    system_tool: bool,
    free: bool,
    local: bool,
    requires_internet: bool,
    platform: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    id: String,
    application: Application,
    capability: String,
    score: f64,
    explanation: String,
    instruction_steps: Vec<String>,
}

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

fn application_from_record(record: ApplicationRecord) -> Application {
    Application {
        id: record.id,
        name: record.name,
        executable: None,
        installed: false,
        system_tool: record.is_system,
        free: record.is_free,
        local: record.is_local,
        requires_internet: false,
        platform: record.platform,
    }
}

fn recommendation_from_record(record: TestRecommendationRecord) -> Recommendation {
    let application = application_from_record(record.application);
    let fallback_instruction = format!("Open {} and use it for this task.", application.name);
    let instruction_steps = record
        .instruction_content
        .map(|content| {
            content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|steps| !steps.is_empty())
        .unwrap_or_else(|| vec![fallback_instruction]);

    Recommendation {
        id: format!("{}-{}", application.id, record.capability_id),
        explanation: format!(
            "{} is mapped to {} with static seed confidence {:.0}%.",
            application.name,
            record.capability_id,
            record.confidence * 100.0
        ),
        application,
        capability: record.capability_id,
        score: record.confidence,
        instruction_steps,
    }
}

fn query_test_recommendations(
    app_handle: AppHandle,
    capability_id: String,
    platform: Option<String>,
) -> Result<Vec<Recommendation>, String> {
    let repository = open_repository(&app_handle)?;
    let records = repository
        .find_test_recommendations(&capability_id, platform.as_deref(), "en", 3)
        .map_err(|error| error.to_string())?;

    Ok(records
        .into_iter()
        .map(recommendation_from_record)
        .collect())
}

#[tauri::command]
pub fn get_os_info() -> Result<OsInfo, String> {
    log_command("get_os_info");

    platform::current_platform_adapter()
        .os_info()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_mock_applications(app_handle: AppHandle) -> Result<Vec<Application>, String> {
    log_command("get_mock_applications");

    let repository = open_repository(&app_handle)?;
    let applications = repository
        .list_applications()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(application_from_record)
        .collect();

    Ok(applications)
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
pub fn get_mock_recommendations(app_handle: AppHandle) -> Result<Vec<Recommendation>, String> {
    log_command("get_mock_recommendations");

    let platform_id = platform::current_platform_adapter()
        .os_info()
        .map_err(|error| error.to_string())?
        .platform;

    query_test_recommendations(app_handle, "video.compress".to_string(), Some(platform_id))
}

#[tauri::command(rename_all = "camelCase")]
pub fn get_test_recommendations(
    app_handle: AppHandle,
    capability_id: String,
    platform: Option<String>,
) -> Result<Vec<Recommendation>, String> {
    log_command("get_test_recommendations");

    query_test_recommendations(app_handle, capability_id, platform)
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
