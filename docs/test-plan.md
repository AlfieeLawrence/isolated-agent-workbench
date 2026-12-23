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

- Provider calls to a real local model server or a real hosted account. Tested instead: a stand-in OpenAI-compatible server on this computer, and https://example.com, which answered HTTP 405.

- The viewer on macOS. It has been compiled for Apple silicon but not run there.
- The guest image on Apple silicon.
- Each AI client. The tests use a plain MCP client. Auggie, Cursor, and GitHub Copilot in VS Code each need one run through the README test list.
- A VM boundary. There is no VM adapter.
- An independent security review.

## Verification gate checks on 23 December 2026

Windows 11, Docker Desktop, x86-64, after commit 4c08b72.

### Dependency and image scans

| Scan | Result |
|---|---|
| `cargo audit` 0.23.0 (RustSec advisory database, 1689 advisories) on `Cargo.lock` | No vulnerabilities, before and after the TLS change below |
| `cargo deny` 0.22.3 `check advisories bans sources` | Advisories, bans, and sources ok. Warnings only for 10 duplicated crate versions |
| osv-scanner 2.8.1 on `Cargo.lock` | No issues found |
| Trivy 0.77.0 on `Cargo.lock` | 0 vulnerabilities |
| Trivy 0.77.0 on the guest image `isolated-agent-workbench-guest:base` (Debian 12.15, 351 packages) | 1000 findings: 4 critical, 165 high, 418 medium, 362 low, 51 unknown. None has a fix available in Debian 12: 690 affected, 270 fix deferred, 40 will not fix. `apt list --upgradable` inside the image listed nothing. No secrets found |
| Trivy 0.77.0 on `isolated-agent-workbench-guest:apps` (guest with the `sl` package installed) | 1003 findings, same picture, none with a fix available |
| Trivy 0.77.0 on the older `isolated-agent-workbench-workbench` and `guest-status` images, and on `debian:bookworm-slim` | 213 findings each, the same as the plain Debian base |
| osv-scanner 2.8.1 on the guest image | 461 Debian advisories across 138 packages, plus 20 for the Debian `python3-urllib3` package. None has a fix available |

The critical findings are CVE-2026-58016 (glib), CVE-2025-7458 (sqlite), CVE-2026-6653 (libxml2), and CVE-2023-45853 (zlib). Debian has not published fixes for them in bookworm. Moving to a newer Debian release, or removing packages the desktop does not need, is left for later. The Rust code had no known vulnerabilities, so nothing was upgraded for the scans.

### Network egress

Packets were captured with tcpdump 4.99.6 in a netshoot container attached to the network of the guest or the egress proxy.

| Case | Result |
|---|---|
| Internet off. `curl` to https and http sites, 1.1.1.1, 169.254.169.254, and the Docker host DNS address, a DNS lookup, a UDP packet to 8.8.8.8, `web_read`, `terminal_run`, and opening the browser | 6876 packets, all on the guest's loopback interface. None left on the guest's network interface. Lookups went only to Docker's internal resolver on 127.0.0.11, which answered ServFail. `curl` by IP failed at once with "Couldn't connect" |
| Internet on, through the viewer | The guest connected only to the proxy at 172.22.0.2 port 3128. The proxy connected out on port 443 to www.wikipedia.org, www.rust-lang.org, rust-lang.org, and Firefox's own settings service (firefox.settings.services.mozilla.com and its CDN). The proxy refused 169.254.169.254 and 192.168.1.1. `curl` run directly in the guest, without the proxy settings the terminal uses, could not resolve names |
| Provider call to a local stand-in server on 127.0.0.1:18434 | The stand-in received one POST to `/v1/chat/completions`, with no key. The viewer made no outside connection. The guest sent nothing beyond loopback |
| Provider call to a hosted address, `https://example.com/v1`, with a dummy key | The Windows viewer connected to example.com on port 443 (Cloudflare IPv6 address 2606:4700:10::6814:179a), and example.com answered HTTP 405. The guest sent nothing beyond loopback |
| Provider calls switched off | The call was refused and nothing was sent |

Before this check, hosted provider calls could never connect. `reqwest` was built without a TLS feature, so every https call failed at once with "the provider could not be reached". Adding the `native-tls` feature fixed it. On Windows it uses the system's TLS and certificate store.

### Addresses the guest browser opened with `desktop_open`

`desktop_open` accepts browser addresses that `web_read` refuses, such as private, metadata, and local addresses. Each tab was checked on screen:

| Address | What the browser showed |
|---|---|
| http://169.254.169.254/latest/meta-data/ | The proxy's refusal: "Isolated workbench: that address is not on the public internet" |
| http://192.168.1.1/ | The same refusal from the proxy |
| http://127.0.0.1:43172/v1/state (guest control service) | `{"error":"unauthorized"}`. No token and no state |
| http://localhost/ and http://127.0.0.1/ | "Unable to connect" |
| http://egress:3128/ | "Unable to find the proxy server" |
| http://example.com:22/ | Blocked by Firefox: "This address is restricted" |
| http://host.docker.internal/ | The tab had crashed, so it was not seen. The guest has no route to that name |

The capture showed the browser sending the metadata and router requests to the proxy, which blocked them. Nothing connected to those addresses directly. Some tabs crashed during this check. The cause was not found, and the guest had no out-of-memory events.

### MCP stdio fuzzing

About 200 messages were sent to `workbench-mcp` through `docker exec -i`: malformed and truncated JSON, invalid UTF-8, bare values, wrong `jsonrpc` versions, bad ids (object, array, null, float, huge, negative, 1 MB string), batches, unknown methods, wrong parameter types, unknown fields, `__proto__`, NUL bytes, nesting 2000 deep, calls before initialize, lines of 1 MB to 64 MB, and host paths and local addresses in every path or URL argument.

- No crash, and no reply contained a host path or the control token. Lines over 16 MB were refused with "Invalid request", and the server kept working.
- Malformed JSON, invalid UTF-8, and nesting that is too deep get no reply. The server ignores them, as the MCP Rust SDK does on purpose, and keeps working.
- Host paths, `..` traversal, drive letters, UNC paths, and `file:` addresses were refused. Names such as `%2e%2e`, `~`, and `․․` became ordinary folder names inside the guest box, not escapes.
- A message without its final line break is not a stall. The server waits for the line break, as the protocol requires. The next request becomes part of that unfinished line, so it gets no answer, and the request after that is answered normally. No change was made.
- `desktop_open` accepts browser addresses that `web_read` refuses, as listed above. Nothing was loaded from them.

### Windows viewer actions

The Windows viewer built with the TLS fix started, with no new Smart App Control block. Its own HTTP endpoints were called the way its page calls them:

| Action | Result |
|---|---|
| Save snapshot `gate-check` | Saved in 4.2 s |
| Stop | Guest exited in 2.1 s |
| Start | Guest running in 2.8 s |
| Restore snapshot | Done in 4.3 s |
| Install app `sl` | Done in 15 s. `/usr/games/sl` was present in the guest |
| Remove app `sl` | Done in 4.2 s. `sl` was gone |
| Delete snapshot | Done, and the snapshot volume was removed |

### Checks after the TLS fix

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | Clean |
| `cargo clippy --locked --all-targets` | No warnings |
| `cargo test --locked`, in a Linux container | 75 passed |
| `node tests/e2e/guest.mjs` | 115 of 115 passed |
| `tests/ui/run.sh` | 46 passed, 0 failed on the second run. The first run failed 3 "Asks first" card checks, which passed on the rerun |

## Audit fixes on 23 December 2026

A code, docs, and test sweep after the gate checks, on the same Windows PC.

| Finding | Fix and result |
|---|---|
| After several Stop/Start cycles, Firefox opened on "Open Firefox in Troubleshoot Mode?" or a "Restore Session" page, because Stop ends the guest without letting Firefox shut down | Before a new browser starts, `wb-browser` clears the crash count and the saved session of the last run. Sign-ins, cookies, and settings stay. Four Stop/Start cycles in a row each opened "Guest browser" normally, with no prompt |
| `desktop_open` reported "opened" while the browser was stuck on such a prompt | `desktop_open` now checks the window list and returns an error when the browser is stuck on "Troubleshoot Mode", "Restore Session", or "Close Firefox". Checked with a "Close Firefox" dialog on screen: the call returned the error. Once the dialog was closed, it returned "opened" again |
| `desktop_open` accepted private, metadata, and local addresses that `web_read` refuses | `desktop_open` now refuses them, and ports other than 80 and 443, before the browser opens anything. Pages served inside the guest on localhost stay allowed. In the running guest, 192.168.1.1, 169.254.169.254, host.docker.internal, [::1], 2130706433, 10.0.0.1, and example.com:22 were refused, and google.com and example.com opened |
| The "Asks first" viewer page checks failed now and then (4 of 6 runs in one set) | The card answered just before stayed on screen until the next state update, so the test read the old card and could not find "Don't allow" on it. The viewer now removes a card as soon as its answer is accepted, and the test waits for the card of the new request. 6 of 6 runs passed 46 of 46 |
| Project creation failed with "limit exceeded: at most 24 projects" while `guest-box/projects` was empty | The guest control service loads saved projects once and kept them in memory, so project folders deleted from outside still counted toward the limit until the guest restarted. Each project call now forgets projects whose folder or `project.json` is gone. Checked: with 24 projects in memory, deleting their folders from outside left 0 known projects, and a new project could be created |
| `docs/mcp-contract.md` did not list `privacy_status` and `voice_transcribe` | Added |

| Check after the fixes | Result |
|---|---|
| `cargo fmt --all -- --check` | Clean |
| `cargo clippy --locked --all-targets -- -D warnings` | No warnings |
| `cargo test --locked`, in a Linux container | 77 passed, including the new browser address and deleted project tests |
| `node tests/e2e/guest.mjs` | 115 of 115 passed |
| `tests/ui/run.sh`, 6 runs | 46 of 46 passed in every run |
| Google in the guest browser, Internet on | Loaded Google's cookie consent page. `curl` through the proxy got HTTP 200, and the proxy logged www.google.com as allowed |
| Google in the guest browser, Internet off | "Unable to find the proxy server". `curl` could not resolve the proxy. Internet was left off |

Some Firefox tabs crashed during the earlier address check. They did not crash again in these runs, and no crash reports are saved in the guest profile, so the cause is still not known.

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
