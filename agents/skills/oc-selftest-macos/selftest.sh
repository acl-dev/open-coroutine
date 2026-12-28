#!/bin/bash
# macOS-side orchestrator for the full local self-test.
# Runs the three environment self-test entry points SERIALLY — each is a
# standalone script in this directory, runnable on its own:
#   1. macOS host          (oc-macos-selftest.sh, native)
#   2. Fedora 36 ARM64 VM  (oc-fedora-selftest.sh, prlctl driver)
#   3. Windows 11 VM       (oc-windows-selftest.sh, prlctl driver -> .bat)
# Only one VM runs at a time; each driver stops its VM when done
# (success or failure). Usage:
#   ./selftest.sh [macos] [fedora] [windows]
# With no args all three run in the order above. RUSTUP_TOOLCHAIN and
# ROUNDS (ci*.sh test repeat count, default 1) are passed through to the
# macOS host and Fedora scripts; the Windows driver forwards ROUNDS into
# the guest itself.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SKILL_DIR="$ROOT/agents/skills/oc-selftest-macos"

FAILED=0
SELECTED=("$@")
[ ${#SELECTED[@]} -eq 0 ] && SELECTED=(macos fedora windows)

TS="$(date +@%Y%m%d-%H%M%S)"
mkdir -p "$ROOT/log"
SUMMARY_LOG="$ROOT/log/oc-selftest-summary${TS}.log"
: > "$SUMMARY_LOG"

for step in "${SELECTED[@]}"; do
    case "$step" in
        macos|fedora|windows) ;;
        *) echo "unknown step: $step (want macos|fedora|windows)" >&2; exit 2 ;;
    esac
    echo
    echo "########## $step ##########"
    "$SKILL_DIR/oc-$step-selftest.sh"
    rc=$?
    if [ "$rc" -eq 0 ]; then
        echo "[$step] success" | tee -a "$SUMMARY_LOG"
    else
        echo "[$step] fail (exit=$rc)" | tee -a "$SUMMARY_LOG"
    fi
    [ "$rc" -ne 0 ] && FAILED=1
done

echo
if [ "$FAILED" -ne 0 ]; then
    echo "ALL DONE (with failures) — summary: $SUMMARY_LOG"
    exit 1
fi
echo "ALL DONE — summary: $SUMMARY_LOG"
