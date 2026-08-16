// File overview: Collects macOS Automator action declarations (the OS's own machine-readable
// description of user-performable operations) and their localized strings.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

use super::ScanWarningSummary;

const ACTION_EXTENSION: &str = "action";

/// One `.action` bundle's declared capability, in canonical (English/base)
/// form plus an optional single additional locale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutomatorAction {
    pub bundle_path: PathBuf,
    pub name: String,
    pub description: String,
    /// Raw `AMApplication` value. Apple declares this as either a single
    /// string or an array of strings, so this is always normalized to a
    /// list; `["System"]` means the action is a generic OS operation rather
    /// than one performed by a specific launchable application.
    pub application: Vec<String>,
    pub category: Option<String>,
    pub keywords: Vec<String>,
    pub accepts_types: Vec<String>,
    pub provides_types: Vec<String>,
    pub localized: Option<AutomatorLocalizedText>,
}

/// The same fields as `AutomatorAction`, resolved against one additional
/// locale. Only the fields actually found in the OS's localization data are
/// populated -- a locale can translate the name without translating every
/// keyword.
#[derive(Clone, Debug, PartialEq)]
pub struct AutomatorLocalizedText {
    pub locale: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub keywords: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutomatorActionCollectionReport {
    pub actions: Vec<AutomatorAction>,
    pub warnings: ScanWarningSummary,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MacOsAutomatorActionCollector;

impl MacOsAutomatorActionCollector {
    /// Enumerates every `.action` bundle under the system, local, and
    /// per-user Automator directories and reads its declared capability.
    /// `additional_locale` is resolved per bundle against whatever locale
    /// keys that bundle actually ships (which vary bundle to bundle); pass
    /// `None` to collect canonical strings only.
    pub fn collect_all(&self, additional_locale: Option<&str>) -> AutomatorActionCollectionReport {
        self.collect_from_locations(&automator_action_locations(), additional_locale)
    }

    fn collect_from_locations(
        &self,
        directories: &[PathBuf],
        additional_locale: Option<&str>,
    ) -> AutomatorActionCollectionReport {
        let mut warnings = ScanWarningSummary::default();
        let bundle_paths = scan_action_bundles(directories, &mut warnings);

        let actions = bundle_paths
            .iter()
            .filter_map(|bundle_path| {
                self.collect_bundle(bundle_path, additional_locale, &mut warnings)
            })
            .collect();

        AutomatorActionCollectionReport { actions, warnings }
    }

    fn collect_bundle(
        &self,
        bundle_path: &Path,
        additional_locale: Option<&str>,
        warnings: &mut ScanWarningSummary,
    ) -> Option<AutomatorAction> {
        let info_plist_path = bundle_path.join("Contents").join("Info.plist");
        let dictionary = match Value::from_file(&info_plist_path) {
            Ok(value) => value.as_dictionary().cloned(),
            Err(_) => None,
        };

        let Some(dictionary) = dictionary else {
            warnings.unavailable_metadata += 1;
            return None;
        };

        let Some(name) = string_value(&dictionary, "AMName") else {
            warnings.malformed_entries += 1;
            return None;
        };

        let description = dictionary
            .get("AMDescription")
            .and_then(Value::as_dictionary)
            .and_then(|summary| string_value(summary, "AMDSummary"))
            .unwrap_or_default();
        let application = string_list_value(&dictionary, "AMApplication");
        let category = string_value(&dictionary, "AMCategory");
        let keywords = string_list_value(&dictionary, "AMKeywords");
        let accepts_types = nested_types(&dictionary, "AMAccepts");
        let provides_types = nested_types(&dictionary, "AMProvides");
        let localized = additional_locale
            .and_then(|locale| collect_localization(bundle_path, locale, &keywords));

        Some(AutomatorAction {
            bundle_path: bundle_path.to_path_buf(),
            name,
            description,
            application,
            category,
            keywords,
            accepts_types,
            provides_types,
            localized,
        })
    }
}

/// Reads the locale the OS currently reports for the user, e.g. `"uk_UA"`.
/// Read at runtime rather than assumed: per AGENTS.md §26.1 the app does not
/// hardcode a list of languages to collect.
#[cfg(target_os = "macos")]
pub fn current_os_locale() -> Option<String> {
    let output = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let value = String::from_utf8(output.stdout).ok()?;
    let trimmed = value.trim();

    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn current_os_locale() -> Option<String> {
    None
}

fn automator_action_locations() -> Vec<PathBuf> {
    let mut locations = vec![
        PathBuf::from("/System/Library/Automator"),
        PathBuf::from("/Library/Automator"),
    ];

    if let Some(home_directory) = std::env::var_os("HOME") {
        locations.push(
            PathBuf::from(home_directory)
                .join("Library")
                .join("Automator"),
        );
    }

    locations
}

fn scan_action_bundles(directories: &[PathBuf], warnings: &mut ScanWarningSummary) -> Vec<PathBuf> {
    let mut seen_paths = HashSet::new();
    let mut bundle_paths = Vec::new();

    for directory in directories {
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(_) => {
                if directory.exists() {
                    warnings.inaccessible_locations += 1;
                }

                continue;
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

            if !is_action_bundle(&path) {
                continue;
            }

            let stable_path = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());

            if seen_paths.insert(stable_path) {
                bundle_paths.push(path);
            }
        }
    }

    bundle_paths.sort();
    bundle_paths
}

/// Matches `.action` bundles only. `.caction` (internal type-conversion
/// glue) and `.definition` bundles are not user-performable operations.
fn is_action_bundle(path: &Path) -> bool {
    path.is_dir()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case(ACTION_EXTENSION))
}

fn nested_types(dictionary: &Dictionary, key: &str) -> Vec<String> {
    dictionary
        .get(key)
        .and_then(Value::as_dictionary)
        .and_then(|nested| nested.get("Types"))
        .map(strings_from_value)
        .unwrap_or_default()
}

fn string_list_value(dictionary: &Dictionary, key: &str) -> Vec<String> {
    dictionary
        .get(key)
        .map(strings_from_value)
        .unwrap_or_default()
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

fn string_value(dictionary: &Dictionary, key: &str) -> Option<String> {
    dictionary
        .get(key)
        .and_then(Value::as_string)
        .and_then(trimmed_string)
}

fn trimmed_string(value: &str) -> Option<String> {
    let value = value.trim();

    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Modern macOS bundles ship a single `Contents/Resources/InfoPlist.loctable`
/// (a dict keyed by locale) instead of populated per-locale `.lproj`
/// directories. Older bundles may still use the classic
/// `<locale>.lproj/InfoPlist.strings` layout, so that is tried as a fallback.
fn collect_localization(
    bundle_path: &Path,
    requested_locale: &str,
    base_keywords: &[String],
) -> Option<AutomatorLocalizedText> {
    let candidates = locale_candidates(requested_locale);
    let resources_path = bundle_path.join("Contents").join("Resources");

    collect_localization_from_loctable(&resources_path, &candidates, base_keywords)
        .or_else(|| collect_localization_from_lproj(&resources_path, &candidates))
}

fn collect_localization_from_loctable(
    resources_path: &Path,
    candidates: &[String],
    base_keywords: &[String],
) -> Option<AutomatorLocalizedText> {
    let loctable = Value::from_file(resources_path.join("InfoPlist.loctable")).ok()?;
    let loctable_dictionary = loctable.as_dictionary()?;

    for candidate in candidates {
        let Some(locale_dictionary) = loctable_dictionary
            .get(candidate)
            .and_then(Value::as_dictionary)
        else {
            continue;
        };

        let name = string_value(locale_dictionary, "AMName");
        let description = string_value(locale_dictionary, "AMDSummary");
        let keywords = base_keywords
            .iter()
            .filter_map(|keyword| string_value(locale_dictionary, keyword))
            .collect::<Vec<_>>();

        if name.is_some() || description.is_some() || !keywords.is_empty() {
            return Some(AutomatorLocalizedText {
                locale: candidate.clone(),
                name,
                description,
                keywords,
            });
        }
    }

    None
}

fn collect_localization_from_lproj(
    resources_path: &Path,
    candidates: &[String],
) -> Option<AutomatorLocalizedText> {
    for candidate in candidates {
        let strings_path = resources_path
            .join(format!("{candidate}.lproj"))
            .join("InfoPlist.strings");
        let Ok(value) = Value::from_file(&strings_path) else {
            continue;
        };
        let Some(dictionary) = value.as_dictionary() else {
            continue;
        };

        let name = string_value(dictionary, "AMName");
        let description = string_value(dictionary, "AMDSummary");

        if name.is_some() || description.is_some() {
            return Some(AutomatorLocalizedText {
                locale: candidate.clone(),
                name,
                description,
                keywords: Vec::new(),
            });
        }
    }

    None
}

/// BCP-47-ish fallback: try the exact locale the OS reported, then its
/// primary language subtag (`"uk_UA"` -> `"uk"`). This is algorithmic, not a
/// table of expected languages -- it works for whatever locale the OS
/// reports, matched against whatever locale keys the bundle actually ships.
fn locale_candidates(locale: &str) -> Vec<String> {
    let mut candidates = vec![locale.to_string()];

    if let Some(index) = locale.find(['_', '-']) {
        let primary = &locale[..index];

        if !primary.is_empty() && !candidates.iter().any(|candidate| candidate == primary) {
            candidates.push(primary.to_string());
        }
    }

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_bundle_detection_excludes_caction_and_definition() {
        let root = unique_test_directory("bundle-detection");
        let action_path = root.join("Take Screenshot.action");
        let caction_path = root.join("Convert Image.caction");
        let definition_path = root.join("Something.definition");

        fs::create_dir_all(&action_path).expect("action fixture should be created");
        fs::create_dir_all(&caction_path).expect("caction fixture should be created");
        fs::create_dir_all(&definition_path).expect("definition fixture should be created");

        assert!(is_action_bundle(&action_path));
        assert!(!is_action_bundle(&caction_path));
        assert!(!is_action_bundle(&definition_path));

        remove_test_directory(&root);
    }

    #[test]
    fn collector_reads_canonical_fields_including_array_valued_application() {
        let root = unique_test_directory("canonical-fields");
        let action_path = root.join("Split PDF.action");

        write_action_bundle(
            &action_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>AMName</key>
  <string>Split PDF</string>
  <key>AMDescription</key>
  <dict>
    <key>AMDSummary</key>
    <string>This action splits a PDF document.</string>
  </dict>
  <key>AMApplication</key>
  <array>
    <string>Preview</string>
    <string>Automator</string>
  </array>
  <key>AMCategory</key>
  <string>AMCategoryPDFs</string>
  <key>AMKeywords</key>
  <array>
    <string>PDF</string>
    <string>Split</string>
  </array>
  <key>AMAccepts</key>
  <dict>
    <key>Types</key>
    <array>
      <string>com.adobe.pdf</string>
    </array>
  </dict>
  <key>AMProvides</key>
  <dict>
    <key>Types</key>
    <array>
      <string>com.adobe.pdf</string>
    </array>
  </dict>
</dict>
</plist>
"#,
        );

        let report =
            MacOsAutomatorActionCollector.collect_from_locations(std::slice::from_ref(&root), None);
        let action = report
            .actions
            .iter()
            .find(|action| action.bundle_path == action_path)
            .expect("fixture action should be collected");

        assert_eq!(action.name, "Split PDF");
        assert_eq!(action.description, "This action splits a PDF document.");
        assert_eq!(action.application, vec!["Preview", "Automator"]);
        assert_eq!(action.category.as_deref(), Some("AMCategoryPDFs"));
        assert_eq!(action.keywords, vec!["PDF", "Split"]);
        assert_eq!(action.accepts_types, vec!["com.adobe.pdf"]);
        assert_eq!(action.provides_types, vec!["com.adobe.pdf"]);
        assert!(action.localized.is_none());

        remove_test_directory(&root);
    }

    #[test]
    fn collector_reads_string_valued_application() {
        let root = unique_test_directory("string-application");
        let action_path = root.join("Take Screenshot.action");

        write_action_bundle(
            &action_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>AMName</key>
  <string>Take Screenshot</string>
  <key>AMApplication</key>
  <string>System</string>
</dict>
</plist>
"#,
        );

        let report =
            MacOsAutomatorActionCollector.collect_from_locations(std::slice::from_ref(&root), None);
        let action = report
            .actions
            .iter()
            .find(|action| action.bundle_path == action_path)
            .expect("fixture action should be collected");

        assert_eq!(action.application, vec!["System"]);

        remove_test_directory(&root);
    }

    #[test]
    fn collector_resolves_loctable_localization_with_region_fallback() {
        let root = unique_test_directory("loctable-localization");
        let action_path = root.join("Take Screenshot.action");

        write_action_bundle(
            &action_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>AMName</key>
  <string>Take Screenshot</string>
  <key>AMDescription</key>
  <dict>
    <key>AMDSummary</key>
    <string>This action takes a screenshot.</string>
  </dict>
  <key>AMKeywords</key>
  <array>
    <string>Image</string>
    <string>Photo</string>
  </array>
</dict>
</plist>
"#,
        );

        fs::create_dir_all(action_path.join("Contents").join("Resources"))
            .expect("resources directory should be created");
        fs::write(
            action_path
                .join("Contents")
                .join("Resources")
                .join("InfoPlist.loctable"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>uk</key>
  <dict>
    <key>AMName</key>
    <string>Зробити знімок екрана</string>
    <key>AMDSummary</key>
    <string>Ця дія створює знімок екрана.</string>
    <key>Image</key>
    <string>Зображення</string>
  </dict>
</dict>
</plist>
"#,
        )
        .expect("loctable fixture should be written");

        let report = MacOsAutomatorActionCollector
            .collect_from_locations(std::slice::from_ref(&root), Some("uk_UA"));
        let action = report
            .actions
            .iter()
            .find(|action| action.bundle_path == action_path)
            .expect("fixture action should be collected");
        let localized = action
            .localized
            .as_ref()
            .expect("uk_UA should resolve to the uk loctable entry");

        assert_eq!(localized.locale, "uk");
        assert_eq!(localized.name.as_deref(), Some("Зробити знімок екрана"));
        assert_eq!(
            localized.description.as_deref(),
            Some("Ця дія створює знімок екрана.")
        );
        assert_eq!(localized.keywords, vec!["Зображення"]);

        remove_test_directory(&root);
    }

    #[test]
    fn collector_returns_none_localization_when_locale_is_absent() {
        let root = unique_test_directory("missing-localization");
        let action_path = root.join("Take Screenshot.action");

        write_action_bundle(
            &action_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>AMName</key>
  <string>Take Screenshot</string>
</dict>
</plist>
"#,
        );

        let report = MacOsAutomatorActionCollector
            .collect_from_locations(std::slice::from_ref(&root), Some("xx_YY"));
        let action = report
            .actions
            .iter()
            .find(|action| action.bundle_path == action_path)
            .expect("fixture action should be collected");

        assert!(action.localized.is_none());

        remove_test_directory(&root);
    }

    #[test]
    fn malformed_action_without_am_name_is_skipped() {
        let root = unique_test_directory("malformed-action");
        let action_path = root.join("Broken.action");

        write_action_bundle(
            &action_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>AMCategory</key>
  <string>AMCategoryUtilities</string>
</dict>
</plist>
"#,
        );

        let report =
            MacOsAutomatorActionCollector.collect_from_locations(std::slice::from_ref(&root), None);

        assert!(!report
            .actions
            .iter()
            .any(|action| action.bundle_path == action_path));

        remove_test_directory(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_collector_reads_real_system_automator_actions() {
        let locale = current_os_locale();
        let report = MacOsAutomatorActionCollector.collect_all(locale.as_deref());

        eprintln!(
            "macOS Automator scan discovered {} actions (OS locale: {:?}); warnings: {:?}",
            report.actions.len(),
            locale,
            report.warnings
        );

        assert!(!report.actions.is_empty());

        let system_only = report
            .actions
            .iter()
            .filter(|action| action.application == vec!["System".to_string()])
            .count();
        let concrete_application = report
            .actions
            .iter()
            .filter(|action| {
                action
                    .application
                    .iter()
                    .any(|application| application != "System")
            })
            .count();
        let localized_count = report
            .actions
            .iter()
            .filter(|action| action.localized.is_some())
            .count();
        let distinct_uti_types: HashSet<&str> = report
            .actions
            .iter()
            .flat_map(|action| {
                action
                    .accepts_types
                    .iter()
                    .chain(action.provides_types.iter())
            })
            .map(String::as_str)
            .collect();

        eprintln!(
            "AMApplication == [\"System\"]: {system_only}; names a concrete application: {concrete_application}; localized to {:?}: {localized_count}; distinct UTI types: {}",
            locale,
            distinct_uti_types.len()
        );
    }

    #[test]
    fn locale_candidates_falls_back_to_primary_subtag() {
        assert_eq!(locale_candidates("uk_UA"), vec!["uk_UA", "uk"]);
        assert_eq!(locale_candidates("uk"), vec!["uk"]);
        assert_eq!(locale_candidates("zh-Hant"), vec!["zh-Hant", "zh"]);
    }

    fn write_action_bundle(action_path: &Path, info_plist: &str) {
        let contents_path = action_path.join("Contents");

        fs::create_dir_all(&contents_path).expect("fixture action Contents should be created");
        fs::write(contents_path.join("Info.plist"), info_plist)
            .expect("fixture Info.plist should be written");
    }

    fn unique_test_directory(label: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after UNIX epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "local-tool-recommender-automator-{label}-{}-{timestamp}",
            std::process::id()
        ));

        fs::create_dir_all(&path).expect("fixture root should be created");

        path
    }

    fn remove_test_directory(path: &Path) {
        fs::remove_dir_all(path).expect("fixture root should be removed");
    }
}
