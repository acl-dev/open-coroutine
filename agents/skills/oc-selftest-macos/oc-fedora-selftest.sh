#!/bin/bash
# Fedora VM self-test inner script — run as parallels user.
# Replicates ci.sh + ci-preemptive.sh; io_uring rows are extra coverage
# (CI only runs them on x86_64-linux, this VM is aarch64).
set -u
ROOT=/media/psf/Home/Desktop/projects/open-coroutine
export CARGO_TARGET_DIR=/home/parallels/oc-target
export RUST_TEST_THREADS=1 RUST_BACKTRACE=1
LOG=/home/parallels/oc-fedora-selftest.log
: > "$LOG"

for pkg in core open-coroutine; do
  cd "$ROOT/$pkg" || exit 1
  # spec = "<features>|<extra args>"
  for spec in \
    "ci|" \
    "preemptive,ci|" \
    "io_uring,ci|--no-default-features" \
    "io_uring,preemptive,ci|--no-default-features"; do
    feat="${spec%%|*}"
    extra="${spec##*|}"
    for mode in debug release; do
      rel=""
      [ "$mode" = release ] && rel="--release"
      echo "===== $pkg features=$feat extra=[$extra] mode=$mode =====" >> "$LOG"
      # shellcheck disable=SC2086
      if cargo test --features "$feat" $extra $rel >> "$LOG" 2>&1; then
        echo "PASS $pkg $feat $extra $mode" >> "$LOG"
      else
        echo "FAIL $pkg $feat $extra $mode" >> "$LOG"
      fi
    done
  done
done
echo "ALL DONE" >> "$LOG"
