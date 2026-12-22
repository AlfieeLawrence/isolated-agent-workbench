use std::{
    env, fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use isolated_agent_workbench::{
    encoding::{base64_decode, random_hex},
    guest_box::{ensure_host_box, guest_network_allowed},
    input::{GuestInputEvent, MAX_INPUT_BYTES, validate_input},
    observe::{GuestSnapshot, MAX_SNAPSHOT_BYTES},
    png::inspect_png,
    viewer::{
        DEFAULT_VIEWER_PORT, SESSION_CONTAINER_NAME, VIEWER_COOKIE, authorize_viewer_request,
        viewer_css, viewer_html, viewer_js,
    },
};
use serde_json::json;
use tokio::net::TcpListener;

#[derive(Clone)]
enum GuestBackend {
    Docker { container: String },
    Loopback { base_url: String, token: String },
}

#[derive(Clone)]
struct ViewerState {
    token: Arc<String>,
    port: u16,
    backend: GuestBackend,
    stopped: Arc<Mutex<bool>>,
}

fn project_root() -> PathBuf {
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn load_guest_token(root: &Path) -> Result<String, String> {
    if let Ok(token) = env::var("WORKBENCH_GUEST_TOKEN") {
        return Ok(token);
    }
    let contents = fs::read_to_string(root.join(".env"))
        .map_err(|_| "Guest token is missing. Run the setup script first.".to_owned())?;
    contents
        .lines()
        .find_map(|line| {
            line.strip_prefix("WORKBENCH_GUEST_TOKEN=")
                .map(|value| value.trim().to_owned())
        })
        .ok_or_else(|| "Guest token is missing. Run the setup script first.".to_owned())
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn request_allowed(
    state: &ViewerState,
    headers: &HeaderMap,
    query: Option<&str>,
    require_origin: bool,
) -> Result<(), StatusCode> {
    let auth = authorize_viewer_request(
        header_str(headers, header::HOST),
        header_str(headers, header::ORIGIN),
        query,
        header_str(headers, header::COOKIE),
        &state.token,
        state.port,
        require_origin,
    );
    if !auth.host_ok {
        return Err(StatusCode::FORBIDDEN);
    }
    if !auth.origin_ok {
        return Err(StatusCode::FORBIDDEN);
    }
    if !auth.token_ok {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; img-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

async fn index(
    State(state): State<ViewerState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, uri.query(), false) {
        return status.into_response();
    }
    if isolated_agent_workbench::viewer::token_from_query(uri.query()).is_some() {
        let cookie = format!(
            "{VIEWER_COOKIE}={}; HttpOnly; SameSite=Strict; Path=/",
            state.token
        );
        let mut response = Redirect::to("/").into_response();
        response.headers_mut().insert(
            header::SET_COOKIE,
            HeaderValue::from_str(&cookie).unwrap_or(HeaderValue::from_static("")),
        );
        return security_headers(response);
    }
    security_headers(
        (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            viewer_html(),
        )
            .into_response(),
    )
}

async fn css(State(state): State<ViewerState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, false) {
        return status.into_response();
    }
    security_headers(
        (
            [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
            viewer_css(),
        )
            .into_response(),
    )
}

async fn js(State(state): State<ViewerState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, false) {
        return status.into_response();
    }
    security_headers(
        (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            viewer_js(),
        )
            .into_response(),
    )
}

fn fetch_snapshot(state: &ViewerState) -> Result<GuestSnapshot, String> {
    if *state.stopped.lock().map_err(|_| "stop lock")? {
        return Err("guest session is stopped".to_owned());
    }
    let body = match &state.backend {
        GuestBackend::Docker { container } => {
            let output = Command::new("docker")
                .args([
                    "exec",
                    container,
                    "/usr/local/bin/guest-agent",
                    "dump-observe",
                ])
                .output()
                .map_err(|_| "could not read the guest snapshot".to_owned())?;
            if !output.status.success() {
                return Err("guest snapshot command failed".to_owned());
            }
            output.stdout
        }
        GuestBackend::Loopback { base_url, token } => {
            let client = reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|_| "could not create guest client".to_owned())?;
            let response = client
                .get(format!("{base_url}/v1/snapshot"))
                .bearer_auth(token)
                .send()
                .map_err(|_| "guest snapshot is unavailable".to_owned())?;
            if !response.status().is_success() {
                return Err("guest snapshot is unavailable".to_owned());
            }
            response
                .bytes()
                .map_err(|_| "could not read guest snapshot".to_owned())?
                .to_vec()
        }
    };
    if body.len() > MAX_SNAPSHOT_BYTES {
        return Err("guest snapshot exceeded the size limit".to_owned());
    }
    serde_json::from_slice(&body).map_err(|_| "guest snapshot was invalid".to_owned())
}

fn send_input(state: &ViewerState, event: &GuestInputEvent) -> Result<(), String> {
    validate_input(event)?;
    if *state.stopped.lock().map_err(|_| "stop lock")? {
        return Err("guest session is stopped".to_owned());
    }
    let payload = serde_json::to_vec(event).map_err(|_| "could not encode input".to_owned())?;
    match &state.backend {
        GuestBackend::Docker { container } => {
            let mut child = Command::new("docker")
                .args([
                    "exec",
                    "-i",
                    container,
                    "/usr/local/bin/guest-agent",
                    "forward-input",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "could not send guest input".to_owned())?;
            if let Some(stdin) = child.stdin.as_mut() {
                stdin
                    .write_all(&payload)
                    .map_err(|_| "could not write guest input".to_owned())?;
            }
            let status = child
                .wait()
                .map_err(|_| "guest input command failed".to_owned())?;
            if status.success() {
                Ok(())
            } else {
                Err("guest rejected input".to_owned())
            }
        }
        GuestBackend::Loopback { base_url, token } => {
            let client = reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|_| "could not create guest client".to_owned())?;
            let response = client
                .post(format!("{base_url}/v1/input"))
                .bearer_auth(token)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload)
                .send()
                .map_err(|_| "guest input is unavailable".to_owned())?;
            if response.status().is_success() {
                Ok(())
            } else {
                Err("guest rejected input".to_owned())
            }
        }
    }
}

fn stop_guest(state: &ViewerState) -> Result<(), String> {
    if let Ok(mut stopped) = state.stopped.lock() {
        *stopped = true;
    }
    match &state.backend {
        GuestBackend::Docker { container } => {
            let status = Command::new("docker")
                .args(["stop", container])
                .status()
                .map_err(|_| "could not stop the guest session".to_owned())?;
            if status.success() {
                Ok(())
            } else {
                Err("guest stop failed".to_owned())
            }
        }
        GuestBackend::Loopback { .. } => Ok(()),
    }
}

async fn frame_png(State(state): State<ViewerState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, false) {
        return status.into_response();
    }
    match tokio::task::spawn_blocking({
        let state = state.clone();
        move || fetch_snapshot(&state)
    })
    .await
    {
        Ok(Ok(snapshot)) => match base64_decode(&snapshot.frame_png_base64) {
            Ok(png) if inspect_png(&png).is_ok() => security_headers(
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "image/png")
                    .body(Body::from(png))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
            ),
            _ => StatusCode::BAD_GATEWAY.into_response(),
        },
        _ => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn activity_json(State(state): State<ViewerState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, false) {
        return status.into_response();
    }
    match tokio::task::spawn_blocking({
        let state = state.clone();
        move || fetch_snapshot(&state)
    })
    .await
    {
        Ok(Ok(snapshot)) => security_headers(
            Json(json!({
                "desktop_provider": snapshot.desktop_provider,
                "guest_user": snapshot.guest_user,
                "host_access": snapshot.host_access,
                "frame": snapshot.frame,
                "activity": snapshot.activity,
            }))
            .into_response(),
        ),
        _ => StatusCode::BAD_GATEWAY.into_response(),
    }
}

async fn input(
    State(state): State<ViewerState>,
    headers: HeaderMap,
    Json(event): Json<GuestInputEvent>,
) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, true) {
        return status.into_response();
    }
    match tokio::task::spawn_blocking({
        let state = state.clone();
        move || send_input(&state, &event)
    })
    .await
    {
        Ok(Ok(())) => security_headers(Json(json!({ "ok": true })).into_response()),
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn stop(State(state): State<ViewerState>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(status) = request_allowed(&state, &headers, None, true) {
        return status.into_response();
    }
    match tokio::task::spawn_blocking({
        let state = state.clone();
        move || stop_guest(&state)
    })
    .await
    {
        Ok(Ok(())) => security_headers(Json(json!({ "ok": true })).into_response()),
        _ => StatusCode::BAD_GATEWAY.into_response(),
    }
}

fn start_docker_session(root: &Path) -> Result<(), String> {
    ensure_host_box(root).map_err(|_| "could not create the guest box folder".to_owned())?;
    let mut args = vec![
        "compose".to_owned(),
        "--project-directory".to_owned(),
        root.to_str().ok_or("project path is invalid")?.to_owned(),
        "--env-file".to_owned(),
        root.join(".env")
            .to_str()
            .ok_or("env path is invalid")?
            .to_owned(),
        "-f".to_owned(),
        root.join("compose.yaml")
            .to_str()
            .ok_or("compose path is invalid")?
            .to_owned(),
    ];
    if guest_network_allowed() {
        args.push("-f".to_owned());
        args.push(
            root.join("compose.network.yaml")
                .to_str()
                .ok_or("network compose path is invalid")?
                .to_owned(),
        );
    }
    args.extend([
        "up".to_owned(),
        "-d".to_owned(),
        "workbench-session".to_owned(),
    ]);
    let status = Command::new("docker")
        .args(&args)
        .status()
        .map_err(|_| "could not start the guest session".to_owned())?;
    if status.success() {
        Ok(())
    } else {
        Err("guest session failed to start".to_owned())
    }
}

fn wait_for_docker_snapshot(container: &str) -> Result<(), String> {
    for _ in 0..50 {
        let output = Command::new("docker")
            .args([
                "exec",
                container,
                "/usr/local/bin/guest-agent",
                "dump-observe",
            ])
            .output();
        if let Ok(output) = output
            && output.status.success()
            && output.stdout.len() > 32
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("guest session did not become ready".to_owned())
}

fn write_url_file(root: &Path, port: u16, token: &str) -> Result<PathBuf, String> {
    let path = root.join(".workbench-viewer-url");
    let url = format!("http://127.0.0.1:{port}/?token={token}\n");
    fs::write(&path, url).map_err(|_| "could not write the viewer URL file".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = project_root();
    let port = env::var("WORKBENCH_VIEWER_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_VIEWER_PORT);
    let token = random_hex(32)?;

    let backend = if let Ok(base_url) = env::var("WORKBENCH_VIEWER_GUEST_URL") {
        if !base_url.starts_with("http://127.0.0.1:") {
            return Err("guest URL must be a host loopback address".into());
        }
        GuestBackend::Loopback {
            base_url,
            token: load_guest_token(&root)?,
        }
    } else {
        start_docker_session(&root).map_err(std::io::Error::other)?;
        wait_for_docker_snapshot(SESSION_CONTAINER_NAME).map_err(std::io::Error::other)?;
        GuestBackend::Docker {
            container: SESSION_CONTAINER_NAME.to_owned(),
        }
    };

    let url_path = write_url_file(&root, port, &token).map_err(std::io::Error::other)?;
    println!(
        "Viewer listening on http://127.0.0.1:{port}/. Open the URL stored in {}. The token was not printed.",
        url_path.display()
    );

    let state = ViewerState {
        token: Arc::new(token),
        port,
        backend,
        stopped: Arc::new(Mutex::new(false)),
    };
    let app = Router::new()
        .route("/", get(index))
        .route("/viewer.css", get(css))
        .route("/viewer.js", get(js))
        .route("/frame.png", get(frame_png))
        .route("/activity.json", get(activity_json))
        .route("/input", post(input))
        .route("/stop", post(stop))
        .layer(DefaultBodyLimit::max(MAX_INPUT_BYTES))
        .with_state(state);

    let bind = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(bind).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
