@echo off
title actiVIty bench kit - Run the bench
rem Frame times need administrator rights: ask Windows for them (you'll see a Yes/No prompt).
"%SystemRoot%\System32\fltmc.exe" >nul 2>&1
if errorlevel 1 (
  echo Asking Windows for administrator rights, needed to record frame times...
  rem In a variable: a ' in the name of a folder would end the text in the command.
  set "BENCH_CMD_FILE=%~f0"
  "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "try { Start-Process -FilePath $env:BENCH_CMD_FILE -Verb RunAs -ErrorAction Stop; exit 0 } catch { exit 1 }"
  if not errorlevel 1 exit /b
  echo No administrator rights: the bench runs anyway, but without frame times.
  echo.
)
cd /d "%~dp0"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\run.ps1"
echo.
pause
