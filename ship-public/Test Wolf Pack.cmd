@echo off
setlocal
"%SystemRoot%\System32\tasklist.exe" /fi "imagename eq sekiro.exe" /nh | "%SystemRoot%\System32\find.exe" /i "sekiro.exe" >nul
if not errorlevel 1 (
    echo Quit Sekiro to the desktop, then open Test Wolf Pack again.
    pause
    exit /b 1
)
set "SEKIRO_SECOND_WOLF_TEST=3"
start "" /d "%~dp0" "%~dp0coop_sekiro_launcher.exe"
