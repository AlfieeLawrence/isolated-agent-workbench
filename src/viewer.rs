use subtle::ConstantTimeEq;

pub const VIEWER_COOKIE: &str = "workbench_viewer";
pub const DEFAULT_VIEWER_PORT: u16 = 43173;
pub const SESSION_CONTAINER_NAME: &str = "isolated-workbench-guest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerRequestAuth {
    pub host_ok: bool,
    pub origin_ok: bool,
    pub token_ok: bool,
}

pub fn expected_hosts(port: u16) -> [String; 2] {
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    expected_hosts(port)
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

pub fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
}

pub fn origin_required_and_allowed(origin: Option<&str>, port: u16) -> bool {
    origin.is_some() && origin_allowed(origin, port)
}

pub fn tokens_match(provided: &str, expected: &str) -> bool {
    if provided.len() != expected.len() {
        return false;
    }
    bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

pub fn token_from_query(query: Option<&str>) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("token=")
            && !value.is_empty()
            && value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn token_from_cookie(cookie_header: Option<&str>) -> Option<String> {
    let header = cookie_header?;
    for part in header.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(&format!("{VIEWER_COOKIE}="))
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn authorize_viewer_request(
    host: Option<&str>,
    origin: Option<&str>,
    query: Option<&str>,
    cookie: Option<&str>,
    expected_token: &str,
    port: u16,
    require_origin: bool,
) -> ViewerRequestAuth {
    let provided = token_from_query(query).or_else(|| token_from_cookie(cookie));
    ViewerRequestAuth {
        host_ok: host_allowed(host, port),
        origin_ok: if require_origin {
            origin_required_and_allowed(origin, port)
        } else {
            origin_allowed(origin, port)
        },
        token_ok: provided
            .as_deref()
            .is_some_and(|token| tokens_match(token, expected_token)),
    }
}

pub fn viewer_html() -> &'static str {
    r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Isolated guest viewer</title>
  <link rel="stylesheet" href="/viewer.css">
</head>
<body>
  <header>
    <h1>Isolated guest viewer</h1>
    <p class="banner">Human input only. Click, type, and scroll on the guest desktop below. The AI cannot drive this desktop. Input never goes to the host display, keyboard, or files. Docker is a development boundary, not a VM boundary.</p>
  </header>
  <main>
    <section>
      <h2>Guest desktop</h2>
      <img id="frame" alt="Guest desktop frame" width="1280" height="720" tabindex="0">
      <p id="frame-status">Click the desktop, then type or scroll. Waiting for the first guest frame.</p>
      <p>Guest files live in the host folder <code>guest-box/</code>, which the guest sees as <code>/home/guest/box</code>.</p>
    </section>
    <section>
      <h2>MCP activity</h2>
      <dl>
        <div><dt>Session</dt><dd id="session">none</dd></div>
        <div><dt>Last tool</dt><dd id="last-tool">none</dd></div>
        <div><dt>Capability phase</dt><dd id="phase">unknown</dd></div>
        <div><dt>Write actions</dt><dd id="writes">disabled</dd></div>
      </dl>
      <h3>Recent tool calls</h3>
      <ol id="tools"></ol>
      <h3>Projects</h3>
      <ul id="projects"></ul>
    </section>
    <section>
      <h2>Independent stop</h2>
      <p>Stop ends the guest session from the host. It is independent of the AI client.</p>
      <button id="stop" type="button">Stop guest session</button>
      <p id="stop-status"></p>
    </section>
  </main>
  <script src="/viewer.js"></script>
</body>
</html>
"#
}

pub fn viewer_css() -> &'static str {
    r#"
:root { color-scheme: light dark; font-family: sans-serif; }
body { margin: 0 auto; max-width: 1100px; padding: 1.5rem; line-height: 1.4; }
.banner { padding: 0.75rem 1rem; background: #243140; color: #f4f7fa; }
img { max-width: 100%; height: auto; background: #111; border: 1px solid #445; outline: none; cursor: crosshair; }
img:focus { border-color: #7aa2d6; }
dl { display: grid; grid-template-columns: 10rem 1fr; gap: 0.35rem 1rem; }
dt { font-weight: 600; }
button { padding: 0.5rem 0.9rem; }
"#
}

pub fn viewer_js() -> &'static str {
    r#"
async function refresh() {
  const frame = document.getElementById('frame');
  const status = document.getElementById('frame-status');
  frame.src = '/frame.png?ts=' + Date.now();
  try {
    const response = await fetch('/activity.json', { credentials: 'same-origin', cache: 'no-store' });
    if (!response.ok) {
      status.textContent = 'Guest activity is unavailable.';
      return;
    }
    const data = await response.json();
    status.textContent = data.frame
      ? ('Frame ' + data.frame.width + 'x' + data.frame.height + ' from ' + data.desktop_provider)
      : 'No guest frame is available.';
    document.getElementById('session').textContent = data.activity.session_id || 'none';
    document.getElementById('last-tool').textContent = data.activity.last_tool || 'none';
    document.getElementById('phase').textContent = data.activity.capabilities.phase;
    document.getElementById('writes').textContent = data.activity.capabilities.disabled_write_actions ? 'disabled' : 'enabled';
    const tools = document.getElementById('tools');
    tools.replaceChildren();
    for (const event of data.activity.recent_tools.slice().reverse()) {
      const item = document.createElement('li');
      item.textContent = event.tool + ' · ' + event.result_classification;
      tools.appendChild(item);
    }
    const projects = document.getElementById('projects');
    projects.replaceChildren();
    if (!data.activity.projects.length) {
      const item = document.createElement('li');
      item.textContent = 'No in-memory projects yet.';
      projects.appendChild(item);
    }
    for (const project of data.activity.projects) {
      const item = document.createElement('li');
      item.textContent = project.project_name + ' · ' + project.stage + ' · ' + project.workspace_id;
      projects.appendChild(item);
    }
  } catch (err) {
    status.textContent = 'Viewer refresh failed.';
  }
}

document.getElementById('stop').addEventListener('click', async () => {
  const stopStatus = document.getElementById('stop-status');
  stopStatus.textContent = 'Stopping guest session...';
  const response = await fetch('/stop', { method: 'POST', credentials: 'same-origin' });
  stopStatus.textContent = response.ok ? 'Guest session stopped.' : 'Stop failed.';
});

const frame = document.getElementById('frame');

function guestPoint(event) {
  const rect = frame.getBoundingClientRect();
  const x = Math.floor((event.clientX - rect.left) * (1280 / rect.width));
  const y = Math.floor((event.clientY - rect.top) * (720 / rect.height));
  return {
    x: Math.max(0, Math.min(1279, x)),
    y: Math.max(0, Math.min(719, y))
  };
}

async function sendInput(payload) {
  await fetch('/input', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload)
  });
}

frame.addEventListener('click', async (event) => {
  frame.focus();
  const point = guestPoint(event);
  const button = event.button === 2 ? 3 : event.button === 1 ? 2 : 1;
  await sendInput({ kind: 'click', x: point.x, y: point.y, button });
});

frame.addEventListener('contextmenu', (event) => event.preventDefault());

frame.addEventListener('wheel', async (event) => {
  event.preventDefault();
  const point = guestPoint(event);
  const delta = event.deltaY > 0 ? 3 : -3;
  await sendInput({ kind: 'scroll', x: point.x, y: point.y, delta_y: delta });
}, { passive: false });

frame.addEventListener('keydown', async (event) => {
  const named = ['Enter', 'Tab', 'Escape', 'Backspace', 'Delete', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'];
  if (named.includes(event.key)) {
    event.preventDefault();
    await sendInput({ kind: 'key', key: event.key });
    return;
  }
  if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
    event.preventDefault();
    await sendInput({ kind: 'type_text', text: event.key });
  }
});

refresh();
setInterval(refresh, 750);
"#
}

#[cfg(test)]
mod tests {
    use super::{
        authorize_viewer_request, host_allowed, origin_allowed, origin_required_and_allowed,
        token_from_query,
    };

    const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn rejects_unexpected_host_origin_and_missing_token() {
        assert!(host_allowed(Some("127.0.0.1:43173"), 43173));
        assert!(host_allowed(Some("localhost:43173"), 43173));
        assert!(!host_allowed(Some("example.test:43173"), 43173));
        assert!(!host_allowed(None, 43173));
        assert!(origin_allowed(None, 43173));
        assert!(!origin_allowed(Some("http://evil.test"), 43173));
        assert!(!origin_required_and_allowed(None, 43173));

        let missing = authorize_viewer_request(
            Some("127.0.0.1:43173"),
            None,
            None,
            None,
            TOKEN,
            43173,
            false,
        );
        assert!(missing.host_ok);
        assert!(!missing.token_ok);

        let rebound = authorize_viewer_request(
            Some("evil.test:43173"),
            Some("http://127.0.0.1:43173"),
            Some(&format!("token={TOKEN}")),
            None,
            TOKEN,
            43173,
            false,
        );
        assert!(!rebound.host_ok);
        assert!(rebound.token_ok);
    }

    #[test]
    fn accepts_query_token_only_when_hex() {
        assert_eq!(
            token_from_query(Some(&format!("token={TOKEN}"))).as_deref(),
            Some(TOKEN)
        );
        assert!(token_from_query(Some("token=not-hex")).is_none());
    }
}
