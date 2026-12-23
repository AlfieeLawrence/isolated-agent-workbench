//! Tool inputs shared by the MCP server and the guest control service.
//! The schemas stay flat, because some MCP clients do not accept unions.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_ACTIONS: usize = 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct SessionParams {
    /// Session ID from desktop_status. Optional.
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ObserveParams {
    /// Session ID from desktop_status. Optional.
    pub session_id: Option<String>,
    /// Return the picture of the guest screen. Defaults to true.
    pub include_image: Option<bool>,
    /// Largest picture width, 320 to 1280. Defaults to 1280, which is full size.
    pub max_width: Option<u32>,
    /// Milliseconds to wait before looking, up to 10000.
    pub wait_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct DesktopAction {
    /// One of: click, double_click, right_click, middle_click, move, drag, scroll, type, key, wait.
    #[serde(rename = "type")]
    pub kind: String,
    /// Horizontal position in the picture from the observation.
    pub x: Option<u32>,
    /// Vertical position in the picture from the observation.
    pub y: Option<u32>,
    /// Where a drag ends, horizontally.
    pub to_x: Option<u32>,
    /// Where a drag ends, vertically.
    pub to_y: Option<u32>,
    /// Text for type.
    pub text: Option<String>,
    /// Key or shortcut for key, such as Enter, ctrl+l, or alt+Left.
    pub key: Option<String>,
    /// Wheel steps for scroll. Positive is down and negative is up.
    pub amount: Option<i32>,
    /// Milliseconds for wait, up to 5000.
    pub ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ExecuteParams {
    /// Session ID from desktop_status. Optional.
    pub session_id: Option<String>,
    /// observation_id from the latest desktop_observe or desktop_execute. Each one works once.
    pub observation_id: String,
    /// Up to 20 actions, done in order.
    pub actions: Vec<DesktopAction>,
    /// Check the actions and describe them without doing them.
    pub dry_run: Option<bool>,
    /// Return a picture afterwards. Defaults to true.
    pub include_image: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct OpenParams {
    /// browser, terminal, files, editor, or an app ID from workbench_capabilities.
    pub app: String,
    /// A web address, or a path inside the guest box such as workspace/notes.txt.
    pub target: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct TerminalReadParams {
    /// How many lines of earlier output to include, up to 2000. Defaults to 60.
    pub lines: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct TerminalRunParams {
    /// Command to run in the shared guest terminal. The person can see it.
    pub command: String,
    /// Seconds to wait for it to finish, up to 100. Defaults to 20. A longer command keeps running.
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct TerminalKeysParams {
    /// Text or keys sent in order. Keys: enter, tab, escape, backspace, up, down, left, right, space, ctrl+c and other ctrl+letter.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct PathParams {
    /// Path inside the guest box. Leave it empty for the top folder.
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct FileReadParams {
    /// Path inside the guest box, such as workspace/notes.txt.
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct FileWriteParams {
    /// Path inside the guest box, such as workspace/notes.txt.
    pub path: String,
    /// The whole new text of the file.
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct WebReadParams {
    /// http or https address. Sites need Internet switched on; localhost in the guest always works.
    pub url: String,
    /// Also return a picture of the top of the page.
    pub include_image: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ApprovalParams {
    /// internet, or install_apps.
    pub kind: String,
    /// Why it is needed, shown to the person.
    pub reason: String,
    /// Debian package names for install_apps.
    pub packages: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ApprovalStatusParams {
    /// Request ID from approval_request.
    pub request_id: String,
    /// Seconds to wait for a decision, up to 45.
    pub wait_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectCreateParams {
    /// Session ID from desktop_status. Optional.
    pub session_id: Option<String>,
    /// Short project name. Host paths and web addresses are refused.
    pub project_name: String,
    /// website (default), files, native_app, game, or protocol.
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectParams {
    /// Session ID from desktop_status. Optional.
    pub session_id: Option<String>,
    /// Workspace ID from project_create. Leave it out to list every project.
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectInspectParams {
    /// Workspace ID from project_create.
    pub workspace_id: String,
    /// Page to study. Use only a site the person owns or has permission to study.
    pub url: Option<String>,
    /// Instead of a page: notes on what the person asked for, saved as evidence.
    pub brief: Option<String>,
    /// For files and protocol projects: a path inside the guest box to study.
    pub path: Option<String>,
    /// For native_app and game projects: an app ID from workbench_capabilities.
    pub app: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct VoiceTranscribeParams {
    /// A WAV recording in the guest box, such as voice/note.wav.
    pub path: String,
    /// Keep the recording after transcription. Defaults to false, which deletes it.
    pub keep_audio: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectDecisionParams {
    /// Workspace ID from project_create.
    pub workspace_id: String,
    /// Short ID for the decision, such as brand-colour.
    pub decision_id: String,
    /// The question for the person. Needed when the decision is new.
    pub question: Option<String>,
    /// Stop building until this is answered. Defaults to true.
    pub blocking: Option<bool>,
    /// The person's own answer.
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectFile {
    /// Path inside the project's output folder, such as index.html.
    pub path: String,
    /// The whole text of the file.
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectBuildParams {
    /// Workspace ID from project_create.
    pub workspace_id: String,
    /// Files to add or replace, up to 40.
    pub files: Vec<ProjectFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectCheckParams {
    /// Workspace ID from project_create.
    pub workspace_id: String,
    /// Pages to check, up to 8. Defaults to the home page.
    pub routes: Option<Vec<String>>,
    /// Screen widths to check, up to 4. Defaults to 390, 768, and 1440.
    pub widths: Option<Vec<u32>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProjectExportParams {
    /// Workspace ID from project_create.
    pub workspace_id: String,
}

/// Every tool name, in the order clients see them described.
pub const TOOL_NAMES: [&str; 25] = [
    "workbench_status",
    "workbench_capabilities",
    "desktop_status",
    "desktop_observe",
    "desktop_execute",
    "desktop_open",
    "desktop_stop",
    "terminal_read",
    "terminal_run",
    "terminal_keys",
    "files_list",
    "files_read",
    "files_write",
    "web_read",
    "approval_request",
    "approval_status",
    "project_create",
    "project_status",
    "project_inspect",
    "project_decision",
    "project_build",
    "project_check",
    "project_export",
    "privacy_status",
    "voice_transcribe",
];
