@echo off
setlocal
echo ============================================================
echo  NV-TDP-UNLOCKER — Uninstall and Restore Stock VBIOS
echo ============================================================
if exist "%LOCALAPPDATA%\nv-tdp-unlocker\vendor\vbios-loader.exe" (
    echo Attempting to unload any active VIX VBIOS override...
    "%LOCALAPPDATA%\nv-tdp-unlocker\vendor\vbios-loader.exe" unload --gpu 0
)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Uninstall %*
echo.
pause
