use std::{
    env,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::IntoResponse,
    routing::get,
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

#[derive(Clone)]
struct GuestState {
    token: Arc<String>,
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

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn status(State(state): State<GuestState>, headers: HeaderMap) -> impl IntoResponse {
    let authorization = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if !authorized(authorization, &state.token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    }

    (
        StatusCode::OK,
        Json(json!({
            "schema_version": 1,
            "guest_id": "workbench-readonly-guest",
            "phase": "foundation",
            "desktop": { "available": false, "provider": "not-installed" },
            "project_workbench": { "available": false },
            "host_access": "none",
            "network_egress": "no-provider-or-target-network-tools",
            "enabled_operations": ["status"],
        })),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = env::var("WORKBENCH_GUEST_TOKEN")?;
    validate_token(&token)?;

    let bind_raw = env::var("WORKBENCH_GUEST_BIND").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port_raw = env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned());
    let bind = parse_loopback_bind(&bind_raw, &port_raw)
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;

    let state = GuestState {
        token: Arc::new(token),
    };
    let app = Router::new()
        .route("/healthz", get(health))
        .route("/v1/status", get(status))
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
