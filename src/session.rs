//! Shared state between the person in the viewer and the AI in the MCP client.

use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::privacy::PrivacySettings;

use crate::broker::sha256_hex;

pub const MAX_EVENTS: usize = 60;
pub const MAX_APPROVALS: usize = 24;
pub const APPROVAL_TTL_MS: u64 = 10 * 60 * 1000;
pub const MAX_PACKAGES: usize = 10;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

/// How the AI may act inside the guest. Only the host viewer changes this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// The AI may act inside the guest.
    #[default]
    Together,
    /// Every change the AI wants to make waits for a click in the viewer.
    AskFirst,
    /// The AI cannot act.
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ApprovalRequest {
    InternetOn {
        reason: String,
    },
    InstallPackages {
        packages: Vec<String>,
        reason: String,
    },
    StudySite {
        origin: String,
    },
    Actions {
        summary: String,
    },
}

impl ApprovalRequest {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::InternetOn { reason } => validate_text("reason", reason, 300),
            Self::InstallPackages { packages, reason } => {
                validate_packages(packages)?;
                validate_text("reason", reason, 300)
            }
            Self::StudySite { origin } => validate_text("origin", origin, 300),
            Self::Actions { summary } => validate_text("summary", summary, 4000),
        }
    }

    /// Approving these also changes something on the host side of the boundary.
    pub fn needs_host(&self) -> bool {
        matches!(self, Self::InternetOn { .. } | Self::InstallPackages { .. })
    }

    pub fn digest(&self) -> String {
        sha256_hex(serde_json::to_string(self).unwrap_or_default().as_bytes())
    }
}

fn validate_text(label: &str, value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max {
        return Err(format!("{label} must be between 1 and {max} bytes"));
    }
    if value.chars().any(|ch| ch.is_control() && ch != '\n') {
        return Err(format!("{label} contains control characters"));
    }
    Ok(())
}

/// Debian package names only. No options, versions, paths, or URLs.
pub fn validate_packages(packages: &[String]) -> Result<(), String> {
    if packages.is_empty() || packages.len() > MAX_PACKAGES {
        return Err(format!("choose between 1 and {MAX_PACKAGES} packages"));
    }
    for name in packages {
        let bytes = name.as_bytes();
        let valid = (2..=64).contains(&bytes.len())
            && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
            && bytes.iter().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')
            })
            && !name.ends_with('-');
        if !valid {
            return Err("a package name is not a valid Debian package name".to_owned());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Denied,
    /// Approved and carried out.
    Done,
    Failed,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalItem {
    pub id: String,
    pub digest: String,
    pub request: ApprovalRequest,
    pub state: ApprovalState,
    pub created_ms: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityEvent {
    pub at_ms: u64,
    pub tool: String,
    pub detail: String,
    pub result: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiPointer {
    pub x: u32,
    pub y: u32,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSummary {
    pub workspace_id: String,
    pub project_name: String,
    pub stage: String,
}

/// Everything the viewer shows. It never contains the control token.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionView {
    pub mode: AiMode,
    pub private: bool,
    pub internet: bool,
    pub desktop_ready: bool,
    pub client_seen_ms: Option<u64>,
    pub busy: Option<String>,
    pub pointer: Option<AiPointer>,
    pub approvals: Vec<ApprovalItem>,
    pub events: Vec<ActivityEvent>,
    pub projects: Vec<ProjectSummary>,
    #[serde(default)]
    pub privacy: PrivacySettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlCommand {
    Mode {
        mode: AiMode,
    },
    Private {
        on: bool,
    },
    Decide {
        id: String,
        digest: String,
        approve: bool,
    },
    Finish {
        id: String,
        ok: bool,
        note: String,
    },
    /// The person's provider and privacy choices.
    Privacy {
        settings: PrivacySettings,
    },
}

#[derive(Debug, Default)]
pub struct SessionState {
    pub mode: AiMode,
    pub private: bool,
    pub client_seen_ms: Option<u64>,
    pub busy: Option<String>,
    pub pointer: Option<AiPointer>,
    approvals: VecDeque<ApprovalItem>,
    events: VecDeque<ActivityEvent>,
    next_id: u64,
    pub privacy: PrivacySettings,
}

impl SessionState {
    pub fn log(&mut self, tool: &str, detail: &str, result: &str) {
        self.client_seen_ms = Some(now_ms());
        self.events.push_back(ActivityEvent {
            at_ms: now_ms(),
            tool: tool.to_owned(),
            detail: clip(detail, 200),
            result: clip(result, 200),
        });
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }

    pub fn events(&self) -> Vec<ActivityEvent> {
        self.events.iter().cloned().collect()
    }

    pub fn approvals(&mut self) -> Vec<ApprovalItem> {
        self.expire(now_ms());
        self.approvals.iter().cloned().collect()
    }

    fn expire(&mut self, now: u64) {
        for item in &mut self.approvals {
            // The viewer may need a while to carry out an approved install.
            let limit = if item.state == ApprovalState::Approved && item.request.needs_host() {
                3 * APPROVAL_TTL_MS
            } else {
                APPROVAL_TTL_MS
            };
            if matches!(item.state, ApprovalState::Pending | ApprovalState::Approved)
                && now.saturating_sub(item.created_ms) > limit
            {
                item.state = ApprovalState::Expired;
            }
        }
    }

    /// Adds a request, or returns the live one that has exactly the same content.
    pub fn request(&mut self, request: ApprovalRequest) -> Result<ApprovalItem, String> {
        request.validate()?;
        self.expire(now_ms());
        let digest = request.digest();
        if let Some(existing) = self.approvals.iter().find(|item| {
            item.digest == digest
                && matches!(item.state, ApprovalState::Pending | ApprovalState::Approved)
        }) {
            return Ok(existing.clone());
        }
        if self
            .approvals
            .iter()
            .filter(|item| item.state == ApprovalState::Pending)
            .count()
            >= 6
        {
            return Err("too many requests are already waiting for the person".to_owned());
        }
        self.next_id += 1;
        let item = ApprovalItem {
            id: format!("ask-{}", self.next_id),
            digest,
            request,
            state: ApprovalState::Pending,
            created_ms: now_ms(),
            note: None,
        };
        self.approvals.push_back(item.clone());
        while self.approvals.len() > MAX_APPROVALS {
            self.approvals.pop_front();
        }
        Ok(item)
    }

    pub fn approval(&mut self, id: &str) -> Option<ApprovalItem> {
        self.expire(now_ms());
        self.approvals.iter().find(|item| item.id == id).cloned()
    }

    /// An approval covers one use of exactly what was shown.
    pub fn consume(&mut self, id: &str, digest: &str) -> Result<(), String> {
        self.expire(now_ms());
        let item = self
            .approvals
            .iter_mut()
            .find(|item| item.id == id && item.digest == digest)
            .ok_or("approval was not found")?;
        if item.state != ApprovalState::Approved {
            return Err("approval is not usable".to_owned());
        }
        item.state = ApprovalState::Done;
        Ok(())
    }

    /// Applies a command from the host viewer.
    pub fn control(&mut self, command: ControlCommand) -> Result<(), String> {
        match command {
            ControlCommand::Mode { mode } => {
                self.mode = mode;
                if mode == AiMode::Paused {
                    for item in &mut self.approvals {
                        if matches!(item.request, ApprovalRequest::Actions { .. })
                            && matches!(
                                item.state,
                                ApprovalState::Pending | ApprovalState::Approved
                            )
                        {
                            item.state = ApprovalState::Denied;
                            item.note = Some("AI control was paused".to_owned());
                        }
                    }
                }
                Ok(())
            }
            ControlCommand::Private { on } => {
                self.private = on;
                Ok(())
            }
            ControlCommand::Privacy { settings } => {
                self.privacy = settings.validate()?;
                Ok(())
            }
            ControlCommand::Decide {
                id,
                digest,
                approve,
            } => {
                self.expire(now_ms());
                let item = self
                    .approvals
                    .iter_mut()
                    .find(|item| item.id == id)
                    .ok_or("request was not found")?;
                if item.digest != digest {
                    return Err("request content does not match what was shown".to_owned());
                }
                if item.state != ApprovalState::Pending {
                    return Err("request is no longer waiting".to_owned());
                }
                item.state = if approve {
                    ApprovalState::Approved
                } else {
                    ApprovalState::Denied
                };
                Ok(())
            }
            ControlCommand::Finish { id, ok, note } => {
                let item = self
                    .approvals
                    .iter_mut()
                    .find(|item| item.id == id)
                    .ok_or("request was not found")?;
                if item.state != ApprovalState::Approved {
                    return Err("request was not approved".to_owned());
                }
                item.state = if ok {
                    ApprovalState::Done
                } else {
                    ApprovalState::Failed
                };
                item.note = Some(clip(&note, 300));
                Ok(())
            }
        }
    }
}

pub fn clip(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_owned()
    } else {
        let mut out: String = value.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> ApprovalRequest {
        ApprovalRequest::InternetOn {
            reason: "Read the docs".to_owned(),
        }
    }

    #[test]
    fn approval_is_bound_to_content_and_used_once() {
        let mut state = SessionState::default();
        let item = state.request(ask()).unwrap();
        assert_eq!(state.request(ask()).unwrap().id, item.id);
        assert!(state.consume(&item.id, &item.digest).is_err());
        let wrong = ControlCommand::Decide {
            id: item.id.clone(),
            digest: "0".repeat(64),
            approve: true,
        };
        assert!(state.control(wrong).is_err());
        state
            .control(ControlCommand::Decide {
                id: item.id.clone(),
                digest: item.digest.clone(),
                approve: true,
            })
            .unwrap();
        state.consume(&item.id, &item.digest).unwrap();
        assert!(state.consume(&item.id, &item.digest).is_err());
        assert_ne!(state.request(ask()).unwrap().id, item.id);
    }

    #[test]
    fn pausing_denies_waiting_actions() {
        let mut state = SessionState::default();
        let item = state
            .request(ApprovalRequest::Actions {
                summary: "click 10,10".to_owned(),
            })
            .unwrap();
        state
            .control(ControlCommand::Mode {
                mode: AiMode::Paused,
            })
            .unwrap();
        assert_eq!(
            state.approval(&item.id).unwrap().state,
            ApprovalState::Denied
        );
    }

    #[test]
    fn package_names_cannot_carry_options_or_paths() {
        for bad in [
            "--yes", "../x", "a b", "x;id", "gimp=1", "http://x", "A", "g-",
        ] {
            assert!(validate_packages(&[bad.to_owned()]).is_err(), "{bad}");
        }
        assert!(validate_packages(&["gimp".to_owned(), "g++".to_owned()]).is_ok());
    }

    #[test]
    fn waiting_requests_are_bounded() {
        let mut state = SessionState::default();
        for index in 0..6 {
            state
                .request(ApprovalRequest::Actions {
                    summary: format!("step {index}"),
                })
                .unwrap();
        }
        assert!(state.request(ask()).is_err());
    }
}
