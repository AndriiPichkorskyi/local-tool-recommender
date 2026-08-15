// File overview: Extracts macOS application metadata and local documentation source references.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

use super::{
    LocalApplicationEvidence, LocalDocumentationSource, LocalMetadataItem, ScanWarningSummary,
};

const INFO_PLIST_SOURCE: &str = "info_plist";
const HELP_BOOK_SOURCE: &str = "macos_help_book";
const LOCAL_HTML_SOURCE: &str = "local_html";
const LOCAL_DOCUMENTATION_SOURCE: &str = "local_documentation";
const MAX_DOCUMENTATION_DEPTH: usize = 3;

#[derive(Clone, Copy, Debug, Default)]
pub struct MacOsApplicationEvidenceCollector;

impl MacOsApplicationEvidenceCollector {
    pub fn collect(&self, bundle_path: &Path) -> LocalApplicationEvidence {
        let mut evidence = LocalApplicationEvidence::default();

        if !bundle_path.exists() {
            evidence.warnings.stale_paths += 1;
            return evidence;
        }

        if !is_application_bundle(bundle_path) {
            evidence.warnings.malformed_entries += 1;
            return evidence;
        }

        let info_plist = read_info_plist(bundle_path, &mut evidence.warnings);
        let dictionary = info_plist.as_ref().and_then(Value::as_dictionary);

        evidence.metadata_readable = dictionary.is_some();

        if let Some(dictionary) = dictionary {
            collect_info_plist_metadata(dictionary, &mut evidence.metadata);
            collect_help_book_documentation(bundle_path, dictionary, &mut evidence);
        }

        collect_local_documentation(
            bundle_path,
            &mut evidence.documentation_sources,
            &mut evidence.warnings,
        );
        deduplicate_and_sort(&mut evidence);

        evidence
    }
}

fn is_application_bundle(path: &Path) -> bool {
    path.is_dir()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
}

fn read_info_plist(bundle_path: &Path, warnings: &mut ScanWarningSummary) -> Option<Value> {
    match Value::from_file(bundle_path.join("Contents").join("Info.plist")) {
        Ok(value) => Some(value),
        Err(_) => {
            warnings.unavailable_metadata += 1;
            None
        }
    }
}

fn collect_info_plist_metadata(dictionary: &Dictionary, metadata: &mut Vec<LocalMetadataItem>) {
    collect_string_metadata(metadata, dictionary, "CFBundleIdentifier");
    collect_string_metadata(metadata, dictionary, "CFBundleDisplayName");
    collect_string_metadata(metadata, dictionary, "CFBundleName");
    collect_string_metadata(metadata, dictionary, "CFBundleShortVersionString");
    collect_string_metadata(metadata, dictionary, "CFBundleVersion");
    collect_string_metadata(metadata, dictionary, "CFBundlePackageType");

    collect_document_types(metadata, dictionary);
    collect_type_declarations(metadata, dictionary, "UTExportedTypeDeclarations");
    collect_type_declarations(metadata, dictionary, "UTImportedTypeDeclarations");
    collect_url_schemes(metadata, dictionary);
    collect_services(metadata, dictionary);
    collect_usage_description_metadata(metadata, dictionary);
}

/// Usage-description keys directly identify what device capabilities (or
/// device-facing categories) an application declares it uses. This is free,
/// structured signal already present in Info.plist — e.g. an app that
/// declares `NSMicrophoneUsageDescription` is a strong deterministic
/// indicator of microphone-related functionality, without requiring Local
/// AI documentation analysis to infer it.
///
/// Apple defines dozens of `NS*UsageDescription` keys and vendors sometimes
/// ship their own non-standard or misspelled ones (e.g.
/// `NSRemovableVolumsUsageDescription`), so an enumerated list cannot be
/// kept correct. Match the naming convention instead of naming individual
/// keys.
fn collect_usage_description_metadata(
    metadata: &mut Vec<LocalMetadataItem>,
    dictionary: &Dictionary,
) {
    for (key, value) in dictionary {
        if !is_usage_description_key(key) {
            continue;
        }

        if let Some(value) = value
            .as_string()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            metadata.push(metadata_item(key, value));
        }
    }

    collect_string_metadata(metadata, dictionary, "LSApplicationCategoryType");
}

fn is_usage_description_key(key: &str) -> bool {
    key.starts_with("NS") && key.ends_with("UsageDescription")
}

fn collect_string_metadata(
    metadata: &mut Vec<LocalMetadataItem>,
    dictionary: &Dictionary,
    key: &str,
) {
    if let Some(value) = dictionary
        .get(key)
        .and_then(Value::as_string)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        metadata.push(metadata_item(key, value));
    }
}

fn collect_document_types(metadata: &mut Vec<LocalMetadataItem>, dictionary: &Dictionary) {
    let Some(document_types) = dictionary
        .get("CFBundleDocumentTypes")
        .and_then(Value::as_array)
    else {
        return;
    };

    for (type_index, value) in document_types.iter().enumerate() {
        let Some(document_type) = value.as_dictionary() else {
            continue;
        };

        collect_nested_string_metadata(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "CFBundleTypeName",
        );
        collect_nested_string_metadata(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "CFBundleTypeRole",
        );
        collect_nested_values(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "LSItemContentTypes",
        );
        collect_nested_values(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "CFBundleTypeExtensions",
        );
        collect_nested_values(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "CFBundleTypeMIMETypes",
        );
        collect_nested_values(
            metadata,
            document_type,
            "CFBundleDocumentTypes",
            type_index,
            "CFBundleTypeOSTypes",
        );
    }
}

fn collect_type_declarations(
    metadata: &mut Vec<LocalMetadataItem>,
    dictionary: &Dictionary,
    declaration_key: &str,
) {
    let Some(type_declarations) = dictionary.get(declaration_key).and_then(Value::as_array) else {
        return;
    };

    for (type_index, value) in type_declarations.iter().enumerate() {
        let Some(type_declaration) = value.as_dictionary() else {
            continue;
        };

        collect_nested_string_metadata(
            metadata,
            type_declaration,
            declaration_key,
            type_index,
            "UTTypeIdentifier",
        );
        collect_nested_string_metadata(
            metadata,
            type_declaration,
            declaration_key,
            type_index,
            "UTTypeDescription",
        );
        collect_nested_values(
            metadata,
            type_declaration,
            declaration_key,
            type_index,
            "UTTypeConformsTo",
        );

        let Some(tag_specification) = type_declaration
            .get("UTTypeTagSpecification")
            .and_then(Value::as_dictionary)
        else {
            continue;
        };

        collect_tag_specification_values(
            metadata,
            tag_specification,
            declaration_key,
            type_index,
            "public.filename-extension",
        );
        collect_tag_specification_values(
            metadata,
            tag_specification,
            declaration_key,
            type_index,
            "public.mime-type",
        );
    }
}

fn collect_url_schemes(metadata: &mut Vec<LocalMetadataItem>, dictionary: &Dictionary) {
    let Some(url_types) = dictionary.get("CFBundleURLTypes").and_then(Value::as_array) else {
        return;
    };

    for (type_index, value) in url_types.iter().enumerate() {
        let Some(url_type) = value.as_dictionary() else {
            continue;
        };

        collect_nested_string_metadata(
            metadata,
            url_type,
            "CFBundleURLTypes",
            type_index,
            "CFBundleURLName",
        );
        collect_nested_values(
            metadata,
            url_type,
            "CFBundleURLTypes",
            type_index,
            "CFBundleURLSchemes",
        );
    }
}

fn collect_services(metadata: &mut Vec<LocalMetadataItem>, dictionary: &Dictionary) {
    let Some(services) = dictionary.get("NSServices").and_then(Value::as_array) else {
        return;
    };

    for (service_index, value) in services.iter().enumerate() {
        let Some(service) = value.as_dictionary() else {
            continue;
        };

        collect_nested_string_metadata(metadata, service, "NSServices", service_index, "NSMessage");
        collect_nested_values(
            metadata,
            service,
            "NSServices",
            service_index,
            "NSSendTypes",
        );
        collect_nested_values(
            metadata,
            service,
            "NSServices",
            service_index,
            "NSSendFileTypes",
        );
        collect_nested_values(
            metadata,
            service,
            "NSServices",
            service_index,
            "NSReturnTypes",
        );

        let Some(menu_item) = service.get("NSMenuItem").and_then(Value::as_dictionary) else {
            continue;
        };

        for (menu_key, menu_value) in menu_item {
            let Some(menu_value) = menu_value
                .as_string()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };

            metadata.push(metadata_item(
                &format!("NSServices.{service_index:03}.NSMenuItem.{menu_key}"),
                menu_value,
            ));
        }
    }
}

fn collect_nested_string_metadata(
    metadata: &mut Vec<LocalMetadataItem>,
    dictionary: &Dictionary,
    root_key: &str,
    item_index: usize,
    nested_key: &str,
) {
    if let Some(value) = dictionary
        .get(nested_key)
        .and_then(Value::as_string)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        metadata.push(metadata_item(
            &format!("{root_key}.{item_index:03}.{nested_key}"),
            value,
        ));
    }
}

fn collect_nested_values(
    metadata: &mut Vec<LocalMetadataItem>,
    dictionary: &Dictionary,
    root_key: &str,
    item_index: usize,
    nested_key: &str,
) {
    let Some(value) = dictionary.get(nested_key) else {
        return;
    };

    for (value_index, value) in strings_from_value(value).iter().enumerate() {
        metadata.push(metadata_item(
            &format!("{root_key}.{item_index:03}.{nested_key}.{value_index:03}"),
            value,
        ));
    }
}

fn collect_tag_specification_values(
    metadata: &mut Vec<LocalMetadataItem>,
    tag_specification: &Dictionary,
    declaration_key: &str,
    type_index: usize,
    tag_key: &str,
) {
    let Some(value) = tag_specification.get(tag_key) else {
        return;
    };

    for (value_index, value) in strings_from_value(value).iter().enumerate() {
        metadata.push(metadata_item(
            &format!(
                "{declaration_key}.{type_index:03}.UTTypeTagSpecification.{tag_key}.{value_index:03}"
            ),
            value,
        ));
    }
}

fn strings_from_value(value: &Value) -> Vec<String> {
    if let Some(value) = value.as_string() {
        return trimmed_string(value).into_iter().collect();
    }

    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_string)
        .filter_map(trimmed_string)
        .collect()
}

fn trimmed_string(value: &str) -> Option<String> {
    let value = value.trim();

    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn metadata_item(key: &str, value: &str) -> LocalMetadataItem {
    LocalMetadataItem {
        source_type: INFO_PLIST_SOURCE.to_string(),
        metadata_key: key.to_string(),
        metadata_value: value.to_string(),
    }
}

fn collect_help_book_documentation(
    bundle_path: &Path,
    dictionary: &Dictionary,
    evidence: &mut LocalApplicationEvidence,
) {
    let help_book_folder = dictionary
        .get("CFBundleHelpBookFolder")
        .and_then(Value::as_string)
        .and_then(trimmed_string);
    let help_book_name = dictionary
        .get("CFBundleHelpBookName")
        .and_then(Value::as_string)
        .and_then(trimmed_string);

    if let Some(folder) = help_book_folder.as_deref() {
        evidence
            .metadata
            .push(metadata_item("CFBundleHelpBookFolder", folder));
    }

    if let Some(name) = help_book_name.as_deref() {
        evidence
            .metadata
            .push(metadata_item("CFBundleHelpBookName", name));
    }

    let Some(help_book_folder) = help_book_folder else {
        return;
    };

    let reference = resolve_help_book_reference(bundle_path, &help_book_folder)
        .unwrap_or_else(|| PathBuf::from(help_book_folder));

    evidence
        .documentation_sources
        .push(LocalDocumentationSource {
            source_type: HELP_BOOK_SOURCE.to_string(),
            source_reference: reference.to_string_lossy().to_string(),
            title: help_book_name,
        });
}

fn resolve_help_book_reference(bundle_path: &Path, help_book_folder: &str) -> Option<PathBuf> {
    let resources_path = resources_path(bundle_path);
    let direct_path = resources_path.join(help_book_folder);

    if direct_path.exists() {
        return Some(direct_path);
    }

    for localized_directory in localized_resource_directories(&resources_path) {
        let localized_help_path = localized_directory.join(help_book_folder);

        if localized_help_path.exists() {
            return Some(localized_help_path);
        }
    }

    None
}

fn collect_local_documentation(
    bundle_path: &Path,
    documentation_sources: &mut Vec<LocalDocumentationSource>,
    warnings: &mut ScanWarningSummary,
) {
    let resources_path = resources_path(bundle_path);

    collect_documentation_candidates(
        &resources_path,
        0,
        &mut HashSet::new(),
        documentation_sources,
        warnings,
    );
}

fn collect_documentation_candidates(
    directory: &Path,
    depth: usize,
    seen_paths: &mut HashSet<PathBuf>,
    documentation_sources: &mut Vec<LocalDocumentationSource>,
    warnings: &mut ScanWarningSummary,
) {
    if depth > MAX_DOCUMENTATION_DEPTH {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => {
            if directory.exists() {
                warnings.inaccessible_locations += 1;
            }

            return;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                warnings.skipped_entries += 1;
                continue;
            }
        };
        let path = entry.path();

        if path.is_dir() {
            if is_documentation_directory(&path) {
                push_documentation_source(
                    documentation_sources,
                    seen_paths,
                    LOCAL_DOCUMENTATION_SOURCE,
                    &path,
                );
            }

            collect_documentation_candidates(
                &path,
                depth + 1,
                seen_paths,
                documentation_sources,
                warnings,
            );
            continue;
        }

        if is_documentation_html_file(&path) {
            push_documentation_source(documentation_sources, seen_paths, LOCAL_HTML_SOURCE, &path);
        }
    }
}

fn push_documentation_source(
    documentation_sources: &mut Vec<LocalDocumentationSource>,
    seen_paths: &mut HashSet<PathBuf>,
    source_type: &str,
    path: &Path,
) {
    let stable_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    if !seen_paths.insert(stable_path.clone()) {
        return;
    }

    documentation_sources.push(LocalDocumentationSource {
        source_type: source_type.to_string(),
        source_reference: stable_path.to_string_lossy().to_string(),
        title: title_from_path(path),
    });
}

fn is_documentation_directory(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };

    contains_documentation_word(name)
}

fn is_documentation_html_file(path: &Path) -> bool {
    let has_html_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
        });

    has_html_extension
        && path.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(contains_documentation_word)
        })
}

fn contains_documentation_word(value: &str) -> bool {
    let value = value.to_ascii_lowercase();

    ["help", "documentation", "docs", "manual", "readme"]
        .iter()
        .any(|word| value.contains(word))
}

fn localized_resource_directories(resources_path: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(resources_path) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };

    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("lproj"))
        })
        .collect()
}

fn title_from_path(path: &Path) -> Option<String> {
    path.file_stem()
        .or_else(|| path.file_name())
        .and_then(|name| name.to_str())
        .and_then(trimmed_string)
}

fn resources_path(bundle_path: &Path) -> PathBuf {
    bundle_path.join("Contents").join("Resources")
}

fn deduplicate_and_sort(evidence: &mut LocalApplicationEvidence) {
    evidence.metadata.sort_by(|left, right| {
        left.source_type
            .cmp(&right.source_type)
            .then_with(|| left.metadata_key.cmp(&right.metadata_key))
            .then_with(|| left.metadata_value.cmp(&right.metadata_value))
    });
    evidence.metadata.dedup_by(|left, right| {
        left.source_type == right.source_type && left.metadata_key == right.metadata_key
    });

    evidence.documentation_sources.sort_by(|left, right| {
        left.source_type
            .cmp(&right.source_type)
            .then_with(|| left.source_reference.cmp(&right.source_reference))
    });
    evidence.documentation_sources.dedup_by(|left, right| {
        left.source_type == right.source_type && left.source_reference == right.source_reference
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_plist_parser_extracts_metadata_categories() {
        let root = unique_test_directory("metadata-categories");
        let app_path = root.join("Fixture.app");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key>
  <string>Fixture App</string>
  <key>CFBundleIdentifier</key>
  <string>com.example.fixture</string>
  <key>CFBundleShortVersionString</key>
  <string>1.2.3</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Portable Document</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>com.adobe.pdf</string>
      </array>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key>
      <string>com.example.fixture-document</string>
      <key>UTTypeDescription</key>
      <string>Fixture document</string>
      <key>UTTypeConformsTo</key>
      <array>
        <string>public.data</string>
      </array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key>
        <array>
          <string>fix</string>
        </array>
        <key>public.mime-type</key>
        <string>application/x-fixture</string>
      </dict>
    </dict>
  </array>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key>
      <string>Fixture URL</string>
      <key>CFBundleURLSchemes</key>
      <array>
        <string>fixture</string>
      </array>
    </dict>
  </array>
  <key>NSServices</key>
  <array>
    <dict>
      <key>NSMenuItem</key>
      <dict>
        <key>default</key>
        <string>Compress Selected Files</string>
      </dict>
      <key>NSMessage</key>
      <string>compressFiles</string>
      <key>NSSendTypes</key>
      <array>
        <string>public.file-url</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
"#,
        );

        let evidence = MacOsApplicationEvidenceCollector.collect(&app_path);

        assert!(evidence.metadata_readable);
        assert_eq!(evidence.warnings.total(), 0);
        assert_metadata(&evidence, "CFBundleIdentifier", "com.example.fixture");
        assert_metadata(&evidence, "CFBundleShortVersionString", "1.2.3");
        assert_metadata(
            &evidence,
            "CFBundleDocumentTypes.000.LSItemContentTypes.000",
            "com.adobe.pdf",
        );
        assert_metadata(
            &evidence,
            "UTExportedTypeDeclarations.000.UTTypeTagSpecification.public.mime-type.000",
            "application/x-fixture",
        );
        assert_metadata(
            &evidence,
            "CFBundleURLTypes.000.CFBundleURLSchemes.000",
            "fixture",
        );
        assert_metadata(
            &evidence,
            "NSServices.000.NSMenuItem.default",
            "Compress Selected Files",
        );
        assert_metadata(&evidence, "NSServices.000.NSMessage", "compressFiles");
        assert!(evidence
            .metadata
            .iter()
            .all(|metadata| metadata.source_type == "info_plist"));

        remove_test_directory(&root);
    }

    #[test]
    fn usage_description_and_category_metadata_is_collected() {
        let root = unique_test_directory("usage-descriptions");
        let app_path = root.join("VoiceMemos.app");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Voice Memos</string>
  <key>NSHumanReadableCopyright</key>
  <string>Copyright Example</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>Voice Memos uses the microphone to record audio.</string>
  <key>NSCameraUsageDescription</key>
  <string>Voice Memos uses the camera to attach photos.</string>
  <key>NSSpeechRecognitionUsageDescription</key>
  <string>Voice Memos uses speech recognition to transcribe recordings.</string>
  <key>NSDocumentsFolderUsageDescription</key>
  <string>Voice Memos uses the Documents folder to save recordings.</string>
  <key>NSAudioCaptureUsageDescription</key>
  <string>Voice Memos captures system audio for recording.</string>
  <key>NSFooUsageDescription</key>
  <string>An unrecognized but well-formed usage description key.</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.music</string>
</dict>
</plist>
"#,
        );

        let evidence = MacOsApplicationEvidenceCollector.collect(&app_path);

        assert_metadata(
            &evidence,
            "NSMicrophoneUsageDescription",
            "Voice Memos uses the microphone to record audio.",
        );
        assert_metadata(
            &evidence,
            "NSCameraUsageDescription",
            "Voice Memos uses the camera to attach photos.",
        );
        assert_metadata(
            &evidence,
            "NSSpeechRecognitionUsageDescription",
            "Voice Memos uses speech recognition to transcribe recordings.",
        );
        assert_metadata(
            &evidence,
            "NSDocumentsFolderUsageDescription",
            "Voice Memos uses the Documents folder to save recordings.",
        );
        assert_metadata(
            &evidence,
            "NSAudioCaptureUsageDescription",
            "Voice Memos captures system audio for recording.",
        );
        // The key list cannot be kept exhaustive (Apple defines many, and
        // vendors ship non-standard/misspelled ones), so collection must
        // match on the `NS*UsageDescription` naming convention rather than
        // an enumerated set of known keys.
        assert_metadata(
            &evidence,
            "NSFooUsageDescription",
            "An unrecognized but well-formed usage description key.",
        );
        assert_metadata(
            &evidence,
            "LSApplicationCategoryType",
            "public.app-category.music",
        );
        assert!(
            !evidence
                .metadata
                .iter()
                .any(|item| item.metadata_key == "NSHumanReadableCopyright"),
            "an NS-prefixed key that does not end in UsageDescription must not be swept up"
        );

        remove_test_directory(&root);
    }

    #[test]
    fn missing_optional_fields_do_not_fail_collection() {
        let root = unique_test_directory("missing-optional-fields");
        let app_path = root.join("Sparse.app");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Sparse</string>
</dict>
</plist>
"#,
        );

        let evidence = MacOsApplicationEvidenceCollector.collect(&app_path);

        assert!(evidence.metadata_readable);
        assert_eq!(evidence.warnings.total(), 0);
        assert_metadata(&evidence, "CFBundleName", "Sparse");
        assert!(evidence.documentation_sources.is_empty());

        remove_test_directory(&root);
    }

    #[test]
    fn invalid_or_missing_plist_does_not_crash_collection() {
        let root = unique_test_directory("invalid-plist");
        let invalid_app_path = root.join("Invalid.app");
        let missing_app_path = root.join("Missing.app");

        fs::create_dir_all(invalid_app_path.join("Contents"))
            .expect("invalid fixture should be created");
        fs::write(
            invalid_app_path.join("Contents").join("Info.plist"),
            "not a plist",
        )
        .expect("invalid plist should be written");
        fs::create_dir_all(missing_app_path.join("Contents"))
            .expect("missing fixture should be created");

        let invalid_evidence = MacOsApplicationEvidenceCollector.collect(&invalid_app_path);
        let missing_evidence = MacOsApplicationEvidenceCollector.collect(&missing_app_path);

        assert!(!invalid_evidence.metadata_readable);
        assert!(invalid_evidence.metadata.is_empty());
        assert_eq!(invalid_evidence.warnings.unavailable_metadata, 1);
        assert!(!missing_evidence.metadata_readable);
        assert!(missing_evidence.metadata.is_empty());
        assert_eq!(missing_evidence.warnings.unavailable_metadata, 1);

        remove_test_directory(&root);
    }

    #[test]
    fn stale_application_path_does_not_crash_collection() {
        let root = unique_test_directory("stale-app-path");
        let stale_app_path = root.join("Deleted.app");

        fs::create_dir_all(&stale_app_path).expect("stale fixture should be created");
        fs::remove_dir_all(&stale_app_path).expect("stale fixture should be removed");

        let evidence = MacOsApplicationEvidenceCollector.collect(&stale_app_path);

        assert!(!evidence.metadata_readable);
        assert!(evidence.metadata.is_empty());
        assert!(evidence.documentation_sources.is_empty());
        assert_eq!(evidence.warnings.stale_paths, 1);

        remove_test_directory(&root);
    }

    #[test]
    fn local_documentation_detection_preserves_sources() {
        let root = unique_test_directory("local-docs");
        let app_path = root.join("Documented.app");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Documented</string>
  <key>CFBundleHelpBookFolder</key>
  <string>Documented Help</string>
  <key>CFBundleHelpBookName</key>
  <string>Documented Help Book</string>
</dict>
</plist>
"#,
        );
        fs::create_dir_all(
            app_path
                .join("Contents")
                .join("Resources")
                .join("Documented Help"),
        )
        .expect("help book should be created");
        fs::create_dir_all(app_path.join("Contents").join("Resources").join("Docs"))
            .expect("docs directory should be created");
        fs::write(
            app_path
                .join("Contents")
                .join("Resources")
                .join("Docs")
                .join("index.html"),
            "<html><title>Docs</title></html>",
        )
        .expect("local docs html should be written");

        let evidence = MacOsApplicationEvidenceCollector.collect(&app_path);

        assert_metadata(&evidence, "CFBundleHelpBookFolder", "Documented Help");
        assert!(evidence.documentation_sources.iter().any(|source| {
            source.source_type == "macos_help_book"
                && source.title.as_deref() == Some("Documented Help Book")
        }));
        assert!(evidence
            .documentation_sources
            .iter()
            .any(|source| source.source_type == "local_html"
                && source.source_reference.ends_with("Docs/index.html")));

        remove_test_directory(&root);
    }

    fn assert_metadata(evidence: &LocalApplicationEvidence, key: &str, value: &str) {
        assert!(
            evidence.metadata.iter().any(|metadata| {
                metadata.metadata_key == key && metadata.metadata_value == value
            }),
            "expected metadata {key}={value:?}, got {:?}",
            evidence.metadata
        );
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
