@echo off
rem kael-claude on Windows: runs kael-claude.ps1 beside it. See that file.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0kael-claude.ps1" %*
exit /b %ERRORLEVEL%
