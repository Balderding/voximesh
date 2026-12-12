@echo off
call O:\appsnotonc\rust\env.cmd
set PATH=X:\tools\gcc\mingw64\bin;%PATH%
set CARGO_TARGET_DIR=X:\voximesh\target
cd /d X:\voximesh
cargo build --release -j 16
