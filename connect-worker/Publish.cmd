@echo off
setlocal
cd /d "%~dp0"
where node >nul 2>&1 || (
  echo Install Node.js 24 LTS from https://nodejs.org/
  pause
  exit /b 1
)
call npm ci --include=dev
if errorlevel 1 goto failed
node publish.mjs
if errorlevel 1 goto failed
pause
exit /b 0
:failed
echo Deployment did not complete. Check the message above.
pause
exit /b 1
