@echo off
rem ============================================================
rem  NOVA Video Downloader - one-click Windows build
rem  Requires: Rust (MSVC) + Node.js - see scripts\check_dependencies.ps1
rem ============================================================
chcp 65001 >nul
setlocal

title NOVA Video Downloader - Build

where powershell >nul 2>nul
if errorlevel 1 (
    echo [ERROR] Windows PowerShell was not found. It ships with every Windows 10/11.
    pause
    exit /b 1
)

echo Starting the build pipeline...
echo.

powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build_windows.ps1" %*
set EC=%ERRORLEVEL%

echo.
if "%EC%"=="0" (
    echo ============================================================
    echo   BUILD OK  - installer + EXE paths are printed above.
    echo   Run scripts\package_release.ps1 for a distributable folder.
    echo ============================================================
) else (
    echo ============================================================
    echo   BUILD FAILED - error code %EC%
    echo   Read the messages above. Run scripts\check_dependencies.ps1
    echo   to find the missing component.
    echo ============================================================
)
pause
exit /b %EC%
