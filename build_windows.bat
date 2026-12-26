@echo off
title Build CapCut Cutter (.exe)
echo Checking for Rust (cargo)...
where cargo >nul 2>nul
if errorlevel 1 (
    echo.
    echo Rust is not installed yet.
    echo Install it from https://rustup.rs/ and then double-click this file again.
    echo.
    pause
    exit /b 1
)

echo.
echo Building CapCut Cutter (release mode with embedded icon)...
cargo build --release
if errorlevel 1 (
    echo.
    echo Build failed. See error messages above.
    pause
    exit /b 1
)

copy /Y "target\release\capcut-cutter.exe" "CapCutCutter.exe" >nul
echo.
echo Done! Double-click CapCutCutter.exe to launch the app.
echo Tip: Place ffmpeg.exe next to CapCutCutter.exe if ffmpeg is not already in your PATH.
echo.
pause
