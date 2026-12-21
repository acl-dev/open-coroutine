#!/bin/bash
# macOS native self-test: run the real CI scripts for aarch64-apple-darwin.
# Toolchain: respects RUSTUP_TOOLCHAIN (default: nightly, matching previous
# behavior); set RUSTUP_TOOLCHAIN=stable to test stable instead.
# Both scripts always run (full matrix even on failure); exit code reflects
# whether anything failed.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-nightly}"
export CROSS=0 TARGET=aarch64-apple-darwin OS=macos PROJECT_DIR="$ROOT"
TS="$(date +@%Y%m%d-%H%M%S)"
# Logs live in the repo's gitignored log/ dir (same convention as the
# Windows dev machine), not TMPDIR — they survive reboots for review.
LOG_DIR="$ROOT/log"
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/oc-macos-selftest${TS}.log"
FAILED=0
: > "$LOG"

echo "Log: $LOG" | tee -a "$LOG"
for s in ci.sh ci-preemptive.sh; do
  echo "===== $s (toolchain: $RUSTUP_TOOLCHAIN) =====" | tee -a "$LOG"
  sh "$ROOT/.github/workflows/$s" 2>&1 | tee -a "$LOG"
  rc=${PIPESTATUS[0]}
  if [ "$rc" -eq 0 ]; then
    echo "PASS $s" | tee -a "$LOG"
  else
    echo "FAIL $s (rc=$rc)" | tee -a "$LOG"
    FAILED=1
  fi
done

if [ "$FAILED" -ne 0 ]; then
  echo "ALL DONE (with failures) — log: $LOG" | tee -a "$LOG"
  exit 1
fi
echo "ALL DONE — log: $LOG" | tee -a "$LOG"
