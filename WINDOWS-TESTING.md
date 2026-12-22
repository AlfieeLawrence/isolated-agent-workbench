# Windows testing

These steps start the guest desktop and localhost viewer on Windows with Docker Desktop, then connect any local stdio MCP client.

Docker container mode shares the host kernel. It is a development boundary, not a VM boundary.

## Requirements

- Docker Desktop, running. Check with `docker compose version`.
- Rust 1.88 or later, plus the Visual Studio Build Tools **Desktop development with C++** workload if you build the host viewer locally.
- Git.

## 1. Get the branch

```powershell
git clone https://github.com/AlfieeLawrence/isolated-agent-workbench.git
cd isolated-agent-workbench
git checkout cursor/phase1-guest-desktop-viewer-e3f2
```

If you already have a copy, run `git fetch origin` before the checkout.

## 2. Create the token file and guest box

Only if there is no `.env` file yet:

```powershell
.\scripts\setup.ps1
```

The script creates an ignored `.env` file with a random token and does not print it. It also creates `guest-box\workspace`. Never commit or print the token or the viewer URL file.

## 3. Build the image

```powershell
docker compose build workbench-session
```

## 4. Start the viewer

```powershell
.\scripts\start-viewer.ps1
```

The viewer binds only to `127.0.0.1`. It writes the localhost URL to the ignored file `.workbench-viewer-url` and does not print the token. Open the URL from that file in the browser.

URL format: `http://127.0.0.1:43173/?token=<per-run-secret>`

The page shows the guest desktop, recent MCP tool calls, session and project status, and capability state. Click the desktop image, then type or scroll. That input goes only to the guest. Use **Stop guest session** to end the guest independently of the AI client.

## 5. Put files in the guest box

Copy test files into `guest-box\` on the host. The guest sees them at `/home/guest/box`. Copy results back out of `guest-box\` when you want them. See [Guest box](docs/guest-box.md).

Guest network access stays off unless you set `WORKBENCH_GUEST_ALLOW_NETWORK=1` before starting the viewer.

## 6. Connect an MCP client

Start the viewer first so the guest session is running. Then add the same stdio command to the client you use. See [Prototype setup](docs/prototype-setup.md) for Auggie, Cursor, and GitHub Copilot in VS Code.

Ask the client to call `workbench_status`, `desktop_status`, and `project_create`. The viewer should show those tool calls. MCP write and desktop-action tools stay disabled.
