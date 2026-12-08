@echo off
rem Windows port of .github/workflows/ci-preemptive.sh for
rem x86_64-pc-windows-msvc. Same matrix rows as ci.cmd with preemptive added.
setlocal
pushd "%~dp0..\.."
set "ROOT=%CD%"
popd
if not defined TARGET set "TARGET=x86_64-pc-windows-msvc"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%USERPROFILE%\oc-target"
set "RUST_TEST_THREADS=1"
set "RUST_BACKTRACE=1"
set "FAILED="
set "LOG=%USERPROFILE%\oc-windows-ci-preemptive.log"
echo ===== ci-preemptive.sh %DATE% %TIME% ===== > "%LOG%"

for %%D in (
  "%CARGO_TARGET_DIR%\%TARGET%\debug\deps"
  "%CARGO_TARGET_DIR%\%TARGET%\release\deps"
  "%CARGO_TARGET_DIR%\debug\deps"
  "%CARGO_TARGET_DIR%\release\deps"
) do set "PATH=%%~D;%PATH%"

call :run core "--features preemptive,ci" ""
call :run core "--features preemptive,ci" "--release"
call :run open-coroutine "--features preemptive,ci" ""
call :run open-coroutine "--features preemptive,ci" "--release"
call :run core "--no-default-features --features iocp,preemptive,ci" ""
call :run core "--no-default-features --features iocp,preemptive,ci" "--release"
call :run open-coroutine "--no-default-features --features iocp,preemptive,ci" ""
call :run open-coroutine "--no-default-features --features iocp,preemptive,ci" "--release"

if defined FAILED exit /b 1
echo ALL DONE >> "%LOG%"
exit /b 0

:run
set "PKG=%~1"
set "FEAT=%~2"
set "REL=%~3"
cd /d "%ROOT%\%PKG%"
echo ===== %PKG% %FEAT% %REL% ===== >> "%LOG%"
cargo test --target %TARGET% %FEAT% %REL% >> "%LOG%" 2>&1
if errorlevel 1 (
    echo FAIL %PKG% %FEAT% %REL% >> "%LOG%"
    set "FAILED=1"
) else (
    echo PASS %PKG% %FEAT% %REL% >> "%LOG%"
)
exit /b 0
