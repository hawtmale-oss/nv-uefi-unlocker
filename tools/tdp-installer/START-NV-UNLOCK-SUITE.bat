@echo off
setlocal
cd /d "%~dp0"
python "%~dp0nv_unlock_suite.py" %*
if errorlevel 1 (
    echo.
    echo Ensure Python 3.9+ is installed and on PATH.
    pause
)
