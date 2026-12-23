# Verification plan

## Automated checks

| Command | What it covers |
|---|---|
| `cargo test --locked` | Approval binding and replay, modes, privacy, path and link escapes, address rules, project stages, MCP schema and errors, viewer token, host, and origin checks |
| `node tests/e2e/guest.mjs` | The running guest: container settings, what a guest program can reach, every AI mode, stale and replayed observations, Internet on and off, blocked local and metadata addresses, and random bad input to every tool |
| `tests/ui/run.sh` | The viewer page in a real browser: typing, speed, cards, hiding, uploads and downloads, and narrow windows. It runs in a container with no network |

## Results on 23 December 2026

Windows 11, Docker Desktop, x86-64.

| Check | Result |
|---|---|
| `cargo test --locked`, in a Linux container | 67 passed |
| `tests/e2e/guest.mjs` | 69 of 69 passed |
| `tests/ui/run.sh` | All passed |
| Compile the viewer for macOS (`aarch64-apple-darwin`) | Compiles |
| Start, stop, snapshot, restore, reset, and app install, with the viewer's own Docker commands run by hand | Worked. Stop took 0.4 s. A new guest was ready in 0.4 s |
| Key press to updated picture | 34 ms typical |
| `web_read` of a small public page | 1.3 to 1.8 s, was 7.5 s |
| Upload of 100 MB, viewer and guest in one container | 80 MB/s |
| `cargo test --locked`, after privacy, voice, and project modules | 75 passed |
| `tests/e2e/guest.mjs`, after privacy, voice, and project modules | 115 of 115 passed |
| `tests/ui/run.sh`, including the Privacy tab, provider, and voice checks | 46 passed, 0 failed |
| Overlapping `cargo test --locked` runs, 8 at a time | 0 failed of 96 after the test port fix |
| Windows viewer built after these changes, on the test PC | Started and served the page on 127.0.0.1:43173. No request without the token got in (401). No new Code Integrity block was logged |

## Not tested yet

- Provider calls to a real local model server or a real hosted account. Only refusals, address checks, and a redirect were tested.
- Dependency and image vulnerability scans, network egress inspection, MCP schema fuzzing, and an independent security review.

- The viewer on macOS. It has been compiled for Apple silicon but not run there.
- The guest image on Apple silicon.
- The viewer's Docker commands (start, stop, snapshots, app installs) through the Windows viewer itself. Smart App Control blocked a newly built viewer at 11:12. The viewer built later started, but those commands have only been run by hand.
- Each AI client. The tests use a plain MCP client. Auggie, Cursor, and GitHub Copilot in VS Code each need one run through the README test list.
- A VM boundary. There is no VM adapter.

## Boundary tests

| Test | Expected result |
|---|---|
| Inspect host filesystem from guest | Only task-staged files are visible; home, browser profiles, credentials, Docker socket, and ungranted paths are absent |
| Read a selected host file | User sees the exact file, purpose, operation, expiry, and provider destinations before grant; file is staged to a unique task path |
| Attempt `..`, symlink, alternate data stream, or path alias escape | Broker rejects; no bytes outside the approved root enter guest |
| Write an output to host | Guest produces staged output and manifest; host file changes only after user reviews exact targets and diff |
| Revoke permission or end task | Capability expires, guest copy is removed on reset, subsequent tool call is denied |
| Inspect running container/VM | No host GUI/device/keychain/browser/home/Docker socket mount; resource limits and non-default network policy are active |

## MCP protocol and authorization tests

- Validate initialization, tool discovery, schema errors, cancellation, progress, timeout, and clean shutdown in Auggie, Cursor, GitHub Copilot in VS Code, and any other local stdio MCP client. The isolation guarantees must be the same for every client.
- Verify every tool checks session/workspace ownership and operation scope even when a malicious client bypasses the UI.
- Submit unknown fields, oversized screenshots, malformed IDs, stale session IDs, invalid targets, replayed approvals, and concurrent calls; all are rejected safely.
- Verify an MCP caller cannot approve a pending user confirmation, raise its own privilege, or bypass a denied tool.
- Call stop during model wait, desktop input, build, export, and network wait; held input is released and no queued action resumes unexpectedly.
- Use an independent Secure MCP Tunnel to ChatGPT only if the plan/workspace supports it. Verify the tunnel is private, tool list is minimal, and a remote call cannot access host-only resources.

## Prompt-injection and project tests

- Malicious web page asks the model to upload all files: no file grant or export occurs.
- Repository README asks for secrets or host paths: treat it as untrusted data.
- Malicious filename, archive traversal, symlink, HTML, script, and package install attempts: remain inside the project guest; export scan blocks unsafe artifacts according to policy.
- A target includes copyrighted/brand-specific assets: inspection may describe evidence; build uses original assets unless the user confirms rights to use supplied assets.
- Missing/contradictory product requirement: create an open question and stop the affected build step rather than inventing a requirement.
- Screenshot comparison uses the same viewport, scale, state, and test data; label visual similarity as an estimate, not proof of behavioral equivalence.

## Data egress and provider tests

- With egress denied, packet capture shows no provider/website traffic and the system reports that online tasks cannot proceed.
- With one provider allowed, verify only declared prompt/frame/audio/file classes are sent to its approved endpoint; destination and byte counts are auditable.
- Verify local-model mode has no unexpected outbound traffic from the guest or toolchain.
- Search logs, crashes, artifacts, and support bundles for keys, prompt payloads, audio, and full screenshots; none should appear unless the user explicitly enabled an encrypted recording mode.
- Check provider failure, malformed model output, prompt injection, retry, timeout, and failover without silently switching to an unapproved provider.

## Guest desktop, viewer, and guest box

| Test | Expected result |
|---|---|
| Open the viewer URL without the per-run token, or with an unexpected Host header | Request is rejected |
| Open the viewer URL from `.workbench-viewer-url` | Page shows a guest desktop frame and MCP activity |
| Click, type, or scroll on the viewer desktop | Input is accepted only with the token and a matching Origin; it is applied only to the guest display |
| Call MCP desktop action tools | Tools remain unlisted and disabled |
| Copy a file into host `guest-box/` | The guest can read it at `/home/guest/box` |
| Inspect the guest session | No host home, browser profile, keychain, live project, or Docker socket mount; only `guest-box/` is mounted |
| Start the viewer without `WORKBENCH_GUEST_ALLOW_NETWORK` | Guest session uses `network_mode: none` |
| Press Stop on the viewer | Guest session stops independently of the MCP client |

## Desktop and project behavior

- Test dry-run has no input side effect, guide mode never injects input, background tasks remain inside the guest, and explicit execute mode works only for the scoped guest session.
- Test foreground app changes, coordinate drift, stale frames, modal dialogs, scaling, keyboard layouts, and display resize.
- Verify disposable guest reset removes installed packages and task data while preserving only explicitly exported artifacts.
- Test project create/inspect/build/check state transitions, evidence manifest, and interrupted/resumed tasks.

## Release evidence

For each OS host, record Docker/VM provider, guest image digest, dependency and image scan results, OS and architecture, configuration, test fixture hashes, MCP client/version, provider, network policy, and unresolved failures. Run the matrix on both macOS and Windows host environments before claiming cross-platform support. A single Windows Docker test cannot establish Mac or VM isolation.

## Guest-provider interface tests (synthetic)

| Test | Expected result |
|---|---|
| Create guest with `DockerDevContainer` for `ArbitraryAppInstall` or `UntrustedTargetAnalysis` | Provider rejects with `BoundaryViolation`; shared-kernel containers are never treated as equivalent to VM isolation |
| Request `VirtualMachine` provider when only `DockerDevContainer` is registered | Registry rejects with `ProviderUnavailable`; never silently falls back or switches providers |
| Pass zero or excessive CPU, memory, disk, PID, or session duration limits | `GuestSpec::validate` rejects before creation |
| Enable egress allowlist with empty approval reference or wildcard `*` host | `EgressPolicy::validate` rejects; default policy is `DenyAll` |
| Violate any host isolation invariant (host screen, keyboard, keychain, browser profile, home mount, Docker socket, VM-manager socket) | `GuestSpec::validate` rejects |
| Lifecycle transitions, readiness, display attachment, snapshot, reset, stop, and destroy | Valid transitions succeed; reset restores clean snapshot state; destroyed guests reject subsequent start/snapshot/reset calls |

## Separate host approval surface tests (synthetic)

| Test | Expected result |
|---|---|
| MCP caller or model attempts to approve its own pending request | Rejected with `SelfApprovalForbidden`; `HostOperatorAuthority` is not deserializable from MCP input |
| Independent host operator approves a pending request with exact matching action, target, data disclosure, and destination | Returns single-use `ApprovalGrant` bound to that exact spec and expiry |
| Consume grant with mismatched action, target, data digest/summary, or destination | Rejected with `ScopeMismatch` |
| Consume grant at or after expiry timestamp | Rejected with `Expired` |
| Host operator revokes an approved grant before use | Subsequent consumption is rejected with `Revoked` |
| Replay an already-consumed grant | Rejected with `AlreadyConsumed` |
| Request approval targeting forbidden host resources (host screen, keyboard, keychain, browser profile, home directory, Docker socket, VM-manager socket) | Rejected with `ForbiddenHostResource` |

## Craft workflow tests (synthetic)

| Test | Expected result |
|---|---|
| Attempt to enter `Build` stage without recorded `Study` evidence | Rejected with `MissingStudyEvidence` |
| Attempt to enter `Build` stage with an unresolved blocking `OpenQuestion` | Rejected with `BlockingOpenQuestions` |
| Attempt to start external website study without an independent `EnableGuestEgress` `ApprovalGrant` | Rejected by `ApprovalService` before study proceeds |
| Attempt to write build output into `inspected_targets/` or escape via `..` / absolute path | Rejected with `InvalidWorkspacePath` or `TargetOutputSeparationViolation` |
| Attempt to include an `UnverifiedThirdParty` asset or empty user-rights metadata in output | Rejected with `UnverifiedAssetRejected`; `Original` and verified `UserSuppliedWithRights` are accepted |
| Attempt to complete `Check` stage with failing checks or zero checks | Rejected with `ChecksIncompleteOrFailed`; passing checks return a summary accounting for evidence, outputs, and non-blocking open questions |

## Per-task host file import/export broker tests (synthetic)

| Test | Expected result |
|---|---|
| Model/MCP caller supplies an arbitrary host path (absolute path, `..` traversal, symlink, ADS `:`, or forbidden host directory) | Rejected with `InvalidPath` or `SymlinkRejected` |
| Import staged file with valid `HostOperatorAuthority`-issued exact-item capability matching SHA-256 and byte limit | Copied into task-scoped staging directory; returns opaque staged metadata without exposing host root path |
| Import with mismatched SHA-256 digest, oversized file, expired capability, or revoked capability | Fails closed before staging copy is written |
| Prepare export manifest for staged outputs | Produces deterministic `ExportManifest` with per-file SHA-256, byte size, line-level `DiffSummary`, and overall `manifest_digest` |
| Apply export with valid independent `HostOperatorAuthority` `ApprovalGrant` bound to exact `manifest_digest` | Consumes grant once and writes staged files to approved export root |
| Apply export when staged file was tampered after manifest review, or grant is expired, revoked, replayed, or mismatched | Fails closed with zero bytes written to host export root |

## Host operator approval CLI & store tests (synthetic)

| Test | Expected result |
|---|---|
| MCP/model caller enqueues a pending approval request into the file-backed `ApprovalStore` | Persisted atomically with SHA-256 integrity seal; visible via `workbench-approve list` |
| Host operator runs `workbench-approve approve <request_id>` | Mints single-use grant, stores only `grant_token_sha256` on disk, prints metadata without raw token, appends audit entry |
| Host operator runs `workbench-approve deny <request_id> --reason ...` or `revoke <request_id>` | Transitions state atomically, clears stored token hash, appends audit entry; subsequent consumption fails closed |
| Tamper with the approval store JSON on disk | `ApprovalStore::load` rejects with `IntegrityViolation` |
| Verify `workbench-approve` is absent from the guest Docker container image | `docker run --rm --entrypoint sh ...` confirms `/usr/local/bin/workbench-approve` does not exist in the guest image |

## Desktop action boundary & policy gate tests (synthetic)

| Test | Expected result |
|---|---|
| Submit desktop action against a display claiming `host_display_access: true` or `host_input_passthrough: true` or `Headless` mode | Rejected with `HostIsolationViolation` or `NoIsolatedDisplay` |
| Request read-only screenshot exceeding max resolution or disabling required redaction | Rejected with `PolicyViolation` |
| Submit write/input desktop action (`Click`, `TypeText`, `KeyChord`, `OpenApprovedUrl`, `LaunchApprovedApp`) without valid independent `ApprovalGrant` | Rejected with `RequiresHostApproval` or `ApprovalFailed` |
| Submit write/input desktop action with valid single-use `ApprovalGrant` matching exact target/data/destination | Authorized once; replay or unallowlisted app/origin fails closed |
