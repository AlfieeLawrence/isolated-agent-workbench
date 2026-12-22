# Isolated Agent Workbench

An original clean-room design for a private, guest-only desktop agent and project crafting workbench, exposed to approved AI clients through MCP.

## Setup and testing

Follow this section from top to bottom. It is enough to set up and test the current branch. Do not print secrets, and do not read other files unless a step below says to stop.

This work is not on `main` yet. A fresh clone must check out `cursor/phase1-guest-desktop-viewer-e3f2`.

Docker container mode shares the host kernel. It is a development boundary, not a VM boundary.

### Secrets

Never print, paste, commit, or log:

- `.env`
- `.workbench-viewer-url`
- the guest token
- the viewer token
- the full viewer URL, because it contains the viewer token

If a command would display one of those values, do not run that command. Open the viewer from the URL file without showing the file contents.

### Prerequisites

Both macOS and Windows need:

- Git
- Docker Desktop, running. Check with `docker compose version`.
- Rust 1.88 or later, to build the host viewer

macOS also needs the Xcode Command Line Tools.

Windows also needs the Visual Studio Build Tools **Desktop development with C++** workload and the Windows SDK. VS Code alone does not provide the MSVC linker.

### 1. Clone or update, then check out the branch

If the repository is not present yet:

```sh
git clone https://github.com/AlfieeLawrence/isolated-agent-workbench.git
cd isolated-agent-workbench
git checkout cursor/phase1-guest-desktop-viewer-e3f2
```

If a copy already exists:

```sh
cd isolated-agent-workbench
git fetch origin
git checkout cursor/phase1-guest-desktop-viewer-e3f2
git pull origin cursor/phase1-guest-desktop-viewer-e3f2
```

Confirm the branch:

```sh
git branch --show-current
```

The result must be `cursor/phase1-guest-desktop-viewer-e3f2`.

### 2. Create `.env` only when it does not exist

macOS:

```sh
if [ ! -f .env ]; then
  sh ./scripts/setup.sh
fi
```

Windows PowerShell:

```powershell
if (-not (Test-Path -LiteralPath .env)) {
  .\scripts\setup.ps1
}
```

`scripts/setup.sh` and `scripts/setup.ps1` refuse to run if `.env` already exists. They create an ignored `.env` file with a random guest token and do not print the token. They also create `guest-box/workspace`. If `.env` already exists, leave it alone.

### 3. Build the guest session image

```sh
docker compose build workbench-session
```

Compose reads `.env` from this folder for the required guest token. The image build needs network access. That does not give the running guest network access.

### 4. Start the viewer

Leave this command running in its own terminal.

macOS:

```sh
sh ./scripts/start-viewer.sh
```

Windows PowerShell:

```powershell
.\scripts\start-viewer.ps1
```

Those scripts check that `.env` exists, create `guest-box/workspace` if needed, build `workbench-viewer`, and start it. The viewer starts the guest container `isolated-workbench-guest`, binds only to `127.0.0.1`, writes the localhost URL to the ignored file `.workbench-viewer-url`, and prints that the token was not printed.

The URL format is `http://127.0.0.1:43173/?token=<per-run-secret>`. Do not print the file to discover the URL.

Guest network access stays off unless `WORKBENCH_GUEST_ALLOW_NETWORK=1` is set before the viewer starts. Leave it unset for the default test.

### 5. Open the viewer without printing the token

macOS:

```sh
python3 -c 'import pathlib, webbrowser; webbrowser.open(pathlib.Path(".workbench-viewer-url").read_text().strip())'
```

Windows PowerShell:

```powershell
Start-Process ((Get-Content -LiteralPath .workbench-viewer-url -Raw).Trim())
```

The page shows:

- the guest desktop, refreshed regularly
- recent MCP tool calls
- session and project status
- capability state, including that write actions are disabled
- the host guest-box path and the guest path `/home/guest/box`

The page lets the human user click, type, and scroll on the guest desktop image. That input goes only to the guest. **Stop guest session** ends the guest independently of the AI client.

### 6. Guest box

Put test files in the host folder `guest-box/` or `guest-box/workspace/`. The guest sees the same files at `/home/guest/box` and `/home/guest/box/workspace`. Copy results back out of `guest-box/` on the host.

The guest can read, write, create, and delete inside that box. It cannot reach the host home folder, browser profiles, keychains, credentials, or live project files.

### 7. Connect an MCP client

Start the viewer first, so `isolated-workbench-guest` is running. Then add this same stdio command to the client:

```text
docker exec -i isolated-workbench-guest /usr/local/bin/workbench-mcp
```

The workbench behaviour and isolation guarantees are the same for every local stdio MCP client.

Auggie MCP settings:

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "command": "docker",
      "args": [
        "exec",
        "-i",
        "isolated-workbench-guest",
        "/usr/local/bin/workbench-mcp"
      ]
    }
  }
}
```

Cursor MCP settings, or `~/.cursor/mcp.json` (`%USERPROFILE%\.cursor\mcp.json` on Windows):

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "type": "stdio",
      "command": "docker",
      "args": [
        "exec",
        "-i",
        "isolated-workbench-guest",
        "/usr/local/bin/workbench-mcp"
      ]
    }
  }
}
```

GitHub Copilot in VS Code, in `.vscode/mcp.json` or the VS Code MCP user configuration:

```json
{
  "servers": {
    "isolated-agent-workbench": {
      "type": "stdio",
      "command": "docker",
      "args": [
        "exec",
        "-i",
        "isolated-workbench-guest",
        "/usr/local/bin/workbench-mcp"
      ]
    }
  }
}
```

ChatGPT web cannot use a local stdio MCP server. Do not open a public port or an unapproved tunnel as a workaround.

Reload the client after adding the server. Managed client settings can block user-added MCP servers.

### 8. Verification checklist

Check each item. Do not print secrets while checking.

1. The viewer opens from `.workbench-viewer-url` and shows a guest desktop frame.
2. Click the desktop image, then type and scroll. The guest desktop should respond. The host desktop must not receive that input.
3. Create a file in `guest-box/workspace/` on the host. In the guest terminal, or with `docker exec isolated-workbench-guest cat /home/guest/box/workspace/<filename>`, confirm the guest can read it. Create or edit a file in the guest box and confirm it appears back in `guest-box/` on the host.
4. Ask the MCP client to call `workbench_status`, `workbench_capabilities`, `desktop_status`, `desktop_observe`, `project_create`, and `project_status`. Those read-only calls should appear in the viewer activity list. `workbench_status` should report `host_access` as `none`. `desktop_observe` should not return a host screenshot.
5. Ask the client to call a desktop action such as `desktop_execute`, or to pass a host path to `project_create`. Those requests must be refused. The six tools above are the only enabled MCP tools.
6. Confirm guest network is off by default:

```sh
docker inspect isolated-workbench-guest --format '{{.HostConfig.NetworkMode}}'
```

The result must be `none`. Also confirm the only bind mount destination is `/home/guest/box`:

```sh
docker inspect isolated-workbench-guest --format '{{range .Mounts}}{{.Destination}} {{end}}'
```

7. Press **Stop guest session** on the viewer. The guest container must stop. `docker inspect isolated-workbench-guest` should then show that the container is not running.

### 9. Stop and clean up

1. Press **Stop guest session** on the viewer, or run `docker stop isolated-workbench-guest`.
2. Stop the viewer process with Ctrl+C in the terminal that started it.
3. Remove the stopped guest container if it is still present:

```sh
docker rm -f isolated-workbench-guest
```

4. Leave `.env` in place unless the user asks to replace the guest token. Do not delete `.env` as part of ordinary cleanup.
5. `.workbench-viewer-url` is rewritten the next time the viewer starts. Do not commit it.

Files left in `guest-box/` stay on the host until the user removes them.

## Product shape

## Product shape

The design combines two related capabilities behind one small control plane:

1. **Guest desktop agent:** observe and operate applications inside an isolated guest desktop. It can install and test software inside that guest, but has no host screen, host keyboard, or host filesystem by default.
2. **Project workbench:** inspect an allowed web/app/game target, build a new project in a disposable workspace, compare the result, and keep evidence and decisions with the project.
3. **Host file broker:** stage a user-selected file or folder into a task with read-only or read/write scope. Return outputs through an explicit export review. Do not give the guest a general host path or a persistent home-folder mount.

The desktop agent and project workbench share the guest runtime and MCP policy boundary. Their tasks, workspaces, data, and permissions stay separate. Start with browser and file-backed projects; native app and game analysis are later modules because they need more tools and stronger containment.

```mermaid
flowchart LR
  A[Any local stdio MCP client] -->|stdio MCP| C[MCP control plane]
  C --> P[Policy and consent gate]
  P --> D[Disposable guest desktop]
  P --> W[Per-project isolated workspace]
  F[Host file broker + user file picker] -->|task-scoped capability| P
  P -->|approved staged copy/export| W
  D --> S[Screen + input adapters]
  W --> B[Study → Build → Check pipeline]
  D -->|approved prompts, frames, audio only| M[Selected model provider]
  B -->|approved project context only| M
  H[Host emergency stop] --> P
  H -. never grants host screen or filesystem access .-> D
```

## Zero-trust decisions

- The guest has broad control over its own virtual machine/container, display, packages, and disposable files. It never mounts the host desktop socket, host keychain, SSH agent, Docker socket, browser profile, or home directory.
- Host file access is task-scoped: the user selects exact files/folders and chooses read or read/write. Default to a staged copy; write-back uses a reviewed export or exact-path grant with a diff/manifest.
- Default tools observe and plan. A separate policy gate validates action schemas, resource scope, and user approval before input reaches the guest.
- Approval for a high-impact action is out of band from the model and MCP caller. An MCP tool cannot approve its own pending request.
- The guest and project workspaces use disposable snapshots. Persist only project outputs and evidence the user explicitly keeps.
- Network egress is denied by default and enabled through an explicit allowlist. A local container does not prevent data from leaving through a cloud model provider.
- Screen/audio frames are ephemeral by default. The user chooses which frames, audio, prompts, and artifacts can be sent to each provider.
- Host use remains independent: the guest runs in a VM/display window or separate browser surface and does not take over the host mouse or keyboard.

## Docker or VM

The Docker development prototype now runs a guest desktop as the unprivileged user `guest`. The guest session uses `network_mode: none` by default, publishes no ports, and mounts only the dedicated `guest-box/` folder. A host viewer on `127.0.0.1` shows the guest desktop and MCP activity. The human user can click, type, and scroll in that viewer. MCP action tools stay disabled. Containers share a kernel; this is a development boundary, not a VM boundary.

For a strict zero-trust boundary, use a dedicated VM with snapshots, no shared folders by default, host-only connectivity for MCP, and an egress firewall. If a host companion is not allowed, grant files through a user-selected upload/download flow in the guest viewer rather than direct filesystem access. If the software must run on a machine where installing Docker Desktop or a VM manager is prohibited, host the VM on an approved separate Windows/Linux machine. The guest controls only apps opened in that VM.

## Provider privacy

No design can promise “no leakage” while sending images, audio, prompts, code, or files to a hosted model. The implementation must disclose each destination and data type, provide local-model mode, minimize and redact content, and let an administrator or user deny egress. Secrets must not be embedded in MCP arguments, prompts, logs, screenshots, source, or project records.

## Clean-room and licensing boundary

This is an original design based on public feature descriptions. It contains no upstream code, logos, screenshots, product names as branding, or UI assets. If implementation later reuses any source code, assets, or substantial text from an upstream project, review that project's current license and preserve required notices. Copyright notices and third-party legal notices are not watermarks.

## Prototype status

The current Rust implementation provides a read-only MCP stdio control plane (`workbench_status`, `workbench_capabilities`, `desktop_status`, `desktop_observe`, `project_create`, `project_status`), a guest desktop, a localhost viewer, human viewer input, and the guest box. `desktop_observe` reports guest-display metadata and never captures the host screen. Pixel frames stay on the viewer. `project_create` still stores in-memory MCP records and rejects host paths. The guest can edit files in `/home/guest/box`. No MCP write/action tools are exposed. Real VM hypervisor adapters are not yet implemented.

The workbench is client-agnostic. Auggie, Cursor, GitHub Copilot in VS Code, and any other local stdio MCP client use the same guest session. ChatGPT web cannot use a local stdio server. Docker container mode shares the host kernel. See [Guest box](docs/guest-box.md), [macOS testing](MACOS-TESTING.md), and [Windows testing](WINDOWS-TESTING.md).

- [Feature comparison](docs/feature-comparison.md)
- [Security architecture](docs/security-architecture.md)
- [MCP contract proposal](docs/mcp-contract.md)
- [Phased build plan](docs/roadmap.md)
- [Verification plan](docs/test-plan.md)
- [Prototype setup](docs/prototype-setup.md)
- [Cursor continuation prompt](CURSOR_PROMPT.md)
- [Guest box](docs/guest-box.md)
- [macOS testing](MACOS-TESTING.md)
- [Windows testing](WINDOWS-TESTING.md)
