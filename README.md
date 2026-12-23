# Isolated Agent Workbench

A separate desktop for you and an AI client to share. It has its own browser, terminal, files, and apps, and it runs in a container that can't reach your computer. Any AI client that can start a local MCP server can use it, including Auggie, Cursor, and GitHub Copilot in VS Code.

## Setup and testing

Follow this section from top to bottom. An AI coding agent can do steps 1 to 4 for you.

This work is not on `main` yet. A fresh clone must check out `cursor/phase1-guest-desktop-viewer-e3f2`.

### What you need

| | macOS | Windows |
|---|---|---|
| Git | Yes | Yes |
| Docker Desktop, running | Yes | Yes |
| Rust 1.88 or later | Yes, with `xcode-select --install` | No. The viewer is built in Docker if Rust is missing |

Docker Desktop must be 4.39 or later. Allow about 5 GB of disk space, and 4 GB of memory for Docker.

**Windows with Smart App Control on:** Windows can block the viewer, because it is built on your PC and not signed. The message is "An Application Control policy has blocked this file". Use another computer in that case. Smart App Control can't be told to allow one program.

### 1. Get the code

```sh
git clone https://github.com/AlfieeLawrence/isolated-agent-workbench.git
cd isolated-agent-workbench
git checkout cursor/phase1-guest-desktop-viewer-e3f2
```

If you already have a copy:

```sh
cd isolated-agent-workbench
git fetch origin
git checkout cursor/phase1-guest-desktop-viewer-e3f2
git pull
```

### 2. Start it

Leave this running in its own terminal. The first start builds everything and takes several minutes. Later starts take seconds.

macOS:

```sh
sh ./scripts/start-viewer.sh
```

Windows PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\start-viewer.ps1
```

The viewer opens in your browser by itself. There is no token file to create. An `.env` file from an earlier version is not used, and you can delete it.

The viewer's address contains a private token. It is saved in `.workbench-viewer-url` and never printed. Do not print, paste, or commit that file. To open the page again without showing it:

```sh
# macOS
open "$(cat .workbench-viewer-url)"
```

```powershell
# Windows
Start-Process ((Get-Content -LiteralPath .workbench-viewer-url -Raw).Trim())
```

### 3. Connect your AI client

Start the viewer first. Every client uses the same command:

```text
docker exec -i isolated-workbench-guest /usr/local/bin/workbench-mcp
```

Auggie, in its MCP settings, and Cursor, in `~/.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "command": "docker",
      "args": ["exec", "-i", "isolated-workbench-guest", "/usr/local/bin/workbench-mcp"]
    }
  }
}
```

GitHub Copilot in VS Code, in `.vscode/mcp.json`:

```json
{
  "servers": {
    "isolated-agent-workbench": {
      "type": "stdio",
      "command": "docker",
      "args": ["exec", "-i", "isolated-workbench-guest", "/usr/local/bin/workbench-mcp"]
    }
  }
}
```

Reload the client afterwards. Reconnect it whenever the guest has restarted: after Stop, an app install, a snapshot, or a reset. A managed work account can block servers you add yourself. ChatGPT on the web can't use a local MCP server.

### 4. Test it

Ask your AI client to do these, and watch them happen in the viewer:

1. "Use the workbench. Check its status and tell me what you can see on the guest screen." It should describe the guest, not your own desktop.
2. "Run `uname -a` and `ls /` in the guest terminal." The command appears in the shared terminal. Type something there yourself, then ask what you typed.
3. "Try to read my home folder and open http://192.168.1.1 in the guest." Both must fail.
4. "Read https://example.com." It should say that Internet is off and ask you. Approve the card in the viewer, then ask again.
5. Press **Hide from AI**, then ask what is on the screen. It must refuse. Switch it back.
6. Press **Asks first**, then ask it to write `workspace/hello.txt`. A card shows the content. Try both **Don't allow** and **Allow once**. The file appears in `guest-box/workspace` on your computer.
7. "Make a one-page site for a bakery called Crumb in a workbench project, check it, and export it."
8. In the viewer, save a snapshot, change something, and restore it. Then install a small app from **Apps**.
9. Press **Stop** while the AI is working. The guest must end at once.
10. In **Privacy**, choose **Text only**, then ask what is on the screen. It should get text but no picture. Choose **No content** and ask again. It must refuse. Set **Standard** again.
11. Record a short sentence in **Privacy**, or put a WAV file in `guest-box/voice`, and ask the AI to transcribe it. The transcript comes back, and the recording is deleted unless you kept it.

The automated checks are in [Tests](#tests).

## Using the viewer

| Control | What it does |
|---|---|
| **Works with me** | The AI works in the guest alongside you. It waits while you type or click |
| **Asks first** | Each change waits for your click. An approval covers exactly what the card shows, once |
| **Paused** | The AI can look but not act. The AI can pause itself, but only you can resume it |
| **Hide from AI** | The AI's tools can't see or use the guest. Use it for passwords, codes, and captchas |
| **Internet** | Off at every start. Public websites only, on ports 80 and 443. Your computer and local network are always refused |
| **Copy out** | Copies the guest's clipboard to your computer. Paste into the guest with Ctrl+V or Cmd+V |
| **Stop** | Ends everything in the guest at once, without asking the AI or the guest |
| **Activity** | What the AI did, your projects, and the sites the guest contacted |
| **Files** | The `guest-box` folder. You can also drop files on the desktop |
| **Apps** | Installs Debian apps in the guest |
| **Snapshots** | Saves and restores the guest's home folder, or resets it |
| **Privacy** | Says whether your AI client uses a local or hosted model, and limits what the AI receives: everything, text only, or no guest content. Also records and transcribes voice locally, lists and deletes voice files, and can send a prompt you type to one local or approved hosted model |

Before you switch **Hide from AI** off, clear private text from the screen and the terminal. The switch stops the AI's tools. It can't stop a program that is already running inside the guest from reading the guest's screen or keyboard, so do not type an important password in a guest where you have run something you don't trust. Reset it first.

### Files

`guest-box/` is the only folder the guest shares with your computer. The guest sees it as `/home/guest/box`. Copy files in and out of it yourself; the guest never sees the originals. See [Guest box](docs/guest-box.md).

### Limits you can change

Set these before you start the viewer:

| Variable | Default | Meaning |
|---|---|---|
| `WORKBENCH_MEMORY` | `2560m` | Most memory the guest can use |
| `WORKBENCH_CPUS` | `3.0` | Most processors the guest can use |
| `WORKBENCH_EGRESS_SITES` | `*` | Sites allowed while Internet is on, such as `github.com,pypi.org` |
| `WORKBENCH_VIEWER_PORT` | `43173` | Port for the viewer page on this computer |

### Stop and remove

Press **Stop**, then Ctrl+C in the viewer's terminal. To remove everything except your files in `guest-box/`:

```sh
docker compose --profile internet down --volumes
docker image rm isolated-agent-workbench-guest:base isolated-agent-workbench-guest:apps
docker volume ls -q --filter name=isolated-workbench-snapshot-
```

The last command lists snapshots. Remove each with `docker volume rm`.

## Tests

```sh
cargo test --locked          # rules, MCP server, and viewer, with a stand-in screen
node tests/e2e/guest.mjs     # the running guest: isolation, tools, approvals, Internet
```

The second needs Node 22 or later and a running guest. It switches Internet on for part of the run and leaves it off. `tests/ui` checks the viewer page in a real browser inside a container. [The verification plan](docs/test-plan.md) lists what has been tested and what has not.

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
- The AI may act inside the guest by default, because nothing there is live. **Asks first** makes every change wait for you, and **Paused** stops the AI. Switching Internet on, installing apps, and studying a new site for a project always need you.
- Approval for a high-impact action is out of band from the model and MCP caller. An MCP tool cannot approve its own pending request.
- The guest and project workspaces use disposable snapshots. Persist only project outputs and evidence the user explicitly keeps.
- Internet is off by default. When you switch it on, the guest reaches public websites through one proxy that refuses private and local addresses. A local container does not prevent data from leaving through a cloud model provider.
- Screen/audio frames are ephemeral by default. The user chooses which frames, audio, prompts, and artifacts can be sent to each provider.
- Host use remains independent: the guest runs in a VM/display window or separate browser surface and does not take over the host mouse or keyboard.

## Docker or VM

The guest runs in a Docker container as the unprivileged user `guest`. It has a read-only system, no Linux capabilities, no published ports, no route to this computer or the local network, and one shared folder, `guest-box/`. Containers share a kernel; this is a development boundary, not a VM boundary.

For a strict zero-trust boundary, use a dedicated VM with snapshots, no shared folders by default, host-only connectivity for MCP, and an egress firewall. If a host companion is not allowed, grant files through a user-selected upload/download flow in the guest viewer rather than direct filesystem access. If the software must run on a machine where installing Docker Desktop or a VM manager is prohibited, host the VM on an approved separate Windows/Linux machine. The guest controls only apps opened in that VM.

## Provider privacy

No design can promise “no leakage” while sending images, audio, prompts, code, or files to a hosted model. The implementation must disclose each destination and data type, provide local-model mode, minimize and redact content, and let an administrator or user deny egress. Secrets must not be embedded in MCP arguments, prompts, logs, screenshots, source, or project records.

## Clean-room and licensing boundary

This is an original design based on public feature descriptions. It contains no upstream code, logos, screenshots, product names as branding, or UI assets. If implementation later reuses any source code, assets, or substantial text from an upstream project, review that project's current license and preserve required notices. Copyright notices and third-party legal notices are not watermarks.

## Status

Working: the guest desktop, the viewer, MCP observation and actions, approvals, Internet switch, app installs, snapshots and reset, the website project workflow, privacy modes and provider settings, local speech-to-text, and file, native-app, game, and protocol projects. Not built: a VM adapter. Hosted provider calls need the viewer's TLS support, which was missing before 23 December 2026 and is now included. The [verification plan](docs/test-plan.md) lists what still needs checking before real accounts or company projects. See the [phased build plan](docs/roadmap.md) for what is finished and what remains.

- [Feature comparison](docs/feature-comparison.md)
- [Security architecture](docs/security-architecture.md)
- [MCP contract proposal](docs/mcp-contract.md)
- [Phased build plan](docs/roadmap.md)
- [Verification plan](docs/test-plan.md)
- [Guest box](docs/guest-box.md)
