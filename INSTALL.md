# Installation

Download the latest release package for your platform from [Releases](https://github.com/MikeNoppo/solideoworship-app/releases). All filenames start with `SolideoWorship-<version>-`.

## Windows (10+ x64)

- **NSIS installer (`windows-x64-nsis.exe`):** Run the installer and choose current-user or all-users installation, plus English or Indonesian UI language.
- **MSI installer (`windows-x64.msi`):** Installs for all users and follows your existing language preference or OS locale.

> **SmartScreen:** Windows packages are not Authenticode-signed. If Windows Defender SmartScreen appears, click **More info → Run anyway**.

## macOS (15+, Apple Silicon & Intel)

Choose `aarch64` for Apple Silicon or `x86_64` for Intel:

- **Disk image (`macos-<arch>.dmg`):** Open the `.dmg` and drag `SolideoWorship.app` into a writable Applications folder.
- **Archive (`macos-<arch>.app.tar.gz`):** Extract `SolideoWorship.app` into a writable Applications folder.

> **Gatekeeper:** Beta builds use ad hoc signatures and are not notarized. If macOS blocks the app on first launch, allow it in **System Settings → Privacy & Security**.

## Linux (`x86_64`)

### AppImage (`linux-x86_64.AppImage`)

Bundles FFmpeg libraries (requires glibc 2.35+):

```sh
chmod +x SolideoWorship-<version>-linux-x86_64.AppImage
./SolideoWorship-<version>-linux-x86_64.AppImage
```

If FUSE 2 is not installed on your system, run with:

```sh
APPIMAGE_EXTRACT_AND_RUN=1 ./SolideoWorship-<version>-linux-x86_64.AppImage
```

### Debian / Ubuntu (`linux-x86_64.deb`)

Built for Ubuntu 22.04+ and compatible distributions:

```sh
sudo apt install ./SolideoWorship-<version>-linux-x86_64.deb
```

### Arch / Omarchy (`linux-x86_64.pkg.tar.zst`)

```sh
sudo pacman -U ./SolideoWorship-<version>-linux-x86_64.pkg.tar.zst
```

### Linux Runtime Requirements

- A Wayland or X11 session with Vulkan or OpenGL drivers
- Audio output (ALSA/PulseAudio/PipeWire)
- `xdg-desktop-portal` or `zenity` for native file dialogs

---

## Updating

### In-App Updates

Official **NSIS**, **MSI**, **AppImage**, and writable **macOS `.app`** installations check GitHub Releases at startup (or manually via **Check for updates**):

1. Click **Download update**.
2. Close the projector output and stage display windows.
3. Click **Install and restart**.

The updater verifies the Ed25519 release signature and SHA-256 checksum, prompts to save any edited schedule, and reopens it after restarting. Failed updates leave the previous installation intact.

### Package Managers

For `.deb` and Arch packages, download the newer release package and install it with `apt` or `pacman`.

### Migrating from `beta.3` or Earlier

Older Inno Setup (Windows) and Linux tarball releases do not include the updater:

1. Uninstall the old version before switching installer formats (your data folder and saved `.sdw` schedule files are preserved).
   - **Windows:** To keep an explicit language choice before uninstalling, copy the `language` file from the old install folder to `%LOCALAPPDATA%\SolideoWorship\language`.
   - **Linux:** Run `./install.sh --uninstall` from the old release archive.
2. Install `beta.4` or newer manually once.

---

## Building from Source

Requires [Rust](https://rustup.rs), a C compiler (for bundled SQLite), and FFmpeg development libraries:

- **Windows:** Visual Studio Build Tools and the FFmpeg SDK configured in [`.github/actions/setup-windows-ffmpeg/action.yml`](.github/actions/setup-windows-ffmpeg/action.yml) (`FFMPEG_BIN_DIR`, `FFMPEG_INCLUDE_DIR`, `FFMPEG_LIB_DIR`).
- **macOS:** Xcode Command Line Tools, Homebrew `ffmpeg`, and `pkg-config`.
- **Linux (Debian/Ubuntu):**
  ```sh
  sudo apt-get install libxcb1-dev libasound2-dev pkg-config \
    libavcodec-dev libavfilter-dev libavformat-dev libavutil-dev \
    libswscale-dev libswresample-dev
  ```

Clone and run:

```sh
git clone https://github.com/MikeNoppo/solideoworship-app.git
cd solideoworship-app
cargo run -p sdw-app
```
