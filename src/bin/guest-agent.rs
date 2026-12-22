use std::{
    env,
    io::{self, Read},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::IntoResponse,
    routing::{get, post},
};
use isolated_agent_workbench::{
    activity::{MAX_ACTIVITY_POST_BYTES, McpActivitySnapshot, McpActivityUpdate},
    input::{GuestInputEvent, MAX_INPUT_BYTES, apply_guest_input},
    observe::{DesktopMode, MAX_SNAPSHOT_BYTES, capture_frame, observe_meta, snapshot_from_parts},
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

#[derive(Clone)]
struct GuestState {
    token: Arc<String>,
    mode: DesktopMode,
    activity: Arc<Mutex<McpActivitySnapshot>>,
}

fn validate_token(token: &str) -> Result<(), &'static str> {
    if token.len() < 64 {
        return Err("WORKBENCH_GUEST_TOKEN must be at least 64 characters");
    }
    if token
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err("WORKBENCH_GUEST_TOKEN must not contain whitespace or control characters");
    }
    Ok(())
}

fn parse_loopback_bind(bind_raw: &str, port_raw: &str) -> Result<SocketAddr, String> {
    let bind_ip: IpAddr = bind_raw
        .parse()
        .map_err(|_| "WORKBENCH_GUEST_BIND must be a valid loopback IP address".to_owned())?;
    if !bind_ip.is_loopback() {
        return Err("WORKBENCH_GUEST_BIND must be a loopback address".to_owned());
    }
    let port: u16 = port_raw
        .parse()
        .map_err(|_| "WORKBENCH_GUEST_PORT must be between 1 and 65535".to_owned())?;
    if port == 0 {
        return Err("WORKBENCH_GUEST_PORT must be between 1 and 65535".to_owned());
    }
    Ok(SocketAddr::new(bind_ip, port))
}

fn authorized(header: Option<&str>, token: &str) -> bool {
    let Some(value) = header.and_then(|value| value.strip_prefix("Bearer ")) else {
        return false;
    };
    bool::from(value.as_bytes().ct_eq(token.as_bytes()))
}

fn unauthorized() -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    )
}

fn require_auth(headers: &HeaderMap, token: &str) -> bool {
    authorized(
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
        token,
    )
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

fn guest_status_json(mode: DesktopMode) -> Value {
    json!({
        "schema_version": 1,
        "guest_id": "workbench-readonly-guest",
        "phase": "guest-desktop",
        "desktop": { "available": true, "provider": mode.provider_name() },
        "project_workbench": { "available": false },
        "host_access": "none",
        "network_egress": "no-provider-or-target-network-tools",
        "enabled_operations": ["status", "observe"],
    })
}

async fn status(State(state): State<GuestState>, headers: HeaderMap) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    (StatusCode::OK, Json(guest_status_json(state.mode)))
}

async fn observe_meta_route(
    State(state): State<GuestState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    match capture_frame(state.mode) {
        Ok(frame) => (
            StatusCode::OK,
            Json(serde_json::to_value(observe_meta(state.mode, &frame)).unwrap_or(json!({}))),
        ),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "guest display is unavailable" })),
        ),
    }
}

async fn snapshot(State(state): State<GuestState>, headers: HeaderMap) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    let activity = state
        .activity
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    match capture_frame(state.mode) {
        Ok(frame) => {
            let snapshot = snapshot_from_parts(state.mode, &frame, activity);
            match serde_json::to_vec(&snapshot) {
                Ok(bytes) if bytes.len() <= MAX_SNAPSHOT_BYTES => (
                    StatusCode::OK,
                    Json(serde_json::to_value(snapshot).unwrap()),
                ),
                _ => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "snapshot exceeded the size limit" })),
                ),
            }
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "guest display is unavailable" })),
        ),
    }
}

async fn activity_get(State(state): State<GuestState>, headers: HeaderMap) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    let activity = state
        .activity
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    (
        StatusCode::OK,
        Json(serde_json::to_value(activity).unwrap_or(json!({}))),
    )
}

async fn activity_post(
    State(state): State<GuestState>,
    headers: HeaderMap,
    Json(update): Json<McpActivityUpdate>,
) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    let mut activity = match state.activity.lock() {
        Ok(guard) => guard,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "activity store unavailable" })),
            );
        }
    };
    match activity.apply_update(update) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "activity update rejected" })),
        ),
    }
}

async fn input_post(
    State(state): State<GuestState>,
    headers: HeaderMap,
    Json(event): Json<GuestInputEvent>,
) -> impl IntoResponse {
    if !require_auth(&headers, &state.token) {
        return unauthorized();
    }
    match apply_guest_input(state.mode, &event) {
        Ok(result) => (
            StatusCode::OK,
            Json(serde_json::to_value(result).unwrap_or(json!({}))),
        ),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "guest input rejected" })),
        ),
    }
}

fn dump_observe() -> Result<(), Box<dyn std::error::Error>> {
    let token = env::var("WORKBENCH_GUEST_TOKEN")?;
    validate_token(&token)?;
    let port = env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned());
    let url = format!("http://127.0.0.1:{port}/v1/snapshot");
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(3))
        .build()?;
    let response = client.get(url).bearer_auth(token).send()?;
    if !response.status().is_success() {
        return Err("guest snapshot is unavailable".into());
    }
    let bytes = response.bytes()?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err("guest snapshot exceeded the size limit".into());
    }
    println!("{}", String::from_utf8_lossy(&bytes));
    Ok(())
}

fn forward_input() -> Result<(), Box<dyn std::error::Error>> {
    let token = env::var("WORKBENCH_GUEST_TOKEN")?;
    validate_token(&token)?;
    let mut body = Vec::new();
    io::stdin()
        .take((MAX_INPUT_BYTES as u64) + 1)
        .read_to_end(&mut body)?;
    if body.len() > MAX_INPUT_BYTES {
        return Err("guest input exceeded the size limit".into());
    }
    let event: GuestInputEvent = serde_json::from_slice(&body)?;
    isolated_agent_workbench::input::validate_input(&event)
        .map_err(|err| -> Box<dyn std::error::Error> { err.into() })?;
    let port = env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned());
    let url = format!("http://127.0.0.1:{port}/v1/input");
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(3))
        .build()?;
    let response = client.post(url).bearer_auth(token).json(&event).send()?;
    if !response.status().is_success() {
        return Err("guest input was rejected".into());
    }
    println!("{}", response.text()?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    if let Some(command) = args.next() {
        return match command.as_str() {
            "dump-observe" => dump_observe(),
            "forward-input" => forward_input(),
            _ => Err("unknown guest-agent command".into()),
        };
    }

    let token = env::var("WORKBENCH_GUEST_TOKEN")?;
    validate_token(&token)?;

    let bind_raw = env::var("WORKBENCH_GUEST_BIND").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port_raw = env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned());
    let bind = parse_loopback_bind(&bind_raw, &port_raw)
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;

    let state = GuestState {
        token: Arc::new(token),
        mode: DesktopMode::from_env(),
        activity: Arc::new(Mutex::new(McpActivitySnapshot::default())),
    };
    let app = Router::new()
        .route("/healthz", get(health))
        .route("/v1/status", get(status))
        .route("/v1/observe-meta", get(observe_meta_route))
        .route("/v1/snapshot", get(snapshot))
        .route("/v1/activity", get(activity_get).post(activity_post))
        .route("/v1/input", post(input_post))
        .layer(DefaultBodyLimit::max(
            MAX_ACTIVITY_POST_BYTES.max(MAX_INPUT_BYTES),
        ))
        .with_state(state);

    let listener = TcpListener::bind(bind).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{authorized, parse_loopback_bind, validate_token};

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn status_requires_exact_bearer_token() {
        assert!(authorized(Some(&format!("Bearer {TOKEN}")), TOKEN));
        assert!(!authorized(None, TOKEN));
        assert!(!authorized(Some(TOKEN), TOKEN));
        assert!(!authorized(Some("Bearer wrong"), TOKEN));
    }

    #[test]
    fn bind_enforces_loopback_and_nonzero_port() {
        assert!(parse_loopback_bind("127.0.0.1", "43172").is_ok());
        assert!(parse_loopback_bind("::1", "43172").is_ok());
        assert!(parse_loopback_bind("0.0.0.0", "43172").is_err());
        assert!(parse_loopback_bind("192.168.1.10", "43172").is_err());
        assert!(parse_loopback_bind("127.0.0.1", "0").is_err());
    }

    #[test]
    fn token_validation_rejects_short_or_whitespace_tokens() {
        assert!(validate_token(TOKEN).is_ok());
        assert!(validate_token("short").is_err());
        assert!(validate_token(&format!("{TOKEN} ")).is_err());
        assert!(validate_token(&format!("{TOKEN}\n")).is_err());
    }
}
