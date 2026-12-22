use serde::{Deserialize, Serialize};

pub const MAX_ACTIVITY_EVENTS: usize = 32;
pub const MAX_ACTIVITY_POST_BYTES: usize = 4096;
pub const MAX_PROJECTS_IN_SNAPSHOT: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpToolEvent {
    pub tool: String,
    pub result_classification: String,
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
    pub timestamp_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSummary {
    pub workspace_id: String,
    pub project_name: String,
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityState {
    pub phase: String,
    pub enabled: Vec<String>,
    pub disabled_write_actions: bool,
    pub desktop_observe_mode: String,
    pub host_screen_access: bool,
    pub guest_input_from_viewer: bool,
}

impl Default for CapabilityState {
    fn default() -> Self {
        Self {
            phase: "read-only-mcp".to_owned(),
            enabled: vec![
                "workbench_status".to_owned(),
                "workbench_capabilities".to_owned(),
                "desktop_status".to_owned(),
                "desktop_observe".to_owned(),
                "project_create".to_owned(),
                "project_status".to_owned(),
            ],
            disabled_write_actions: true,
            desktop_observe_mode: "guest-display-metadata-only".to_owned(),
            host_screen_access: false,
            guest_input_from_viewer: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpActivitySnapshot {
    pub schema_version: u8,
    pub mcp_connected: bool,
    pub session_id: Option<String>,
    pub session_mode: String,
    pub last_tool: Option<String>,
    pub recent_tools: Vec<McpToolEvent>,
    pub projects: Vec<ProjectSummary>,
    pub capabilities: CapabilityState,
}

impl Default for McpActivitySnapshot {
    fn default() -> Self {
        Self {
            schema_version: 1,
            mcp_connected: false,
            session_id: None,
            session_mode: "read_only".to_owned(),
            last_tool: None,
            recent_tools: Vec::new(),
            projects: Vec::new(),
            capabilities: CapabilityState::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpActivityUpdate {
    pub session_id: Option<String>,
    pub event: McpToolEvent,
    pub projects: Vec<ProjectSummary>,
}

impl McpActivitySnapshot {
    pub fn apply_update(&mut self, update: McpActivityUpdate) -> Result<(), String> {
        validate_tool_name(&update.event.tool)?;
        validate_classification(&update.event.result_classification)?;
        if let Some(session_id) = &update.session_id {
            validate_opaqueish("session_id", session_id)?;
        }
        if let Some(session_id) = &update.event.session_id {
            validate_opaqueish("session_id", session_id)?;
        }
        if let Some(workspace_id) = &update.event.workspace_id {
            validate_opaqueish("workspace_id", workspace_id)?;
        }
        if update.projects.len() > MAX_PROJECTS_IN_SNAPSHOT {
            return Err("too many project summaries".to_owned());
        }
        for project in &update.projects {
            validate_opaqueish("workspace_id", &project.workspace_id)?;
            if project.project_name.len() > 128
                || project.project_name.bytes().any(|b| b.is_ascii_control())
            {
                return Err("project_name is invalid".to_owned());
            }
            if project.stage.len() > 32 {
                return Err("project stage is invalid".to_owned());
            }
        }

        self.mcp_connected = true;
        if update.session_id.is_some() {
            self.session_id = update.session_id;
        } else if update.event.session_id.is_some() {
            self.session_id = update.event.session_id.clone();
        }
        self.last_tool = Some(update.event.tool.clone());
        self.recent_tools.push(update.event);
        if self.recent_tools.len() > MAX_ACTIVITY_EVENTS {
            let overflow = self.recent_tools.len() - MAX_ACTIVITY_EVENTS;
            self.recent_tools.drain(0..overflow);
        }
        self.projects = update.projects;
        Ok(())
    }
}

fn validate_tool_name(tool: &str) -> Result<(), String> {
    const ALLOWED: &[&str] = &[
        "workbench_status",
        "workbench_capabilities",
        "desktop_status",
        "desktop_observe",
        "project_create",
        "project_status",
    ];
    if ALLOWED.contains(&tool) {
        Ok(())
    } else {
        Err("tool name is not an enabled read-only tool".to_owned())
    }
}

fn validate_classification(value: &str) -> Result<(), String> {
    if matches!(value, "ok" | "denied" | "unavailable" | "error") {
        Ok(())
    } else {
        Err("result classification is invalid".to_owned())
    }
}

fn validate_opaqueish(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || value.bytes().any(|b| {
            b.is_ascii_control() || b.is_ascii_whitespace() || matches!(b, b'/' | b'\\' | b':')
        })
    {
        Err(format!("{label} is invalid"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{McpActivitySnapshot, McpActivityUpdate, McpToolEvent, ProjectSummary};

    #[test]
    fn records_read_only_tool_events_and_rejects_write_tools() {
        let mut snapshot = McpActivitySnapshot::default();
        snapshot
            .apply_update(McpActivityUpdate {
                session_id: Some("sess-abc".to_owned()),
                event: McpToolEvent {
                    tool: "desktop_status".to_owned(),
                    result_classification: "ok".to_owned(),
                    session_id: Some("sess-abc".to_owned()),
                    workspace_id: None,
                    timestamp_epoch_secs: 10,
                },
                projects: vec![ProjectSummary {
                    workspace_id: "ws-1".to_owned(),
                    project_name: "demo-site".to_owned(),
                    stage: "study".to_owned(),
                }],
            })
            .unwrap();
        assert!(snapshot.mcp_connected);
        assert_eq!(snapshot.last_tool.as_deref(), Some("desktop_status"));
        assert_eq!(snapshot.projects[0].project_name, "demo-site");

        let err = snapshot
            .apply_update(McpActivityUpdate {
                session_id: None,
                event: McpToolEvent {
                    tool: "desktop_execute".to_owned(),
                    result_classification: "ok".to_owned(),
                    session_id: None,
                    workspace_id: None,
                    timestamp_epoch_secs: 11,
                },
                projects: Vec::new(),
            })
            .unwrap_err();
        assert!(err.contains("read-only"));
    }
}
