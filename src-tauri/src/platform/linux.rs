use super::{OsInfo, PlatformAdapter, PlatformKind, PlatformResult};

#[derive(Clone, Copy, Debug, Default)]
pub struct LinuxPlatformAdapter;

impl PlatformAdapter for LinuxPlatformAdapter {
    fn platform(&self) -> PlatformKind {
        PlatformKind::Linux
    }

    fn os_info(&self) -> PlatformResult<OsInfo> {
        Ok(OsInfo::current(self.platform()))
    }
}
