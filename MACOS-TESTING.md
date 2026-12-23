# macOS testing

Follow [Setup and testing](README.md#setup-and-testing) in the README. These points matter only on a Mac:

- The viewer needs Rust and the Xcode Command Line Tools, because a Mac program can't be built inside Docker.
- The guest runs as an Apple silicon Linux container on an Apple silicon Mac.
- Cmd+C, Cmd+V, and other Cmd shortcuts reach the guest as Ctrl shortcuts.
- A managed work Mac can block MCP servers you add yourself. If the server does not appear after a reload, that is the likely cause.
