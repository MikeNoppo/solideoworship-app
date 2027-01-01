# AGENTS.md

This file provides guidance to coding agents (Codex, Claude Code, and others) when working with code in this repository. `CLAUDE.md` only imports this file, so edit this one.

## Project

`solideoworship-app` — a worship presenter application (EasyWorship-style) built with [iced](https://iced.rs) 0.14 on Rust edition 2024. The operator drives slides from a control window on the laptop; the congregation sees them on a projector via a second, fullscreen output window, and an optional third window serves as a stage display.

Locked scope decisions: MVP covers **songs/lyrics, Bible verses, and imported media** (images, video, and audio played as schedule items or used as slide backgrounds); **macOS and Windows are equal targets**; no import of existing EasyWorship/OpenLP libraries yet; **runtime performance and memory efficiency are the stated priority**.

## Commands

```sh
cargo run -p sdw-app     # build + launch the app
cargo check              # fast type-check while iterating
cargo test -p sdw-core   # pure domain logic — no GUI needed
cargo test --workspace   # everything, including SQLite against an in-memory database
cargo clippy --all-targets
cargo fmt
```

`cargo clippy` reports a `block v0.1.6` future-incompatibility warning. It comes from a transitive macOS dependency of `display-info`, not from this code.

CI (`.github/workflows/ci.yml`) runs on every push to `main` and every pull request. On Linux, Windows, and macOS it runs `cargo clippy --all-targets -- -D warnings` and `cargo test --workspace` with the toolchain pinned in `rust-toolchain.toml`, plus `cargo check --all-targets` with the MSRV (`rust-version` in `Cargo.toml`). All three use `--profile ci`, which skips dependency optimization and debug info. On Linux only it runs `cargo fmt --check` and `cargo deny check`; the advisories check does not block pull requests and also runs weekly against `main`.

Bump `rust-toolchain.toml` deliberately: a new stable can add clippy lints that fail CI. A `RUSTUP_TOOLCHAIN` environment variable overrides that file. The pinned toolchain is newer than the MSRV, so a std API stabilized after `rust-version` compiles locally and fails CI; check with `cargo +<rust-version> check --workspace --all-targets`. A new dependency must come from crates.io and carry a license from the allow list in `deny.toml`, all of which are GPL-3.0-compatible. Linux builds need `libxcb1-dev` (for `display-info`), `libasound2-dev` (for `cpal`), `pkg-config`, and FFmpeg dev libraries (`libavcodec-dev`, `libavfilter-dev`, `libavformat-dev`, `libavutil-dev`, `libswscale-dev`, `libswresample-dev`); macOS needs Homebrew `ffmpeg` and `pkg-config`; Windows needs the FFmpeg SDK configured in `.github/actions/setup-windows-ffmpeg/action.yml`.

Releases are built by `.github/workflows/release.yml` on a `v*` tag (the tag must equal the workspace `version`) or by hand through `workflow_dispatch`, which only uploads artifacts. A tag produces a **draft** GitHub release; publishing stays manual. A rerun replaces the draft's files and refuses to touch a published release.

- Packaging uses pinned `cargo-packager` 0.11.8 through `packaging/package.py` and `packaging/packager.json`. See README's **Building packages** for native prerequisites and MSI version mapping. Windows NSIS and WiX templates preserve upgrade identity through the product name, main executable name, registry keys, and packager-generated `UpgradeCode`; change these only with an explicit migration. Inno was removed after beta.3; legacy installations migrate manually, keeping their data folders.
- The custom NSIS template probes the bundled executable before changing installed files. MSI updates extract administratively and probe before installation. NSIS preserves user/machine scope and the existing language file; MSI installs per machine and follows the existing data-folder language preference or OS locale. Both ship the bilingual privacy/license agreement.
- NSIS paths need two backslashes before a Handlebars expression (`\\{{...}}`) so the template renders it. `msiexec` receives ordinary Win32 paths with only each property value quoted (`INSTALLDIR="..."`). Keep the canonical file locks and signature verification while adapting paths for its command line.
- `.cargo/config.toml` links the MSVC C runtime statically, so the installed exe does not need the Visual C++ Redistributable. `RUSTFLAGS` silently replaces it, so the release workflow checks the exe's imports with `dumpbin /dependents` and fails on `vcruntime`/`ucrtbase`/`api-ms-win-crt`.
- `main.rs` sets `windows_subsystem = "windows"` only without `debug_assertions`, so a Windows release build has no stderr. `report.rs` covers that gap: `report::run` shows a message box when `iced` returns an error or the main thread panics, and `report::warn` does the same for startup warnings such as an unsupported `language` file; elsewhere both print to stderr. Panics in library jobs are already caught in `work.rs` and reported in the UI, so the panic hook only records main-thread panics.
- Debian and AppImage builds run on Ubuntu 22.04 for the glibc baseline. Pacman builds run natively on Arch because its FFmpeg ABI can differ. Cargo Packager's `pacman` backend only emits a tarball and `PKGBUILD`; `package.py` normalizes prerelease versions and runs `makepkg` to produce an installable `.pkg.tar.zst`. Keep system package files under package-manager ownership; only AppImage is self-updated on Linux.
- macOS beta bundles are signed ad hoc after copying and relinking their non-system dylibs. Finalize the bundle before both DMG creation and archiving; changing its resources afterward invalidates its signature. Stable macOS packaging requires a separate Developer ID/notarization change. Updater archives use USTAR regular files/directories only; the extractor rejects links, traversal and oversized data.
- The updater reuses the existing Ed25519 checksum signing environment, not Cargo Packager's signing system. The installation's package format and target architecture determine the exact release asset. Downloads and helper copies happen on a background worker. Installer smoke tests in `packaging/smoke.py` use a separate test key and temporary Unix installations; Windows system installation tests require disposable Actions runners.
- `APP_ID` in `crates/app/src/windows.rs` must equal the basename of `packaging/linux/solideoworship.desktop` and its `StartupWMClass`; Wayland compositors match windows to the desktop entry (icon, window rules) through it.
- The logo lives in `assets/logo/`: the SVGs are the masters, and `render.sh` (needs `rsvg-convert` and `python3`) regenerates `png/` and `solideoworship.ico`; commit the outputs, CI does not render them. Icons below 48 px use dedicated cuts (`app-icon-16.svg`, `app-icon-24.svg`, and `app-icon-32.svg`, each drawn on whole pixels at its size) because the eight-line mark turns to grey mush there. The Cargo Packager installers/bundles, the exe icon (`crates/app/build.rs` through `winresource`), and Linux hicolor icons all read from it. `logo.rs` redraws the mark with iced containers for the splash and toolbar and rasterizes the 32 px window icon itself, keeping iced free of SVG or image-codec features (`image-without-codecs`); its tests read the SVG masters, so a changed SVG fails `cargo test` until `logo.rs` follows. winit uses the window icon as the Windows small icon (iced has no setting for the large one, so the taskbar may scale it) and as `_NET_WM_ICON` on X11, and ignores it on Wayland and macOS, where the desktop entry or the macOS `.app` bundle provides it.
- Empty-state illustrations live in `assets/illustrations/`: the SVGs are the masters, and `render.sh` (needs `rsvg-convert`) regenerates 280x176 PNGs in `png/`; commit the outputs, CI does not render them. `illustration.rs` embeds those PNGs with `include_bytes!` and decodes them lazily into RGBA `iced::widget::image::Handle`s through `sdw_media::decode_image_bytes`.
- The UI fonts live in `assets/fonts/`: Inter (Regular, Medium, SemiBold, Bold), JetBrains Mono Regular for the lyrics editor, and a Lucide icon font, cut down by `subset.sh` (needs `curl`, `unzip`, `python3`, and `pyftsubset` from fonttools) from pinned, SHA-256-checked releases; commit the outputs, CI does not run it. `style::FONTS` embeds them with `include_bytes!` and `main` registers them before `default_font(Inter)`, so the projector renders the same face on Windows and macOS instead of each system's sans-serif. An icon is a `&str` constant in `icon.rs` drawn as text in the `lucide` family; to add one, put its Lucide name in `ICONS` in `subset.sh` and rerun it, which also prints the code points. Their licenses (OFL-1.1 and ISC) ship next to `LICENSE` through the shared Cargo Packager resources.

## Architecture

Cargo workspace. The split exists to keep iced out of the domain layer's rebuild path — iced is slow to compile, so changing storage, media, or parsing logic should not trigger it.

- `crates/core` (`sdw-core`) — domain types and pure logic. **No iced, no rusqlite.** Unit-testable without a GUI.
- `crates/library` (`sdw-library`) — SQLite storage via `rusqlite` (`bundled` feature, FTS5), content-addressed media file storage (SHA-256 CAS), and `.sdw` schedule file persistence. One `Library` struct is the whole interface; `rusqlite` types never appear in it. Tests go through `Library::open_in_memory()`, not a trait.
- `crates/media` (`sdw-media`) — media decoding, resizing/thumbnails, byte-budgeted image LRU cache, lock-free audio ring buffer (`cpal`), and FFmpeg probing/playback behind the `ffmpeg` feature. Uses `vendor/ac-ffmpeg` (patched via `[patch.crates-io]` in root `Cargo.toml`) to cap FFmpeg filter graphs to one thread and handle PCM streams with unspecified channel layouts.
- `crates/app` (`sdw-app`) — the iced daemon binary (plus the `sdw-updater` helper binary). Video frames are rendered through a custom `wgpu` shader (`render/video_shader.rs`).

Bibles are imported from Zefania XML by a streaming `quick-xml` reader (`zefania.rs`) inside one transaction, so a broken file leaves nothing behind. `NOTE`/`XREF` content is dropped so footnotes never reach the projector. Verses live in a `WITHOUT ROWID` table keyed by `(bible_id, book, chapter, verse)`; a passage lookup is one primary-key range scan, also across chapters, and stops at `PASSAGE_LIMIT` verses so a mistyped range cannot build an endless slide list. A new chapter always starts a new slide. Verse text is searched through `verses_fts`, a contentless FTS5 table (`verses` has no rowid to point at) whose rowid packs `bible_id << 40 | book << 32 | chapter << 16 | verse`; an import indexes its verses in bulk before committing (a per-row trigger more than doubled the import time), a trigger on `bibles` clears them, and a rowid range limits a search to one translation. The Bible tab has one input: a known book name is read as a reference, an unknown one with at least three letters (or anything after a quotation mark) searches the text.

A passage can carry one second translation (`Passage::with_parallel`). It compiles into `Slide::parallel`, whose layout comes from `ScriptureStyle::parallel_layout`, so the renderer still never knows about Bibles. Slides follow the verses of the first translation; `Passage::parallel_verses` assigns every second-translation verse to the first-translation verse of the same chapter that covers its number, and `Library::passage_with_parallel` widens the second range to whole merged verses at both ends, so merged verses are never lost. Verses are paired by number only: translations that count Psalm titles as verse 1 drift apart, and the Bible tab warns through `ParallelMatch::NumberingDiffers` instead of shifting them.

Schema changes are appended to `MIGRATIONS` in `migrate.rs` and tracked with `PRAGMA user_version`. Never edit a migration that has shipped — testers keep their databases between milestones.

### Three windows, one state

The app is an `iced::daemon`, not an `iced::application`, because it drives up to three long-lived windows: the control window, one fullscreen output window for the projector, and one fullscreen stage display for musicians and speakers (a splash window also exists while the app loads). `App` keeps their ids in `control`, `output`, `foldback.window`, and `splash`, and `view(&self, window::Id)` compares the id against the others before falling back to the control view. All windows render from the same state, so the projector can never drift out of sync with the operator's Live pane.

Only one output window can exist at a time. `App::selected` and `OutputSettings::monitor` each hold a single screen, `open_output` does nothing while an output is open, and `select_display` moves an open output by closing it and reopening it after `WindowClosed`. All connected screens are listed, but mirroring the projector to several screens is not implemented.

The stage display is called `foldback` in code (`app_foldback.rs`, `foldback_dialog.rs`, `render/foldback.rs`) because `stage` already means the slide canvas there. The UI calls it "Stage display".

- It shows the current slide's text, the section, the clock, a countdown or stopwatch, and an operator message, in a fixed high-contrast layout that ignores the slide's own colours, sizes, and media. It keeps the lyrics while the projector is on Black, Clear, or Logo and names that mode instead.
- The projector wins a shared screen: a screen the open output uses cannot be picked for the stage, and opening or moving the output onto the stage screen closes the stage display with a notice. Losing one of the two screens never closes the other window. `Escape` closes only the stage display when pressed there (`Message::EscapePressed` carries the window).
- "On air", the LIVE badge, and media playback depend on `output` only. `App::is_presenting` covers both windows and blocks update installation.
- iced rebuilds and redraws every window after each message, including every video frame. The font size that fills the screen is therefore searched in `App::fit_foldback`, and only when the slide, message, or window size changes, never in `view`.
- The clock and timer text is formatted by `Message::FoldbackTick`: every second while the timer runs and the stage window or its dialog is open, every five seconds while only the clock is visible, otherwise not at all. `FoldbackTimer` in `sdw-core` takes the current `Instant` as an argument. `jiff` is there because std cannot read the local time; its `tzdb-bundle-platform` feature ships the time zone data Windows lacks.

### Unifying slide abstraction

Songs, scripture, and media items all compile into a `SlideDeck` of `Slide`s. A schedule entry keeps its source `ScheduledItem` (the `ScheduleItem` plus an optional background) next to the compiled deck, so decks can be recompiled when slide limits or styles change. The live engine and the renderer are meant to know only `Slide` — never where it came from. Adding slide decks or other content later should mean adding a compiler, not touching the live engine. Keep this boundary intact.

Background media resolves in one order: a media item's own `Slide::media`, then the schedule item's background (`SlideDeck::background`, set by dragging media onto a schedule row), then the theme's global `background_media` ("Song bg"/"Bible bg"). An item background lives in the schedule and its `.sdw` file (format version 3, written only when an item has one; version 4 only for presentations, version 5 only when a passage spans chapters or carries a second translation), never in the song library. `SlideDeck::background_or` applies that order for the preview. Go Live folds it into the `live_theme` snapshot, so a background dropped onto the live item reaches the projector on the next Go Live.

### Internationalisation

UI copy never appears as a literal in code. It lives in `crates/app/locales/<code>.json`; `en.json` is the source of truth. `crates/app/build.rs` turns the locales into nested `Strings` structs of `&'static str` plus one static table per language, so views read `i18n::t().section.key` and `text(..)` stays `Fragment::Borrowed` (rule 3 below). An unknown key, a mismatched `{placeholder}`, or leading/trailing whitespace in a translation fails the build; a missing or empty value falls back to English with a `cargo:warning`. Keep separators and spacing in the layout code, not in translations, and put a label used in several places under `common` instead of duplicating it. Counts use `_one`/`_other` key pairs picked with `i18n::plural`. Placeholders are filled with `i18n::fill`, only where a `String` is built anyway (status messages, errors), never for static labels. Fields never read trigger `dead_code`, which flags unused keys. Keys are snake_case; Rust keywords are emitted as raw identifiers (`t().theme.r#type`).

The language is chosen once in `main` (`SDW_LANG`, then the `language`/`language.txt` file in the data dir, then, on Windows only, the same file next to the executable, both decoded from UTF-8 or UTF-16, then the OS locale via `sys-locale` — already compiled in through cosmic-text — then English) and stored in a `OnceLock`. The sources are consulted lazily in that order, so a later file is not even read once an earlier source decides. There is no in-app switcher by design — the NSIS installer writes `{app}\language` — which is why `t()` can be a global instead of state threaded through every `view`. The installer writes next to the executable, not into the data dir, because an all-users install runs elevated and `%LOCALAPPDATA%` would then belong to the administrator, not the operator.

`sdw-core`, `sdw-library`, and `sdw-media` stay free of i18n: their `Display` impls are English developer messages. The app maps their error variants to translated text through `i18n::Localize`, and enum labels through `i18n::Label` — both live in `i18n.rs`. The library error enums are deliberately not `#[non_exhaustive]`, so a new variant fails to compile until it is translated. Bible book names and abbreviations in `crates/core/src/bible.rs` are Indonesian *data* used by the reference parser, not UI copy; localizing them is deferred.

### Performance rules (deliberate, not incidental)

1. Never load the whole library into memory. Song lists hold `(id, title)`; full lyrics load on selection. Bible verses are queried per displayed range. Imported media files live in CAS on disk; decoded thumbnails and stage images are bounded by a byte-budgeted LRU cache (`128 MiB`), and video frames are recycled through `FramePool`.
2. Prefer `Box<str>`/`Arc<str>` over `String` for immutable text; share decks with `Arc`, do not clone contents.
3. `view` must borrow, not clone: `text(&slide.body)` yields `Fragment::Borrowed`; `text(slide.body.clone())` allocates on every redraw.
4. `scrollable` does not virtualize — every child is laid out. Bound result lists (`SONG_LIMIT` for song search and media lists, `PREVIEW_LIMIT` for the Bible tab, `SEARCH_LIMIT` for verse text results). Do not reach for `lazy` to fix a long list: in 0.14 it only skips rebuilding the subtree, layout still runs every pass (`Widget::layout` in `iced_widget-0.14.2/src/lazy.rs`), and its content must be owned, which breaks rule 3. Slide lists of a deck stay unbounded because the operator must reach every slide. Measured on a release build (Xvfb software rendering, i5-12600H): one slide change costs about 56 ms CPU with Mzm 119 (176 slides) in Preview and Live versus 52 ms with a 5-slide deck, so rendering dominates and the lists add roughly 3.5 ms. Re-measure on a low-end laptop before adding custom virtualization.
5. Reactive rendering is on by default in 0.14. Do not add per-frame subscriptions unless animating, and never enable the `unconditional-rendering` feature.

## Platform pitfalls already hit (verified by testing, not assumed)

**Projector fullscreen must be set at window creation.** `window::open` with windowed settings followed by `window::set_mode(id, Mode::Fullscreen)` is flaky on macOS: winit's `set_fullscreen` silently returns for `Fullscreen::Borderless(None)` when `current_monitor_inner()` is still `None`, which happens when the window is not yet attached to a screen. Measured 1 failure in 3 runs. Setting `fullscreen: true` together with `position` in `window::Settings` succeeded 3 of 3. See [windows.rs](crates/app/src/windows.rs). Do not set `level` or `resizable` on the output window — macOS resets the level and forces a `Titled|Resizable` style mask when entering fullscreen.

**`display-info` coordinate units differ by platform.** macOS reports `CGDisplayBounds` (logical points) and Linux divides by scale factor itself, but Windows reports `DEVMODE` physical pixels. iced always treats `Position::Specific` as logical points, so only Windows needs dividing. See [display.rs](crates/app/src/display.rs).

**`Cmd+Q` on macOS cannot be intercepted.** winit's default app menu (iced never disables it) calls `-[NSApp terminate:]`; winit then closes every window directly and exits without a `CloseRequested`, so the unsaved-changes prompt never runs. That is why the schedule is mirrored to `recovery.sdw` whenever it is dirty ([recovery.rs](crates/app/src/recovery.rs)) and restored on the next start.

**iced has no monitor enumeration** — only `window::monitor_size` for the window's current monitor. Hence the `display-info` dependency.

**iced text has no outline or shadow.** `core::text::Text` has no such field. Lyric readability over busy backgrounds needs a scrim/panel or offset text layers.

## iced 0.14 API notes

Most iced material online targets 0.12/0.13 and will not compile here.

- No `Sandbox`/`Application` trait to implement — an app is an update fn and a view fn.
- `iced::run(update, view)` takes two args and requires `State: Default`; it is shorthand for `iced::application(State::default, update, view).run()`. Title, theme, subscription, and scale factor are builder methods on `application(..)`/`daemon(..)`.
- `Command` no longer exists; async work returns `Task`.
- Borrowed widget trees need an explicit lifetime: `Column<'_, Message>`.
- **Never block inside `Task::perform`.** With the `smol` feature, task futures, subscription streams, and event forwarding share smol's single executor thread, and events reach `listen_with` through a bounded channel that drops on overflow. A slow query there loses operator key presses. SQLite goes through `work::Store::run` (one dedicated thread, FIFO); other blocking work goes through `work::background`.
- Native file dialogs (`rfd`) are built inside `window::run(control_id, ..)`. That closure runs on the event-loop thread, which macOS requires for AppKit, and it parents the dialog to the control window. The returned future is then awaited with `Task::perform`.
- `text_input` without `on_submit` lets Enter through as `Status::Ignored`, and `text_editor` never captures Escape. Global shortcuts would fire while typing, so every `text_input` gets an `on_submit` (in dialogs it submits the form), and while a dialog is open the subscription swaps to dialog-only shortcuts. There Escape never reaches `OutputDismissed`; it becomes `ModalDismissed`, which closes the song editor only when nothing was changed (typed lyrics are never thrown away by a stray key) and cancels the unsaved-changes prompt.
- Async results that belong to a dialog carry `App::modal_ticket` from when the request was sent. Apply them to the open dialog only when the ticket still matches; the operator may have closed it and opened another meanwhile.
- Do not wrap interactive widgets in `responsive`. It rebuilds its content on every layout, so a hovered button inside loses its status and requests a redraw forever: measured at about 86 % CPU while idle with the cursor over a preview thumbnail, and keyboard input stopped arriving under Xvfb. The preview grid and media views size themselves from the control window width (tracked through `window::resize_events`) and the resolved resizable pane widths (`panes::PaneWidths` / `splitter.rs`). `responsive` around content that does not react to the cursor, such as `slide::stage`, is fine.
- `pick_list` shows one plain string per option, so the screen and schedule menus use `popover.rs`, a small overlay widget anchored under its button that closes on an outside click or Escape. It needs iced's `advanced` feature, which is a feature flag of the existing dependency, not a new crate.

Check the version resolved in `Cargo.lock` and read the crate source in `~/.cargo/registry` rather than assuming an API exists.

## Conventions

Code, identifiers, comments, test names, and docs are written in English. UI copy goes in the locale files (see Internationalisation), never in code. Follow the global comment rules — comments explain *why*, not *what*. Never update `README.md` unless explicitly instructed by the user.
