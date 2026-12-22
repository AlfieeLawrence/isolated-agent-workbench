use std::{
    env, fs,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use isolated_agent_workbench::{
    GuestStatus, MAX_STATUS_BYTES,
    activity::{McpActivityUpdate, McpToolEvent, ProjectSummary},
    control::{ControlPlane, TOOL_TIMEOUT_SECS, current_epoch_secs, encode_limited_json},
    is_expected_status,
};
use reqwest::{Client, redirect::Policy};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use serde::Deserialize;
use serde_json::json;
use tokio::{
    net::TcpStream,
    process::{Child, Command},
};

#[derive(Clone)]
struct Workbench {
    plane: Arc<Mutex<ControlPlane>>,
}

impl Workbench {
    fn new() -> Self {
        Self {
            plane: Arc::new(Mutex::new(ControlPlane::default())),
        }
    }

    fn with_plane<T>(
        &self,
        f: impl FnOnce(&mut ControlPlane) -> Result<T, isolated_agent_workbench::control::ControlError>,
    ) -> Result<T, String> {
        let mut plane = self
            .plane
            .lock()
            .map_err(|_| "Control plane lock is unavailable.".to_owned())?;
        f(&mut plane).map_err(|err| err.to_string())
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DesktopStatusParams {
    /// Optional opaque session ID. Omit to discover the current read-only session.
    session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DesktopObserveParams {
    /// Opaque session ID issued by desktop_status.
    session_id: String,
    /// Maximum frame width. Defaults to 1280 and cannot exceed 1920.
    max_width: Option<u32>,
    /// Maximum frame height. Defaults to 720 and cannot exceed 1080.
    max_height: Option<u32>,
    /// Sensitive-region redaction. Must remain true.
    redact_sensitive: Option<bool>,
    /// Request an accessibility summary. No guest display is attached yet.
    include_accessibility: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectCreateParams {
    /// Opaque session ID issued by desktop_status.
    session_id: String,
    /// Short project label. Host paths and URLs are rejected.
    project_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectStatusParams {
    /// Opaque session ID issued by desktop_status.
    session_id: String,
    /// Opaque workspace ID issued by project_create.
    workspace_id: String,
}

fn token_from_env_file() -> Option<String> {
    let executable = env::current_exe().ok()?;
    let project_root = executable
        .ancestors()
        .find(|candidate| candidate.join("Cargo.toml").is_file())?;
    let contents = fs::read_to_string(project_root.join(".env")).ok()?;
    contents.lines().find_map(|line| {
        line.strip_prefix("WORKBENCH_GUEST_TOKEN=")
            .map(|value| value.trim().to_owned())
    })
}

fn validate_guest_token(token: String) -> Result<String, String> {
    if token.len() < 64
        || token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err("Guest token is invalid; it must be at least 64 characters.".to_owned());
    }
    Ok(token)
}

fn guest_token() -> Result<String, String> {
    let token = env::var("WORKBENCH_GUEST_TOKEN")
        .ok()
        .or_else(token_from_env_file)
        .ok_or_else(|| "Guest token is missing. Run the project setup script first.".to_owned())?;
    validate_guest_token(token)
}

fn parse_guest_port(port_text: &str) -> Result<u16, String> {
    if port_text.is_empty() || !port_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Guest status port is invalid.".to_owned());
    }
    let port: u16 = port_text
        .parse()
        .map_err(|_| "Guest status port is invalid.".to_owned())?;
    if port == 0 {
        return Err("Guest status port is invalid.".to_owned());
    }
    Ok(port)
}

fn guest_port() -> Result<u16, String> {
    let port_text = env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned());
    parse_guest_port(&port_text)
}

fn guest_status_url_for_port(port: u16) -> String {
    format!("http://127.0.0.1:{port}/v1/status")
}

fn guest_status_url() -> Result<String, String> {
    let port = guest_port()?;
    Ok(guest_status_url_for_port(port))
}

async fn start_embedded_guest() -> Result<Option<Child>, Box<dyn std::error::Error>> {
    if env::var("WORKBENCH_GUEST_AUTOSTART").ok().as_deref() != Some("1") {
        return Ok(None);
    }

    let port = guest_port().map_err(std::io::Error::other)?;
    let guest_binary = env::current_exe()?.with_file_name(if cfg!(windows) {
        "guest-agent.exe"
    } else {
        "guest-agent"
    });
    let mut child = Command::new(guest_binary)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait()?.is_some() {
            return Err(std::io::Error::other(
                "Embedded guest status service stopped during startup",
            )
            .into());
        }
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return Ok(Some(child));
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill().await;
            return Err(std::io::Error::other(
                "Embedded guest status service did not become ready",
            )
            .into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn read_guest_status() -> Result<GuestStatus, String> {
    let token = guest_token()?;
    let url = guest_status_url()?;
    // TLS features are intentionally disabled: this bridge may only query its fixed loopback URL.
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| "Could not create the local guest client.".to_owned())?;

    let mut response = client
        .get(url)
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| "Guest status is unavailable on the configured loopback port.".to_owned())?;

    if !response.status().is_success() {
        return Err(format!(
            "Guest status returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_STATUS_BYTES as u64)
    {
        return Err("Guest status exceeded the response limit.".to_owned());
    }

    let mut body = Vec::with_capacity(1024);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Could not read the guest status response.".to_owned())?
    {
        if body.len() + chunk.len() > MAX_STATUS_BYTES {
            return Err("Guest status exceeded the response limit.".to_owned());
        }
        body.extend_from_slice(&chunk);
    }

    let status: GuestStatus = serde_json::from_slice(&body)
        .map_err(|_| "Guest returned an invalid status document.".to_owned())?;
    if !is_expected_status(&status) {
        return Err("Guest returned an unsupported or unsafe status document.".to_owned());
    }
    Ok(status)
}

async fn with_tool_timeout<T>(
    fut: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    tokio::time::timeout(Duration::from_secs(TOOL_TIMEOUT_SECS), fut)
        .await
        .map_err(|_| "Tool exceeded the time limit.".to_owned())?
}

async fn report_activity(
    workbench: &Workbench,
    tool: &str,
    classification: &str,
    session_id: Option<String>,
    workspace_id: Option<String>,
) {
    let (session, projects) = workbench
        .with_plane(|plane| {
            Ok((
                plane.session_id().to_owned(),
                plane
                    .project_summaries()
                    .into_iter()
                    .map(|(workspace_id, project_name, stage)| ProjectSummary {
                        workspace_id,
                        project_name,
                        stage,
                    })
                    .collect::<Vec<_>>(),
            ))
        })
        .unwrap_or((String::new(), Vec::new()));
    let Ok(token) = guest_token() else {
        return;
    };
    let Ok(port) = guest_port() else {
        return;
    };
    let update = McpActivityUpdate {
        session_id: session_id.clone().or({
            if session.is_empty() {
                None
            } else {
                Some(session)
            }
        }),
        event: McpToolEvent {
            tool: tool.to_owned(),
            result_classification: classification.to_owned(),
            session_id,
            workspace_id,
            timestamp_epoch_secs: current_epoch_secs(),
        },
        projects,
    };
    let client = match Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(client) => client,
        Err(_) => return,
    };
    let _ = client
        .post(format!("http://127.0.0.1:{port}/v1/activity"))
        .bearer_auth(token)
        .json(&update)
        .send()
        .await;
}

#[tool_router]
impl Workbench {
    #[tool(
        description = "Read the isolated guest readiness and enabled operations. This tool has no side effects."
    )]
    async fn workbench_status(&self) -> Result<String, String> {
        with_tool_timeout(async {
            let status = read_guest_status().await?;
            let encoded = serde_json::to_string_pretty(&status)
                .map_err(|_| "Could not format guest status.".to_owned())?;
            if encoded.len() > MAX_STATUS_BYTES {
                return Err("Guest status exceeded the response limit.".to_owned());
            }
            report_activity(self, "workbench_status", "ok", None, None).await;
            Ok(encoded)
        })
        .await
    }

    #[tool(
        description = "List the prototype scope and disabled capabilities. This tool has no side effects."
    )]
    async fn workbench_capabilities(&self) -> Result<String, String> {
        with_tool_timeout(async {
            let encoded = serde_json::to_string_pretty(&json!({
                "phase": "read-only-mcp",
                "enabled": [
                    "workbench_status",
                    "workbench_capabilities",
                    "desktop_status",
                    "desktop_observe",
                    "project_create",
                    "project_status"
                ],
                "disabled": [
                    "desktop_plan",
                    "desktop_start",
                    "desktop_execute",
                    "desktop_input",
                    "desktop_stop",
                    "project_inspect",
                    "project_build",
                    "project_check",
                    "project_export",
                    "host_file_import",
                    "host_file_export",
                    "package_install",
                ],
                "desktop_observe_mode": "guest-display-metadata-only",
                "project_workspace_mode": "in-memory-records-only",
                "host_screen_access": false,
                "host_filesystem_access": false,
                "guest_network_egress": "no-enabled-outbound-tools",
                "human_viewer_input": true,
                "mcp_desktop_input": false,
                "approval_channel": "host-only workbench-approve CLI and approval store implemented; MCP action tools remain disabled",
            }))
            .map_err(|_| "Could not format capabilities.".to_owned())?;
            report_activity(self, "workbench_capabilities", "ok", None, None).await;
            Ok(encoded)
        })
        .await
    }

    #[tool(
        description = "Report guest desktop availability, the current read-only session, and permission state. This tool has no side effects."
    )]
    async fn desktop_status(
        &self,
        Parameters(params): Parameters<DesktopStatusParams>,
    ) -> Result<String, String> {
        with_tool_timeout(async {
            let guest = read_guest_status().await?;
            let report = self.with_plane(|plane| {
                plane.desktop_status(params.session_id.as_deref(), current_epoch_secs())
            })?;
            let encoded = encode_limited_json(&json!({
                "schema_version": report.schema_version,
                "session_id": report.session_id,
                "session_mode": report.session_mode,
                "session_created_at_epoch_secs": report.session_created_at_epoch_secs,
                "session_expires_at_epoch_secs": report.session_expires_at_epoch_secs,
                "active_task": report.active_task,
                "desktop": report.desktop,
                "permissions": report.permissions,
                "guest": guest,
                "audit": report.audit,
            }))
            .map_err(|err| err.to_string())?;
            report_activity(
                self,
                "desktop_status",
                "ok",
                Some(report.session_id.clone()),
                None,
            )
            .await;
            Ok(encoded)
        })
        .await
    }

    #[tool(
        description = "Observe the isolated guest display. Returns metadata only; pixel frames stay on the host viewer. Never captures the host screen."
    )]
    async fn desktop_observe(
        &self,
        Parameters(params): Parameters<DesktopObserveParams>,
    ) -> Result<String, String> {
        with_tool_timeout(async {
            let _guest = read_guest_status().await?;
            let report = self.with_plane(|plane| {
                plane.desktop_observe(
                    &params.session_id,
                    params.max_width,
                    params.max_height,
                    params.redact_sensitive,
                    params.include_accessibility,
                    current_epoch_secs(),
                )
            })?;
            let encoded = encode_limited_json(&report).map_err(|err| err.to_string())?;
            report_activity(
                self,
                "desktop_observe",
                "ok",
                Some(params.session_id.clone()),
                None,
            )
            .await;
            Ok(encoded)
        })
        .await
    }

    #[tool(
        description = "Create an in-memory project record and assign an opaque workspace ID. Host paths are rejected. This tool does not write host or guest files."
    )]
    async fn project_create(
        &self,
        Parameters(params): Parameters<ProjectCreateParams>,
    ) -> Result<String, String> {
        with_tool_timeout(async {
            let _guest = read_guest_status().await?;
            let report = self.with_plane(|plane| {
                plane.project_create(
                    &params.session_id,
                    &params.project_name,
                    current_epoch_secs(),
                )
            })?;
            let encoded = encode_limited_json(&report).map_err(|err| err.to_string())?;
            report_activity(
                self,
                "project_create",
                "ok",
                Some(report.session_id.clone()),
                Some(report.workspace_id.clone()),
            )
            .await;
            Ok(encoded)
        })
        .await
    }

    #[tool(
        description = "Read Study/Build/Check state for a session-owned in-memory project. This tool has no side effects."
    )]
    async fn project_status(
        &self,
        Parameters(params): Parameters<ProjectStatusParams>,
    ) -> Result<String, String> {
        with_tool_timeout(async {
            let _guest = read_guest_status().await?;
            let report = self.with_plane(|plane| {
                plane.project_status(
                    &params.session_id,
                    &params.workspace_id,
                    current_epoch_secs(),
                )
            })?;
            let encoded = encode_limited_json(&report).map_err(|err| err.to_string())?;
            report_activity(
                self,
                "project_status",
                "ok",
                Some(report.session_id.clone()),
                Some(report.workspace_id.clone()),
            )
            .await;
            Ok(encoded)
        })
        .await
    }
}

#[tool_handler(
    name = "isolated-agent-workbench",
    version = "0.1.0",
    instructions = "Read-only isolated guest control plane. The AI cannot drive the guest desktop. Human input is available only on the host viewer. project_create stores in-memory records only. No MCP desktop input, host file, or external-action tools are available."
)]
impl ServerHandler for Workbench {}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut guest = start_embedded_guest().await?;
    let result = Workbench::new().serve(stdio()).await?.waiting().await;
    if let Some(guest) = guest.as_mut() {
        let _ = guest.kill().await;
        let _ = guest.wait().await;
    }
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{guest_status_url_for_port, parse_guest_port, validate_guest_token};

    #[test]
    fn guest_port_and_loopback_url_are_strictly_bounded() {
        assert_eq!(parse_guest_port("43172").unwrap(), 43172);
        assert!(parse_guest_port("0").is_err());
        assert!(parse_guest_port("").is_err());
        assert!(parse_guest_port("43172/evil").is_err());
        assert_eq!(
            guest_status_url_for_port(43172),
            "http://127.0.0.1:43172/v1/status"
        );
    }

    #[test]
    fn token_validation_never_echoes_secret_in_error() {
        let bad = "secret_short_value_that_must_not_leak";
        let err = validate_guest_token(bad.to_owned()).unwrap_err();
        assert!(!err.contains(bad));
    }
}
