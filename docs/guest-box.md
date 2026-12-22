# Guest box

The guest box is the only host folder the workbench guest can reach.

## Where it is

| Side | Path |
|---|---|
| Host folder | `guest-box/` in this repository |
| Guest path | `/home/guest/box` |
| Guest workspace | `/home/guest/box/workspace` |

The host folder is created by the setup script or by starting the viewer. It is gitignored except for `guest-box/README.txt`. Keep it separate from your live project files, home folder, Desktop, Documents, and browser profiles.

## What the guest can do

Inside `/home/guest/box` and `/home/guest/box/workspace`, the guest can read, write, create, and delete freely. That is the guest's testing box.

The guest cannot reach:

- the host home folder
- host browser profiles
- host keychains or credential stores
- host live project files
- any other host path

The guest sees only the mounted box, not the host path that backs it.

## How to put files in and get results out

1. Copy the files you want the guest to test into `guest-box/` or `guest-box/workspace/` on the host.
2. Use the guest desktop, or later an approved guest tool, to work on those copies.
3. Copy results back out of `guest-box/` yourself when you want them.

The guest never receives a path into the rest of the host. File import and export stay deliberate host-side copies into and out of this folder.

## Downloads and network

Guest network access is off by default (`network_mode: none`). The guest cannot download from the internet until you explicitly enable network access.

To allow downloads into the guest box, set `WORKBENCH_GUEST_ALLOW_NETWORK=1` before starting the viewer. That applies `compose.network.yaml`, which gives the session outbound network and still publishes no host ports. Turn it off again by stopping the session and starting the viewer without that variable.

Do not enable guest network access unless you intend the guest to download or reach remote sites.

## Clients

The same box is used no matter which MCP client is connected. The workbench does not give Auggie, Cursor, GitHub Copilot, or any other client a different folder or a wider host view.
