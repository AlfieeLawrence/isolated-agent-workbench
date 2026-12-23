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

**Status:** done for the Docker guest, with limits. The workbench does not choose the AI client's model. In the viewer's Privacy tab you say whether your client uses a local or hosted model, and `privacy_status` tells the AI where its results go and what it may receive. Three modes: Standard, Text only (screen and page pictures withheld), and No content (the AI gets status only). The viewer can also send a prompt you type to one local OpenAI-compatible server on this computer, or to one approved hosted provider over https to a public host. Provider calls are off until you allow them, a saved key is never shown back, redirects are not followed, and the log records destination, model, and byte counts, not prompts. Voice is local speech-to-text with whisper.cpp inside the guest: recordings in `guest-box/voice` are transcribed there, deleted afterwards unless kept, and never sent to a provider by the workbench. Limits: the workbench cannot control what the AI client itself does with results, and there is no per-task provider policy beyond these modes. Provider calls were tested against refusal cases and a redirect, not against a real hosted account.

- Add one local provider and one approved hosted provider first.
- Add provider/data disclosure, deny-egress behavior, per-task provider policy, credential injection, and deletion controls.
- Add voice only after audio retention and provider handling are clear; begin with local speech-to-text.

## Phase 5 — Craft workflow for websites

**Status:** done for websites: study of an approved page at three widths, evidence, decisions, build, checks of layout, links, images, and structure, and export.

- Implement evidence-backed study of allowed websites, new-project creation, build orchestration in an isolated project workspace, and screenshot/route checks at representative widths.
- Keep inspected target separate from output, record design/behavior gaps, and ask for missing product decisions.
- Do not attempt to reproduce private or copyrighted sites without user rights/authorization; focus on the user's own or approved target and original assets.

## Phase 6 — additional project modules

**Status:** done for files, protocol, native-app, and game projects. `project_create` takes `kind`: `website`, `files`, `native_app`, `game`, or `protocol`. Files projects study a file in the guest box (type, size, digest, and the structure of text, JSON, or CSV) without running it. Protocol projects summarise a saved text record, such as HTTP messages, and send no traffic. Native-app and game projects open an installed guest app by its app ID and save the guest screen and window list as evidence. All use the same build, check, and export steps; checks cover file presence, UTF-8, JSON, CSV columns, and HTML. Reverse engineering is refused as a kind and is out of scope. Limits: the guest image ships only a few apps, so game study needs a game installed first, and no heavy analysis tools are included.

Add supported file, native-app, game, protocol, or reverse-engineering modules one at a time. Each module gets its own threat model, dependency inventory, allowed inputs, tool schema, and tests. Ghidra/other heavy tools are optional guest dependencies, not host installations.

## Verification gate

Before any real account or company project: build the images from pinned sources; scan dependencies and images; inspect actual network egress; test the VM/container boundary; fuzz MCP schemas; test approval bypass and emergency stop; test cleanup/retention; run independent security review; then evaluate each supported MCP client. The output must state exactly what was tested and where provider data can travel.

**Status:** not passed. Images are built from pinned base images, whisper.cpp is pinned to a release commit, and the speech model is checked by checksum. Approval bypass, stop, boundary, and retention behaviour are covered by the automated checks in the [verification plan](docs/test-plan.md). Done on 23 December 2026, with results in the [verification plan](docs/test-plan.md): dependency and image scans, inspection of network egress with Internet off and on and during provider calls, MCP stdio fuzzing, and the viewer's Docker actions through the Windows viewer. The scans found no known vulnerabilities in the Rust dependencies. The Debian 12 guest image has findings that Debian has not fixed yet. The egress check found that hosted provider calls could never connect, because the viewer was built without TLS support. That is fixed. An audit sweep on the same day fixed Firefox starting on a crash or restore prompt after Stop/Start, `desktop_open` reporting success while the browser was stuck, `desktop_open` accepting private addresses, flaky "Asks first" viewer checks, and project folders deleted from outside still counting toward the 24-project limit. The results are in the [verification plan](docs/test-plan.md). Still needed: an independent security review, a VM boundary, one evaluation run for each supported client (Auggie, Cursor, GitHub Copilot in VS Code), and a decision on the Debian findings. Where provider data can travel: tool results go to the AI client and its model, which the person declares in the Privacy tab; viewer provider calls go only to the configured local or hosted endpoint, and only when allowed.
