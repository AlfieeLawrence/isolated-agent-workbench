# Read-only prototype setup

This prototype exposes six read-only MCP tools: `workbench_status`, `workbench_capabilities`, `desktop_status`, `desktop_observe`, `project_create`, and `project_status`. It does not control a desktop or access host files. `desktop_observe` reports that no guest display is attached. `project_create` keeps records in memory for the life of the MCP process.

## Prerequisites

- Rust 1.88 or later, installed through the official Rust toolchain
- Docker Desktop or Docker Engine with Compose v2
- Augment CLI, Cursor, or the supported OpenAI Secure MCP Tunnel client

Windows builds also need the Visual Studio Build Tools **Desktop development with C++** workload and the Windows SDK. VS Code or VS Code Insiders alone does not provide the MSVC linker. Use a Visual Studio Developer PowerShell after installation if a normal terminal cannot find `link.exe`. macOS builds need the Xcode Command Line Tools.

The MCP server and guest service are Rust binaries. The image build downloads locked crates from crates.io unless the Cargo cache is already populated; runtime network isolation does not restrict build-time downloads. Both base images are pinned by digest. Before using a trusted or company workload, review build egress with the administrator, vendor or mirror dependencies if required, review the image and dependency inventory, refresh the pinned images on a planned schedule, and complete the security checks in `test-plan.md`.

## Start on Windows

From PowerShell in this folder:

```powershell
.\scripts\setup.ps1
docker compose build workbench
cargo build --locked --release --bins
cargo test --locked
```

## Start on macOS

From a shell in this folder:

```sh
sh ./scripts/setup.sh
docker compose build workbench
cargo build --locked --release --bins
cargo test --locked
```

The setup script creates an ignored `.env` file with a random 48-byte token and never prints it. Compose starts an MCP stdio container with `network_mode: none`, no published port, and no host mounts. The MCP process starts the guest-status child inside that same container; the two processes communicate over container loopback. The container has no external network. Compose is launched on demand by the MCP client and removed when the client exits.

`cargo test --locked` includes smoke tests that start a temporary loopback guest service and MCP process, check the stdio handshake and the six read-only tool calls, verify unauthenticated guest requests are rejected, reject unknown fields, stale IDs, and host-path project names, and verify the MCP process can start its own guest child. It does not test Docker kernel isolation, a desktop, a VM, or the three named clients.

## Connect Augment CLI

Add the server in Augment’s MCP settings or in its `mcpServers` settings object. The client launches the Compose service as a stdio process. On Windows:

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "command": "docker",
      "args": [
        "compose",
        "--project-directory", "C:/path/to/isolated-agent-workbench",
        "--env-file", "C:/path/to/isolated-agent-workbench/.env",
        "run", "--rm", "--no-deps", "-T", "workbench"
      ]
    }
  }
}
```

Restart or reload MCP servers, then ask Auggie to call `workbench_status`. Managed Augment settings can block user-added servers.

## Connect Cursor

Add this server in Cursor’s MCP settings, or merge it into `~/.cursor/mcp.json` (`%USERPROFILE%\\.cursor\\mcp.json` on Windows). On Windows:

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "type": "stdio",
      "command": "docker",
      "args": [
        "compose",
        "--project-directory", "C:/path/to/isolated-agent-workbench",
        "--env-file", "C:/path/to/isolated-agent-workbench/.env",
        "run", "--rm", "--no-deps", "-T", "workbench"
      ]
    }
  }
}
```

Keep the path absolute and restart the client after editing the file. Organization MCP allowlists may need to approve the command.

## Connect ChatGPT

ChatGPT cannot directly connect to a local MCP process. OpenAI documents an outbound Secure MCP Tunnel that can forward a local stdio server without opening an inbound port. Create or select a tunnel under an approved Platform organization, associate the intended ChatGPT workspace, then configure `tunnel-client` with this MCP command:

Use the same `docker compose ... run --rm --no-deps -T workbench` command shown above as the local stdio command. Pass absolute project and `.env` paths in the tunnel client configuration; paths with spaces remain separate JSON arguments.

Keep `tunnel-client` running while connecting the custom MCP server in ChatGPT using the tunnel. Tunnel roles, organization/workspace policy, and ChatGPT app policy must allow it. Do not create a public endpoint or unapproved tunnel as a workaround.

## Inspect the tools

- `workbench_status` reports only guest prototype status.
- `workbench_capabilities` reports the enabled and disabled scope.
- `desktop_status` returns the current opaque `session_id`, guest status, and permission state. Call it with `{}` or `{ "session_id": "<id>" }`.
- `desktop_observe` requires `{ "session_id": "<id>" }` and returns `available: false` with no frame while no guest display is attached.
- `project_create` requires `{ "session_id": "<id>", "project_name": "demo-site" }` and returns an opaque `workspace_id`. Host paths and URLs are rejected.
- `project_status` requires `{ "session_id": "<id>", "workspace_id": "<id>" }`.
- A missing container or token produces an error result; it does not enable a fallback action.

Global Augment, Cursor, and ChatGPT client configurations are never modified automatically by this repository. This remains a read-only MCP prototype: the `provider`, `approval`, `approval_store`, `desktop`, `craft`, `broker`, and `control` Rust policy/core modules plus the host-only `workbench-approve` CLI (intentionally excluded from the guest container image) are implemented and verified with local synthetic tests, while real VM hypervisor adapters, a Linux guest desktop adapter, an interactive host approval UI, and live MCP action tools remain unbuilt and disabled. On Windows hosts without native Rust/MSVC Build Tools, Cargo checks and unit tests can be run inside the pinned `rust:1.100-bookworm` container image.
