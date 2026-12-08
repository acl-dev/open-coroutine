@echo off
rem open-coroutine Windows self-test — run inside the Windows 11 VM.
rem Replicates ci.sh + ci-preemptive.sh for x86_64-pc-windows-msvc.
rem Invoke from macOS:
rem   prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "Z:\Desktop\projects\open-coroutine\agents\skills\oc-selftest-macos\oc-windows-selftest.cmd"
setlocal
set "ROOT=Z:\Desktop\projects\open-coroutine"
set "CARGO_TARGET_DIR=C:\Users\dragon-zhang\oc-target"
set "RUST_TEST_THREADS=1"
set "RUST_BACKTRACE=1"
set "LOG=C:\Users\dragon-zhang\oc-windows-selftest.log"
echo start %DATE% %TIME% > "%LOG%"

call :run core "--features ci" ""
call :run core "--features ci" "--release"
call :run core "--features preemptive,ci" ""
call :run core "--features preemptive,ci" "--release"
call :run core "--no-default-features --features iocp,ci" ""
call :run core "--no-default-features --features iocp,ci" "--release"
call :run core "--no-default-features --features iocp,preemptive,ci" ""
call :run core "--no-default-features --features iocp,preemptive,ci" "--release"
call :run open-coroutine "--features ci" ""
call :run open-coroutine "--features ci" "--release"
call :run open-coroutine "--features preemptive,ci" ""
call :run open-coroutine "--features preemptive,ci" "--release"
call :run open-coroutine "--no-default-features --features iocp,ci" ""
call :run open-coroutine "--no-default-features --features iocp,ci" "--release"
call :run open-coroutine "--no-default-features --features iocp,preemptive,ci" ""
call :run open-coroutine "--no-default-features --features iocp,preemptive,ci" "--release"

echo ALL DONE >> "%LOG%"
exit /b 0

:run
set "PKG=%~1"
set "FEAT=%~2"
set "REL=%~3"
cd /d "%ROOT%\%PKG%"
echo ===== %PKG% %FEAT% %REL% ===== >> "%LOG%"
cargo test %FEAT% %REL% >> "%LOG%" 2>&1
if errorlevel 1 (
    echo FAIL %PKG% %FEAT% %REL% >> "%LOG%"
) else (
    echo PASS %PKG% %FEAT% %REL% >> "%LOG%"
)
exit /b 0
