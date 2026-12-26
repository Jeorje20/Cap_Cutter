# CapCut Cutter (Rust Edition)

A native Rust rewrite of `capcut_cutter0.9.py` using **eframe / egui** with an embedded Windows application icon (`assets/icon.ico` + `assets/icon.png`).

## Building the `.exe` (once)
This sandbox environment runs Linux without `rustc`/`cargo` or a Windows cross-compiler, so the pre-compiled `.exe` binary could not be generated directly here.

On your Windows PC:
1. Install Rust once from https://rustup.rs/ (default options).
2. Extract this zip folder.
3. Double-click **`build_windows.bat`** (or run `cargo build --release`).
4. Double-click the resulting **`CapCutCutter.exe`** — it has the custom icon embedded and opens without a console window.

## Requirements at runtime
- **FFmpeg**: Place `ffmpeg.exe` right next to `CapCutCutter.exe` (recommended for fully portable offline use) or make sure `ffmpeg` is in your system `PATH`.
- **No Python, Qt, or pip installs required.**

## What's included
- `src/audio.rs` — 10 ms RMS loudness extraction via FFmpeg, hysteresis silence classification, k-means two-voice thresholding, auto-detect, and L-cut frame snapping.
- `src/project.rs` — `draft_content.json` parser, protected clip checks (photo, reversed, keyframes, curve speed), L-cut audio tail track generation, timeline remapping, timestamped `.bak` backups, and atomic writes.
- `src/looks.rs` — Save, manage, and apply CapCut adjustment layer color looks.
- `src/color.rs` — FFmpeg frame sampling, CIE Lab color transfer with shadow/highlight protection, and 33×33×33 `.cube` 3D LUT export.
- `src/presets.rs` — JSON preset storage under `%LOCALAPPDATA%\CapCutCutter\presets.json`.
- `src/app.rs` — Dark-themed `egui` interface with File/Cut/Detect/Color tabs, interactive waveform (seek, drag threshold lines, click bottom bar to toggle Keep/Remove, Ctrl+wheel zoom), and Color Match LUT dialog.
- `build.rs` & `assets/icon.ico` / `assets/icon.png` — Custom rounded app icon embedded into both the Windows `.exe` file and the app window.

## Differences from the Python v0.9 script
- **AI voice detection (`sherpa-onnx`)** is omitted so the app does not download external ONNX models or require ONNX runtime DLLs. Use **By volume** + **Ignore background voice** instead.
- **In-window video playback** is replaced with a lightweight playhead clock (Spacebar play/pause) to avoid bundling heavy video decoder DLLs.
- **Learn from finished video (FFT warp + polynomial fit)** is omitted in favor of **Quick match...** (CIE Lab transfer) and **Saved color layers**.
