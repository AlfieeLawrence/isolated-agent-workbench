# Phased build plan

## Phase 0 — confirm deployment constraints

**Status:** host scope and clients are known: isolated Linux guest on a Windows or macOS host; any local stdio MCP client, including Auggie, Cursor, and GitHub Copilot in VS Code. ChatGPT web cannot use a local stdio server. The implementation uses a Docker guest prototype while retaining a VM as the stronger target boundary. Docker is a development boundary, not a VM boundary.

The goal is that the AI client, working through the workbench, can only use the guest desktop and the guest box. It must not reach the user's home folder, browser profiles, keychains, credentials, or live project files. The AI client itself keeps its normal access outside the workbench; this feature does not try to restrict the client globally.

## Phase 1 — isolated guest and lifecycle

**Status:** done for the Docker guest: desktop, viewer, stop, limits, snapshots, reset, and app installs. A VM adapter is not built.

- Start one disposable Linux guest desktop with a fixed, unprivileged user.
- Provide a separate viewer surface and independent stop control.
- Verify the guest has no host display, home directory, keychain, browser profile, device, or Docker socket access.
- Provide snapshot/reset and resource limits.

## Phase 2 — read-only MCP

**Status:** done.

- Implement `desktop_status`, `desktop_observe`, `project_create`, and `project_status`.
- Add session/workspace IDs, JSON schemas, size/time limits, audit metadata, and safe error handling.
- Connect local stdio MCP clients. Do not enable write actions yet.

## Phase 3 — controlled desktop actions

**Status:** done for actions inside the guest: observation, dry run, typed actions, a stale-screen check, approvals, pause, and stop. The host file broker is tested as a library but is not connected to a tool, because `guest-box/` covers file exchange.

- Add typed planning and dry-run, then scoped reversible guest actions.
- Add independent host/user approval for sensitive actions and robust stop/release behavior.
- Test prompt injection, malicious page content, stale screenshots, invalid targets, replay, timeouts, and interleaved tasks.

## Phase 4 — providers and privacy modes

**Status:** not started.

- Add one local provider and one approved hosted provider first.
- Add provider/data disclosure, deny-egress behavior, per-task provider policy, credential injection, and deletion controls.
- Add voice only after audio retention and provider handling are clear; begin with local speech-to-text.

## Phase 5 — Craft workflow for websites

**Status:** done for websites: study of an approved page at three widths, evidence, decisions, build, checks of layout, links, images, and structure, and export.

- Implement evidence-backed study of allowed websites, new-project creation, build orchestration in an isolated project workspace, and screenshot/route checks at representative widths.
- Keep inspected target separate from output, record design/behavior gaps, and ask for missing product decisions.
- Do not attempt to reproduce private or copyrighted sites without user rights/authorization; focus on the user's own or approved target and original assets.

## Phase 6 — additional project modules

**Status:** not started. Offensive and reverse-engineering tools are out of scope.

Add supported file, native-app, game, protocol, or reverse-engineering modules one at a time. Each module gets its own threat model, dependency inventory, allowed inputs, tool schema, and tests. Ghidra/other heavy tools are optional guest dependencies, not host installations.

## Verification gate

Before any real account or company project: build the images from pinned sources; scan dependencies and images; inspect actual network egress; test the VM/container boundary; fuzz MCP schemas; test approval bypass and emergency stop; test cleanup/retention; run independent security review; then evaluate each supported MCP client. The output must state exactly what was tested and where provider data can travel.
