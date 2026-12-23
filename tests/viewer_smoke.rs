use std::{
    process::{Child, Command, Stdio},
    time::Duration,
};

use tokio::net::TcpStream;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

async fn wait_for_port(port: u16, child: &mut Child) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        if child.try_wait().unwrap().is_some() {
            panic!("process stopped before becoming ready");
        }
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "service did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn viewer_requires_token_and_serves_frames_activity_and_human_input() {
    // Both services pick their own free port, so test runs never compete for one.
    let port_file =
        std::env::temp_dir().join(format!("iaw-viewer-guest-port-{}", std::process::id()));
    let _ = std::fs::remove_file(&port_file);
    let guest = Command::new(env!("CARGO_BIN_EXE_guest-agent"))
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_GUEST_BIND", "127.0.0.1")
        .env("WORKBENCH_GUEST_PORT", "0")
        .env("WORKBENCH_GUEST_PORT_FILE", &port_file)
        .env("WORKBENCH_DESKTOP_MODE", "synthetic")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start guest");
    let mut guest = ChildGuard(Some(guest));
    let guest_port = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(port) = std::fs::read_to_string(&port_file)
                .ok()
                .and_then(|text| text.trim().parse::<u16>().ok())
                .filter(|port| *port > 0)
            {
                let _ = std::fs::remove_file(&port_file);
                break port;
            }
            assert!(
                guest.0.as_mut().unwrap().try_wait().unwrap().is_none(),
                "guest stopped before becoming ready"
            );
            assert!(
                tokio::time::Instant::now() < deadline,
                "guest did not report its port"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    wait_for_port(guest_port, guest.0.as_mut().unwrap()).await;

    let url_dir =
        std::env::temp_dir().join(format!("workbench-viewer-test-{}", std::process::id()));
    std::fs::create_dir_all(&url_dir).unwrap();
    std::fs::write(
        url_dir.join(".env"),
        format!("WORKBENCH_GUEST_TOKEN={TOKEN}\n"),
    )
    .unwrap();

    let viewer = Command::new(env!("CARGO_BIN_EXE_workbench-viewer"))
        .current_dir(&url_dir)
        .env("WORKBENCH_GUEST_TOKEN", TOKEN)
        .env("WORKBENCH_VIEWER_PORT", "0")
        .env(
            "WORKBENCH_VIEWER_GUEST_URL",
            format!("http://127.0.0.1:{guest_port}"),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start viewer");
    let mut viewer = ChildGuard(Some(viewer));
    let viewer_port = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(port) = std::fs::read_to_string(url_dir.join(".workbench-viewer-url"))
                .ok()
                .and_then(|text| {
                    text.trim()
                        .strip_prefix("http://127.0.0.1:")?
                        .split('/')
                        .next()?
                        .parse::<u16>()
                        .ok()
                })
            {
                break port;
            }
            assert!(
                viewer.0.as_mut().unwrap().try_wait().unwrap().is_none(),
                "viewer stopped before becoming ready"
            );
            assert!(
                tokio::time::Instant::now() < deadline,
                "viewer did not write its address"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    wait_for_port(viewer_port, viewer.0.as_mut().unwrap()).await;

    let url_file = std::fs::read_to_string(url_dir.join(".workbench-viewer-url")).unwrap();
    let token = url_file.split("token=").nth(1).unwrap().trim().to_owned();
    assert_eq!(token.len(), 64);

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let missing = client
        .get(format!("http://127.0.0.1:{viewer_port}/"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), reqwest::StatusCode::UNAUTHORIZED);

    let rebound = client
        .get(format!("http://127.0.0.1:{viewer_port}/?token={token}"))
        .header("Host", "evil.test")
        .send()
        .await
        .unwrap();
    assert_eq!(rebound.status(), reqwest::StatusCode::FORBIDDEN);

    let opened = client
        .get(format!("http://127.0.0.1:{viewer_port}/?token={token}"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = opened
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let page = client
        .get(format!("http://127.0.0.1:{viewer_port}/"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(reqwest::header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let html = page.text().await.unwrap();
    assert!(html.contains("Hide from AI"));
    assert!(!html.contains(&token));

    let frame = client
        .get(format!("http://127.0.0.1:{viewer_port}/frame.png"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(reqwest::header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(frame.status(), reqwest::StatusCode::OK);
    let png = frame.bytes().await.unwrap();
    assert!(png.starts_with(b"\x89PNG"));

    let activity = client
        .get(format!("http://127.0.0.1:{viewer_port}/activity.json"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(reqwest::header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(activity.status(), reqwest::StatusCode::OK);
    let activity_json: serde_json::Value = activity.json().await.unwrap();
    assert_eq!(activity_json["host_access"], "none");
    assert_eq!(activity_json["session"]["mode"], "together");
    assert_eq!(activity_json["session"]["internet"], false);

    let denied_input = client
        .post(format!("http://127.0.0.1:{viewer_port}/input"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(reqwest::header::COOKIE, &cookie)
        .json(&serde_json::json!({"kind":"click","x":12,"y":20,"button":1}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied_input.status(), reqwest::StatusCode::FORBIDDEN);

    let input = client
        .post(format!("http://127.0.0.1:{viewer_port}/input"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(
            reqwest::header::ORIGIN,
            format!("http://127.0.0.1:{viewer_port}"),
        )
        .header(reqwest::header::COOKIE, &cookie)
        .json(&serde_json::json!({"kind":"click","x":12,"y":20,"button":1}))
        .send()
        .await
        .unwrap();
    assert_eq!(input.status(), reqwest::StatusCode::OK);

    let typed = client
        .post(format!("http://127.0.0.1:{viewer_port}/input"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(
            reqwest::header::ORIGIN,
            format!("http://127.0.0.1:{viewer_port}"),
        )
        .header(reqwest::header::COOKIE, &cookie)
        .json(&serde_json::json!({"kind":"type_text","text":"ok"}))
        .send()
        .await
        .unwrap();
    assert_eq!(typed.status(), reqwest::StatusCode::OK);

    let stop = client
        .post(format!("http://127.0.0.1:{viewer_port}/stop"))
        .header("Host", format!("127.0.0.1:{viewer_port}"))
        .header(
            reqwest::header::ORIGIN,
            format!("http://127.0.0.1:{viewer_port}"),
        )
        .header(reqwest::header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), reqwest::StatusCode::OK);

    let _ = std::fs::remove_dir_all(url_dir);
}
