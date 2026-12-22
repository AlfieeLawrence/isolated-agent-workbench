# Phased build plan

## Phase 0 — confirm deployment constraints

**Status:** host scope and clients are known: isolated Linux guest on a Windows or macOS host; Augment, Cursor, and ChatGPT via MCP. The implementation uses a Docker status-service prototype while retaining a VM as the target boundary for arbitrary app installation and testing. The VM hypervisor adapters and host-file picker remain undecided.

Choose the guest host, Docker versus VM, approved model providers, permitted egress, file import/export needs, and client transport. Establish a test environment with synthetic data only.

## Phase 1 — isolated guest and lifecycle

**Status:** the authenticated, loopback-only, no-egress status service is implemented as a Rust Docker prototype, and the Rust `GuestProvider` interface (`src/provider.rs`) with VM-vs-Docker trust-boundary enforcement is implemented and verified with synthetic tests. Real VM hypervisor adapters, a guest desktop, an independent stop UI, and an app installer are not yet implemented.

- Start one disposable Linux guest desktop with a fixed, unprivileged user.
- Provide a separate viewer surface and independent stop control.
- Verify the guest has no host display, home directory, keychain, browser profile, device, or Docker socket access.
- Provide snapshot/reset and resource limits.

## Phase 2 — read-only MCP

**Status:** `workbench_status`, `workbench_capabilities`, `desktop_status`, `desktop_observe`, `project_create`, and `project_status` are implemented over stdio with the official Rust MCP SDK (`rmcp`). Session and workspace IDs are opaque, tool inputs use deny-unknown-fields schemas, outputs are size-limited, calls are time-limited, and responses include audit metadata. `desktop_observe` fails closed because no guest display is attached. `project_create` stores in-memory records only and rejects host paths. Automated stdio smoke tests (`tests/mcp_smoke.rs`) and unit tests cover the new tools. Client configurations are documented but have not been exercised in Augment, Cursor, or ChatGPT. Write actions remain disabled.

- Implement `desktop_status`, `desktop_observe`, `project_create`, and `project_status`.
- Add session/workspace IDs, JSON schemas, size/time limits, audit metadata, and safe error handling.
- Connect Augment and Cursor locally using the selected transport. Do not enable write actions yet.

## Phase 3 — controlled desktop actions

**Status:** the separate host-side approval core (src/approval.rs) and exact-item staged host file broker (src/broker.rs) are implemented and verified with synthetic tests. An interactive host approval UI, desktop adapter, and MCP action tools are not yet implemented.

- Add typed planning and dry-run, then scoped reversible guest actions.
- Add independent host/user approval for sensitive actions and robust stop/release behavior.
- Test prompt injection, malicious page content, stale screenshots, invalid targets, replay, timeouts, and interleaved tasks.

## Phase 4 — providers and privacy modes

- Add one local provider and one approved hosted provider first.
- Add provider/data disclosure, deny-egress behavior, per-task provider policy, credential injection, and deletion controls.
- Add voice only after audio retention and provider handling are clear; begin with local speech-to-text.

## Phase 5 — Craft workflow for websites

**Status:** the evidence-backed Study -> Build -> Check state machine (src/craft.rs) with target/output separation, asset provenance checks, and approval gating is implemented and verified with synthetic tests. Live browser study and project build runners in a guest VM are not yet implemented.

- Implement evidence-backed study of allowed websites, new-project creation, build orchestration in an isolated project workspace, and screenshot/route checks at representative widths.
- Keep inspected target separate from output, record design/behavior gaps, and ask for missing product decisions.
- Do not attempt to reproduce private or copyrighted sites without user rights/authorization; focus on the user's own or approved target and original assets.

## Phase 6 — additional project modules

Add supported file, native-app, game, protocol, or reverse-engineering modules one at a time. Each module gets its own threat model, dependency inventory, allowed inputs, tool schema, and tests. Ghidra/other heavy tools are optional guest dependencies, not host installations.

## Verification gate

Before any real account or company project: build the images from pinned sources; scan dependencies and images; inspect actual network egress; test the VM/container boundary; fuzz MCP schemas; test approval bypass and emergency stop; test cleanup/retention; run independent security review; then evaluate each supported MCP client. The output must state exactly what was tested and where provider data can travel.
