@echo off
rem Windows host self-test runner - this Windows dev machine only.
rem Runs the Windows half of agents/skills/oc-selftest/SKILL.md end to end:
rem   1) lint/doc gates (fmt, clippy default + all-features, doc)
rem   2) Windows CI matrix: .github/workflows/ci.bat + ci-preemptive.bat
rem      (the cmd ports of ci.sh / ci-preemptive.sh - same rows)
rem
rem Normally invoked by selftest.bat (the orchestrator that also runs WSL).
rem Logs:
rem   %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
rem
rem Serial by design: one cargo build at a time. Do NOT run concurrently
rem with another self-test.

setlocal
pushd "%~dp0..\..\.."
set "ROOT=%CD%"
popd

set "FAILED="

echo [1/2] lint + doc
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
echo [2/2] Windows CI matrix (ci.bat + ci-preemptive.bat)
echo      live output below; full log: %ROOT%\log\oc-windows-ci*.log
echo.
rem Point CARGO_TARGET_DIR at the repo target so repeated runs reuse the
rem cache (ci.bat defaults to %USERPROFILE%\oc-target otherwise).
set "CARGO_TARGET_DIR=%ROOT%\target"
call "%ROOT%\.github\workflows\ci.bat"
if errorlevel 1 set "FAILED=1"
call "%ROOT%\.github\workflows\ci-preemptive.bat"
if errorlevel 1 set "FAILED=1"

echo.
echo Logs:
echo   Windows matrix : %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
echo.
if defined FAILED (
    echo ===== WINDOWS SELF-TEST FAILED =====
) else (
    echo ===== WINDOWS SELF-TEST ALL DONE =====
)
rem Keep the window open when double-clicked; selftest.bat sets
rem OC_SELFTEST_SUB=1 around the call to skip this.
if not defined OC_SELFTEST_SUB if not "%OC_SELFTEST_NO_PAUSE%"=="1" pause
if defined FAILED exit /b 1
exit /b 0
