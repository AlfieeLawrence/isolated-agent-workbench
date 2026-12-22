use std::{
    env, fs,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

fn spawn(program: &str, args: &[&str]) -> std::io::Result<Child> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn wait_for_display() -> Result<(), String> {
    for _ in 0..50 {
        if Path::new("/tmp/.X11-unix/X99").exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err("guest Xvfb display did not become ready".to_owned())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all("/tmp/.X11-unix").ok();
    fs::create_dir_all("/home/guest/box/workspace").ok();
    fs::create_dir_all("/home/guest/.browser-profile").ok();

    let mut xvfb = spawn(
        "Xvfb",
        &[
            ":99",
            "-screen",
            "0",
            "1280x720x24",
            "-nolisten",
            "tcp",
            "-ac",
        ],
    )?;
    wait_for_display()?;

    unsafe {
        env::set_var("DISPLAY", ":99");
        env::set_var("HOME", "/home/guest");
        env::set_var("WORKBENCH_DESKTOP_MODE", "xvfb");
    }

    let mut fluxbox = spawn("fluxbox", &[])?;
    let _ = Command::new("xsetroot")
        .args(["-solid", "#1c2a3a"])
        .status();
    let mut clock = spawn("xclock", &["-update", "1", "-geometry", "160x40+1080+16"])?;
    let mut terminal = spawn(
        "xterm",
        &[
            "-geometry",
            "80x24+40+80",
            "-title",
            "guest-workspace",
            "-e",
            "sh",
            "-c",
            "cd /home/guest/box/workspace && exec sh",
        ],
    )?;

    let guest_bin = env::current_exe()?.with_file_name("guest-agent");
    let mut agent = Command::new(guest_bin)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;

    let status = agent.wait()?;
    let _ = terminal.kill();
    let _ = clock.kill();
    let _ = fluxbox.kill();
    let _ = xvfb.kill();
    if status.success() {
        Ok(())
    } else {
        Err("guest-agent exited unsuccessfully".into())
    }
}
