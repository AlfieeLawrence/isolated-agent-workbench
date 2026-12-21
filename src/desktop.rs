use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    approval::{
        ActionApprovalSpec, ApprovalActionKind, ApprovalError, ApprovalGrant, ApprovalService,
        DataDisclosure,
    },
    provider::{DisplayAttachmentDescriptor, DisplayMode},
};

pub const DEFAULT_MAX_SCREENSHOT_WIDTH: u32 = 1920;
pub const DEFAULT_MAX_SCREENSHOT_HEIGHT: u32 = 1080;
pub const DEFAULT_MAX_TYPE_BYTES: u64 = 4096;

/// Typed guest desktop actions. Raw coordinates without a resolved target ID are
/// intentionally absent from this contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DesktopActionKind {
    Screenshot {
        max_width: u32,
        max_height: u32,
        redact_sensitive: bool,
    },
    Click {
        target_id: String,
    },
    TypeText {
        target_id: String,
        byte_length: u64,
        content_digest: String,
    },
    KeyChord {
        target_id: String,
        chord: String,
    },
    OpenApprovedUrl {
        origin: String,
    },
    LaunchApprovedApp {
        app_id: String,
    },
}

impl DesktopActionKind {
    pub fn is_read_only(&self) -> bool {
        matches!(self, Self::Screenshot { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopActionRequest {
    pub session_id: String,
    pub display: DisplayAttachmentDescriptor,
    pub action: DesktopActionKind,
    pub ttl_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopBoundaryPolicy {
    pub max_screenshot_width: u32,
    pub max_screenshot_height: u32,
    pub require_redaction: bool,
    pub max_type_bytes: u64,
    pub allowed_app_ids: BTreeSet<String>,
    pub allowed_url_origins: BTreeSet<String>,
}

impl Default for DesktopBoundaryPolicy {
    fn default() -> Self {
        Self {
            max_screenshot_width: DEFAULT_MAX_SCREENSHOT_WIDTH,
            max_screenshot_height: DEFAULT_MAX_SCREENSHOT_HEIGHT,
            require_redaction: true,
            max_type_bytes: DEFAULT_MAX_TYPE_BYTES,
            allowed_app_ids: BTreeSet::new(),
            allowed_url_origins: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopDecision {
    /// Policy verified for a future Linux guest desktop adapter; no live X11/Wayland
    /// display server is attached in this foundation slice.
    AuthorizedForFutureGuestAdapter {
        session_id: String,
        guest_id: String,
        read_only: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopError {
    HostIsolationViolation(String),
    NoIsolatedDisplay,
    InvalidRequest(String),
    PolicyViolation(String),
    RequiresHostApproval,
    ApprovalFailed(String),
}

impl std::fmt::Display for DesktopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HostIsolationViolation(msg) => write!(f, "host isolation violation: {msg}"),
            Self::NoIsolatedDisplay => {
                write!(f, "guest has no isolated virtual display attached")
            }
            Self::InvalidRequest(msg) => write!(f, "invalid desktop action request: {msg}"),
            Self::PolicyViolation(msg) => write!(f, "desktop policy violation: {msg}"),
            Self::RequiresHostApproval => {
                write!(
                    f,
                    "write or external desktop action requires independent host approval"
                )
            }
            Self::ApprovalFailed(msg) => write!(f, "desktop action approval failed: {msg}"),
        }
    }
}

impl std::error::Error for DesktopError {}

impl From<ApprovalError> for DesktopError {
    fn from(err: ApprovalError) -> Self {
        Self::ApprovalFailed(err.to_string())
    }
}

fn validate_identifier(label: &str, value: &str) -> Result<(), DesktopError> {
    if value.trim().is_empty()
        || value.len() > 128
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(DesktopError::InvalidRequest(format!(
            "{label} must be a non-empty identifier without whitespace or control characters"
        )));
    }
    Ok(())
}

/// Deny-by-default policy gate for future Linux guest desktop actions.
pub struct DesktopActionGate {
    policy: DesktopBoundaryPolicy,
}

impl DesktopActionGate {
    pub fn new(policy: DesktopBoundaryPolicy) -> Self {
        Self { policy }
    }

    fn verify_display_isolation(&self, req: &DesktopActionRequest) -> Result<(), DesktopError> {
        validate_identifier("session_id", &req.session_id)?;
        if req.display.host_display_access
            || req.display.host_input_passthrough
            || !req.display.viewer_surface_isolated
        {
            return Err(DesktopError::HostIsolationViolation(
                "guest desktop actions must never access the host display or host input".to_owned(),
            ));
        }
        if matches!(req.display.mode, DisplayMode::Headless) {
            return Err(DesktopError::NoIsolatedDisplay);
        }
        Ok(())
    }

    /// Evaluates a read-only guest display observation request against bounds and redaction policy.
    pub fn evaluate_read_only(
        &self,
        req: &DesktopActionRequest,
    ) -> Result<DesktopDecision, DesktopError> {
        self.verify_display_isolation(req)?;
        match &req.action {
            DesktopActionKind::Screenshot {
                max_width,
                max_height,
                redact_sensitive,
            } => {
                if *max_width == 0
                    || *max_height == 0
                    || *max_width > self.policy.max_screenshot_width
                    || *max_height > self.policy.max_screenshot_height
                {
                    return Err(DesktopError::PolicyViolation(format!(
                        "screenshot dimensions must be within {}x{}",
                        self.policy.max_screenshot_width, self.policy.max_screenshot_height
                    )));
                }
                if self.policy.require_redaction && !redact_sensitive {
                    return Err(DesktopError::PolicyViolation(
                        "sensitive-region redaction is required by desktop boundary policy"
                            .to_owned(),
                    ));
                }
                Ok(DesktopDecision::AuthorizedForFutureGuestAdapter {
                    session_id: req.session_id.clone(),
                    guest_id: req.display.guest_id.as_str().to_owned(),
                    read_only: true,
                })
            }
            _ => Err(DesktopError::RequiresHostApproval),
        }
    }

    /// Builds the exact `ActionApprovalSpec` required for a consequential desktop action.
    pub fn approval_spec_for(
        &self,
        req: &DesktopActionRequest,
    ) -> Result<ActionApprovalSpec, DesktopError> {
        self.verify_display_isolation(req)?;
        let guest_id = req.display.guest_id.as_str();
        match &req.action {
            DesktopActionKind::Screenshot { .. } => Err(DesktopError::InvalidRequest(
                "read-only screenshot does not require a write approval spec".to_owned(),
            )),
            DesktopActionKind::Click { target_id } => {
                validate_identifier("target_id", target_id)?;
                Ok(ActionApprovalSpec {
                    action: ApprovalActionKind::GuestDesktopInput,
                    target: format!("guest:{guest_id}:click:{target_id}"),
                    data_sent: DataDisclosure {
                        summary: format!("Click resolved guest target '{target_id}'"),
                        byte_length: 0,
                        content_digest: "sha256:none".to_owned(),
                    },
                    destination: format!("guest-display:{guest_id}"),
                    ttl_secs: req.ttl_secs,
                })
            }
            DesktopActionKind::TypeText {
                target_id,
                byte_length,
                content_digest,
            } => {
                validate_identifier("target_id", target_id)?;
                if *byte_length == 0 || *byte_length > self.policy.max_type_bytes {
                    return Err(DesktopError::PolicyViolation(format!(
                        "type_text byte_length must be between 1 and {}",
                        self.policy.max_type_bytes
                    )));
                }
                Ok(ActionApprovalSpec {
                    action: ApprovalActionKind::GuestDesktopInput,
                    target: format!("guest:{guest_id}:type:{target_id}"),
                    data_sent: DataDisclosure {
                        summary: format!(
                            "Type {byte_length} bytes into guest target '{target_id}'"
                        ),
                        byte_length: *byte_length,
                        content_digest: content_digest.clone(),
                    },
                    destination: format!("guest-display:{guest_id}"),
                    ttl_secs: req.ttl_secs,
                })
            }
            DesktopActionKind::KeyChord { target_id, chord } => {
                validate_identifier("target_id", target_id)?;
                validate_identifier("chord", chord)?;
                Ok(ActionApprovalSpec {
                    action: ApprovalActionKind::GuestDesktopInput,
                    target: format!("guest:{guest_id}:key_chord:{target_id}:{chord}"),
                    data_sent: DataDisclosure {
                        summary: format!("Send key chord '{chord}' to guest target '{target_id}'"),
                        byte_length: chord.len() as u64,
                        content_digest: "sha256:key-chord".to_owned(),
                    },
                    destination: format!("guest-display:{guest_id}"),
                    ttl_secs: req.ttl_secs,
                })
            }
            DesktopActionKind::OpenApprovedUrl { origin } => {
                if !origin.starts_with("https://")
                    || !self.policy.allowed_url_origins.contains(origin)
                {
                    return Err(DesktopError::PolicyViolation(format!(
                        "origin '{origin}' is not in the approved desktop URL allowlist"
                    )));
                }
                Ok(ActionApprovalSpec {
                    action: ApprovalActionKind::EnableGuestEgress,
                    target: format!("guest:{guest_id}:open_url"),
                    data_sent: DataDisclosure {
                        summary: format!("Open approved HTTPS origin '{origin}' in guest browser"),
                        byte_length: origin.len() as u64,
                        content_digest: "sha256:url-navigation".to_owned(),
                    },
                    destination: origin.clone(),
                    ttl_secs: req.ttl_secs,
                })
            }
            DesktopActionKind::LaunchApprovedApp { app_id } => {
                validate_identifier("app_id", app_id)?;
                if !self.policy.allowed_app_ids.contains(app_id) {
                    return Err(DesktopError::PolicyViolation(format!(
                        "app '{app_id}' is not in the approved guest application allowlist"
                    )));
                }
                Ok(ActionApprovalSpec {
                    action: ApprovalActionKind::GuestDesktopInput,
                    target: format!("guest:{guest_id}:launch_app:{app_id}"),
                    data_sent: DataDisclosure {
                        summary: format!("Launch approved guest app '{app_id}'"),
                        byte_length: 0,
                        content_digest: "sha256:app-launch".to_owned(),
                    },
                    destination: format!("guest-display:{guest_id}"),
                    ttl_secs: req.ttl_secs,
                })
            }
        }
    }

    /// Authorizes a write/input/external guest desktop action only after consuming
    /// an exact, unexpired, single-use `ApprovalGrant` from `ApprovalService`.
    pub fn authorize_write_action(
        &self,
        req: &DesktopActionRequest,
        approval_service: &mut ApprovalService,
        grant: &ApprovalGrant,
        now_epoch_secs: u64,
    ) -> Result<DesktopDecision, DesktopError> {
        let expected_spec = self.approval_spec_for(req)?;
        approval_service.consume_grant(grant, &expected_spec, now_epoch_secs)?;
        Ok(DesktopDecision::AuthorizedForFutureGuestAdapter {
            session_id: req.session_id.clone(),
            guest_id: req.display.guest_id.as_str().to_owned(),
            read_only: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        approval::{CallerActor, HostOperatorAuthority},
        provider::{GuestDisplayProtocol, GuestId},
    };

    fn isolated_display() -> DisplayAttachmentDescriptor {
        let guest_id: GuestId = serde_json::from_str("\"guest-1\"").unwrap();
        DisplayAttachmentDescriptor {
            guest_id,
            mode: DisplayMode::IsolatedGuestDisplay {
                protocol: GuestDisplayProtocol::X11Virtual,
            },
            viewer_surface_isolated: true,
            host_display_access: false,
            host_input_passthrough: false,
        }
    }

    #[test]
    fn rejects_host_display_or_headless_and_enforces_screenshot_bounds() {
        let gate = DesktopActionGate::new(DesktopBoundaryPolicy::default());

        let mut bad_display = isolated_display();
        bad_display.host_display_access = true;
        let req = DesktopActionRequest {
            session_id: "sess-1".to_owned(),
            display: bad_display,
            action: DesktopActionKind::Screenshot {
                max_width: 1280,
                max_height: 720,
                redact_sensitive: true,
            },
            ttl_secs: 60,
        };
        assert!(matches!(
            gate.evaluate_read_only(&req),
            Err(DesktopError::HostIsolationViolation(_))
        ));

        // Oversized screenshot fails policy.
        let oversized = DesktopActionRequest {
            session_id: "sess-1".to_owned(),
            display: isolated_display(),
            action: DesktopActionKind::Screenshot {
                max_width: 4096,
                max_height: 2160,
                redact_sensitive: true,
            },
            ttl_secs: 60,
        };
        assert!(matches!(
            gate.evaluate_read_only(&oversized),
            Err(DesktopError::PolicyViolation(_))
        ));

        // Disabling redaction fails policy.
        let unredacted = DesktopActionRequest {
            session_id: "sess-1".to_owned(),
            display: isolated_display(),
            action: DesktopActionKind::Screenshot {
                max_width: 1280,
                max_height: 720,
                redact_sensitive: false,
            },
            ttl_secs: 60,
        };
        assert!(matches!(
            gate.evaluate_read_only(&unredacted),
            Err(DesktopError::PolicyViolation(_))
        ));

        // Bounded, redacted screenshot passes read-only evaluation.
        let ok_req = DesktopActionRequest {
            session_id: "sess-1".to_owned(),
            display: isolated_display(),
            action: DesktopActionKind::Screenshot {
                max_width: 1280,
                max_height: 720,
                redact_sensitive: true,
            },
            ttl_secs: 60,
        };
        assert!(gate.evaluate_read_only(&ok_req).is_ok());
    }

    #[test]
    fn write_actions_require_allowlist_and_single_use_independent_approval() {
        let mut policy = DesktopBoundaryPolicy::default();
        policy.allowed_app_ids.insert("chromium-guest".to_owned());
        policy
            .allowed_url_origins
            .insert("https://example.test".to_owned());
        let gate = DesktopActionGate::new(policy);

        let click_req = DesktopActionRequest {
            session_id: "sess-2".to_owned(),
            display: isolated_display(),
            action: DesktopActionKind::Click {
                target_id: "btn-submit".to_owned(),
            },
            ttl_secs: 60,
        };

        // Read-only lane rejects write action.
        assert_eq!(
            gate.evaluate_read_only(&click_req),
            Err(DesktopError::RequiresHostApproval)
        );

        let mut approval_svc = ApprovalService::new();
        let caller = CallerActor::McpCaller {
            client_id: "cursor".to_owned(),
            session_id: "sess-2".to_owned(),
        };
        let operator =
            HostOperatorAuthority::new_host_verified("alfie", "workbench-approve").unwrap();
        let spec = gate.approval_spec_for(&click_req).unwrap();
        let req_id = approval_svc
            .submit_request(&caller, spec.clone(), 1000)
            .unwrap();
        let grant = approval_svc
            .approve_as_host_operator(&operator, &req_id, &spec, 1005)
            .unwrap();

        let decision = gate
            .authorize_write_action(&click_req, &mut approval_svc, &grant, 1010)
            .unwrap();
        assert_eq!(
            decision,
            DesktopDecision::AuthorizedForFutureGuestAdapter {
                session_id: "sess-2".to_owned(),
                guest_id: "guest-1".to_owned(),
                read_only: false,
            }
        );

        // Replay fails closed.
        assert!(matches!(
            gate.authorize_write_action(&click_req, &mut approval_svc, &grant, 1015),
            Err(DesktopError::ApprovalFailed(_))
        ));

        // Unallowlisted app fails policy before approval.
        let bad_app = DesktopActionRequest {
            session_id: "sess-2".to_owned(),
            display: isolated_display(),
            action: DesktopActionKind::LaunchApprovedApp {
                app_id: "unapproved-shell".to_owned(),
            },
            ttl_secs: 60,
        };
        assert!(matches!(
            gate.approval_spec_for(&bad_app),
            Err(DesktopError::PolicyViolation(_))
        ));
    }
}
