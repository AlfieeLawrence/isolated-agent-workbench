# Feature comparison

This comparison is based on the repositories' published README and security/architecture descriptions, checked on 2026-12-19. It is not a source-code audit or a claim that every published feature works in every environment. Version/platform maturity claims can change.

## Freefall and DeskDive

| Capability | Freefall | DeskDive | Design implication |
|---|---|---|---|
| Main purpose | Voice + screen agent that plans and acts on a desktop | Cross-platform native desktop-control agent with CLI/TUI and resident daemon | Share core observe/plan/act concepts, keep client and platform adapters independent |
| Platform | Current README: macOS app; Windows/Linux preview | Current README: Windows, macOS, Linux X11 and Wayland | Guest-only Linux can start with X11; add Wayland only after its permission/confirmation behavior is proven |
| Voice | Push-to-talk, partial transcript, optional live duplex; local Whisper transcription mode | Voice and text sessions; role-based Speech provider | Voice should be opt-in, local transcription should be supported, and audio egress must be disclosed separately |
| Screen capture | Continuous, changed-frame streaming, timestamp/downscale, private app mode | Low-latency capture; optional local recording; excludes its own HUD | Make observation demand-driven, mask sensitive regions, and keep recording disabled by default |
| Interaction modes | Dry-run, Background, Drive, Guide | CLI/TUI sessions; local safety confirmation and physical takeover | Preserve dry-run and a non-actioning guide mode; add an explicit execution state and separate stop channel |
| Model routing | Planner + decision model, broad providers including local/self-hosted; README also describes Codex CLI use | Five roles: Speech, Brain, Decide, Motor, Verify; local/cloud providers | Use swappable, typed roles; route secrets/data only to approved providers |
| Safety | Safety gate; confirmation for send/delete/payment/credential actions; double-Escape stop; user input can pause | Physical takeover, instant stop, local confirmation that MCP/synthetic events cannot approve | The most important property to retain is an out-of-band confirmation and emergency stop that MCP cannot forge |
| MCP | Stdio and token-authenticated loopback HTTP; observe/task/status/act/decide/stop/mode tools | Stdio integration for coding agents; observe/act/annotate/status/resume/stop; additional CLI/ACP features | Keep an allowlisted high-level MCP surface; provide stdio locally and authenticated HTTP only where required |
| Operations | Brain server, dry-run/demo, replay/bench, event timing logs | Resident single-writer daemon, JSON CLI, local ACP uplinks, session/history/memory/usage commands | Keep diagnostics and session records, but persist only metadata by default and isolate recordings/artifacts |

### Overlap

Both provide computer observation and control, multiple model choices, text/voice workflows, safety-gated actions, and MCP access. Both can support a local or self-hosted model. A local model helps limit provider disclosure, but only if all other network paths are also controlled.

### Freefall features worth preserving

- Changed-frame streaming and a typed fast decision lane beside the planner.
- Guide mode that explains/points without acting, and Background mode that does not commandeer the user's pointer.
- Partial speech recognition and opt-in full-duplex voice.
- Local Whisper option, instant deterministic commands, replay/latency data, and a simple offline demo.
- Clear disclosure before the first hosted frame and a private/sensitive capture mode.

### DeskDive features worth preserving

- A resident single-writer daemon and platform-adapter architecture.
- Separate Speech/Brain/Decide/Motor/Verify roles and a provider-independent router.
- A local confirmation gate external MCP callers cannot approve, plus immediate stop/physical takeover.
- Linux Wayland as a supported platform target, with conservative fail-closed behavior when input origin cannot be proved.
- JSON-oriented diagnostics, session/history/usage operations, optional recording, and local ACP integrations.

## Craft Anything

Craft Anything is a different product category: its published workflow is **Study → Build → Check → Ready**. The README describes evidence-based inspection of websites, apps, games, files and code, a coding agent building a separate project, then checks and iteration. It advertises a 320-tool CLI/MCP engine, broad reverse-engineering formats, a deep mode using Ghidra when installed, game engines, and optional generated images/3D assets. Its own README labels the project early alpha and marks some build/provider/app-game checks as partial. Treat the tool count as a published claim, not a completeness target.

### Craft Anything features to adapt

- Evidence-producing inspection that can run without an AI model.
- A durable project record with requirements, target, status, history, evidence, generated app, checks, and open questions.
- A separate output workspace rather than overwriting the inspected target by default.
- Automated visual/behavioral comparison, responsive checks, test feedback, and iterative refinement.
- A clear user-facing checkpoint when a product decision is missing or an action changes scope.
- Tools available over both CLI and MCP so multiple clients can drive the same project workflow.

### What not to clone wholesale

Do not target all 320 tools or every reverse-engineering format in the first build. Start with controlled browser inspection and new web projects, then add app/game modules based on need and threat review. Do not build a general shell/file MCP tool. A new project is always generated in a fresh sandbox workspace unless the user explicitly selects an existing project for edit.

## Source and license notes

- [Freefall repository](https://github.com/walidboulanouar/freefall) identifies an MIT license and documents voice/screen, mode, provider, and MCP behavior.
- [DeskDive repository](https://github.com/lymvista/DeskDive) lists MIT OR Apache-2.0 and documents its daemon, confirmation, takeover, platform, and MCP design.
- [Craft Anything repository](https://github.com/storytold/craft-anything) lists Apache-2.0 and MIT and documents the Study/Build/Check workflow, MCP/CLI tools, engine scope, and alpha status.

If code or assets are reused later, follow the selected license, preserve its notices, and inventory all transitive dependencies. This comparison itself does not copy repository code or assets.
