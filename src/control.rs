use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    broker::sha256_hex,
    craft::{CraftSession, CraftStage, CraftTarget},
    desktop::{DEFAULT_MAX_SCREENSHOT_HEIGHT, DEFAULT_MAX_SCREENSHOT_WIDTH},
};

pub const MAX_TOOL_OUTPUT_BYTES: usize = 8192;
pub const TOOL_TIMEOUT_SECS: u64 = 3;
pub const MAX_IDENTIFIER_LEN: usize = 128;
pub const MAX_PROJECTS_PER_SESSION: usize = 8;
pub const SESSION_TTL_SECS: u64 = 3600;
pub const DEFAULT_OBSERVE_WIDTH: u32 = 1280;
pub const DEFAULT_OBSERVE_HEIGHT: u32 = 720;
pub const MAX_AUDIT_EVENTS: usize = 256;

const GUEST_ID: &str = "workbench-readonly-guest";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditMetadata {
    pub request_id: String,
    pub tool: String,
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
    pub actor: String,
    pub approval_state: String,
    pub timestamp_epoch_secs: u64,
    pub result_classification: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlError {
    InvalidRequest(String),
    StaleSession,
    SessionExpired,
    UnknownWorkspace,
    OwnershipMismatch,
    LimitExceeded(String),
    OutputTooLarge,
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(msg) => write!(f, "invalid request: {msg}"),
            Self::StaleSession => write!(f, "session_id is unknown or stale"),
            Self::SessionExpired => write!(f, "session has expired"),
            Self::UnknownWorkspace => write!(f, "workspace_id is unknown"),
            Self::OwnershipMismatch => {
                write!(f, "workspace_id is not owned by the supplied session_id")
            }
            Self::LimitExceeded(msg) => write!(f, "limit exceeded: {msg}"),
            Self::OutputTooLarge => write!(f, "tool output exceeded the response limit"),
        }
    }
}

impl std::error::Error for ControlError {}

#[derive(Debug, Clone)]
struct SessionRecord {
    session_id: String,
    created_at_epoch_secs: u64,
    expires_at_epoch_secs: u64,
}

#[derive(Debug)]
struct ProjectRecord {
    session_id: String,
    craft: CraftSession,
}

/// In-memory Phase 2 control plane. Records stay inside the MCP process and
/// never accept host paths, URLs, or write/action requests.
#[derive(Debug)]
pub struct ControlPlane {
    session: SessionRecord,
    projects: BTreeMap<String, ProjectRecord>,
    next_seq: u64,
    audit_log: Vec<AuditMetadata>,
}

impl Default for ControlPlane {
    fn default() -> Self {
        Self::new(current_epoch_secs())
    }
}

impl ControlPlane {
    pub fn new(now_epoch_secs: u64) -> Self {
        let session_id = mint_opaque_id("sess", 1, now_epoch_secs);
        Self {
            session: SessionRecord {
                session_id,
                created_at_epoch_secs: now_epoch_secs,
                expires_at_epoch_secs: now_epoch_secs.saturating_add(SESSION_TTL_SECS),
            },
            projects: BTreeMap::new(),
            next_seq: 2,
            audit_log: Vec::new(),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session.session_id
    }

    pub fn project_summaries(&self) -> Vec<(String, String, String)> {
        self.projects
            .iter()
            .map(|(workspace_id, record)| {
                (
                    workspace_id.clone(),
                    record.craft.project_name().unwrap_or("unnamed").to_owned(),
                    format!("{:?}", record.craft.stage()).to_ascii_lowercase(),
                )
            })
            .collect()
    }

    pub fn audit_log(&self) -> &[AuditMetadata] {
        &self.audit_log
    }

    pub fn desktop_status(
        &mut self,
        session_id: Option<&str>,
        now_epoch_secs: u64,
    ) -> Result<DesktopStatusReport, ControlError> {
        let request_id = self.next_request_id();
        let resolved = match session_id {
            Some(id) => self.require_session(id, now_epoch_secs)?,
            None => self.require_session(&self.session.session_id, now_epoch_secs)?,
        };
        let report = DesktopStatusReport {
            schema_version: 1,
            session_id: resolved.clone(),
            session_mode: "read_only".to_owned(),
            session_created_at_epoch_secs: self.session.created_at_epoch_secs,
            session_expires_at_epoch_secs: self.session.expires_at_epoch_secs,
            active_task: None,
            desktop: DesktopAvailability {
                available: true,
                provider: "isolated-guest-display".to_owned(),
                isolated_display_attached: true,
                host_display_access: false,
                host_input_passthrough: false,
            },
            permissions: DesktopPermissions {
                observe: "guest-display-metadata-only".to_owned(),
                input: "disabled".to_owned(),
                approval_channel: "host-only".to_owned(),
            },
            guest_id: GUEST_ID.to_owned(),
            audit: self.record_audit(
                request_id,
                "desktop_status",
                Some(resolved),
                None,
                now_epoch_secs,
                "ok",
            ),
        };
        Ok(report)
    }

    pub fn desktop_observe(
        &mut self,
        session_id: &str,
        max_width: Option<u32>,
        max_height: Option<u32>,
        redact_sensitive: Option<bool>,
        include_accessibility: Option<bool>,
        now_epoch_secs: u64,
    ) -> Result<DesktopObserveReport, ControlError> {
        let request_id = self.next_request_id();
        let resolved = self.require_session(session_id, now_epoch_secs)?;
        let width = max_width.unwrap_or(DEFAULT_OBSERVE_WIDTH);
        let height = max_height.unwrap_or(DEFAULT_OBSERVE_HEIGHT);
        if width == 0
            || height == 0
            || width > DEFAULT_MAX_SCREENSHOT_WIDTH
            || height > DEFAULT_MAX_SCREENSHOT_HEIGHT
        {
            self.record_audit(
                request_id,
                "desktop_observe",
                Some(resolved),
                None,
                now_epoch_secs,
                "denied",
            );
            return Err(ControlError::LimitExceeded(format!(
                "observe bounds must be within {DEFAULT_MAX_SCREENSHOT_WIDTH}x{DEFAULT_MAX_SCREENSHOT_HEIGHT}"
            )));
        }
        if redact_sensitive == Some(false) {
            self.record_audit(
                request_id,
                "desktop_observe",
                Some(resolved),
                None,
                now_epoch_secs,
                "denied",
            );
            return Err(ControlError::InvalidRequest(
                "sensitive-region redaction is required".to_owned(),
            ));
        }

        Ok(DesktopObserveReport {
            schema_version: 1,
            available: true,
            frame: None,
            accessibility: None,
            include_accessibility: include_accessibility.unwrap_or(false),
            reason: "isolated guest display is attached; pixel frames stay on the host viewer and host screen capture is forbidden"
                .to_owned(),
            redaction_required: true,
            requested_bounds: ObserveBounds {
                max_width: width,
                max_height: height,
            },
            provenance: ObservationProvenance {
                source: "guest-display".to_owned(),
                observed: true,
                inferred: false,
                guest_id: GUEST_ID.to_owned(),
                session_id: resolved.clone(),
                observed_at_epoch_secs: now_epoch_secs,
            },
            audit: self.record_audit(
                request_id,
                "desktop_observe",
                Some(resolved),
                None,
                now_epoch_secs,
                "ok",
            ),
        })
    }

    pub fn project_create(
        &mut self,
        session_id: &str,
        project_name: &str,
        now_epoch_secs: u64,
    ) -> Result<ProjectCreateReport, ControlError> {
        let request_id = self.next_request_id();
        let resolved = self.require_session(session_id, now_epoch_secs)?;
        validate_project_name(project_name)?;
        if self.projects.len() >= MAX_PROJECTS_PER_SESSION {
            self.record_audit(
                request_id,
                "project_create",
                Some(resolved),
                None,
                now_epoch_secs,
                "denied",
            );
            return Err(ControlError::LimitExceeded(format!(
                "at most {MAX_PROJECTS_PER_SESSION} in-memory projects are allowed per session"
            )));
        }

        let workspace_id = mint_opaque_id("ws", self.next_seq, now_epoch_secs);
        self.next_seq += 1;
        let craft = CraftSession::start_new_web_project(&workspace_id, project_name.trim())
            .map_err(|err| ControlError::InvalidRequest(err.to_string()))?;
        self.projects.insert(
            workspace_id.clone(),
            ProjectRecord {
                session_id: resolved.clone(),
                craft,
            },
        );

        Ok(ProjectCreateReport {
            schema_version: 1,
            session_id: resolved.clone(),
            workspace_id: workspace_id.clone(),
            project_name: project_name.trim().to_owned(),
            stage: CraftStage::Study,
            target_kind: "new_web_project".to_owned(),
            host_path_accepted: false,
            workspace_persistence: "in-memory-until-mcp-process-exit".to_owned(),
            audit: self.record_audit(
                request_id,
                "project_create",
                Some(resolved),
                Some(workspace_id),
                now_epoch_secs,
                "ok",
            ),
        })
    }

    pub fn project_status(
        &mut self,
        session_id: &str,
        workspace_id: &str,
        now_epoch_secs: u64,
    ) -> Result<ProjectStatusReport, ControlError> {
        let request_id = self.next_request_id();
        let resolved = self.require_session(session_id, now_epoch_secs)?;
        validate_opaque_id("workspace_id", workspace_id, "ws-")?;
        let record = self
            .projects
            .get(workspace_id)
            .ok_or(ControlError::UnknownWorkspace)?;
        if record.session_id != resolved {
            self.record_audit(
                request_id,
                "project_status",
                Some(resolved),
                Some(workspace_id.to_owned()),
                now_epoch_secs,
                "denied",
            );
            return Err(ControlError::OwnershipMismatch);
        }

        let project_name = record.craft.project_name().unwrap_or("unnamed").to_owned();
        let evidence_manifest = record
            .craft
            .evidence()
            .iter()
            .map(|item| EvidenceManifestEntry {
                source: item.source.clone(),
                evidence_path: item.evidence_path.clone(),
                artifact_digest: item.artifact_digest.clone(),
                is_observed: item.is_observed,
            })
            .collect();

        Ok(ProjectStatusReport {
            schema_version: 1,
            session_id: resolved.clone(),
            workspace_id: workspace_id.to_owned(),
            project_name,
            stage: record.craft.stage(),
            target_kind: match record.craft.target() {
                CraftTarget::NewWebProject { .. } => "new_web_project",
                CraftTarget::ApprovedWebsite { .. } => "approved_website",
            }
            .to_owned(),
            evidence_count: record.craft.evidence().len(),
            evidence_manifest,
            open_questions: record.craft.open_questions().to_vec(),
            output_artifact_count: record.craft.output_artifacts().len(),
            check_count: record.craft.checks().len(),
            inspected_targets_dir: crate::craft::INSPECTED_TARGETS_DIR.to_owned(),
            output_dir: crate::craft::OUTPUT_DIR.to_owned(),
            audit: self.record_audit(
                request_id,
                "project_status",
                Some(resolved),
                Some(workspace_id.to_owned()),
                now_epoch_secs,
                "ok",
            ),
        })
    }

    fn require_session(
        &self,
        session_id: &str,
        now_epoch_secs: u64,
    ) -> Result<String, ControlError> {
        validate_opaque_id("session_id", session_id, "sess-")?;
        if session_id != self.session.session_id {
            return Err(ControlError::StaleSession);
        }
        if now_epoch_secs >= self.session.expires_at_epoch_secs {
            return Err(ControlError::SessionExpired);
        }
        Ok(self.session.session_id.clone())
    }

    fn next_request_id(&mut self) -> String {
        let id = format!("req-{}", self.next_seq);
        self.next_seq += 1;
        id
    }

    fn record_audit(
        &mut self,
        request_id: String,
        tool: &str,
        session_id: Option<String>,
        workspace_id: Option<String>,
        timestamp_epoch_secs: u64,
        result_classification: &str,
    ) -> AuditMetadata {
        let event = AuditMetadata {
            request_id,
            tool: tool.to_owned(),
            session_id,
            workspace_id,
            actor: "mcp".to_owned(),
            approval_state: "not_required_read_only".to_owned(),
            timestamp_epoch_secs,
            result_classification: result_classification.to_owned(),
        };
        self.audit_log.push(event.clone());
        if self.audit_log.len() > MAX_AUDIT_EVENTS {
            let overflow = self.audit_log.len() - MAX_AUDIT_EVENTS;
            self.audit_log.drain(0..overflow);
        }
        event
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopAvailability {
    pub available: bool,
    pub provider: String,
    pub isolated_display_attached: bool,
    pub host_display_access: bool,
    pub host_input_passthrough: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopPermissions {
    pub observe: String,
    pub input: String,
    pub approval_channel: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopStatusReport {
    pub schema_version: u8,
    pub session_id: String,
    pub session_mode: String,
    pub session_created_at_epoch_secs: u64,
    pub session_expires_at_epoch_secs: u64,
    pub active_task: Option<String>,
    pub desktop: DesktopAvailability,
    pub permissions: DesktopPermissions,
    pub guest_id: String,
    pub audit: AuditMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObserveBounds {
    pub max_width: u32,
    pub max_height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationProvenance {
    pub source: String,
    pub observed: bool,
    pub inferred: bool,
    pub guest_id: String,
    pub session_id: String,
    pub observed_at_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopObserveReport {
    pub schema_version: u8,
    pub available: bool,
    pub frame: Option<String>,
    pub accessibility: Option<String>,
    pub include_accessibility: bool,
    pub reason: String,
    pub redaction_required: bool,
    pub requested_bounds: ObserveBounds,
    pub provenance: ObservationProvenance,
    pub audit: AuditMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateReport {
    pub schema_version: u8,
    pub session_id: String,
    pub workspace_id: String,
    pub project_name: String,
    pub stage: CraftStage,
    pub target_kind: String,
    pub host_path_accepted: bool,
    pub workspace_persistence: String,
    pub audit: AuditMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceManifestEntry {
    pub source: String,
    pub evidence_path: String,
    pub artifact_digest: String,
    pub is_observed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatusReport {
    pub schema_version: u8,
    pub session_id: String,
    pub workspace_id: String,
    pub project_name: String,
    pub stage: CraftStage,
    pub target_kind: String,
    pub evidence_count: usize,
    pub evidence_manifest: Vec<EvidenceManifestEntry>,
    pub open_questions: Vec<crate::craft::OpenQuestion>,
    pub output_artifact_count: usize,
    pub check_count: usize,
    pub inspected_targets_dir: String,
    pub output_dir: String,
    pub audit: AuditMetadata,
}

pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub fn encode_limited_json<T: Serialize>(value: &T) -> Result<String, ControlError> {
    let encoded = serde_json::to_string_pretty(value)
        .map_err(|_| ControlError::InvalidRequest("could not format tool output".to_owned()))?;
    if encoded.len() > MAX_TOOL_OUTPUT_BYTES {
        return Err(ControlError::OutputTooLarge);
    }
    Ok(encoded)
}

fn validate_opaque_id(label: &str, value: &str, prefix: &str) -> Result<(), ControlError> {
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_LEN
        || !value.starts_with(prefix)
        || value.bytes().any(|byte| {
            byte.is_ascii_control()
                || byte.is_ascii_whitespace()
                || matches!(byte, b'/' | b'\\' | b':' | b'.')
        })
    {
        return Err(ControlError::InvalidRequest(format!(
            "{label} must be an opaque identifier without paths, whitespace, or control characters"
        )));
    }
    Ok(())
}

fn validate_project_name(project_name: &str) -> Result<(), ControlError> {
    let name = project_name.trim();
    let lower = name.to_ascii_lowercase();
    if name.is_empty()
        || name.len() > MAX_IDENTIFIER_LEN
        || name
            .bytes()
            .any(|byte| byte.is_ascii_control() || matches!(byte, b'/' | b'\\' | b':'))
        || name.contains("..")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.contains("host_screen")
        || lower.contains("docker.sock")
    {
        return Err(ControlError::InvalidRequest(
            "project_name must be a short label; host paths, URLs, and traversal are rejected"
                .to_owned(),
        ));
    }
    CraftTarget::NewWebProject {
        project_name: name.to_owned(),
    }
    .validate()
    .map_err(|err| ControlError::InvalidRequest(err.to_string()))
}

fn mint_opaque_id(prefix: &str, seq: u64, now_epoch_secs: u64) -> String {
    let mut entropy = [0u8; 16];
    if File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut entropy))
        .is_err()
    {
        let fallback = format!(
            "{prefix}|{seq}|{now_epoch_secs}|{}|{}",
            std::process::id(),
            current_epoch_secs()
        );
        let digest = sha256_hex(fallback.as_bytes());
        return format!("{prefix}-{}", &digest[7..23]);
    }
    let digest = sha256_hex(
        format!(
            "{prefix}|{seq}|{now_epoch_secs}|{}|{}",
            std::process::id(),
            hex_encode(&entropy)
        )
        .as_bytes(),
    );
    format!("{prefix}-{}", &digest[7..23])
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_opaque_session_and_rejects_stale_or_path_like_ids() {
        let mut plane = ControlPlane::new(1_000);
        let session = plane.session_id().to_owned();
        assert!(session.starts_with("sess-"));
        assert!(!session.contains('/'));

        let status = plane.desktop_status(None, 1_001).unwrap();
        assert_eq!(status.session_id, session);
        assert!(status.desktop.available);
        assert!(status.desktop.isolated_display_attached);
        assert!(!status.desktop.host_display_access);
        assert_eq!(status.permissions.input, "disabled");

        assert_eq!(
            plane.desktop_status(Some("sess-deadbeef"), 1_002),
            Err(ControlError::StaleSession)
        );
        assert!(matches!(
            plane.desktop_observe("../etc/passwd", None, None, None, None, 1_003),
            Err(ControlError::InvalidRequest(_))
        ));
        assert_eq!(
            plane.desktop_status(Some(&session), 1_000 + SESSION_TTL_SECS),
            Err(ControlError::SessionExpired)
        );
    }

    #[test]
    fn observe_reports_guest_display_metadata_and_never_returns_pixels() {
        let mut plane = ControlPlane::new(2_000);
        let session = plane.session_id().to_owned();
        let report = plane
            .desktop_observe(
                &session,
                Some(1280),
                Some(720),
                Some(true),
                Some(false),
                2_001,
            )
            .unwrap();
        assert!(report.available);
        assert!(report.frame.is_none());
        assert!(report.accessibility.is_none());
        assert!(report.reason.contains("host screen capture is forbidden"));
        assert!(report.provenance.observed);
        assert!(!report.provenance.inferred);
        assert_eq!(report.audit.result_classification, "ok");
        assert_eq!(report.audit.approval_state, "not_required_read_only");

        assert!(matches!(
            plane.desktop_observe(&session, Some(4096), Some(2160), Some(true), None, 2_002),
            Err(ControlError::LimitExceeded(_))
        ));
        assert!(matches!(
            plane.desktop_observe(&session, Some(1280), Some(720), Some(false), None, 2_003),
            Err(ControlError::InvalidRequest(_))
        ));
    }

    #[test]
    fn project_create_assigns_workspace_ids_and_rejects_host_paths() {
        let mut plane = ControlPlane::new(3_000);
        let session = plane.session_id().to_owned();

        for bad in [
            "",
            "../secret",
            "C:\\Users\\alfie\\site",
            "/tmp/project",
            "https://example.test",
            "file:stream",
        ] {
            assert!(
                plane.project_create(&session, bad, 3_001).is_err(),
                "expected {bad:?} to be rejected"
            );
        }

        let created = plane.project_create(&session, "demo-site", 3_002).unwrap();
        assert!(created.workspace_id.starts_with("ws-"));
        assert!(!created.host_path_accepted);
        assert_eq!(created.stage, CraftStage::Study);
        assert_eq!(
            created.workspace_persistence,
            "in-memory-until-mcp-process-exit"
        );

        let status = plane
            .project_status(&session, &created.workspace_id, 3_003)
            .unwrap();
        assert_eq!(status.project_name, "demo-site");
        assert_eq!(status.evidence_count, 0);
        assert_eq!(status.inspected_targets_dir, "inspected_targets");
        assert_eq!(status.output_dir, "output");

        assert_eq!(
            plane.project_status("sess-othersession", &created.workspace_id, 3_004),
            Err(ControlError::StaleSession)
        );
        assert_eq!(
            plane.project_status(&session, "ws-missing", 3_005),
            Err(ControlError::UnknownWorkspace)
        );
    }

    #[test]
    fn project_limit_and_output_size_are_enforced() {
        let mut plane = ControlPlane::new(4_000);
        let session = plane.session_id().to_owned();
        for index in 0..MAX_PROJECTS_PER_SESSION {
            plane
                .project_create(&session, &format!("proj-{index}"), 4_001)
                .unwrap();
        }
        assert!(matches!(
            plane.project_create(&session, "one-too-many", 4_002),
            Err(ControlError::LimitExceeded(_))
        ));

        let oversized = "x".repeat(MAX_TOOL_OUTPUT_BYTES + 8);
        assert_eq!(
            encode_limited_json(&oversized),
            Err(ControlError::OutputTooLarge)
        );
    }
}
