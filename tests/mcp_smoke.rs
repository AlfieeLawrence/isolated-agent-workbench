use std::{
    process::{Child, Command, Stdio},
    time::Duration,
};

use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};
use isolated_agent_workbench::{MAX_STATUS_BYTES, tools::TOOL_NAMES};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ContentBlock, JsonObject},
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

static PORT_FILES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn port_file(label: &str) -> std::path::PathBuf {
    let n = PORT_FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("iaw-{label}-port-{}-{n}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    file
}

/// Starts a guest on a port the system picks, and reads back the port it got.
/// Picking a free port in the test and handing it over later let another test
/// take that port in between, which made these tests fail now and then.
fn spawn_guest_on_any_port() -> (Child, std::path::PathBuf) {
    let file = port_file("guest");
    let child = Command::new(env!("CARGO_BIN_EXE_guest-agent"))
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", "0")
        .env("WORKBENCH_GUEST_PORT_FILE", &file)
        .env("WORKBENCH_DESKTOP_MODE", "synthetic")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start guest status service");
    (child, file)
}

async fn read_port(file: &std::path::Path, child: Option<&mut Child>) -> u16 {
    let mut child = child;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && let Ok(port) = text.trim().parse::<u16>()
            && port > 0
        {
            let _ = std::fs::remove_file(file);
            return port;
        }
        if let Some(child) = child.as_deref_mut() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "guest service stopped before becoming ready"
            );
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "guest service did not report its port"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_guest(port: u16, child: &mut Child) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            panic!("guest service stopped before becoming ready");
        }
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "guest service did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn first_text_block(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn stdio_mcp_lists_guest_tools_and_no_host_tools() {
    let (guest, port_file) = spawn_guest_on_any_port();
    let mut guest = ChildGuard(Some(guest));
    let port = read_port(&port_file, guest.0.as_mut()).await;
    wait_for_guest(port, guest.0.as_mut().unwrap()).await;

    let unauthorized = reqwest::get(format!("http://127.0.0.1:{port}/v1/status"))
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), reqwest::StatusCode::UNAUTHORIZED);

    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", port.to_string());
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let tools = client.peer().list_all_tools().await.unwrap();
    let mut names: Vec<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    names.sort();
    let mut expected: Vec<String> = TOOL_NAMES.iter().map(|name| name.to_string()).collect();
    expected.sort();
    assert_eq!(names, expected);
    assert!(
        !names.iter().any(|name| name.starts_with("host_")
            || name.contains("approve")
            || name.contains("resume")),
        "no tool may reach the host, approve its own request, or resume after a pause"
    );

    let status = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(status.is_error, Some(false));
    assert!(first_text_block(&status.content).contains("\"host_access\": \"none\""));

    let capabilities = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_capabilities"))
        .await
        .unwrap();
    assert_eq!(capabilities.is_error, Some(false));

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn stdio_mcp_can_start_its_guest_over_container_loopback() {
    let started_port_file = port_file("mcp");
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_AUTOSTART", "1")
        .env("WORKBENCH_DESKTOP_MODE", "synthetic")
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", "0")
        .env("WORKBENCH_GUEST_PORT_FILE", &started_port_file);
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let port = read_port(&started_port_file, None).await;

    let status = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(status.is_error, Some(false));
    assert!(first_text_block(&status.content).contains("isolated-workbench-guest"));

    client.cancel().await.unwrap();
    let shutdown_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < shutdown_deadline,
            "embedded guest service did not stop with the MCP process"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn spawn_mock_status_server<F, Fut>(handler: F) -> (u16, tokio::task::JoinHandle<()>)
where
    F: Fn() -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = axum::response::Response> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().route("/v1/status", get(handler));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (port, handle)
}

#[tokio::test]
async fn stdio_mcp_enforces_response_size_limit_and_does_not_leak_token() {
    let (port, server) = spawn_mock_status_server(|| async {
        let oversized = "x".repeat(MAX_STATUS_BYTES + 256);
        (StatusCode::OK, oversized).into_response()
    })
    .await;

    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", port.to_string());
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();

    let res = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(res.is_error, Some(true));
    let text = first_text_block(&res.content);
    assert!(text.contains("exceeded the response limit"));
    assert!(!text.contains(TOKEN));

    client.cancel().await.unwrap();
    server.abort();
}

#[tokio::test]
async fn stdio_mcp_rejects_redirects_and_unsafe_status_documents() {
    // 1. Redirect must not be followed
    let (redirect_port, redirect_server) = spawn_mock_status_server(|| async {
        (
            StatusCode::FOUND,
            [(axum::http::header::LOCATION, "http://127.0.0.1:1/other")],
        )
            .into_response()
    })
    .await;

    let mut cmd1 = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    cmd1.env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", redirect_port.to_string());
    let client1 = ().serve(TokioChildProcess::new(cmd1).unwrap()).await.unwrap();
    let res1 = client1
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(res1.is_error, Some(true));
    let text1 = first_text_block(&res1.content);
    assert!(text1.contains("HTTP 302"));
    assert!(!text1.contains(TOKEN));
    client1.cancel().await.unwrap();
    redirect_server.abort();

    // 2. Unsafe status claiming host write access must be rejected
    let (unsafe_port, unsafe_server) = spawn_mock_status_server(|| async {
        let body = r#"{
            "schema_version": 1,
            "guest_id": "workbench-readonly-guest",
            "phase": "guest-desktop",
            "desktop": { "available": true, "provider": "synthetic-framebuffer" },
            "project_workbench": { "available": false },
            "host_access": "read-write",
            "network_egress": "no-provider-or-target-network-tools",
            "enabled_operations": ["status", "observe"]
        }"#;
        (StatusCode::OK, body).into_response()
    })
    .await;

    let mut cmd2 = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    cmd2.env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", unsafe_port.to_string());
    let client2 = ().serve(TokioChildProcess::new(cmd2).unwrap()).await.unwrap();
    let res2 = client2
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(res2.is_error, Some(true));
    let text2 = first_text_block(&res2.content);
    assert!(text2.contains("unsupported or unsafe"));
    assert!(!text2.contains(TOKEN));
    client2.cancel().await.unwrap();
    unsafe_server.abort();
}

fn json_args(value: Value) -> JsonObject {
    value.as_object().cloned().expect("object arguments")
}

fn parse_tool_json(blocks: &[ContentBlock]) -> Value {
    serde_json::from_str(&first_text_block(blocks)).expect("tool result JSON")
}

async fn start_mcp_with_guest() -> (
    u16,
    ChildGuard,
    rmcp::service::RunningService<rmcp::RoleClient, ()>,
) {
    let (guest, port_file) = spawn_guest_on_any_port();
    let mut guest = ChildGuard(Some(guest));
    let port = read_port(&port_file, guest.0.as_mut()).await;
    wait_for_guest(port, guest.0.as_mut().unwrap()).await;

    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", port.to_string());
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    (port, guest, client)
}

#[tokio::test]
async fn stdio_mcp_observes_acts_and_keeps_projects_in_the_guest() {
    let (_port, _guest, client) = start_mcp_with_guest().await;
    let call = |name: &'static str, args: Value| {
        let peer = client.peer().clone();
        async move {
            peer.call_tool(CallToolRequestParams::new(name).with_arguments(json_args(args)))
                .await
                .unwrap()
        }
    };

    let capabilities = parse_tool_json(&call("workbench_capabilities", json!({})).await.content);
    assert_eq!(capabilities["host_screen_access"], false);
    assert_eq!(capabilities["host_filesystem_access"], false);

    let desktop = parse_tool_json(&call("desktop_status", json!({})).await.content);
    let session = desktop["session_id"].as_str().unwrap().to_owned();
    assert!(session.starts_with("sess-"));
    assert_eq!(desktop["desktop_ready"], true);
    assert_eq!(desktop["ai_control"], "together");
    assert_eq!(desktop["internet"], false);

    let seen = call("desktop_observe", json!({ "session_id": session })).await;
    assert_eq!(seen.is_error, Some(false));
    assert!(
        seen.content
            .iter()
            .any(|block| matches!(block, ContentBlock::Image(_)))
    );
    assert!(!first_text_block(&seen.content).contains(TOKEN));
    let observation = parse_tool_json(&seen.content)["observation_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let acts = json!({ "observation_id": observation, "actions": [{ "type": "click", "x": 20, "y": 20 }] });
    let acted = call("desktop_execute", acts.clone()).await;
    assert_eq!(acted.is_error, Some(false));
    let again = call("desktop_execute", acts).await;
    assert_eq!(again.is_error, Some(true), "an observation works once");

    // The AI can ask for these. Asking never carries them out.
    let asked = call(
        "approval_request",
        json!({ "kind": "internet", "reason": "Read a page" }),
    )
    .await;
    let asked = parse_tool_json(&asked.content);
    assert_eq!(asked["state"], "pending");
    let page = call("web_read", json!({ "url": "https://example.com" })).await;
    assert_eq!(page.is_error, Some(true));

    // Without a desktop user there is nowhere to save, so no project is claimed.
    let created = call("project_create", json!({ "project_name": "demo-site" })).await;
    assert_eq!(created.is_error, Some(true));

    let stopped = parse_tool_json(&call("desktop_stop", json!({})).await.content);
    assert_eq!(stopped["ai_control"], "paused");
    let paused = call("desktop_open", json!({ "app": "browser" })).await;
    assert!(first_text_block(&paused.content).contains("paused"));

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn stdio_mcp_rejects_unknown_fields_stale_ids_and_host_paths() {
    let (_port, _guest, client) = start_mcp_with_guest().await;

    let desktop = client
        .peer()
        .call_tool(CallToolRequestParams::new("desktop_status"))
        .await
        .unwrap();
    let session_id = parse_tool_json(&desktop.content)["session_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let unknown = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("project_create").with_arguments(json_args(json!({
                "session_id": session_id,
                "project_name": "demo-site",
                "host_path": "C:/Users/alfie/secret"
            }))),
        )
        .await;
    match unknown {
        Ok(result) => {
            assert_eq!(result.is_error, Some(true));
            let text = first_text_block(&result.content);
            assert!(!text.contains(TOKEN));
        }
        Err(err) => {
            let text = err.to_string();
            assert!(!text.contains(TOKEN));
        }
    }

    let stale = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("desktop_observe").with_arguments(json_args(json!({
                "session_id": "sess-deadbeefdeadbeef"
            }))),
        )
        .await
        .unwrap();
    assert_eq!(stale.is_error, Some(true));
    assert!(first_text_block(&stale.content).contains("stale"));

    let path_name = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("project_create").with_arguments(json_args(json!({
                "session_id": session_id,
                "project_name": "C:/Users/alfie/site"
            }))),
        )
        .await
        .unwrap();
    assert_eq!(path_name.is_error, Some(true));
    assert!(!first_text_block(&path_name.content).contains(TOKEN));

    let oversized = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("desktop_observe").with_arguments(json_args(json!({
                "session_id": session_id,
                "max_width": 4096,
                "max_height": 2160
            }))),
        )
        .await
        .unwrap();
    assert_eq!(oversized.is_error, Some(true));

    client.cancel().await.unwrap();
}
