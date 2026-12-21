@echo off
setlocal
cd /d "%~dp0"
echo Open http://127.0.0.1:8787 in your browser once the server is listening.
echo Desktop client address: 127.0.0.1:47832
echo Keep this window open. Press Ctrl+C to stop.
"%~dp04dmServer.exe" 127.0.0.1:47832 --web 127.0.0.1:8787
if errorlevel 1 pause
