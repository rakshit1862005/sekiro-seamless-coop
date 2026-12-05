@echo off
rem Live LAN check on this PC: a host and a seeker over real broadcasts (no loopback shortcut).
setlocal
set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul 2>nul
set "CARGO_TARGET_DIR=%ROOT%\target-test"
cargo test --manifest-path "%ROOT%\Cargo.toml" -p coop-net --lib lan::tests -- --include-ignored --nocapture || exit /b 1
echo LIVE_LAN_OK
