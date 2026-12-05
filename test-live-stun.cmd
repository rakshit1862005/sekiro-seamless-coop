@echo off
rem Live check: asks the real default STUN servers for this PC's internet address (needs internet).
setlocal
set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set "CARGO_TARGET_DIR=%ROOT%\target-test"
cargo test --manifest-path "%ROOT%\Cargo.toml" -p coop-net --lib nat::tests::live_default_stun_servers_answer -- --ignored --nocapture || exit /b 1
echo LIVE_OK
