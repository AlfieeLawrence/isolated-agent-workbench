//! The host viewer. It serves one page on 127.0.0.1 and runs a fixed set of
//! Docker commands for the guest. It never gives the guest a way to reach it.

use std::{
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{
        DefaultBodyLimit, Query, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use isolated_agent_workbench::{
    approval::{
        ActionApprovalSpec, ApprovalActionKind, CallerActor, DataDisclosure, HostOperatorAuthority,
    },
    approval_store::{ApprovalStore, ApprovalStoreError},
    control::current_epoch_secs,
    encoding::{base64_decode, random_hex},
    guest_box::ensure_host_box,
    guest_ops::GuestOp,
    input::{GuestInputEvent, MAX_INPUT_BYTES, validate_input},
    observe::GuestSnapshot,
    privacy::{PrivacySettings, ProviderConfig, ProviderKind},
    session::{
        AiMode, ApprovalRequest, ApprovalState, ControlCommand, SessionView, validate_packages,
    },
    viewer::{
        DEFAULT_VIEWER_PORT, MAX_STREAM_MESSAGE, SESSION_CONTAINER_NAME, VIEWER_COOKIE,
        ViewerMessage, authorize_viewer_request, token_from_query, viewer_css, viewer_html,
        viewer_js,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::Command,
    sync::Mutex as AsyncMutex,
};

const EGRESS_CONTAINER: &str = "isolated-workbench-egress";
const HOME_VOLUME: &str = "isolated-workbench-home";
const SNAPSHOT_PREFIX: &str = "isolated-workbench-snapshot-";
const BASE_IMAGE: &str = "isolated-agent-workbench-guest:base";
const APPS_IMAGE: &str = "isolated-agent-workbench-guest:apps";
const APPS_FILE: &str = ".workbench-apps.json";
const CONTROL_USER: &str = "10002:10002";
const DESKTOP_USER: &str = "10001:10001";
const MAX_UPLOAD: usize = 512 * 1024 * 1024;

#[derive(Clone)]
enum Backend {
    Docker,
    /// Tests run the guest programs directly, with no Docker commands.
    Local {
        port: String,
        token: String,
    },
}

struct Viewer {
    token: String,
    port: u16,
    root: PathBuf,
    backend: Backend,
    running: AtomicBool,
    internet: AtomicBool,
    checked: Mutex<Option<Instant>>,
    busy: Mutex<Option<String>>,
    note: Mutex<Option<String>>,
    work: AsyncMutex<()>,
    /// Set by the Stop button, so a job in progress can't start the guest again.
    stopped: AtomicBool,
    /// The person's choices, applied again whenever the guest starts.
    choices: Mutex<(AiMode, bool)>,
    /// Provider and privacy choices, kept on this computer and applied to the guest.
    privacy: Mutex<PrivacySettings>,
    /// Provider calls made from this viewer. Never runs two at once.
    provider_call: AsyncMutex<()>,
}

type Shared = Arc<Viewer>;
type Done = Result<(), String>;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Apps {
    packages: Vec<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no details");
    line.trim()
        .trim_start_matches("Error: ")
        .trim_matches('"')
        .chars()
        .take(300)
        .collect()
}

async fn finish(mut command: Command, input: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| {
        "Docker could not be started. Check that Docker Desktop is running.".to_owned()
    })?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(&input).await;
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(|_| "a guest command stopped".to_owned())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(last_line(&output.stderr))
    }
}

impl Viewer {
    fn in_docker(&self) -> bool {
        matches!(self.backend, Backend::Docker)
    }

    fn docker(&self, args: &[&str]) -> Command {
        let mut command = Command::new("docker");
        command.args(args).current_dir(&self.root);
        command
    }

    fn compose(&self, args: &[&str]) -> Command {
        let mut command = self.docker(&["compose", "--progress", "quiet", "--profile", "internet"]);
        let image = if self.apps().packages.is_empty() {
            BASE_IMAGE
        } else {
            APPS_IMAGE
        };
        command.args(args).env("WORKBENCH_GUEST_IMAGE", image);
        command
    }

    fn guest(&self, user: &str, program: &str, args: &[&str]) -> Command {
        match &self.backend {
            Backend::Docker => {
                let path = format!("/usr/local/bin/{program}");
                let mut command =
                    self.docker(&["exec", "-i", "-u", user, SESSION_CONTAINER_NAME, &path]);
                command.args(args);
                command
            }
            Backend::Local { port, token } => {
                let path = env::current_exe()
                    .unwrap_or_default()
                    .with_file_name(program);
                let mut command = Command::new(path);
                command
                    .args(args)
                    .env("WORKBENCH_GUEST_PORT", port)
                    .env("WORKBENCH_GUEST_TOKEN", token)
                    .env(
                        "WORKBENCH_DESKTOP_MODE",
                        env::var("WORKBENCH_DESKTOP_MODE")
                            .unwrap_or_else(|_| "synthetic".to_owned()),
                    )
                    .env("WORKBENCH_BOX_ROOT", self.root.join("guest-box"))
                    .env("WORKBENCH_RUN_DIR", &self.root);
                command
            }
        }
    }

    fn apps(&self) -> Apps {
        fs::read(self.root.join(APPS_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Apps>(&bytes).ok())
            .filter(|apps| validate_list(&apps.packages).is_ok())
            .unwrap_or_default()
    }

    fn save_apps(&self, apps: &Apps) -> Done {
        fs::write(
            self.root.join(APPS_FILE),
            serde_json::to_vec_pretty(apps).unwrap_or_default(),
        )
        .map_err(|_| "the app list could not be saved".to_owned())
    }

    async fn check(&self) {
        if !self.in_docker() {
            return;
        }
        {
            let mut checked = lock(&self.checked);
            if checked.is_some_and(|at| at.elapsed() < Duration::from_secs(2)) {
                return;
            }
            *checked = Some(Instant::now());
        }
        let command = self.docker(&[
            "ps",
            "--filter",
            "name=^isolated-workbench-(guest|egress)$",
            "--format",
            "{{.Names}}",
        ]);
        if let Ok(out) = finish(command, None).await {
            let names = String::from_utf8_lossy(&out);
            self.running
                .store(names.contains(SESSION_CONTAINER_NAME), Ordering::Release);
            self.internet
                .store(names.contains(EGRESS_CONTAINER), Ordering::Release);
        }
    }

    async fn view(&self) -> Result<SessionView, String> {
        let out = finish(self.guest(CONTROL_USER, "guest-agent", &["state"]), None).await?;
        serde_json::from_slice(&out).map_err(|_| "the guest state was invalid".to_owned())
    }

    async fn control(&self, command: &ControlCommand) -> Done {
        let body = serde_json::to_vec(command).map_err(|_| "request could not be sent")?;
        finish(
            self.guest(CONTROL_USER, "guest-agent", &["control"]),
            Some(body),
        )
        .await
        .map(|_| ())
    }

    async fn build_apps(&self, packages: &[String]) -> Done {
        validate_list(packages)?;
        if packages.is_empty() {
            return Ok(());
        }
        let file = format!(
            "FROM {BASE_IMAGE}\nUSER 0\nRUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends -- {} && rm -rf /var/lib/apt/lists/*\nUSER {CONTROL_USER}\n",
            packages.join(" ")
        );
        finish(
            self.docker(&["build", "--progress", "plain", "-t", APPS_IMAGE, "-"]),
            Some(file.into_bytes()),
        )
        .await
        .map(|_| ())
        .map_err(|reason| {
            if reason.contains("exit code: 100") {
                "one of those apps was not found in Debian, or could not be installed".to_owned()
            } else {
                format!("the apps could not be installed: {reason}")
            }
        })
    }

    async fn start(&self) -> Done {
        if !self.in_docker() {
            self.running.store(true, Ordering::Release);
            return Ok(());
        }
        ensure_host_box(&self.root).map_err(|_| "the guest-box folder could not be created")?;
        self.build_apps(&self.apps().packages).await?;
        self.go_on().await?;
        finish(
            self.compose(&["up", "-d", "--no-deps", "workbench-session"]),
            None,
        )
        .await?;
        self.go_on().await?;
        let up = finish(
            self.docker(&[
                "exec",
                SESSION_CONTAINER_NAME,
                "pgrep",
                "-u",
                "10001",
                "-x",
                "Xvfb",
            ]),
            None,
        )
        .await
        .is_ok();
        if !up {
            finish(
                self.docker(&[
                    "exec",
                    "-d",
                    "-u",
                    DESKTOP_USER,
                    SESSION_CONTAINER_NAME,
                    "/usr/local/bin/guest-session",
                ]),
                None,
            )
            .await?;
        }
        let started = Instant::now();
        while !self.view().await.is_ok_and(|view| view.desktop_ready) {
            self.go_on().await?;
            if started.elapsed() > Duration::from_secs(45) {
                return Err("the guest desktop did not start in time".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let (mode, private) = *lock(&self.choices);
        self.control(&ControlCommand::Mode { mode }).await?;
        self.control(&ControlCommand::Private { on: private })
            .await?;
        let privacy = lock(&self.privacy).clone();
        self.control(&ControlCommand::Privacy { settings: privacy })
            .await?;
        self.go_on().await?;
        self.running.store(true, Ordering::Release);
        Ok(())
    }

    /// Ends a job when the person has pressed Stop since it began.
    async fn go_on(&self) -> Done {
        if self.stopped.load(Ordering::Acquire) {
            self.stop().await?;
            return Err("You stopped the guest.".to_owned());
        }
        Ok(())
    }

    /// Ends the guest at once. It does not wait for other work or ask the guest.
    async fn stop(&self) -> Done {
        self.running.store(false, Ordering::Release);
        self.internet.store(false, Ordering::Release);
        if !self.in_docker() {
            return Ok(());
        }
        let _ = finish(self.docker(&["kill", SESSION_CONTAINER_NAME]), None).await;
        let _ = finish(self.docker(&["rm", "-f", EGRESS_CONTAINER]), None).await;
        let out = finish(
            self.docker(&[
                "ps",
                "-q",
                "--filter",
                "name=^isolated-workbench-(guest|egress)$",
            ]),
            None,
        )
        .await?;
        if out.is_empty() {
            Ok(())
        } else {
            Err("Docker did not stop the guest. Stop it from Docker Desktop.".to_owned())
        }
    }

    async fn set_internet(&self, on: bool) -> Done {
        if self.in_docker() && on {
            finish(
                self.compose(&[
                    "up",
                    "-d",
                    "--no-deps",
                    "--force-recreate",
                    "workbench-egress",
                ]),
                None,
            )
            .await?;
            self.go_on().await?;
        } else if self.in_docker() {
            finish(self.docker(&["rm", "-f", EGRESS_CONTAINER]), None).await?;
        }
        self.internet.store(on, Ordering::Release);
        Ok(())
    }

    /// Stops the guest so its home folder is not being written to.
    async fn pause_for_disk(&self) -> bool {
        let was = self.running.swap(false, Ordering::AcqRel);
        let _ = finish(
            self.docker(&["stop", "-t", "3", SESSION_CONTAINER_NAME]),
            None,
        )
        .await;
        was
    }

    async fn copy_volume(&self, from: &str, to: &str) -> Done {
        let from = format!("{from}:/from:ro");
        let to = format!("{to}:/to");
        finish(
            self.docker(&[
                "run",
                "--rm",
                "--network",
                "none",
                "--user",
                "0:0",
                "--read-only",
                "--cap-drop",
                "ALL",
                "--cap-add",
                "CHOWN",
                "--cap-add",
                "DAC_OVERRIDE",
                "--cap-add",
                "FOWNER",
                "--security-opt",
                "no-new-privileges:true",
                "-v",
                &from,
                "-v",
                &to,
                "--entrypoint",
                "sh",
                BASE_IMAGE,
                "-c",
                "find /to -mindepth 1 -delete && cp -a /from/. /to/",
            ]),
            None,
        )
        .await
        .map(|_| ())
    }

    async fn snapshots(&self) -> Vec<Value> {
        let filter = format!("name={SNAPSHOT_PREFIX}");
        let out = finish(
            self.docker(&["volume", "ls", "--filter", &filter, "--format", "{{.Name}}"]),
            None,
        )
        .await
        .unwrap_or_default();
        let names = String::from_utf8_lossy(&out).into_owned();
        let names: Vec<&str> = names
            .lines()
            .filter(|name| name.starts_with(SNAPSHOT_PREFIX))
            .collect();
        if names.is_empty() {
            return Vec::new();
        }
        let mut args = vec!["volume", "inspect", "--format", "{{.Name}} {{.CreatedAt}}"];
        args.extend(names);
        let out = finish(self.docker(&args), None).await.unwrap_or_default();
        let mut list: Vec<(String, String)> = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| {
                let (name, at) = line.split_once(' ')?;
                Some((
                    at.to_owned(),
                    name.strip_prefix(SNAPSHOT_PREFIX)?.to_owned(),
                ))
            })
            .collect();
        list.sort();
        list.into_iter()
            .rev()
            .map(|(created, name)| json!({ "name": name, "created": created }))
            .collect()
    }

    async fn install(&self, packages: &[String]) -> Done {
        if !self.in_docker() {
            return Err("apps can be installed only in the Docker guest".to_owned());
        }
        let mut all = self.apps();
        for name in packages {
            if !all.packages.contains(name) {
                all.packages.push(name.clone());
            }
        }
        self.build_apps(&all.packages).await?;
        self.save_apps(&all)?;
        self.start().await
    }

    /// Records a host-side approval in the audit file, bound to what was shown.
    fn record_approval(&self, request: &ApprovalRequest) -> Done {
        let (action, destination) = match request {
            ApprovalRequest::InternetOn { .. } => {
                (ApprovalActionKind::EnableGuestEgress, "public-web")
            }
            ApprovalRequest::InstallPackages { .. } => {
                (ApprovalActionKind::InstallGuestPackage, "debian-packages")
            }
            _ => return Ok(()),
        };
        let content = serde_json::to_string(request).unwrap_or_default();
        let spec = ActionApprovalSpec {
            action,
            target: "guest".to_owned(),
            data_sent: DataDisclosure {
                summary: content
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(500)
                    .collect(),
                byte_length: content.len() as u64,
                content_digest: request.digest(),
            },
            destination: destination.to_owned(),
            ttl_secs: 60,
        };
        let store = ApprovalStore::new(self.root.join(".workbench-approvals.json"));
        let caller = CallerActor::McpCaller {
            client_id: "guest-mcp".to_owned(),
            session_id: "viewer".to_owned(),
        };
        let person = HostOperatorAuthority::new_host_verified("viewer-person", "viewer")
            .map_err(|err| err.to_string())?;
        let now = current_epoch_secs();
        let text = |err: ApprovalStoreError| err.to_string();
        let id = store
            .enqueue_request(&caller, spec.clone(), now)
            .map_err(text)?;
        let receipt = store
            .approve_as_host_operator(&person, id.as_str(), now)
            .map_err(text)?;
        store
            .consume_grant(
                id.as_str(),
                receipt.raw_token_for_host_handoff(),
                &spec,
                now,
            )
            .map_err(text)
    }
}

fn validate_list(packages: &[String]) -> Done {
    if packages.len() > 40 {
        return Err("too many apps are installed".to_owned());
    }
    packages.chunks(10).try_for_each(validate_packages)
}

fn snapshot_volume(name: &str) -> Result<String, String> {
    let good = (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-');
    if good {
        Ok(format!("{SNAPSHOT_PREFIX}{name}"))
    } else {
        Err("Use lower-case letters, numbers, and hyphens for the name.".to_owned())
    }
}

/// Runs one longer job at a time, and keeps going if the page is closed.
async fn job<F>(viewer: &Shared, label: &str, work: impl FnOnce(Shared) -> F) -> Response
where
    F: Future<Output = Done> + Send + 'static,
{
    if viewer.work.try_lock().is_err() {
        return problem("Something else is still being done. Try again in a moment.");
    }
    let future = work(viewer.clone());
    let owner = viewer.clone();
    let label = label.to_owned();
    let result = tokio::spawn(async move {
        let _turn = owner.work.lock().await;
        *lock(&owner.busy) = Some(label);
        *lock(&owner.note) = None;
        owner.stopped.store(false, Ordering::Release);
        let result = future.await;
        *lock(&owner.busy) = None;
        *lock(&owner.note) = result.as_ref().err().cloned();
        result
    })
    .await
    .unwrap_or_else(|_| Err("that step stopped".to_owned()));
    answer(result)
}

fn problem(reason: &str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "error": reason }))).into_response()
}

fn answer(result: Done) -> Response {
    match result {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(reason) => problem(&reason),
    }
}

const PAGE_RULES: &str = "default-src 'none'; img-src 'self' blob: data:; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// Every request passes here: the right host name, the token, and for anything
/// that changes something, this page's own origin.
async fn guard(State(viewer): State<Shared>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let text = |name: header::HeaderName| headers.get(name).and_then(|value| value.to_str().ok());
    let path = request.uri().path();
    let auth = authorize_viewer_request(
        text(header::HOST),
        text(header::ORIGIN),
        request.uri().query().filter(|_| path == "/"),
        text(header::COOKIE),
        &viewer.token,
        viewer.port,
        request.method() != Method::GET || path == "/ws",
    );
    let mut response = if !auth.host_ok || !auth.origin_ok {
        StatusCode::FORBIDDEN.into_response()
    } else if !auth.token_ok {
        StatusCode::UNAUTHORIZED.into_response()
    } else {
        next.run(request).await
    };
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, PAGE_RULES),
    ] {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    response
}

fn text_reply(kind: &'static str, body: impl Into<Body>) -> Response {
    ([(header::CONTENT_TYPE, kind)], body.into()).into_response()
}

async fn index(State(viewer): State<Shared>, uri: Uri) -> Response {
    if token_from_query(uri.query()).is_none() {
        return text_reply("text/html; charset=utf-8", viewer_html());
    }
    let cookie = format!(
        "{VIEWER_COOKIE}={}; HttpOnly; SameSite=Strict; Path=/",
        viewer.token
    );
    let mut response = Redirect::to("/").into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

async fn host_json(State(viewer): State<Shared>) -> Response {
    viewer.check().await;
    let busy = lock(&viewer.busy).clone();
    let note = lock(&viewer.note).clone();
    Json(json!({
        "running": viewer.running.load(Ordering::Acquire),
        "internet": viewer.internet.load(Ordering::Acquire),
        "busy": busy,
        "note": note,
        "box": viewer.root.join("guest-box").to_string_lossy(),
    }))
    .into_response()
}

async fn snapshot(viewer: &Viewer) -> Result<GuestSnapshot, String> {
    if !viewer.running.load(Ordering::Acquire) {
        return Err("the guest is stopped".to_owned());
    }
    let command = viewer.guest(CONTROL_USER, "guest-agent", &["dump-observe"]);
    serde_json::from_slice(&finish(command, None).await?)
        .map_err(|_| "the guest picture was invalid".to_owned())
}

async fn frame_png(State(viewer): State<Shared>) -> Response {
    match snapshot(&viewer)
        .await
        .and_then(|shot| base64_decode(&shot.frame_png_base64))
    {
        Ok(png) => text_reply("image/png", png),
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn activity_json(State(viewer): State<Shared>) -> Response {
    match snapshot(&viewer).await {
        Ok(shot) => Json(json!({
            "host_access": shot.host_access,
            "frame": shot.frame,
            "session": shot.session,
        }))
        .into_response(),
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn input(State(viewer): State<Shared>, Json(event): Json<GuestInputEvent>) -> Response {
    if let Err(reason) = validate_input(&event) {
        return problem(&reason);
    }
    if !viewer.running.load(Ordering::Acquire) {
        return problem("The guest is stopped.");
    }
    let body = serde_json::to_vec(&event).unwrap_or_default();
    let command = viewer.guest(CONTROL_USER, "guest-agent", &["forward-input"]);
    answer(finish(command, Some(body)).await.map(|_| ()))
}

async fn stop(State(viewer): State<Shared>) -> Response {
    viewer.stopped.store(true, Ordering::Release);
    answer(viewer.stop().await)
}

async fn start(State(viewer): State<Shared>) -> Response {
    job(
        &viewer,
        "Starting the guest",
        |v| async move { v.start().await },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    on: bool,
}

async fn internet(State(viewer): State<Shared>, Json(change): Json<Switch>) -> Response {
    let label = if change.on {
        "Switching Internet on"
    } else {
        "Switching Internet off"
    };
    job(&viewer, label, |v| async move {
        v.set_internet(change.on).await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeChange {
    mode: AiMode,
}

async fn mode(State(viewer): State<Shared>, Json(change): Json<ModeChange>) -> Response {
    lock(&viewer.choices).0 = change.mode;
    answer(
        viewer
            .control(&ControlCommand::Mode { mode: change.mode })
            .await,
    )
}

async fn private(State(viewer): State<Shared>, Json(change): Json<Switch>) -> Response {
    lock(&viewer.choices).1 = change.on;
    answer(
        viewer
            .control(&ControlCommand::Private { on: change.on })
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: String,
    digest: String,
    approve: bool,
}

async fn decide(State(viewer): State<Shared>, Json(decision): Json<Decision>) -> Response {
    let found = match viewer.view().await {
        Ok(view) => view
            .approvals
            .into_iter()
            .find(|item| item.id == decision.id && item.state == ApprovalState::Pending),
        Err(reason) => return problem(&reason),
    };
    let Some(item) = found else {
        return problem("That request is no longer waiting.");
    };
    // The content is checked again here, not trusted from the guest or the page.
    if item.request.digest() != decision.digest || item.request.validate().is_err() {
        return problem("That request is not the one you were shown.");
    }
    if decision.approve && item.request.needs_host() && viewer.work.try_lock().is_err() {
        return problem("Something else is still being done. Try again in a moment.");
    }
    let command = ControlCommand::Decide {
        id: decision.id,
        digest: decision.digest,
        approve: decision.approve,
    };
    if let Err(reason) = viewer.control(&command).await {
        return problem(&reason);
    }
    if !decision.approve || !item.request.needs_host() {
        return answer(Ok(()));
    }
    if let Err(reason) = viewer.record_approval(&item.request) {
        return problem(&reason);
    }
    let label = match &item.request {
        ApprovalRequest::InstallPackages { packages, .. } => {
            format!("Installing {}", packages.join(", "))
        }
        _ => "Switching Internet on".to_owned(),
    };
    job(&viewer, &label, |v| async move {
        let result = match &item.request {
            ApprovalRequest::InstallPackages { packages, .. } => v.install(packages).await,
            _ => v.set_internet(true).await,
        };
        let note = result
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| "Done".to_owned());
        // An install restarts the guest, so this request may no longer exist there.
        let _ = v
            .control(&ControlCommand::Finish {
                id: item.id,
                ok: result.is_ok(),
                note,
            })
            .await;
        result
    })
    .await
}

async fn apps_list(State(viewer): State<Shared>) -> Response {
    Json(viewer.apps()).into_response()
}

async fn apps_add(State(viewer): State<Shared>, Json(change): Json<Apps>) -> Response {
    if let Err(reason) = validate_packages(&change.packages) {
        return problem(&reason);
    }
    let label = format!("Installing {}", change.packages.join(", "));
    job(&viewer, &label, |v| async move {
        v.install(&change.packages).await
    })
    .await
}

async fn apps_remove(State(viewer): State<Shared>, Json(change): Json<Apps>) -> Response {
    let label = format!("Removing {}", change.packages.join(", "));
    job(&viewer, &label, |v| async move {
        let mut apps = v.apps();
        apps.packages.retain(|name| !change.packages.contains(name));
        v.save_apps(&apps)?;
        v.start().await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}

async fn snapshots(State(viewer): State<Shared>) -> Response {
    let list = if viewer.in_docker() {
        viewer.snapshots().await
    } else {
        Vec::new()
    };
    Json(json!({ "snapshots": list })).into_response()
}

async fn snapshot_save(State(viewer): State<Shared>, Json(named): Json<Named>) -> Response {
    let volume = match snapshot_volume(&named.name) {
        Ok(volume) => volume,
        Err(reason) => return problem(&reason),
    };
    job(&viewer, "Saving a snapshot", |v| async move {
        let list = v.snapshots().await;
        if list.iter().any(|item| item["name"] == named.name.as_str()) {
            return Err("A snapshot already has that name.".to_owned());
        }
        let was = v.pause_for_disk().await;
        let result = v.copy_volume(HOME_VOLUME, &volume).await;
        if result.is_err() {
            let _ = finish(v.docker(&["volume", "rm", "-f", &volume]), None).await;
        }
        if was {
            v.start().await?;
        }
        result
    })
    .await
}

async fn snapshot_restore(State(viewer): State<Shared>, Json(named): Json<Named>) -> Response {
    let volume = match snapshot_volume(&named.name) {
        Ok(volume) => volume,
        Err(reason) => return problem(&reason),
    };
    job(&viewer, "Restoring the snapshot", |v| async move {
        let list = v.snapshots().await;
        if !list.iter().any(|item| item["name"] == named.name.as_str()) {
            return Err("That snapshot was not found.".to_owned());
        }
        v.pause_for_disk().await;
        v.copy_volume(&volume, HOME_VOLUME).await?;
        v.start().await
    })
    .await
}

async fn snapshot_delete(State(viewer): State<Shared>, Json(named): Json<Named>) -> Response {
    let volume = match snapshot_volume(&named.name) {
        Ok(volume) => volume,
        Err(reason) => return problem(&reason),
    };
    job(&viewer, "Deleting the snapshot", |v| async move {
        finish(v.docker(&["volume", "rm", &volume]), None)
            .await
            .map(|_| ())
    })
    .await
}

async fn reset(State(viewer): State<Shared>) -> Response {
    job(&viewer, "Resetting the guest", |v| async move {
        if !v.in_docker() {
            return Ok(());
        }
        v.stop().await?;
        let _ = finish(v.docker(&["rm", "-f", SESSION_CONTAINER_NAME]), None).await;
        finish(v.docker(&["volume", "rm", "-f", HOME_VOLUME]), None).await?;
        v.start().await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxPath {
    #[serde(default)]
    path: String,
}

async fn files(State(viewer): State<Shared>, Query(place): Query<BoxPath>) -> Response {
    let body = serde_json::to_vec(&GuestOp::FilesList { path: place.path }).unwrap_or_default();
    let command = viewer.guest(DESKTOP_USER, "guest-session", &["op"]);
    let list = finish(command, Some(body)).await.and_then(|bytes| {
        serde_json::from_slice::<Result<Value, String>>(&bytes)
            .unwrap_or_else(|_| Err("The file list was invalid.".to_owned()))
    });
    match list {
        Ok(list) => Json(list).into_response(),
        Err(reason) => problem(&reason),
    }
}

/// Streams a file into the guest box. It lands under a new random name that
/// nothing can have prepared, then the guest user moves it into place, so a link
/// inside the box can't point the viewer at a file on the host.
async fn receive(viewer: &Viewer, path: &str, mut body: Body) -> Done {
    use http_body_util::BodyExt;

    if !viewer.running.load(Ordering::Acquire) {
        return Err("Start the guest first.".to_owned());
    }
    let part = format!(".upload-{}.part", random_hex(16)?);
    let staged = ensure_host_box(&viewer.root)
        .map_err(|_| "the guest-box folder could not be created")?
        .join(&part);
    let written = async {
        let broken = |_| "the file could not be saved".to_owned();
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .await
            .map_err(broken)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file
                .set_permissions(fs::Permissions::from_mode(0o666))
                .await;
        }
        let mut file = tokio::io::BufWriter::with_capacity(1024 * 1024, file);
        let mut total = 0usize;
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| "the upload stopped early".to_owned())?;
            if let Ok(data) = frame.into_data() {
                total += data.len();
                if total > MAX_UPLOAD {
                    return Err("that file is too large".to_owned());
                }
                file.write_all(&data).await.map_err(broken)?;
            }
        }
        file.flush().await.map_err(broken)
    }
    .await;
    let placed = match written {
        Ok(()) => finish(
            viewer.guest(DESKTOP_USER, "guest-session", &["place", &part, path]),
            None,
        )
        .await
        .map(|_| ()),
        Err(reason) => Err(reason),
    };
    if placed.is_err() {
        let _ = fs::remove_file(&staged);
    }
    placed
}

async fn upload(
    State(viewer): State<Shared>,
    Query(place): Query<BoxPath>,
    body: Body,
) -> Response {
    answer(receive(&viewer, &place.path, body).await)
}

async fn download(State(viewer): State<Shared>, Query(place): Query<BoxPath>) -> Response {
    let command = viewer.guest(DESKTOP_USER, "guest-session", &["get", &place.path]);
    let bytes = match finish(command, None).await {
        Ok(bytes) => bytes,
        Err(reason) => return problem(&reason),
    };
    let name: String = place
        .path
        .rsplit('/')
        .next()
        .unwrap_or("file")
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || "._- ".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let mut response = text_reply("application/octet-stream", bytes);
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

/// The latest sites the guest asked for, from the proxy's own log.
async fn egress(State(viewer): State<Shared>) -> Response {
    let mut sites: Vec<Value> = Vec::new();
    if viewer.in_docker() && viewer.internet.load(Ordering::Acquire) {
        let command = viewer.docker(&["logs", "--tail", "200", EGRESS_CONTAINER]);
        let out = finish(command, None).await.unwrap_or_default();
        for line in String::from_utf8_lossy(&out).lines().rev() {
            let mut words = line.splitn(3, ' ');
            let (Some(result), Some(site)) = (words.next(), words.next()) else {
                continue;
            };
            let known = sites.iter().any(|seen| seen["site"] == site);
            if known || !matches!(result, "ALLOW" | "BLOCK") {
                continue;
            }
            sites.push(json!({
                "site": site,
                "allowed": result == "ALLOW",
                "reason": words.next(),
            }));
            if sites.len() >= 25 {
                break;
            }
        }
    }
    Json(json!({ "sites": sites })).into_response()
}

async fn live(State(viewer): State<Shared>, upgrade: WebSocketUpgrade) -> Response {
    if !viewer.running.load(Ordering::Acquire) {
        return problem("The guest is stopped.");
    }
    upgrade
        .max_message_size(MAX_INPUT_BYTES)
        .on_upgrade(move |socket| relay(viewer, socket))
}

/// Connects one page to one stream process in the guest.
async fn relay(viewer: Shared, mut socket: WebSocket) {
    let mut command = viewer.guest(CONTROL_USER, "guest-agent", &["bridge"]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let Ok(mut child) = command.spawn() else {
        return;
    };
    let (Some(mut to_guest), Some(from_guest)) = (child.stdin.take(), child.stdout.take()) else {
        return;
    };
    let (sender, mut frames) = tokio::sync::mpsc::channel::<Bytes>(8);
    let reader = tokio::spawn(async move {
        let mut from_guest = BufReader::with_capacity(256 * 1024, from_guest);
        while let Ok(size) = from_guest.read_u32().await {
            if size == 0 || size as usize > MAX_STREAM_MESSAGE {
                break;
            }
            let mut message = vec![0u8; size as usize];
            if from_guest.read_exact(&mut message).await.is_err()
                || sender.send(message.into()).await.is_err()
            {
                break;
            }
        }
    });
    loop {
        tokio::select! {
            frame = frames.recv() => match frame {
                Some(frame) if socket.send(Message::Binary(frame.clone())).await.is_ok() => {}
                _ => break,
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    // Read into known types here, so only valid messages reach the guest.
                    let Ok(message) = serde_json::from_str::<ViewerMessage>(&text) else {
                        continue;
                    };
                    if let ViewerMessage::Input { event } = &message
                        && validate_input(event).is_err()
                    {
                        continue;
                    }
                    let mut line = serde_json::to_vec(&message).unwrap_or_default();
                    line.push(b'\n');
                    if to_guest.write_all(&line).await.is_err() || to_guest.flush().await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    // Closing the input ends the process inside the guest too.
    drop(to_guest);
    reader.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    let _ = socket.send(Message::Close(None)).await;
}

fn write_url_file(root: &Path, port: u16, token: &str) -> Result<PathBuf, String> {
    let path = root.join(".workbench-viewer-url");
    fs::write(&path, format!("http://127.0.0.1:{port}/?token={token}\n"))
        .map_err(|_| "could not write the viewer address file".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

fn open_page(address: &str) {
    if env::var_os("WORKBENCH_NO_OPEN").is_some() {
        return;
    }
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        return;
    };
    let _ = command
        .arg(address)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Older versions can't make a network that has no route to this computer.
async fn check_docker(viewer: &Viewer) -> Done {
    let out = finish(
        viewer.docker(&["version", "--format", "{{.Server.Version}}"]),
        None,
    )
    .await?;
    let version = String::from_utf8_lossy(&out).trim().to_owned();
    let major = version
        .split('.')
        .next()
        .and_then(|n| n.parse::<u32>().ok());
    if major.is_some_and(|major| major < 28) {
        return Err(format!(
            "Docker Engine {version} is too old. Update Docker Desktop to 4.39 or later."
        ));
    }
    Ok(())
}

/// Builds the guest image and shows the progress in this terminal.
async fn build_image(root: &Path) -> Done {
    println!("Building the guest. The first time takes a few minutes.");
    let done = Command::new("docker")
        .args(["compose", "build", "workbench-session"])
        .env("WORKBENCH_GUEST_IMAGE", BASE_IMAGE)
        .current_dir(root)
        .status()
        .await
        .map_err(|_| {
            "Docker could not be started. Check that Docker Desktop is running.".to_owned()
        })?;
    if done.success() {
        Ok(())
    } else {
        Err("the guest could not be built; the reason is shown above".to_owned())
    }
}

// Providers and privacy ------------------------------------------------------

const PRIVACY_FILE: &str = ".workbench-privacy.json";
const PROVIDER_FILE: &str = ".workbench-provider.json";
const PROVIDER_KEY_FILE: &str = ".workbench-provider-key";
const PROVIDER_LOG_FILE: &str = ".workbench-provider-log.json";
const MAX_PROMPT_BYTES: usize = 8000;
const MAX_PROVIDER_REPLY: usize = 256 * 1024;

fn load_privacy(root: &Path) -> PrivacySettings {
    fs::read(root.join(PRIVACY_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PrivacySettings>(&bytes).ok())
        .and_then(|settings| settings.validate().ok())
        .unwrap_or_default()
}

fn load_provider(root: &Path) -> ProviderConfig {
    fs::read(root.join(PROVIDER_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ProviderConfig>(&bytes).ok())
        .unwrap_or_default()
}

fn key_saved(root: &Path) -> bool {
    fs::metadata(root.join(PROVIDER_KEY_FILE)).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn provider_log(root: &Path) -> Vec<Value> {
    fs::read(root.join(PROVIDER_LOG_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok())
        .unwrap_or_default()
}

fn write_private(path: &Path, bytes: &[u8]) -> Done {
    fs::write(path, bytes).map_err(|_| "the setting could not be saved".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn provider_view(viewer: &Viewer) -> Value {
    let config = load_provider(&viewer.root);
    json!({
        "config": config,
        "key_saved": key_saved(&viewer.root),
        "log": provider_log(&viewer.root),
    })
}

async fn privacy_get(State(viewer): State<Shared>) -> Response {
    let settings = lock(&viewer.privacy).clone();
    Json(json!({ "settings": settings, "disclosure": settings.disclosure() })).into_response()
}

async fn privacy_set(
    State(viewer): State<Shared>,
    Json(settings): Json<PrivacySettings>,
) -> Response {
    let settings = match settings.validate() {
        Ok(settings) => settings,
        Err(reason) => return problem(&reason),
    };
    let saved = serde_json::to_vec_pretty(&settings)
        .map_err(|_| "the setting could not be saved".to_owned())
        .and_then(|bytes| write_private(&viewer.root.join(PRIVACY_FILE), &bytes));
    if let Err(reason) = saved {
        return problem(&reason);
    }
    *lock(&viewer.privacy) = settings.clone();
    if viewer.running.load(Ordering::Acquire) {
        let applied = viewer
            .control(&ControlCommand::Privacy {
                settings: settings.clone(),
            })
            .await;
        if let Err(reason) = applied {
            return problem(&reason);
        }
    }
    Json(json!({ "settings": settings, "disclosure": settings.disclosure() })).into_response()
}

async fn provider_get(State(viewer): State<Shared>) -> Response {
    Json(provider_view(&viewer)).into_response()
}

async fn provider_set(
    State(viewer): State<Shared>,
    Json(config): Json<ProviderConfig>,
) -> Response {
    if let Err(reason) =
        isolated_agent_workbench::privacy::parse_endpoint(config.kind, &config.endpoint)
    {
        return problem(&reason);
    }
    if !config.model.is_empty()
        && let Err(reason) = isolated_agent_workbench::privacy::validate_model(&config.model)
    {
        return problem(&reason);
    }
    let saved = serde_json::to_vec_pretty(&config)
        .map_err(|_| "the setting could not be saved".to_owned())
        .and_then(|bytes| write_private(&viewer.root.join(PROVIDER_FILE), &bytes));
    match saved {
        Ok(()) => Json(provider_view(&viewer)).into_response(),
        Err(reason) => problem(&reason),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyChange {
    key: String,
}

async fn provider_key(State(viewer): State<Shared>, Json(change): Json<KeyChange>) -> Response {
    let key = change.key.trim();
    if let Err(reason) = isolated_agent_workbench::privacy::validate_key(key) {
        return problem(&reason);
    }
    let path = viewer.root.join(PROVIDER_KEY_FILE);
    let done = if key.is_empty() {
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("the key could not be deleted".to_owned()),
        }
    } else {
        write_private(&path, key.as_bytes())
    };
    match done {
        Ok(()) => Json(provider_view(&viewer)).into_response(),
        Err(reason) => problem(&reason),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderAsk {
    prompt: String,
}

fn log_provider_call(root: &Path, entry: Value) {
    let mut log = provider_log(root);
    log.push(entry);
    while log.len() > 50 {
        log.remove(0);
    }
    let _ = fs::write(
        root.join(PROVIDER_LOG_FILE),
        serde_json::to_vec_pretty(&log).unwrap_or_default(),
    );
}

/// Sends one prompt the person typed to the chosen provider.
/// The key is read here and sent only to that provider, in a header.
async fn provider_ask(State(viewer): State<Shared>, Json(ask): Json<ProviderAsk>) -> Response {
    let prompt = ask.prompt.trim().to_owned();
    if prompt.is_empty() || prompt.len() > MAX_PROMPT_BYTES {
        return problem("Write a prompt of up to 8000 bytes.");
    }
    let config = load_provider(&viewer.root);
    if !config.calls_allowed {
        return problem("Provider calls are off. Allow them in the Privacy tab first.");
    }
    if config.model.is_empty() {
        return problem("Choose a model name first.");
    }
    let endpoint =
        match isolated_agent_workbench::privacy::parse_endpoint(config.kind, &config.endpoint) {
            Ok(endpoint) => endpoint,
            Err(reason) => return problem(&reason),
        };
    let Ok(_turn) = viewer.provider_call.try_lock() else {
        return problem("A provider call is already running.");
    };
    let key = if config.kind == ProviderKind::Hosted {
        fs::read_to_string(viewer.root.join(PROVIDER_KEY_FILE))
            .ok()
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty())
    } else {
        None
    };
    if config.kind == ProviderKind::Hosted && key.is_none() {
        return problem("Save the hosted provider's key first.");
    }
    let url = format!(
        "{}://{}:{}{}/chat/completions",
        if endpoint.https { "https" } else { "http" },
        endpoint.host,
        endpoint.port,
        endpoint.path
    );
    let body = json!({
        "model": config.model,
        "messages": [{ "role": "user", "content": prompt }],
        "stream": false,
    });
    let sent = serde_json::to_vec(&body).unwrap_or_default().len();
    let started = Instant::now();
    let destination = format!("{}:{}", endpoint.host, endpoint.port);
    let outcome = tokio::task::spawn_blocking(move || -> Result<(u16, Vec<u8>), String> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|_| "the provider client could not start".to_owned())?;
        let mut request = client.post(&url).json(&body);
        if let Some(key) = key {
            request = request.bearer_auth(key);
        }
        let mut response = request
            .send()
            .map_err(|_| "the provider could not be reached".to_owned())?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match std::io::Read::read(&mut response, &mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    bytes.extend_from_slice(&chunk[..n]);
                    if bytes.len() > MAX_PROVIDER_REPLY {
                        return Err("the provider's answer was too large".to_owned());
                    }
                }
                Err(_) => return Err("the provider's answer could not be read".to_owned()),
            }
        }
        Ok((status, bytes))
    })
    .await
    .unwrap_or_else(|_| Err("the provider call stopped".to_owned()));
    let took_ms = started.elapsed().as_millis() as u64;
    let (status, bytes) = match outcome {
        Ok(value) => value,
        Err(reason) => {
            log_provider_call(
                &viewer.root,
                json!({ "at_epoch_secs": current_epoch_secs(), "destination": destination, "kind": config.kind, "bytes_sent": sent, "bytes_received": 0, "result": reason, "took_ms": took_ms }),
            );
            return problem(&reason);
        }
    };
    log_provider_call(
        &viewer.root,
        json!({ "at_epoch_secs": current_epoch_secs(), "destination": destination, "kind": config.kind, "bytes_sent": sent, "bytes_received": bytes.len(), "result": format!("HTTP {status}"), "took_ms": took_ms }),
    );
    if !(200..300).contains(&status) {
        return problem(&format!("The provider answered HTTP {status}."));
    }
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let text = answer["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| "The provider's answer had no message text.".to_owned());
    Json(json!({
        "answer": text.chars().take(20_000).collect::<String>(),
        "destination": destination,
        "bytes_sent": sent,
        "bytes_received": bytes.len(),
        "took_ms": took_ms,
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderDelete {
    what: String,
}

/// Deletion controls: the saved key, the provider settings, or the call log.
async fn provider_delete(
    State(viewer): State<Shared>,
    Json(delete): Json<ProviderDelete>,
) -> Response {
    let files: &[&str] = match delete.what.as_str() {
        "key" => &[PROVIDER_KEY_FILE],
        "settings" => &[PROVIDER_FILE],
        "log" => &[PROVIDER_LOG_FILE],
        "all" => &[PROVIDER_KEY_FILE, PROVIDER_FILE, PROVIDER_LOG_FILE],
        _ => return problem("what must be key, settings, log, or all"),
    };
    for file in files {
        match fs::remove_file(viewer.root.join(file)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return problem("that could not be deleted"),
        }
    }
    Json(provider_view(&viewer)).into_response()
}

fn voice_folder(viewer: &Viewer) -> Result<PathBuf, String> {
    isolated_agent_workbench::guest_ops::resolve(&viewer.root.join("guest-box"), "voice")
}

async fn voice_list(State(viewer): State<Shared>) -> Response {
    let mut files = Vec::new();
    if let Ok(dir) = voice_folder(&viewer)
        && dir.is_dir()
    {
        collect_voice(&dir, "voice", &mut files);
    }
    Json(json!({ "files": files })).into_response()
}

fn collect_voice(dir: &Path, prefix: &str, out: &mut Vec<Value>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if meta.is_dir() {
            collect_voice(&entry.path(), &format!("{prefix}/{name}"), out);
        } else if meta.is_file() {
            out.push(json!({ "path": format!("{prefix}/{name}"), "bytes": meta.len() }));
        }
    }
}

async fn voice_delete(State(viewer): State<Shared>) -> Response {
    let dir = match voice_folder(&viewer) {
        Ok(dir) => dir,
        Err(reason) => return problem(&reason),
    };
    if fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return problem("The voice folder is a link.");
    }
    if dir.is_dir()
        && let Err(_) = fs::remove_dir_all(&dir)
    {
        return problem("The voice files could not be deleted.");
    }
    Json(json!({ "ok": true })).into_response()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = env::current_dir()?;
    let port = env::var("WORKBENCH_VIEWER_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_VIEWER_PORT);
    let backend = match env::var("WORKBENCH_VIEWER_GUEST_URL") {
        Ok(url) => Backend::Local {
            port: url
                .strip_prefix("http://127.0.0.1:")
                .ok_or("guest URL must be a loopback address")?
                .to_owned(),
            token: env::var("WORKBENCH_GUEST_TOKEN")?,
        },
        Err(_) => Backend::Docker,
    };
    // Bind first, so a second viewer stops here instead of disturbing the guest.
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .map_err(|_| format!("Port {port} is in use. Another viewer may be running already."))?;
    // Port 0 means the system picked the port.
    let port = listener
        .local_addr()
        .map(|address| address.port())
        .unwrap_or(port);
    let viewer = Arc::new(Viewer {
        token: random_hex(32)?,
        port,
        root: root.clone(),
        backend,
        running: AtomicBool::new(false),
        internet: AtomicBool::new(false),
        checked: Mutex::new(None),
        busy: Mutex::new(None),
        note: Mutex::new(None),
        stopped: AtomicBool::new(false),
        work: AsyncMutex::new(()),
        choices: Mutex::new((AiMode::Together, false)),
        privacy: Mutex::new(load_privacy(&root)),
        provider_call: AsyncMutex::new(()),
    });
    if viewer.in_docker() {
        check_docker(&viewer).await?;
        if env::var_os("WORKBENCH_SKIP_BUILD").is_none() {
            build_image(&root).await?;
        }
        println!("Starting the guest desktop.");
        // Internet always starts switched off.
        let _ = viewer.set_internet(false).await;
    }
    viewer.start().await?;

    let path = write_url_file(&root, port, &viewer.token)?;
    println!(
        "The viewer is ready on http://127.0.0.1:{port}/. Its private address is in {} and was not printed.",
        path.display()
    );
    println!("Ctrl+C closes the viewer. The guest keeps running until you press Stop.");
    open_page(&format!("http://127.0.0.1:{port}/?token={}", viewer.token));

    let app = Router::new()
        .route("/", get(index))
        .route(
            "/viewer.css",
            get(|| async { text_reply("text/css; charset=utf-8", viewer_css()) }),
        )
        .route(
            "/viewer.js",
            get(|| async { text_reply("text/javascript; charset=utf-8", viewer_js()) }),
        )
        .route("/ws", get(live))
        .route("/host.json", get(host_json))
        .route("/frame.png", get(frame_png))
        .route("/activity.json", get(activity_json))
        .route("/input", post(input))
        .route("/stop", post(stop))
        .route("/start", post(start))
        .route("/internet", post(internet))
        .route("/mode", post(mode))
        .route("/private", post(private))
        .route("/decide", post(decide))
        .route("/apps", get(apps_list).post(apps_add))
        .route("/apps/remove", post(apps_remove))
        .route("/snapshots", get(snapshots).post(snapshot_save))
        .route("/snapshots/restore", post(snapshot_restore))
        .route("/snapshots/delete", post(snapshot_delete))
        .route("/reset", post(reset))
        .route("/files", get(files))
        .route("/download", get(download))
        .route("/egress.json", get(egress))
        .route("/privacy", get(privacy_get).post(privacy_set))
        .route("/provider", get(provider_get).post(provider_set))
        .route("/provider/key", post(provider_key))
        .route("/provider/ask", post(provider_ask))
        .route("/provider/delete", post(provider_delete))
        .route("/voice", get(voice_list).post(voice_delete))
        .layer(DefaultBodyLimit::max(MAX_INPUT_BYTES))
        .merge(
            Router::new()
                .route("/upload", post(upload))
                .layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .layer(middleware::from_fn_with_state(viewer.clone(), guard))
        .with_state(viewer);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_names_cannot_name_other_volumes() {
        assert_eq!(
            snapshot_volume("before-login").unwrap(),
            "isolated-workbench-snapshot-before-login"
        );
        for bad in ["", "../x", "A", "a b", "-rf", "x:/y", &"a".repeat(41)] {
            assert!(snapshot_volume(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn app_lists_are_checked_as_a_whole() {
        assert!(validate_list(&[]).is_ok());
        assert!(validate_list(&["gimp".to_owned()]).is_ok());
        assert!(validate_list(&["gimp".to_owned(), "x && y".to_owned()]).is_err());
        assert!(validate_list(&vec!["gimp".to_owned(); 41]).is_err());
    }
}
