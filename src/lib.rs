pub mod approval;
pub mod approval_store;
pub mod broker;
pub mod control;
pub mod craft;
pub mod desktop;
pub mod egress;
pub mod encoding;
pub mod frames;
pub mod guest_box;
pub mod guest_ops;
pub mod input;
pub mod modules;
pub mod observe;
pub mod png;
pub mod privacy;
pub mod provider;
pub mod session;
pub mod tools;
pub mod viewer;
pub mod voice;
#[cfg(unix)]
pub mod workbench;
#[cfg(target_os = "linux")]
pub mod x11;

use serde::{Deserialize, Serialize};

pub const MAX_STATUS_BYTES: usize = 8192;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GuestStatus {
    pub schema_version: u8,
    pub guest_id: String,
    pub phase: String,
    pub desktop: DesktopStatus,
    pub project_workbench: ProjectStatus,
    pub host_access: String,
    pub network_egress: String,
    pub enabled_operations: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DesktopStatus {
    pub available: bool,
    pub provider: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatus {
    pub available: bool,
}

pub fn is_isolated_desktop_provider(provider: &str) -> bool {
    provider == "xvfb-isolated" || provider == "synthetic-framebuffer"
}

pub const GUEST_ID: &str = "isolated-workbench-guest";
pub const ENABLED_OPERATIONS: [&str; 5] = ["observe", "act", "terminal", "files", "projects"];

pub fn is_expected_status(status: &GuestStatus) -> bool {
    status.schema_version == 2
        && status.guest_id == GUEST_ID
        && status.phase == "guest-desktop"
        && is_isolated_desktop_provider(&status.desktop.provider)
        && status.host_access == "none"
        && matches!(
            status.network_egress.as_str(),
            "off" | "public-web-through-proxy"
        )
        && status.enabled_operations == ENABLED_OPERATIONS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected_status() -> GuestStatus {
        GuestStatus {
            schema_version: 2,
            guest_id: GUEST_ID.to_owned(),
            phase: "guest-desktop".to_owned(),
            desktop: DesktopStatus {
                available: true,
                provider: "xvfb-isolated".to_owned(),
            },
            project_workbench: ProjectStatus { available: true },
            host_access: "none".to_owned(),
            network_egress: "off".to_owned(),
            enabled_operations: ENABLED_OPERATIONS.map(str::to_owned).to_vec(),
        }
    }

    #[test]
    fn accepts_only_an_isolated_guest() {
        assert!(is_expected_status(&expected_status()));
        let changes: [fn(&mut GuestStatus); 5] = [
            |s| s.desktop.provider = "host-display".to_owned(),
            |s| s.host_access = "read-write".to_owned(),
            |s| s.network_egress = "enabled".to_owned(),
            |s| s.enabled_operations.push("host_files".to_owned()),
            |s| s.guest_id = "other".to_owned(),
        ];
        for change in changes {
            let mut status = expected_status();
            change(&mut status);
            assert!(!is_expected_status(&status));
        }
    }
}
