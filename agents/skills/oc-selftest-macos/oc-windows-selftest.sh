#!/bin/bash
# macOS-side Windows VM self-test driver — run directly on the macOS host.
# Starts "Windows 11" via prlctl, runs oc-windows-selftest.bat inside the
# guest (the Windows guest has no sh, so the guest entry stays a .bat
# which calls .github/workflows/ci.bat + ci-preemptive.bat), then stops
# the VM again.
#
# The guest path of the repository is NOT hardcoded: drive letters and SMB
# share names differ per machine, and the macOS SMB share of the home
# directory may be switched off entirely (it used to be mapped to Z:).
# The driver probes the candidates of guest_root_candidates() and uses the
# first one that holds the guest entry point; when none is reachable the
# workspace is copied into the guest and the copy is used instead.
#
# Env knobs:
#   OC_WIN_MODE=auto|share|copy  auto (default) = shared path first, copy as
#                                 fallback; share = shared paths only (fail
#                                 when none works); copy = copy only
#   OC_WIN_ROOT=<guest path>      explicit guest repository root (skip probing)
#   OC_SMB_HOST=<ip|name>         host address of the macOS SMB share
#                                 (default 10.211.55.2 — this host's address
#                                 in the Parallels shared network)
#   OC_WIN_SMOKE=1                smoke mode: verify the guest repository
#                                 root, cargo and the resolved toolchain
#                                 instead of running the CI matrix
#   ROUNDS=N                      repeat every ci*.bat test row N times
#                                 (default 1; forwarded as `set "ROUNDS=N"`
#                                 on the guest command line)
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
WINDOWS_VM="Windows 11"
VM_WAIT_SECS="${OC_WIN_WAIT_SECS:-300}"   # max wait for a VM to become exec-able after start
STOP_WAIT_SECS=120 # max wait for prlctl stop before --kill
HOST_IP="${OC_SMB_HOST:-10.211.55.2}"
MODE="${OC_WIN_MODE:-auto}"
# Guest entry point relative to the repository root (guest path separators).
GUEST_ENTRY='agents\skills\oc-selftest-macos\oc-windows-selftest.bat'
# Everything the guest needs when the workspace is copied in: the four
# workspace members (open-coroutine/build.rs reaches ../hook and ../core),
# the manifests, the cargo config and the two Windows CI scripts.
COPY_PATHS=(
    core
    hook
    open-coroutine
    macros
    .cargo
    Cargo.toml
    Cargo.lock
    README.md
    .github/workflows/ci.bat
    .github/workflows/ci-preemptive.bat
    agents/skills/oc-selftest-macos/oc-windows-selftest.bat
)

log() { echo; echo "########## $* ##########"; }

# Run a command line inside the guest's cmd.exe (logged-in user session).
guest_cmd() { # <cmd line>
    prlctl exec "$WINDOWS_VM" --current-user \
        "C:\Windows\System32\cmd.exe" "/c" "$1"
}

# True when the guest command exits with 0.
guest_ok() { # <cmd line>
    guest_cmd "$1" >/dev/null 2>&1
}

vm_running() {
    prlctl list -i "$WINDOWS_VM" 2>/dev/null | grep -q 'State: running'
}

# Dump the guest's network mappings — the usual suspect when no candidate
# path can be reached.
dump_guest_network() {
    echo "--- guest: net use ---" >&2
    guest_cmd "net use" >&2
    echo "--- guest: net view ---" >&2
    guest_cmd "net view" >&2
}

# Wait until cmd.exe answers in the guest; the guest OS / user session may
# still be booting right after `prlctl start`.
wait_guest_ready() {
    local elapsed=0
    until guest_ok "echo oc-ready"; do
        if ! vm_running; then
            echo "VM $WINDOWS_VM is not running; aborting wait" >&2
            return 1
        fi
        sleep 5
        elapsed=$((elapsed + 5))
        if [ "$elapsed" -ge "$VM_WAIT_SECS" ]; then
            echo "guest cmd.exe did not answer within ${VM_WAIT_SECS}s" >&2
            dump_guest_network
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

# Candidate guest paths of the repository root, most preferred first:
#   1. explicit override
#   2. Y:<repo>          - Parallels shared folder, drive letter mapping
#   3. \\Mac\Home\<repo> - the same share as UNC path (no SMB involved)
#   4. Z:<repo>          - legacy SMB mapping, kept for older setups
#   5. \\<host>\projects\<repo> - macOS SMB share of Desktop/projects
# The Parallels share (2/3) is the one the Fedora driver uses as well
# (/media/psf/Home), so the Windows run needs no macOS File Sharing.
guest_root_candidates() {
    local rel repo_dir
    repo_dir="$(basename "$ROOT")"
    if [ -n "${OC_WIN_ROOT:-}" ]; then
        echo "$OC_WIN_ROOT"
    fi
    if [ "${ROOT#"$HOME"/}" != "$ROOT" ]; then
        rel="$(echo "${ROOT#"$HOME"/}" | sed 's|/|\\|g')"
        echo "Y:\\$rel"
        echo "\\\\Mac\\Home\\$rel"
        echo "Z:\\$rel"
    fi
    echo "\\\\$HOST_IP\\projects\\$repo_dir"
}

# Find the guest path that holds the guest entry point. The Parallels
# drive mapping only appears after the user session logged in, so the
# candidates are re-probed until the wait budget runs out.
detect_guest_root() {
    local elapsed=0 candidate
    while :; do
        echo "probing guest paths ..." >&2
        while IFS= read -r candidate; do
            [ -n "$candidate" ] || continue
            if guest_ok "if exist \"$candidate\\$GUEST_ENTRY\" (exit 0) else (exit /b 1)"; then
                echo "$candidate"
                return 0
            fi
        done <<< "$(guest_root_candidates)"
        sleep 5
        elapsed=$((elapsed + 5))
        if [ "$elapsed" -ge "$VM_WAIT_SECS" ]; then
            return 1
        fi
    done
}

# The guest's user profile (C:\Users\<name>) — used as the landing place
# of the copied workspace.
guest_user_profile() {
    guest_cmd "echo %USERPROFILE%" | tr -d '\r\n'
}

# Decode a base64 payload arriving on the `prlctl exec` stdin channel into
# <file>; prints the number of decoded bytes.
guest_write_b64() { # <file>
    prlctl exec "$WINDOWS_VM" --current-user \
        "C:\Windows\System32\cmd.exe" "/c" \
        "powershell -NoProfile -Command \"[IO.File]::WriteAllBytes('$1',[Convert]::FromBase64String([Console]::In.ReadToEnd()))\""
}

# Print <file> as base64 (byte exact, no console code page mangling).
guest_read_b64() { # <file>
    prlctl exec "$WINDOWS_VM" --current-user \
        "C:\Windows\System32\cmd.exe" "/c" \
        "powershell -NoProfile -Command \"[Convert]::ToBase64String([IO.File]::ReadAllBytes('$1'))\""
}

# Size of a guest file in bytes (empty when it does not exist).
guest_file_size() { # <file>
    guest_cmd "for %I in (\"$1\") do @echo %~zI" | tr -d '\r\n'
}

# Copy the workspace into the guest and return the guest path of the copy
# in COPY_DEST. The tarball is base64-encoded and piped through the
# `prlctl exec` stdin channel, so no share (SMB or Parallels) is needed.
copy_workspace_to_guest() {
    local tmp tarball size profile dest payload
    tmp="$(mktemp -d)"
    tarball="$tmp/oc-src.tar.gz"
    if ! tar -czf "$tarball" --exclude='*.DS_Store' -C "$ROOT" "${COPY_PATHS[@]}"; then
        rm -rf "$tmp"
        return 1
    fi
    size="$(stat -f%z "$tarball")"
    profile="$(guest_user_profile)"
    if [ -z "$profile" ]; then
        echo "cannot resolve the guest user profile" >&2
        rm -rf "$tmp"
        return 1
    fi
    payload="$profile\\oc-src.tar.gz"
    dest="$profile\\oc-selftest"
    echo "copying workspace ($size bytes) into the guest ..."
    if ! base64 < "$tarball" | tr -d '\r\n' | guest_write_b64 "$payload"; then
        echo "transfer failed" >&2
        rm -rf "$tmp"
        return 1
    fi
    if [ "$(guest_file_size "$payload")" != "$size" ]; then
        echo "transferred file size mismatch in the guest" >&2
        rm -rf "$tmp"
        return 1
    fi
    guest_cmd "if exist \"$dest\" rmdir /s /q \"$dest\"" >/dev/null 2>&1
    if ! guest_cmd "mkdir \"$dest\" && tar -xf \"$payload\" -C \"$dest\" && del /q \"$payload\""; then
        echo "extracting the workspace copy failed" >&2
        rm -rf "$tmp"
        return 1
    fi
    rm -rf "$tmp"
    COPY_DEST="$dest"
    return 0
}

# Copy the guest's CI logs back into the repository's log/ directory — only
# needed for the copy mode, a shared path writes them there directly.
fetch_guest_logs() { # <guest log dir>
    local dir="$1" name path
    mkdir -p "$ROOT/log"
    while IFS= read -r name; do
        [ -n "$name" ] || continue
        # `dir /b` prints bare names, but be tolerant of full paths.
        case "$name" in
            *\\*) path="$name" ;;
            *)   path="$dir\\$name" ;;
        esac
        if guest_read_b64 "$path" | tr -d '\r\n' | base64 -d > "$ROOT/log/$name"; then
            echo "fetched log/$name"
        else
            rm -f "$ROOT/log/$name"
            echo "fetching log/$name failed" >&2
        fi
    done <<< "$(guest_cmd "dir /b \"$dir\\oc-windows-ci*.log\"")"
}

log "Windows VM ($WINDOWS_VM)"
prlctl start "$WINDOWS_VM" || exit 1
if ! wait_guest_ready; then
    stop_vm "$WINDOWS_VM"; exit 1
fi

GUEST_ROOT=""
COPY_DEST=""
if [ "$MODE" != "copy" ]; then
    GUEST_ROOT="$(detect_guest_root)"
    if [ -z "$GUEST_ROOT" ]; then
        if [ "$MODE" = "share" ]; then
            echo "no shared path reachable in the guest; tried:" >&2
            guest_root_candidates >&2
            dump_guest_network
            stop_vm "$WINDOWS_VM"; exit 1
        fi
        echo "no shared path reachable in the guest — copying the workspace instead"
    else
        echo "guest repository root: $GUEST_ROOT"
    fi
fi

if [ -z "$GUEST_ROOT" ]; then
    if ! copy_workspace_to_guest; then
        stop_vm "$WINDOWS_VM"; exit 1
    fi
    GUEST_ROOT="$COPY_DEST"
    echo "guest repository root: $GUEST_ROOT (copied into the guest)"
fi

GUEST_BAT="$GUEST_ROOT\\$GUEST_ENTRY"
# Same pin as the guest entry .bat: the guest's rustup override is
# directory-scoped and its default toolchain is nightly.
GUEST_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable-x86_64-pc-windows-msvc}"
# ROUNDS (test repeat count) crosses prlctl as a `set` prefix on the guest
# command line; only digits are allowed into it.
GUEST_ROUNDS=""
if [[ "${ROUNDS:-}" =~ ^[0-9]+$ ]] && [ "${ROUNDS}" -ge 1 ]; then
    GUEST_ROUNDS="set \"ROUNDS=$ROUNDS\" && "
fi
if [ "${OC_WIN_SMOKE:-0}" = "1" ]; then
    # Smoke mode: prove the guest root is usable and which toolchain cargo
    # resolves there — the matrix itself takes hours under emulation.
    GUEST_CMD="set \"RUSTUP_TOOLCHAIN=$GUEST_TOOLCHAIN\" && pushd \"$GUEST_ROOT\" && cd /d core && cargo --version && rustup show active-toolchain && dir /b ..\\.github\\workflows"
else
    GUEST_CMD="${GUEST_ROUNDS}set \"RUSTUP_TOOLCHAIN=$GUEST_TOOLCHAIN\" && call \"$GUEST_BAT\""
fi
guest_cmd "$GUEST_CMD"
rc=$?
if [ -n "$COPY_DEST" ]; then
    fetch_guest_logs "$COPY_DEST\\log"
fi
stop_vm "$WINDOWS_VM"
exit $rc
