#!/bin/bash
# macOS native self-test: replicate ci.sh + ci-preemptive.sh for
# aarch64-apple-darwin (x86_64-apple-darwin/Rosetta only runs ci.sh —
# preemptive is skipped there per BUGS.md B11).
set -u
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
export RUST_TEST_THREADS=1 RUST_BACKTRACE=1
LOG="${TMPDIR:-/tmp}/oc-macos-selftest.log"
: > "$LOG"

for pkg in core open-coroutine; do
  cd "$ROOT/$pkg" || exit 1
  for feat in ci preemptive,ci; do
    for mode in debug release; do
      rel=""
      [ "$mode" = release ] && rel="--release"
      echo "===== $pkg features=$feat mode=$mode =====" | tee -a "$LOG"
      if cargo +nightly test --features "$feat" $rel >>"$LOG" 2>&1; then
        echo "PASS $pkg $feat $mode" | tee -a "$LOG"
      else
        echo "FAIL $pkg $feat $mode" | tee -a "$LOG"
      fi
    done
  done
done
echo "ALL DONE" | tee -a "$LOG"
