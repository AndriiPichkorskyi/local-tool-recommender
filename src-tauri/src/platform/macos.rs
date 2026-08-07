use super::{OsInfo, PlatformAdapter, PlatformKind, PlatformResult};

#[derive(Clone, Copy, Debug, Default)]
pub struct MacOsPlatformAdapter;

impl PlatformAdapter for MacOsPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Macos
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }
}
