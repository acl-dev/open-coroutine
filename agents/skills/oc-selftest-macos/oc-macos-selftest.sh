#!/bin/bash
# macOS native self-test: run the real CI scripts for aarch64-apple-darwin.
# Toolchain: respects RUSTUP_TOOLCHAIN (default: nightly, matching previous
# behavior); set RUSTUP_TOOLCHAIN=stable to test stable instead.
# Both scripts always run (full matrix even on failure); exit code reflects
# whether anything failed.
set -u
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-nightly}"
export CROSS=0 TARGET=aarch64-apple-darwin OS=macos PROJECT_DIR="$ROOT"
LOG="${TMPDIR:-/tmp}/oc-macos-selftest.log"
FAILED=0
: > "$LOG"

for s in ci.sh ci-preemptive.sh; do
  echo "===== $s (toolchain: $RUSTUP_TOOLCHAIN) =====" | tee -a "$LOG"
  if sh "$ROOT/.github/workflows/$s" >>"$LOG" 2>&1; then
    echo "PASS $s" | tee -a "$LOG"
  else
    echo "FAIL $s" | tee -a "$LOG"
    FAILED=1
  fi
done

if [ "$FAILED" -ne 0 ]; then
  echo "ALL DONE (with failures)" | tee -a "$LOG"
  exit 1
fi
echo "ALL DONE" | tee -a "$LOG"
