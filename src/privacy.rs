//! Providers and privacy modes.
//!
//! The workbench does not choose the AI client's model. It records which
//! provider the person says their client uses, tells the AI what leaves the
//! guest and where it goes, and lets the person limit or stop what the AI
//! receives. It can also send a prompt the person typed to one local model
//! server or one approved hosted provider, from the host viewer only.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Which model the connected AI client uses, as the person declared it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientProvider {
    /// The person has not said. Treated as hosted, because it may be.
    #[default]
    Undeclared,
    /// A model on this computer, such as a local LLM server.
    Local,
    /// A hosted model service.
    Hosted,
}

/// How much guest content the AI client may receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    /// Text and pictures, as before.
    #[default]
    Standard,
    /// Text only. Pictures of the guest screen, pages, and checks are withheld.
    NoImages,
    /// No guest content at all. The AI can still see status and ask for approvals.
    NoContent,
}

/// The person's privacy choices. Only the host viewer changes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PrivacySettings {
    pub client_provider: ClientProvider,
    /// Name of the hosted provider, such as the service the client uses.
    pub client_provider_name: String,
    pub mode: PrivacyMode,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            client_provider: ClientProvider::Undeclared,
            client_provider_name: String::new(),
            mode: PrivacyMode::Standard,
        }
    }
}

/// Data classes that tool results can carry out of the guest to the AI client.
pub const DATA_CLASSES: [&str; 7] = [
    "screen pictures",
    "window titles",
    "terminal text",
    "guest-box files",
    "web page text and pictures",
    "project evidence and checks",
    "voice transcripts",
];

fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.len() > 60 {
        return Err("the provider name must be at most 60 bytes".to_owned());
    }
    if name
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | '"' | '\\'))
    {
        return Err("the provider name contains characters that are not allowed".to_owned());
    }
    Ok(name.to_owned())
}

impl PrivacySettings {
    pub fn validate(mut self) -> Result<Self, String> {
        self.client_provider_name = clean_name(&self.client_provider_name)?;
        if self.client_provider != ClientProvider::Hosted {
            self.client_provider_name.clear();
        }
        Ok(self)
    }

    fn destination(&self) -> String {
        match self.client_provider {
            ClientProvider::Undeclared => {
                "whichever model your AI client uses. You have not said whether it is local or hosted, so treat it as hosted".to_owned()
            }
            ClientProvider::Local => {
                "the local model your AI client uses, on this computer".to_owned()
            }
            ClientProvider::Hosted if self.client_provider_name.is_empty() => {
                "the hosted model your AI client uses".to_owned()
            }
            ClientProvider::Hosted => {
                format!("the hosted model your AI client uses ({})", self.client_provider_name)
            }
        }
    }

    /// What the AI, and the person, are told about where guest data goes.
    pub fn disclosure(&self) -> Value {
        let (sent, withheld): (Vec<&str>, Vec<&str>) = match self.mode {
            PrivacyMode::Standard => (DATA_CLASSES.to_vec(), Vec::new()),
            PrivacyMode::NoImages => (
                DATA_CLASSES
                    .iter()
                    .copied()
                    .filter(|class| !class.contains("picture"))
                    .chain(std::iter::once("web page text and structure"))
                    .collect(),
                vec!["screen pictures", "page pictures"],
            ),
            PrivacyMode::NoContent => (Vec::new(), DATA_CLASSES.to_vec()),
        };
        let mut sent = sent;
        sent.dedup();
        json!({
            "client_provider": self.client_provider,
            "client_provider_name": self.client_provider_name,
            "privacy_mode": self.mode,
            "results_go_to": self.destination(),
            "data_sent": sent,
            "data_withheld": withheld,
            "audio": "Recordings are turned into text inside the guest by a local speech model. Audio is never sent to a provider by the workbench.",
            "note": "Anything a tool returns goes to the AI client, and from there to its model. The workbench cannot see or control what the client does with it.",
        })
    }
}

/// Tools that return guest content, and so are refused in the no-content mode.
pub fn returns_guest_content(tool: &str) -> bool {
    matches!(
        tool,
        "desktop_observe"
            | "desktop_execute"
            | "terminal_read"
            | "terminal_run"
            | "terminal_keys"
            | "files_list"
            | "files_read"
            | "web_read"
            | "voice_transcribe"
            | "project_status"
            | "project_inspect"
            | "project_check"
    )
}

pub const NO_CONTENT: &str = "The person has set privacy to No content, so the AI receives no guest content. Ask them to change it in the viewer's Privacy tab.";

/// Where a provider call from the viewer goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Local,
    Hosted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ProviderConfig {
    /// Provider calls are off until the person allows them.
    pub calls_allowed: bool,
    pub kind: ProviderKind,
    /// Base address of an OpenAI-compatible API, such as http://127.0.0.1:11434/v1.
    pub endpoint: String,
    pub model: String,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            calls_allowed: false,
            kind: ProviderKind::Local,
            endpoint: "http://127.0.0.1:11434/v1".to_owned(),
            model: String::new(),
        }
    }
}

/// A checked provider address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub https: bool,
    pub host: String,
    pub port: u16,
    /// Path prefix, without a trailing slash.
    pub path: String,
}

fn is_loopback_name(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn private_or_local_ip(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => !(crate::egress::is_public(std::net::IpAddr::V4(v4))),
            std::net::IpAddr::V6(v6) => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    !crate::egress::is_public(std::net::IpAddr::V4(v4))
                } else {
                    v6.is_loopback()
                        || v6.is_unspecified()
                        || (v6.segments()[0] & 0xfe00) == 0xfc00
                        || (v6.segments()[0] & 0xffc0) == 0xfe80
                }
            }
        };
    }
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || !host.contains('.')
}

/// Checks a provider address for its kind.
/// Local: plain HTTP or HTTPS to this computer only.
/// Hosted: HTTPS to a public host only.
pub fn parse_endpoint(kind: ProviderKind, endpoint: &str) -> Result<Endpoint, String> {
    let endpoint = endpoint.trim();
    if endpoint.len() > 300
        || endpoint
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("the provider address is invalid".to_owned());
    }
    let (https, rest) = if let Some(rest) = endpoint.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("the provider address must start with http:// or https://".to_owned());
    };
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], rest[at..].trim_end_matches('/')),
        None => (rest, ""),
    };
    if authority.contains('@') || rest.contains(['?', '#']) {
        return Err("the provider address must not contain a login, query, or fragment".to_owned());
    }
    let (host, port) = if authority.starts_with('[') {
        let end = authority
            .find(']')
            .ok_or("the provider address is invalid")?;
        let host = &authority[..=end];
        let port = authority[end + 1..].strip_prefix(':');
        (host, port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'[' | b']' | b':'))
    {
        return Err("the provider host is invalid".to_owned());
    }
    let port = match port {
        Some(text) => text
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or("the provider port is invalid")?,
        None if https => 443,
        None => 80,
    };
    match kind {
        ProviderKind::Local => {
            if !is_loopback_name(&host) {
                return Err(
                    "a local provider must be on this computer: 127.0.0.1, localhost, or [::1]"
                        .to_owned(),
                );
            }
        }
        ProviderKind::Hosted => {
            if !https {
                return Err("a hosted provider must use https://".to_owned());
            }
            if private_or_local_ip(&host) {
                return Err("a hosted provider must be a public host".to_owned());
            }
        }
    }
    Ok(Endpoint {
        https,
        host,
        port,
        path: path.to_owned(),
    })
}

pub fn validate_model(model: &str) -> Result<(), String> {
    let valid = (1..=120).contains(&model.len())
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/'));
    if valid {
        Ok(())
    } else {
        Err("the model name may use letters, digits, and - _ . : / only".to_owned())
    }
}

/// Checks a provider key before it is saved. It is never shown again.
pub fn validate_key(key: &str) -> Result<(), String> {
    if key.len() > 512
        || key
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || !b.is_ascii_graphic())
    {
        return Err("the key contains characters that are not allowed".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_provider_is_this_computer_only() {
        assert!(parse_endpoint(ProviderKind::Local, "http://127.0.0.1:11434/v1").is_ok());
        assert!(parse_endpoint(ProviderKind::Local, "http://localhost:1234/v1/").is_ok());
        for bad in [
            "http://192.168.1.5:11434/v1",
            "http://example.com/v1",
            "http://host.docker.internal:11434",
            "http://127.0.0.2:11434",
            "ftp://127.0.0.1",
            "http://user@127.0.0.1",
        ] {
            assert!(parse_endpoint(ProviderKind::Local, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hosted_provider_is_public_https_only() {
        let ok = parse_endpoint(ProviderKind::Hosted, "https://api.example.com/v1").unwrap();
        assert_eq!(
            (ok.host.as_str(), ok.port, ok.path.as_str()),
            ("api.example.com", 443, "/v1")
        );
        for bad in [
            "http://api.example.com/v1",
            "https://127.0.0.1/v1",
            "https://10.0.0.1/v1",
            "https://169.254.169.254/",
            "https://localhost/v1",
            "https://intranet/v1",
            "https://[::1]/v1",
            "https://key@api.example.com/v1",
            "https://api.example.com/v1?key=1",
        ] {
            assert!(parse_endpoint(ProviderKind::Hosted, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn disclosure_follows_provider_and_mode() {
        let mut settings = PrivacySettings::default();
        assert!(
            settings.disclosure()["results_go_to"]
                .as_str()
                .unwrap()
                .contains("not said")
        );
        settings.client_provider = ClientProvider::Hosted;
        settings.client_provider_name = "Example AI".to_owned();
        assert!(
            settings.disclosure()["results_go_to"]
                .as_str()
                .unwrap()
                .contains("Example AI")
        );
        settings.mode = PrivacyMode::NoContent;
        assert!(
            settings.disclosure()["data_sent"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        settings.mode = PrivacyMode::NoImages;
        let sent = settings.disclosure()["data_sent"].to_string();
        assert!(!sent.contains("screen pictures"), "{sent}");
        assert!(
            PrivacySettings {
                client_provider_name: "<b>".into(),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn keys_and_model_names_are_checked() {
        assert!(validate_key("sk-abc_123").is_ok());
        assert!(validate_key("bad key").is_err());
        assert!(validate_key("bad\r\nkey").is_err());
        assert!(validate_model("llama3.2:3b").is_ok());
        assert!(validate_model("bad model").is_err());
    }
}
