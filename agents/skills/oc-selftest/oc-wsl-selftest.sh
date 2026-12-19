#!/usr/bin/env bash
# open-coroutine WSL self-test — this dev machine only (Windows + WSL2 Fedora).
#
# What it does:
#   1. Syncs the workspace source dirs from the Windows checkout on /mnt/c
#      into ~/oc (target/ is kept for incremental rebuilds).
#   2. Runs the repo's real CI scripts: ci.sh then ci-preemptive.sh, with
#      PROJECT_DIR=~/oc and TARGET auto-detected from `uname -m`.
#
# Output goes to BOTH the console (live) and per-phase logs inside the
# Windows checkout's log/ dir (via /mnt/c — same dir as the Windows matrix):
#   log/oc-wsl-ci@<ts>.log            — sync + ci.sh
#   log/oc-wsl-ci-preemptive@<ts>.log — ci-preemptive.sh
# via tee.
# Invoked by oc-selftest.bat through `tr -d '\r' | bash`, so CRLF line
# endings in this file are tolerated — but keep edits LF-clean anyway.

set -uo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

# Repo root resolution order:
#   1. OC_SRC env — set by oc-selftest.bat (repo root already in /mnt/... form,
#      produced by wslpath). Required when this script is fed via stdin
#      (`tr -d '\r' | bash`), where BASH_SOURCE is unavailable.
#   2. Script location — <repo>/agents/skills/oc-selftest/oc-wsl-selftest.sh
#      is always three levels below the repo root.
# A Windows-style path (C:\...) is normalized through wslpath -u.
if [ -n "${OC_SRC:-}" ]; then
    SRC="$OC_SRC"
elif [ -n "${BASH_SOURCE[0]:-}" ]; then
    SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
else
    echo "OC_SRC not set and script location unknown (stdin) — pass OC_SRC=<repo root>" >&2
    exit 2
fi
case "$SRC" in
    /*) ;;
    *)  SRC="$(wslpath -u "$SRC")" ;;
esac
SRC="${SRC%/}"

DEST="$HOME/oc"
TS="$(date +@%Y%m%d-%H%M%S)"
LOG_CI="$SRC/log/oc-wsl-ci$TS.log"
LOG_PRE="$SRC/log/oc-wsl-ci-preemptive$TS.log"

mkdir -p "$DEST" "$SRC/log"

# Sync/status lines belong to the first phase's log.
note() { echo "$@" | tee -a "$LOG_CI"; }

# run_phase <ci-script-name> <logfile>: stream the script's output to both
# console and logfile. The Windows checkout is CRLF (core.autocrlf); strip
# \r before sh sees it. Returns the script's exit code.
run_phase() {
    local name="$1" log="$2" rc
    echo "===== $name TARGET=$TARGET $(date '+%F %T') =====" | tee -a "$log"
    tr -d '\r' < "$SRC/.github/workflows/$name" | sh 2>&1 | tee -a "$log"
    rc=${PIPESTATUS[1]}
    if [ "$rc" -ne 0 ]; then
        echo "$name FAILED (rc=$rc) — see $log" >&2
        return "$rc"
    fi
}

run_all() {
    note "===== sync $(date '+%F %T') ====="
    for d in core hook open-coroutine macros .cargo; do
        rm -rf "$DEST/$d"
        cp -r "$SRC/$d" "$DEST/$d"
    done
    cp "$SRC/Cargo.toml" "$SRC/Cargo.lock" "$DEST/"
    note "===== sync done ====="

    case "$(uname -m)" in
        x86_64)  TARGET=x86_64-unknown-linux-gnu ;;
        aarch64) TARGET=aarch64-unknown-linux-gnu ;;
        *)       TARGET="$(uname -m)-unknown-linux-gnu" ;;
    esac

    export PROJECT_DIR="$DEST" TARGET CROSS=0 OS=linux
    export RUST_TEST_THREADS=1 RUST_BACKTRACE=1

    run_phase ci.sh "$LOG_CI" || return 1
    run_phase ci-preemptive.sh "$LOG_PRE" || return 1

    echo "ALL DONE (wsl) — logs: $LOG_CI ; $LOG_PRE"
}

run_all
exit $?
