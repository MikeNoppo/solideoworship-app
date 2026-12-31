<p align="center">
  <img src="assets/banner.svg" alt="SolideoWorship — Lightweight worship presentation for song lyrics and Scripture" width="100%">
</p>

<p align="center">
  <a href="https://github.com/MikeNoppo/solideoworship-app/actions/workflows/ci.yml"><img src="https://github.com/MikeNoppo/solideoworship-app/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/MikeNoppo/solideoworship-app/releases"><img src="https://img.shields.io/github/v/release/MikeNoppo/solideoworship-app?include_prereleases&label=release" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue.svg" alt="License: GPL-3.0"></a>
</p>

A lightweight, open-source worship presentation app for song lyrics, Bible verses, and media, built with Rust and [iced](https://iced.rs) with **runtime performance and low memory usage** as the top priority.

> **Status: beta.** Core presentation features work, though the app has not yet been tested extensively in live services. Report bugs in [Issues](https://github.com/MikeNoppo/solideoworship-app/issues).

## Screenshots

<p align="center">
  <img src="assets/screenshots/main.png" alt="Control window with Schedule, Preview, Live, and Song Library" width="100%">
</p>

| Bible Browser & Preview | Settings & Safe-Area Preview |
| --- | --- |
| ![Bible browser and verse preview](assets/screenshots/bible.png) | ![Settings dialog with live preview and safe-area guides](assets/screenshots/settings.png) |

## Features

- **Control, projector & stage displays:** Operator window, fullscreen projector output, and an optional stage display (lyrics, clock, timer, and operator messages) driven from one shared state.
- **Song library & canvas editor:** Full-text search, section-based lyrics (`[Verse 1]`, `[Chorus]`), visual slide formatting, undo/redo, and reflow.
- **Bible lookup:** Import UTF-8 Zefania XML translations and project verses or cross-chapter ranges without splitting verses mid-slide.
- **Media & backgrounds:** Import images, video, and audio to play as schedule items or use as slide/theme backgrounds.
- **Portable schedules:** Save `.sdw` schedule files with crash recovery, Show/Black/Clear/Logo modes, Cut/Fade transitions, and English/Indonesian UI.

## Install

Download packages from [Releases](https://github.com/MikeNoppo/solideoworship-app/releases) (`SolideoWorship-<version>-*`).

| Platform | Package | Installation |
| --- | --- | --- |
| Windows 10+ x64 | `windows-x64-nsis.exe` / `windows-x64.msi` | Run the installer (`msi` installs for all users) |
| macOS 15+ (`aarch64` / `x86_64`) | `macos-<arch>.dmg` / `.app.tar.gz` | Move `SolideoWorship.app` to a writable Applications folder |
| Linux `x86_64` | `linux-x86_64.AppImage` | `chmod +x` and run (FFmpeg bundled; use `APPIMAGE_EXTRACT_AND_RUN=1` if no FUSE 2) |
| Ubuntu 22.04+ `x86_64` | `linux-x86_64.deb` | `sudo apt install ./SolideoWorship-<version>-linux-x86_64.deb` |
| Arch `x86_64` | `linux-x86_64.pkg.tar.zst` | `sudo pacman -U ./SolideoWorship-<version>-linux-x86_64.pkg.tar.zst` |

Windows packages are not Authenticode-signed and macOS beta builds are ad hoc signed, so you may need **More info → Run anyway** on Windows or approval in **System Settings → Privacy & Security** on macOS.

Official NSIS, MSI, AppImage, and writable macOS installs support in-app updates via **Check for updates** (verified with Ed25519 signatures and SHA-256 checksums). `.deb` and Arch packages are updated through `apt` / `pacman`. If upgrading from `beta.3` or earlier, uninstall the old version and install `beta.4` manually once (your data and `.sdw` files are preserved).

## Quick notes

- **Lyrics format:** Put section headings in `[brackets]` on their own line; blank lines start a new slide.
- **Bibles:** Texts are not bundled due to copyright. Import a UTF-8 Zefania XML file from **Bible → Manage Bibles**.
- **Language & data:** Override language with `SDW_LANG` (`en` or `id`) and data directory with `SDW_DATA_DIR`. Default data folders: `%LOCALAPPDATA%\SolideoWorship` (Windows), `~/Library/Application Support/SolideoWorship` (macOS), `~/.local/share/solideoworship` (Linux).

## Building from source

Requires [Rust](https://rustup.rs), a C compiler, and FFmpeg dev libraries:

- **Windows:** Visual Studio Build Tools and the FFmpeg SDK (`.github/actions/setup-windows-ffmpeg/action.yml`)
- **macOS:** Xcode Command Line Tools, Homebrew `ffmpeg`, and `pkg-config`
- **Linux (Debian/Ubuntu):** `libxcb1-dev`, `libasound2-dev`, `pkg-config`, `libavcodec-dev`, `libavfilter-dev`, `libavformat-dev`, `libavutil-dev`, `libswscale-dev`, `libswresample-dev`

```sh
git clone https://github.com/MikeNoppo/solideoworship-app.git
cd solideoworship-app
cargo run -p sdw-app
```

## Contributing

Bug reports, translations, and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).

## License

Copyright © 2026 MikeNoppo. Released under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
