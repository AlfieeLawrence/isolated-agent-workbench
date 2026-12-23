#!/bin/sh
# Runs inside a throwaway container of the guest image. BIN holds a Linux release
# build of workbench-viewer, guest-agent, and guest-session. From the repository:
#   docker run --rm --network none --user 10001:10001 --shm-size 256m \
#     --tmpfs /work:mode=1777,size=600m -v "$PWD/target/release:/bin-under-test:ro" \
#     -e BIN=/bin-under-test -v "$PWD/tests/ui:/ui:ro" -v "$PWD/tmp:/shots" \
#     --entrypoint sh isolated-agent-workbench-guest:base /ui/run.sh
set -eu
export DISPLAY=:99 HOME=/home/guest WORKBENCH_BROWSER=0 WORKBENCH_BOX_ROOT=/work/guest-box
export WORKBENCH_RUN_DIR=/work WORKBENCH_DESKTOP_MODE=xvfb WORKBENCH_HELPER=in-process
export WORKBENCH_GUEST_TOKEN=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
mkdir -p /work/guest-box/workspace && cd /work
"$BIN/guest-session" >/dev/null 2>&1 &
sleep 4
"$BIN/guest-agent" >/dev/null 2>&1 &
sleep 1
WORKBENCH_VIEWER_GUEST_URL=http://127.0.0.1:43172 "$BIN/workbench-viewer" >/dev/null 2>&1 &
sleep 2
exec python3 /ui/viewer.py
