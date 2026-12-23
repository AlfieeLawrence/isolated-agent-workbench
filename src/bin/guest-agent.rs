//! The guest control service and the small commands the host viewer runs with it.

#[cfg(not(unix))]
fn main() {
    eprintln!("guest-agent runs only inside the guest");
    std::process::exit(1);
}

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    guest::main()
}

#[cfg(unix)]
mod guest {
    use std::{
        env, fs,
        io::{self, BufRead, Read, Write},
        net::{IpAddr, SocketAddr},
        os::unix::fs::PermissionsExt,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicBool, AtomicU32, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    use axum::{
        Json, Router,
        extract::{DefaultBodyLimit, State},
        http::{HeaderMap, StatusCode, header::AUTHORIZATION},
        response::IntoResponse,
        routing::{get, post},
    };
    use isolated_agent_workbench::{
        encoding::random_hex,
        input::{GuestInputEvent, MAX_INPUT_BYTES, apply_input},
        observe::{DesktopMode, Screen, snapshot},
        png::encode_rgb_png,
        session::ControlCommand,
        viewer::{STREAM_CLIPBOARD, STREAM_FRAME, STREAM_STATE, ViewerMessage},
        workbench::{Workbench, run_dir},
    };
    use serde::Deserialize;
    use serde_json::{Value, json};
    use subtle::ConstantTimeEq;
    use tokio::net::TcpListener;

    type Error = Box<dyn std::error::Error>;

    #[derive(Clone)]
    struct App {
        token: Arc<String>,
        mode: DesktopMode,
        bench: Arc<Workbench>,
    }

    fn validate_token(token: &str) -> Result<(), &'static str> {
        if token.len() < 64 {
            return Err("the guest token must be at least 64 characters");
        }
        if token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        {
            return Err("the guest token must not contain whitespace or control characters");
        }
        Ok(())
    }

    /// Uses the token from the environment in tests. In the guest, a new random
    /// token is kept in a folder that only the control user can open.
    fn make_token() -> Result<String, Error> {
        if let Ok(token) = env::var("WORKBENCH_GUEST_TOKEN")
            && !token.is_empty()
        {
            validate_token(&token)?;
            return Ok(token);
        }
        let folder = run_dir();
        fs::create_dir_all(&folder)?;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        let token = random_hex(32)?;
        let path = folder.join("token");
        fs::write(&path, &token)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        Ok(token)
    }

    fn read_token() -> Result<String, Error> {
        let token = match env::var("WORKBENCH_GUEST_TOKEN") {
            Ok(token) if !token.is_empty() => token,
            _ => fs::read_to_string(run_dir().join("token"))?,
        };
        validate_token(&token)?;
        Ok(token)
    }

    fn port() -> String {
        env::var("WORKBENCH_GUEST_PORT").unwrap_or_else(|_| "43172".to_owned())
    }

    fn parse_loopback_bind(bind_raw: &str, port_raw: &str) -> Result<SocketAddr, String> {
        let ip: IpAddr = bind_raw
            .parse()
            .map_err(|_| "WORKBENCH_GUEST_BIND must be a valid loopback IP address".to_owned())?;
        if !ip.is_loopback() {
            return Err("WORKBENCH_GUEST_BIND must be a loopback address".to_owned());
        }
        match port_raw.parse::<u16>() {
            // Port 0 lets the system pick a free port. Tests use it so that two
            // test runs never compete for the same port.
            Ok(port) if port > 0 || port_raw == "0" => Ok(SocketAddr::new(ip, port)),
            _ => Err("WORKBENCH_GUEST_PORT must be between 0 and 65535".to_owned()),
        }
    }

    fn authorized(headers: &HeaderMap, token: &str) -> bool {
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(token.as_bytes())))
    }

    type Answer = (StatusCode, Json<Value>);

    fn refuse(code: StatusCode, reason: &str) -> Answer {
        (code, Json(json!({ "error": reason })))
    }

    fn unauthorized() -> Answer {
        refuse(StatusCode::UNAUTHORIZED, "unauthorized")
    }

    async fn status(State(app): State<App>, headers: HeaderMap) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        (StatusCode::OK, Json(app.bench.status().await))
    }

    async fn state(State(app): State<App>, headers: HeaderMap) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        (
            StatusCode::OK,
            Json(serde_json::to_value(app.bench.view().await).unwrap_or_default()),
        )
    }

    async fn snapshot_route(State(app): State<App>, headers: HeaderMap) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        let view = app.bench.view().await;
        match app
            .bench
            .capture()
            .await
            .and_then(|frame| snapshot(app.mode, &frame, view))
        {
            Ok(shot) => (
                StatusCode::OK,
                Json(serde_json::to_value(shot).unwrap_or_default()),
            ),
            Err(reason) => refuse(StatusCode::SERVICE_UNAVAILABLE, &reason),
        }
    }

    async fn control(
        State(app): State<App>,
        headers: HeaderMap,
        Json(command): Json<ControlCommand>,
    ) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        let done = app.bench.state().control(command);
        match done {
            Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
            Err(reason) => refuse(StatusCode::CONFLICT, &reason),
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ToolCall {
        tool: String,
        args: Value,
    }

    async fn tool(
        State(app): State<App>,
        headers: HeaderMap,
        Json(call): Json<ToolCall>,
    ) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        let answer = match app.bench.call(&call.tool, call.args).await {
            Ok(reply) => json!({ "ok": reply.json, "images": reply.images }),
            Err(reason) => json!({ "error": reason }),
        };
        (StatusCode::OK, Json(answer))
    }

    async fn input(
        State(app): State<App>,
        headers: HeaderMap,
        Json(event): Json<GuestInputEvent>,
    ) -> impl IntoResponse {
        if !authorized(&headers, &app.token) {
            return unauthorized();
        }
        let done = app
            .bench
            .screen()
            .and_then(|screen| apply_input(&screen, &event));
        match done {
            Ok(()) => (StatusCode::OK, Json(json!({ "accepted": true }))),
            Err(reason) => refuse(StatusCode::BAD_REQUEST, &reason),
        }
    }

    #[tokio::main]
    async fn serve() -> Result<(), Error> {
        let address = parse_loopback_bind(
            &env::var("WORKBENCH_GUEST_BIND").unwrap_or_else(|_| "127.0.0.1".to_owned()),
            &port(),
        )?;
        let mode = DesktopMode::from_env();
        let app = App {
            token: Arc::new(make_token()?),
            mode,
            bench: Workbench::new(mode),
        };
        let router = Router::new()
            .route("/health", get(|| async { Json(json!({ "ok": true })) }))
            .route("/v1/status", get(status))
            .route("/v1/state", get(state))
            .route("/v1/snapshot", get(snapshot_route))
            .route("/v1/control", post(control))
            .route("/v1/tool", post(tool))
            .route("/v1/input", post(input))
            .layer(DefaultBodyLimit::max(24 * 1024 * 1024))
            .with_state(app);
        let listener = TcpListener::bind(address).await?;
        // When asked, record the port actually in use, so a caller that asked
        // for port 0 can find it.
        if let Some(path) = env::var_os("WORKBENCH_GUEST_PORT_FILE") {
            fs::write(path, listener.local_addr()?.port().to_string())?;
        }
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let mut stop =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .expect("signal handler");
                tokio::select! {
                    _ = stop.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            })
            .await?;
        Ok(())
    }

    fn client() -> Result<reqwest::blocking::Client, Error> {
        Ok(reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?)
    }

    fn fetch(path: &str) -> Result<Vec<u8>, Error> {
        let reply = client()?
            .get(format!("http://127.0.0.1:{}{path}", port()))
            .bearer_auth(read_token()?)
            .send()?;
        if !reply.status().is_success() {
            return Err("the guest is not ready".into());
        }
        Ok(reply.bytes()?.to_vec())
    }

    /// Sends JSON from stdin to the service. Used by the host viewer.
    fn post_stdin(path: &str) -> Result<(), Error> {
        let mut body = Vec::new();
        io::stdin()
            .take(MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut body)?;
        if body.len() > MAX_INPUT_BYTES {
            return Err("that request is too large".into());
        }
        let reply = client()?
            .post(format!("http://127.0.0.1:{}{path}", port()))
            .bearer_auth(read_token()?)
            .header("content-type", "application/json")
            .body(body)
            .send()?;
        let good = reply.status().is_success();
        let text = reply.text()?;
        if !good {
            let reason = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| value["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "the guest refused that".to_owned());
            return Err(reason.into());
        }
        println!("{text}");
        Ok(())
    }

    struct Wire(Mutex<io::Stdout>);

    impl Wire {
        fn send(&self, kind: u8, parts: &[&[u8]]) -> io::Result<()> {
            let size = 1 + parts.iter().map(|part| part.len()).sum::<usize>();
            let mut out = self.0.lock().unwrap_or_else(|e| e.into_inner());
            out.write_all(&(size as u32).to_be_bytes())?;
            out.write_all(&[kind])?;
            for part in parts {
                out.write_all(part)?;
            }
            out.flush()
        }
    }

    /// Something for the frame loop to do.
    #[derive(Default)]
    struct Wake {
        flag: Mutex<bool>,
        signal: Condvar,
    }

    impl Wake {
        fn set(&self) {
            *self.flag.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.signal.notify_one();
        }

        fn wait(&self) {
            let mut flag = self.flag.lock().unwrap_or_else(|e| e.into_inner());
            while !*flag {
                flag = self.signal.wait(flag).unwrap_or_else(|e| e.into_inner());
            }
            *flag = false;
        }
    }

    fn mark_person_active() {
        let _ = fs::write(run_dir().join("person"), b"");
    }

    /// Streams changed parts of the guest screen to the viewer and takes its input.
    fn bridge() -> Result<(), Error> {
        let mode = DesktopMode::from_env();
        let started = Instant::now();
        let screen = loop {
            match Screen::open(mode) {
                Ok(screen) => break screen,
                Err(reason) if started.elapsed() > Duration::from_secs(20) => {
                    return Err(reason.into());
                }
                Err(_) => thread::sleep(Duration::from_millis(150)),
            }
        };
        let wire = Arc::new(Wire(Mutex::new(io::stdout())));
        let wake = Arc::new(Wake::default());
        let acked = Arc::new(AtomicU32::new(0));
        let refresh = Arc::new(AtomicBool::new(true));
        wake.set();

        thread::spawn({
            let (screen, wire, wake) = (screen.clone(), wire.clone(), wake.clone());
            let (acked, refresh) = (acked.clone(), refresh.clone());
            move || {
                for line in io::stdin().lock().lines() {
                    let Ok(line) = line else { break };
                    if line.len() > MAX_INPUT_BYTES {
                        continue;
                    }
                    let Ok(message) = serde_json::from_str::<ViewerMessage>(&line) else {
                        continue;
                    };
                    match message {
                        ViewerMessage::Input { event } => {
                            if !event.is_movement() {
                                mark_person_active();
                            }
                            let _ = apply_input(&screen, &event);
                        }
                        ViewerMessage::Ack { seq } => {
                            acked.store(seq, Ordering::Release);
                            wake.set();
                        }
                        ViewerMessage::Refresh => {
                            refresh.store(true, Ordering::Release);
                            wake.set();
                        }
                        ViewerMessage::Copy => {
                            #[cfg(target_os = "linux")]
                            if let Ok(text) = isolated_agent_workbench::input::clipboard::get() {
                                let _ = wire.send(STREAM_CLIPBOARD, &[text.as_bytes()]);
                            }
                            #[cfg(not(target_os = "linux"))]
                            let _ = wire.send(STREAM_CLIPBOARD, &[]);
                        }
                    }
                }
                // The viewer closed its side.
                std::process::exit(0);
            }
        });

        thread::spawn({
            let wire = wire.clone();
            move || {
                let mut last = Vec::new();
                loop {
                    if let Ok(body) = fetch("/v1/state")
                        && body != last
                    {
                        if wire.send(STREAM_STATE, &[&body]).is_err() {
                            std::process::exit(0);
                        }
                        last = body;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }
        });

        #[cfg(target_os = "linux")]
        if let Screen::X11(display) = &screen {
            return stream_x11(display, &wire, &wake, &acked, &refresh);
        }
        let mut seq = 0u32;
        loop {
            if refresh.swap(false, Ordering::AcqRel) {
                seq += 1;
                let frame = screen.capture()?;
                let png = encode_rgb_png(frame.width, frame.height, &frame.rgb)?;
                send_part(&wire, seq, true, [0, 0, frame.width, frame.height], &png)?;
            }
            let _ = acked.load(Ordering::Acquire);
            wake.wait();
        }
    }

    fn send_part(wire: &Wire, seq: u32, last: bool, area: [u32; 4], png: &[u8]) -> io::Result<()> {
        let mut head = Vec::with_capacity(13);
        head.extend_from_slice(&seq.to_be_bytes());
        head.push(u8::from(last));
        for value in area {
            head.extend_from_slice(&(value as u16).to_be_bytes());
        }
        wire.send(STREAM_FRAME, &[&head, png])
    }

    #[cfg(target_os = "linux")]
    fn stream_x11(
        display: &Arc<isolated_agent_workbench::x11::Display>,
        wire: &Wire,
        wake: &Arc<Wake>,
        acked: &AtomicU32,
        refresh: &AtomicBool,
    ) -> Result<(), Error> {
        use isolated_agent_workbench::frames::merge;

        const MIN_GAP: Duration = Duration::from_millis(16);
        let tracker = display.track_changes()?;
        thread::spawn({
            let (display, wake) = (display.clone(), wake.clone());
            move || {
                while display.wait_for_change().is_ok() {
                    wake.set();
                }
                std::process::exit(0);
            }
        });
        let mut seq = 0u32;
        let mut last_sent = Instant::now() - MIN_GAP;
        let mut waiting = Vec::new();
        loop {
            wake.wait();
            let full = refresh.swap(false, Ordering::AcqRel);
            // At most two unconfirmed updates, so a slow page never builds a queue.
            if !full && seq.wrapping_sub(acked.load(Ordering::Acquire)) >= 2 {
                continue;
            }
            if let Some(rest) = MIN_GAP.checked_sub(last_sent.elapsed()) {
                thread::sleep(rest);
            }
            waiting.extend(display.changes(&tracker)?);
            if full {
                acked.store(seq, Ordering::Release);
                waiting = vec![display.full()];
            }
            let parts = merge(std::mem::take(&mut waiting));
            if parts.is_empty() {
                continue;
            }
            seq = seq.wrapping_add(1);
            last_sent = Instant::now();
            let count = parts.len();
            for (index, part) in parts.into_iter().enumerate() {
                let frame = display.capture(part)?;
                let png = encode_rgb_png(frame.width, frame.height, &frame.rgb)?;
                send_part(
                    wire,
                    seq,
                    index + 1 == count,
                    [part.x, part.y, part.w, part.h],
                    &png,
                )?;
            }
        }
    }

    pub fn main() -> Result<(), Error> {
        match env::args().nth(1).as_deref() {
            None => serve(),
            Some("bridge") => bridge(),
            Some("dump-observe") => {
                io::stdout().write_all(&fetch("/v1/snapshot")?)?;
                Ok(())
            }
            Some("state") => {
                io::stdout().write_all(&fetch("/v1/state")?)?;
                Ok(())
            }
            Some("control") => post_stdin("/v1/control"),
            Some("forward-input") => post_stdin("/v1/input"),
            Some(_) => Err("unknown command".into()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn binds_only_to_loopback_and_needs_a_strong_token() {
            assert!(parse_loopback_bind("127.0.0.1", "43172").is_ok());
            assert!(parse_loopback_bind("0.0.0.0", "43172").is_err());
            assert!(parse_loopback_bind("127.0.0.1", "0").is_ok());
            assert!(parse_loopback_bind("127.0.0.1", "00").is_err());
            assert!(parse_loopback_bind("127.0.0.1", "70000").is_err());
            assert!(validate_token("short").is_err());
            assert!(validate_token(&"a".repeat(64)).is_ok());
            assert!(validate_token(&format!("{} ", "a".repeat(64))).is_err());
        }

        #[test]
        fn bearer_token_must_match_exactly() {
            let token = "b".repeat(64);
            let mut headers = HeaderMap::new();
            assert!(!authorized(&headers, &token));
            headers.insert(AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
            assert!(authorized(&headers, &token));
            headers.insert(AUTHORIZATION, token.parse().unwrap());
            assert!(!authorized(&headers, &token));
        }
    }
}
