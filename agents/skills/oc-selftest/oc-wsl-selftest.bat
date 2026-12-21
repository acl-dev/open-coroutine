@echo off
rem WSL Linux self-test runner - this Windows dev machine only.
rem Pipes oc-wsl-selftest.sh through `tr -d '\r'` into the WSL distro
rem (CRLF endings are tolerated that way), which syncs ~/oc from this
rem checkout and runs ci.sh + ci-preemptive.sh.
rem
rem Normally invoked by selftest.bat (the orchestrator that also runs the
rem Windows matrix); can also run standalone.
rem Logs (written by the .sh via /mnt/c, repo root log/):
rem   %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log
rem
rem Serial by design: one cargo build at a time. Do NOT run concurrently
rem with another self-test.

setlocal
pushd "%~dp0..\..\.."
set "ROOT=%CD%"
popd

set "WSL_DISTRO=podman-machine-default"
set "RC=0"

wsl -d %WSL_DISTRO% -- true >nul 2>&1
if errorlevel 1 (
    echo WSL distro "%WSL_DISTRO%" not available - Linux self-test CANNOT run.
    echo Install/enable WSL and create the distro first ^(see SKILL.md^).
    exit /b 1
)
rem Resolve the repo paths inside WSL via wslpath - no hardcoded
rem /mnt/c prefix, works wherever this checkout lives. Forward slashes
rem are required: wsl.exe arg passing eats backslashes.
set "ROOT_F=%ROOT:\=/%"
for /f "delims=" %%P in ('wsl -d %WSL_DISTRO% -- /usr/sbin/wslpath -u "%ROOT_F%"') do set "WSL_ROOT=%%P"
for /f "delims=" %%P in ('wsl -d %WSL_DISTRO% -- /usr/sbin/wslpath -u "%ROOT_F%/agents/skills/oc-selftest/oc-wsl-selftest.sh"') do set "WSL_SCRIPT=%%P"
rem The .sh is piped through tr so CRLF endings are harmless; OC_SRC
rem hands it the repo root (already in /mnt/... form).
wsl -d %WSL_DISTRO% -- bash -c "tr -d '\r' < %WSL_SCRIPT% | OC_SRC=%WSL_ROOT% bash"
if errorlevel 1 (set "RC=1") else (set "RC=0")

if "%RC%"=="0" (
    echo ===== WSL SELF-TEST ALL DONE =====
) else (
    echo ===== WSL SELF-TEST FAILED =====
)
rem Keep the window open when double-clicked; selftest.bat sets
rem OC_SELFTEST_SUB=1 around the call to skip this.
if not defined OC_SELFTEST_SUB if not "%OC_SELFTEST_NO_PAUSE%"=="1" pause
exit /b %RC%
