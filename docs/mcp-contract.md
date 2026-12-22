# MCP contract

## Implemented prototype tools

| Tool | Purpose | Policy |
|---|---|---|
| `workbench_status` | Read guest phase, readiness and enabled-operation status | Read-only, authenticated local request |
| `workbench_capabilities` | Report which planned operations are enabled or disabled | Static read-only response |
| `desktop_status` | Report guest desktop availability, the current read-only session, and permission state | Read-only; optional `session_id` |
| `desktop_observe` | Attempt a bounded guest-frame observation | Read-only; fails closed while no isolated guest display is attached; never captures the host screen |
| `project_create` | Create an in-memory project record and assign an opaque workspace ID | No host path accepted; no host or guest file writes |
| `project_status` | Show Study/Build/Check state for a session-owned workspace | Read-only; ownership checked against `session_id` |

`workbench_status` and `workbench_capabilities` accept no paths, URLs, shell commands, app names, or free-form instructions. The Phase 2 tools accept only opaque IDs, bounded observe parameters, and a short project label. Unknown fields, stale session IDs, path-like project names, oversized observe bounds, and disabled redaction are rejected. The current host connector calls only the fixed loopback guest status URL, rejects redirects and oversized responses, and validates the returned schema.

The Rust policy/core modules (src/provider.rs, src/approval.rs, src/craft.rs, src/broker.rs, src/control.rs) are implemented and verified with synthetic unit tests, but no write or external-action MCP tools are registered until an interactive host approval UI and VM/desktop runtime exist.

## Planned tools

Keep the server small. Expose meaningful workflows instead of mirroring every internal helper or exposing a generic shell.

## Desktop tools

| Tool | Purpose | Default policy |
|---|---|---|
| `desktop_status` | Report guest, active task, and permission state | Read-only |
| `desktop_observe` | Capture current guest frame and optional accessibility summary | Read-only; disclose any provider upload separately |
| `desktop_plan` | Return a structured, bounded action plan without executing | Read-only; no action side effects |
| `desktop_start` | Begin an approved task in a named guest session | Requires target and mode; starts in dry-run |
| `desktop_execute` | Execute one validated action batch in the guest | Scoped to session/app; policy gate; sensitive actions held for independent approval |
| `desktop_stop` | Cancel current task and release guest inputs | Always available; safe to call repeatedly |

Do not expose `desktop_confirm` as an agent-callable approval tool. The host/user confirmation control should be a separate channel whose state is passed to the policy gate with an unforgeable approval token and limited TTL.

## Project tools

| Tool | Purpose | Boundary |
|---|---|---|
| `project_create` | Create a new project record and disposable workspace | No host path accepted; server assigns a scoped workspace ID |
| `project_inspect` | Gather allowed evidence about a URL, uploaded artifact, or guest app | Target allowlist, resource/time limits, no arbitrary host access |
| `project_status` | Show Study/Build/Check state, questions, and evidence manifest | Read-only |
| `project_build` | Start a build in the disposable project workspace | Explicit project ID and requested stack; network allowlist applies |
| `project_check` | Run approved checks and compare results to the declared acceptance criteria | Uses isolated outputs and approved commands only |
| `project_export` | Export selected project artifacts through the controlled export path | User approves exact artifact set; malware/content scan before host handoff |

## Host file broker tools

| Tool | Purpose | Boundary |
|---|---|---|
| `host_file_request` | Request read or write access to a host-selected item | Returns pending approval; never grants access by itself |
| `host_file_stage` | Stage an approved input into the current guest task | Capability must be task-bound, scoped, byte-limited, and expiring |
| `host_export_review` | Present staged outputs, target path choice, and diff for approval | A tool call cannot approve/apply its own write-back |

## Schema and policy requirements

- Reject free-form instructions as sole authorization. Parse task intent into typed fields: `session_id`, `workspace_id`, `target_id`, `mode`, `action`, and bounds.
- Use opaque IDs and per-session ownership checks. Do not accept arbitrary filesystem paths, raw coordinates without a resolved target, arbitrary URLs, or destination strings for high-risk actions.
- Constrain output size, screenshot resolution, number of frames, tool duration, action count, and retry count.
- Return provenance on observations and checks: source, time, guest/session, and whether a statement is observed or inferred.
- Use MCP progress/status for long jobs. A stop request cancels the job and is not treated as an ordinary queued operation.
- Keep versioned tool schemas. Changes that expand permissions require a renewed review in each MCP client.

## Client transport

- **Augment CLI:** use a local `stdio` MCP process. In Docker mode, the client starts the Compose service on demand; its MCP process and guest-status process communicate over container loopback inside a `network_mode: none` namespace. Confirm support for remote transports against the installed Auggie CLI version before depending on them.
- **Cursor / Grok Build:** use the same local `stdio` command. The prototype has no HTTP listener or published port.
- **ChatGPT web:** requires a remote HTTPS MCP endpoint or OpenAI Secure MCP Tunnel for a private local server; it does not directly reach a local listener. Current plan and workspace admin policies determine whether a custom server can be connected.
- Do not store credentials in committed client MCP JSON. Use environment/secret interpolation supported by that client or a short-lived credential helper.
