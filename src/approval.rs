use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

pub const MIN_APPROVAL_TTL_SECS: u64 = 1;
pub const MAX_APPROVAL_TTL_SECS: u64 = 3600;

const FORBIDDEN_HOST_RESOURCES: &[&str] = &[
    "host_screen",
    "host_keyboard",
    "host_keychain",
    "host_browser_profile",
    "host_home_dir",
    "docker_socket",
    "vm_manager_socket",
    "/var/run/docker.sock",
    "//./pipe/docker_engine",
];

/// Opaque identifier for a pending or decided approval request.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ApprovalRequestId(String);

impl ApprovalRequestId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Untrusted caller identity (model or MCP client). Can submit requests,
/// never approve them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "actor", rename_all = "snake_case")]
pub enum CallerActor {
    McpCaller {
        client_id: String,
        session_id: String,
    },
    ModelPlanner {
        session_id: String,
    },
}

/// Unforgeable host-side operator authority. Intentionally does NOT implement
/// `Deserialize`, so an MCP or model payload cannot construct or forge it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostOperatorAuthority {
    operator_id: String,
    surface: String,
}

impl HostOperatorAuthority {
    /// Creates an operator authority from a verified host-side control surface.
    pub fn new_host_verified(
        operator_id: impl Into<String>,
        surface: impl Into<String>,
    ) -> Result<Self, ApprovalError> {
        let operator_id = operator_id.into();
        let surface = surface.into();
        if operator_id.trim().is_empty() || surface.trim().is_empty() {
            return Err(ApprovalError::InvalidRequest(
                "operator_id and host surface must be non-empty".to_owned(),
            ));
        }
        Ok(Self {
            operator_id,
            surface,
        })
    }

    pub fn operator_id(&self) -> &str {
        &self.operator_id
    }

    pub fn surface(&self) -> &str {
        &self.surface
    }
}

/// Typed consequential action classes that require independent host approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalActionKind {
    EnableGuestEgress,
    InstallGuestPackage,
    SendProjectDataToModel,
    WriteStagedOutputToHost,
    GuestDesktopInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataDisclosure {
    pub summary: String,
    pub byte_length: u64,
    pub content_digest: String,
}

impl DataDisclosure {
    pub fn validate(&self) -> Result<(), ApprovalError> {
        if self.summary.trim().is_empty() || self.summary.bytes().any(|b| b.is_ascii_control()) {
            return Err(ApprovalError::InvalidRequest(
                "data disclosure summary must be non-empty and free of control characters"
                    .to_owned(),
            ));
        }
        if self.content_digest.trim().is_empty()
            || self
                .content_digest
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(ApprovalError::InvalidRequest(
                "data disclosure content_digest must be a non-empty token".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Exact scope bound to an approval request and grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionApprovalSpec {
    pub action: ApprovalActionKind,
    pub target: String,
    pub data_sent: DataDisclosure,
    pub destination: String,
    pub ttl_secs: u64,
}

fn contains_forbidden_host_resource(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    FORBIDDEN_HOST_RESOURCES
        .iter()
        .any(|forbidden| lower.contains(forbidden))
}

impl ActionApprovalSpec {
    pub fn validate(&self) -> Result<(), ApprovalError> {
        if self.target.trim().is_empty() || self.target.bytes().any(|b| b.is_ascii_control()) {
            return Err(ApprovalError::InvalidRequest(
                "target must be non-empty and free of control characters".to_owned(),
            ));
        }
        if self.destination.trim().is_empty()
            || self.destination.bytes().any(|b| b.is_ascii_control())
        {
            return Err(ApprovalError::InvalidRequest(
                "destination must be non-empty and free of control characters".to_owned(),
            ));
        }
        if self.ttl_secs < MIN_APPROVAL_TTL_SECS || self.ttl_secs > MAX_APPROVAL_TTL_SECS {
            return Err(ApprovalError::InvalidRequest(format!(
                "ttl_secs must be between {MIN_APPROVAL_TTL_SECS} and {MAX_APPROVAL_TTL_SECS}"
            )));
        }
        if contains_forbidden_host_resource(&self.target)
            || contains_forbidden_host_resource(&self.destination)
        {
            return Err(ApprovalError::ForbiddenHostResource(
                "host screen, keyboard, keychain, browser profiles, home directory, Docker socket, and VM-manager control are unavailable to guests".to_owned(),
            ));
        }
        self.data_sent.validate()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Denied,
    Revoked,
    Consumed,
}

/// Single-use grant issued only by `ApprovalService::approve_as_host_operator`.
#[derive(Clone, PartialEq, Eq)]
pub struct ApprovalGrant {
    pub request_id: ApprovalRequestId,
    grant_token: String,
    pub approved_by: String,
    pub expires_at_epoch_secs: u64,
}

impl std::fmt::Debug for ApprovalGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalGrant")
            .field("request_id", &self.request_id)
            .field("grant_token", &"[REDACTED]")
            .field("approved_by", &self.approved_by)
            .field("expires_at_epoch_secs", &self.expires_at_epoch_secs)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalAuditEvent {
    pub request_id: ApprovalRequestId,
    pub actor: String,
    pub action: ApprovalActionKind,
    pub target: String,
    pub destination: String,
    pub timestamp_epoch_secs: u64,
    pub outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalError {
    InvalidRequest(String),
    ForbiddenHostResource(String),
    NotFound(ApprovalRequestId),
    SelfApprovalForbidden,
    InvalidGrantToken,
    AlreadyDecided(ApprovalState),
    NotApproved(ApprovalState),
    Revoked,
    AlreadyConsumed,
    Expired,
    ScopeMismatch,
}

impl std::fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(msg) => write!(f, "invalid approval request: {msg}"),
            Self::ForbiddenHostResource(msg) => write!(f, "forbidden host resource: {msg}"),
            Self::NotFound(id) => write!(f, "approval request {} not found", id.as_str()),
            Self::SelfApprovalForbidden => {
                write!(
                    f,
                    "models and MCP callers cannot approve their own requests"
                )
            }
            Self::InvalidGrantToken => write!(f, "approval grant token is invalid"),
            Self::AlreadyDecided(state) => {
                write!(f, "approval request is already in state {state:?}")
            }
            Self::NotApproved(state) => write!(f, "approval request is in state {state:?}"),
            Self::Revoked => write!(f, "approval grant has been revoked"),
            Self::AlreadyConsumed => write!(f, "approval grant has already been consumed"),
            Self::Expired => write!(f, "approval request or grant has expired"),
            Self::ScopeMismatch => {
                write!(
                    f,
                    "action, target, data disclosure, or destination does not match approved scope"
                )
            }
        }
    }
}

impl std::error::Error for ApprovalError {}

struct ApprovalRecord {
    spec: ActionApprovalSpec,
    state: ApprovalState,
    expires_at_epoch_secs: u64,
    grant_token: Option<String>,
}

/// Host-side approval coordinator enforcing out-of-band user approval.
pub struct ApprovalService {
    next_seq: u64,
    records: BTreeMap<ApprovalRequestId, ApprovalRecord>,
    audit_log: Vec<ApprovalAuditEvent>,
}

impl Default for ApprovalService {
    fn default() -> Self {
        Self::new()
    }
}

impl ApprovalService {
    pub fn new() -> Self {
        Self {
            next_seq: 1,
            records: BTreeMap::new(),
            audit_log: Vec::new(),
        }
    }

    pub fn audit_log(&self) -> &[ApprovalAuditEvent] {
        &self.audit_log
    }

    pub fn state(&self, request_id: &ApprovalRequestId) -> Option<ApprovalState> {
        self.records.get(request_id).map(|record| record.state)
    }

    pub fn submit_request(
        &mut self,
        caller: &CallerActor,
        spec: ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<ApprovalRequestId, ApprovalError> {
        spec.validate()?;
        let expires_at = now_epoch_secs
            .checked_add(spec.ttl_secs)
            .ok_or_else(|| ApprovalError::InvalidRequest("expiry timestamp overflow".to_owned()))?;

        let seq = self.next_seq;
        self.next_seq += 1;
        let id = ApprovalRequestId(format!("appr-{seq}"));

        let actor_label = match caller {
            CallerActor::McpCaller {
                client_id,
                session_id,
            } => format!("mcp:{client_id}:{session_id}"),
            CallerActor::ModelPlanner { session_id } => format!("model:{session_id}"),
        };

        self.audit_log.push(ApprovalAuditEvent {
            request_id: id.clone(),
            actor: actor_label,
            action: spec.action,
            target: spec.target.clone(),
            destination: spec.destination.clone(),
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "submitted".to_owned(),
        });

        self.records.insert(
            id.clone(),
            ApprovalRecord {
                spec,
                state: ApprovalState::Pending,
                expires_at_epoch_secs: expires_at,
                grant_token: None,
            },
        );
        Ok(id)
    }

    /// Explicitly rejects any attempt by a model or MCP caller to approve a request.
    pub fn attempt_caller_approval(
        &mut self,
        caller: &CallerActor,
        request_id: &ApprovalRequestId,
        now_epoch_secs: u64,
    ) -> Result<ApprovalGrant, ApprovalError> {
        if let Some(record) = self.records.get(request_id) {
            let actor_label = match caller {
                CallerActor::McpCaller {
                    client_id,
                    session_id,
                } => format!("mcp:{client_id}:{session_id}"),
                CallerActor::ModelPlanner { session_id } => format!("model:{session_id}"),
            };
            self.audit_log.push(ApprovalAuditEvent {
                request_id: request_id.clone(),
                actor: actor_label,
                action: record.spec.action,
                target: record.spec.target.clone(),
                destination: record.spec.destination.clone(),
                timestamp_epoch_secs: now_epoch_secs,
                outcome: "rejected_self_approval".to_owned(),
            });
        }
        Err(ApprovalError::SelfApprovalForbidden)
    }

    /// Approves a pending request using an independent host-side operator authority.
    /// Requires the operator to confirm the exact `ActionApprovalSpec`.
    pub fn approve_as_host_operator(
        &mut self,
        operator: &HostOperatorAuthority,
        request_id: &ApprovalRequestId,
        expected_spec: &ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<ApprovalGrant, ApprovalError> {
        let record = self
            .records
            .get_mut(request_id)
            .ok_or_else(|| ApprovalError::NotFound(request_id.clone()))?;

        if record.state != ApprovalState::Pending {
            return Err(ApprovalError::AlreadyDecided(record.state));
        }
        if now_epoch_secs >= record.expires_at_epoch_secs {
            return Err(ApprovalError::Expired);
        }
        if &record.spec != expected_spec {
            return Err(ApprovalError::ScopeMismatch);
        }

        let token = format!(
            "host-grant-{}-{}-{}",
            request_id.as_str(),
            now_epoch_secs,
            record.expires_at_epoch_secs
        );
        record.state = ApprovalState::Approved;
        record.grant_token = Some(token.clone());

        let action = record.spec.action;
        let target = record.spec.target.clone();
        let destination = record.spec.destination.clone();
        let expires_at = record.expires_at_epoch_secs;

        self.audit_log.push(ApprovalAuditEvent {
            request_id: request_id.clone(),
            actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
            action,
            target,
            destination,
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "approved".to_owned(),
        });

        Ok(ApprovalGrant {
            request_id: request_id.clone(),
            grant_token: token,
            approved_by: operator.operator_id().to_owned(),
            expires_at_epoch_secs: expires_at,
        })
    }

    pub fn deny_as_host_operator(
        &mut self,
        operator: &HostOperatorAuthority,
        request_id: &ApprovalRequestId,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalError> {
        let record = self
            .records
            .get_mut(request_id)
            .ok_or_else(|| ApprovalError::NotFound(request_id.clone()))?;

        if record.state != ApprovalState::Pending {
            return Err(ApprovalError::AlreadyDecided(record.state));
        }
        record.state = ApprovalState::Denied;
        record.grant_token = None;

        self.audit_log.push(ApprovalAuditEvent {
            request_id: request_id.clone(),
            actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
            action: record.spec.action,
            target: record.spec.target.clone(),
            destination: record.spec.destination.clone(),
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "denied".to_owned(),
        });
        Ok(())
    }

    pub fn revoke_as_host_operator(
        &mut self,
        operator: &HostOperatorAuthority,
        request_id: &ApprovalRequestId,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalError> {
        let record = self
            .records
            .get_mut(request_id)
            .ok_or_else(|| ApprovalError::NotFound(request_id.clone()))?;

        match record.state {
            ApprovalState::Pending | ApprovalState::Approved => {
                record.state = ApprovalState::Revoked;
                record.grant_token = None;
                self.audit_log.push(ApprovalAuditEvent {
                    request_id: request_id.clone(),
                    actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
                    action: record.spec.action,
                    target: record.spec.target.clone(),
                    destination: record.spec.destination.clone(),
                    timestamp_epoch_secs: now_epoch_secs,
                    outcome: "revoked".to_owned(),
                });
                Ok(())
            }
            other => Err(ApprovalError::AlreadyDecided(other)),
        }
    }

    /// Validates and consumes a single-use grant immediately before executing an action.
    /// Fails closed on expiry, revocation, replay, token mismatch, or scope tampering.
    pub fn consume_grant(
        &mut self,
        grant: &ApprovalGrant,
        actual_spec: &ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalError> {
        let record = self
            .records
            .get_mut(&grant.request_id)
            .ok_or_else(|| ApprovalError::NotFound(grant.request_id.clone()))?;

        match record.state {
            ApprovalState::Approved => {}
            ApprovalState::Revoked => return Err(ApprovalError::Revoked),
            ApprovalState::Consumed => return Err(ApprovalError::AlreadyConsumed),
            other => return Err(ApprovalError::NotApproved(other)),
        }

        let Some(stored_token) = record.grant_token.as_deref() else {
            return Err(ApprovalError::InvalidGrantToken);
        };
        if !bool::from(stored_token.as_bytes().ct_eq(grant.grant_token.as_bytes())) {
            return Err(ApprovalError::InvalidGrantToken);
        }

        if now_epoch_secs >= record.expires_at_epoch_secs {
            return Err(ApprovalError::Expired);
        }

        if &record.spec != actual_spec {
            return Err(ApprovalError::ScopeMismatch);
        }

        record.state = ApprovalState::Consumed;
        record.grant_token = None;

        self.audit_log.push(ApprovalAuditEvent {
            request_id: grant.request_id.clone(),
            actor: format!("grant:{}", grant.approved_by),
            action: record.spec.action,
            target: record.spec.target.clone(),
            destination: record.spec.destination.clone(),
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "consumed".to_owned(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_spec() -> ActionApprovalSpec {
        ActionApprovalSpec {
            action: ApprovalActionKind::WriteStagedOutputToHost,
            target: "staged/report.md -> export/report.md".to_owned(),
            data_sent: DataDisclosure {
                summary: "Generated markdown report".to_owned(),
                byte_length: 1024,
                content_digest: "sha256:abcdef0123456789".to_owned(),
            },
            destination: "export/report.md".to_owned(),
            ttl_secs: 120,
        }
    }

    fn caller() -> CallerActor {
        CallerActor::McpCaller {
            client_id: "cursor".to_owned(),
            session_id: "sess-1".to_owned(),
        }
    }

    fn operator() -> HostOperatorAuthority {
        HostOperatorAuthority::new_host_verified("alfie", "host-console").unwrap()
    }

    #[test]
    fn mcp_caller_cannot_approve_its_own_request() {
        let mut svc = ApprovalService::new();
        let req_id = svc.submit_request(&caller(), sample_spec(), 1000).unwrap();

        let err = svc
            .attempt_caller_approval(&caller(), &req_id, 1005)
            .unwrap_err();
        assert_eq!(err, ApprovalError::SelfApprovalForbidden);
        assert_eq!(svc.state(&req_id), Some(ApprovalState::Pending));
    }

    #[test]
    fn host_operator_approval_succeeds_once_for_exact_matching_scope() {
        let mut svc = ApprovalService::new();
        let spec = sample_spec();
        let req_id = svc.submit_request(&caller(), spec.clone(), 1000).unwrap();

        let grant = svc
            .approve_as_host_operator(&operator(), &req_id, &spec, 1010)
            .unwrap();
        assert!(format!("{grant:?}").contains("[REDACTED]"));

        assert!(svc.consume_grant(&grant, &spec, 1020).is_ok());
        assert_eq!(svc.state(&req_id), Some(ApprovalState::Consumed));

        // Replay must fail closed.
        assert_eq!(
            svc.consume_grant(&grant, &spec, 1025),
            Err(ApprovalError::AlreadyConsumed)
        );
    }

    #[test]
    fn rejects_expired_revoked_and_tampered_grants() {
        // Expiry test
        let mut svc = ApprovalService::new();
        let spec = sample_spec();
        let req_id = svc.submit_request(&caller(), spec.clone(), 1000).unwrap();
        let grant = svc
            .approve_as_host_operator(&operator(), &req_id, &spec, 1010)
            .unwrap();
        assert_eq!(
            svc.consume_grant(&grant, &spec, 1120),
            Err(ApprovalError::Expired)
        );

        // Revocation test
        let req_id2 = svc.submit_request(&caller(), spec.clone(), 2000).unwrap();
        let grant2 = svc
            .approve_as_host_operator(&operator(), &req_id2, &spec, 2005)
            .unwrap();
        svc.revoke_as_host_operator(&operator(), &req_id2, 2010)
            .unwrap();
        assert_eq!(
            svc.consume_grant(&grant2, &spec, 2015),
            Err(ApprovalError::Revoked)
        );

        // Tampering tests (action, target, data digest, destination)
        let req_id3 = svc.submit_request(&caller(), spec.clone(), 3000).unwrap();
        let grant3 = svc
            .approve_as_host_operator(&operator(), &req_id3, &spec, 3005)
            .unwrap();

        let mut tampered_target = spec.clone();
        tampered_target.target = "staged/other.md".to_owned();
        assert_eq!(
            svc.consume_grant(&grant3, &tampered_target, 3010),
            Err(ApprovalError::ScopeMismatch)
        );

        let mut tampered_digest = spec.clone();
        tampered_digest.data_sent.content_digest = "sha256:999999".to_owned();
        assert_eq!(
            svc.consume_grant(&grant3, &tampered_digest, 3010),
            Err(ApprovalError::ScopeMismatch)
        );

        let mut tampered_dest = spec.clone();
        tampered_dest.destination = "export/other.md".to_owned();
        assert_eq!(
            svc.consume_grant(&grant3, &tampered_dest, 3010),
            Err(ApprovalError::ScopeMismatch)
        );

        let mut tampered_action = spec.clone();
        tampered_action.action = ApprovalActionKind::EnableGuestEgress;
        assert_eq!(
            svc.consume_grant(&grant3, &tampered_action, 3010),
            Err(ApprovalError::ScopeMismatch)
        );
    }

    #[test]
    fn rejects_forbidden_host_resources() {
        let mut svc = ApprovalService::new();
        for forbidden in [
            "host_screen",
            "host_keyboard",
            "host_keychain",
            "host_browser_profile",
            "host_home_dir",
            "/var/run/docker.sock",
            "vm_manager_socket",
        ] {
            let mut spec = sample_spec();
            spec.target = forbidden.to_owned();
            assert!(matches!(
                svc.submit_request(&caller(), spec, 1000),
                Err(ApprovalError::ForbiddenHostResource(_))
            ));
        }
    }
}
