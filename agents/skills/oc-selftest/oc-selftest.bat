@echo off
rem open-coroutine self-test entry point — this Windows dev machine only.
rem Replicates agents/skills/oc-selftest/SKILL.md end to end:
rem   1) lint/doc gates (fmt, clippy default + all-features, doc)
rem   2) Windows CI matrix: .github/workflows/ci.bat + ci-preemptive.bat
rem      (the cmd ports of ci.sh / ci-preemptive.sh — same rows)
rem   3) WSL Linux: sync ~/oc from this checkout, run ci.sh + ci-preemptive.sh
rem      via agents/skills/oc-selftest/oc-wsl-selftest.sh
rem
rem Logs:
rem   Windows matrix : %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
rem   WSL            : %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log (written via /mnt/c)
rem
rem Usage: run from anywhere —  agents\skills\oc-selftest\oc-selftest.bat
rem Serial by design: the whole matrix runs in order, one cargo build at a
rem time. Do NOT run it concurrently with another self-test.

setlocal
pushd "%~dp0..\..\.."
set "ROOT=%CD%"
popd

set "FAILED="

echo [1/3] lint + doc
echo.
cargo fmt --all -- --check
if errorlevel 1 set "FAILED=1"
cargo clippy --all -- -D warnings
if errorlevel 1 set "FAILED=1"
cargo clippy --all --all-features -- -D warnings
if errorlevel 1 set "FAILED=1"
cargo doc --all --no-deps
if errorlevel 1 set "FAILED=1"

echo.
echo [2/3] Windows CI matrix (ci.bat + ci-preemptive.bat)
echo      live output below; full log: %ROOT%\log\oc-windows-ci*.log
echo.
rem Point CARGO_TARGET_DIR at the repo target so repeated runs reuse the
rem cache (ci.bat defaults to %USERPROFILE%\oc-target otherwise).
set "CARGO_TARGET_DIR=%ROOT%\target"
call "%ROOT%\.github\workflows\ci.bat"
if errorlevel 1 set "FAILED=1"
call "%ROOT%\.github\workflows\ci-preemptive.bat"
if errorlevel 1 set "FAILED=1"

set "WSL_DISTRO=podman-machine-default"
echo.
echo [3/3] WSL Linux self-test (sync + ci.sh + ci-preemptive.sh)
echo      live output below; full log: %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log
echo.
wsl -d %WSL_DISTRO% -- true >nul 2>&1
if errorlevel 1 (
    echo WSL distro "%WSL_DISTRO%" not available - Linux self-test CANNOT run.
    echo Install/enable WSL and create the distro first (see SKILL.md).
    set "FAILED=1"
) else (
    rem Resolve the repo paths inside WSL via wslpath — no hardcoded
    rem /mnt/c prefix, works wherever this checkout lives. Forward slashes
    rem are required: wsl.exe arg passing eats backslashes.
    set "ROOT_F=%ROOT:\=/%"
    for /f "delims=" %%P in ('wsl -d %WSL_DISTRO% -- /usr/sbin/wslpath -u "%ROOT_F%"') do set "WSL_ROOT=%%P"
    for /f "delims=" %%P in ('wsl -d %WSL_DISTRO% -- /usr/sbin/wslpath -u "%ROOT_F%/agents/skills/oc-selftest/oc-wsl-selftest.sh"') do set "WSL_SCRIPT=%%P"
    rem The .sh is piped through tr so CRLF endings are harmless; OC_SRC
    rem hands it the repo root (already in /mnt/... form).
    wsl -d %WSL_DISTRO% -- bash -c "tr -d '\r' < %WSL_SCRIPT% | OC_SRC=%WSL_ROOT% bash"
    if errorlevel 1 set "FAILED=1"
)

echo.
echo Logs:
echo   Windows matrix : %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
echo   WSL            : %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log
echo.
if defined FAILED (
    echo ===== SELF-TEST FAILED =====
) else (
    echo ===== SELF-TEST ALL DONE =====
)
rem Keep the window open when double-clicked; skip pause for scripted use.
if not "%OC_SELFTEST_NO_PAUSE%"=="1" pause
if defined FAILED exit /b 1
exit /b 0
