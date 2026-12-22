@echo off
setlocal
cd /d "%~dp0"
where node >nul 2>&1 || (
  echo Instala Node.js 24 LTS desde https://nodejs.org/
  pause
  exit /b 1
)
call npm ci --include=dev
if errorlevel 1 goto fallo
node publicar.mjs
if errorlevel 1 goto fallo
pause
exit /b 0
:fallo
echo No se completo el proceso. Revisa el mensaje anterior.
pause
exit /b 1
