@echo off
rem Starts the title with play.ps1 and the choices saved by Settings.cmd; the window stays open at the end.
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0play.ps1" %*
echo.
pause
