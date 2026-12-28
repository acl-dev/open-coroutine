@echo off
rem Windows port of .github/workflows/ci.sh for x86_64-pc-windows-msvc.
rem Same matrix rows, same env (RUST_TEST_THREADS=1, RUST_BACKTRACE=1).
rem Invoke from macOS:
rem   prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "Z:\Desktop\projects\open-coroutine\.github\workflows\ci.bat"
setlocal
pushd "%~dp0..\.."
set "ROOT=%CD%"
popd
if not defined TARGET set "TARGET=x86_64-pc-windows-msvc"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%USERPROFILE%\oc-target"
set "RUST_TEST_THREADS=1"
set "RUST_BACKTRACE=1"
set "FAILED="
rem Optional repeat count for every test invocation (default 1): %1 wins
rem over the ROUNDS env var. Non-numeric or <1 values fall back to 1.
if not "%~1"=="" set "ROUNDS=%~1"
if not defined ROUNDS set "ROUNDS=1"
echo(%ROUNDS%| findstr /r "[^0-9]" >nul && set "ROUNDS=1"
if %ROUNDS% LSS 1 set "ROUNDS=1"
rem Timestamped log name — colons are illegal in Windows filenames, so
rem the timestamp is @yyyyMMdd-HHmmss.
for /f %%I in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "TS=@%%I"
set "LOG=%ROOT%\log\oc-windows-ci%TS%.log"
if not exist "%ROOT%\log" mkdir "%ROOT%\log"
echo ===== ci.sh %DATE% %TIME% =====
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
call :run core "--no-default-features --features completion_io,ci" ""
call :run core "--no-default-features --features completion_io,ci" "--release"
call :run open-coroutine "--no-default-features --features completion_io,ci" ""
call :run open-coroutine "--no-default-features --features completion_io,ci" "--release"

if defined FAILED exit /b 1
echo ALL DONE
echo ALL DONE >> "%LOG%"
exit /b 0

:run
set "PKG=%~1"
set "FEAT=%~2"
set "REL=%~3"
cd /d "%ROOT%\%PKG%"
echo ===== %PKG% %FEAT% %REL% =====
echo ===== %PKG% %FEAT% %REL% ===== >> "%LOG%"
rem Keep the CI row order identical to ci.sh: clean before every row so
rem stale hook DLLs / incremental artifacts can never leak across rows.
cargo clean
if errorlevel 1 (
    echo FAIL %PKG% %FEAT% %REL% ^(cargo clean^)
    echo FAIL %PKG% %FEAT% %REL% ^(cargo clean^) >> "%LOG%"
    set "FAILED=1"
    exit /b 0
)
rem cargo clean runs once per row; the ROUNDS loop below only re-runs the
rem test binaries, so all rounds share one build.
set "ROW_FAILED="
for /l %%R in (1,1,%ROUNDS%) do call :test_round %%R
if defined ROW_FAILED (
    echo FAIL %PKG% %FEAT% %REL%
    echo FAIL %PKG% %FEAT% %REL% >> "%LOG%"
    set "FAILED=1"
) else (
    echo PASS %PKG% %FEAT% %REL%
    echo PASS %PKG% %FEAT% %REL% >> "%LOG%"
)
exit /b 0

:test_round
echo ===== round %~1/%ROUNDS% =====
echo ===== round %~1/%ROUNDS% ===== >> "%LOG%"
rem StreamWriter appends UTF-8 (no BOM) while echoing live to console;
rem $LASTEXITCODE keeps cargo's exit code for the errorlevel check below.
powershell -NoProfile -Command "$w=[IO.StreamWriter]::new('%LOG%',$true,[Text.UTF8Encoding]::new($false)); cargo test --target %TARGET% %FEAT% %REL% 2>&1 | ForEach-Object { [string]$_; $w.WriteLine([string]$_) }; $w.Close(); exit $LASTEXITCODE"
rem cargo propagates a crashed test binary's NTSTATUS exit code (e.g.
rem 0xC000026F, taskkill's -1) verbatim, which %ERRORLEVEL% reports as a
rem negative number that `if errorlevel 1` treats as success — compare
rem against 0 instead so false PASS rows are impossible.
if not "%ERRORLEVEL%"=="0" set "ROW_FAILED=1"
exit /b 0
