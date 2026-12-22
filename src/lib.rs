pub mod approval;
pub mod approval_store;
pub mod broker;
pub mod control;
pub mod craft;
pub mod desktop;
pub mod provider;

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

pub fn is_expected_status(status: &GuestStatus) -> bool {
    status.schema_version == 1
        && status.guest_id == "workbench-readonly-guest"
        && status.phase == "foundation"
        && !status.desktop.available
        && status.desktop.provider == "not-installed"
        && !status.project_workbench.available
        && status.host_access == "none"
        && status.network_egress == "no-provider-or-target-network-tools"
        && status.enabled_operations.len() == 1
        && status.enabled_operations[0] == "status"
}

#[cfg(test)]
mod tests {
    use super::{DesktopStatus, GuestStatus, ProjectStatus, is_expected_status};

    fn expected_status() -> GuestStatus {
        GuestStatus {
            schema_version: 1,
            guest_id: "workbench-readonly-guest".to_owned(),
            phase: "foundation".to_owned(),
            desktop: DesktopStatus {
                available: false,
                provider: "not-installed".to_owned(),
            },
            project_workbench: ProjectStatus { available: false },
            host_access: "none".to_owned(),
            network_egress: "no-provider-or-target-network-tools".to_owned(),
            enabled_operations: vec!["status".to_owned()],
        }
    }

    #[test]
    fn accepts_only_the_read_only_foundation_status() {
        assert!(is_expected_status(&expected_status()));
    }

    #[test]
    fn rejects_status_that_claims_unimplemented_access() {
        let mut status = expected_status();
        status.desktop.available = true;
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
            "phase": "foundation",
            "desktop": { "available": false, "provider": "not-installed" },
            "project_workbench": { "available": false },
            "host_access": "none",
            "network_egress": "no-provider-or-target-network-tools",
            "enabled_operations": ["status"],
            "unexpected_field": true
        }"#;
        assert!(serde_json::from_str::<GuestStatus>(payload).is_err());
    }
}
