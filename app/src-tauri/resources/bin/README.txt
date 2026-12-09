Put the ffmpeg and ffprobe executables for the platform being built in this folder
before running `cargo tauri build`. They are copied into the app so Lumagraft can
read video files with no internet connection and nothing else installed.

Use an LGPL build of FFmpeg and ship its licence text with the installer.
During development Lumagraft falls back to the ffmpeg / ffprobe found on the PATH.
