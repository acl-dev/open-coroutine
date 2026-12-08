#!/bin/bash
# Fedora VM self-test inner script — run as parallels user.
# Runs the real ci.sh + ci-preemptive.sh for aarch64-unknown-linux-gnu
# (CROSS=0: native arch, unlike CI's x86_64 ubuntu runners which cross).
# ci.sh only runs io_uring rows on x86_64-linux, so the io_uring rows
# below are extra aarch64 coverage on top of CI parity.
set -u
ROOT=/media/psf/Home/Desktop/projects/open-coroutine
export CARGO_TARGET_DIR=/home/parallels/oc-target
export CROSS=0 TARGET=aarch64-unknown-linux-gnu OS=linux PROJECT_DIR="$ROOT"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
LOG=/home/parallels/oc-fedora-selftest.log
FAILED=0
: > "$LOG"

step() { # step <label> <cmd...>
  echo "===== $1 =====" >> "$LOG"
  shift
  if "$@" >> "$LOG" 2>&1; then
    echo "PASS $1" >> "$LOG"
  else
    echo "FAIL $1" >> "$LOG"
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
      echo "===== $pkg --no-default-features --features $feat $rel =====" >> "$LOG"
      # shellcheck disable=SC2086
      if cargo test --no-default-features --features "$feat" $rel >> "$LOG" 2>&1; then
        echo "PASS $pkg $feat $rel" >> "$LOG"
      else
        echo "FAIL $pkg $feat $rel" >> "$LOG"
        FAILED=1
      fi
    done
  done
done

if [ "$FAILED" -ne 0 ]; then
  echo "ALL DONE (with failures)" >> "$LOG"
  exit 1
fi
echo "ALL DONE" >> "$LOG"
