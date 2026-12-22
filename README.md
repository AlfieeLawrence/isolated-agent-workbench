# Isolated Agent Workbench

An original clean-room design for a private, guest-only desktop agent and project crafting workbench, exposed to approved AI clients through MCP.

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
