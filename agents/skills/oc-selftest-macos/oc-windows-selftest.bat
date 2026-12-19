@echo off
rem Windows self-test entry point — runs the Windows ports of the CI
rem scripts (ci.bat = ci.sh, ci-preemptive.bat = ci-preemptive.sh).
rem Both always run; exit code reflects whether anything failed.
rem Invoke from macOS:
rem   prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "Z:\Desktop\projects\open-coroutine\agents\skills\oc-selftest-macos\oc-windows-selftest.bat"
setlocal
set "FAILED="
call "%~dp0..\..\..\.github\workflows\ci.bat"
if errorlevel 1 set "FAILED=1"
call "%~dp0..\..\..\.github\workflows\ci-preemptive.bat"
if errorlevel 1 set "FAILED=1"
if defined FAILED (
    echo ALL DONE ^(with failures^)
    exit /b 1
)
echo ALL DONE
exit /b 0
