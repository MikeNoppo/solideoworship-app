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
- **Song library & canvas editor:** Full-text search, section-based lyrics, visual slide formatting, undo/redo, and reflow.
- **Bible lookup:** Import UTF-8 Zefania XML translations and project verses or cross-chapter ranges without splitting verses mid-slide.
- **Media & backgrounds:** Import images, video, and audio to play as schedule items or use as slide/theme backgrounds.
- **Portable schedules:** Save `.sdw` schedule files with crash recovery, Show/Black/Clear/Logo modes, Cut/Fade transitions, and English/Indonesian UI.

## Install & Usage

- **Install, update, or build from source:** Download from [Releases](https://github.com/MikeNoppo/solideoworship-app/releases) and see [INSTALL.md](INSTALL.md).
- **Quick usage & configuration:** See [USAGE.md](USAGE.md) for lyrics formatting, Bible imports, language overrides, and data locations.

## Contributing

Bug reports, translations, and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).

## License

Copyright © 2026 MikeNoppo. Released under the [GNU General Public License v3.0](LICENSE) (`GPL-3.0-only`).
