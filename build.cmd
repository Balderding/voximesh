@echo off
setlocal
set "ROOT=%~dp0"
if exist "%ROOT%local-env.cmd" call "%ROOT%local-env.cmd"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%target"
cd /d "%ROOT%"
cargo build --release -j 16
