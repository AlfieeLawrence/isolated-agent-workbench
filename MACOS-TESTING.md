# macOS deployed testing

These steps test the read-only MCP tools from the Auggie CLI on macOS with Docker Desktop. They use the branch `cursor/phase2-readonly-mcp-tools-7b5f`, which adds `desktop_status`, `desktop_observe`, `project_create`, and `project_status` to the existing `workbench_status` and `workbench_capabilities`.

This is a test of the read-only surface only. `desktop_observe` reports that nothing is available because no guest desktop exists yet. Projects created with `project_create` are kept in memory and disappear when the MCP server stops. Write, desktop-input, and host-file tools are not enabled. Docker container mode shares the host kernel and is not a VM boundary.

## Requirements

- Docker Desktop, running. Check with `docker compose version`.
- Git, with access to this repository.

## 1. Get the branch

Clone the repository if it is not on the Mac yet, then check out the branch:

```sh
git clone https://github.com/AlfieeLawrence/isolated-agent-workbench.git
cd isolated-agent-workbench
git checkout cursor/phase2-readonly-mcp-tools-7b5f
```

If you already have a copy, run `git fetch origin` before the checkout.

## 2. Create the token file

Only if there is no `.env` file yet:

```sh
sh ./scripts/setup.sh
```

The script creates an ignored `.env` file with a random token and does not print it. If `.env` already exists, leave it alone. Never commit or print it.

## 3. Build the image

```sh
docker compose build workbench
```

## 4. Add the server to Auggie

Add this to the Auggie MCP settings. Replace `/absolute/path/to/isolated-agent-workbench` with the folder's real path; run `pwd` in the folder to see it.

```json
{
  "mcpServers": {
    "isolated-agent-workbench": {
      "command": "docker",
      "args": [
        "compose",
        "--project-directory", "/absolute/path/to/isolated-agent-workbench",
        "--env-file", "/absolute/path/to/isolated-agent-workbench/.env",
        "run", "--rm", "--no-deps", "-T", "workbench"
      ]
    }
  }
}
```

## 5. Reload and check

Reload the MCP servers in Auggie, then ask it to:

- call `workbench_status` and check that `host_access` is `none`;
- call `workbench_capabilities` and check that only the six read-only tools are enabled;
- call `desktop_status` and keep the `session_id` it returns;
- call `desktop_observe` with that `session_id` and check that `available` is false and `frame` is null;
- call `project_create` with that `session_id` and the `project_name` `demo-site`;
- call `project_status` with the `workspace_id` that comes back;
- call `project_create` with a path such as `/Users/alfie/site` and check that it is rejected.

On a managed work Mac, managed Augment settings can block MCP servers you add yourself. If the server does not appear after the reload, that is the likely cause.

See [Prototype setup](docs/prototype-setup.md) for the Windows steps and other clients.
