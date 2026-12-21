use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::{
    approval::{
        ActionApprovalSpec, ApprovalActionKind, ApprovalError, ApprovalRequestId, ApprovalState,
        CallerActor, HostOperatorAuthority,
    },
    broker::sha256_hex,
};

const STORE_SCHEMA_VERSION: u8 = 1;
static TOKEN_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredApprovalRecord {
    pub request_id: String,
    pub spec: ActionApprovalSpec,
    pub state: ApprovalState,
    pub submitted_by: String,
    pub submitted_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub decided_by: Option<String>,
    pub decision_reason: Option<String>,
    /// SHA-256 digest of the raw grant token. The raw token is never persisted on disk.
    pub grant_token_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAuditEvent {
    pub request_id: String,
    pub actor: String,
    pub action: ApprovalActionKind,
    pub target: String,
    pub destination: String,
    pub timestamp_epoch_secs: u64,
    pub outcome: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StorePayload {
    schema_version: u8,
    next_seq: u64,
    records: BTreeMap<String, StoredApprovalRecord>,
    audit_log: Vec<StoredAuditEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreFile {
    payload: StorePayload,
    integrity_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSummaryView {
    pub request_id: String,
    pub effective_state: String,
    pub action: ApprovalActionKind,
    pub target: String,
    pub data_summary: String,
    pub data_bytes: u64,
    pub data_digest: String,
    pub destination: String,
    pub submitted_by: String,
    pub expires_at_epoch_secs: u64,
    pub decided_by: Option<String>,
    pub decision_reason: Option<String>,
}

/// Receipt returned to the host operator when approving a request.
/// Raw token is redacted in `Debug` output and never written to the store file.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedGrantReceipt {
    pub request_id: ApprovalRequestId,
    pub approved_by: String,
    pub expires_at_epoch_secs: u64,
    pub grant_token_sha256: String,
    raw_grant_token: String,
}

impl IssuedGrantReceipt {
    pub fn raw_token_for_host_handoff(&self) -> &str {
        &self.raw_grant_token
    }
}

impl std::fmt::Debug for IssuedGrantReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedGrantReceipt")
            .field("request_id", &self.request_id)
            .field("approved_by", &self.approved_by)
            .field("expires_at_epoch_secs", &self.expires_at_epoch_secs)
            .field("grant_token_sha256", &self.grant_token_sha256)
            .field("raw_grant_token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalStoreError {
    Approval(ApprovalError),
    IntegrityViolation(String),
    Io(String),
}

impl std::fmt::Display for ApprovalStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Approval(err) => write!(f, "{err}"),
            Self::IntegrityViolation(msg) => write!(f, "approval store integrity violation: {msg}"),
            Self::Io(msg) => write!(f, "approval store I/O error: {msg}"),
        }
    }
}

impl std::error::Error for ApprovalStoreError {}

impl From<ApprovalError> for ApprovalStoreError {
    fn from(err: ApprovalError) -> Self {
        Self::Approval(err)
    }
}

fn actor_label(caller: &CallerActor) -> String {
    match caller {
        CallerActor::McpCaller {
            client_id,
            session_id,
        } => format!("mcp:{client_id}:{session_id}"),
        CallerActor::ModelPlanner { session_id } => format!("model:{session_id}"),
    }
}

fn compute_payload_digest(payload: &StorePayload) -> Result<String, ApprovalStoreError> {
    let serialized = serde_json::to_vec(payload)
        .map_err(|e| ApprovalStoreError::Io(format!("serialize store payload: {e}")))?;
    Ok(sha256_hex(&serialized))
}

/// File-backed atomic JSON approval store shared between the host request queue
/// and the separate host-only `workbench-approve` operator CLI.
pub struct ApprovalStore {
    path: PathBuf,
}

impl ApprovalStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load_payload(&self) -> Result<StorePayload, ApprovalStoreError> {
        if !self.path.exists() {
            return Ok(StorePayload {
                schema_version: STORE_SCHEMA_VERSION,
                next_seq: 1,
                records: BTreeMap::new(),
                audit_log: Vec::new(),
            });
        }
        let bytes = fs::read(&self.path)
            .map_err(|e| ApprovalStoreError::Io(format!("read store file: {e}")))?;
        let file: StoreFile = serde_json::from_slice(&bytes).map_err(|e| {
            ApprovalStoreError::IntegrityViolation(format!("invalid store JSON: {e}"))
        })?;
        if file.payload.schema_version != STORE_SCHEMA_VERSION {
            return Err(ApprovalStoreError::IntegrityViolation(format!(
                "unsupported store schema_version {}",
                file.payload.schema_version
            )));
        }
        let expected = compute_payload_digest(&file.payload)?;
        if !bool::from(expected.as_bytes().ct_eq(file.integrity_sha256.as_bytes())) {
            return Err(ApprovalStoreError::IntegrityViolation(
                "store integrity_sha256 mismatch; file may have been tampered with".to_owned(),
            ));
        }
        Ok(file.payload)
    }

    fn save_payload(&self, payload: StorePayload) -> Result<(), ApprovalStoreError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| ApprovalStoreError::Io(format!("create store dir: {e}")))?;
        }
        let integrity_sha256 = compute_payload_digest(&payload)?;
        let file = StoreFile {
            payload,
            integrity_sha256,
        };
        let bytes = serde_json::to_vec_pretty(&file)
            .map_err(|e| ApprovalStoreError::Io(format!("serialize store file: {e}")))?;

        let nonce = TOKEN_NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(
            "{}.tmp.{}.{}",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("approvals.json"),
            std::process::id(),
            nonce
        );
        let tmp_path = self.path.with_file_name(tmp_name);
        fs::write(&tmp_path, bytes)
            .map_err(|e| ApprovalStoreError::Io(format!("write temp store file: {e}")))?;
        fs::rename(&tmp_path, &self.path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            ApprovalStoreError::Io(format!("atomic rename store file: {e}"))
        })?;
        Ok(())
    }

    /// Untrusted MCP or model callers may enqueue a request, never approve it.
    pub fn enqueue_request(
        &self,
        caller: &CallerActor,
        spec: ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<ApprovalRequestId, ApprovalStoreError> {
        spec.validate()?;
        let expires_at = now_epoch_secs
            .checked_add(spec.ttl_secs)
            .ok_or_else(|| ApprovalError::InvalidRequest("expiry timestamp overflow".to_owned()))?;

        let mut payload = self.load_payload()?;
        let seq = payload.next_seq;
        payload.next_seq += 1;
        let id_str = format!("appr-{seq}");
        let actor = actor_label(caller);

        payload.audit_log.push(StoredAuditEvent {
            request_id: id_str.clone(),
            actor: actor.clone(),
            action: spec.action,
            target: spec.target.clone(),
            destination: spec.destination.clone(),
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "submitted".to_owned(),
            reason: None,
        });

        payload.records.insert(
            id_str.clone(),
            StoredApprovalRecord {
                request_id: id_str.clone(),
                spec,
                state: ApprovalState::Pending,
                submitted_by: actor,
                submitted_at_epoch_secs: now_epoch_secs,
                expires_at_epoch_secs: expires_at,
                decided_by: None,
                decision_reason: None,
                grant_token_sha256: None,
            },
        );

        self.save_payload(payload)?;
        serde_json::from_value(serde_json::Value::String(id_str))
            .map_err(|e| ApprovalStoreError::Io(format!("construct request id: {e}")))
    }

    /// Explicitly forbids any caller self-approval attempt and records it in the audit trail.
    pub fn attempt_caller_approval(
        &self,
        caller: &CallerActor,
        request_id: &str,
        now_epoch_secs: u64,
    ) -> Result<IssuedGrantReceipt, ApprovalStoreError> {
        let mut payload = self.load_payload()?;
        if let Some(record) = payload.records.get(request_id) {
            payload.audit_log.push(StoredAuditEvent {
                request_id: request_id.to_owned(),
                actor: actor_label(caller),
                action: record.spec.action,
                target: record.spec.target.clone(),
                destination: record.spec.destination.clone(),
                timestamp_epoch_secs: now_epoch_secs,
                outcome: "rejected_self_approval".to_owned(),
                reason: Some("models and MCP callers cannot approve requests".to_owned()),
            });
            self.save_payload(payload)?;
        }
        Err(ApprovalStoreError::Approval(
            ApprovalError::SelfApprovalForbidden,
        ))
    }

    pub fn list_requests(
        &self,
        now_epoch_secs: u64,
    ) -> Result<Vec<ApprovalSummaryView>, ApprovalStoreError> {
        let payload = self.load_payload()?;
        let mut views = Vec::with_capacity(payload.records.len());
        for rec in payload.records.values() {
            let effective_state = match rec.state {
                ApprovalState::Pending | ApprovalState::Approved
                    if now_epoch_secs >= rec.expires_at_epoch_secs =>
                {
                    "expired".to_owned()
                }
                ApprovalState::Pending => "pending".to_owned(),
                ApprovalState::Approved => "approved".to_owned(),
                ApprovalState::Denied => "denied".to_owned(),
                ApprovalState::Revoked => "revoked".to_owned(),
                ApprovalState::Consumed => "consumed".to_owned(),
            };
            views.push(ApprovalSummaryView {
                request_id: rec.request_id.clone(),
                effective_state,
                action: rec.spec.action,
                target: rec.spec.target.clone(),
                data_summary: rec.spec.data_sent.summary.clone(),
                data_bytes: rec.spec.data_sent.byte_length,
                data_digest: rec.spec.data_sent.content_digest.clone(),
                destination: rec.spec.destination.clone(),
                submitted_by: rec.submitted_by.clone(),
                expires_at_epoch_secs: rec.expires_at_epoch_secs,
                decided_by: rec.decided_by.clone(),
                decision_reason: rec.decision_reason.clone(),
            });
        }
        Ok(views)
    }

    pub fn approve_as_host_operator(
        &self,
        operator: &HostOperatorAuthority,
        request_id: &str,
        now_epoch_secs: u64,
    ) -> Result<IssuedGrantReceipt, ApprovalStoreError> {
        let mut payload = self.load_payload()?;
        let record = payload.records.get_mut(request_id).ok_or_else(|| {
            ApprovalError::InvalidRequest(format!("approval request '{request_id}' not found"))
        })?;

        if record.state != ApprovalState::Pending {
            return Err(ApprovalStoreError::Approval(ApprovalError::AlreadyDecided(
                record.state,
            )));
        }
        if now_epoch_secs >= record.expires_at_epoch_secs {
            return Err(ApprovalStoreError::Approval(ApprovalError::Expired));
        }

        let nonce = TOKEN_NONCE.fetch_add(1, Ordering::Relaxed);
        let seed = format!(
            "grant|{}|{}|{}|{}|{}|{}",
            request_id,
            operator.operator_id(),
            now_epoch_secs,
            record.expires_at_epoch_secs,
            std::process::id(),
            nonce
        );
        let raw_grant_token = sha256_hex(seed.as_bytes());
        let grant_token_sha256 = sha256_hex(raw_grant_token.as_bytes());

        record.state = ApprovalState::Approved;
        record.decided_by = Some(operator.operator_id().to_owned());
        record.grant_token_sha256 = Some(grant_token_sha256.clone());

        let action = record.spec.action;
        let target = record.spec.target.clone();
        let destination = record.spec.destination.clone();
        let expires_at = record.expires_at_epoch_secs;

        payload.audit_log.push(StoredAuditEvent {
            request_id: request_id.to_owned(),
            actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
            action,
            target,
            destination,
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "approved".to_owned(),
            reason: None,
        });

        self.save_payload(payload)?;
        let typed_id: ApprovalRequestId =
            serde_json::from_value(serde_json::Value::String(request_id.to_owned()))
                .map_err(|e| ApprovalStoreError::Io(format!("construct request id: {e}")))?;
        Ok(IssuedGrantReceipt {
            request_id: typed_id,
            approved_by: operator.operator_id().to_owned(),
            expires_at_epoch_secs: expires_at,
            grant_token_sha256,
            raw_grant_token,
        })
    }

    pub fn deny_as_host_operator(
        &self,
        operator: &HostOperatorAuthority,
        request_id: &str,
        reason: &str,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalStoreError> {
        if reason.trim().is_empty() {
            return Err(ApprovalStoreError::Approval(ApprovalError::InvalidRequest(
                "deny reason must be non-empty".to_owned(),
            )));
        }
        let mut payload = self.load_payload()?;
        let record = payload.records.get_mut(request_id).ok_or_else(|| {
            ApprovalError::InvalidRequest(format!("approval request '{request_id}' not found"))
        })?;
        if record.state != ApprovalState::Pending {
            return Err(ApprovalStoreError::Approval(ApprovalError::AlreadyDecided(
                record.state,
            )));
        }
        record.state = ApprovalState::Denied;
        record.decided_by = Some(operator.operator_id().to_owned());
        record.decision_reason = Some(reason.to_owned());
        record.grant_token_sha256 = None;

        let action = record.spec.action;
        let target = record.spec.target.clone();
        let destination = record.spec.destination.clone();

        payload.audit_log.push(StoredAuditEvent {
            request_id: request_id.to_owned(),
            actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
            action,
            target,
            destination,
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "denied".to_owned(),
            reason: Some(reason.to_owned()),
        });
        self.save_payload(payload)
    }

    pub fn revoke_as_host_operator(
        &self,
        operator: &HostOperatorAuthority,
        request_id: &str,
        reason: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalStoreError> {
        let mut payload = self.load_payload()?;
        let record = payload.records.get_mut(request_id).ok_or_else(|| {
            ApprovalError::InvalidRequest(format!("approval request '{request_id}' not found"))
        })?;
        match record.state {
            ApprovalState::Pending | ApprovalState::Approved => {
                record.state = ApprovalState::Revoked;
                record.decided_by = Some(operator.operator_id().to_owned());
                record.decision_reason = reason.map(ToOwned::to_owned);
                record.grant_token_sha256 = None;

                let action = record.spec.action;
                let target = record.spec.target.clone();
                let destination = record.spec.destination.clone();

                payload.audit_log.push(StoredAuditEvent {
                    request_id: request_id.to_owned(),
                    actor: format!("host:{}:{}", operator.operator_id(), operator.surface()),
                    action,
                    target,
                    destination,
                    timestamp_epoch_secs: now_epoch_secs,
                    outcome: "revoked".to_owned(),
                    reason: reason.map(ToOwned::to_owned),
                });
                self.save_payload(payload)
            }
            other => Err(ApprovalStoreError::Approval(ApprovalError::AlreadyDecided(
                other,
            ))),
        }
    }

    pub fn consume_grant(
        &self,
        request_id: &str,
        raw_grant_token: &str,
        actual_spec: &ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<(), ApprovalStoreError> {
        let mut payload = self.load_payload()?;
        let record = payload.records.get_mut(request_id).ok_or_else(|| {
            ApprovalError::InvalidRequest(format!("approval request '{request_id}' not found"))
        })?;

        match record.state {
            ApprovalState::Approved => {}
            ApprovalState::Revoked => {
                return Err(ApprovalStoreError::Approval(ApprovalError::Revoked));
            }
            ApprovalState::Consumed => {
                return Err(ApprovalStoreError::Approval(ApprovalError::AlreadyConsumed));
            }
            other => {
                return Err(ApprovalStoreError::Approval(ApprovalError::NotApproved(
                    other,
                )));
            }
        }

        let Some(expected_hash) = record.grant_token_sha256.as_deref() else {
            return Err(ApprovalStoreError::Approval(
                ApprovalError::InvalidGrantToken,
            ));
        };
        let actual_hash = sha256_hex(raw_grant_token.as_bytes());
        if !bool::from(expected_hash.as_bytes().ct_eq(actual_hash.as_bytes())) {
            return Err(ApprovalStoreError::Approval(
                ApprovalError::InvalidGrantToken,
            ));
        }
        if now_epoch_secs >= record.expires_at_epoch_secs {
            return Err(ApprovalStoreError::Approval(ApprovalError::Expired));
        }
        if &record.spec != actual_spec {
            return Err(ApprovalStoreError::Approval(ApprovalError::ScopeMismatch));
        }

        record.state = ApprovalState::Consumed;
        record.grant_token_sha256 = None;

        let action = record.spec.action;
        let target = record.spec.target.clone();
        let destination = record.spec.destination.clone();
        let decided_by = record.decided_by.clone().unwrap_or_default();

        payload.audit_log.push(StoredAuditEvent {
            request_id: request_id.to_owned(),
            actor: format!("grant:{decided_by}"),
            action,
            target,
            destination,
            timestamp_epoch_secs: now_epoch_secs,
            outcome: "consumed".to_owned(),
            reason: None,
        });
        self.save_payload(payload)
    }

    pub fn audit_trail(&self) -> Result<Vec<StoredAuditEvent>, ApprovalStoreError> {
        Ok(self.load_payload()?.audit_log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::DataDisclosure;

    fn temp_store(name: &str) -> (PathBuf, ApprovalStore) {
        let dir = std::env::temp_dir().join(format!(
            "iaw-approval-store-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("approvals.json");
        (dir, ApprovalStore::new(path))
    }

    fn sample_spec() -> ActionApprovalSpec {
        ActionApprovalSpec {
            action: ApprovalActionKind::WriteStagedOutputToHost,
            target: "task:1:export_manifest".to_owned(),
            data_sent: DataDisclosure {
                summary: "Apply 1 staged file".to_owned(),
                byte_length: 128,
                content_digest:
                    "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                        .to_owned(),
            },
            destination: "approved-export-root".to_owned(),
            ttl_secs: 120,
        }
    }

    #[test]
    fn persists_requests_enforces_operator_approval_and_blocks_tampering() {
        let (dir, store) = temp_store("lifecycle");
        let caller = CallerActor::McpCaller {
            client_id: "cursor".to_owned(),
            session_id: "s1".to_owned(),
        };
        let operator =
            HostOperatorAuthority::new_host_verified("alfie", "workbench-approve").unwrap();
        let spec = sample_spec();

        let req_id = store.enqueue_request(&caller, spec.clone(), 1000).unwrap();
        assert_eq!(
            store.attempt_caller_approval(&caller, req_id.as_str(), 1001),
            Err(ApprovalStoreError::Approval(
                ApprovalError::SelfApprovalForbidden
            ))
        );

        let receipt = store
            .approve_as_host_operator(&operator, req_id.as_str(), 1005)
            .unwrap();
        assert!(format!("{receipt:?}").contains("[REDACTED]"));

        // Raw grant token must never appear in the persisted JSON file.
        let disk_json = fs::read_to_string(store.path()).unwrap();
        assert!(!disk_json.contains(receipt.raw_token_for_host_handoff()));

        // Valid single-use consumption succeeds once.
        store
            .consume_grant(
                req_id.as_str(),
                receipt.raw_token_for_host_handoff(),
                &spec,
                1010,
            )
            .unwrap();
        assert_eq!(
            store.consume_grant(
                req_id.as_str(),
                receipt.raw_token_for_host_handoff(),
                &spec,
                1015,
            ),
            Err(ApprovalStoreError::Approval(ApprovalError::AlreadyConsumed))
        );

        // Tampering with the file on disk fails closed.
        let tampered = disk_json.replace("approved-export-root", "tampered-root");
        fs::write(store.path(), tampered).unwrap();
        assert!(matches!(
            store.list_requests(1020),
            Err(ApprovalStoreError::IntegrityViolation(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }
}
