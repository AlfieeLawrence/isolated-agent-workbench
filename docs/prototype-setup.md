# Guest desktop and viewer setup

This prototype exposes six read-only MCP tools: `workbench_status`, `workbench_capabilities`, `desktop_status`, `desktop_observe`, `project_create`, and `project_status`. The AI client can observe status. It cannot drive the guest desktop. You can click, type, and scroll in the localhost viewer. Guest files live in `guest-box/`.

The workbench is not tied to one AI client. Any client that can launch a local stdio MCP server uses the same guest, viewer, and guest box.

## Prerequisites

- Rust 1.88 or later, installed through the official Rust toolchain
- Docker Desktop or Docker Engine with Compose v2
- An MCP client that can start a local stdio server, such as Auggie, Cursor, or GitHub Copilot in VS Code

Windows builds also need the Visual Studio Build Tools **Desktop development with C++** workload and the Windows SDK. macOS builds need the Xcode Command Line Tools.

The image build downloads locked crates from crates.io unless the Cargo cache is already populated, and Debian packages for the guest desktop. Runtime guest network isolation does not restrict build-time downloads. Base images are pinned by digest.

## Start on Windows

```powershell
.\scripts\setup.ps1
docker compose build workbench-session
cargo test --locked
.\scripts\start-viewer.ps1
```

Open the URL stored in `.workbench-viewer-url`. The token is not printed.

## Start on macOS

```sh
sh ./scripts/setup.sh
docker compose build workbench-session
cargo test --locked
sh ./scripts/start-viewer.sh
```

Open the URL stored in `.workbench-viewer-url`. The token is not printed.

URL format: `http://127.0.0.1:43173/?token=<per-run-secret>`

## How the viewer reaches the guest

The guest session container keeps `network_mode: none`, no published ports, and no Docker socket. The only host folder mounted into the guest is `guest-box/`, which the guest sees as `/home/guest/box`.

The host viewer binds to `127.0.0.1` and pulls frames and activity by running a fixed `docker exec` of `guest-agent dump-observe` inside that container. Human input is sent the same way with `guest-agent forward-input`. The guest never gets a network path to the host viewer, and the viewer never talks to the host display.

This keeps the guest isolated from the host network. The trade-off is pull-based refresh instead of a published guest port or a shared display socket.

## Guest box

Put test files in `guest-box/`. Retrieve results from the same folder. See [Guest box](guest-box.md).

Guest network access is off by default. Enable it only if you want the guest to download, by setting `WORKBENCH_GUEST_ALLOW_NETWORK=1` before starting the viewer.

## Shared MCP command

Start the viewer first. Then point every local stdio client at the running guest session:

```json
{
  "command": "docker",
  "args": [
    "exec",
    "-i",
    "isolated-workbench-guest",
    "/usr/local/bin/workbench-mcp"
  ]
}
```

That command is the same for every client. The workbench does not change isolation, tools, or the guest box based on which client connected.

## Connect Auggie

Add the server in Auggie MCP settings:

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

Reload MCP servers, then call `workbench_status`. Managed Auggie settings can block user-added servers.

## Connect Cursor

Add this server in Cursor MCP settings, or merge it into `~/.cursor/mcp.json` (`%USERPROFILE%\.cursor\mcp.json` on Windows):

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

## Connect GitHub Copilot in VS Code

Create or edit `.vscode/mcp.json` in the workspace, or add the server in the VS Code MCP user configuration:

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

Start the server from the VS Code MCP view, then use Copilot Chat with that server enabled. Organization policy can block MCP servers.

## Clients that cannot use a local stdio MCP server

- **ChatGPT web** cannot directly connect to a local MCP process. It needs an approved remote HTTPS MCP endpoint or the OpenAI Secure MCP Tunnel. Do not open a public port or an unapproved tunnel as a workaround.
- Any other client that only supports remote HTTP MCP, and cannot launch a local stdio command, cannot use this prototype as-is.

This repository never modifies global client configuration automatically.

## Inspect the tools

- `workbench_status` reports guest status, including that host access is none.
- `workbench_capabilities` reports the six enabled read-only tools and the disabled write/action tools.
- `desktop_status` returns the current opaque `session_id` and reports that MCP desktop input is disabled.
- `desktop_observe` requires `{ "session_id": "<id>" }` and returns guest-display metadata. Pixel frames stay on the host viewer.
- `project_create` requires `{ "session_id": "<id>", "project_name": "demo-site" }` and returns an opaque `workspace_id`. Host paths and URLs are rejected.
- `project_status` requires `{ "session_id": "<id>", "workspace_id": "<id>" }`.

See [macOS testing](../MACOS-TESTING.md) and [Windows testing](../WINDOWS-TESTING.md).
