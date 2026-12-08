@echo off
rem Windows port of .github/workflows/ci.sh for x86_64-pc-windows-msvc.
rem Same matrix rows, same env (RUST_TEST_THREADS=1, RUST_BACKTRACE=1).
rem Invoke from macOS:
rem   prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "Z:\Desktop\projects\open-coroutine\.github\workflows\ci.cmd"
setlocal
pushd "%~dp0..\.."
set "ROOT=%CD%"
popd
if not defined TARGET set "TARGET=x86_64-pc-windows-msvc"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%USERPROFILE%\oc-target"
set "RUST_TEST_THREADS=1"
set "RUST_BACKTRACE=1"
set "FAILED="
set "LOG=%USERPROFILE%\oc-windows-ci.log"
echo ===== ci.sh %DATE% %TIME% ===== > "%LOG%"

rem Deps dirs on PATH so doctest binaries find open_coroutine_hook.dll
rem (unix ci.sh exports LD_LIBRARY_PATH/DYLD_LIBRARY_PATH/PATH likewise).
for %%D in (
  "%CARGO_TARGET_DIR%\%TARGET%\debug\deps"
  "%CARGO_TARGET_DIR%\%TARGET%\release\deps"
  "%CARGO_TARGET_DIR%\debug\deps"
  "%CARGO_TARGET_DIR%\release\deps"
) do set "PATH=%%~D;%PATH%"

call :run core "--features ci" ""
call :run core "--features ci" "--release"
call :run open-coroutine "--features ci" ""
call :run open-coroutine "--features ci" "--release"
call :run core "--no-default-features --features iocp,ci" ""
call :run core "--no-default-features --features iocp,ci" "--release"
call :run open-coroutine "--no-default-features --features iocp,ci" ""
call :run open-coroutine "--no-default-features --features iocp,ci" "--release"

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
