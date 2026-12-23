//! The desktop itself. Runs as the unprivileged desktop user, never as the control user.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("guest-session runs only inside the guest");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    session::main()
}

#[cfg(target_os = "linux")]
mod session {
    use std::{
        env, fs,
        io::{self, Read, Write},
        os::unix::{fs::PermissionsExt, process::CommandExt},
        path::Path,
        process::{Child, Command, Stdio},
        thread,
        time::Duration,
    };

    use isolated_agent_workbench::guest_ops::{self, GuestOp, HELPER_SOCKET, box_root, resolve};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::{UnixListener, UnixStream},
    };

    type Error = Box<dyn std::error::Error>;

    const CONTROL_UID: u32 = 10002;
    const MAX_REQUEST: u64 = 24 * 1024 * 1024;

    fn spawn(program: &str, args: &[&str]) -> io::Result<Child> {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }

    fn wait_for_display() -> Result<(), String> {
        for _ in 0..200 {
            if Path::new("/tmp/.X11-unix/X99").exists() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(25));
        }
        Err("the guest display did not start".to_owned())
    }

    /// First stage: sets up the environment, then starts again under a session bus.
    fn start() -> Result<(), Error> {
        fs::create_dir_all("/tmp/workbench")?;
        fs::set_permissions("/tmp/workbench", fs::Permissions::from_mode(0o711))?;
        fs::create_dir_all("/tmp/run-guest")?;
        fs::set_permissions("/tmp/run-guest", fs::Permissions::from_mode(0o700))?;
        fs::create_dir_all("/tmp/.X11-unix").ok();
        for folder in ["workspace", "downloads"] {
            fs::create_dir_all(box_root().join(folder)).ok();
        }
        let proxy = "http://egress:3128";
        let error = Command::new("dbus-run-session")
            .args(["--", "/usr/local/bin/guest-session", "desktop"])
            .env("DISPLAY", ":99")
            .env("HOME", "/home/guest")
            .env("USER", "guest")
            .env("SHELL", "/bin/bash")
            .env("LANG", "C.UTF-8")
            .env("XDG_RUNTIME_DIR", "/tmp/run-guest")
            .env("XDG_CURRENT_DESKTOP", "XFCE")
            .env("NO_AT_BRIDGE", "1")
            .env("MOZ_CRASHREPORTER_DISABLE", "1")
            .env("http_proxy", proxy)
            .env("https_proxy", proxy)
            .env("HTTP_PROXY", proxy)
            .env("HTTPS_PROXY", proxy)
            .env("no_proxy", "localhost,127.0.0.1")
            .env("NO_PROXY", "localhost,127.0.0.1")
            .env_remove("WORKBENCH_GUEST_TOKEN")
            .current_dir("/home/guest")
            .exec();
        Err(error.into())
    }

    fn desktop() -> Result<(), Error> {
        let mut display = spawn(
            "Xvfb",
            &[
                ":99",
                "-screen",
                "0",
                "1280x800x24",
                "-nolisten",
                "tcp",
                "-ac",
                "-dpi",
                "96",
            ],
        )?;
        wait_for_display()?;
        let _ = Command::new("setxkbmap").arg("gb").status();
        // Leaves the desktop user's own socket as the only way in for the control user.
        let _ = fs::remove_file(HELPER_SOCKET);
        thread::spawn(|| {
            if let Err(error) = serve() {
                eprintln!("guest helper stopped: {error}");
                std::process::exit(1);
            }
        });

        let parts = ["xfsettingsd", "xfwm4", "xfdesktop", "xfce4-panel"];
        let mut running: Vec<Option<Child>> =
            parts.iter().map(|part| spawn(part, &[]).ok()).collect();
        let mut restarts = 0;
        thread::spawn(|| {
            thread::sleep(Duration::from_millis(900));
            if env::var("WORKBENCH_START_BROWSER").as_deref() != Ok("0") {
                let _ = guest_ops::spawn_detached("wb-browser", &[]);
                thread::sleep(Duration::from_millis(2500));
            }
            let _ = guest_ops::ensure_terminal();
        });
        loop {
            thread::sleep(Duration::from_millis(1000));
            if display.try_wait()?.is_some() {
                return Err("the guest display stopped".into());
            }
            for (part, child) in parts.iter().zip(&mut running) {
                let gone = match child {
                    Some(child) => child.try_wait()?.is_some(),
                    None => true,
                };
                if gone && restarts < 20 {
                    restarts += 1;
                    *child = spawn(part, &[]).ok();
                }
            }
        }
    }

    #[tokio::main(flavor = "multi_thread", worker_threads = 2)]
    async fn serve() -> io::Result<()> {
        let listener = UnixListener::bind(HELPER_SOCKET)?;
        // The control user has another uid, so the socket is open and the caller is checked.
        fs::set_permissions(HELPER_SOCKET, fs::Permissions::from_mode(0o666))?;
        loop {
            let (stream, _) = listener.accept().await?;
            if stream.peer_cred()?.uid() != CONTROL_UID {
                continue;
            }
            tokio::spawn(answer(stream));
        }
    }

    async fn answer(stream: UnixStream) -> io::Result<()> {
        let (read, mut write) = stream.into_split();
        let mut line = String::new();
        BufReader::new(read.take(MAX_REQUEST))
            .read_line(&mut line)
            .await?;
        let reply = match serde_json::from_str::<GuestOp>(&line) {
            Ok(op) => tokio::task::spawn_blocking(move || guest_ops::run(op))
                .await
                .unwrap_or_else(|_| Err("that step failed in the guest".to_owned())),
            Err(_) => Err("that request was not understood".to_owned()),
        };
        write.write_all(&serde_json::to_vec(&reply)?).await?;
        write.shutdown().await
    }

    /// Runs one operation from stdin. The host viewer uses it for the file list.
    fn one_op() -> Result<(), Error> {
        let mut text = String::new();
        io::stdin().take(64 * 1024).read_to_string(&mut text)?;
        let reply = guest_ops::run(serde_json::from_str(&text)?);
        println!("{}", serde_json::to_string(&reply)?);
        Ok(())
    }

    /// Moves a file the viewer left in the box to the name the person chose.
    fn place(part: &str, path: &str) -> Result<(), Error> {
        if !part.starts_with(".upload-") || part.contains('/') {
            return Err("that upload name is invalid".into());
        }
        let source = box_root().join(part);
        let target = resolve(&box_root(), path)?;
        let is_link = |path: &Path| {
            fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        };
        if target.is_dir() || is_link(&target) || is_link(&source) {
            return Err("choose another file name".into());
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(source, target)?;
        Ok(())
    }

    fn get(path: &str) -> Result<(), Error> {
        let source = resolve(&box_root(), path)?;
        let mut file = fs::File::open(source)?;
        if !file.metadata()?.is_file() {
            return Err("that path is not a file".into());
        }
        let mut out = io::stdout().lock();
        io::copy(&mut file, &mut out)?;
        out.flush()?;
        Ok(())
    }

    pub fn main() -> Result<(), Error> {
        let args: Vec<String> = env::args().skip(1).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match args.as_slice() {
            [] => start(),
            ["desktop"] => desktop(),
            ["op"] => one_op(),
            ["place", part, path] => place(part, path),
            ["get", path] => get(path),
            _ => Err("unknown command".into()),
        }
    }
}
