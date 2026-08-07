use super::{OsInfo, PlatformAdapter, PlatformKind, PlatformResult};

#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsPlatformAdapter;

impl PlatformAdapter for WindowsPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Windows
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }
}
