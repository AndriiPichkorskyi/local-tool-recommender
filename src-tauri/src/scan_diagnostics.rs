// File overview: Assembles persisted device-analysis data for the diagnostic UI.

use std::collections::HashMap;

use serde::Serialize;

use crate::capability_discovery::{
    CAPABILITY_EMBEDDING_MODEL_ID, DISCOVERED_CAPABILITY_ORIGIN, SEEDED_CAPABILITY_ORIGIN,
};
use crate::database::models::{
    ApplicationRecord, CapabilityEvidenceRecord, DetectedApplicationRecord,
    DocumentationAnalysisRecord,
};
use crate::database::{DatabaseResult, Repository};
use crate::detected_application_sync::ApplicationReconciliationSummary;
use crate::device_knowledge::{self, DeviceKnowledgeDiagnostic, LocalAiReadiness};
use crate::platform::ScanWarningSummary;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDiagnostics {
    pub last_scan_at: Option<String>,
    pub scan_cache: ScanCacheDiagnostic,
    pub device_analysis_phase: DeviceAnalysisPhaseDiagnostic,
    pub inventory_reconciliation: Option<InventoryReconciliationDiagnostic>,
    pub refresh_error: Option<String>,
    pub scan_warnings: Option<ScanWarningSummary>,
    pub detected_application_count: usize,
    pub applications_with_capabilities_count: usize,
    pub system_tool_count: usize,
    pub capability_catalog: CapabilityCatalogDiagnostic,
    pub capability_analysis: CapabilityAnalysisDiagnostic,
    pub device_knowledge: DeviceKnowledgeDiagnostic,
    pub embedding_index: EmbeddingIndexDiagnostic,
    pub applications: Vec<DetectedApplicationDiagnostic>,
    pub system_tools: Vec<SystemToolDiagnostic>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanCacheDiagnostic {
    pub platform: String,
    pub last_successful_scan_at: Option<String>,
    pub scanner_version: Option<i64>,
    pub current_scanner_version: i64,
    pub refresh_interval_seconds: i64,
    pub status: ScanCacheStatus,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceAnalysisPhaseDiagnostic {
    pub phase: DeviceAnalysisPhaseStatus,
    pub reason: Option<String>,
    pub updated_at: Option<String>,
}

impl DeviceAnalysisPhaseDiagnostic {
    pub fn idle() -> Self {
        Self {
            phase: DeviceAnalysisPhaseStatus::Idle,
            reason: None,
            updated_at: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceAnalysisPhaseStatus {
    Idle,
    ScanningApplications,
    CollectingKnowledge,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryReconciliationDiagnostic {
    pub unchanged_count: usize,
    pub new_count: usize,
    pub updated_count: usize,
    pub removed_count: usize,
}

impl InventoryReconciliationDiagnostic {
    pub fn from_summary(summary: &ApplicationReconciliationSummary) -> Self {
        Self {
            unchanged_count: summary.unchanged_count,
            new_count: summary.new_count,
            updated_count: summary.updated_count,
            removed_count: summary.removed_count,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanCacheStatus {
    Fresh,
    Missing,
    Stale,
    VersionMismatch,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedApplicationDiagnostic {
    pub detected_application: DetectedApplicationRecord,
    pub catalog_application: Option<ApplicationRecord>,
    pub catalog_match_status: CatalogMatchStatus,
    pub capability_evidence: Vec<CapabilityEvidenceRecord>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CatalogMatchStatus {
    Matched,
    Ambiguous,
    Unmatched,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemToolDiagnostic {
    pub detected_application_id: String,
    pub catalog_application_id: String,
    pub catalog_application_name: String,
    pub identifier: Option<String>,
    pub name: String,
    pub path: String,
    pub platform: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityCatalogDiagnostic {
    pub total: usize,
    pub seeded: usize,
    pub discovered: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityAnalysisDiagnostic {
    pub sources_tracked: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub latest_analyzed_at: Option<String>,
    pub latest_extraction_model: Option<String>,
    pub latest_embedding_model: Option<String>,
    pub errors: Vec<CapabilityAnalysisErrorDiagnostic>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityAnalysisErrorDiagnostic {
    pub documentation_source_id: String,
    pub error: String,
    pub analyzed_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingIndexDiagnostic {
    pub embedding_model: String,
    pub embedded_capabilities: usize,
    pub missing_capabilities: usize,
}

pub fn load_scan_diagnostics(
    repository: &Repository,
    platform: &str,
    scan_cache: ScanCacheDiagnostic,
    device_analysis_phase: DeviceAnalysisPhaseDiagnostic,
    refresh_error: Option<String>,
    scan_warnings: Option<ScanWarningSummary>,
    inventory_reconciliation: Option<InventoryReconciliationDiagnostic>,
) -> DatabaseResult<ScanDiagnostics> {
    let persisted_applications =
        repository.list_persisted_detected_applications_for_platform(platform)?;
    let last_scan_at = scan_cache.last_successful_scan_at.clone();
    let mut evidence_by_application =
        capability_evidence_by_application(repository.list_all_capability_evidence()?);

    let applications = persisted_applications
        .into_iter()
        .map(|application| DetectedApplicationDiagnostic {
            capability_evidence: evidence_by_application
                .remove(&application.detected_application.id)
                .unwrap_or_default(),
            catalog_match_status: catalog_match_status(
                application.catalog_application.as_ref(),
                &application.detected_application.match_method,
            ),
            detected_application: application.detected_application,
            catalog_application: application.catalog_application,
        })
        .collect::<Vec<_>>();
    let system_tools = applications
        .iter()
        .filter_map(system_tool_from_application)
        .collect::<Vec<_>>();
    let applications_with_capabilities_count = applications
        .iter()
        .filter(|application| !application.capability_evidence.is_empty())
        .count();
    let capability_catalog = capability_catalog_diagnostic(repository)?;
    let capability_analysis = capability_analysis_diagnostic(repository)?;
    let device_knowledge = device_knowledge::device_knowledge_diagnostic(
        repository,
        platform,
        &LocalAiReadiness::unknown(),
    )?;
    let embedding_index = embedding_index_diagnostic(repository, &capability_catalog)?;

    Ok(ScanDiagnostics {
        last_scan_at,
        scan_cache,
        device_analysis_phase,
        inventory_reconciliation,
        refresh_error,
        scan_warnings,
        detected_application_count: applications.len(),
        applications_with_capabilities_count,
        system_tool_count: system_tools.len(),
        capability_catalog,
        capability_analysis,
        device_knowledge,
        embedding_index,
        applications,
        system_tools,
    })
}

pub fn with_device_knowledge_diagnostic(
    repository: &Repository,
    platform: &str,
    mut diagnostics: ScanDiagnostics,
    readiness: &LocalAiReadiness,
) -> DatabaseResult<ScanDiagnostics> {
    diagnostics.device_knowledge =
        device_knowledge::device_knowledge_diagnostic(repository, platform, readiness)?;

    Ok(diagnostics)
}

fn capability_evidence_by_application(
    evidence: Vec<CapabilityEvidenceRecord>,
) -> HashMap<String, Vec<CapabilityEvidenceRecord>> {
    let mut evidence_by_application: HashMap<String, Vec<CapabilityEvidenceRecord>> =
        HashMap::new();

    for evidence_record in evidence {
        evidence_by_application
            .entry(evidence_record.detected_application_id.clone())
            .or_default()
            .push(evidence_record);
    }

    evidence_by_application
}

fn catalog_match_status(
    catalog_application: Option<&ApplicationRecord>,
    match_method: &str,
) -> CatalogMatchStatus {
    if catalog_application.is_some() {
        return CatalogMatchStatus::Matched;
    }

    if match_method == "ambiguous" {
        CatalogMatchStatus::Ambiguous
    } else {
        CatalogMatchStatus::Unmatched
    }
}

fn system_tool_from_application(
    application: &DetectedApplicationDiagnostic,
) -> Option<SystemToolDiagnostic> {
    let catalog_application = application.catalog_application.as_ref()?;

    if !catalog_application.is_system {
        return None;
    }

    Some(SystemToolDiagnostic {
        detected_application_id: application.detected_application.id.clone(),
        catalog_application_id: catalog_application.id.clone(),
        catalog_application_name: catalog_application.name.clone(),
        identifier: application.detected_application.identifier.clone(),
        name: application.detected_application.name.clone(),
        path: application.detected_application.path.clone(),
        platform: application.detected_application.platform.clone(),
    })
}

fn capability_catalog_diagnostic(
    repository: &Repository,
) -> DatabaseResult<CapabilityCatalogDiagnostic> {
    let capabilities = repository.list_capability_details()?;
    let seeded = capabilities
        .iter()
        .filter(|capability| capability.origin == SEEDED_CAPABILITY_ORIGIN)
        .count();
    let discovered = capabilities
        .iter()
        .filter(|capability| capability.origin == DISCOVERED_CAPABILITY_ORIGIN)
        .count();

    Ok(CapabilityCatalogDiagnostic {
        total: capabilities.len(),
        seeded,
        discovered,
    })
}

fn capability_analysis_diagnostic(
    repository: &Repository,
) -> DatabaseResult<CapabilityAnalysisDiagnostic> {
    let states = repository.list_documentation_analysis_states()?;
    let latest = states.first();
    let errors = states
        .iter()
        .filter(|state| state.status == "failed")
        .filter_map(|state| {
            Some(CapabilityAnalysisErrorDiagnostic {
                documentation_source_id: state.documentation_source_id.clone(),
                error: state.error.clone()?,
                analyzed_at: state.analyzed_at.clone(),
            })
        })
        .take(5)
        .collect::<Vec<_>>();

    Ok(CapabilityAnalysisDiagnostic {
        sources_tracked: states.len(),
        succeeded: count_analysis_status(&states, "succeeded"),
        failed: count_analysis_status(&states, "failed"),
        skipped: count_analysis_status(&states, "skipped"),
        latest_analyzed_at: latest.map(|state| state.analyzed_at.clone()),
        latest_extraction_model: latest.map(|state| state.extraction_model.clone()),
        latest_embedding_model: latest.map(|state| state.embedding_model.clone()),
        errors,
    })
}

fn embedding_index_diagnostic(
    repository: &Repository,
    catalog: &CapabilityCatalogDiagnostic,
) -> DatabaseResult<EmbeddingIndexDiagnostic> {
    let embedded_capabilities = repository.count_capability_embeddings_for_model(
        CAPABILITY_EMBEDDING_MODEL_ID,
        CAPABILITY_EMBEDDING_MODEL_ID,
    )? as usize;

    Ok(EmbeddingIndexDiagnostic {
        embedding_model: CAPABILITY_EMBEDDING_MODEL_ID.to_string(),
        embedded_capabilities,
        missing_capabilities: catalog.total.saturating_sub(embedded_capabilities),
    })
}

fn count_analysis_status(states: &[DocumentationAnalysisRecord], status: &str) -> usize {
    states.iter().filter(|state| state.status == status).count()
}

#[cfg(test)]
mod tests {
    use crate::database::models::{
        ApplicationRecord, CapabilityEvidenceRecord, CapabilityRecord, DetectedApplicationRecord,
    };

    use super::*;

    #[test]
    fn empty_database_returns_empty_diagnostics() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        let diagnostics = load_scan_diagnostics(
            &repository,
            "macos",
            test_scan_cache(None),
            DeviceAnalysisPhaseDiagnostic::idle(),
            None,
            None,
            None,
        )?;

        assert_eq!(diagnostics.last_scan_at, None);
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Missing);
        assert_eq!(
            diagnostics.device_analysis_phase.phase,
            DeviceAnalysisPhaseStatus::Idle
        );
        assert_eq!(diagnostics.refresh_error, None);
        assert_eq!(diagnostics.scan_warnings, None);
        assert_eq!(diagnostics.detected_application_count, 0);
        assert_eq!(diagnostics.applications_with_capabilities_count, 0);
        assert_eq!(diagnostics.system_tool_count, 0);
        assert!(diagnostics.applications.is_empty());
        assert!(diagnostics.system_tools.is_empty());

        Ok(())
    }

    #[test]
    fn diagnostics_include_matches_capabilities_system_tools_and_last_scan() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        repository.upsert_capability(&capability("image.convert"))?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview", true))?;
        repository.upsert_application(&catalog_application(
            "macos-image-tool",
            "Image Tool",
            false,
        ))?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            Some("macos-preview"),
            "identifier",
            "Preview",
            "2026-08-08 10:00:00",
        ))?;
        repository.upsert_detected_application(&detected_application(
            "detected-unknown",
            None,
            "unmatched",
            "Unknown Tool",
            "2026-08-08 11:00:00",
        ))?;
        repository.upsert_detected_application(&detected_application(
            "detected-ambiguous",
            None,
            "ambiguous",
            "Duplicate Tool",
            "2026-08-08 09:00:00",
        ))?;
        repository.upsert_capability_evidence(&capability_evidence(
            "evidence-preview-image-convert",
            "detected-preview",
            "image.convert",
            "curated",
            "macos-preview",
            0.95,
        ))?;

        let diagnostics = load_scan_diagnostics(
            &repository,
            "macos",
            test_scan_cache(Some("2026-08-08 12:00:00")),
            DeviceAnalysisPhaseDiagnostic {
                phase: DeviceAnalysisPhaseStatus::CollectingKnowledge,
                reason: Some("test phase".to_string()),
                updated_at: Some("2026-08-08 12:00:01".to_string()),
            },
            None,
            Some(ScanWarningSummary {
                unavailable_metadata: 2,
                ..ScanWarningSummary::default()
            }),
            Some(InventoryReconciliationDiagnostic {
                unchanged_count: 2,
                new_count: 1,
                updated_count: 0,
                removed_count: 0,
            }),
        )?;

        assert_eq!(
            diagnostics.last_scan_at.as_deref(),
            Some("2026-08-08 12:00:00")
        );
        assert_eq!(diagnostics.scan_cache.status, ScanCacheStatus::Fresh);
        assert_eq!(
            diagnostics.device_analysis_phase.phase,
            DeviceAnalysisPhaseStatus::CollectingKnowledge
        );
        assert_eq!(
            diagnostics
                .scan_warnings
                .as_ref()
                .map(|warnings| warnings.unavailable_metadata),
            Some(2)
        );
        assert_eq!(
            diagnostics.inventory_reconciliation,
            Some(InventoryReconciliationDiagnostic {
                unchanged_count: 2,
                new_count: 1,
                updated_count: 0,
                removed_count: 0,
            })
        );
        assert_eq!(diagnostics.detected_application_count, 3);
        assert_eq!(diagnostics.applications_with_capabilities_count, 1);
        assert_eq!(diagnostics.system_tool_count, 1);
        assert_eq!(
            diagnostics.system_tools[0].catalog_application_id,
            "macos-preview"
        );

        let preview = diagnostic_application(&diagnostics, "detected-preview");
        assert_eq!(preview.catalog_match_status, CatalogMatchStatus::Matched);
        assert_eq!(
            preview
                .catalog_application
                .as_ref()
                .map(|application| application.name.as_str()),
            Some("Preview")
        );
        assert_eq!(preview.capability_evidence.len(), 1);
        assert_eq!(
            preview.capability_evidence[0].capability_id,
            "image.convert"
        );
        assert_eq!(preview.capability_evidence[0].inference_method, "curated");

        let unknown = diagnostic_application(&diagnostics, "detected-unknown");
        assert_eq!(unknown.catalog_match_status, CatalogMatchStatus::Unmatched);
        assert!(unknown.catalog_application.is_none());
        assert!(unknown.capability_evidence.is_empty());

        let ambiguous = diagnostic_application(&diagnostics, "detected-ambiguous");
        assert_eq!(
            ambiguous.catalog_match_status,
            CatalogMatchStatus::Ambiguous
        );

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_scan_diagnostics_smoke() -> DatabaseResult<()> {
        use crate::application_capability_resolution::resolve_detected_application_capabilities;
        use crate::application_evidence_collection::collect_detected_application_evidence;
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

        collect_detected_application_evidence(&repository, &persisted_applications)?;
        resolve_detected_application_capabilities(&repository, &persisted_applications)?;

        let scan_completed_at = repository.current_timestamp()?;
        let diagnostics = load_scan_diagnostics(
            &repository,
            "macos",
            test_scan_cache(Some(&scan_completed_at)),
            DeviceAnalysisPhaseDiagnostic::idle(),
            None,
            None,
            None,
        )?;

        eprintln!(
            "scan diagnostics: {} detected, {} system tools, {} with capability evidence, last scan {:?}",
            diagnostics.detected_application_count,
            diagnostics.system_tool_count,
            diagnostics.applications_with_capabilities_count,
            diagnostics.last_scan_at
        );
        eprintln!(
            "diagnostic matched samples: {}",
            diagnostic_match_samples(&diagnostics).join(", ")
        );
        eprintln!(
            "diagnostic unmatched samples: {}",
            diagnostic_unmatched_samples(&diagnostics).join(", ")
        );
        eprintln!(
            "diagnostic capability samples: {}",
            diagnostic_capability_samples(&diagnostics).join(", ")
        );

        assert!(diagnostics.detected_application_count > 0);
        assert!(diagnostics.last_scan_at.is_some());
        assert_eq!(
            diagnostics.detected_application_count,
            diagnostics.applications.len()
        );
        assert!(
            diagnostics.applications_with_capabilities_count > 0,
            "current seeded catalog and resolver should produce real capability evidence"
        );

        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn diagnostic_match_samples(diagnostics: &ScanDiagnostics) -> Vec<String> {
        diagnostics
            .applications
            .iter()
            .filter_map(|application| {
                let catalog_application = application.catalog_application.as_ref()?;

                Some(format!(
                    "{} -> {} ({:?})",
                    application.detected_application.name,
                    catalog_application.name,
                    application.catalog_match_status
                ))
            })
            .take(6)
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn diagnostic_unmatched_samples(diagnostics: &ScanDiagnostics) -> Vec<String> {
        diagnostics
            .applications
            .iter()
            .filter(|application| application.catalog_application.is_none())
            .map(|application| application.detected_application.name.clone())
            .take(6)
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn diagnostic_capability_samples(diagnostics: &ScanDiagnostics) -> Vec<String> {
        diagnostics
            .applications
            .iter()
            .filter_map(|application| {
                let evidence = application.capability_evidence.first()?;

                Some(format!(
                    "{} -> {} via {} ({:.2})",
                    application.detected_application.name,
                    evidence.capability_id,
                    evidence.inference_method,
                    evidence.confidence
                ))
            })
            .take(8)
            .collect()
    }

    fn diagnostic_application<'a>(
        diagnostics: &'a ScanDiagnostics,
        detected_application_id: &str,
    ) -> &'a DetectedApplicationDiagnostic {
        diagnostics
            .applications
            .iter()
            .find(|application| application.detected_application.id == detected_application_id)
            .expect("diagnostic application should exist")
    }

    fn test_scan_cache(last_successful_scan_at: Option<&str>) -> ScanCacheDiagnostic {
        ScanCacheDiagnostic {
            platform: "macos".to_string(),
            last_successful_scan_at: last_successful_scan_at.map(str::to_string),
            scanner_version: last_successful_scan_at.map(|_| 1),
            current_scanner_version: 1,
            refresh_interval_seconds: 86_400,
            status: if last_successful_scan_at.is_some() {
                ScanCacheStatus::Fresh
            } else {
                ScanCacheStatus::Missing
            },
            reason: None,
        }
    }

    fn capability(id: &str) -> CapabilityRecord {
        CapabilityRecord {
            id: id.to_string(),
            name: id.to_string(),
            description: format!("{id} capability"),
        }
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
        application_id: Option<&str>,
        match_method: &str,
        name: &str,
        detected_at: &str,
    ) -> DetectedApplicationRecord {
        DetectedApplicationRecord {
            id: id.to_string(),
            application_id: application_id.map(str::to_string),
            identifier: Some(format!("com.example.{id}")),
            match_method: match_method.to_string(),
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: Some("1.0".to_string()),
            platform: "macos".to_string(),
            detected_at: detected_at.to_string(),
        }
    }

    fn capability_evidence(
        id: &str,
        detected_application_id: &str,
        capability_id: &str,
        source_type: &str,
        source_reference: &str,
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
            inference_method: source_type.to_string(),
            collected_at: "2026-08-08 12:00:00".to_string(),
        }
    }
}
