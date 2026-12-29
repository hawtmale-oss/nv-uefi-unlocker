@echo off
setlocal
echo ============================================================
echo  NV-TDP-UNLOCKER — 1-Click Zero-Flash Suite Installer
echo ============================================================
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
echo.
pause
