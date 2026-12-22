pub mod activity;
pub mod approval;
pub mod approval_store;
pub mod broker;
pub mod control;
pub mod craft;
pub mod desktop;
pub mod encoding;
pub mod guest_box;
pub mod input;
pub mod observe;
pub mod png;
pub mod provider;
pub mod viewer;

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

pub fn is_expected_status(status: &GuestStatus) -> bool {
    status.schema_version == 1
        && status.guest_id == "workbench-readonly-guest"
        && status.phase == "guest-desktop"
        && status.desktop.available
        && is_isolated_desktop_provider(&status.desktop.provider)
        && !status.project_workbench.available
        && status.host_access == "none"
        && status.network_egress == "no-provider-or-target-network-tools"
        && status.enabled_operations.len() == 2
        && status.enabled_operations[0] == "status"
        && status.enabled_operations[1] == "observe"
}

#[cfg(test)]
mod tests {
    use super::{DesktopStatus, GuestStatus, ProjectStatus, is_expected_status};

    fn expected_status() -> GuestStatus {
        GuestStatus {
            schema_version: 1,
            guest_id: "workbench-readonly-guest".to_owned(),
            phase: "guest-desktop".to_owned(),
            desktop: DesktopStatus {
                available: true,
                provider: "synthetic-framebuffer".to_owned(),
            },
            project_workbench: ProjectStatus { available: false },
            host_access: "none".to_owned(),
            network_egress: "no-provider-or-target-network-tools".to_owned(),
            enabled_operations: vec!["status".to_owned(), "observe".to_owned()],
        }
    }

    #[test]
    fn accepts_only_the_isolated_guest_desktop_status() {
        assert!(is_expected_status(&expected_status()));
        let mut xvfb = expected_status();
        xvfb.desktop.provider = "xvfb-isolated".to_owned();
        assert!(is_expected_status(&xvfb));
    }

    #[test]
    fn rejects_status_that_claims_unimplemented_access() {
        let mut status = expected_status();
        status.desktop.available = false;
        assert!(!is_expected_status(&status));

        let mut status = expected_status();
        status.desktop.provider = "host-display".to_owned();
        assert!(!is_expected_status(&status));

        let mut status = expected_status();
        status.project_workbench.available = true;
        assert!(!is_expected_status(&status));

        let mut status = expected_status();
        status.host_access = "read-write".to_owned();
        assert!(!is_expected_status(&status));

        let mut status = expected_status();
        status.network_egress = "enabled".to_owned();
        assert!(!is_expected_status(&status));

        let mut status = expected_status();
        status.enabled_operations.push("desktop_input".to_owned());
        assert!(!is_expected_status(&status));
    }

    #[test]
    fn rejects_unknown_fields_during_deserialization() {
        let payload = r#"{
            "schema_version": 1,
            "guest_id": "workbench-readonly-guest",
            "phase": "guest-desktop",
            "desktop": { "available": true, "provider": "synthetic-framebuffer" },
            "project_workbench": { "available": false },
            "host_access": "none",
            "network_egress": "no-provider-or-target-network-tools",
            "enabled_operations": ["status", "observe"],
            "unexpected_field": true
        }"#;
        assert!(serde_json::from_str::<GuestStatus>(payload).is_err());
    }
}
