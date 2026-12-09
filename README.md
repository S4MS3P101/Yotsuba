<p align="center">
  <img src="assets/yotsuba-icon.png" width="128" alt="Yotsuba Logo">
</p>

# Yotsuba

**WebM Converter For Bakas!**

A native GTK4 video converter for Linux made for creating size-limited WebMs and MP4s without messing with ffmpeg commands.

## Features

- **File size limit**: Set your target size (4 MB by default) and let it handle the bitrate math so your clip fits.
- **WebM & MP4**: Supports VP9 + Opus, VP8 + Vorbis, and H.264 + AAC.
- **Trim & crop**: Trim and crop your video just how you want it.
- **Auto HDR / Dolby Vision to SDR**: Automatically maps HDR and Dolby Vision to SDR so colors look right.
- **Brightness control**: Brighten up dark scenes live before encoding.
- **Audio & subtitles**: Turn audio on or off and burn in subtitles when you need them.

## Requirements

**Runtime:**
- GTK4 & Libadwaita
- FFmpeg (`ffmpeg` & `ffprobe`)
- `mpv` (`libmpv`) & OpenGL/EGL

**Build (additional):**
- Rust toolchain (`rustc` & `cargo`)
- Development headers for GTK4, Libadwaita, `libmpv`, and OpenGL/EGL (included in the Arch packages below)

On Arch Linux:

```bash
sudo pacman -S rust gtk4 libadwaita ffmpeg mpv libglvnd
```

## Build & Run

```bash
cargo build --release
./target/release/yotsuba-webm-converter
```

## License

GPL-3.0
