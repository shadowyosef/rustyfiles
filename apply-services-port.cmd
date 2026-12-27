@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\apply-services-port.ps1" %*
if errorlevel 1 (
    echo.
    echo Failed to install the Services crate into the target project.
    pause
    exit /b 1
)
pause
exit /b 0
