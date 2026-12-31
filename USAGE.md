# Quick Usage Guide

## Lyrics Format

When editing song lyrics as plain text:

- Put section headings in square brackets on their own line (e.g. `[Verse 1]`, `[Chorus]`, `[Bridge]`).
- Leave a blank line to start a new slide.
- You can also switch to the visual canvas editor to customize slide boxes, fonts, shadows, and borders per song.

## Bible Translations

Bible texts are not bundled due to copyright. To add a translation:

1. Obtain a **UTF-8 Zefania XML** Bible file.
2. Open **Bible → Manage Bibles** in the app and import the file.

Once imported, you can search by reference—including whole chapters and cross-chapter ranges (for example: `Yoh 3:16-18`, `Mzm 23`, `Kej 1:26-2:3`). Verses are never split in the middle across slides, and a new chapter always starts a new slide.

## Language & Data Directory

### Language

SolideoWorship ships with **English (`en`)** and **Indonesian (`id`)** interfaces. You can override the startup language with the `SDW_LANG` environment variable:

```sh
SDW_LANG=id solideoworship
```

### Data Folders

Your song library, imported Bibles, media cache, settings, and crash-recovery schedule (`recovery.sdw`) are stored in:

| OS | Default Location |
| --- | --- |
| Windows | `%LOCALAPPDATA%\SolideoWorship` |
| macOS | `~/Library/Application Support/SolideoWorship` |
| Linux | `~/.local/share/solideoworship` |

You can override this location with the `SDW_DATA_DIR` environment variable.
