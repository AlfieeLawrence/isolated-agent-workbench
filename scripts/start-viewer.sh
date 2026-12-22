#!/usr/bin/env sh
set -eu

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

if [ ! -f .env ]; then
  printf '%s\n' 'Missing .env. Run scripts/setup.sh first.' >&2
  exit 1
fi

mkdir -p guest-box/workspace
cargo build --locked --release --bin workbench-viewer
exec ./target/release/workbench-viewer
