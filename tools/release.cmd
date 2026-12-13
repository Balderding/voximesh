@echo off
setlocal enableextensions
rem Builds the release exe and packs dist\voximesh-<version>-windows-x64.zip
rem (voximesh.exe, README.md, LICENSE, recipes\). Needs only Windows built-ins
rem and the Rust toolchain (set up by the optional, git-ignored local-env.cmd).
set "ROOT=%~dp0..\"
pushd "%ROOT%" || exit /b 1
set "ROOT=%CD%\"
if exist "%ROOT%local-env.cmd" call "%ROOT%local-env.cmd"
if not defined CARGO_TARGET_DIR set "CARGO_TARGET_DIR=%ROOT%target"

set "VER="
for /f "tokens=2 delims==" %%a in ('findstr /b /c:"version" Cargo.toml') do if not defined VER set "VER=%%a"
if not defined VER (echo cannot read version from Cargo.toml & popd & exit /b 1)
set "VER=%VER: =%"
set "VER=%VER:"=%"

cargo test --release -j 4 -- --test-threads=4
if errorlevel 1 (echo tests failed & popd & exit /b 1)

cargo build --release -j 4
if errorlevel 1 (echo build failed & popd & exit /b 1)

set "EXE=%CARGO_TARGET_DIR%\x86_64-pc-windows-gnu\release\voximesh.exe"
if not exist "%EXE%" (echo missing %EXE% & popd & exit /b 1)

set "NAME=voximesh-%VER%-windows-x64"
set "STAGE=%ROOT%dist\stage\%NAME%"
set "ZIP=%ROOT%dist\%NAME%.zip"
if exist "%ROOT%dist\stage" rmdir /s /q "%ROOT%dist\stage"
if exist "%ZIP%" del /q "%ZIP%"
mkdir "%STAGE%" || (popd & exit /b 1)
copy /y "%EXE%" "%STAGE%\voximesh.exe" >nul || (popd & exit /b 1)
copy /y "%ROOT%README.md" "%STAGE%\" >nul || (popd & exit /b 1)
copy /y "%ROOT%LICENSE" "%STAGE%\" >nul || (popd & exit /b 1)
xcopy /e /i /q /y "%ROOT%recipes" "%STAGE%\recipes" >nul || (popd & exit /b 1)

powershell -NoProfile -NonInteractive -Command "Compress-Archive -Path '%STAGE%\*' -DestinationPath '%ZIP%' -Force"
if errorlevel 1 (echo zip failed & popd & exit /b 1)
rmdir /s /q "%ROOT%dist\stage"

echo.
echo %ZIP%
certutil -hashfile "%ZIP%" SHA256 | findstr /v /c:"hash of" /c:"CertUtil"
popd
exit /b 0
