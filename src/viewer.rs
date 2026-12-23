use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::input::GuestInputEvent;

pub const VIEWER_COOKIE: &str = "workbench_viewer";
pub const DEFAULT_VIEWER_PORT: u16 = 43173;
pub const SESSION_CONTAINER_NAME: &str = "isolated-workbench-guest";

/// Frame types on the live stream from the guest.
pub const STREAM_FRAME: u8 = b'F';
pub const STREAM_STATE: u8 = b'S';
pub const STREAM_CLIPBOARD: u8 = b'C';
pub const MAX_STREAM_MESSAGE: usize = 8_000_000;

/// Everything the page may send to the guest over the live stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewerMessage {
    Input { event: GuestInputEvent },
    Ack { seq: u32 },
    Refresh,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerRequestAuth {
    pub host_ok: bool,
    pub origin_ok: bool,
    pub token_ok: bool,
}

pub fn expected_hosts(port: u16) -> [String; 2] {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    expected_hosts(port)
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

pub fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
}

pub fn origin_required_and_allowed(origin: Option<&str>, port: u16) -> bool {
    origin.is_some() && origin_allowed(origin, port)
}

pub fn tokens_match(provided: &str, expected: &str) -> bool {
    if provided.len() != expected.len() {
        return false;
    }
    bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

pub fn token_from_query(query: Option<&str>) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("token=")
            && !value.is_empty()
            && value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn token_from_cookie(cookie_header: Option<&str>) -> Option<String> {
    let header = cookie_header?;
    for part in header.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(&format!("{VIEWER_COOKIE}="))
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn authorize_viewer_request(
    host: Option<&str>,
    origin: Option<&str>,
    query: Option<&str>,
    cookie: Option<&str>,
    expected_token: &str,
    port: u16,
    require_origin: bool,
) -> ViewerRequestAuth {
    let provided = token_from_query(query).or_else(|| token_from_cookie(cookie));
    ViewerRequestAuth {
        host_ok: host_allowed(host, port),
        origin_ok: if require_origin {
            origin_required_and_allowed(origin, port)
        } else {
            origin_allowed(origin, port)
        },
        token_ok: provided
            .as_deref()
            .is_some_and(|token| tokens_match(token, expected_token)),
    }
}

pub fn viewer_html() -> &'static str {
    include_str!("../viewer/index.html")
}

pub fn viewer_css() -> &'static str {
    include_str!("../viewer/viewer.css")
}

pub fn viewer_js() -> &'static str {
    include_str!("../viewer/viewer.js")
}

#[cfg(test)]
mod tests {
    use super::{
        authorize_viewer_request, host_allowed, origin_allowed, origin_required_and_allowed,
        token_from_query,
    };

    const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn rejects_unexpected_host_origin_and_missing_token() {
        assert!(host_allowed(Some("127.0.0.1:43173"), 43173));
        assert!(host_allowed(Some("localhost:43173"), 43173));
        assert!(!host_allowed(Some("example.test:43173"), 43173));
        assert!(!host_allowed(None, 43173));
        assert!(origin_allowed(None, 43173));
        assert!(!origin_allowed(Some("http://evil.test"), 43173));
        assert!(!origin_required_and_allowed(None, 43173));

        let missing = authorize_viewer_request(
            Some("127.0.0.1:43173"),
            None,
            None,
            None,
            TOKEN,
            43173,
            false,
        );
        assert!(missing.host_ok);
        assert!(!missing.token_ok);

        let rebound = authorize_viewer_request(
            Some("evil.test:43173"),
            Some("http://127.0.0.1:43173"),
            Some(&format!("token={TOKEN}")),
            None,
            TOKEN,
            43173,
            false,
        );
        assert!(!rebound.host_ok);
        assert!(rebound.token_ok);
    }

    #[test]
    fn accepts_query_token_only_when_hex() {
        assert_eq!(
            token_from_query(Some(&format!("token={TOKEN}"))).as_deref(),
            Some(TOKEN)
        );
        assert!(token_from_query(Some("token=not-hex")).is_none());
    }
}
