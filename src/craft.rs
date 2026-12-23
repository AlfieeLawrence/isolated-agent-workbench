use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::approval::{
    ActionApprovalSpec, ApprovalActionKind, ApprovalError, ApprovalGrant, ApprovalService,
};

pub const INSPECTED_TARGETS_DIR: &str = "inspected_targets";
pub const OUTPUT_DIR: &str = "output";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CraftStage {
    Study,
    Build,
    Check,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CraftTarget {
    NewWebProject {
        project_name: String,
    },
    ApprovedWebsite {
        origin: String,
        egress_approval_id: String,
    },
}

impl CraftTarget {
    pub fn validate(&self) -> Result<(), CraftError> {
        match self {
            Self::NewWebProject { project_name } => {
                let name = project_name.trim();
                if name.is_empty()
                    || name.len() > 128
                    || name
                        .bytes()
                        .any(|b| b.is_ascii_control() || b == b'/' || b == b'\\')
                {
                    return Err(CraftError::InvalidTarget(
                        "project_name must be non-empty and free of path/control characters"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
            Self::ApprovedWebsite {
                origin,
                egress_approval_id,
            } => {
                if !origin.starts_with("https://")
                    || origin.len() <= "https://".len()
                    || origin
                        .bytes()
                        .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
                {
                    return Err(CraftError::InvalidTarget(
                        "approved website origin must be a valid https:// origin".to_owned(),
                    ));
                }
                if egress_approval_id.trim().is_empty() {
                    return Err(CraftError::InvalidTarget(
                        "approved website target requires a non-empty egress_approval_id"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provenance", rename_all = "snake_case")]
pub enum AssetProvenance {
    Original,
    UserSuppliedWithRights {
        rights_note: String,
        approval_id: String,
    },
    UnverifiedThirdParty {
        source: String,
    },
}

impl AssetProvenance {
    pub fn validate(&self) -> Result<(), CraftError> {
        match self {
            Self::Original => Ok(()),
            Self::UserSuppliedWithRights {
                rights_note,
                approval_id,
            } => {
                if rights_note.trim().is_empty() || approval_id.trim().is_empty() {
                    return Err(CraftError::UnverifiedAssetRejected(
                        "user-supplied assets require non-empty rights_note and approval_id"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
            Self::UnverifiedThirdParty { source } => Err(CraftError::UnverifiedAssetRejected(
                format!("unverified third-party asset '{source}' is not allowed in build output"),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyObservation {
    pub source: String,
    pub observed_at_epoch_secs: u64,
    pub is_observed: bool,
    pub summary: String,
    pub evidence_path: String,
    pub artifact_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenQuestion {
    pub id: String,
    pub question: String,
    pub blocking: bool,
    pub resolved_answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputArtifact {
    pub relative_path: String,
    pub byte_length: u64,
    pub content_digest: String,
    pub provenance: AssetProvenance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub name: String,
    pub passed: bool,
    pub viewport: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CraftSummary {
    pub workspace_id: String,
    pub stage: CraftStage,
    pub evidence_count: usize,
    pub output_artifact_count: usize,
    pub check_count: usize,
    pub remaining_open_questions: Vec<OpenQuestion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CraftError {
    InvalidTarget(String),
    InvalidWorkspacePath(String),
    TargetOutputSeparationViolation(String),
    UnverifiedAssetRejected(String),
    InvalidStageTransition {
        current: CraftStage,
        operation: &'static str,
    },
    MissingStudyEvidence,
    BlockingOpenQuestions(Vec<String>),
    MissingBuildArtifacts,
    ChecksIncompleteOrFailed(String),
    ApprovalRequired(String),
}

impl std::fmt::Display for CraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidTarget(msg) => write!(f, "invalid craft target: {msg}"),
            Self::InvalidWorkspacePath(msg) => write!(f, "invalid workspace path: {msg}"),
            Self::TargetOutputSeparationViolation(msg) => {
                write!(f, "target/output separation violation: {msg}")
            }
            Self::UnverifiedAssetRejected(msg) => write!(f, "unverified asset rejected: {msg}"),
            Self::InvalidStageTransition { current, operation } => {
                write!(f, "cannot {operation} while in craft stage {current:?}")
            }
            Self::MissingStudyEvidence => {
                write!(
                    f,
                    "cannot enter Build stage without recorded Study evidence"
                )
            }
            Self::BlockingOpenQuestions(ids) => {
                write!(
                    f,
                    "cannot proceed with unresolved blocking open questions: {}",
                    ids.join(", ")
                )
            }
            Self::MissingBuildArtifacts => {
                write!(f, "cannot enter Check stage without recorded build output")
            }
            Self::ChecksIncompleteOrFailed(msg) => write!(f, "checks incomplete or failed: {msg}"),
            Self::ApprovalRequired(msg) => write!(f, "host approval required: {msg}"),
        }
    }
}

impl std::error::Error for CraftError {}

impl From<ApprovalError> for CraftError {
    fn from(err: ApprovalError) -> Self {
        Self::ApprovalRequired(err.to_string())
    }
}

/// Validates a disposable workspace relative path and rejects traversal, absolute
/// paths, drive prefixes, and control characters.
pub fn validate_workspace_relative_path(raw: &str) -> Result<String, CraftError> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains(':')
        || raw.bytes().any(|b| b.is_ascii_control() || b == 0)
    {
        return Err(CraftError::InvalidWorkspacePath(
            "path must be a clean relative path without drive prefixes or control characters"
                .to_owned(),
        ));
    }

    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(CraftError::InvalidWorkspacePath(
                "path must not contain empty, '.', or '..' segments".to_owned(),
            ));
        }
        parts.push(segment);
    }
    Ok(parts.join("/"))
}

/// Enforces strict directory separation between `inspected_targets/` and `output/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub workspace_id: String,
}

impl WorkspaceLayout {
    pub fn new(workspace_id: impl Into<String>) -> Result<Self, CraftError> {
        let workspace_id = workspace_id.into();
        let clean = validate_workspace_relative_path(&workspace_id)?;
        if clean.contains('/') {
            return Err(CraftError::InvalidWorkspacePath(
                "workspace_id must be a single path segment".to_owned(),
            ));
        }
        Ok(Self {
            workspace_id: clean,
        })
    }

    pub fn inspected_target_path(&self, rel: &str) -> Result<String, CraftError> {
        let clean = validate_workspace_relative_path(rel)?;
        if clean == OUTPUT_DIR || clean.starts_with(&format!("{OUTPUT_DIR}/")) {
            return Err(CraftError::TargetOutputSeparationViolation(
                "inspected target evidence cannot be stored under output/".to_owned(),
            ));
        }
        if clean == INSPECTED_TARGETS_DIR || clean.starts_with(&format!("{INSPECTED_TARGETS_DIR}/"))
        {
            Ok(clean)
        } else {
            Ok(format!("{INSPECTED_TARGETS_DIR}/{clean}"))
        }
    }

    pub fn output_path(&self, rel: &str) -> Result<String, CraftError> {
        let clean = validate_workspace_relative_path(rel)?;
        if clean == INSPECTED_TARGETS_DIR || clean.starts_with(&format!("{INSPECTED_TARGETS_DIR}/"))
        {
            return Err(CraftError::TargetOutputSeparationViolation(
                "build output cannot be written into inspected_targets/".to_owned(),
            ));
        }
        if clean == OUTPUT_DIR || clean.starts_with(&format!("{OUTPUT_DIR}/")) {
            Ok(clean)
        } else {
            Ok(format!("{OUTPUT_DIR}/{clean}"))
        }
    }
}

/// Evidence-backed Study -> Build -> Check state machine for a disposable guest workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraftSession {
    layout: WorkspaceLayout,
    target: CraftTarget,
    stage: CraftStage,
    evidence: Vec<StudyObservation>,
    open_questions: Vec<OpenQuestion>,
    output_artifacts: Vec<OutputArtifact>,
    output_paths: BTreeSet<String>,
    checks: Vec<CheckResult>,
}

impl CraftSession {
    /// Starts a Craft session for a local new web project (no external egress needed).
    pub fn start_new_web_project(
        workspace_id: impl Into<String>,
        project_name: impl Into<String>,
    ) -> Result<Self, CraftError> {
        let layout = WorkspaceLayout::new(workspace_id)?;
        let target = CraftTarget::NewWebProject {
            project_name: project_name.into(),
        };
        target.validate()?;
        Ok(Self {
            layout,
            target,
            stage: CraftStage::Study,
            evidence: Vec::new(),
            open_questions: Vec::new(),
            output_artifacts: Vec::new(),
            output_paths: BTreeSet::new(),
            checks: Vec::new(),
        })
    }

    /// Starts a Craft session targeting an approved external website, requiring
    /// an independent host-operator `EnableGuestEgress` grant to be consumed first.
    pub fn start_approved_website_with_approval(
        workspace_id: impl Into<String>,
        origin: impl Into<String>,
        approval_service: &mut ApprovalService,
        grant: &ApprovalGrant,
        expected_spec: &ActionApprovalSpec,
        now_epoch_secs: u64,
    ) -> Result<Self, CraftError> {
        let origin = origin.into();
        if expected_spec.action != ApprovalActionKind::EnableGuestEgress {
            return Err(CraftError::ApprovalRequired(
                "external website study requires an EnableGuestEgress approval".to_owned(),
            ));
        }
        if expected_spec.destination != origin {
            return Err(CraftError::ApprovalRequired(
                "approval destination does not match website origin".to_owned(),
            ));
        }
        approval_service.consume_grant(grant, expected_spec, now_epoch_secs)?;

        let layout = WorkspaceLayout::new(workspace_id)?;
        let target = CraftTarget::ApprovedWebsite {
            origin,
            egress_approval_id: grant.request_id.as_str().to_owned(),
        };
        target.validate()?;
        Ok(Self {
            layout,
            target,
            stage: CraftStage::Study,
            evidence: Vec::new(),
            open_questions: Vec::new(),
            output_artifacts: Vec::new(),
            output_paths: BTreeSet::new(),
            checks: Vec::new(),
        })
    }

    pub fn workspace_id(&self) -> &str {
        &self.layout.workspace_id
    }

    pub fn project_name(&self) -> Option<&str> {
        match &self.target {
            CraftTarget::NewWebProject { project_name } => Some(project_name.as_str()),
            CraftTarget::ApprovedWebsite { .. } => None,
        }
    }

    pub fn stage(&self) -> CraftStage {
        self.stage
    }

    pub fn target(&self) -> &CraftTarget {
        &self.target
    }

    pub fn evidence(&self) -> &[StudyObservation] {
        &self.evidence
    }

    pub fn open_questions(&self) -> &[OpenQuestion] {
        &self.open_questions
    }

    pub fn output_artifacts(&self) -> &[OutputArtifact] {
        &self.output_artifacts
    }

    pub fn checks(&self) -> &[CheckResult] {
        &self.checks
    }

    pub fn record_study_observation(
        &mut self,
        mut observation: StudyObservation,
    ) -> Result<(), CraftError> {
        if self.stage != CraftStage::Study {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "record_study_observation",
            });
        }
        if observation.summary.trim().is_empty() || observation.source.trim().is_empty() {
            return Err(CraftError::InvalidTarget(
                "study observation requires non-empty source and summary".to_owned(),
            ));
        }
        observation.evidence_path = self
            .layout
            .inspected_target_path(&observation.evidence_path)?;
        self.evidence.push(observation);
        Ok(())
    }

    pub fn record_open_question(&mut self, question: OpenQuestion) -> Result<(), CraftError> {
        if matches!(self.stage, CraftStage::Completed) {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "record_open_question",
            });
        }
        if question.id.trim().is_empty() || question.question.trim().is_empty() {
            return Err(CraftError::InvalidTarget(
                "open question requires non-empty id and question".to_owned(),
            ));
        }
        self.open_questions.push(question);
        Ok(())
    }

    pub fn resolve_open_question(
        &mut self,
        id: &str,
        answer: impl Into<String>,
    ) -> Result<(), CraftError> {
        let answer = answer.into();
        if answer.trim().is_empty() {
            return Err(CraftError::InvalidTarget(
                "open question resolution answer must be non-empty".to_owned(),
            ));
        }
        let item = self
            .open_questions
            .iter_mut()
            .find(|q| q.id == id)
            .ok_or_else(|| CraftError::InvalidTarget(format!("open question '{id}' not found")))?;
        item.resolved_answer = Some(answer);
        Ok(())
    }

    pub fn begin_build(&mut self) -> Result<(), CraftError> {
        if self.stage != CraftStage::Study {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "begin_build",
            });
        }
        if self.evidence.is_empty() {
            return Err(CraftError::MissingStudyEvidence);
        }
        let blocking: Vec<String> = self
            .open_questions
            .iter()
            .filter(|q| q.blocking && q.resolved_answer.is_none())
            .map(|q| q.id.clone())
            .collect();
        if !blocking.is_empty() {
            return Err(CraftError::BlockingOpenQuestions(blocking));
        }
        self.stage = CraftStage::Build;
        Ok(())
    }

    pub fn record_output_artifact(
        &mut self,
        mut artifact: OutputArtifact,
    ) -> Result<(), CraftError> {
        if self.stage != CraftStage::Build {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "record_output_artifact",
            });
        }
        artifact.provenance.validate()?;
        artifact.relative_path = self.layout.output_path(&artifact.relative_path)?;
        if !self.output_paths.insert(artifact.relative_path.clone()) {
            self.output_artifacts
                .retain(|kept| kept.relative_path != artifact.relative_path);
        }
        self.output_artifacts.push(artifact);
        Ok(())
    }

    /// Goes back to Study or Build so evidence, fixes, or changes can be added.
    /// Earlier check results no longer count.
    pub fn reopen(&mut self, stage: CraftStage) -> Result<(), CraftError> {
        if !matches!(stage, CraftStage::Study | CraftStage::Build)
            || (stage == CraftStage::Build && self.stage == CraftStage::Study)
        {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "reopen",
            });
        }
        self.stage = stage;
        self.checks.clear();
        Ok(())
    }

    pub fn begin_check(&mut self) -> Result<(), CraftError> {
        if self.stage != CraftStage::Build {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "begin_check",
            });
        }
        if self.output_artifacts.is_empty() {
            return Err(CraftError::MissingBuildArtifacts);
        }
        self.stage = CraftStage::Check;
        Ok(())
    }

    pub fn record_check_result(&mut self, result: CheckResult) -> Result<(), CraftError> {
        if self.stage != CraftStage::Check {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "record_check_result",
            });
        }
        if result.name.trim().is_empty() {
            return Err(CraftError::InvalidTarget(
                "check result name must be non-empty".to_owned(),
            ));
        }
        self.checks.push(result);
        Ok(())
    }

    pub fn complete_check(&mut self) -> Result<CraftSummary, CraftError> {
        if self.stage != CraftStage::Check {
            return Err(CraftError::InvalidStageTransition {
                current: self.stage,
                operation: "complete_check",
            });
        }
        if self.checks.is_empty() {
            return Err(CraftError::ChecksIncompleteOrFailed(
                "at least one local check result must be recorded".to_owned(),
            ));
        }
        let failed: Vec<&str> = self
            .checks
            .iter()
            .filter(|c| !c.passed)
            .map(|c| c.name.as_str())
            .collect();
        if !failed.is_empty() {
            return Err(CraftError::ChecksIncompleteOrFailed(format!(
                "failing checks: {}",
                failed.join(", ")
            )));
        }

        self.stage = CraftStage::Completed;
        let remaining_open_questions = self
            .open_questions
            .iter()
            .filter(|q| q.resolved_answer.is_none())
            .cloned()
            .collect();
        Ok(CraftSummary {
            workspace_id: self.layout.workspace_id.clone(),
            stage: self.stage,
            evidence_count: self.evidence.len(),
            output_artifact_count: self.output_artifacts.len(),
            check_count: self.checks.len(),
            remaining_open_questions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{CallerActor, DataDisclosure, HostOperatorAuthority};

    fn sample_observation(path: &str) -> StudyObservation {
        StudyObservation {
            source: "synthetic-target".to_owned(),
            observed_at_epoch_secs: 1000,
            is_observed: true,
            summary: "Observed responsive nav header and card grid".to_owned(),
            evidence_path: path.to_owned(),
            artifact_digest: "sha256:1111".to_owned(),
        }
    }

    #[test]
    fn enforces_study_build_check_stage_order_and_blocking_questions() {
        let mut session = CraftSession::start_new_web_project("ws-1", "demo-site").unwrap();

        // Cannot build without evidence.
        assert_eq!(session.begin_build(), Err(CraftError::MissingStudyEvidence));

        session
            .record_study_observation(sample_observation("notes.md"))
            .unwrap();
        assert_eq!(
            session.evidence()[0].evidence_path,
            "inspected_targets/notes.md"
        );

        // Blocking open question halts build until resolved.
        session
            .record_open_question(OpenQuestion {
                id: "Q1".to_owned(),
                question: "Confirm color palette preference".to_owned(),
                blocking: true,
                resolved_answer: None,
            })
            .unwrap();
        assert!(matches!(
            session.begin_build(),
            Err(CraftError::BlockingOpenQuestions(_))
        ));

        // Non-blocking question is allowed to remain open and reported in summary.
        session
            .record_open_question(OpenQuestion {
                id: "Q2".to_owned(),
                question: "Optional footer social links".to_owned(),
                blocking: false,
                resolved_answer: None,
            })
            .unwrap();
        session
            .resolve_open_question("Q1", "Neutral slate")
            .unwrap();
        session.begin_build().unwrap();
        assert_eq!(session.stage(), CraftStage::Build);

        // Cannot check before output exists.
        assert_eq!(
            session.begin_check(),
            Err(CraftError::MissingBuildArtifacts)
        );

        session
            .record_output_artifact(OutputArtifact {
                relative_path: "index.html".to_owned(),
                byte_length: 512,
                content_digest: "sha256:2222".to_owned(),
                provenance: AssetProvenance::Original,
            })
            .unwrap();
        assert_eq!(
            session.output_artifacts()[0].relative_path,
            "output/index.html"
        );

        session.begin_check().unwrap();
        session
            .record_check_result(CheckResult {
                name: "viewport-1280x800".to_owned(),
                passed: true,
                viewport: Some("1280x800".to_owned()),
                detail: "Layout rendered with zero console errors".to_owned(),
            })
            .unwrap();

        let summary = session.complete_check().unwrap();
        assert_eq!(summary.stage, CraftStage::Completed);
        assert_eq!(summary.evidence_count, 1);
        assert_eq!(summary.output_artifact_count, 1);
        assert_eq!(summary.check_count, 1);
        assert_eq!(summary.remaining_open_questions.len(), 1);
        assert_eq!(summary.remaining_open_questions[0].id, "Q2");
    }

    #[test]
    fn enforces_target_output_separation_and_asset_provenance() {
        let mut session = CraftSession::start_new_web_project("ws-2", "clean-app").unwrap();

        // Evidence cannot go into output/ or traverse out.
        assert!(matches!(
            session.record_study_observation(sample_observation("output/leak.md")),
            Err(CraftError::TargetOutputSeparationViolation(_))
        ));
        assert!(matches!(
            session.record_study_observation(sample_observation("../escape.md")),
            Err(CraftError::InvalidWorkspacePath(_))
        ));

        session
            .record_study_observation(sample_observation("layout.json"))
            .unwrap();
        session.begin_build().unwrap();

        // Output cannot write into inspected_targets/.
        assert!(matches!(
            session.record_output_artifact(OutputArtifact {
                relative_path: "inspected_targets/overwrite.json".to_owned(),
                byte_length: 10,
                content_digest: "sha256:0000".to_owned(),
                provenance: AssetProvenance::Original,
            }),
            Err(CraftError::TargetOutputSeparationViolation(_))
        ));

        // Unverified third-party asset is rejected.
        assert!(matches!(
            session.record_output_artifact(OutputArtifact {
                relative_path: "assets/logo.svg".to_owned(),
                byte_length: 100,
                content_digest: "sha256:3333".to_owned(),
                provenance: AssetProvenance::UnverifiedThirdParty {
                    source: "https://example.org/logo.svg".to_owned(),
                },
            }),
            Err(CraftError::UnverifiedAssetRejected(_))
        ));

        // User-supplied asset with explicit rights and approval ID is accepted.
        session
            .record_output_artifact(OutputArtifact {
                relative_path: "assets/brand.svg".to_owned(),
                byte_length: 120,
                content_digest: "sha256:4444".to_owned(),
                provenance: AssetProvenance::UserSuppliedWithRights {
                    rights_note: "Owned by user".to_owned(),
                    approval_id: "appr-42".to_owned(),
                },
            })
            .unwrap();
    }

    #[test]
    fn website_study_requires_independent_host_egress_approval() {
        let mut approval_svc = ApprovalService::new();
        let caller = CallerActor::McpCaller {
            client_id: "cursor".to_owned(),
            session_id: "s-1".to_owned(),
        };
        let operator = HostOperatorAuthority::new_host_verified("alfie", "host-console").unwrap();

        let spec = ActionApprovalSpec {
            action: ApprovalActionKind::EnableGuestEgress,
            target: "study-approved-website".to_owned(),
            data_sent: DataDisclosure {
                summary: "HTTP GET study request".to_owned(),
                byte_length: 256,
                content_digest: "sha256:abcd".to_owned(),
            },
            destination: "https://example.test".to_owned(),
            ttl_secs: 60,
        };
        let req_id = approval_svc
            .submit_request(&caller, spec.clone(), 1000)
            .unwrap();
        let grant = approval_svc
            .approve_as_host_operator(&operator, &req_id, &spec, 1005)
            .unwrap();

        let session = CraftSession::start_approved_website_with_approval(
            "ws-web",
            "https://example.test",
            &mut approval_svc,
            &grant,
            &spec,
            1010,
        )
        .unwrap();
        assert_eq!(session.stage(), CraftStage::Study);

        // Reusing the same grant fails closed.
        let replay = CraftSession::start_approved_website_with_approval(
            "ws-web-2",
            "https://example.test",
            &mut approval_svc,
            &grant,
            &spec,
            1015,
        );
        assert!(matches!(replay, Err(CraftError::ApprovalRequired(_))));
    }
}
