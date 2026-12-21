#!/bin/bash
# macOS-side orchestrator for the full local self-test.
# Runs the three existing self-test entry points SERIALLY:
#   1. Fedora 36 ARM64 VM  (oc-fedora-selftest.sh via prlctl)
#   2. Windows 11 VM       (oc-windows-selftest.bat via prlctl)
#   3. macOS host          (oc-macos-selftest.sh, native)
# Only one VM runs at a time; each VM is stopped after its step finishes
# (success or failure). Usage:
#   ./oc-selftest.sh [fedora] [windows] [macos]
# With no args all three run in the order above. RUSTUP_TOOLCHAIN is
# passed through to the macOS host script (default nightly there).
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SKILL_DIR="$ROOT/agents/skills/oc-selftest-macos"
# Inside the Fedora guest the Mac home dir is shared at /media/psf/Home.
if [[ "$ROOT" == "$HOME"/* ]]; then
    VM_ROOT="/media/psf/Home/${ROOT#"$HOME"/}"
else
    VM_ROOT="$ROOT"
fi
FEDORA_VM="Fedora 36 ARM64"
WINDOWS_VM="Windows 11"
# Windows guest path of oc-windows-selftest.bat (Z: = \\Mac\Home = $HOME).
WIN_BAT="Z:\\$(echo "${ROOT#"$HOME"/}" | sed 's|/|\\|g')\\agents\\skills\\oc-selftest-macos\\oc-windows-selftest.bat"
VM_WAIT_SECS=300   # max wait for a VM to become exec-able after start
STOP_WAIT_SECS=120 # max wait for prlctl stop before --kill

FAILED=0
SELECTED=("$@")
[ ${#SELECTED[@]} -eq 0 ] && SELECTED=(fedora windows macos)

log() { echo; echo "########## $* ##########"; }

# Wait until `prlctl exec <vm> <probe...>` succeeds; the guest OS / user
# session may still be booting right after `prlctl start`.
wait_vm_ready() { # <vm> <probe args...>
    local vm="$1"; shift
    local elapsed=0
    until prlctl exec "$vm" "$@" >/dev/null 2>&1; do
        if prlctl list -i "$vm" 2>/dev/null | grep -q 'State: running'; then
            :
        else
            echo "VM $vm is not running; aborting wait" >&2
            return 1
        fi
        sleep 5
        elapsed=$((elapsed + 5))
        if [ "$elapsed" -ge "$VM_WAIT_SECS" ]; then
            echo "VM $vm did not become ready within ${VM_WAIT_SECS}s" >&2
            return 1
        fi
    done
}

stop_vm() { # <vm>
    local vm="$1"
    if ! prlctl list -i "$vm" 2>/dev/null | grep -q 'State: running'; then
        return 0
    fi
    echo "Stopping $vm ..."
    prlctl stop "$vm" >/dev/null 2>&1 || true
    local elapsed=0
    while prlctl list -i "$vm" 2>/dev/null | grep -q 'State: running'; do
        sleep 5
        elapsed=$((elapsed + 5))
        if [ "$elapsed" -ge "$STOP_WAIT_SECS" ]; then
            echo "$vm did not stop in ${STOP_WAIT_SECS}s, killing"
            prlctl stop "$vm" --kill >/dev/null 2>&1 || true
            break
        fi
    done
}

run_fedora() {
    log "Fedora VM ($FEDORA_VM)"
    prlctl start "$FEDORA_VM" || return 1
    # Probe through the same su - parallels path the test uses.
    if ! wait_vm_ready "$FEDORA_VM" "su - parallels -c true"; then
        stop_vm "$FEDORA_VM"; return 1
    fi
    prlctl exec "$FEDORA_VM" \
        "su - parallels -c 'bash $VM_ROOT/agents/skills/oc-selftest-macos/oc-fedora-selftest.sh'"
    local rc=$?
    stop_vm "$FEDORA_VM"
    return $rc
}

run_windows() {
    log "Windows VM ($WINDOWS_VM)"
    prlctl start "$WINDOWS_VM" || return 1
    # Z: is a per-session network mapping — `ver` succeeding only proves
    # cmd.exe runs, not that the share (and the user session) is ready.
    # Probe for the .bat itself so we wait until the path actually exists.
    if ! wait_vm_ready "$WINDOWS_VM" --current-user \
        "C:\Windows\System32\cmd.exe" "/c" \
        "if exist $WIN_BAT (exit 0) else (exit /b 1)"; then
        stop_vm "$WINDOWS_VM"; return 1
    fi
    prlctl exec "$WINDOWS_VM" --current-user \
        "C:\Windows\System32\cmd.exe" "/c" "$WIN_BAT"
    local rc=$?
    stop_vm "$WINDOWS_VM"
    return $rc
}

run_macos() {
    log "macOS host"
    "$SKILL_DIR/oc-macos-selftest.sh"
}

TS="$(date +@%Y%m%d-%H%M%S)"
mkdir -p "$ROOT/log"
SUMMARY_LOG="$ROOT/log/oc-selftest-summary${TS}.log"
: > "$SUMMARY_LOG"

for step in "${SELECTED[@]}"; do
    case "$step" in
        fedora)  run_fedora  ;; 
        windows) run_windows ;;
        macos)   run_macos   ;;
        *) echo "unknown step: $step (want fedora|windows|macos)" >&2; exit 2 ;;
    esac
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
