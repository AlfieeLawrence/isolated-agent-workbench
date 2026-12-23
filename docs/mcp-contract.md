# MCP contract

## Tools

Every tool acts only in the guest. The server is `workbench-mcp` inside the guest container, over stdio. It passes each call to the guest control service, which applies the rules below. The schemas are flat and refuse unknown fields.

| Tool | Purpose | Rule |
|---|---|---|
| `workbench_status` | Whether the guest is ready, and whether Internet is on | Always allowed |
| `workbench_capabilities` | Tools, installed apps, and what needs the person | Always allowed |
| `desktop_status` | Session, AI mode, and whether the screen is hidden | Always allowed |
| `desktop_observe` | Picture of the guest screen, open windows, and an `observation_id` | Refused while hidden |
| `desktop_execute` | Up to 20 clicks, keys, and other actions, or a dry run | Acts. Needs an unused observation, and stops if the screen has changed at that point |
| `desktop_open` | Open an app, a web address, or a guest-box path | Acts |
| `desktop_stop` | Pause AI control | Always allowed. Only the person can resume |
| `terminal_read` | Text of the shared terminal | Refused while hidden |
| `terminal_run`, `terminal_keys` | Use the shared terminal | Acts |
| `files_list`, `files_read` | Guest-box files | Refused while hidden |
| `files_write` | Write a guest-box file | Acts |
| `web_read` | Text, structure, and optional picture of a page, in a throwaway browser | Acts. Needs Internet for public sites |
| `approval_request`, `approval_status` | Ask for Internet or an app, and see the answer | Asking changes nothing |
| `project_create`, `project_status` | Start a project, and see its evidence, decisions, and checks | Creating acts |
| `project_inspect` | Study a page, or save the person's brief, as evidence | Acts. A new site needs the person's approval |
| `project_decision` | Record a question and the person's answer | Acts. An open blocking question stops the build |
| `project_build` | Write project files | Acts. Needs evidence first |
| `project_check` | Test the output and return pictures | Acts |
| `project_export` | Put a zip in `guest-box/exports` | Acts |
| `privacy_status` | Which model the person says their AI client uses, where tool results go, and which guest data the person allows the AI to receive | Always allowed. Changes nothing |
| `voice_transcribe` | Text of a WAV recording in `guest-box/voice`, made by local speech-to-text inside the guest | Acts. The recording is deleted afterwards unless `keep_audio` is true |

"Acts" means the call is refused while the AI is paused or the screen is hidden, waits while the person is typing or clicking, and needs a click for each call in **Asks first** mode.

No tool can approve a request, resume after a pause, switch Internet on, install an app, or name a path on the person's computer.

## Approvals

The viewer shows the exact content of a request. An approval is bound to a digest of that content, works once, and expires after 10 minutes. The viewer checks the digest again before it acts, and records Internet and app approvals in `.workbench-approvals.json`.

## Schema and policy requirements

- Reject free-form instructions as sole authorization. Parse task intent into typed fields: `session_id`, `workspace_id`, `target_id`, `mode`, `action`, and bounds.
- Use opaque IDs and per-session ownership checks. Do not accept arbitrary filesystem paths, raw coordinates without a resolved target, arbitrary URLs, or destination strings for high-risk actions.
- Constrain output size, screenshot resolution, number of frames, tool duration, action count, and retry count.
- Return provenance on observations and checks: source, time, guest/session, and whether a statement is observed or inferred.
- Use MCP progress/status for long jobs. A stop request cancels the job and is not treated as an ordinary queued operation.
- Keep versioned tool schemas. Changes that expand permissions require a renewed review in each MCP client.

## Client transport

- **Any local stdio MCP client**, including Auggie, Cursor, and GitHub Copilot in VS Code: start the viewer first, then run `docker exec -i isolated-workbench-guest /usr/local/bin/workbench-mcp`. The workbench behavior and isolation guarantees are the same for every such client.
- **ChatGPT web:** requires a remote HTTPS MCP endpoint or OpenAI Secure MCP Tunnel for a private local server; it does not directly reach a local listener. Current plan and workspace admin policies determine whether a custom server can be connected.
- Any client that cannot launch a local stdio MCP command cannot use this prototype as-is.
- Do not store credentials in committed client MCP JSON. Use environment/secret interpolation supported by that client or a short-lived credential helper.
