use std::{
    process::{Child, Command, Stdio},
    time::Duration,
};

use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};
use isolated_agent_workbench::MAX_STATUS_BYTES;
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

async fn available_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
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
async fn stdio_mcp_reports_only_read_only_guest_status() {
    let port = available_port().await;
    let guest = Command::new(env!("CARGO_BIN_EXE_guest-agent"))
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", port.to_string())
        .env("WORKBENCH_DESKTOP_MODE", "synthetic")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start guest status service");
    let mut guest = ChildGuard(Some(guest));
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
    assert_eq!(
        names,
        [
            "desktop_observe",
            "desktop_status",
            "project_create",
            "project_status",
            "workbench_capabilities",
            "workbench_status"
        ]
    );
    for forbidden in [
        "desktop_execute",
        "desktop_input",
        "desktop_start",
        "host_file_import",
        "host_file_export",
        "project_build",
        "project_inspect",
    ] {
        assert!(
            !names.iter().any(|name| name == forbidden),
            "write or external-action tool {forbidden} must stay disabled"
        );
    }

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
    let port = available_port().await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_AUTOSTART", "1")
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", port.to_string());
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();

    let status = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_status"))
        .await
        .unwrap();
    assert_eq!(status.is_error, Some(false));
    assert!(first_text_block(&status.content).contains("workbench-readonly-guest"));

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
    let port = available_port().await;
    let guest = Command::new(env!("CARGO_BIN_EXE_guest-agent"))
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", port.to_string())
        .env("WORKBENCH_DESKTOP_MODE", "synthetic")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start guest status service");
    let mut guest = ChildGuard(Some(guest));
    wait_for_guest(port, guest.0.as_mut().unwrap()).await;

    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench-mcp"));
    command
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_PORT", port.to_string());
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    (port, guest, client)
}

#[tokio::test]
async fn stdio_mcp_exposes_phase2_read_only_tools_with_session_and_workspace_ids() {
    let (_port, _guest, client) = start_mcp_with_guest().await;

    let capabilities = client
        .peer()
        .call_tool(CallToolRequestParams::new("workbench_capabilities"))
        .await
        .unwrap();
    assert_eq!(capabilities.is_error, Some(false));
    let capabilities_json = parse_tool_json(&capabilities.content);
    assert_eq!(capabilities_json["phase"], "read-only-mcp");
    assert!(
        capabilities_json["enabled"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "desktop_observe")
    );
    assert_eq!(
        capabilities_json["desktop_observe_mode"],
        "guest-display-metadata-only"
    );

    let desktop = client
        .peer()
        .call_tool(CallToolRequestParams::new("desktop_status"))
        .await
        .unwrap();
    assert_eq!(desktop.is_error, Some(false));
    let desktop_json = parse_tool_json(&desktop.content);
    let session_id = desktop_json["session_id"].as_str().unwrap().to_owned();
    assert!(session_id.starts_with("sess-"));
    assert_eq!(desktop_json["desktop"]["available"], true);
    assert_eq!(desktop_json["desktop"]["host_display_access"], false);
    assert_eq!(desktop_json["permissions"]["input"], "disabled");
    assert_eq!(desktop_json["guest"]["host_access"], "none");
    assert_eq!(
        desktop_json["audit"]["approval_state"],
        "not_required_read_only"
    );
    assert_eq!(desktop_json["audit"]["tool"], "desktop_status");

    let observe = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("desktop_observe").with_arguments(json_args(json!({
                "session_id": session_id,
                "max_width": 1280,
                "max_height": 720,
                "redact_sensitive": true
            }))),
        )
        .await
        .unwrap();
    assert_eq!(observe.is_error, Some(false));
    let observe_json = parse_tool_json(&observe.content);
    assert_eq!(observe_json["available"], true);
    assert!(observe_json["frame"].is_null());
    assert!(
        observe_json["reason"]
            .as_str()
            .unwrap()
            .contains("host screen capture is forbidden")
    );
    assert_eq!(observe_json["audit"]["result_classification"], "ok");
    let observe_text = first_text_block(&observe.content);
    assert!(!observe_text.contains("iVBOR"));
    assert!(!observe_text.contains(TOKEN));

    let created = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("project_create").with_arguments(json_args(json!({
                "session_id": session_id,
                "project_name": "demo-site"
            }))),
        )
        .await
        .unwrap();
    assert_eq!(created.is_error, Some(false));
    let created_json = parse_tool_json(&created.content);
    let workspace_id = created_json["workspace_id"].as_str().unwrap().to_owned();
    assert!(workspace_id.starts_with("ws-"));
    assert_eq!(created_json["host_path_accepted"], false);
    assert_eq!(created_json["stage"], "study");

    let project = client
        .peer()
        .call_tool(
            CallToolRequestParams::new("project_status").with_arguments(json_args(json!({
                "session_id": session_id,
                "workspace_id": workspace_id
            }))),
        )
        .await
        .unwrap();
    assert_eq!(project.is_error, Some(false));
    let project_json = parse_tool_json(&project.content);
    assert_eq!(project_json["project_name"], "demo-site");
    assert_eq!(project_json["evidence_count"], 0);
    assert_eq!(project_json["audit"]["workspace_id"], workspace_id);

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
