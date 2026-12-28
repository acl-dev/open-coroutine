#!/bin/bash
# macOS native self-test: run the real CI scripts for aarch64-apple-darwin.
# Toolchain: respects RUSTUP_TOOLCHAIN (default: stable — nightly is
# only for chasing clippy differences); set RUSTUP_TOOLCHAIN=nightly
# to test nightly instead. ROUNDS=N repeats every test row N times
# (env is inherited by ci.sh / ci-preemptive.sh).
# Both scripts always run (full matrix even on failure); exit code reflects
# whether anything failed.
# Logs (repo root log/, one file per phase — same convention as the
# Windows dev machine's oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log):
#   oc-macos-ci@*.log / oc-macos-ci-preemptive@*.log
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
export CROSS=0 TARGET=aarch64-apple-darwin OS=macos PROJECT_DIR="$ROOT"
TS="$(date +@%Y%m%d-%H%M%S)"
LOG_DIR="$ROOT/log"
mkdir -p "$LOG_DIR"
LOG_CI="$LOG_DIR/oc-macos-ci$TS.log"
LOG_PRE="$LOG_DIR/oc-macos-ci-preemptive$TS.log"
FAILED=0
: > "$LOG_CI"
: > "$LOG_PRE"

# run_phase <ci-script-name> <logfile>: stream the script's output to both
# console and logfile. Returns the script's exit code.
run_phase() {
    local name="$1" log="$2" rc
    echo "===== $name (toolchain: $RUSTUP_TOOLCHAIN) =====" | tee -a "$log"
    sh "$ROOT/.github/workflows/$name" 2>&1 | tee -a "$log"
    rc=${PIPESTATUS[0]}
    if [ "$rc" -ne 0 ]; then
        echo "$name FAILED (rc=$rc) — see $log" >&2
        return "$rc"
    fi
}

run_phase ci.sh "$LOG_CI" || FAILED=1
run_phase ci-preemptive.sh "$LOG_PRE" || FAILED=1

echo "Logs: $LOG_CI ; $LOG_PRE"
if [ "$FAILED" -ne 0 ]; then
    echo "ALL DONE (with failures)"
    exit 1
fi
echo "ALL DONE"
