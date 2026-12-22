#!/bin/bash
# macOS-side Windows VM self-test driver — run directly on the macOS host.
# Starts "Windows 11" via prlctl, runs oc-windows-selftest.bat inside the
# guest (the Windows guest has no sh, so the guest entry stays a .bat
# which calls .github/workflows/ci.bat + ci-preemptive.bat), then stops
# the VM again.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
# Windows guest path of oc-windows-selftest.bat (Z: = \\Mac\Home = $HOME).
WIN_BAT="Z:\\$(echo "${ROOT#"$HOME"/}" | sed 's|/|\\|g')\\agents\\skills\\oc-selftest-macos\\oc-windows-selftest.bat"
WINDOWS_VM="Windows 11"
VM_WAIT_SECS=300   # max wait for a VM to become exec-able after start
STOP_WAIT_SECS=120 # max wait for prlctl stop before --kill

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

log "Windows VM ($WINDOWS_VM)"
prlctl start "$WINDOWS_VM" || exit 1
# Z: is a per-session network mapping — `ver` succeeding only proves
# cmd.exe runs, not that the share (and the user session) is ready.
# Probe for the .bat itself so we wait until the path actually exists.
if ! wait_vm_ready "$WINDOWS_VM" --current-user \
    "C:\Windows\System32\cmd.exe" "/c" \
    "if exist $WIN_BAT (exit 0) else (exit /b 1)"; then
    stop_vm "$WINDOWS_VM"; exit 1
fi
prlctl exec "$WINDOWS_VM" --current-user \
    "C:\Windows\System32\cmd.exe" "/c" "$WIN_BAT"
rc=$?
stop_vm "$WINDOWS_VM"
exit $rc
