@echo off
rem open-coroutine self-test orchestrator - this Windows dev machine only.
rem Mirrors agents/skills/oc-selftest-macos/selftest.sh: runs the two
rem environment runners SERIALLY and keeps a summary log:
rem   1. windows - Windows host: lint/doc + ci.bat + ci-preemptive.bat
rem      (oc-windows-selftest.bat in this directory)
rem   2. wsl     - WSL Linux: oc-wsl-selftest.bat wraps
rem      oc-wsl-selftest.sh (sync ~/oc from this checkout, ci.sh +
rem      ci-preemptive.sh)
rem
rem Usage: run from anywhere -
rem   agents\skills\oc-selftest\selftest.bat [windows] [wsl]
rem With no args both run in the order above. Only one cargo build runs at a
rem time; do NOT run it concurrently with another self-test.
rem
rem Logs (repo root log/, gitignored):
rem   summary: %ROOT%\log\oc-selftest-summary@*.log
rem   windows: %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
rem   wsl    : %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log

setlocal
pushd "%~dp0..\..\.."
set "ROOT=%CD%"
popd
set "SCRIPT_DIR=%~dp0"

for /f %%I in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "TS=@%%I"
if not exist "%ROOT%\log" mkdir "%ROOT%\log"
set "SUMMARY_LOG=%ROOT%\log\oc-selftest-summary%TS%.log"
echo ===== oc-selftest %DATE% %TIME% ===== > "%SUMMARY_LOG%"

set "FAILED="

if "%~1"=="" (
    call :step_windows
    call :step_wsl
    goto :finish
)

:next_arg
if "%~1"=="" goto :finish
set "STEP=%~1"
if /I "%STEP%"=="windows" (
    call :step_windows
) else if /I "%STEP%"=="wsl" (
    call :step_wsl
) else (
    echo unknown step: %STEP% ^(want windows^|wsl^) 1>&2
    exit /b 2
)
shift
goto :next_arg

:step_windows
echo.
echo ########## windows ##########
set "OC_SELFTEST_SUB=1"
call "%SCRIPT_DIR%oc-windows-selftest.bat"
set "RC=%ERRORLEVEL%"
set "OC_SELFTEST_SUB="
if "%RC%"=="0" (
    echo [windows] success
    echo [windows] success>>"%SUMMARY_LOG%"
) else (
    echo [windows] fail ^(exit=%RC%^)
    echo [windows] fail ^(exit=%RC%^)>>"%SUMMARY_LOG%"
    set "FAILED=1"
)
exit /b 0

:step_wsl
echo.
echo ########## wsl ##########
set "OC_SELFTEST_SUB=1"
call "%SCRIPT_DIR%oc-wsl-selftest.bat"
set "RC=%ERRORLEVEL%"
set "OC_SELFTEST_SUB="
if "%RC%"=="0" (
    echo [wsl] success
    echo [wsl] success>>"%SUMMARY_LOG%"
) else (
    echo [wsl] fail ^(exit=%RC%^)
    echo [wsl] fail ^(exit=%RC%^)>>"%SUMMARY_LOG%"
    set "FAILED=1"
)
exit /b 0

:finish
echo.
echo Logs:
echo   summary        : %SUMMARY_LOG%
echo   Windows matrix : %ROOT%\log\oc-windows-ci@*.log / oc-windows-ci-preemptive@*.log
echo   WSL            : %ROOT%\log\oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log
echo.
if defined FAILED (
    echo ALL DONE ^(with failures^) - summary: %SUMMARY_LOG%
    echo ===== SELF-TEST FAILED =====
) else (
    echo ALL DONE - summary: %SUMMARY_LOG%
    echo ===== SELF-TEST ALL DONE =====
)
rem Keep the window open when double-clicked; skip pause for scripted use.
if not "%OC_SELFTEST_NO_PAUSE%"=="1" pause
if defined FAILED exit /b 1
exit /b 0
