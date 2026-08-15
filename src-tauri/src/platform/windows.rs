// File overview: Implements Windows registry-based installed application discovery.

#[cfg(any(target_os = "windows", test))]
use std::collections::HashSet;
#[cfg(any(target_os = "windows", test))]
use std::path::PathBuf;

use super::{
    ApplicationDiscoveryReport, OsInfo, PlatformAdapter, PlatformError, PlatformKind,
    PlatformResult,
};
#[cfg(any(target_os = "windows", test))]
use super::{DiscoveredApplication, LaunchTarget, ScanWarningSummary};

#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsPlatformAdapter;

const PLATFORM_ID: &str = "windows";

impl PlatformAdapter for WindowsPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Windows
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }

    fn discover_applications_with_warnings(&self) -> PlatformResult<ApplicationDiscoveryReport> {
        scan_installed_applications()
    }
}

#[cfg(target_os = "windows")]
fn scan_installed_applications() -> PlatformResult<ApplicationDiscoveryReport> {
    Ok(applications_from_registry_records_with_warnings(
        windows_registry::scan_uninstall_registry_entries(),
    ))
}

#[cfg(not(target_os = "windows"))]
fn scan_installed_applications() -> PlatformResult<ApplicationDiscoveryReport> {
    Err(PlatformError::not_implemented(
        PLATFORM_ID,
        "discover_applications",
    ))
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg(any(target_os = "windows", test))]
struct WindowsRegistryApplication {
    display_name: Option<String>,
    display_version: Option<String>,
    install_location: Option<String>,
    key_name: String,
    registry_path: String,
    registry_root: String,
    system_component: bool,
}

#[cfg(any(target_os = "windows", test))]
fn applications_from_registry_records(
    records: Vec<WindowsRegistryApplication>,
) -> Vec<DiscoveredApplication> {
    applications_from_registry_records_with_warnings(records).applications
}

#[cfg(any(target_os = "windows", test))]
fn applications_from_registry_records_with_warnings(
    records: Vec<WindowsRegistryApplication>,
) -> ApplicationDiscoveryReport {
    let mut applications = Vec::new();
    let mut seen_identifiers = HashSet::new();
    let mut warnings = ScanWarningSummary::default();

    for record in records {
        let application = match registry_record_to_application_result(record) {
            RegistryRecordConversion::Application(application) => application,
            RegistryRecordConversion::SystemComponent => continue,
            RegistryRecordConversion::Incomplete => {
                warnings.skipped_entries += 1;
                continue;
            }
        };
        let Some(identifier) = application.identifier.as_ref() else {
            warnings.malformed_entries += 1;
            continue;
        };

        if seen_identifiers.insert(identifier.clone()) {
            applications.push(application);
        }
    }

    applications.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });

    ApplicationDiscoveryReport::new(applications, warnings)
}

#[cfg(any(target_os = "windows", test))]
fn registry_record_to_application(
    record: WindowsRegistryApplication,
) -> Option<DiscoveredApplication> {
    match registry_record_to_application_result(record) {
        RegistryRecordConversion::Application(application) => Some(application),
        RegistryRecordConversion::SystemComponent | RegistryRecordConversion::Incomplete => None,
    }
}

#[cfg(any(target_os = "windows", test))]
enum RegistryRecordConversion {
    Application(DiscoveredApplication),
    SystemComponent,
    Incomplete,
}

#[cfg(any(target_os = "windows", test))]
fn registry_record_to_application_result(
    record: WindowsRegistryApplication,
) -> RegistryRecordConversion {
    if record.system_component {
        return RegistryRecordConversion::SystemComponent;
    }

    let Some(name) = record
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return RegistryRecordConversion::Incomplete;
    };
    let identifier = registry_entry_identifier(
        &record.registry_root,
        &record.registry_path,
        &record.key_name,
    );
    let path = record
        .install_location
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(registry_entry_reference(&record)));

    RegistryRecordConversion::Application(DiscoveredApplication {
        catalog_application_id: None,
        identifier: Some(identifier),
        launch_target: LaunchTarget::Unsupported("windows_registry_entry".to_string()),
        name,
        path,
        platform: PLATFORM_ID.to_string(),
        version: record
            .display_version
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
    })
}

#[cfg(any(target_os = "windows", test))]
fn registry_entry_identifier(registry_root: &str, registry_path: &str, key_name: &str) -> String {
    format!(
        "windows.registry:{}\\{}\\{}",
        registry_root.trim(),
        registry_path.trim_matches('\\'),
        key_name.trim_matches('\\')
    )
}

#[cfg(any(target_os = "windows", test))]
fn registry_entry_reference(record: &WindowsRegistryApplication) -> String {
    format!(
        "{}\\{}\\{}",
        record.registry_root.trim(),
        record.registry_path.trim_matches('\\'),
        record.key_name.trim_matches('\\')
    )
}

#[cfg(target_os = "windows")]
mod windows_registry {
    use std::ffi::{OsStr, OsString};
    use std::os::raw::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr::null_mut;

    use super::WindowsRegistryApplication;

    type Dword = u32;
    type HKey = *mut c_void;
    type LStatus = i32;
    type Long = i32;

    const ERROR_NO_MORE_ITEMS: LStatus = 259;
    const ERROR_SUCCESS: LStatus = 0;
    const KEY_READ: Dword = 0x20019;
    const REG_DWORD: Dword = 4;
    const REG_EXPAND_SZ: Dword = 2;
    const REG_SZ: Dword = 1;

    const MACHINE_64_UNINSTALL_PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const MACHINE_32_UNINSTALL_PATH: &str =
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    const USER_UNINSTALL_PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            h_key: HKey,
            sub_key: *const u16,
            options: Dword,
            desired_access: Dword,
            result: *mut HKey,
        ) -> LStatus;
        fn RegCloseKey(h_key: HKey) -> Long;
        fn RegEnumKeyExW(
            h_key: HKey,
            index: Dword,
            name: *mut u16,
            name_length: *mut Dword,
            reserved: *mut Dword,
            class_name: *mut u16,
            class_length: *mut Dword,
            last_write_time: *mut c_void,
        ) -> LStatus;
        fn RegQueryValueExW(
            h_key: HKey,
            value_name: *const u16,
            reserved: *mut Dword,
            value_type: *mut Dword,
            data: *mut u8,
            data_length: *mut Dword,
        ) -> LStatus;
    }

    enum RegistryRoot {
        CurrentUser,
        LocalMachine,
    }

    impl RegistryRoot {
        fn name(&self) -> &'static str {
            match self {
                Self::CurrentUser => "HKCU",
                Self::LocalMachine => "HKLM",
            }
        }

        fn hkey(&self) -> HKey {
            match self {
                Self::CurrentUser => 0x80000001usize as HKey,
                Self::LocalMachine => 0x80000002usize as HKey,
            }
        }
    }

    struct RegistryKey(HKey);

    impl Drop for RegistryKey {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    pub(super) fn scan_uninstall_registry_entries() -> Vec<WindowsRegistryApplication> {
        let roots = [
            (RegistryRoot::LocalMachine, MACHINE_64_UNINSTALL_PATH),
            (RegistryRoot::LocalMachine, MACHINE_32_UNINSTALL_PATH),
            (RegistryRoot::CurrentUser, USER_UNINSTALL_PATH),
        ];
        let mut records = Vec::new();

        for (root, path) in roots {
            let Some(key) = open_key(root.hkey(), path) else {
                continue;
            };

            for subkey_name in enumerate_subkey_names(&key) {
                let subkey_path = format!(r"{path}\{subkey_name}");
                let Some(subkey) = open_key(root.hkey(), &subkey_path) else {
                    continue;
                };

                records.push(WindowsRegistryApplication {
                    display_name: query_string_value(&subkey, "DisplayName"),
                    display_version: query_string_value(&subkey, "DisplayVersion"),
                    install_location: query_string_value(&subkey, "InstallLocation"),
                    key_name: subkey_name,
                    registry_path: path.to_string(),
                    registry_root: root.name().to_string(),
                    system_component: query_dword_value(&subkey, "SystemComponent")
                        .is_some_and(|value| value == 1),
                });
            }
        }

        records
    }

    fn open_key(root: HKey, path: &str) -> Option<RegistryKey> {
        let mut result = null_mut();
        let path = wide_null(path);
        let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut result) };

        if status == ERROR_SUCCESS {
            Some(RegistryKey(result))
        } else {
            None
        }
    }

    fn enumerate_subkey_names(key: &RegistryKey) -> Vec<String> {
        let mut names = Vec::new();
        let mut index = 0;

        loop {
            let mut name = vec![0_u16; 1024];
            let mut name_length = name.len() as Dword;
            let status = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    name.as_mut_ptr(),
                    &mut name_length,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };

            match status {
                ERROR_SUCCESS => {
                    names.push(wide_to_string(&name[..name_length as usize]));
                    index += 1;
                }
                ERROR_NO_MORE_ITEMS => break,
                _ => {
                    index += 1;
                }
            }
        }

        names
    }

    fn query_string_value(key: &RegistryKey, value_name: &str) -> Option<String> {
        let value_name = wide_null(value_name);
        let mut value_type = 0;
        let mut data_length = 0;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value_name.as_ptr(),
                null_mut(),
                &mut value_type,
                null_mut(),
                &mut data_length,
            )
        };

        if status != ERROR_SUCCESS
            || data_length == 0
            || !matches!(value_type, REG_SZ | REG_EXPAND_SZ)
        {
            return None;
        }

        let mut data = vec![0_u8; data_length as usize];
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value_name.as_ptr(),
                null_mut(),
                &mut value_type,
                data.as_mut_ptr(),
                &mut data_length,
            )
        };

        if status != ERROR_SUCCESS {
            return None;
        }

        utf16_bytes_to_string(&data[..data_length as usize])
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn query_dword_value(key: &RegistryKey, value_name: &str) -> Option<u32> {
        let value_name = wide_null(value_name);
        let mut value_type = 0;
        let mut data = [0_u8; 4];
        let mut data_length = data.len() as Dword;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                value_name.as_ptr(),
                null_mut(),
                &mut value_type,
                data.as_mut_ptr(),
                &mut data_length,
            )
        };

        if status == ERROR_SUCCESS && value_type == REG_DWORD && data_length == 4 {
            Some(u32::from_le_bytes(data))
        } else {
            None
        }
    }

    fn utf16_bytes_to_string(bytes: &[u8]) -> Option<String> {
        let mut wide = bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect::<Vec<_>>();

        while wide.last() == Some(&0) {
            wide.pop();
        }

        if wide.is_empty() {
            None
        } else {
            Some(wide_to_string(&wide))
        }
    }

    fn wide_to_string(value: &[u16]) -> String {
        OsString::from_wide(value).to_string_lossy().to_string()
    }

    fn wide_null(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain([0]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_record_conversion_accepts_valid_installed_application() {
        let application = registry_record_to_application(registry_record(
            Some("Example App"),
            Some("1.2.3"),
            Some(r"C:\Program Files\Example"),
            "ExampleApp",
            false,
        ))
        .expect("valid registry application should convert");

        assert_eq!(application.name, "Example App");
        assert_eq!(application.version.as_deref(), Some("1.2.3"));
        assert_eq!(
            application.identifier.as_deref(),
            Some(
                r"windows.registry:HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ExampleApp"
            )
        );
        assert_eq!(application.path, PathBuf::from(r"C:\Program Files\Example"));
        assert_eq!(
            application.launch_target,
            LaunchTarget::Unsupported("windows_registry_entry".to_string())
        );
    }

    #[test]
    fn registry_record_conversion_tolerates_missing_optional_values() {
        let application = registry_record_to_application(registry_record(
            Some("Minimal App"),
            None,
            None,
            "MinimalApp",
            false,
        ))
        .expect("minimal registry application should convert");

        assert_eq!(application.name, "Minimal App");
        assert_eq!(application.version, None);
        assert_eq!(
            application.path,
            PathBuf::from(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MinimalApp")
        );
    }

    #[test]
    fn registry_record_conversion_rejects_missing_display_names_and_system_components() {
        assert!(registry_record_to_application(registry_record(
            None,
            Some("1.0"),
            None,
            "NoName",
            false,
        ))
        .is_none());
        assert!(registry_record_to_application(registry_record(
            Some("System Component"),
            Some("1.0"),
            None,
            "SystemComponent",
            true,
        ))
        .is_none());
    }

    #[test]
    fn registry_uninstall_entries_do_not_become_launch_targets() {
        let application = registry_record_to_application(registry_record(
            Some("Launch Safety"),
            Some("1.0"),
            Some(r"C:\Program Files\Launch Safety"),
            "LaunchSafety",
            false,
        ))
        .expect("valid registry application should convert");

        assert_eq!(
            application.launch_target,
            LaunchTarget::Unsupported("windows_registry_entry".to_string())
        );
    }

    #[test]
    fn registry_entry_identifier_is_deterministic() {
        assert_eq!(
            registry_entry_identifier(
                "HKCU",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                "Example"
            ),
            r"windows.registry:HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Example"
        );
    }

    #[test]
    fn registry_records_are_sorted_and_deduplicated_by_identifier() {
        let applications = applications_from_registry_records(vec![
            registry_record(Some("Beta"), Some("1.0"), None, "Beta", false),
            registry_record(Some("Alpha"), Some("1.0"), None, "Alpha", false),
            registry_record(Some("Alpha Duplicate"), Some("2.0"), None, "Alpha", false),
        ]);

        assert_eq!(applications.len(), 2);
        assert_eq!(applications[0].name, "Alpha");
        assert_eq!(applications[1].name, "Beta");
    }

    #[test]
    fn incomplete_registry_records_are_skipped_with_warning() {
        let report = applications_from_registry_records_with_warnings(vec![
            registry_record(Some("Valid"), Some("1.0"), None, "Valid", false),
            registry_record(None, Some("1.0"), None, "MissingName", false),
            registry_record(Some("System Component"), Some("1.0"), None, "System", true),
        ]);

        assert_eq!(report.applications.len(), 1);
        assert_eq!(report.applications[0].name, "Valid");
        assert_eq!(report.warnings.skipped_entries, 1);
        assert_eq!(report.warnings.malformed_entries, 0);
    }

    fn registry_record(
        display_name: Option<&str>,
        display_version: Option<&str>,
        install_location: Option<&str>,
        key_name: &str,
        system_component: bool,
    ) -> WindowsRegistryApplication {
        WindowsRegistryApplication {
            display_name: display_name.map(str::to_string),
            display_version: display_version.map(str::to_string),
            install_location: install_location.map(str::to_string),
            key_name: key_name.to_string(),
            registry_path: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall".to_string(),
            registry_root: "HKLM".to_string(),
            system_component,
        }
    }
}
