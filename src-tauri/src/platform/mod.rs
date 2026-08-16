// File overview: Defines platform adapter traits and shared platform-facing domain types.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

use serde::Serialize;

pub mod linux;
pub mod macos;
pub mod macos_automator;
pub mod macos_metadata;
pub mod windows;

pub use linux::LinuxPlatformAdapter;
pub use macos::MacOsPlatformAdapter;
pub use windows::WindowsPlatformAdapter;

pub type PlatformResult<T> = Result<T, PlatformError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlatformKind {
    Macos,
    Windows,
    Linux,
    Unsupported,
}

impl PlatformKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Unsupported => "unsupported",
        }
    }
}

impl fmt::Display for PlatformKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OsInfo {
    pub platform: String,
    pub architecture: String,
}

impl OsInfo {
    pub fn current(platform: PlatformKind) -> Self {
        Self {
            platform: platform.as_str().to_string(),
            architecture: current_architecture(),
        }
    }

    pub fn new(platform: impl Into<String>, architecture: impl Into<String>) -> Self {
        Self {
            platform: platform.into(),
            architecture: architecture.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredApplication {
    pub catalog_application_id: Option<String>,
    pub identifier: Option<String>,
    pub launch_target: LaunchTarget,
    pub name: String,
    pub path: PathBuf,
    pub platform: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationDiscoveryReport {
    pub applications: Vec<DiscoveredApplication>,
    pub warnings: ScanWarningSummary,
}

impl ApplicationDiscoveryReport {
    pub fn new(applications: Vec<DiscoveredApplication>, warnings: ScanWarningSummary) -> Self {
        Self {
            applications,
            warnings,
        }
    }

    pub fn without_warnings(applications: Vec<DiscoveredApplication>) -> Self {
        Self::new(applications, ScanWarningSummary::default())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanWarningSummary {
    pub inaccessible_locations: usize,
    pub skipped_entries: usize,
    pub malformed_entries: usize,
    pub unavailable_metadata: usize,
    pub stale_paths: usize,
}

impl ScanWarningSummary {
    pub fn total(&self) -> usize {
        self.inaccessible_locations
            + self.skipped_entries
            + self.malformed_entries
            + self.unavailable_metadata
            + self.stale_paths
    }

    pub fn merge(&mut self, other: &Self) {
        self.inaccessible_locations += other.inaccessible_locations;
        self.skipped_entries += other.skipped_entries;
        self.malformed_entries += other.malformed_entries;
        self.unavailable_metadata += other.unavailable_metadata;
        self.stale_paths += other.stale_paths;
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemTool {
    pub id: String,
    pub launch_target: LaunchTarget,
    pub name: String,
    pub platform: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum LaunchTarget {
    ApplicationPath(PathBuf),
    DesktopEntryPath(PathBuf),
    Unsupported(String),
    SystemToolId(String),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalApplicationEvidence {
    pub metadata_readable: bool,
    pub metadata: Vec<LocalMetadataItem>,
    pub documentation_sources: Vec<LocalDocumentationSource>,
    pub warnings: ScanWarningSummary,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalMetadataItem {
    pub source_type: String,
    pub metadata_key: String,
    pub metadata_value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalDocumentationSource {
    pub source_type: String,
    pub source_reference: String,
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionKind {
    ScreenCapture,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionStatus {
    Granted,
    Denied,
    NotDetermined,
    NotImplemented,
    Unsupported,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PermissionCheck {
    pub permission: PermissionKind,
    pub status: PermissionStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlatformErrorKind {
    UnsupportedOperation,
    NotImplemented,
    PermissionDenied,
    DiscoveryFailed,
    LaunchFailed,
    InvalidTarget,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformError {
    pub kind: PlatformErrorKind,
    pub message: String,
    pub operation: &'static str,
    pub platform: String,
}

impl PlatformError {
    pub fn unsupported(platform: impl Into<String>, operation: &'static str) -> Self {
        Self {
            kind: PlatformErrorKind::UnsupportedOperation,
            message: "Operation is not supported on this platform.".to_string(),
            operation,
            platform: platform.into(),
        }
    }

    pub fn not_implemented(platform: impl Into<String>, operation: &'static str) -> Self {
        Self {
            kind: PlatformErrorKind::NotImplemented,
            message: "Operation is part of the platform contract but is not implemented yet."
                .to_string(),
            operation,
            platform: platform.into(),
        }
    }
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} failed on {}: {}",
            self.operation, self.platform, self.message
        )
    }
}

impl Error for PlatformError {}

pub trait PlatformAdapter {
    fn platform(&self) -> PlatformKind;

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }

    fn discover_applications(&self) -> PlatformResult<Vec<DiscoveredApplication>> {
        self.discover_applications_with_warnings()
            .map(|report| report.applications)
    }

    fn discover_applications_with_warnings(&self) -> PlatformResult<ApplicationDiscoveryReport> {
        Err(PlatformError::not_implemented(
            self.platform().as_str(),
            "discover_applications",
        ))
    }

    fn discover_system_tools(&self) -> PlatformResult<Vec<SystemTool>> {
        Err(PlatformError::not_implemented(
            self.platform().as_str(),
            "discover_system_tools",
        ))
    }

    fn launch_application(&self, _target: &LaunchTarget) -> PlatformResult<()> {
        Err(PlatformError::not_implemented(
            self.platform().as_str(),
            "launch_application",
        ))
    }

    fn check_permission(&self, permission: PermissionKind) -> PlatformResult<PermissionCheck> {
        Ok(PermissionCheck {
            permission,
            status: PermissionStatus::NotImplemented,
        })
    }
}

#[derive(Clone, Debug)]
pub struct UnsupportedPlatformAdapter {
    platform: String,
}

impl UnsupportedPlatformAdapter {
    pub fn new(platform: impl Into<String>) -> Self {
        Self {
            platform: platform.into(),
        }
    }
}

impl PlatformAdapter for UnsupportedPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Unsupported
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::new(self.platform.clone(), current_architecture()))
    }

    fn discover_applications(&self) -> PlatformResult<Vec<DiscoveredApplication>> {
        Err(PlatformError::unsupported(
            self.platform.clone(),
            "discover_applications",
        ))
    }

    fn discover_applications_with_warnings(&self) -> PlatformResult<ApplicationDiscoveryReport> {
        Err(PlatformError::unsupported(
            self.platform.clone(),
            "discover_applications",
        ))
    }

    fn discover_system_tools(&self) -> PlatformResult<Vec<SystemTool>> {
        Err(PlatformError::unsupported(
            self.platform.clone(),
            "discover_system_tools",
        ))
    }

    fn launch_application(&self, _target: &LaunchTarget) -> PlatformResult<()> {
        Err(PlatformError::unsupported(
            self.platform.clone(),
            "launch_application",
        ))
    }

    fn check_permission(&self, permission: PermissionKind) -> PlatformResult<PermissionCheck> {
        Ok(PermissionCheck {
            permission,
            status: PermissionStatus::Unsupported,
        })
    }
}

pub fn current_platform_adapter() -> Box<dyn PlatformAdapter> {
    #[cfg(target_os = "macos")]
    {
        Box::new(MacOsPlatformAdapter)
    }

    #[cfg(target_os = "windows")]
    {
        Box::new(WindowsPlatformAdapter)
    }

    #[cfg(target_os = "linux")]
    {
        Box::new(LinuxPlatformAdapter)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Box::new(UnsupportedPlatformAdapter::new(std::env::consts::OS))
    }
}

pub fn current_platform_kind() -> PlatformKind {
    current_platform_adapter().platform()
}

fn current_architecture() -> String {
    std::env::consts::ARCH.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_kind_uses_catalog_compatible_identifiers() {
        assert_eq!(PlatformKind::Macos.as_str(), "macos");
        assert_eq!(PlatformKind::Windows.as_str(), "windows");
        assert_eq!(PlatformKind::Linux.as_str(), "linux");
    }

    #[test]
    fn current_platform_resolver_returns_expected_adapter() {
        let adapter = current_platform_adapter();

        assert_eq!(adapter.platform(), expected_platform_kind());

        let os_info = adapter.os_info().expect("current OS info should resolve");
        assert_eq!(os_info.platform, expected_platform_kind().as_str());
        assert_eq!(os_info.architecture, current_architecture());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn windows_discovery_reports_not_implemented_on_non_windows_hosts() {
        let adapter = WindowsPlatformAdapter;
        let error = adapter
            .discover_applications()
            .expect_err("windows scanner should only run on Windows targets");

        assert_eq!(error.kind, PlatformErrorKind::NotImplemented);
        assert_eq!(error.operation, "discover_applications");
        assert_eq!(error.platform, "windows");
    }

    #[test]
    fn permission_checks_return_structured_status() {
        let adapter = MacOsPlatformAdapter;
        let result = adapter
            .check_permission(PermissionKind::ScreenCapture)
            .expect("stub permission check should be structured");

        assert_eq!(result.permission, PermissionKind::ScreenCapture);
        assert_eq!(result.status, PermissionStatus::NotImplemented);
    }

    #[test]
    fn unsupported_platform_reports_structured_scan_error() {
        let adapter = UnsupportedPlatformAdapter::new("dragonfly");
        let error = adapter
            .discover_applications_with_warnings()
            .expect_err("unsupported platform should not scan");

        assert_eq!(error.kind, PlatformErrorKind::UnsupportedOperation);
        assert_eq!(error.operation, "discover_applications");
        assert_eq!(error.platform, "dragonfly");
    }

    fn expected_platform_kind() -> PlatformKind {
        #[cfg(target_os = "macos")]
        {
            PlatformKind::Macos
        }

        #[cfg(target_os = "windows")]
        {
            PlatformKind::Windows
        }

        #[cfg(target_os = "linux")]
        {
            PlatformKind::Linux
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        {
            PlatformKind::Unsupported
        }
    }
}
