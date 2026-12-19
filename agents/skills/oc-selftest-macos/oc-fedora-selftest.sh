#!/bin/bash
# Fedora VM self-test inner script — run as parallels user.
# Runs the real ci.sh + ci-preemptive.sh for aarch64-unknown-linux-gnu
# (CROSS=0: native arch, unlike CI's x86_64 ubuntu runners which cross).
# ci.sh only runs io_uring rows on x86_64-linux, so the io_uring rows
# below are extra aarch64 coverage on top of CI parity.
set -uo pipefail
ROOT=/media/psf/Home/Desktop/projects/open-coroutine
export CARGO_TARGET_DIR=/home/parallels/oc-target
export CROSS=0 TARGET=aarch64-unknown-linux-gnu OS=linux PROJECT_DIR="$ROOT"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
TS="$(date +@%Y%m%d-%H%M%S)"
LOG="/home/parallels/oc-fedora-selftest${TS}.log"
FAILED=0
: > "$LOG"

echo "Log: $LOG" | tee -a "$LOG"

step() { # step <label> <cmd...>
  local label="$1" rc
  shift
  echo "===== $label =====" | tee -a "$LOG"
  "$@" 2>&1 | tee -a "$LOG"
  rc=${PIPESTATUS[0]}
  if [ "$rc" -eq 0 ]; then
    echo "PASS $label" | tee -a "$LOG"
  else
    echo "FAIL $label (rc=$rc)" | tee -a "$LOG"
    FAILED=1
  fi
}

step ci.sh sh "$ROOT/.github/workflows/ci.sh"
step ci-preemptive.sh sh "$ROOT/.github/workflows/ci-preemptive.sh"

# Extra io_uring coverage (ci.sh gates these on x86_64-linux only)
for pkg in core open-coroutine; do
  cd "$ROOT/$pkg" || exit 1
  for spec in \
    "io_uring,ci|" \
    "io_uring,preemptive,ci|"; do
    feat="${spec%%|*}"
    for mode in debug release; do
      rel=""
      [ "$mode" = release ] && rel="--release"
      echo "===== $pkg --no-default-features --features $feat $rel =====" | tee -a "$LOG"
      # shellcheck disable=SC2086
      cargo test --no-default-features --features "$feat" $rel 2>&1 | tee -a "$LOG"
      rc=${PIPESTATUS[0]}
      if [ "$rc" -eq 0 ]; then
        echo "PASS $pkg $feat $rel" | tee -a "$LOG"
      else
        echo "FAIL $pkg $feat $rel (rc=$rc)" | tee -a "$LOG"
        FAILED=1
      fi
    done
  done
done

if [ "$FAILED" -ne 0 ]; then
  echo "ALL DONE (with failures) — log: $LOG" | tee -a "$LOG"
  exit 1
fi
echo "ALL DONE — log: $LOG" | tee -a "$LOG"
