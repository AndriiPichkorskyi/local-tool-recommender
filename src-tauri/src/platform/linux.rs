#[cfg(any(target_os = "linux", test))]
use std::collections::HashSet;
#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "linux", test))]
use super::LaunchTarget;
use super::{
    DiscoveredApplication, OsInfo, PlatformAdapter, PlatformError, PlatformKind, PlatformResult,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct LinuxPlatformAdapter;

const PLATFORM_ID: &str = "linux";
#[cfg(any(target_os = "linux", test))]
const MAX_DESKTOP_SCAN_DEPTH: usize = 2;

impl PlatformAdapter for LinuxPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Linux
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }

    fn discover_applications(&self) -> PlatformResult<Vec<DiscoveredApplication>> {
        scan_installed_applications()
    }
}

#[cfg(target_os = "linux")]
fn scan_installed_applications() -> PlatformResult<Vec<DiscoveredApplication>> {
    Ok(scan_desktop_directories(&desktop_entry_locations()))
}

#[cfg(not(target_os = "linux"))]
fn scan_installed_applications() -> PlatformResult<Vec<DiscoveredApplication>> {
    Err(PlatformError::not_implemented(
        PLATFORM_ID,
        "discover_applications",
    ))
}

#[cfg(target_os = "linux")]
fn desktop_entry_locations() -> Vec<PathBuf> {
    let mut locations = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];

    if let Some(home_directory) = std::env::var_os("HOME") {
        locations.push(
            PathBuf::from(home_directory)
                .join(".local")
                .join("share")
                .join("applications"),
        );
    }

    locations
}

#[cfg(any(target_os = "linux", test))]
fn scan_desktop_directories(directories: &[PathBuf]) -> Vec<DiscoveredApplication> {
    let mut applications = Vec::new();
    let mut seen_identifiers = HashSet::new();

    for directory in directories {
        scan_desktop_directory(
            directory,
            directory,
            0,
            &mut seen_identifiers,
            &mut applications,
        );
    }

    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });

    applications
}

#[cfg(any(target_os = "linux", test))]
fn scan_desktop_directory(
    base_directory: &Path,
    directory: &Path,
    depth: usize,
    seen_identifiers: &mut HashSet<String>,
    applications: &mut Vec<DiscoveredApplication>,
) {
    if depth > MAX_DESKTOP_SCAN_DEPTH {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();

        if path.is_dir() {
            scan_desktop_directory(
                base_directory,
                &path,
                depth + 1,
                seen_identifiers,
                applications,
            );
            continue;
        }

        if !is_desktop_file(&path) {
            continue;
        }

        let Some(application) = read_desktop_application(base_directory, &path) else {
            continue;
        };
        let Some(identifier) = application.identifier.as_ref() else {
            continue;
        };

        if seen_identifiers.insert(identifier.clone()) {
            applications.push(application);
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn read_desktop_application(base_directory: &Path, path: &Path) -> Option<DiscoveredApplication> {
    let contents = fs::read_to_string(path).ok()?;
    let entry = parse_desktop_entry(&contents)?;

    desktop_entry_to_application(base_directory, path, entry, try_exec_is_available)
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(any(target_os = "linux", test))]
struct DesktopEntry {
    exec: Option<String>,
    hidden: bool,
    name: String,
    no_display: bool,
    try_exec: Option<String>,
    type_name: Option<String>,
}

#[cfg(any(target_os = "linux", test))]
fn parse_desktop_entry(contents: &str) -> Option<DesktopEntry> {
    let mut in_desktop_entry = false;
    let mut saw_desktop_entry = false;
    let mut exec = None;
    let mut hidden = false;
    let mut name = None;
    let mut no_display = false;
    let mut try_exec = None;
    let mut type_name = None;

    for line in contents.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') {
            let section_name = &line[1..line.len() - 1];

            if section_name == "Desktop Entry" {
                in_desktop_entry = true;
                saw_desktop_entry = true;
                continue;
            }

            if saw_desktop_entry {
                break;
            }

            continue;
        }

        if !in_desktop_entry {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();

        match key {
            "Exec" => exec = non_empty_string(value),
            "Hidden" => hidden = desktop_bool(value),
            "Name" => name = non_empty_string(value),
            "NoDisplay" => no_display = desktop_bool(value),
            "TryExec" => try_exec = non_empty_string(value),
            "Type" => type_name = non_empty_string(value),
            _ => {}
        }
    }

    Some(DesktopEntry {
        exec,
        hidden,
        name: name?,
        no_display,
        try_exec,
        type_name,
    })
}

#[cfg(any(target_os = "linux", test))]
fn desktop_entry_to_application(
    base_directory: &Path,
    path: &Path,
    entry: DesktopEntry,
    try_exec_available: impl Fn(&str) -> bool,
) -> Option<DiscoveredApplication> {
    if entry
        .type_name
        .as_deref()
        .is_some_and(|value| value != "Application")
        || entry.hidden
        || entry.no_display
    {
        return None;
    }

    if let Some(try_exec) = entry.try_exec.as_deref() {
        if !try_exec_available(try_exec) {
            return None;
        }
    }

    let identifier = desktop_entry_identifier(base_directory, path)?;
    let launch_target = if entry.exec.is_some() {
        LaunchTarget::DesktopEntryPath(path.to_path_buf())
    } else {
        LaunchTarget::Unsupported("linux_desktop_entry_without_exec".to_string())
    };

    Some(DiscoveredApplication {
        catalog_application_id: None,
        identifier: Some(format!("linux.desktop:{identifier}")),
        launch_target,
        name: entry.name,
        path: path.to_path_buf(),
        platform: PLATFORM_ID.to_string(),
        version: None,
    })
}

#[cfg(any(target_os = "linux", test))]
fn desktop_entry_identifier(base_directory: &Path, path: &Path) -> Option<String> {
    let relative_path = path.strip_prefix(base_directory).unwrap_or(path);
    let identifier = relative_path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("-");

    non_empty_string(&identifier)
}

#[cfg(any(target_os = "linux", test))]
fn is_desktop_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("desktop"))
}

#[cfg(any(target_os = "linux", test))]
fn try_exec_is_available(value: &str) -> bool {
    let value = trim_quotes(value.trim());

    if value.is_empty() {
        return false;
    }

    if value.contains('/') {
        return Path::new(value).exists();
    }

    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|path| path.join(value).exists()))
        .unwrap_or(false)
}

#[cfg(any(target_os = "linux", test))]
fn trim_quotes(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value)
}

#[cfg(any(target_os = "linux", test))]
fn desktop_bool(value: &str) -> bool {
    value.eq_ignore_ascii_case("true")
}

#[cfg(any(target_os = "linux", test))]
fn non_empty_string(value: &str) -> Option<String> {
    let value = value.trim();

    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_parser_accepts_normal_application_entry() {
        let base = PathBuf::from("/usr/share/applications");
        let path = base.join("org.example.Tool.desktop");
        let entry = parse_desktop_entry(
            r#"
[Desktop Entry]
Type=Application
Name=Example Tool
Exec=/usr/bin/example-tool %U
"#,
        )
        .expect("desktop entry should parse");

        let application = desktop_entry_to_application(&base, &path, entry, |_| true)
            .expect("application entry should convert");

        assert_eq!(application.name, "Example Tool");
        assert_eq!(
            application.identifier.as_deref(),
            Some("linux.desktop:org.example.Tool.desktop")
        );
        assert_eq!(application.version, None);
        assert_eq!(application.path, path);
        assert_eq!(
            application.launch_target,
            LaunchTarget::DesktopEntryPath(application.path.clone())
        );
    }

    #[test]
    fn desktop_entry_parser_skips_hidden_no_display_and_non_application_entries() {
        let base = PathBuf::from("/usr/share/applications");
        let path = base.join("hidden.desktop");

        for contents in [
            "[Desktop Entry]\nType=Application\nName=Hidden\nHidden=true\n",
            "[Desktop Entry]\nType=Application\nName=NoDisplay\nNoDisplay=true\n",
            "[Desktop Entry]\nType=Link\nName=Website\n",
        ] {
            let entry = parse_desktop_entry(contents).expect("desktop entry should parse");

            assert!(desktop_entry_to_application(&base, &path, entry, |_| true).is_none());
        }
    }

    #[test]
    fn desktop_entry_parser_tolerates_missing_optional_values() {
        let base = PathBuf::from("/usr/share/applications");
        let path = base.join("minimal.desktop");
        let entry = parse_desktop_entry("[Desktop Entry]\nName=Minimal\n")
            .expect("minimal desktop entry should parse");

        let application = desktop_entry_to_application(&base, &path, entry, |_| true)
            .expect("minimal application should convert");

        assert_eq!(application.name, "Minimal");
        assert_eq!(application.version, None);
        assert_eq!(
            application.launch_target,
            LaunchTarget::Unsupported("linux_desktop_entry_without_exec".to_string())
        );
    }

    #[test]
    fn desktop_entry_parser_rejects_entries_without_names() {
        assert!(parse_desktop_entry("[Desktop Entry]\nType=Application\nExec=tool\n").is_none());
    }

    #[test]
    fn desktop_entry_parser_respects_try_exec_without_executing_exec() {
        let base = PathBuf::from("/usr/share/applications");
        let path = base.join("example.desktop");
        let entry = parse_desktop_entry(
            r#"
[Desktop Entry]
Type=Application
Name=Example
Exec=definitely-not-executed %f
TryExec=missing-example-binary
"#,
        )
        .expect("desktop entry should parse");

        assert!(desktop_entry_to_application(&base, &path, entry.clone(), |_| false).is_none());
        assert!(desktop_entry_to_application(&base, &path, entry, |_| true).is_some());
    }

    #[test]
    fn desktop_entry_identifier_is_deterministic_for_nested_entries() {
        let base = PathBuf::from("/usr/share/applications");
        let path = base.join("kde").join("org.example.Tool.desktop");

        assert_eq!(
            desktop_entry_identifier(&base, &path).as_deref(),
            Some("kde-org.example.Tool.desktop")
        );
    }

    #[test]
    fn desktop_entry_directory_scan_sorts_and_deduplicates_results() {
        let root = unique_test_directory("desktop-scan");
        let user_root = unique_test_directory("desktop-user-scan");

        write_desktop_entry(
            &root.join("beta.desktop"),
            "[Desktop Entry]\nType=Application\nName=Beta\n",
        );
        write_desktop_entry(
            &root.join("alpha.desktop"),
            "[Desktop Entry]\nType=Application\nName=Alpha\n",
        );
        write_desktop_entry(
            &user_root.join("alpha.desktop"),
            "[Desktop Entry]\nType=Application\nName=Alpha User Override\n",
        );

        let applications = scan_desktop_directories(&[root.clone(), user_root.clone()]);

        assert_eq!(applications.len(), 2);
        assert_eq!(applications[0].name, "Alpha");
        assert_eq!(applications[1].name, "Beta");

        remove_test_directory(&root);
        remove_test_directory(&user_root);
    }

    fn write_desktop_entry(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().expect("fixture should have a parent"))
            .expect("fixture directory should be created");
        fs::write(path, contents).expect("desktop fixture should be written");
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
