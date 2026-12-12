@echo off
call O:\appsnotonc\rust\env.cmd
set PATH=X:\tools\gcc\mingw64\bin;%PATH%
set CARGO_TARGET_DIR=X:\voximesh\target
cd /d X:\voximesh
cargo test --release -j 16 -- --test-threads=16
if errorlevel 1 exit /b 1
findstr /b /c:"name = " Cargo.lock | findstr /v /c:"name = \"voximesh\"" >nul && (echo Cargo.lock names another package & exit /b 1)
exit /b 0
