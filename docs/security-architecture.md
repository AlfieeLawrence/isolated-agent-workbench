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

## How the current version enforces this

- **Three users.** Desktop programs run as `guest` (10001). The control service, which holds the rules and its token, runs as `control` (10002), and `guest` can't read its files or environment. The proxy runs as `egress` (10003) in its own container.
- **Network.** The guest is on an internal Docker network with no gateway address, so it has no route to this computer, other containers, or the local network. While Internet is on, a proxy joins that network. It resolves each name itself, connects only to the public address it checked, and allows ports 80 and 443. The guest can send data to any public site while Internet is on, unless `WORKBENCH_EGRESS_SITES` limits it.
- **Viewer.** It listens on `127.0.0.1` only. Each request needs the right host name and a token made at start, and each change also needs the page's own origin. It reaches the guest with fixed `docker exec` commands. The guest has no way to call it.
- **Files.** The viewer writes an upload under a new random name, then the guest user moves it. A download is read by the guest user. A link inside the box therefore can't lead the viewer to a file on the host.
- **Stop.** It kills the containers without waiting for the AI, the guest, or a job in progress, and a job in progress can't start the guest again.
- **Page helper.** `web_read` and project checks use a new browser profile each time, separate from the desktop browser and its sign-ins.

Known limits:

- **Hide from AI** stops the AI's tools. Programs already running in the guest share its screen and keyboard, and could record them.
- `guest` programs can use the desktop browser's profile, including its sign-ins. Treat the guest as one trust zone.
- The host needs Docker access to run the viewer. Anything that can use Docker on this computer already has wide access to it, which includes an AI client that is allowed to run `docker` commands outside the workbench.
- Base images are pinned by digest. Debian packages are not pinned to versions, so two builds can differ.
- This has not had an independent security review. Do not use it as a company-ready boundary until it has.
