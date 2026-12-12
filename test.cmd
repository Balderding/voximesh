@echo off
setlocal
set "ROOT=%~dp0"
if exist "%ROOT%local-env.cmd" call "%ROOT%local-env.cmd"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%target"
cd /d "%ROOT%"
cargo test --release -j 16 -- --test-threads=16 %*
if errorlevel 1 exit /b 1
findstr /b /c:"name = " Cargo.lock | findstr /v /c:"name = \"voximesh\"" >nul && (echo Cargo.lock names another package & exit /b 1)
exit /b 0
