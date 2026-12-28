#!/bin/bash
# macOS-side Fedora VM self-test driver — run directly on the macOS host.
# Starts "Fedora 36 ARM64" via prlctl, pipes the guest-side test script
# (the heredoc at the bottom of this file) through `prlctl exec` stdin
# into the parallels user's `bash -s`, then stops the VM again. No file
# is written into the VM or the shared folder.
#
# The guest script runs the real ci.sh + ci-preemptive.sh for
# aarch64-unknown-linux-gnu (CROSS=0: native arch, unlike CI's x86_64
# ubuntu runners which cross). ci.sh only runs completion_io rows on
# x86_64-linux, so the completion_io rows are extra aarch64 coverage on top
# of CI parity.
#
# RUSTUP_TOOLCHAIN and ROUNDS (ci*.sh test repeat count, default 1) are
# forwarded into the guest when set (the guest script defaults to stable
# / 1 round). Usage:
#   ./oc-fedora-selftest.sh
#   RUSTUP_TOOLCHAIN=nightly ./oc-fedora-selftest.sh
#   ROUNDS=20 ./oc-fedora-selftest.sh
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
# Inside the Fedora guest the Mac home dir is shared at /media/psf/Home.
if [[ "$ROOT" == "$HOME"/* ]]; then
    VM_ROOT="/media/psf/Home/${ROOT#"$HOME"/}"
else
    VM_ROOT="$ROOT"
fi
FEDORA_VM="Fedora 36 ARM64"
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

log "Fedora VM ($FEDORA_VM)"
prlctl start "$FEDORA_VM" || exit 1
# Probe through the same su - parallels path the test uses.
if ! wait_vm_ready "$FEDORA_VM" "su - parallels -c true"; then
    stop_vm "$FEDORA_VM"; exit 1
fi
# su - resets the environment, so RUSTUP_TOOLCHAIN must be injected into
# the command string itself when the caller set it. The heredoc below
# is the guest script: prlctl exec forwards our stdin to the guest, so
# `bash -s` reads it directly. $0 is not a real path when read from a
# pipe, so the repo root (the prl_fs share path) is passed as argv[1].
TOOLCHAIN_PREFIX=""
[ -n "${RUSTUP_TOOLCHAIN:-}" ] && TOOLCHAIN_PREFIX="RUSTUP_TOOLCHAIN=$RUSTUP_TOOLCHAIN "
# ROUNDS does not cross prlctl either — inject it like the toolchain, but
# only digits are allowed into the guest command string.
ROUND_PREFIX=""
if [[ "${ROUNDS:-}" =~ ^[0-9]+$ ]] && [ "${ROUNDS}" -ge 1 ]; then
    ROUND_PREFIX="ROUNDS=$ROUNDS "
fi
prlctl exec "$FEDORA_VM" \
    "su - parallels -c '${TOOLCHAIN_PREFIX}${ROUND_PREFIX}bash -s -- \"$VM_ROOT\"'" <<'GUEST_EOF'
#!/bin/bash
# Fedora VM self-test inner script — fed to `bash -s` via prlctl exec
# stdin by oc-fedora-selftest.sh (macOS driver). Repo root arrives as $1.
set -uo pipefail
ROOT="${1:?repo root arg required}"
export CARGO_TARGET_DIR=/home/parallels/oc-target
export CROSS=0 TARGET=aarch64-unknown-linux-gnu OS=linux PROJECT_DIR="$ROOT"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
# The completion_io rows below run `cargo test` directly (not through ci*.sh),
# so these must be set here too: pool tests share a process-global task
# queue and fail when run in parallel.
export RUST_TEST_THREADS=1
export RUST_BACKTRACE=1
# Test-round repeat count injected by the host driver (default 1).
export ROUNDS="${ROUNDS:-1}"
[ "$ROUNDS" -ge 1 ] 2>/dev/null || ROUNDS=1
# ci.sh only puts $PROJECT_DIR/target/*/deps on the loader path, but
# CARGO_TARGET_DIR redirects artifacts to oc-target — doctest binaries
# run from a temp dir and would not find libopen_coroutine_hook.so.
# ci.sh prepends its own dirs and preserves this suffix.
export LD_LIBRARY_PATH="$CARGO_TARGET_DIR/$TARGET/debug/deps:$CARGO_TARGET_DIR/$TARGET/release/deps:$CARGO_TARGET_DIR/debug/deps:$CARGO_TARGET_DIR/release/deps:${LD_LIBRARY_PATH:-}"
# Log into the repo's gitignored log/ dir via the prl_fs share (same
# convention as the Windows dev machine) instead of $HOME.
mkdir -p "$ROOT/log"
TS="$(date +@%Y%m%d-%H%M%S)"
# One log per phase, same convention as the Windows dev machine
# (oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log) and the macOS
# host script — no "selftest" in the name.
LOG_CI="$ROOT/log/oc-fedora-ci$TS.log"
LOG_PRE="$ROOT/log/oc-fedora-ci-preemptive$TS.log"
FAILED=0
: > "$LOG_CI"
: > "$LOG_PRE"

step() { # step <label> <logfile> <cmd...>
  local label="$1" log="$2" rc
  shift 2
  echo "===== $label =====" | tee -a "$log"
  "$@" 2>&1 | tee -a "$log"
  rc=${PIPESTATUS[0]}
  if [ "$rc" -eq 0 ]; then
    echo "PASS $label" | tee -a "$log"
  else
    echo "FAIL $label (rc=$rc)" | tee -a "$log"
    FAILED=1
  fi
}

step ci.sh "$LOG_CI" sh "$ROOT/.github/workflows/ci.sh" "$ROUNDS"
step ci-preemptive.sh "$LOG_PRE" sh "$ROOT/.github/workflows/ci-preemptive.sh" "$ROUNDS"

# Extra completion_io coverage (ci.sh gates these on x86_64-linux only)
for pkg in core open-coroutine; do
  cd "$ROOT/$pkg" || exit 1
  for spec in \
    "completion_io,ci|" \
    "completion_io,preemptive,ci|"; do
    feat="${spec%%|*}"
    case "$feat" in
      *preemptive*) log="$LOG_PRE" ;;
      *) log="$LOG_CI" ;;
    esac
    for mode in debug release; do
      rel=""
      [ "$mode" = release ] && rel="--release"
      row_failed=0
      for round in $(seq 1 "$ROUNDS"); do
        echo "===== round $round/$ROUNDS $pkg $feat $rel =====" | tee -a "$log"
        # shellcheck disable=SC2086
        cargo test --no-default-features --features "$feat" $rel 2>&1 | tee -a "$log"
        rc=${PIPESTATUS[0]}
        [ "$rc" -ne 0 ] && row_failed=1
      done
      if [ "$row_failed" -eq 0 ]; then
        echo "PASS $pkg $feat $rel" | tee -a "$log"
      else
        echo "FAIL $pkg $feat $rel" | tee -a "$log"
        FAILED=1
      fi
    done
  done
done

echo "Logs: $LOG_CI ; $LOG_PRE"
if [ "$FAILED" -ne 0 ]; then
  echo "ALL DONE (with failures)"
  exit 1
fi
echo "ALL DONE"
GUEST_EOF
rc=$?
stop_vm "$FEDORA_VM"
exit $rc
