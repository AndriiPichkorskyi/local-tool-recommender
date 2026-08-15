// File overview: Finds real local applications that have persisted evidence for a requested capability.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use serde::Serialize;

use crate::database::models::{
    ApplicationRecord, CandidateEvidenceJoinRecord, CapabilityEvidenceRecord,
    DetectedApplicationRecord,
};
use crate::database::Repository;

pub const LAUNCH_TARGET_NOT_PERSISTED_REASON: &str = "launch_target_not_persisted";

pub type CandidateResolutionResult<T> = Result<T, CandidateResolutionError>;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationCandidate {
    pub detected_application: CandidateDetectedApplication,
    pub catalog_application: Option<CandidateCatalogApplication>,
    pub capability_id: String,
    pub evidence: Vec<CandidateEvidence>,
    pub strongest_evidence: CandidateEvidence,
    pub system_tool: bool,
    pub launch_availability: CandidateLaunchAvailability,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateDetectedApplication {
    pub id: String,
    pub application_id: Option<String>,
    pub identifier: Option<String>,
    pub match_method: String,
    pub name: String,
    pub path: String,
    pub version: Option<String>,
    pub platform: String,
    pub detected_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateCatalogApplication {
    pub id: String,
    pub identifier: Option<String>,
    pub name: String,
    pub platform: String,
    pub is_system: bool,
    pub is_free: bool,
    pub is_local: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateEvidence {
    pub id: String,
    pub detected_application_id: String,
    pub capability_id: String,
    pub source_type: String,
    pub source_reference: String,
    pub evidence_text: String,
    pub confidence: f64,
    pub inference_method: String,
    pub collected_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateLaunchAvailability {
    pub status: CandidateLaunchAvailabilityStatus,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CandidateLaunchAvailabilityStatus {
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateResolutionError {
    UnknownCapability { capability_id: String },
    Repository { message: String },
}

impl fmt::Display for CandidateResolutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCapability { capability_id } => {
                write!(formatter, "unknown capability '{capability_id}'")
            }
            Self::Repository { message } => formatter.write_str(message),
        }
    }
}

impl Error for CandidateResolutionError {}

impl From<rusqlite::Error> for CandidateResolutionError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

pub(crate) fn resolve_candidates(
    repository: &Repository,
    platform: &str,
    capability_id: &str,
) -> CandidateResolutionResult<Vec<RecommendationCandidate>> {
    if !repository.capability_exists(capability_id)? {
        return Err(CandidateResolutionError::UnknownCapability {
            capability_id: capability_id.to_string(),
        });
    }

    let rows = repository.list_candidate_evidence_for_capability(capability_id, platform)?;
    let mut candidates_by_application = BTreeMap::<String, CandidateAccumulator>::new();

    for row in rows {
        let detected_application_id = row.detected_application.id.clone();
        let entry = candidates_by_application
            .entry(detected_application_id)
            .or_insert_with(|| CandidateAccumulator::from_row(&row));

        entry.evidence.push(CandidateEvidence::from(row.evidence));
    }

    Ok(candidates_by_application
        .into_values()
        .map(|accumulator| accumulator.into_candidate(capability_id))
        .collect())
}

#[derive(Debug)]
struct CandidateAccumulator {
    detected_application: CandidateDetectedApplication,
    catalog_application: Option<CandidateCatalogApplication>,
    evidence: Vec<CandidateEvidence>,
}

impl CandidateAccumulator {
    fn from_row(row: &CandidateEvidenceJoinRecord) -> Self {
        Self {
            detected_application: CandidateDetectedApplication::from(
                row.detected_application.clone(),
            ),
            catalog_application: row
                .catalog_application
                .clone()
                .map(CandidateCatalogApplication::from),
            evidence: Vec::new(),
        }
    }

    fn into_candidate(mut self, capability_id: &str) -> RecommendationCandidate {
        self.evidence.sort_by(compare_evidence);
        let strongest_evidence = self
            .evidence
            .first()
            .expect("candidate rows always include at least one evidence record")
            .clone();
        let system_tool = self
            .catalog_application
            .as_ref()
            .is_some_and(|application| application.is_system);

        RecommendationCandidate {
            detected_application: self.detected_application,
            catalog_application: self.catalog_application,
            capability_id: capability_id.to_string(),
            evidence: self.evidence,
            strongest_evidence,
            system_tool,
            launch_availability: CandidateLaunchAvailability {
                status: CandidateLaunchAvailabilityStatus::Unknown,
                reason: LAUNCH_TARGET_NOT_PERSISTED_REASON.to_string(),
            },
        }
    }
}

impl From<DetectedApplicationRecord> for CandidateDetectedApplication {
    fn from(record: DetectedApplicationRecord) -> Self {
        Self {
            id: record.id,
            application_id: record.application_id,
            identifier: record.identifier,
            match_method: record.match_method,
            name: record.name,
            path: record.path,
            version: record.version,
            platform: record.platform,
            detected_at: record.detected_at,
        }
    }
}

impl From<ApplicationRecord> for CandidateCatalogApplication {
    fn from(record: ApplicationRecord) -> Self {
        Self {
            id: record.id,
            identifier: record.identifier,
            name: record.name,
            platform: record.platform,
            is_system: record.is_system,
            is_free: record.is_free,
            is_local: record.is_local,
        }
    }
}

impl From<CapabilityEvidenceRecord> for CandidateEvidence {
    fn from(record: CapabilityEvidenceRecord) -> Self {
        Self {
            id: record.id,
            detected_application_id: record.detected_application_id,
            capability_id: record.capability_id,
            source_type: record.source_type,
            source_reference: record.source_reference,
            evidence_text: record.evidence_text,
            confidence: record.confidence,
            inference_method: record.inference_method,
            collected_at: record.collected_at,
        }
    }
}

fn compare_evidence(left: &CandidateEvidence, right: &CandidateEvidence) -> std::cmp::Ordering {
    right
        .confidence
        .partial_cmp(&left.confidence)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| left.inference_method.cmp(&right.inference_method))
        .then_with(|| left.source_type.cmp(&right.source_type))
        .then_with(|| left.source_reference.cmp(&right.source_reference))
        .then_with(|| left.id.cmp(&right.id))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::application_capability_resolution::resolve_detected_application_capabilities;
    use crate::database::models::{
        ApplicationCapabilityRecord, ApplicationRecord, CapabilityRecord, DetectedApplicationRecord,
    };
    use crate::database::{seed_initial_data, DatabaseResult, Repository};

    use super::*;

    #[test]
    fn detected_app_with_matching_capability_evidence_is_returned() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-image-tool",
            "Image Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-image-tool-resize",
            "detected-image-tool",
            "image.resize",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "image.resize")?;

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].detected_application.id, "detected-image-tool");
        assert_eq!(candidates[0].capability_id, "image.resize");
        assert_eq!(candidates[0].evidence.len(), 1);

        Ok(())
    }

    #[test]
    fn curated_catalog_app_not_detected_is_not_returned() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["video.compress"])?;
        repository.upsert_application(&catalog_application("handbrake", "HandBrake", false))?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "handbrake".to_string(),
            capability_id: "video.compress".to_string(),
            confidence: 0.95,
        })?;

        let candidates = resolve_candidates(&repository, "macos", "video.compress")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn preview_ocr_catalog_mapping_without_detected_app_is_not_returned() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;

        let candidates = resolve_candidates(&repository, "macos", "image.ocr")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn detected_app_without_requested_capability_evidence_is_not_returned() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-image-tool",
            "Image Tool",
            None,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "image.resize")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn detected_preview_without_ocr_evidence_is_not_returned() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "image.ocr")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn detected_app_with_evidence_for_another_capability_is_not_returned() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize", "image.convert"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-image-tool",
            "Image Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-image-tool-convert",
            "detected-image-tool",
            "image.convert",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "image.resize")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn unmatched_detected_application_with_valid_evidence_is_returned() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["video.compress"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-unknown-video-tool",
            "Unknown Video Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-unknown-video-tool",
            "detected-unknown-video-tool",
            "video.compress",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "video.compress")?;

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].catalog_application, None);
        assert!(!candidates[0].system_tool);

        Ok(())
    }

    #[test]
    fn system_tool_status_comes_from_matched_catalog_application() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["screen.capture"])?;
        repository.upsert_application(&catalog_application(
            "macos-screenshot",
            "Screenshot",
            true,
        ))?;
        repository.upsert_detected_application(&detected_application(
            "detected-screenshot",
            "Screenshot",
            Some("macos-screenshot"),
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-screenshot-capture",
            "detected-screenshot",
            "screen.capture",
            "curated_catalog",
            "curated",
            0.95,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "screen.capture")?;

        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].system_tool);
        assert_eq!(
            candidates[0]
                .catalog_application
                .as_ref()
                .map(|application| application.is_system),
            Some(true)
        );

        Ok(())
    }

    #[test]
    fn multiple_evidence_rows_do_not_duplicate_candidate() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["pdf.merge"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-tool",
            "PDF Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pdf-tool-curated",
            "detected-pdf-tool",
            "pdf.merge",
            "curated_catalog",
            "curated",
            0.75,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pdf-tool-docs",
            "detected-pdf-tool",
            "pdf.merge",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "pdf.merge")?;

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].evidence.len(), 2);
        assert_eq!(
            candidates[0].strongest_evidence.id,
            "evidence-pdf-tool-docs"
        );

        Ok(())
    }

    #[test]
    fn multiple_evidence_records_are_preserved_in_deterministic_order() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["files.archive"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-archive-tool",
            "Archive Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence_with_source(
            "evidence-archive-tool-beta",
            "detected-archive-tool",
            "files.archive",
            "local_html",
            "beta",
            "documentation_rule",
            0.85,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence_with_source(
            "evidence-archive-tool-alpha",
            "detected-archive-tool",
            "files.archive",
            "local_html",
            "alpha",
            "documentation_rule",
            0.85,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence_with_source(
            "evidence-archive-tool-curated",
            "detected-archive-tool",
            "files.archive",
            "curated_catalog",
            "mapping",
            "curated",
            0.70,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "files.archive")?;

        assert_eq!(
            candidates[0]
                .evidence
                .iter()
                .map(|evidence| evidence.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "evidence-archive-tool-alpha",
                "evidence-archive-tool-beta",
                "evidence-archive-tool-curated"
            ]
        );
        assert_eq!(
            candidates[0].strongest_evidence.id,
            "evidence-archive-tool-alpha"
        );

        Ok(())
    }

    #[test]
    fn no_candidates_returns_empty_list() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["system.info"])?;

        let candidates = resolve_candidates(&repository, "macos", "system.info")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn invalid_capability_id_returns_structured_error() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["system.info"])?;

        let error = resolve_candidates(&repository, "macos", "missing.capability")
            .expect_err("unknown capability should fail explicitly");

        assert_eq!(
            error,
            CandidateResolutionError::UnknownCapability {
                capability_id: "missing.capability".to_string()
            }
        );

        Ok(())
    }

    #[test]
    fn candidate_resolution_is_deterministic_without_ranking() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.convert"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-z-tool",
            "Z Tool",
            None,
        ))?;
        repository.upsert_detected_application(&detected_application(
            "detected-a-tool",
            "A Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-z-tool",
            "detected-z-tool",
            "image.convert",
            "local_html",
            "documentation_rule",
            0.95,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-a-tool",
            "detected-a-tool",
            "image.convert",
            "local_html",
            "documentation_rule",
            0.60,
        ))?;

        let first = resolve_candidates(&repository, "macos", "image.convert")?;
        let second = resolve_candidates(&repository, "macos", "image.convert")?;

        assert_eq!(first, second);
        assert_eq!(
            first
                .iter()
                .map(|candidate| candidate.detected_application.id.as_str())
                .collect::<Vec<_>>(),
            vec!["detected-a-tool", "detected-z-tool"]
        );

        Ok(())
    }

    #[test]
    fn application_name_alone_does_not_create_candidate() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["video.compress"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-video-compressor-pro",
            "Video Compressor Pro",
            None,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "video.compress")?;

        assert!(candidates.is_empty());

        Ok(())
    }

    #[test]
    fn resolver_does_not_require_capability_examples_or_evaluation_dataset() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["pdf.split"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-splitter",
            "PDF Splitter",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-pdf-splitter",
            "detected-pdf-splitter",
            "pdf.split",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        assert_eq!(repository.count_capability_examples()?, 0);

        let candidates = resolve_candidates(&repository, "macos", "pdf.split")?;

        assert_eq!(candidates.len(), 1);

        Ok(())
    }

    #[test]
    fn works_with_materialized_capability_evidence_from_existing_pipeline() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        resolve_detected_application_capabilities(&repository, &applications)?;

        let candidates = resolve_candidates(&repository, "macos", "pdf.merge")?;

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].detected_application.id, "detected-preview");
        assert_eq!(candidates[0].strongest_evidence.inference_method, "curated");

        Ok(())
    }

    #[test]
    fn preview_ocr_candidate_uses_materialized_curated_evidence() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        resolve_detected_application_capabilities(&repository, &applications)?;

        let candidates = resolve_candidates(&repository, "macos", "image.ocr")?;

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].detected_application.name, "Preview");
        assert!(candidates[0].system_tool);
        assert_eq!(candidates[0].strongest_evidence.capability_id, "image.ocr");
        assert_eq!(
            candidates[0].strongest_evidence.source_reference,
            "application_capabilities:macos-preview:image.ocr"
        );
        assert_eq!(candidates[0].strongest_evidence.inference_method, "curated");

        Ok(())
    }

    #[test]
    fn launch_availability_is_unknown_when_launch_target_is_not_persisted() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["files.archive"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-archive-tool",
            "Archive Tool",
            None,
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-archive-tool",
            "detected-archive-tool",
            "files.archive",
            "local_html",
            "documentation_rule",
            0.85,
        ))?;

        let candidates = resolve_candidates(&repository, "macos", "files.archive")?;

        assert_eq!(
            candidates[0].launch_availability.status,
            CandidateLaunchAvailabilityStatus::Unknown
        );
        assert_eq!(
            candidates[0].launch_availability.reason,
            LAUNCH_TARGET_NOT_PERSISTED_REASON
        );

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_candidate_resolution_smoke() -> DatabaseResult<()> {
        use crate::application_evidence_collection::collect_detected_application_evidence;
        use crate::detected_application_sync::sync_discovered_applications;
        use crate::platform::{MacOsPlatformAdapter, PlatformAdapter};

        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        let discovered_applications = MacOsPlatformAdapter
            .discover_applications()
            .expect("macOS application scan should complete");
        let persisted_applications =
            sync_discovered_applications(&repository, discovered_applications)?;

        collect_detected_application_evidence(&repository, &persisted_applications)?;
        resolve_detected_application_capabilities(&repository, &persisted_applications)?;

        for capability_id in [
            "pdf.merge",
            "screen.capture",
            "screen.record",
            "system.info",
            "files.archive",
        ] {
            let candidates = resolve_candidates(&repository, "macos", capability_id)?;
            eprintln!(
                "candidate resolver smoke {capability_id}: {}",
                candidate_summary(&candidates)
            );
        }

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_persisted_database_read_only_candidate_smoke() -> DatabaseResult<()> {
        let Some(database_path) = runtime_database_path() else {
            eprintln!("read-only candidate smoke skipped: HOME is not set");
            return Ok(());
        };

        if !database_path.exists() {
            eprintln!(
                "read-only candidate smoke skipped: runtime database does not exist at {}",
                database_path.display()
            );
            return Ok(());
        }

        let repository = match Repository::open_existing_read_only(&database_path) {
            Ok(repository) => repository,
            Err(error) => {
                eprintln!(
                    "read-only candidate smoke skipped: could not open {} read-only: {error}",
                    database_path.display()
                );
                return Ok(());
            }
        };

        for capability_id in [
            "pdf.merge",
            "screen.capture",
            "screen.record",
            "system.info",
            "files.archive",
        ] {
            match resolve_candidates(&repository, "macos", capability_id) {
                Ok(candidates) => eprintln!(
                    "read-only persisted candidate smoke {capability_id}: {}",
                    candidate_summary(&candidates)
                ),
                Err(CandidateResolutionError::UnknownCapability { .. }) => eprintln!(
                    "read-only persisted candidate smoke {capability_id}: skipped, capability is not present in runtime database"
                ),
                Err(error) => eprintln!(
                    "read-only persisted candidate smoke {capability_id}: skipped because candidate query failed: {error}"
                ),
            }
        }

        Ok(())
    }

    fn repository_with_capabilities(capability_ids: &[&str]) -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;

        for capability_id in capability_ids {
            repository.upsert_capability(&CapabilityRecord {
                id: capability_id.to_string(),
                name: capability_id.to_string(),
                description: format!("{capability_id} capability"),
            })?;
        }

        Ok(repository)
    }

    fn catalog_application(id: &str, name: &str, is_system: bool) -> ApplicationRecord {
        ApplicationRecord {
            id: id.to_string(),
            identifier: Some(format!("com.example.{id}")),
            name: name.to_string(),
            platform: "macos".to_string(),
            is_system,
            is_free: true,
            is_local: true,
        }
    }

    fn detected_application(
        id: &str,
        name: &str,
        application_id: Option<&str>,
    ) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: application_id.map(str::to_string),
            identifier: Some(format!("com.example.{id}")),
            match_method: if application_id.is_some() {
                "identifier".to_string()
            } else {
                "unmatched".to_string()
            },
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: Some("1.0".to_string()),
            platform: "macos".to_string(),
            detected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    fn capability_evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        source_type: &str,
        inference_method: &str,
        confidence: f64,
    ) -> CapabilityEvidenceRecord {
        capability_evidence_with_source(
            id,
            detected_application_id,
            capability_id,
            source_type,
            id,
            inference_method,
            confidence,
        )
    }

    fn capability_evidence_with_source(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        source_type: &str,
        source_reference: &str,
        inference_method: &str,
        confidence: f64,
    ) -> CapabilityEvidenceRecord {
        CapabilityEvidenceRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            capability_id: capability_id.to_string(),
            source_type: source_type.to_string(),
            source_reference: source_reference.to_string(),
            evidence_text: format!("{source_type} evidence for {capability_id}"),
            confidence,
            inference_method: inference_method.to_string(),
            collected_at: "2026-08-09 12:00:00".to_string(),
        }
    }

    #[cfg(target_os = "macos")]
    fn candidate_summary(candidates: &[RecommendationCandidate]) -> String {
        if candidates.is_empty() {
            return "none".to_string();
        }

        candidates
            .iter()
            .map(|candidate| {
                format!(
                    "{} [{} evidence, strongest {} {:.2}]",
                    candidate.detected_application.name,
                    candidate.evidence.len(),
                    candidate.strongest_evidence.inference_method,
                    candidate.strongest_evidence.confidence
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[cfg(target_os = "macos")]
    fn runtime_database_path() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(
                "Library/Application Support/com.andriipichkorskyi.tauri-app/local-tool-recommender.sqlite3",
            )
        })
    }
}
