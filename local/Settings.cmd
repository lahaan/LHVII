@echo off
rem The settings window for play.ps1 (settings.ps1); its choices are kept in victory-settings.json.
cd /d "%~dp0"
start "" powershell -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File "%~dp0settings.ps1"
