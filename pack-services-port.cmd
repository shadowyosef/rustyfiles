@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\pack-services-port.ps1"
if errorlevel 1 (
    echo.
    echo Failed to create the Services archive.
    pause
    exit /b 1
)
if /i not "%~1"=="--no-pause" pause
exit /b 0
