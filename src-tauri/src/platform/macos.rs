// File overview: Implements macOS application discovery and system tool detection.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

use super::{
    ApplicationDiscoveryReport, DiscoveredApplication, LaunchTarget, OsInfo, PlatformAdapter,
    PlatformKind, PlatformResult, ScanWarningSummary,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct MacOsPlatformAdapter;

const PLATFORM_ID: &str = "macos";
const MAX_SCAN_DEPTH: usize = 2;

impl PlatformAdapter for MacOsPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Macos
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }

    fn discover_applications_with_warnings(&self) -> PlatformResult<ApplicationDiscoveryReport> {
        Ok(scan_application_directories_with_warnings(
            &application_locations(),
        ))
    }
}

fn application_locations() -> Vec<PathBuf> {
    let mut locations = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
        PathBuf::from("/System/Library/CoreServices/Applications"),
    ];

    if let Some(home_directory) = std::env::var_os("HOME") {
        locations.push(PathBuf::from(home_directory).join("Applications"));
    }

    locations
}

#[cfg(test)]
fn scan_application_directories(directories: &[PathBuf]) -> Vec<DiscoveredApplication> {
    scan_application_directories_with_warnings(directories).applications
}

fn scan_application_directories_with_warnings(
    directories: &[PathBuf],
) -> ApplicationDiscoveryReport {
    let mut applications = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut warnings = ScanWarningSummary::default();

    for directory in directories {
        scan_directory(
            directory,
            0,
            &mut seen_paths,
            &mut applications,
            &mut warnings,
        );
    }

    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });

    ApplicationDiscoveryReport::new(applications, warnings)
}

fn scan_directory(
    directory: &Path,
    depth: usize,
    seen_paths: &mut HashSet<PathBuf>,
    applications: &mut Vec<DiscoveredApplication>,
    warnings: &mut ScanWarningSummary,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => {
            warnings.inaccessible_locations += 1;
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

        if has_application_extension(&path) && !path.is_dir() {
            if path.exists() {
                warnings.malformed_entries += 1;
            } else {
                warnings.stale_paths += 1;
            }

            continue;
        }

        if is_application_bundle(&path) {
            let stable_path = stable_path_key(&path);

            if seen_paths.insert(stable_path) {
                applications.push(read_application_bundle(&path, warnings));
            }

            continue;
        }

        if depth < MAX_SCAN_DEPTH && path.is_dir() {
            scan_directory(&path, depth + 1, seen_paths, applications, warnings);
        }
    }
}

fn is_application_bundle(path: &Path) -> bool {
    path.is_dir() && has_application_extension(path)
}

fn has_application_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
}

fn read_application_bundle(
    bundle_path: &Path,
    warnings: &mut ScanWarningSummary,
) -> DiscoveredApplication {
    let info_plist = read_info_plist(bundle_path, warnings);
    let dictionary = info_plist.as_ref().and_then(Value::as_dictionary);
    let fallback_name = fallback_bundle_name(bundle_path);
    let name = dictionary
        .and_then(application_name_from_dictionary)
        .unwrap_or(fallback_name);
    let identifier =
        dictionary.and_then(|dictionary| string_value(dictionary, "CFBundleIdentifier"));
    let version = dictionary
        .and_then(|dictionary| string_value(dictionary, "CFBundleShortVersionString"))
        .or_else(|| dictionary.and_then(|dictionary| string_value(dictionary, "CFBundleVersion")));

    DiscoveredApplication {
        catalog_application_id: None,
        identifier,
        launch_target: LaunchTarget::ApplicationPath(bundle_path.to_path_buf()),
        name,
        path: bundle_path.to_path_buf(),
        platform: PLATFORM_ID.to_string(),
        version,
    }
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

fn application_name_from_dictionary(dictionary: &Dictionary) -> Option<String> {
    string_value(dictionary, "CFBundleDisplayName")
        .or_else(|| string_value(dictionary, "CFBundleName"))
}

fn string_value(dictionary: &Dictionary, key: &str) -> Option<String> {
    dictionary
        .get(key)
        .and_then(Value::as_string)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn fallback_bundle_name(bundle_path: &Path) -> String {
    bundle_path
        .file_stem()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("Unknown Application")
        .to_string()
}

fn stable_path_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_bundle_detection_requires_app_directory() {
        let root = unique_test_directory("bundle-detection");
        let app_path = root.join("Example.app");
        let file_path = root.join("NotAnApp.app");

        fs::create_dir_all(&app_path).expect("fixture app directory should be created");
        fs::write(&file_path, "").expect("fixture file should be created");

        assert!(is_application_bundle(&app_path));
        assert!(!is_application_bundle(&file_path));
        assert!(!is_application_bundle(&root.join("PlainFolder")));

        remove_test_directory(&root);
    }

    #[test]
    fn application_bundle_reads_basic_info_plist_fields() {
        let root = unique_test_directory("info-plist");
        let app_path = root.join("Fixture.app");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key>
  <string>Fixture App</string>
  <key>CFBundleIdentifier</key>
  <string>com.example.fixture</string>
  <key>CFBundleShortVersionString</key>
  <string>1.2.3</string>
</dict>
</plist>
"#,
        );

        let mut warnings = ScanWarningSummary::default();
        let application = read_application_bundle(&app_path, &mut warnings);

        assert_eq!(application.name, "Fixture App");
        assert_eq!(
            application.identifier.as_deref(),
            Some("com.example.fixture")
        );
        assert_eq!(application.version.as_deref(), Some("1.2.3"));
        assert_eq!(application.path, app_path);
        assert_eq!(application.platform, "macos");
        assert_eq!(
            application.launch_target,
            LaunchTarget::ApplicationPath(application.path.clone())
        );
        assert_eq!(warnings.total(), 0);

        remove_test_directory(&root);
    }

    #[test]
    fn application_bundle_falls_back_when_optional_info_is_missing() {
        let root = unique_test_directory("missing-info");
        let app_path = root.join("Fallback Name.app");

        fs::create_dir_all(app_path.join("Contents")).expect("fixture app should be created");

        let mut warnings = ScanWarningSummary::default();
        let application = read_application_bundle(&app_path, &mut warnings);

        assert_eq!(application.name, "Fallback Name");
        assert_eq!(application.identifier, None);
        assert_eq!(application.version, None);
        assert_eq!(warnings.unavailable_metadata, 1);

        remove_test_directory(&root);
    }

    #[test]
    fn application_directory_scan_sorts_and_deduplicates_results() {
        let root = unique_test_directory("directory-scan");
        let first_app = root.join("Beta.app");
        let nested_directory = root.join("Nested");
        let second_app = nested_directory.join("Alpha.app");

        write_app_bundle(
            &first_app,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>Beta</string></dict></plist>
"#,
        );
        write_app_bundle(
            &second_app,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>Alpha</string></dict></plist>
"#,
        );

        let applications = scan_application_directories(&[root.clone(), root.clone()]);

        assert_eq!(applications.len(), 2);
        assert_eq!(applications[0].name, "Alpha");
        assert_eq!(applications[1].name, "Beta");

        remove_test_directory(&root);
    }

    #[test]
    fn missing_optional_scan_directory_does_not_abort_macos_scan() {
        let root = unique_test_directory("missing-scan-location");
        let app_path = root.join("Valid.app");
        let missing_path = root.join("Missing");

        write_app_bundle(
            &app_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>Valid</string></dict></plist>
"#,
        );

        let report = scan_application_directories_with_warnings(&[missing_path, root.clone()]);

        assert_eq!(report.applications.len(), 1);
        assert_eq!(report.applications[0].name, "Valid");
        assert_eq!(report.warnings.inaccessible_locations, 1);

        remove_test_directory(&root);
    }

    #[test]
    fn malformed_app_like_entry_is_skipped_while_valid_bundle_remains() {
        let root = unique_test_directory("malformed-app-entry");
        let valid_app = root.join("Valid.app");
        let malformed_app_file = root.join("Broken.app");

        write_app_bundle(
            &valid_app,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>Valid</string></dict></plist>
"#,
        );
        fs::write(&malformed_app_file, "not a bundle")
            .expect("malformed app-like fixture should be written");

        let report = scan_application_directories_with_warnings(&[root.clone()]);

        assert_eq!(report.applications.len(), 1);
        assert_eq!(report.applications[0].name, "Valid");
        assert_eq!(report.warnings.malformed_entries, 1);

        remove_test_directory(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_adapter_discovers_real_application_bundles() {
        let applications = MacOsPlatformAdapter
            .discover_applications()
            .expect("macOS application scan should complete");

        eprintln!(
            "macOS application scan discovered {} applications",
            applications.len()
        );

        assert!(!applications.is_empty());
        assert!(applications.iter().all(|application| {
            application.platform == "macos" && is_application_bundle(&application.path)
        }));
        assert!(applications.iter().all(|application| {
            application.launch_target == LaunchTarget::ApplicationPath(application.path.clone())
        }));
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
