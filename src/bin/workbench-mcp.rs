use std::{env, fs, process::Stdio, time::Duration};

use isolated_agent_workbench::{GuestStatus, MAX_STATUS_BYTES, is_expected_status};
use reqwest::{Client, redirect::Policy};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router, transport::stdio};
use serde_json::json;
use tokio::{
    net::TcpStream,
    process::{Child, Command},
};

#[derive(Clone)]
struct Workbench;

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

#[tool_router]
impl Workbench {
    #[tool(
        description = "Read the isolated guest readiness and enabled operations. This tool has no side effects."
    )]
    async fn workbench_status(&self) -> Result<String, String> {
        let status = read_guest_status().await?;
        serde_json::to_string_pretty(&status)
            .map_err(|_| "Could not format guest status.".to_owned())
    }

    #[tool(
        description = "List the prototype scope and disabled capabilities. This tool has no side effects."
    )]
    async fn workbench_capabilities(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&json!({
            "phase": "read-only-foundation",
            "enabled": ["workbench_status", "workbench_capabilities"],
            "disabled": [
                "desktop_observe",
                "desktop_input",
                "project_inspect",
                "project_build",
                "host_file_import",
                "host_file_export",
                "package_install",
            ],
            "host_screen_access": false,
            "host_filesystem_access": false,
            "guest_network_egress": "no-enabled-outbound-tools",
            "approval_channel": "host-only workbench-approve CLI and approval store implemented; MCP action tools and VM/desktop runtime adapters remain disabled",
        }))
        .map_err(|_| "Could not format capabilities.".to_owned())
    }
}

#[tool_handler(
    name = "isolated-agent-workbench",
    version = "0.1.0",
    instructions = "Read-only status and capability reporting for an isolated guest. No desktop or host file actions are available."
)]
impl ServerHandler for Workbench {}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut guest = start_embedded_guest().await?;
    let result = Workbench.serve(stdio()).await?.waiting().await;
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
