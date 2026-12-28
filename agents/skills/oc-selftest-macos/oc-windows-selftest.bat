@echo off
rem Windows self-test entry point — runs the Windows ports of the CI
rem scripts (ci.bat = ci.sh, ci-preemptive.bat = ci-preemptive.sh).
rem Both always run; exit code reflects whether anything failed.
rem Logs (timestamped @yyyyMMdd-HHmmss, written with console+file dual output
rem by ci.bat / ci-preemptive.bat):
rem   %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
rem Invoke from macOS (the driver probes the guest path itself, see
rem agents/skills/oc-selftest-macos/oc-windows-selftest.sh):
rem   prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "call \"Y:\Desktop\projects\open-coroutine\agents\skills\oc-selftest-macos\oc-windows-selftest.bat\""
setlocal
rem pushd maps a UNC path (\\Mac\Home\...) to a temporary drive letter.
rem Popping it again would invalidate ROOT, so the mapping is kept for the
rem whole script — ci.bat / ci-preemptive.bat are then called through that
rem drive path and their own pushd/popd keeps working.
pushd "%~dp0..\..\.."
set "ROOT=%CD%"
if not exist "%ROOT%\.github\workflows\ci.bat" (
    echo cannot enter %~dp0..\..\.. 1>&2
    exit /b 2
)
rem The guest rustup override is directory-scoped (it is pinned to the
rem \\Mac\Home\... path) and the guest default toolchain is nightly — pin
rem stable explicitly so that any guest path builds with the same toolchain.
if not defined RUSTUP_TOOLCHAIN set "RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-msvc"
rem Test repeat count: %1 wins over the ROUNDS env var (exported into this
rem cmd session by the macOS driver); default 1.
if not "%~1"=="" set "ROUNDS=%~1"
if not defined ROUNDS set "ROUNDS=1"
set "FAILED="
echo live output below; full logs: %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
echo.
call "%ROOT%\.github\workflows\ci.bat"
if errorlevel 1 set "FAILED=1"
call "%ROOT%\.github\workflows\ci-preemptive.bat"
if errorlevel 1 set "FAILED=1"
echo.
echo Logs: %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
if defined FAILED (
    echo ALL DONE ^(with failures^)
    exit /b 1
)
echo ALL DONE
exit /b 0
