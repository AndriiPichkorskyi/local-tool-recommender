use std::fs;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, Runtime};

use self::models::{ApplicationRecord, CapabilityRecord};

pub mod models;
mod repository;
mod schema;
mod seed;

pub use repository::Repository;
pub(crate) use seed::seed_initial_data;

pub type DatabaseResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const DATABASE_FILE_NAME: &str = "local-tool-recommender.sqlite3";
#[cfg(debug_assertions)]
const DEVELOPMENT_SMOKE_CAPABILITY_ID: &str = "dev.smoke.capability";
#[cfg(debug_assertions)]
const DEVELOPMENT_SMOKE_APPLICATION_ID: &str = "dev-smoke-application";

pub fn database_path<R: Runtime>(app_handle: &AppHandle<R>) -> tauri::Result<PathBuf> {
    let mut path = app_handle.path().app_data_dir()?;
    path.push(DATABASE_FILE_NAME);

    Ok(path)
}

pub fn initialize_database(database_path: &Path) -> DatabaseResult<Repository> {
    if let Some(parent) = database_path.parent() {
        fs::create_dir_all(parent)?;
    }

    Repository::open(database_path)
}

#[cfg(debug_assertions)]
pub struct DatabaseSmokeCheck {
    pub applications_count: usize,
    pub capabilities_count: usize,
}

#[cfg(debug_assertions)]
pub fn cleanup_development_smoke_records(repository: &Repository) -> DatabaseResult<()> {
    repository.delete_capability_by_id(DEVELOPMENT_SMOKE_CAPABILITY_ID)?;
    repository.delete_application_by_id(DEVELOPMENT_SMOKE_APPLICATION_ID)?;

    Ok(())
}

#[cfg(debug_assertions)]
pub fn run_development_smoke_check() -> DatabaseResult<DatabaseSmokeCheck> {
    let repository = Repository::open_in_memory()?;

    let capability = CapabilityRecord {
        id: DEVELOPMENT_SMOKE_CAPABILITY_ID.to_string(),
        name: "Development smoke capability".to_string(),
        description: "Verifies SQLite capability upsert and read operations.".to_string(),
    };

    let application = ApplicationRecord {
        id: DEVELOPMENT_SMOKE_APPLICATION_ID.to_string(),
        name: "Development Smoke Application".to_string(),
        platform: std::env::consts::OS.to_string(),
        is_system: false,
        is_free: true,
        is_local: true,
    };

    repository.upsert_capability(&capability)?;
    repository.upsert_application(&application)?;

    let capabilities = repository.list_capabilities()?;
    let applications = repository.list_applications()?;

    if !capabilities
        .iter()
        .any(|record| record.id == capability.id && record.name == capability.name)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "SQLite smoke check could not read the inserted capability",
        )
        .into());
    }

    if !applications
        .iter()
        .any(|record| record.id == application.id && record.name == application.name)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "SQLite smoke check could not read the inserted application",
        )
        .into());
    }

    Ok(DatabaseSmokeCheck {
        applications_count: applications.len(),
        capabilities_count: capabilities.len(),
    })
}
