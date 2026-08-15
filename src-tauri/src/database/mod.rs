// File overview: Initializes SQLite repositories, seeds data, and exposes database helpers.

use std::fs;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager, Runtime};

#[cfg(debug_assertions)]
use self::models::{
    ApplicationMetadataRecord, CapabilityEvidenceRecord, DetectedApplicationRecord,
    DocumentationSourceRecord,
};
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
#[cfg(debug_assertions)]
const DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID: &str = "dev-smoke-detected-application";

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
        identifier: None,
        name: "Development Smoke Application".to_string(),
        platform: "development".to_string(),
        is_system: false,
        is_free: true,
        is_local: true,
    };

    repository.upsert_capability(&capability)?;
    repository.upsert_application(&application)?;
    repository.upsert_detected_application(&DetectedApplicationRecord {
        id: DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID.to_string(),
        application_id: Some(DEVELOPMENT_SMOKE_APPLICATION_ID.to_string()),
        identifier: Some("dev.smoke.application".to_string()),
        match_method: "identifier".to_string(),
        name: "Development Smoke Application".to_string(),
        path: "/Applications/Development Smoke Application.app".to_string(),
        version: Some("1.0".to_string()),
        platform: "development".to_string(),
        detected_at: development_smoke_timestamp(),
    })?;
    repository.upsert_application_metadata(&ApplicationMetadataRecord {
        id: "dev-smoke-metadata-bundle-id".to_string(),
        detected_application_id: DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID.to_string(),
        source_type: "development".to_string(),
        metadata_key: "bundle_identifier".to_string(),
        metadata_value: "dev.smoke.application".to_string(),
        collected_at: development_smoke_timestamp(),
    })?;
    repository.upsert_documentation_source(&DocumentationSourceRecord {
        id: "dev-smoke-documentation-source".to_string(),
        detected_application_id: DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID.to_string(),
        source_type: "development".to_string(),
        source_reference: "development-smoke-documentation".to_string(),
        title: Some("Development smoke documentation".to_string()),
        collected_at: development_smoke_timestamp(),
    })?;
    repository.upsert_capability_evidence(&CapabilityEvidenceRecord {
        id: "dev-smoke-capability-evidence".to_string(),
        detected_application_id: DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID.to_string(),
        capability_id: DEVELOPMENT_SMOKE_CAPABILITY_ID.to_string(),
        source_type: "development".to_string(),
        source_reference: "dev-smoke-metadata-bundle-id".to_string(),
        evidence_text: "Development smoke evidence verifies evidence round trips.".to_string(),
        confidence: 0.50,
        inference_method: "development_smoke".to_string(),
        collected_at: development_smoke_timestamp(),
    })?;

    let capabilities = repository.list_capabilities()?;
    let applications = repository.list_applications()?;
    let metadata =
        repository.list_application_metadata(DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID)?;
    let documentation_sources =
        repository.list_documentation_sources(DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID)?;
    let capability_evidence =
        repository.list_capability_evidence(DEVELOPMENT_SMOKE_DETECTED_APPLICATION_ID)?;

    if !capabilities
        .iter()
        .any(|record| record.id == capability.id && record.name == capability.name)
    {
        return Err(std::io::Error::other(
            "SQLite smoke check could not read the inserted capability",
        )
        .into());
    }

    if !applications
        .iter()
        .any(|record| record.id == application.id && record.name == application.name)
    {
        return Err(std::io::Error::other(
            "SQLite smoke check could not read the inserted application",
        )
        .into());
    }

    if metadata.len() != 1 || metadata[0].metadata_value != "dev.smoke.application" {
        return Err(std::io::Error::other(
            "SQLite smoke check could not read the inserted metadata",
        )
        .into());
    }

    if documentation_sources.len() != 1
        || documentation_sources[0].source_reference != "development-smoke-documentation"
    {
        return Err(std::io::Error::other(
            "SQLite smoke check could not read the inserted documentation source",
        )
        .into());
    }

    if capability_evidence.len() != 1
        || capability_evidence[0].capability_id != DEVELOPMENT_SMOKE_CAPABILITY_ID
    {
        return Err(std::io::Error::other(
            "SQLite smoke check could not read the inserted capability evidence",
        )
        .into());
    }

    Ok(DatabaseSmokeCheck {
        applications_count: applications.len(),
        capabilities_count: capabilities.len(),
    })
}

#[cfg(debug_assertions)]
fn development_smoke_timestamp() -> String {
    "2026-08-07T00:00:00Z".to_string()
}
