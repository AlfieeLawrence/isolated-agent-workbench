#!/usr/bin/env sh
set -eu

repo_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
env_path="$repo_root/.env"

if [ -e "$env_path" ]; then
  printf '%s\n' '.env already exists. Remove it intentionally before creating a replacement token.' >&2
  exit 1
fi

token=$(od -An -N48 -tx1 /dev/urandom | tr -d ' \n')
umask 077
printf 'WORKBENCH_GUEST_TOKEN=%s\n' "$token" > "$env_path"
mkdir -p "$repo_root/guest-box/workspace"
printf '%s\n' 'Created ignored .env with a random guest token. The token was not printed.'
printf '%s\n' 'Guest box folder: guest-box/  Guest path: /home/guest/box'
