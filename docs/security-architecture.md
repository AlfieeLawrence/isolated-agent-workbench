# Security architecture

## Threat model

The main goal is that an AI client working through the workbench cannot access the user's machine. The guest the client controls can work only in its own desktop, its own browser profile, and the guest box. It must not read the user's home folder, browser profiles, keychains, credentials, or live project files, and it must not edit those live files.

This feature does not try to restrict Auggie, Cursor, GitHub Copilot, or any other client globally. Those clients keep their normal access outside the workbench. The guarantee is limited to the machine the client controls through the workbench.

The design also treats screenshots, prompts, retrieved pages, code files, model responses, and tool results as untrusted input. Containing arbitrary untrusted installers is a later, stronger VM goal. Docker remains a development boundary, not a VM boundary.

## Boundary design

### Host boundary

- No host screen capture, mouse/keyboard injection, accessibility API, microphone, or webcam in the first design.
- No bind mount of home, Desktop, Downloads, browser profiles, keychains, SSH agent, Docker socket, VM manager socket, or host IPC.
- The only host folder mounted into the guest is the dedicated guest box at host `guest-box/`, which the guest sees as `/home/guest/box`. The user copies files into and out of that folder deliberately. The guest never receives a path into the rest of the host.
- Inside the guest box and `/home/guest/box/workspace`, the guest may read, write, create, and delete freely.
- Provide a host-side emergency stop that terminates the session/VM independently of the model and MCP server.
- A task may request selected host files through a host file broker or manual upload. The user approves exact items, scope (read or read/write), purpose, and task duration. The guest receives a staged copy/capability, not the host's path namespace.
- For write-back, default to export into a staging area with a file list and diff. Replace a host file only after an explicit user approval naming the exact target. Revoke the capability at task end.
- If no host companion can be installed, support drag/drop or an upload/download viewer flow. Do not silently fall back to mounting the user's home directory.

### Guest compute boundary

- Prefer a dedicated VM with snapshots for untrusted projects or reverse-engineering workloads.
- If Docker is selected for the first prototype: run as a non-root UID; root filesystem read-only; drop Linux capabilities; enable seccomp/AppArmor; no `privileged`; no host devices; no host GUI socket; no Docker socket; dedicated volumes; CPU/memory/process limits; pin image digests; patch the base image.
- Use a disposable guest/workspace per task and reset it after completion unless the user exports artifacts.
- Run the browser, build toolchain, and analyzed target inside the guest. Do not open the user's current host browser profile.
- Allow package/app installation inside the guest only. Ask before enabling network access or adding a new package source; retain an install manifest and reset the guest after untrusted installers.

### MCP boundary

- Keep MCP tools high-level, allowlisted, and typed. Reject unknown fields, invalid targets, oversized inputs, out-of-scope paths, and stale session IDs.
- Default to read-only `status`, `observe`, and `plan`. Action tools require an active session, declared target, and policy approval.
- Do not expose generic shell, arbitrary filesystem, host display, credential store, or unrestricted network tools.
- Include a request ID, session ID, target/workspace ID, actor, approval state, timestamp, and result classification in audit metadata.
- A confirmation tool call from the model is a request for approval only. Only an independent user control surface can authorize consequential operations.
- Stop must be available during planning and action, cancel queued actions, release held keys/buttons, and be tested against stalled models and tool timeouts.

### Network and providers

- Default guest egress to deny. Add provider and target domains as explicit allowlist entries; log destination and bytes, not sensitive payloads.
- Keep provider credentials in a host-side secret store or per-session secret injection mechanism. Do not persist them in project files, images, logs, env files, or MCP arguments.
- Bind a local server to loopback only. For remote MCP, use TLS, strong per-client authentication, narrow scopes, replay protection, rate limits, and explicit origin/URL allowlists.
- Hosted model calls may include screen frames, audio, prompts, or project files. Before sending, state the selected provider and data classes. Offer local-model mode and a hard egress-off mode.
- ChatGPT web cannot directly connect to a local MCP listener. It needs an approved remote HTTPS MCP endpoint or the supported Secure MCP Tunnel. Do not open a public port or ad-hoc tunnel to work around company controls.

## Data retention

- Frames and audio are in-memory/ephemeral by default.
- Keep only action metadata and task summaries by default. Do not log prompt bodies, full screenshots, audio, secrets, or customer files.
- If a user enables recording, store it in a dedicated encrypted project volume with retention, deletion, export, and access controls.
- Include a visible per-task list of which inputs were sent to which provider and when; allow deletion of retained evidence.
- Treat generated summaries as derived data. Preserve source references and distinguish observations from model inference.

## Action risk tiers

| Tier | Examples | Default behavior |
|---|---|---|
| Observe | Guest screenshot, accessibility tree, status | Allowed in an active scoped session; mask configured sensitive areas |
| Reversible local | Click a guest app, fill a local draft, run a build in a disposable workspace | Dry-run first; then explicit execution mode; bounded and logged |
| External or sensitive | Send, publish, pay, delete, upload, credential entry, access a sensitive account | Hold for out-of-band user confirmation with exact destination/object and data summary |
| Host or infrastructure | Host keyboard/screen, host filesystem, VM admin, Docker socket, network-policy change | Not exposed as an MCP capability |

## Per-task file grant

The host file broker should issue a capability containing only an opaque file/folder ID, permitted operation, expiry, maximum bytes, and task ID. Do not pass a raw host path into the model or guest. For read access, copy bytes to a task-scoped guest volume and hash the import. For writes, return a staged output and manifest; apply it to the host only after the user reviews the selected files and diff. Reject symlinks, path traversal, device files, alternate data streams, and files outside the granted root. Scan exported files before host handoff.

## Non-goals and honest limits

Container or VM isolation does not prove no data leaves the machine. Provider calls, allowed websites, package downloads, and user exports are intentional egress routes. Stronger VM isolation reduces host exposure but does not remove provider, supply-chain, or human approval risks. A security review and independent red-team testing are required before use with company data.

The checked-in Rust Docker prototype now includes a guest desktop, a host viewer on `127.0.0.1`, human viewer input, and the guest box. The guest session still uses `network_mode: none` by default, publishes no ports, and mounts no host folder except `guest-box/`. Guest network access stays off until the user explicitly sets `WORKBENCH_GUEST_ALLOW_NETWORK=1`. MCP write and desktop-action tools remain disabled. The host viewer reaches the guest through host-initiated `docker exec`, not through a published guest port. Base images are pinned by digest, but the image build downloads locked crates and Debian packages unless cached. Runtime network isolation does not constrain image-build downloads. It is not release-hardened and must not be treated as a strict company-ready isolation boundary until build egress is approved, the dependency source is reviewed, and the complete verification plan passes.
