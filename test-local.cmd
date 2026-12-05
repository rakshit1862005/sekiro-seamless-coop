@echo off
rem Local test helper: unit tests for the network layer and launcher (host-testable crates).
setlocal
set "ROOT=%~dp0"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set "CARGO_TARGET_DIR=%ROOT%\target-test"
cargo test --manifest-path "%ROOT%\Cargo.toml" -p coop-net -p coop-launcher %* || exit /b 1
cargo test --manifest-path "%ROOT%\Cargo.toml" -p sekiro_coop --lib %* || exit /b 1
echo TESTS_OK
