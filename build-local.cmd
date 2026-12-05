@echo off
rem Local build helper: release build of the public-safe DLL (no testsync HTTP port) and the launcher.
setlocal
set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set "CARGO_TARGET_DIR=%ROOT%\target-public"
cargo build --manifest-path "%ROOT%\Cargo.toml" --release -p sekiro_coop --no-default-features --features dev-native || exit /b 1
cargo build --manifest-path "%ROOT%\Cargo.toml" --release -p coop-launcher || exit /b 1
echo BUILD_OK
