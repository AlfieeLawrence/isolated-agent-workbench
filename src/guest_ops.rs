//! Work done as the unprivileged desktop user: terminal, files, programs, and pages.
//!
//! The control service (uid 10002) asks the desktop user (uid 10001) to do these
//! over a Unix socket, so nothing the AI runs can read the control token.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    craft::validate_workspace_relative_path, encoding::base64_decode, input::validate_text,
};

pub const HELPER_SOCKET: &str = "/tmp/workbench/user.sock";
pub const TERM_STATUS: &str = "/tmp/workbench/term-status";
pub const MAX_FILE_BYTES: usize = 512 * 1024;
pub const MAX_REPLY_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_TERMINAL_CHARS: usize = 16_000;
pub const MAX_COMMAND_CHARS: usize = 8_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum GuestOp {
    TerminalRead {
        lines: u32,
    },
    TerminalRun {
        command: String,
        timeout_ms: u64,
    },
    TerminalKeys {
        keys: Vec<String>,
    },
    Open {
        app: String,
        target: Option<String>,
    },
    Apps,
    Windows,
    FocusWindow {
        id: String,
    },
    FilesList {
        path: String,
    },
    FilesRead {
        path: String,
    },
    FilesWrite {
        path: String,
        content: String,
    },
    FilesWriteBytes {
        path: String,
        base64: String,
    },
    /// Runs the page helper: read, study, or check. Arguments are checked by the caller.
    Page {
        request: Value,
    },
    Zip {
        source: String,
        target: String,
    },
    /// Local speech-to-text of a WAV file in the guest box.
    Transcribe {
        path: String,
        keep_audio: bool,
    },
    /// Deletes recordings and transcripts in guest-box/voice.
    VoiceDelete,
    /// Lists recordings and transcripts in guest-box/voice.
    VoiceList,
    /// Describes a file in the guest box for a file project, without running it.
    InspectFile {
        path: String,
    },
    /// Summarises a saved protocol record in the guest box.
    InspectProtocol {
        path: String,
    },
    /// Checks a project's output files for a non-website project.
    CheckFiles {
        folder: String,
    },
}

pub fn box_root() -> PathBuf {
    std::env::var_os("WORKBENCH_BOX_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/guest/box"))
}

/// Resolves a path under the guest box and refuses links that lead out of it.
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|_| "the guest box is unavailable".to_owned())?;
    if relative.is_empty() || relative == "." {
        return Ok(root);
    }
    let clean = validate_workspace_relative_path(relative).map_err(|err| err.to_string())?;
    let full = root.join(clean);
    let mut existing = full.as_path();
    while !existing.exists() && fs::symlink_metadata(existing).is_err() {
        existing = existing.parent().ok_or("path is invalid")?;
    }
    let real = existing
        .canonicalize()
        .map_err(|_| "that path is a broken link".to_owned())?;
    if !real.starts_with(&root) {
        return Err("that path leads outside the guest box".to_owned());
    }
    Ok(full)
}

pub fn run(op: GuestOp) -> Result<Value, String> {
    let root = box_root();
    match op {
        GuestOp::TerminalRead { lines } => {
            ensure_terminal()?;
            let start = format!("-{}", lines.clamp(1, 2000));
            Ok(json!({
                "text": tail(&capture(&start)?, MAX_TERMINAL_CHARS),
                "running": running_program()?,
                "directory": tmux(&["display", "-p", "-t", PANE, "#{pane_current_path}"])?.trim(),
            }))
        }
        GuestOp::TerminalRun {
            command,
            timeout_ms,
        } => terminal_run(&command, timeout_ms),
        GuestOp::TerminalKeys { keys } => terminal_keys(&keys),
        GuestOp::Open { app, target } => open_app(&root, &app, target.as_deref()),
        GuestOp::Apps => Ok(json!({ "apps": installed_apps() })),
        GuestOp::Windows => Ok(json!({ "windows": windows() })),
        GuestOp::FocusWindow { id } => {
            if !id.starts_with("0x") || !id[2..].bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("window id is invalid".to_owned());
            }
            quiet("wmctrl", &["-i", "-a", &id])?;
            Ok(json!({ "focused": id }))
        }
        GuestOp::FilesList { path } => files_list(&root, &path),
        GuestOp::FilesRead { path } => files_read(&root, &path),
        GuestOp::FilesWrite { path, content } => files_write(&root, &path, content.as_bytes()),
        GuestOp::FilesWriteBytes { path, base64 } => {
            files_write(&root, &path, &base64_decode(&base64)?)
        }
        GuestOp::Page { request } => page(&request),
        GuestOp::Zip { source, target } => zip(&root, &source, &target),
        GuestOp::Transcribe { path, keep_audio } => {
            crate::voice::transcribe(&root, &path, keep_audio)
        }
        GuestOp::VoiceDelete => crate::voice::delete_all(&root),
        GuestOp::VoiceList => crate::voice::list(&root),
        GuestOp::InspectFile { path } => crate::modules::inspect_file(&root, &path),
        GuestOp::InspectProtocol { path } => crate::modules::inspect_protocol(&root, &path),
        GuestOp::CheckFiles { folder } => crate::modules::check_files(&root, &folder),
    }
}

fn files_list(root: &Path, relative: &str) -> Result<Value, String> {
    let directory = resolve(root, relative)?;
    let mut entries: Vec<(bool, String, u64, u64)> = fs::read_dir(&directory)
        .map_err(|_| "that folder was not found in the guest box".to_owned())?
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_secs());
            Some((
                meta.is_dir(),
                entry.file_name().to_string_lossy().into_owned(),
                meta.len(),
                modified,
            ))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total = entries.len();
    let entries: Vec<Value> = entries
        .into_iter()
        .take(300)
        .map(|(folder, name, bytes, modified)| {
            json!({ "name": name, "folder": folder, "bytes": bytes, "modified_epoch_secs": modified })
        })
        .collect();
    Ok(json!({ "path": relative, "total": total, "entries": entries }))
}

fn files_read(root: &Path, relative: &str) -> Result<Value, String> {
    let path = resolve(root, relative)?;
    let mut bytes = Vec::new();
    let file = fs::File::open(&path).map_err(|_| "that file was not found".to_owned())?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("that path is not a file".to_owned());
    }
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "that file could not be read".to_owned())?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!("that file is larger than {MAX_FILE_BYTES} bytes"));
    }
    let content = String::from_utf8(bytes)
        .map_err(|_| "that file is not text; open it on the desktop instead".to_owned())?;
    Ok(json!({ "path": relative, "bytes": content.len(), "content": content }))
}

fn files_write(root: &Path, relative: &str, bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("that file is too large".to_owned());
    }
    let path = resolve(root, relative)?;
    if path == root.canonicalize().unwrap_or_default() || path.is_dir() {
        return Err("choose a file name".to_owned());
    }
    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("that path is a link".to_owned());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "the folder could not be created".to_owned())?;
    }
    let existed = path.exists();
    fs::write(&path, bytes).map_err(|_| "that file could not be written".to_owned())?;
    Ok(json!({ "path": relative, "bytes": bytes.len(), "replaced": existed }))
}

fn zip(root: &Path, source: &str, target: &str) -> Result<Value, String> {
    let from = resolve(root, source)?;
    let to = resolve(root, target)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|_| "the folder could not be created".to_owned())?;
    }
    let _ = fs::remove_file(&to);
    let done = Command::new("zip")
        .args(["-q", "-r", "-y"])
        .arg(&to)
        .arg(".")
        .current_dir(from)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !done {
        return Err("the export could not be written".to_owned());
    }
    Ok(json!({ "path": target, "bytes": fs::metadata(&to).map_or(0, |meta| meta.len()) }))
}

const PANE: &str = "shared:";

fn tmux(args: &[&str]) -> Result<String, String> {
    let output = Command::new("tmux")
        .args(["-f", "/etc/workbench/tmux.conf"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "the shared terminal is unavailable".to_owned())?;
    if !output.status.success() {
        return Err("the shared terminal is unavailable".to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn ensure_terminal() -> Result<(), String> {
    if tmux(&["has-session", "-t", "shared"]).is_err() {
        let start = box_root().join("workspace");
        let start = start.to_string_lossy();
        tmux(&[
            "new-session",
            "-d",
            "-s",
            "shared",
            "-x",
            "96",
            "-y",
            "24",
            "-c",
            &start,
        ])?;
        thread::sleep(Duration::from_millis(400));
    }
    if tmux(&["list-clients", "-t", "shared"])?.trim().is_empty() {
        let _ = spawn_detached("wb-terminal", &[]);
        thread::sleep(Duration::from_millis(600));
    }
    if tmux(&["display", "-p", "-t", PANE, "#{pane_in_mode}"])?.trim() != "0" {
        let _ = tmux(&["send-keys", "-t", PANE, "-X", "cancel"]);
    }
    Ok(())
}

fn running_program() -> Result<Option<String>, String> {
    let name = tmux(&["display", "-p", "-t", PANE, "#{pane_current_command}"])?;
    let name = name.trim();
    Ok((name != "bash").then(|| name.to_owned()))
}

fn capture(start: &str) -> Result<String, String> {
    let text = tmux(&["capture-pane", "-p", "-J", "-t", PANE, "-S", start])?;
    Ok(text.trim_end().to_owned())
}

fn history_and_cursor() -> Result<(i64, i64), String> {
    let text = tmux(&["display", "-p", "-t", PANE, "#{history_size} #{cursor_y}"])?;
    let mut parts = text
        .split_whitespace()
        .map(|part| part.parse().unwrap_or(0));
    Ok((parts.next().unwrap_or(0), parts.next().unwrap_or(0)))
}

fn status_file() -> String {
    fs::read_to_string(TERM_STATUS).unwrap_or_default()
}

fn paste(text: &str) -> Result<(), String> {
    let mut child = Command::new("tmux")
        .args(["load-buffer", "-b", "workbench", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "the shared terminal is unavailable".to_owned())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
    tmux(&[
        "paste-buffer",
        "-d",
        "-p",
        "-r",
        "-b",
        "workbench",
        "-t",
        PANE,
    ])
    .map(|_| ())
}

fn terminal_run(command: &str, timeout_ms: u64) -> Result<Value, String> {
    let command = command.trim_end();
    validate_text(command, MAX_COMMAND_CHARS)?;
    ensure_terminal()?;
    if let Some(program) = running_program()? {
        return Err(format!(
            "'{}' is still running in the shared terminal. Use terminal_read to look and terminal_keys to answer it or send ctrl+c.",
            crate::session::clip(&program, 40)
        ));
    }
    let (history, cursor) = history_and_cursor()?;
    let line = tmux(&[
        "capture-pane",
        "-p",
        "-t",
        PANE,
        "-S",
        &cursor.to_string(),
        "-E",
        &cursor.to_string(),
    ])?;
    if !line.trim_end().ends_with('$') {
        return Err("someone has typed something at the shared prompt already. Ask the person, or press ctrl+c with terminal_keys.".to_owned());
    }
    let before = status_file();
    let first_line = history + cursor;
    let started = Instant::now();
    paste(command)?;
    tmux(&["send-keys", "-t", PANE, "Enter"])?;
    let limit = Duration::from_millis(timeout_ms.clamp(200, 120_000));
    let mut status = before.clone();
    while started.elapsed() < limit {
        thread::sleep(Duration::from_millis(25));
        status = status_file();
        if status != before {
            thread::sleep(Duration::from_millis(30));
            break;
        }
    }
    let finished = status != before;
    let (history, _) = history_and_cursor()?;
    let output = capture(&(first_line - history).to_string())?;
    let exit_code = finished
        .then(|| status.split_whitespace().nth(1)?.parse::<i32>().ok())
        .flatten();
    Ok(json!({
        "finished": finished,
        "exit_code": exit_code,
        "duration_ms": started.elapsed().as_millis() as u64,
        "output": tail(&output, MAX_TERMINAL_CHARS),
    }))
}

fn terminal_keys(keys: &[String]) -> Result<Value, String> {
    if keys.is_empty() || keys.len() > 40 {
        return Err("send between 1 and 40 keys".to_owned());
    }
    ensure_terminal()?;
    for key in keys {
        let name = match key.to_ascii_lowercase().as_str() {
            "enter" => "Enter".to_owned(),
            "tab" => "Tab".to_owned(),
            "escape" => "Escape".to_owned(),
            "backspace" => "BSpace".to_owned(),
            "up" | "down" | "left" | "right" => {
                let mut name = key.to_ascii_lowercase();
                name[..1].make_ascii_uppercase();
                name
            }
            "space" => "Space".to_owned(),
            other => match other.strip_prefix("ctrl+") {
                Some(ch) if ch.len() == 1 && ch.as_bytes()[0].is_ascii_lowercase() => {
                    format!("C-{ch}")
                }
                _ => {
                    validate_text(key, 1000)?;
                    tmux(&["send-keys", "-t", PANE, "-l", "--", key])?;
                    continue;
                }
            },
        };
        tmux(&["send-keys", "-t", PANE, &name])?;
    }
    thread::sleep(Duration::from_millis(200));
    Ok(json!({ "text": tail(&capture("0")?, MAX_TERMINAL_CHARS), "running": running_program()? }))
}

fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().skip(count - max).collect();
    format!("[earlier output left out]\n{kept}")
}

fn quiet(program: &str, args: &[&str]) -> Result<(), String> {
    let done = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if done {
        Ok(())
    } else {
        Err("the guest desktop did not accept that".to_owned())
    }
}

pub fn spawn_detached(program: &str, args: &[&str]) -> Result<(), String> {
    let mut all = vec!["-f", program];
    all.extend(args);
    quiet("setsid", &all).map_err(|_| "that program could not be started".to_owned())
}

/// Checks a browser address before the guest browser opens it, with the rules
/// the proxy applies to web_read: only ports 80 and 443, and no private,
/// loopback, link-local, or otherwise non-public IP address. Addresses of pages
/// served inside the guest itself (localhost and 127.0.0.1) stay allowed,
/// because the browser reaches those directly. Names are left to the proxy,
/// which checks what they resolve to.
pub fn check_browser_address(target: &str) -> Result<(), String> {
    let (scheme, rest) = if let Some(rest) = target.strip_prefix("https://") {
        (443, rest)
    } else if let Some(rest) = target.strip_prefix("http://") {
        (80, rest)
    } else {
        return Ok(());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if matches!(authority, "localhost" | "127.0.0.1")
        || authority.starts_with("localhost:")
        || authority.starts_with("127.0.0.1:")
    {
        return Ok(());
    }
    let (host, _) = crate::egress::parse_authority(authority, scheme)
        .map_err(|reason| format!("the guest browser cannot open that address: {reason}"))?;
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    if let Some(ip) = parse_ip_literal(literal)
        && !crate::egress::is_public(ip)
    {
        return Err(
            "the guest browser cannot open that address: it is not on the public internet"
                .to_owned(),
        );
    }
    let lower = host.to_ascii_lowercase();
    if lower == "host.docker.internal"
        || lower.ends_with(".host.docker.internal")
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower == "metadata"
        || lower == "metadata.google.internal"
    {
        return Err(
            "the guest browser cannot open that address: it is not on the public internet"
                .to_owned(),
        );
    }
    Ok(())
}

/// Reads an IP address written the usual way, or as a single decimal, octal, or
/// hexadecimal number, or with short or octal/hex parts, which browsers accept.
fn parse_ip_literal(host: &str) -> Option<std::net::IpAddr> {
    use std::net::{IpAddr, Ipv4Addr};
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(ip);
    }
    if host.contains(':') {
        return None;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::new();
    for part in &parts {
        numbers.push(parse_ip_number(part)?);
    }
    let last = *numbers.last()?;
    let leading = &numbers[..numbers.len() - 1];
    if leading.iter().any(|n| *n > 255) {
        return None;
    }
    let remaining = 4 - leading.len() as u32;
    if remaining < 4 && last >= (1u64 << (8 * remaining)) {
        return None;
    }
    let mut value: u64 = 0;
    for n in leading {
        value = (value << 8) | n;
    }
    value = (value << (8 * remaining)) | last;
    Some(IpAddr::V4(Ipv4Addr::from(value as u32)))
}

fn parse_ip_number(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (digits, radix) =
        if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (&part[1..], 8)
        } else {
            (part, 10)
        };
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, radix).ok()
}

/// Window titles that mean the guest browser is stuck on a prompt.
const BROWSER_STUCK: [&str; 3] = ["Troubleshoot Mode", "Close Firefox", "Restore Session"];

fn browser_windows() -> Vec<String> {
    Command::new("wmctrl")
        .arg("-l")
        .stderr(Stdio::null())
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// After the browser is asked to open, checks that it is not stuck on a prompt
/// or a second copy that cannot reach the running one.
fn browser_problem() -> Option<String> {
    let deadline = Instant::now() + Duration::from_millis(2500);
    loop {
        let windows = browser_windows();
        if let Some(line) = windows
            .iter()
            .find(|line| BROWSER_STUCK.iter().any(|stuck| line.contains(stuck)))
        {
            let title = line
                .split_whitespace()
                .skip(3)
                .collect::<Vec<_>>()
                .join(" ");
            return Some(format!(
                "the guest browser did not open the page: it is stuck on \"{title}\". The person can close that prompt in the viewer, or press Stop and Start."
            ));
        }
        if Instant::now() > deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(150));
    }
}

/// Accepts web addresses and guest box paths, and nothing that looks like an option.
pub fn page_target(root: &Path, target: &str) -> Result<String, String> {
    if target.len() > 2000 || target.chars().any(char::is_control) {
        return Err("that address is invalid".to_owned());
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        if target.chars().any(char::is_whitespace) {
            return Err("that address is invalid".to_owned());
        }
        return Ok(target.to_owned());
    }
    if target.contains("://") || target.starts_with("about:") || target.starts_with("data:") {
        return Err("use an http or https address, or a path in the guest box".to_owned());
    }
    let path = resolve(root, target)?;
    if !path.exists() {
        return Err("that path was not found in the guest box".to_owned());
    }
    Ok(path.to_string_lossy().into_owned())
}

fn open_app(root: &Path, app: &str, target: Option<&str>) -> Result<Value, String> {
    let target = target
        .filter(|value| !value.is_empty())
        .map(|value| page_target(root, value))
        .transpose()?;
    let default_folder = root.to_string_lossy().into_owned();
    match app {
        "terminal" => {
            ensure_terminal()?;
            let _ = quiet("wmctrl", &["-a", "Shared terminal"]);
        }
        "browser" => {
            if let Some(target) = target.as_deref() {
                check_browser_address(target)?;
            }
            spawn_detached("wb-browser", target.as_deref().as_slice())?;
            thread::sleep(Duration::from_millis(500));
            if let Some(problem) = browser_problem() {
                return Err(problem);
            }
            return Ok(json!({ "opened": app, "target": target }));
        }
        "files" => spawn_detached("thunar", &[target.as_deref().unwrap_or(&default_folder)])?,
        "editor" => spawn_detached("mousepad", target.as_deref().as_slice())?,
        other => {
            let entry = installed_apps()
                .into_iter()
                .find(|entry| entry.id == other)
                .ok_or("that app is not installed in the guest")?;
            let mut words: Vec<&str> = entry
                .exec
                .split_whitespace()
                .filter(|word| !word.starts_with('%'))
                .collect();
            if let Some(target) = &target {
                words.push(target);
            }
            let (program, args) = words.split_first().ok_or("that app cannot be started")?;
            spawn_detached(program, args)?;
        }
    }
    thread::sleep(Duration::from_millis(500));
    Ok(json!({ "opened": app, "target": target }))
}

#[derive(Debug, Clone, Serialize)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    exec: String,
}

fn installed_apps() -> Vec<AppEntry> {
    let mut out: Vec<AppEntry> = fs::read_dir("/usr/share/applications")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry
                .file_name()
                .to_str()?
                .strip_suffix(".desktop")?
                .to_owned();
            let text = fs::read_to_string(entry.path()).ok()?;
            let main = text.split("\n[").next()?;
            let field = |key: &str| {
                main.lines()
                    .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                    .map(str::to_owned)
            };
            if field("NoDisplay").as_deref() == Some("true")
                || field("Type").as_deref() != Some("Application")
                || id.starts_with("xfce") && id != "xfce4-terminal"
            {
                return None;
            }
            Some(AppEntry {
                id,
                name: field("Name")?,
                exec: field("Exec")?.replace('"', ""),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.truncate(120);
    out
}

pub fn windows() -> Vec<Value> {
    let text = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stderr(Stdio::null())
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default()
    };
    let active = text("xdotool", &["getactivewindow"])
        .trim()
        .parse::<u64>()
        .ok();
    text("wmctrl", &["-l", "-G"])
        .lines()
        .filter_map(|line| {
            let mut rest = line;
            let mut fields = Vec::new();
            for _ in 0..7 {
                rest = rest.trim_start();
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                fields.push(&rest[..end]);
                rest = &rest[end..];
            }
            if fields[1] == "-1" {
                return None;
            }
            let id = u64::from_str_radix(fields[0].strip_prefix("0x")?, 16).ok()?;
            let number = |index: usize| fields[index].parse::<i64>().unwrap_or(0);
            Some(json!({
                "id": fields[0],
                "title": crate::session::clip(rest.trim(), 120),
                "active": active == Some(id),
                "x": number(2), "y": number(3), "width": number(4), "height": number(5),
            }))
        })
        .collect()
}

const PAGE_SOCKET: &str = "/tmp/workbench/page.sock";

/// Asks the page helper, and starts it when it is not running yet.
#[cfg(unix)]
fn page(request: &Value) -> Result<Value, String> {
    use std::os::unix::net::UnixStream;

    let unavailable = |_| "the page helper is unavailable".to_owned();
    let mut found = None;
    for turn in 0..100 {
        match UnixStream::connect(PAGE_SOCKET) {
            Ok(stream) => {
                found = Some(stream);
                break;
            }
            Err(_) if turn == 0 => {
                spawn_detached("python3", &["/usr/local/lib/workbench/page.py"])?;
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    let mut stream = found.ok_or("the page helper is unavailable")?;
    stream
        .write_all(request.to_string().as_bytes())
        .map_err(unavailable)?;
    stream
        .shutdown(std::net::Shutdown::Write)
        .map_err(unavailable)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(115)))
        .map_err(unavailable)?;
    let mut bytes = Vec::new();
    stream
        .take(MAX_REPLY_BYTES as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "the page did not load in time".to_owned())?;
    let reply: Value =
        serde_json::from_slice(&bytes).map_err(|_| "the page did not load in time".to_owned())?;
    match reply.get("error").and_then(Value::as_str) {
        Some(error) => Err(crate::session::clip(error, 300)),
        None => Ok(reply),
    }
}

#[cfg(not(unix))]
fn page(_: &Value) -> Result<Value, String> {
    Err(format!("{PAGE_SOCKET} exists only in the guest"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "workbench-ops-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_stay_inside_the_box() {
        let root = temp();
        files_write(&root, "notes/today.txt", b"hello").unwrap();
        assert_eq!(
            files_read(&root, "notes/today.txt").unwrap()["content"],
            "hello"
        );
        assert_eq!(
            files_list(&root, "").unwrap()["entries"][0]["name"],
            "notes"
        );
        for bad in ["../x", "/etc/passwd", "a/../../x", "C:/Users/x", "..\\x"] {
            assert!(files_read(&root, bad).is_err(), "{bad}");
            assert!(files_write(&root, bad, b"x").is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn links_out_of_the_box_are_refused() {
        let root = temp();
        std::os::unix::fs::symlink("/etc", root.join("out")).unwrap();
        std::os::unix::fs::symlink("/nonexistent/file", root.join("dangling")).unwrap();
        assert!(files_read(&root, "out/hostname").is_err());
        assert!(files_write(&root, "out/new", b"x").is_err());
        assert!(files_write(&root, "dangling", b"x").is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn open_targets_cannot_be_options_or_other_schemes() {
        let root = temp();
        fs::write(root.join("a.html"), "x").unwrap();
        assert!(page_target(&root, "https://example.com/a?b=1").is_ok());
        assert!(page_target(&root, "a.html").is_ok());
        for bad in [
            "--profile",
            "file:///etc/passwd",
            "about:config",
            "https://a b",
            "data:x",
            "missing.html",
        ] {
            assert!(page_target(&root, bad).is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn browser_addresses_off_the_public_internet_are_refused() {
        for bad in [
            "http://192.168.1.1/",
            "http://10.0.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://host.docker.internal/",
            "http://172.17.0.1/",
            "http://[::1]/",
            "http://[fd00::1]/",
            "http://2130706433/",
            "http://127.1/",
            "http://0x7f000001/",
            "http://0177.0.0.1/",
            "http://0/",
            "http://example.com:8080/",
            "http://100.64.0.1/",
        ] {
            assert!(check_browser_address(bad).is_err(), "{bad}");
        }
        for good in [
            "https://example.com/",
            "https://www.google.com",
            "http://example.com:80/",
            "http://localhost:3000/",
            "http://127.0.0.1:8000/index.html",
            "workspace/index.html",
        ] {
            assert!(check_browser_address(good).is_ok(), "{good}");
        }
    }
}
