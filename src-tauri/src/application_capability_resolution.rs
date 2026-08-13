use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::database::models::{
    ApplicationCapabilityRecord, ApplicationMetadataRecord, CapabilityEvidenceRecord,
    DocumentationSourceRecord, PersistedDetectedApplicationRecord,
};
use crate::database::{DatabaseResult, Repository};

const CURATED_CONFIDENCE_MULTIPLIER: f64 = 1.0;
const METADATA_RULE_CONFIDENCE: f64 = 0.80;
const DOCUMENTATION_RULE_CONFIDENCE: f64 = 0.85;
const MAX_DOCUMENT_FILES_PER_SOURCE: usize = 8;
const MAX_DOCUMENTATION_DEPTH: usize = 4;
const MAX_DOCUMENT_BYTES: usize = 128 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CapabilityResolutionSummary {
    pub detected_applications_considered: usize,
    pub applications_with_evidence: usize,
    pub evidence_records: usize,
    pub curated_records: usize,
    pub metadata_rule_records: usize,
    pub documentation_rule_records: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CapabilityRule {
    capability_id: &'static str,
    phrases: &'static [&'static str],
}

const DOCUMENTATION_RULES: &[CapabilityRule] = &[
    CapabilityRule {
        capability_id: "screen.capture",
        phrases: &["take a screenshot", "capture a screenshot"],
    },
    CapabilityRule {
        capability_id: "screen.record",
        phrases: &["record your screen", "screen recording"],
    },
    CapabilityRule {
        capability_id: "image.ocr",
        phrases: &["extract text from an image", "recognize text in images"],
    },
    CapabilityRule {
        capability_id: "image.resize",
        phrases: &["resize images", "resize an image", "change image size"],
    },
    CapabilityRule {
        capability_id: "image.convert",
        phrases: &["convert images", "convert an image", "export images"],
    },
    CapabilityRule {
        capability_id: "video.compress",
        phrases: &[
            "compress video",
            "compress videos",
            "make video smaller",
            "reduce video file size",
        ],
    },
    CapabilityRule {
        capability_id: "video.convert",
        phrases: &["convert video", "convert videos"],
    },
    CapabilityRule {
        capability_id: "pdf.merge",
        phrases: &[
            "merge pdf",
            "merge pdfs",
            "combine pdf",
            "combine multiple pdf",
        ],
    },
    CapabilityRule {
        capability_id: "pdf.split",
        phrases: &["split pdf", "split a pdf", "extract pages from pdf"],
    },
    CapabilityRule {
        capability_id: "files.batch_rename",
        phrases: &["batch rename", "rename multiple files", "rename many files"],
    },
    CapabilityRule {
        capability_id: "files.archive",
        phrases: &[
            "create archive",
            "extract archive",
            "compress selected files",
            "compress files",
        ],
    },
    CapabilityRule {
        capability_id: "system.info",
        phrases: &["system information", "hardware information"],
    },
];

const METADATA_RULES: &[CapabilityRule] = &[
    CapabilityRule {
        capability_id: "files.archive",
        phrases: &[
            "compress selected files",
            "compress files",
            "create archive",
            "extract archive",
        ],
    },
    CapabilityRule {
        capability_id: "files.batch_rename",
        phrases: &["rename multiple files", "batch rename"],
    },
];

pub fn resolve_detected_application_capabilities(
    repository: &Repository,
    applications: &[PersistedDetectedApplicationRecord],
) -> DatabaseResult<CapabilityResolutionSummary> {
    let known_capabilities = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<HashSet<_>>();
    let collected_at = repository.current_timestamp()?;
    let mut summary = CapabilityResolutionSummary {
        detected_applications_considered: applications.len(),
        ..CapabilityResolutionSummary::default()
    };

    for application in applications {
        let curated_count =
            persist_curated_evidence(repository, application, &known_capabilities, &collected_at)?;
        let metadata_rule_count = persist_metadata_rule_evidence(
            repository,
            application,
            &known_capabilities,
            &collected_at,
        )?;
        let documentation_rule_count = persist_documentation_rule_evidence(
            repository,
            application,
            &known_capabilities,
            &collected_at,
        )?;
        let application_evidence_count =
            curated_count + metadata_rule_count + documentation_rule_count;

        if application_evidence_count > 0 {
            summary.applications_with_evidence += 1;
        }

        summary.evidence_records += application_evidence_count;
        summary.curated_records += curated_count;
        summary.metadata_rule_records += metadata_rule_count;
        summary.documentation_rule_records += documentation_rule_count;
    }

    Ok(summary)
}

pub(crate) fn refresh_curated_application_capability_evidence(
    repository: &Repository,
    applications: &[PersistedDetectedApplicationRecord],
) -> DatabaseResult<CapabilityResolutionSummary> {
    let known_capabilities = repository
        .list_capabilities()?
        .into_iter()
        .map(|capability| capability.id)
        .collect::<HashSet<_>>();
    let collected_at = repository.current_timestamp()?;
    let mut summary = CapabilityResolutionSummary {
        detected_applications_considered: applications.len(),
        ..CapabilityResolutionSummary::default()
    };

    for application in applications {
        let curated_count =
            persist_curated_evidence(repository, application, &known_capabilities, &collected_at)?;

        if curated_count > 0 {
            summary.applications_with_evidence += 1;
        }

        summary.evidence_records += curated_count;
        summary.curated_records += curated_count;
    }

    Ok(summary)
}

fn persist_curated_evidence(
    repository: &Repository,
    application: &PersistedDetectedApplicationRecord,
    known_capabilities: &HashSet<String>,
    collected_at: &str,
) -> DatabaseResult<usize> {
    let Some(catalog_application) = application.catalog_application.as_ref() else {
        return Ok(0);
    };

    let mappings =
        repository.list_application_capabilities_for_application(&catalog_application.id)?;
    let mut persisted_count = 0;

    for mapping in mappings {
        if !known_capabilities.contains(&mapping.capability_id) {
            continue;
        }

        repository.upsert_capability_evidence(&curated_evidence_record(
            application,
            catalog_application.name.as_str(),
            &mapping,
            collected_at,
        ))?;
        persisted_count += 1;
    }

    Ok(persisted_count)
}

fn persist_metadata_rule_evidence(
    repository: &Repository,
    application: &PersistedDetectedApplicationRecord,
    known_capabilities: &HashSet<String>,
    collected_at: &str,
) -> DatabaseResult<usize> {
    let metadata_items =
        repository.list_application_metadata(&application.detected_application.id)?;
    let mut persisted_count = 0;

    for metadata in metadata_items {
        let Some(rule) = metadata_rule_for_item(&metadata, known_capabilities) else {
            continue;
        };

        repository.upsert_capability_evidence(&metadata_rule_evidence_record(
            application,
            &metadata,
            rule.capability_id,
            collected_at,
        ))?;
        persisted_count += 1;
    }

    Ok(persisted_count)
}

fn persist_documentation_rule_evidence(
    repository: &Repository,
    application: &PersistedDetectedApplicationRecord,
    known_capabilities: &HashSet<String>,
    collected_at: &str,
) -> DatabaseResult<usize> {
    let documentation_sources =
        repository.list_documentation_sources(&application.detected_application.id)?;
    let mut persisted_count = 0;

    for source in documentation_sources {
        let document_text = documentation_text(&source);

        if document_text.is_empty() {
            continue;
        }

        for rule in matching_documentation_rules(&document_text, known_capabilities) {
            repository.upsert_capability_evidence(&documentation_rule_evidence_record(
                application,
                &source,
                rule.capability_id,
                matching_phrase(&document_text, rule).unwrap_or(rule.capability_id),
                collected_at,
            ))?;
            persisted_count += 1;
        }
    }

    Ok(persisted_count)
}

fn curated_evidence_record(
    application: &PersistedDetectedApplicationRecord,
    catalog_application_name: &str,
    mapping: &ApplicationCapabilityRecord,
    collected_at: &str,
) -> CapabilityEvidenceRecord {
    let source_reference = format!(
        "application_capabilities:{}:{}",
        mapping.application_id, mapping.capability_id
    );

    CapabilityEvidenceRecord {
        id: stable_record_id(
            "capability-evidence",
            &[
                &application.detected_application.id,
                &mapping.capability_id,
                "curated_catalog",
                &source_reference,
                "curated",
            ],
        ),
        detected_application_id: application.detected_application.id.clone(),
        capability_id: mapping.capability_id.clone(),
        source_type: "curated_catalog".to_string(),
        source_reference,
        evidence_text: format!(
            "Curated catalog maps {catalog_application_name} to {}.",
            mapping.capability_id
        ),
        confidence: fixed_confidence(mapping.confidence * CURATED_CONFIDENCE_MULTIPLIER),
        inference_method: "curated".to_string(),
        collected_at: collected_at.to_string(),
    }
}

fn metadata_rule_for_item(
    metadata: &ApplicationMetadataRecord,
    known_capabilities: &HashSet<String>,
) -> Option<&'static CapabilityRule> {
    if metadata.source_type != "info_plist" || !metadata.metadata_key.starts_with("NSServices.") {
        return None;
    }

    let normalized_value = normalize_rule_text(&metadata.metadata_value);

    METADATA_RULES.iter().find(|rule| {
        known_capabilities.contains(rule.capability_id)
            && rule
                .phrases
                .iter()
                .any(|phrase| contains_normalized_phrase(&normalized_value, phrase))
    })
}

fn metadata_rule_evidence_record(
    application: &PersistedDetectedApplicationRecord,
    metadata: &ApplicationMetadataRecord,
    capability_id: &str,
    collected_at: &str,
) -> CapabilityEvidenceRecord {
    CapabilityEvidenceRecord {
        id: stable_record_id(
            "capability-evidence",
            &[
                &application.detected_application.id,
                capability_id,
                &metadata.source_type,
                &metadata.metadata_key,
                "metadata_rule",
            ],
        ),
        detected_application_id: application.detected_application.id.clone(),
        capability_id: capability_id.to_string(),
        source_type: metadata.source_type.clone(),
        source_reference: metadata.metadata_key.clone(),
        evidence_text: format!(
            "{} declares {}.",
            metadata.metadata_key, metadata.metadata_value
        ),
        confidence: METADATA_RULE_CONFIDENCE,
        inference_method: "metadata_rule".to_string(),
        collected_at: collected_at.to_string(),
    }
}

fn matching_documentation_rules(
    document_text: &str,
    known_capabilities: &HashSet<String>,
) -> Vec<&'static CapabilityRule> {
    let normalized_text = normalize_rule_text(document_text);

    DOCUMENTATION_RULES
        .iter()
        .filter(|rule| {
            known_capabilities.contains(rule.capability_id)
                && rule
                    .phrases
                    .iter()
                    .any(|phrase| contains_normalized_phrase(&normalized_text, phrase))
        })
        .collect()
}

fn matching_phrase<'a>(document_text: &str, rule: &'a CapabilityRule) -> Option<&'a str> {
    let normalized_text = normalize_rule_text(document_text);

    rule.phrases
        .iter()
        .copied()
        .find(|phrase| contains_normalized_phrase(&normalized_text, phrase))
}

fn contains_normalized_phrase(normalized_text: &str, normalized_phrase: &str) -> bool {
    let text = format!(" {normalized_text} ");
    let phrase = format!(" {normalized_phrase} ");

    text.contains(&phrase)
}

fn documentation_rule_evidence_record(
    application: &PersistedDetectedApplicationRecord,
    source: &DocumentationSourceRecord,
    capability_id: &str,
    phrase: &str,
    collected_at: &str,
) -> CapabilityEvidenceRecord {
    CapabilityEvidenceRecord {
        id: stable_record_id(
            "capability-evidence",
            &[
                &application.detected_application.id,
                capability_id,
                &source.source_type,
                &source.source_reference,
                "documentation_rule",
            ],
        ),
        detected_application_id: application.detected_application.id.clone(),
        capability_id: capability_id.to_string(),
        source_type: source.source_type.clone(),
        source_reference: source.source_reference.clone(),
        evidence_text: format!("Local documentation contains explicit phrase: {phrase}."),
        confidence: DOCUMENTATION_RULE_CONFIDENCE,
        inference_method: "documentation_rule".to_string(),
        collected_at: collected_at.to_string(),
    }
}

fn documentation_text(source: &DocumentationSourceRecord) -> String {
    let source_path = PathBuf::from(&source.source_reference);

    if source_path.is_file() {
        return read_text_file(&source_path).unwrap_or_default();
    }

    if source_path.is_dir() {
        return read_text_files_in_directory(&source_path);
    }

    source
        .title
        .as_deref()
        .map(normalize_rule_text)
        .unwrap_or_default()
}

fn read_text_files_in_directory(directory: &Path) -> String {
    let mut text = String::new();
    let mut visited_files = 0;

    collect_text_files(directory, 0, &mut visited_files, &mut text);

    text
}

fn collect_text_files(
    directory: &Path,
    depth: usize,
    visited_files: &mut usize,
    text: &mut String,
) {
    if depth > MAX_DOCUMENTATION_DEPTH || *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        if *visited_files >= MAX_DOCUMENT_FILES_PER_SOURCE {
            return;
        }

        let path = entry.path();

        if path.is_dir() {
            collect_text_files(&path, depth + 1, visited_files, text);
            continue;
        }

        if !is_supported_text_path(&path) {
            continue;
        }

        if let Some(file_text) = read_text_file(&path) {
            text.push(' ');
            text.push_str(&file_text);
            *visited_files += 1;
        }
    }
}

fn read_text_file(path: &Path) -> Option<String> {
    if !is_supported_text_path(path) {
        return None;
    }

    let bytes = fs::read(path).ok()?;
    let bytes = if bytes.len() > MAX_DOCUMENT_BYTES {
        &bytes[..MAX_DOCUMENT_BYTES]
    } else {
        &bytes
    };
    let text = String::from_utf8_lossy(bytes);

    Some(strip_html_tags(&text))
}

fn is_supported_text_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "html" | "htm" | "txt" | "md"
            )
        })
}

fn strip_html_tags(value: &str) -> String {
    let mut text = String::new();
    let mut inside_tag = false;

    for character in value.chars() {
        match character {
            '<' => {
                inside_tag = true;
                text.push(' ');
            }
            '>' => {
                inside_tag = false;
                text.push(' ');
            }
            _ if !inside_tag => text.push(character),
            _ => {}
        }
    }

    text
}

fn normalize_rule_text(value: &str) -> String {
    let mut normalized = String::new();
    let mut last_was_space = true;

    for character in value.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            normalized.push(character);
            last_was_space = false;
            continue;
        }

        if !last_was_space {
            normalized.push(' ');
            last_was_space = true;
        }
    }

    normalized.trim().to_string()
}

fn fixed_confidence(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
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
    use std::path::{Path, PathBuf};

    use crate::database::models::{ApplicationRecord, CapabilityRecord, DetectedApplicationRecord};
    use crate::database::seed_initial_data;

    use super::*;

    #[test]
    fn curated_mapping_creates_evidence_for_matched_detected_application() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize", "image.convert"])?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview"))?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.resize".to_string(),
            confidence: 0.75,
        })?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;
        let evidence = repository.list_capability_evidence("detected-preview")?;

        assert_eq!(summary.curated_records, 1);
        assert_eq!(summary.evidence_records, 1);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].capability_id, "image.resize");
        assert_eq!(evidence[0].source_type, "curated_catalog");
        assert_eq!(evidence[0].inference_method, "curated");
        assert_eq!(evidence[0].confidence, 0.75);

        Ok(())
    }

    #[test]
    fn seeded_preview_ocr_mapping_materializes_curated_evidence() -> DatabaseResult<()> {
        let repository = Repository::open_in_memory()?;
        seed_initial_data(&repository)?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;
        let evidence = repository.list_capability_evidence("detected-preview")?;
        let preview_ocr = evidence
            .iter()
            .find(|record| record.capability_id == "image.ocr")
            .expect("Preview OCR catalog mapping should be materialized as evidence");

        assert_eq!(summary.curated_records, 5);
        assert_eq!(preview_ocr.source_type, "curated_catalog");
        assert_eq!(
            preview_ocr.source_reference,
            "application_capabilities:macos-preview:image.ocr"
        );
        assert_eq!(preview_ocr.inference_method, "curated");
        assert_eq!(preview_ocr.confidence, 0.85);

        Ok(())
    }

    #[test]
    fn unmatched_application_receives_no_curated_evidence() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize"])?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview"))?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.resize".to_string(),
            confidence: 0.75,
        })?;
        repository.upsert_detected_application(&detected_application(
            "detected-unknown",
            "Unknown",
            None,
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(summary.evidence_records, 0);
        assert!(repository
            .list_capability_evidence("detected-unknown")?
            .is_empty());

        Ok(())
    }

    #[test]
    fn strong_documentation_rule_creates_capability_evidence() -> DatabaseResult<()> {
        let root = unique_test_directory("strong-doc-rule");
        let doc_path = root.join("help.html");
        fs::write(
            &doc_path,
            "<html><body>Compress video files to reduce video file size.</body></html>",
        )
        .expect("documentation fixture should be written");
        let repository = repository_with_capabilities(&["video.compress"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-video-tool",
            "Unknown",
            None,
        ))?;
        repository.upsert_documentation_source(&documentation_source(
            "docs-video",
            "detected-video-tool",
            "local_html",
            doc_path.to_string_lossy().as_ref(),
            None,
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;
        let evidence = repository.list_capability_evidence("detected-video-tool")?;

        assert_eq!(summary.evidence_records, 1);
        assert_eq!(evidence[0].capability_id, "video.compress");
        assert_eq!(evidence[0].source_type, "local_html");
        assert_eq!(evidence[0].inference_method, "documentation_rule");
        assert_eq!(evidence[0].confidence, DOCUMENTATION_RULE_CONFIDENCE);

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn weak_documentation_does_not_create_pdf_operation_evidence() -> DatabaseResult<()> {
        let root = unique_test_directory("weak-doc-rule");
        let doc_path = root.join("help.html");
        fs::write(
            &doc_path,
            "<html><body>This application supports PDF documents.</body></html>",
        )
        .expect("documentation fixture should be written");
        let repository = repository_with_capabilities(&["pdf.merge", "pdf.split"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-viewer",
            "PDF Viewer",
            None,
        ))?;
        repository.upsert_documentation_source(&documentation_source(
            "docs-pdf",
            "detected-pdf-viewer",
            "local_html",
            doc_path.to_string_lossy().as_ref(),
            None,
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(summary.evidence_records, 0);
        assert!(repository
            .list_capability_evidence("detected-pdf-viewer")?
            .is_empty());

        remove_test_directory(&root);

        Ok(())
    }

    #[test]
    fn metadata_document_type_alone_does_not_infer_operation_capability() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["pdf.merge", "pdf.split"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-pdf-support",
            "PDF Support",
            None,
        ))?;
        repository.upsert_application_metadata(&application_metadata(
            "metadata-pdf-support",
            "detected-pdf-support",
            "info_plist",
            "CFBundleDocumentTypes.000.LSItemContentTypes.000",
            "com.adobe.pdf",
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(summary.evidence_records, 0);
        assert!(repository
            .list_capability_evidence("detected-pdf-support")?
            .is_empty());

        Ok(())
    }

    #[test]
    fn strong_metadata_service_rule_creates_evidence() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["files.archive"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-archiver",
            "Unknown",
            None,
        ))?;
        repository.upsert_application_metadata(&application_metadata(
            "metadata-archive-service",
            "detected-archiver",
            "info_plist",
            "NSServices.000.NSMenuItem.default",
            "Compress Selected Files",
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;
        let evidence = repository.list_capability_evidence("detected-archiver")?;

        assert_eq!(summary.evidence_records, 1);
        assert_eq!(evidence[0].capability_id, "files.archive");
        assert_eq!(evidence[0].source_type, "info_plist");
        assert_eq!(
            evidence[0].source_reference,
            "NSServices.000.NSMenuItem.default"
        );
        assert_eq!(evidence[0].inference_method, "metadata_rule");

        Ok(())
    }

    #[test]
    fn application_name_alone_does_not_infer_capability() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["video.compress"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-video-compressor-pro",
            "Video Compressor Pro",
            None,
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(summary.evidence_records, 0);
        assert!(repository
            .list_capability_evidence("detected-video-compressor-pro")?
            .is_empty());

        Ok(())
    }

    #[test]
    fn repeated_resolution_updates_without_uncontrolled_duplicates() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize"])?;
        repository.upsert_application(&catalog_application("macos-preview", "Preview"))?;
        repository.upsert_application_capability(&ApplicationCapabilityRecord {
            application_id: "macos-preview".to_string(),
            capability_id: "image.resize".to_string(),
            confidence: 0.75,
        })?;
        repository.upsert_detected_application(&detected_application(
            "detected-preview",
            "Preview",
            Some("macos-preview"),
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let first_summary = resolve_detected_application_capabilities(&repository, &applications)?;
        let second_summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(first_summary, second_summary);
        assert_eq!(repository.count_capability_evidence()?, 1);

        Ok(())
    }

    #[test]
    fn resolver_persists_only_known_capabilities() -> DatabaseResult<()> {
        let repository = repository_with_capabilities(&["image.resize"])?;
        repository.upsert_detected_application(&detected_application(
            "detected-archiver",
            "Unknown",
            None,
        ))?;
        repository.upsert_application_metadata(&application_metadata(
            "metadata-archive-service",
            "detected-archiver",
            "info_plist",
            "NSServices.000.NSMenuItem.default",
            "Compress Selected Files",
        ))?;
        let applications = repository.list_persisted_detected_applications()?;

        let summary = resolve_detected_application_capabilities(&repository, &applications)?;

        assert_eq!(summary.evidence_records, 0);
        assert_eq!(repository.count_capability_evidence()?, 0);

        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_macos_capability_resolution_smoke() -> DatabaseResult<()> {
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
        let summary =
            resolve_detected_application_capabilities(&repository, &persisted_applications)?;

        eprintln!(
            "capability resolver considered {} applications; {} applications have evidence; {} total evidence records",
            summary.detected_applications_considered,
            summary.applications_with_evidence,
            summary.evidence_records
        );
        eprintln!(
            "evidence by method: curated={}, metadata_rule={}, documentation_rule={}",
            count_evidence_by_method(&repository, &persisted_applications, "curated")?,
            count_evidence_by_method(&repository, &persisted_applications, "metadata_rule")?,
            count_evidence_by_method(&repository, &persisted_applications, "documentation_rule")?
        );
        eprintln!(
            "capability evidence samples: {}",
            capability_evidence_samples(&repository, &persisted_applications).join(", ")
        );
        eprintln!(
            "ambiguous metadata not inferred samples: {}",
            ambiguous_metadata_without_evidence_samples(&repository, &persisted_applications)
                .join(", ")
        );

        assert!(summary.detected_applications_considered > 0);
        assert!(summary.applications_with_evidence > 0);
        assert!(summary.evidence_records > 0);

        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn count_evidence_by_method(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
        method: &str,
    ) -> DatabaseResult<usize> {
        let mut count = 0;

        for application in applications {
            count += repository
                .list_capability_evidence(&application.detected_application.id)?
                .iter()
                .filter(|evidence| evidence.inference_method == method)
                .count();
        }

        Ok(count)
    }

    #[cfg(target_os = "macos")]
    fn capability_evidence_samples(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
    ) -> Vec<String> {
        applications
            .iter()
            .filter_map(|application| {
                let evidence = repository
                    .list_capability_evidence(&application.detected_application.id)
                    .ok()?;
                let evidence = evidence.first()?;

                Some(format!(
                    "{} -> {} via {} ({})",
                    application.detected_application.name,
                    evidence.capability_id,
                    evidence.inference_method,
                    evidence.source_type
                ))
            })
            .take(8)
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn ambiguous_metadata_without_evidence_samples(
        repository: &Repository,
        applications: &[PersistedDetectedApplicationRecord],
    ) -> Vec<String> {
        applications
            .iter()
            .filter_map(|application| {
                let metadata = repository
                    .list_application_metadata(&application.detected_application.id)
                    .ok()?;
                let has_document_metadata = metadata
                    .iter()
                    .any(|metadata| metadata.metadata_key.contains("DocumentTypes"));
                let evidence = repository
                    .list_capability_evidence(&application.detected_application.id)
                    .ok()?;

                if has_document_metadata && evidence.is_empty() {
                    Some(application.detected_application.name.clone())
                } else {
                    None
                }
            })
            .take(5)
            .collect()
    }

    fn repository_with_capabilities(capability_ids: &[&str]) -> DatabaseResult<Repository> {
        let repository = Repository::open_in_memory()?;

        for capability_id in capability_ids {
            repository.upsert_capability(&CapabilityRecord {
                id: capability_id.to_string(),
                name: capability_id.to_string(),
                description: format!("Test capability {capability_id}."),
            })?;
        }

        Ok(repository)
    }

    fn catalog_application(id: &str, name: &str) -> ApplicationRecord {
        ApplicationRecord {
            id: id.to_string(),
            identifier: None,
            name: name.to_string(),
            platform: "macos".to_string(),
            is_system: true,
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
            identifier: None,
            match_method: if application_id.is_some() {
                "identifier".to_string()
            } else {
                "unmatched".to_string()
            },
            name: name.to_string(),
            path: format!("/Applications/{name}.app"),
            version: None,
            platform: "macos".to_string(),
            detected_at: "2026-08-08T12:00:00Z".to_string(),
        }
    }

    fn application_metadata(
        id: &str,
        detected_application_id: &str,
        source_type: &str,
        metadata_key: &str,
        metadata_value: &str,
    ) -> ApplicationMetadataRecord {
        ApplicationMetadataRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            source_type: source_type.to_string(),
            metadata_key: metadata_key.to_string(),
            metadata_value: metadata_value.to_string(),
            collected_at: "2026-08-08T12:00:00Z".to_string(),
        }
    }

    fn documentation_source(
        id: &str,
        detected_application_id: &str,
        source_type: &str,
        source_reference: &str,
        title: Option<&str>,
    ) -> DocumentationSourceRecord {
        DocumentationSourceRecord {
            id: id.to_string(),
            detected_application_id: detected_application_id.to_string(),
            source_type: source_type.to_string(),
            source_reference: source_reference.to_string(),
            title: title.map(str::to_string),
            collected_at: "2026-08-08T12:00:00Z".to_string(),
        }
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
