//! Sessions, projects, and audit records. Owned by the guest control service,
//! so a project survives an MCP client reconnecting.

use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    broker::sha256_hex,
    craft::{CraftSession, CraftTarget, INSPECTED_TARGETS_DIR, OUTPUT_DIR},
    session::ProjectSummary,
};

pub const MAX_TOOL_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_IDENTIFIER_LEN: usize = 128;
pub const MAX_PROJECTS: usize = 24;
pub const SESSION_TTL_SECS: u64 = 12 * 3600;
pub const MAX_AUDIT_EVENTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditMetadata {
    pub request_id: String,
    pub tool: String,
    pub session_id: String,
    pub workspace_id: Option<String>,
    pub actor: String,
    pub timestamp_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlError {
    InvalidRequest(String),
    StaleSession,
    UnknownWorkspace,
    LimitExceeded(String),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(msg) => write!(f, "invalid request: {msg}"),
            Self::StaleSession => write!(f, "session_id is unknown or stale"),
            Self::UnknownWorkspace => write!(f, "workspace_id is unknown"),
            Self::LimitExceeded(msg) => write!(f, "limit exceeded: {msg}"),
        }
    }
}

impl std::error::Error for ControlError {}

impl From<ControlError> for String {
    fn from(err: ControlError) -> Self {
        err.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub folder: String,
    pub craft: CraftSession,
    /// website, files, native_app, game, or protocol. Older projects are websites.
    #[serde(default = "website")]
    pub kind: String,
}

fn website() -> String {
    "website".to_owned()
}

#[derive(Debug)]
pub struct ControlPlane {
    session_id: String,
    expires_at: u64,
    projects: BTreeMap<String, Project>,
    next_seq: u64,
    audit_log: Vec<AuditMetadata>,
}

impl Default for ControlPlane {
    fn default() -> Self {
        Self::new(current_epoch_secs())
    }
}

impl ControlPlane {
    pub fn new(now: u64) -> Self {
        Self {
            session_id: mint_opaque_id("sess", 1, now),
            expires_at: now.saturating_add(SESSION_TTL_SECS),
            projects: BTreeMap::new(),
            next_seq: 2,
            audit_log: Vec::new(),
        }
    }

    /// Checks a supplied session ID. Leaving it out means the current session.
    pub fn enter(
        &mut self,
        tool: &str,
        session_id: Option<&str>,
        workspace_id: Option<&str>,
        now: u64,
    ) -> Result<String, ControlError> {
        if now >= self.expires_at {
            self.session_id = mint_opaque_id("sess", self.next_seq, now);
            self.expires_at = now.saturating_add(SESSION_TTL_SECS);
        }
        if let Some(id) = session_id {
            validate_opaque_id("session_id", id, "sess-")?;
            if id != self.session_id {
                return Err(ControlError::StaleSession);
            }
        }
        if let Some(id) = workspace_id {
            validate_opaque_id("workspace_id", id, "ws-")?;
            if !self.projects.contains_key(id) {
                return Err(ControlError::UnknownWorkspace);
            }
        }
        self.audit_log.push(AuditMetadata {
            request_id: format!("req-{}", self.next_seq),
            tool: tool.to_owned(),
            session_id: self.session_id.clone(),
            workspace_id: workspace_id.map(str::to_owned),
            actor: "mcp".to_owned(),
            timestamp_epoch_secs: now,
        });
        self.next_seq += 1;
        let extra = self.audit_log.len().saturating_sub(MAX_AUDIT_EVENTS);
        self.audit_log.drain(0..extra);
        Ok(self.session_id.clone())
    }

    pub fn audit_log(&self) -> &[AuditMetadata] {
        &self.audit_log
    }

    pub fn create_project(&mut self, name: &str, now: u64) -> Result<String, ControlError> {
        validate_project_name(name)?;
        if self.projects.len() >= MAX_PROJECTS {
            return Err(ControlError::LimitExceeded(format!(
                "at most {MAX_PROJECTS} projects"
            )));
        }
        let id = mint_opaque_id("ws", self.next_seq, now);
        self.next_seq += 1;
        let name = name.trim().to_owned();
        let craft = CraftSession::start_new_web_project(&id, &name)
            .map_err(|err| ControlError::InvalidRequest(err.to_string()))?;
        let folder = format!("projects/{}-{}", slug(&name), &id[id.len() - 5..]);
        self.projects.insert(
            id.clone(),
            Project {
                name,
                folder,
                craft,
                kind: "website".to_owned(),
            },
        );
        Ok(id)
    }

    /// Restores a project saved in the guest box. Invalid ones are ignored.
    pub fn restore(&mut self, project: Project) {
        let id = project.craft.workspace_id().to_owned();
        if validate_opaque_id("workspace_id", &id, "ws-").is_ok()
            && validate_project_name(&project.name).is_ok()
            && crate::craft::validate_workspace_relative_path(&project.folder).is_ok()
            && project.folder.starts_with("projects/")
            && self.projects.len() < MAX_PROJECTS
        {
            self.projects.entry(id).or_insert(project);
        }
    }

    /// Forgets projects whose folder is no longer in the guest box, for example
    /// because the person deleted it. Returns how many were forgotten.
    pub fn forget_missing(&mut self, folders: &[String]) -> usize {
        let before = self.projects.len();
        self.projects
            .retain(|_, project| folders.contains(&project.folder));
        before - self.projects.len()
    }

    pub fn project(&mut self, id: &str) -> Result<&mut Project, ControlError> {
        self.projects
            .get_mut(id)
            .ok_or(ControlError::UnknownWorkspace)
    }

    pub fn describe(&self, id: &str) -> Result<Value, ControlError> {
        let project = self
            .projects
            .get(id)
            .ok_or(ControlError::UnknownWorkspace)?;
        let craft = &project.craft;
        Ok(json!({
            "workspace_id": id,
            "project_name": project.name,
            "kind": project.kind,
            "stage": craft.stage(),
            "guest_box_folder": project.folder,
            "evidence_folder": format!("{}/{INSPECTED_TARGETS_DIR}", project.folder),
            "output_folder": format!("{}/{OUTPUT_DIR}", project.folder),
            "evidence": craft.evidence(),
            "decisions": craft.open_questions(),
            "output_files": craft.output_artifacts().iter().map(|a| &a.relative_path).collect::<Vec<_>>(),
            "checks": craft.checks(),
        }))
    }

    pub fn summaries(&self) -> Vec<ProjectSummary> {
        self.projects
            .iter()
            .map(|(id, project)| ProjectSummary {
                workspace_id: id.clone(),
                project_name: project.name.clone(),
                stage: format!("{:?}", project.craft.stage()).to_ascii_lowercase(),
            })
            .collect()
    }
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "project" } else { out }.to_owned()
}

pub fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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
    fn rejects_stale_path_like_and_unknown_ids() {
        let mut plane = ControlPlane::new(100);
        let session = plane.enter("desktop_status", None, None, 100).unwrap();
        assert!(session.starts_with("sess-"));
        assert!(plane.enter("x", Some(&session), None, 101).is_ok());
        assert_eq!(
            plane.enter("x", Some("sess-deadbeef"), None, 101),
            Err(ControlError::StaleSession)
        );
        assert!(matches!(
            plane.enter("x", Some("sess-../x"), None, 101),
            Err(ControlError::InvalidRequest(_))
        ));
        assert_eq!(
            plane.enter("x", None, Some("ws-none"), 101),
            Err(ControlError::UnknownWorkspace)
        );
    }

    #[test]
    fn sessions_rotate_when_they_expire() {
        let mut plane = ControlPlane::new(100);
        let first = plane.enter("x", None, None, 100).unwrap();
        let later = 100 + SESSION_TTL_SECS;
        assert_eq!(
            plane.enter("x", Some(&first), None, later),
            Err(ControlError::StaleSession)
        );
        assert_ne!(plane.enter("x", None, None, later).unwrap(), first);
    }

    #[test]
    fn projects_reject_host_paths_and_restore_from_a_saved_copy() {
        let mut plane = ControlPlane::new(100);
        for bad in ["C:/Users/alfie/site", "/home/x", "..", "https://x.test", ""] {
            assert!(plane.create_project(bad, 100).is_err(), "{bad}");
        }
        let id = plane.create_project("My demo Site!", 100).unwrap();
        let project = plane.project(&id).unwrap().clone();
        assert!(project.folder.starts_with("projects/my-demo-site-"));
        let saved = serde_json::to_string(&project).unwrap();
        let mut fresh = ControlPlane::new(200);
        fresh.restore(serde_json::from_str(&saved).unwrap());
        assert_eq!(fresh.describe(&id).unwrap()["stage"], "study");

        let mut hostile = project;
        hostile.folder = "projects/../../x".to_owned();
        let mut other = ControlPlane::new(200);
        other.restore(hostile);
        assert!(other.summaries().is_empty());
    }

    #[test]
    fn projects_deleted_from_the_guest_box_stop_counting() {
        let mut plane = ControlPlane::new(100);
        let mut folders = Vec::new();
        for index in 0..MAX_PROJECTS {
            let id = plane.create_project(&format!("p{index}"), 100).unwrap();
            folders.push(plane.project(&id).unwrap().folder.clone());
        }
        assert!(plane.create_project("one-more", 100).is_err());
        // The person deleted every project folder from outside.
        assert_eq!(plane.forget_missing(&[]), MAX_PROJECTS);
        assert!(plane.summaries().is_empty());
        let kept = plane.create_project("kept", 100).unwrap();
        let kept_folder = plane.project(&kept).unwrap().folder.clone();
        assert_eq!(plane.forget_missing(&[kept_folder]), 0);
        assert_eq!(plane.summaries().len(), 1);
        // A folder that is still there keeps its project.
    }

    #[test]
    fn project_and_audit_counts_are_bounded() {
        let mut plane = ControlPlane::new(100);
        for index in 0..MAX_PROJECTS {
            plane.create_project(&format!("p{index}"), 100).unwrap();
        }
        assert!(plane.create_project("one-more", 100).is_err());
        for _ in 0..MAX_AUDIT_EVENTS + 10 {
            plane.enter("x", None, None, 100).unwrap();
        }
        assert_eq!(plane.audit_log().len(), MAX_AUDIT_EVENTS);
    }
}
