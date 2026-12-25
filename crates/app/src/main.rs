#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_update;
mod bible_manager;
mod bible_tab;
mod bug_report;
mod captions;
mod display;
mod drag;
mod editor;
mod files;
mod focus;
mod i18n;
mod icon;
mod illustration;
mod logo;
mod media_engine;
mod message;
mod panes;
mod paths;
mod popover;
mod recovery;
mod render;
mod report;
mod schedule;
mod splitter;
mod style;
mod theme_dialog;
mod ui;
mod windows;
mod work;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use iced::keyboard::{self, key::Named};
use iced::widget::operation;
use iced::{Element, Subscription, Task, Theme, event, window};
use sdw_app::update::Restart;
use sdw_core::settings::{UI_SCALE_DEFAULT, step_ui_scale};
use sdw_core::slide::{ContentKind, Slide};
use sdw_core::theme::SlideTheme;
use sdw_core::transition::TransitionSpec;
use sdw_core::{
    BackgroundMedia, MediaKind, OutputState, Presentation, ScheduleItem, Settings, Song,
};
use sdw_library::{MediaId, MediaSummary, SongId, SongSummary, schedule_file};
use sdw_media::PlaybackState;

use crate::app_update::{ExitHandoff, Updater};
use crate::bible_manager::BibleManager;
use crate::bible_tab::BibleTab;
use crate::bug_report::BugReport;
use crate::captions::Captions;
use crate::display::Display;
use crate::editor::Editor;
use crate::files::{SaveFailure, SaveTarget};
use crate::i18n::{fill, t};
use crate::media_engine::{MediaEngine, MediaEvent, MediaSlot, ViewportSlot};
use crate::message::{
    LibraryTab, MediaDrop, MediaView, Menu, Message, Notice, OpenedSchedule, Pending,
    StartupLibrary, Step, UnsavedChoice, Zoom,
};
use crate::recovery::Recovery;
use crate::render::slide::MediaBackdrop;
use crate::render::transition::{Frame, Playback, Scene};
use crate::report::CrashRecord;
use crate::schedule::{Entry, Schedule};
use crate::theme_dialog::ThemeDialog;
use crate::work::{Outcome, Store};

// The splash stays up at least this long even if loading finishes sooner, so it
// does not flash and vanish. Measured from when its window actually opens, not from
// process start: wgpu initialisation alone takes hundreds of milliseconds before
// anything is visible.
const SPLASH_MINIMUM: Duration = Duration::from_millis(1200);
const SPLASH_STEP: Duration = Duration::from_millis(SPLASH_MINIMUM.as_millis() as u64 / 3);

const SONG_LIMIT: usize = 100;

const TOAST_TIME: Duration = Duration::from_secs(6);

const IMPORT_BUFFER: usize = 64 * 1024;

const QUIT_FLUSH: Duration = Duration::from_secs(2);
const ZOOM_SAVE_DELAY: Duration = Duration::from_millis(350);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

const DEFAULT_SPLIT: f32 = 0.55;
const MIN_SPLIT: f32 = 0.32;
const MAX_SPLIT: f32 = 0.75;
const SPLIT_SCALE: f32 = 1000.0;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(OsStr::to_str) {
        Some("--update-probe") => {
            return if args
                .next()
                .is_some_and(|version| version == env!("CARGO_PKG_VERSION"))
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Some("--apply-staged-update") if cfg!(target_os = "linux") => {
            return sdw_app::update::run_helper();
        }
        _ => {}
    }
    i18n::init(
        &paths::language_file(),
        paths::installed_language_file().as_deref(),
    );

    let restart = Restart::from_args();
    let handoff = ExitHandoff::default();
    let app_handoff = handoff.clone();
    let exit = report::run(move || {
        style::FONTS
            .into_iter()
            .fold(
                iced::daemon(
                    move || App::boot(restart.as_ref(), app_handoff.clone()),
                    App::update,
                    App::view,
                ),
                |daemon, font| daemon.font(font),
            )
            .default_font(style::INTER)
            .title(App::title)
            .theme(App::theme)
            .scale_factor(App::scale_factor)
            .subscription(App::subscription)
            .run()
    });
    if exit == ExitCode::SUCCESS
        && let Some(handoff) = handoff.lock().expect("update handoff poisoned").take()
        && handoff.commit().is_err()
    {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(t().update.title)
            .set_description(t().update.install_failed)
            .show();
        return ExitCode::FAILURE;
    }
    exit
}

fn open_schedule(path: PathBuf) -> Task<Outcome<OpenedSchedule>> {
    work::background(move || {
        let items = schedule_file::open(&path).map_err(work::describe)?;
        let modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        Ok((path, items, modified))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Splash,
    Operator,
}

#[derive(Debug, Clone, PartialEq)]
enum Drag {
    Row {
        from: usize,
        over: usize,
    },
    Song {
        id: SongId,
        title: Box<str>,
        cursor: iced::Point,
        target: Option<usize>,
    },
    Media {
        id: MediaId,
        title: Arc<str>,
        kind: MediaKind,
        cursor: iced::Point,
        target: Option<MediaDrop>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ScheduleMenu {
    position: iced::Point,
    target: Option<usize>,
    add_open: bool,
}

enum Toast {
    Saved {
        id: SongId,
        text: Box<str>,
    },
    Deleted(Box<str>),
    Done(Box<str>),
    Removed {
        index: usize,
        entry: Box<Entry>,
        text: Box<str>,
    },
}

impl Toast {
    fn saved(&self) -> Option<SongId> {
        match self {
            Self::Saved { id, .. } => Some(*id),
            Self::Deleted(_) | Self::Done(_) | Self::Removed { .. } => None,
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::Saved { text, .. }
            | Self::Deleted(text)
            | Self::Done(text)
            | Self::Removed { text, .. } => text,
        }
    }
}

#[derive(Clone, Copy)]
struct ScheduleSave {
    id: u64,
    pending: Option<Pending>,
}

enum Modal {
    Editor(Box<Editor>),
    Theme(Box<ThemeDialog>),
    Unsaved(Pending),
    Bibles(Box<BibleManager>),
    Report(Box<BugReport>),
}

#[derive(Default)]
struct App {
    phase: Phase,
    splash: Option<window::Id>,
    splash_ready: bool,
    control: Option<window::Id>,
    control_width: f32,
    control_height: f32,
    control_ready: bool,
    startup_output_done: bool,
    updater: Updater,
    exit_handoff: ExitHandoff,
    resume_schedule: Option<PathBuf>,
    resume_pending: bool,
    output: Option<window::Id>,
    output_display: Option<u32>,
    reopen_output: bool,

    displays: Vec<Display>,
    displays_loaded: bool,
    splash_step: u8,
    splash_waiting: bool,
    splash_elapsed: bool,
    selected: Option<u32>,
    screens_error: Option<Box<str>>,
    disconnected: Option<Box<str>>,
    menu: Option<Menu>,
    schedule_menu: Option<ScheduleMenu>,
    notices: Vec<Notice>,

    store: Store,
    recovery: Recovery,
    recovery_loaded: bool,
    pending_crash: Option<CrashRecord>,
    fonts_loaded: bool,
    library_ready: bool,
    library_unavailable: Option<Box<str>>,
    library_error: Option<Box<str>>,

    song_count: Option<usize>,
    song_results: Vec<SongSummary>,
    song_results_query: Box<str>,
    songs_truncated: bool,
    pick_first_song: bool,
    song_click: Option<(SongId, Instant)>,
    preview_ticket: u64,
    modal: Option<Modal>,
    toast: Option<Toast>,
    toast_serial: u64,
    flash: Option<Box<str>>,
    flash_serial: u64,
    zoom_save_serial: u64,
    zoom_save_pending: Option<u16>,
    hovered_row: Option<usize>,
    drag: Option<Drag>,
    split_ratio: f32,
    pane_widths: panes::PaneWidths,
    modal_ticket: u64,
    schedule_save_id: u64,
    schedule_save: Option<ScheduleSave>,
    saved_at: Option<SystemTime>,
    bible: BibleTab,
    schedule: Schedule,
    settings: Settings,
    live: Option<Presentation>,
    live_entry: Option<u64>,
    live_generation: u64,
    live_theme: SlideTheme,
    live_sections: Vec<Box<str>>,
    playback: Option<Playback>,

    output_state: OutputState,
    library_tab: LibraryTab,
    search: String,
    captions: Captions,

    media: MediaEngine,
    media_results: Vec<MediaSummary>,
    media_imports_in_flight: usize,
    media_filter: Option<MediaKind>,
    media_view: MediaView,
    media_search: String,
    media_click: Option<(MediaId, Instant)>,
    preview_media_missing: bool,
    live_media_missing: bool,
}

impl App {
    fn boot(restart: Option<&Restart>, exit_handoff: ExitHandoff) -> (Self, Task<Message>) {
        let (id, opened) = window::open(windows::splash());

        let mut app = Self {
            splash: Some(id),
            exit_handoff,
            startup_output_done: restart.is_some(),
            resume_schedule: restart.and_then(|state| state.schedule.clone()),
            store: Store::spawn(paths::library_file()),
            recovery: Recovery::new(paths::recovery_file()),
            ..Self::default()
        };
        if let Some(restart) = restart {
            if restart.failed {
                app.notify(Notice::Failure(t().update.install_failed.into()));
            } else {
                app.flash(t().update.installed.to_owned());
            }
        }
        let library_opened = app.store.run(startup_library, Message::LibraryOpened);
        let recovery_path = app.recovery.path().to_path_buf();
        let recovery_loaded =
            work::background(move || recovery::load(&recovery_path)).map(Message::RecoveryLoaded);
        let crash_path = paths::crash_file();
        let crash_loaded =
            work::background(move || Ok(report::load_crash(&crash_path))).map(Message::CrashLoaded);
        let fonts_loaded = work::background(|| {
            render::fonts::warm();
            Ok(())
        })
        .map(|_| Message::FontsLoaded);

        (
            app,
            Task::batch([
                opened.map(|_| Message::SplashOpened),
                load_displays(),
                library_opened,
                recovery_loaded,
                crash_loaded,
                fonts_loaded,
            ]),
        )
    }

    fn title(&self, window: window::Id) -> String {
        if self.output == Some(window) {
            return t().app.output_window_title.to_owned();
        }

        let marker = if self.schedule.is_dirty() { "● " } else { "" };

        match self.schedule.path().and_then(Path::file_stem) {
            Some(name) => format!("{marker}{} — SolideoWorship", name.to_string_lossy()),
            None => format!("{marker}SolideoWorship"),
        }
    }

    fn theme(&self, _window: window::Id) -> Theme {
        style::THEME.clone()
    }

    fn scale_factor(&self, window: window::Id) -> f32 {
        if self.control == Some(window) {
            self.ui_scale_factor()
        } else {
            1.0
        }
    }

    fn ui_scale_factor(&self) -> f32 {
        f32::from(self.settings.general.ui_scale) / 100.0
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if self.updater.installing() && !matches!(&message, Message::WindowClosed(_)) {
            return Task::none();
        }
        let refreshes_captions = message.refreshes_captions();
        let task = self.handle(message);

        if !refreshes_captions {
            return task;
        }

        self.sync_recovery();
        let media_task = self.sync_media();

        let mut captions = std::mem::take(&mut self.captions);
        captions.refresh(self);
        self.captions = captions;

        Task::batch([task, media_task])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::AnimationFrame(now) => {
                if let Some(playback) = &mut self.playback {
                    playback.advance(now);
                    if !playback.is_active() {
                        self.playback = None;
                    }
                }
                if let Some(Modal::Theme(dialog)) = &mut self.modal {
                    dialog.advance_animation(now);
                }
                Task::none()
            }
            Message::SplashOpened => {
                self.splash_ready = true;
                Task::none()
            }
            Message::SplashElapsed => {
                match self.splash_step {
                    0 if self.displays_loaded => {
                        self.splash_step = 1;
                        self.splash_waiting = false;
                    }
                    1 if self.library_ready => {
                        self.splash_step = 2;
                        self.splash_waiting = false;
                    }
                    0 | 1 => self.splash_waiting = true,
                    _ => self.splash_elapsed = true,
                }
                self.leave_splash()
            }
            Message::ControlOpened => {
                self.control_ready = true;
                let close_splash = match self.splash.take() {
                    Some(id) => window::close(id),
                    None => Task::none(),
                };
                Task::batch([close_splash, self.startup_output(), Updater::start()])
            }

            Message::LibraryOpened(result) => {
                self.library_ready = true;
                let mut media_thumbs = Task::none();

                match result {
                    Ok(startup) => {
                        let StartupLibrary {
                            settings,
                            mut songs,
                            song_count,
                            bibles,
                            bible_index,
                            media,
                        } = *startup;
                        self.settings = settings;
                        style::set_shadows(self.settings.general.shadows);
                        report::ping_telemetry(self.settings.general.telemetry);
                        self.schedule.recompile(&self.settings.styles);
                        self.bible.set_style(&self.settings.styles.scripture);
                        self.resolve_monitor();

                        self.songs_truncated = songs.len() > SONG_LIMIT;
                        songs.truncate(SONG_LIMIT);
                        self.song_results = songs;
                        self.song_results_query = Box::default();
                        self.song_count = Some(song_count);
                        self.media_results = media;
                        media_thumbs = self.request_media_thumbnails();

                        let _ = self.bible.set_bibles(bibles);
                        if let Some((bible, index)) = bible_index {
                            self.bible.set_index(bible, index);
                        }
                    }
                    Err(error) => {
                        self.library_unavailable = Some(sentence(t().notice.library_body, &error));
                        self.notify(Notice::Library);
                    }
                }

                Task::batch([self.leave_splash(), self.startup_output(), media_thumbs])
            }

            Message::RecoveryLoaded(result) => {
                self.recovery_loaded = true;
                match result {
                    Ok(Some(items)) if self.schedule.is_empty() => {
                        self.schedule.restore(items, &self.settings.styles);
                        self.schedule.select(0);
                        self.notify(Notice::Recovered);
                    }
                    Ok(_) => {}
                    Err(error) => self.notify(Notice::Failure(error)),
                }

                self.recovery.activate();
                if let Some(path) = self.resume_schedule.take()
                    && !self.schedule.is_dirty()
                {
                    self.resume_pending = true;
                    return open_schedule(path).map(Message::UpdateScheduleOpened);
                }
                self.leave_splash()
            }
            Message::CrashLoaded(result) => {
                if let Ok(Some(crash)) = result {
                    self.pending_crash = Some(crash);
                    self.notify(Notice::Crash);
                }
                Task::none()
            }
            Message::Update(event) => self.update_event(event),
            Message::UpdateScheduleOpened(result) => {
                self.resume_pending = false;
                let _ = self.handle(Message::ScheduleOpened(result));
                self.leave_splash()
            }
            Message::FontsLoaded => {
                self.fonts_loaded = true;
                self.leave_splash()
            }

            Message::DisplaysRequested => {
                self.dismiss_menus();
                load_displays()
            }
            Message::DisplaysLoaded(Ok(displays)) => {
                self.displays_loaded = true;
                self.screens_error = None;
                self.notices.retain(|notice| *notice != Notice::Screens);
                let task = self.apply_displays(displays);

                Task::batch([task, self.leave_splash(), self.startup_output()])
            }
            Message::DisplaysLoaded(Err(error)) => {
                self.displays_loaded = true;
                self.displays.clear();
                self.selected = None;
                self.screens_error = Some(sentence(t().notice.screens_body, &error));
                self.notify(Notice::Screens);

                Task::batch([self.leave_splash(), self.startup_output()])
            }
            Message::DisplaySelected(id) => {
                let Some(display) = self.displays.iter().find(|display| display.id == id) else {
                    return Task::none();
                };
                let preference = display.preference();
                self.settings.output.monitor = Some(preference.clone());
                self.dismiss_menus();
                self.reconnected();
                let save = self.store.run(
                    move |library| {
                        let mut settings = library.settings()?;
                        settings.output.monitor = Some(preference);
                        library.save_settings(&settings)
                    },
                    Message::MonitorSaved,
                );
                Task::batch([self.select_display(id), save])
            }
            Message::MenuToggled(menu) => {
                self.schedule_menu = None;
                self.menu = (self.menu != Some(menu)).then_some(menu);
                Task::none()
            }
            Message::MenuDismissed => {
                self.dismiss_menus();
                Task::none()
            }
            Message::NoticeDismissed(notice) => {
                if notice == Notice::Crash {
                    self.clear_pending_crash();
                } else {
                    self.notices.retain(|shown| *shown != notice);
                }
                Task::none()
            }

            Message::OutputRequested => self.open_output(),
            Message::OutputOpened(id) => {
                if self.live.is_some()
                    && matches!(self.output_state, OutputState::Show | OutputState::Clear)
                {
                    self.media.play(MediaSlot::Live);
                }
                windows::go_fullscreen(id)
            }
            Message::OutputDismissed => {
                if self.drag.take().is_some() {
                    return Task::none();
                }
                self.reopen_output = false;
                self.close_output()
            }
            // Output state transitions are gated here, not in the view, so the keyboard
            // path and the button path obey the same conditions.
            Message::OutputStateChanged(state) => {
                if self.output.is_some() {
                    self.change_output_state(state);
                }
                Task::none()
            }
            Message::OutputStateToggled(state) => {
                if self.output.is_some() {
                    self.change_output_state(self.output_state.toggled(state));
                }
                Task::none()
            }

            Message::WindowCloseRequested(id) if self.control == Some(id) => {
                self.guard(Pending::Quit)
            }
            Message::WindowCloseRequested(id) => {
                if self.output == Some(id) {
                    self.reopen_output = false;
                    self.playback = None;
                }
                window::close(id)
            }
            Message::WindowClosed(id) => self.window_closed(id),
            Message::WindowResized(id, size) => {
                if self.control == Some(id) {
                    self.control_width = size.width;
                    self.control_height = size.height;
                }
                Task::none()
            }
            Message::SplitResized(ratio) => {
                if ratio.is_finite() {
                    self.split_ratio = ratio.clamp(MIN_SPLIT, MAX_SPLIT);
                }
                Task::none()
            }
            Message::SplitReset => {
                self.split_ratio = DEFAULT_SPLIT;
                Task::none()
            }
            Message::PaneResized(pane, width) => {
                self.pane_widths.set(pane, width, self.control_width);
                Task::none()
            }
            Message::PaneReset(pane) => {
                self.pane_widths.reset(pane);
                Task::none()
            }

            Message::ScheduleRemoved(index) => {
                self.remove_entry(index);
                Task::none()
            }
            Message::ScheduleMoved(from, to) => {
                self.dismiss_menus();
                self.schedule.move_entry(from, to);
                Task::none()
            }
            Message::ScheduleDuplicated(index) => {
                self.dismiss_menus();
                if self.schedule.duplicate(index).is_some() {
                    self.preview_ticket += 1;
                }
                Task::none()
            }
            Message::ScheduleBackgroundCleared(index) => {
                self.dismiss_menus();
                let _ = self
                    .schedule
                    .set_background(index, None, &self.settings.styles);
                Task::none()
            }
            Message::ScheduleContextMenu(target, position) => {
                if self.modal.is_some() {
                    return Task::none();
                }
                self.menu = None;
                let valid = target.filter(|&index| index < self.schedule.entries().len());
                if let Some(index) = valid {
                    self.preview_ticket += 1;
                    self.schedule.select(index);
                }
                self.schedule_menu = Some(ScheduleMenu {
                    position,
                    target: valid,
                    add_open: false,
                });
                Task::none()
            }
            Message::ScheduleAddSubmenu(open) => {
                if let Some(menu) = &mut self.schedule_menu {
                    menu.add_open = open;
                }
                Task::none()
            }
            Message::ScheduleScriptureRequested => {
                self.dismiss_menus();
                self.library_tab = LibraryTab::Scripture;
                operation::focus(bible_tab::INPUT)
            }
            Message::RowHovered(row) => {
                self.hovered_row = row;
                Task::none()
            }
            Message::DragStarted(index) => {
                self.dismiss_menus();
                self.preview_ticket += 1;
                self.schedule.select(index);
                self.drag = Some(Drag::Row {
                    from: index,
                    over: index,
                });
                Task::none()
            }
            Message::DragOver(index) => {
                if let Some(Drag::Row { over, .. }) = &mut self.drag {
                    *over = index;
                }
                Task::none()
            }
            Message::SongDragStarted(id, cursor) => {
                self.dismiss_menus();
                self.hovered_row = None;
                let title = self
                    .song_results
                    .iter()
                    .find(|song| song.id == id)
                    .map(|song| song.title.clone())
                    .unwrap_or_default();
                self.drag = Some(Drag::Song {
                    id,
                    title,
                    cursor,
                    target: None,
                });
                Task::none()
            }
            Message::MediaDragStarted(id, cursor) => {
                let Some(summary) = self.media_results.iter().find(|item| item.id == id) else {
                    return Task::none();
                };
                let (title, kind) = (Arc::clone(&summary.title), summary.kind);
                self.dismiss_menus();
                self.hovered_row = None;
                self.drag = Some(Drag::Media {
                    id,
                    title,
                    kind,
                    cursor,
                    target: None,
                });
                Task::none()
            }
            Message::DragMoved(window, position) => {
                if self.control.is_some_and(|control| control != window) {
                    return Task::none();
                }
                if let Some(Drag::Song { cursor, .. } | Drag::Media { cursor, .. }) = &mut self.drag
                {
                    *cursor = position;
                }
                Task::none()
            }
            Message::DragEnteredSchedule => {
                let end = self.schedule.entries().len();
                match &mut self.drag {
                    Some(Drag::Song { target, .. }) if target.is_none() => *target = Some(end),
                    Some(Drag::Media { target, .. }) if target.is_none() => {
                        *target = Some(MediaDrop::Insert(end));
                    }
                    _ => {}
                }
                Task::none()
            }
            Message::DragExitedSchedule => {
                match &mut self.drag {
                    Some(Drag::Song { target, .. }) => *target = None,
                    Some(Drag::Media { target, .. }) => *target = None,
                    _ => {}
                }
                Task::none()
            }
            Message::SongDropTarget(next) => {
                if let Some(Drag::Song { target, .. }) = &mut self.drag {
                    *target = next;
                }
                Task::none()
            }
            Message::MediaDropTarget(next) => {
                if let Some(Drag::Media { target, .. }) = &mut self.drag {
                    *target = next;
                }
                Task::none()
            }
            Message::DragEnded => match self.drag.take() {
                Some(Drag::Row { from, over }) => {
                    self.schedule.move_entry(from, over);
                    Task::none()
                }
                Some(Drag::Song {
                    id,
                    target: Some(index),
                    ..
                }) => {
                    self.preview_ticket += 1;
                    self.store.run(
                        move |library| library.song(id),
                        move |result| Message::SongInserted(index, id, result),
                    )
                }
                Some(Drag::Media {
                    id,
                    target: Some(drop),
                    ..
                }) => {
                    self.apply_media_drop(id, drop);
                    Task::none()
                }
                Some(Drag::Song { target: None, .. } | Drag::Media { target: None, .. }) | None => {
                    Task::none()
                }
            },
            Message::SelectedRemoved => {
                if let Some(index) = self.schedule.selected() {
                    self.remove_entry(index);
                }
                Task::none()
            }
            Message::PreviewSlideSelected(index) => {
                if let Some(preview) = self.schedule.preview_mut() {
                    let _ = preview.go_to(index);
                }
                Task::none()
            }
            Message::LiveSlideSelected(index) => {
                self.navigate_live(index);
                Task::none()
            }
            Message::LiveMoved(step) => {
                if let Some(live) = &self.live {
                    let index = step.target_index(live);
                    if let Some(index) = index {
                        self.navigate_live(index);
                    }
                }
                Task::none()
            }
            Message::SectionShortcutRequested(window, shortcut) => {
                if self.modal.is_some() || self.live.is_none() {
                    return Task::none();
                }
                if self.output == Some(window) {
                    self.navigate_section(shortcut);
                } else if self.control == Some(window) {
                    let ticket = self.modal_ticket;
                    let generation = self.live_generation;
                    return focus::any_input().map(move |focused| {
                        Message::SectionShortcutChecked(shortcut, ticket, generation, focused)
                    });
                }
                Task::none()
            }
            Message::SectionShortcutChecked(shortcut, ticket, generation, focused) => {
                if !focused
                    && self.modal.is_none()
                    && ticket == self.modal_ticket
                    && generation == self.live_generation
                {
                    self.navigate_section(shortcut);
                }
                Task::none()
            }
            Message::GoLive => {
                self.dismiss_menus();
                if self.schedule.preview().is_some() {
                    self.prepare_playback();
                }
                // The deck is shared through an Arc, so going live copies no slides.
                if let Some(preview) = self.schedule.preview() {
                    let mut live = Presentation::new(preview.share());

                    if let Some(live) = &mut live {
                        let _ = live.go_to(preview.index());
                    }

                    let theme = self.settings.styles.theme(preview.deck().kind);
                    self.live_theme = SlideTheme {
                        background_media: preview.deck().background_or(theme).cloned(),
                        ..theme.clone()
                    };
                    self.live_sections = preview
                        .slides()
                        .iter()
                        .map(|slide| {
                            slide
                                .label
                                .as_deref()
                                .unwrap_or(t().slides.fallback_label)
                                .to_uppercase()
                                .into_boxed_str()
                        })
                        .collect();
                    self.live_generation = self.live_generation.wrapping_add(1);
                    self.live = live;
                    self.live_entry = self.schedule.preview_entry().map(Entry::key);
                    if let Some(live_ref) = &self.live
                        && live_ref.deck().kind == ContentKind::Media
                        && let Some(media) = live_ref.current().media.as_ref()
                        && self.media.slot_sha256(MediaSlot::Live) == Some(&media.sha256)
                    {
                        self.media.seek_immediate(MediaSlot::Live, 0);
                        if self.output.is_some()
                            && matches!(self.output_state, OutputState::Show | OutputState::Clear)
                        {
                            self.media.play(MediaSlot::Live);
                        }
                    }
                    if self.live.is_some()
                        && self.settings.general.advance_after_go_live
                        && let Some(index) = self.schedule.selected()
                    {
                        self.schedule.select(index + 1);
                    }
                    self.transition_live(self.settings.transitions.slides);
                }
                Task::none()
            }

            Message::LibraryTabSelected(tab) => {
                if self.menu == Some(Menu::MediaView) {
                    self.menu = None;
                }
                self.library_tab = tab;
                match tab {
                    LibraryTab::Songs => self.search_songs(),
                    LibraryTab::Media => self.request_media_thumbnails(),
                    LibraryTab::Scripture => Task::none(),
                }
            }
            Message::SearchChanged(query) => {
                self.search = query;
                self.pick_first_song = false;
                self.search_songs()
            }
            Message::SearchSubmitted => {
                if self.library_tab != LibraryTab::Songs {
                    return Task::none();
                }

                if *self.song_results_query == *self.search.trim() {
                    return self.pick_first_song();
                }

                self.pick_first_song = true;
                Task::none()
            }
            Message::SearchFocused => {
                self.dismiss_menus();
                self.library_tab = LibraryTab::Songs;
                operation::focus(panes::library::SEARCH)
            }
            Message::SongsCounted(result) => {
                match result {
                    Ok(count) => self.song_count = Some(count),
                    Err(error) => self.library_error = Some(error),
                }
                Task::none()
            }
            Message::SongsFound(query, result) => {
                if *query != *self.search.trim() {
                    return Task::none();
                }

                match result {
                    Ok(mut songs) => {
                        self.songs_truncated = songs.len() > SONG_LIMIT;
                        songs.truncate(SONG_LIMIT);
                        self.song_results = songs;
                        self.song_results_query = query;

                        if std::mem::take(&mut self.pick_first_song) {
                            return self.pick_first_song();
                        }
                    }
                    Err(error) => {
                        self.pick_first_song = false;
                        self.library_error = Some(error);
                    }
                }
                Task::none()
            }
            Message::LibraryErrorDismissed => {
                self.library_error = None;
                Task::none()
            }
            Message::SongPreviewed(id) => {
                let is_double = self
                    .song_click
                    .is_some_and(|(last, when)| last == id && when.elapsed() <= DOUBLE_CLICK);
                if is_double {
                    self.song_click = None;
                    return self.update(Message::SongPicked(id));
                }
                self.song_click = Some((id, Instant::now()));
                self.preview_ticket += 1;
                let ticket = self.preview_ticket;
                self.store.run(
                    move |library| library.song(id),
                    move |result| Message::SongPreviewLoaded(ticket, id, result),
                )
            }
            Message::SongPreviewLoaded(ticket, id, result) => {
                if ticket != self.preview_ticket {
                    return Task::none();
                }
                match result {
                    Ok(song) => {
                        self.schedule.preview_item(
                            ScheduleItem::Song(song),
                            Some(id),
                            &self.settings.styles,
                        );
                    }
                    Err(error) => self.library_error = Some(error),
                }
                Task::none()
            }
            Message::SongPicked(id) => {
                self.preview_ticket += 1;
                self.store.run(
                    move |library| library.song(id),
                    move |result| Message::SongLoaded(id, result),
                )
            }
            Message::SongLoaded(id, result) => {
                self.insert_song(None, id, result);
                Task::none()
            }
            Message::SongInserted(index, id, result) => {
                self.insert_song(Some(index), id, result);
                Task::none()
            }
            Message::SongCreateRequested => {
                self.dismiss_menus();
                self.open_editor(None, &Song::new("", "", None))
            }
            Message::SongEditRequested(id) => {
                self.dismiss_menus();
                self.store.run(
                    move |library| library.song(id),
                    move |result| Message::SongEditLoaded(id, result),
                )
            }
            Message::SongEditLoaded(id, result) => match result {
                Ok(song) if self.modal.is_none() => self.open_editor(Some(id), &song),
                Ok(_) => Task::none(),
                Err(error) => {
                    self.library_error = Some(error);
                    Task::none()
                }
            },
            Message::Editor(message) => {
                let ticket = self.modal_ticket;
                let Some(Modal::Editor(editor)) = &mut self.modal else {
                    return Task::none();
                };

                match editor.update(message) {
                    editor::Action::None => Task::none(),
                    editor::Action::Focus(id) => operation::focus(id),
                    editor::Action::Close => {
                        self.modal = None;
                        Task::none()
                    }
                    editor::Action::Save {
                        origin,
                        song,
                        close,
                    } => self.store.run(
                        move |library| {
                            let id = match origin {
                                Some(id) => library.update_song(id, &song).map(|()| id)?,
                                None => library.insert_song(&song)?,
                            };

                            Ok((id, song))
                        },
                        move |result| Message::SongSaved(ticket, close, result),
                    ),
                    editor::Action::Delete(id) => {
                        let title: Box<str> = editor.name().into();

                        self.store.run(
                            move |library| library.delete_song(id),
                            move |result| Message::SongDeleted(ticket, id, title, result),
                        )
                    }
                }
            }
            Message::SongSaved(ticket, close, result) => match result {
                Ok((id, song)) => {
                    if close {
                        self.close_modal(ticket);
                    } else if ticket == self.modal_ticket
                        && let Some(Modal::Editor(editor)) = &mut self.modal
                    {
                        editor.mark_applied(id, &song);
                    }
                    self.show_toast(Toast::Saved {
                        id,
                        text: fill(t().library.saved, &[("title", &song.title())]).into_boxed_str(),
                    });
                    self.schedule.replace_song(id, &song, &self.settings.styles);
                    Task::batch([self.search_songs(), self.count_songs()])
                }
                Err(error) => self.editor_failed(ticket, error),
            },
            Message::SongDeleted(ticket, id, title, result) => match result {
                Ok(()) => {
                    self.close_modal(ticket);
                    self.show_toast(Toast::Deleted(
                        fill(t().library.deleted, &[("title", &title)]).into_boxed_str(),
                    ));
                    self.schedule.forget_song(id);
                    Task::batch([self.search_songs(), self.count_songs()])
                }
                Err(error) => self.editor_failed(ticket, error),
            },
            Message::ToastDismissed => {
                self.toast = None;
                Task::none()
            }
            Message::FlashExpired(serial) => {
                if serial == self.flash_serial {
                    self.flash = None;
                }
                Task::none()
            }
            Message::ToastExpired(serial) => {
                if serial == self.toast_serial {
                    self.toast = None;
                }
                Task::none()
            }
            Message::ToastAccepted => match self.toast.take() {
                Some(Toast::Saved { id, .. }) => self.update(Message::SongPicked(id)),
                Some(Toast::Removed { index, entry, .. }) => {
                    self.schedule.reinsert(index, *entry);
                    Task::none()
                }
                _ => Task::none(),
            },
            Message::ModalSubmitted => match &self.modal {
                Some(Modal::Unsaved(_)) => self.update(Message::Unsaved(UnsavedChoice::Save)),
                _ => Task::none(),
            },
            Message::ModalDismissed => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Dismiss)),
                Some(Modal::Theme(_)) => self.update(Message::Theme(theme_dialog::Message::Cancel)),
                Some(Modal::Unsaved(_)) => self.update(Message::Unsaved(UnsavedChoice::Cancel)),
                Some(Modal::Bibles(_)) => {
                    self.update(Message::BibleManager(bible_manager::Message::Close))
                }
                Some(Modal::Report(_)) => {
                    self.update(Message::BugReport(bug_report::Message::Dismiss))
                }
                _ => Task::none(),
            },
            Message::ModalUndo => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Undo)),
                _ => Task::none(),
            },
            Message::ModalRedo => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Redo)),
                _ => Task::none(),
            },
            Message::ThemeRequested => {
                if self.modal.is_none() {
                    self.open_modal(Modal::Theme(Box::new(ThemeDialog::settings(
                        &self.settings,
                        self.schedule.selected_item(),
                        &self.displays,
                    ))));
                }
                Task::none()
            }
            Message::Theme(message) => {
                let ticket = self.modal_ticket;
                let Some(Modal::Theme(dialog)) = &mut self.modal else {
                    return Task::none();
                };

                match dialog.update(message) {
                    theme_dialog::Action::None => Task::none(),
                    theme_dialog::Action::Close => {
                        self.modal = None;
                        Task::none()
                    }
                    theme_dialog::Action::SaveSettings(settings, close_after_save) => {
                        self.save_settings(ticket, settings, close_after_save)
                    }
                    theme_dialog::Action::RefreshDisplays => work::background(display::all)
                        .map(move |result| Message::SettingsDisplaysLoaded(ticket, result)),
                }
            }
            Message::SettingsSaved(ticket, close_after_save, result) => {
                match result {
                    Ok(mut settings) => {
                        settings.general.ui_scale = self.settings.general.ui_scale;
                        let task = self.apply_settings(*settings);
                        let settings = &self.settings;
                        if ticket == self.modal_ticket {
                            if let Some(Modal::Theme(dialog)) = &mut self.modal {
                                dialog.saved(settings);
                            }
                            if close_after_save {
                                self.close_modal(ticket);
                            }
                        }
                        self.show_toast(Toast::Done(t().settings.saved.into()));
                        self.flash(format!(
                            "{} · {}",
                            t().settings.saved,
                            t().settings.saved_detail
                        ));
                        return task;
                    }
                    Err(error) => match self.modal_for(ticket) {
                        Some(Modal::Theme(dialog)) => dialog.fail(&error),
                        _ => self.library_error = Some(error),
                    },
                }
                Task::none()
            }
            Message::SettingsDisplaysLoaded(ticket, result) => {
                let Some(Modal::Theme(dialog)) = self.modal_for(ticket) else {
                    return Task::none();
                };
                match &result {
                    Ok(displays) => dialog.set_displays(displays),
                    Err(error) => dialog.refresh_failed(error),
                }
                self.update(Message::DisplaysLoaded(result))
            }
            Message::MonitorSaved(result) | Message::UiScaleSaved(result) => {
                if let Err(error) = result {
                    self.library_error = Some(error);
                }
                Task::none()
            }
            Message::UiZoom(zoom) => {
                let previous = self.settings.general.ui_scale;
                let next = match zoom {
                    Zoom::In => step_ui_scale(previous, true),
                    Zoom::Out => step_ui_scale(previous, false),
                    Zoom::Reset => UI_SCALE_DEFAULT,
                };
                self.flash(fill(t().status.zoom, &[("percent", &next)]));
                if next == previous {
                    return Task::none();
                }

                self.settings.general.ui_scale = next;
                let ratio = f32::from(previous) / f32::from(next);
                self.control_width *= ratio;
                self.control_height *= ratio;
                if let Some(Modal::Theme(dialog)) = &mut self.modal {
                    dialog.sync_ui_scale(next);
                }
                self.zoom_save_serial = self.zoom_save_serial.wrapping_add(1);
                self.zoom_save_pending = Some(next);

                match self.control {
                    Some(id) => window::size(id).map(move |size| Message::WindowResized(id, size)),
                    None => Task::none(),
                }
            }
            Message::ZoomSaveDue(serial) => {
                if serial == self.zoom_save_serial
                    && let Some(scale) = self.zoom_save_pending.take()
                {
                    return self.save_ui_scale(scale);
                }
                Task::none()
            }
            Message::SaveShortcut => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Save)),
                Some(Modal::Theme(_)) => self.update(Message::Theme(theme_dialog::Message::Save)),
                Some(Modal::Unsaved(_)) => self.update(Message::Unsaved(UnsavedChoice::Save)),
                Some(Modal::Report(_)) => {
                    self.update(Message::BugReport(bug_report::Message::Submit))
                }
                Some(Modal::Bibles(_)) => Task::none(),
                None => self.update(Message::ScheduleSaveRequested),
            },
            Message::ScheduleNewRequested => {
                self.dismiss_menus();
                self.guard(Pending::New)
            }
            Message::ScheduleOpenRequested => {
                self.dismiss_menus();
                self.guard(Pending::Open)
            }
            Message::Unsaved(choice) => {
                let Some(Modal::Unsaved(pending)) = self.modal else {
                    return Task::none();
                };

                self.modal = None;

                match choice {
                    UnsavedChoice::Save => self.request_schedule_save(false, Some(pending)),
                    UnsavedChoice::Discard if pending == Pending::Update => {
                        self.install_update(true)
                    }
                    UnsavedChoice::Discard => {
                        if pending == Pending::Quit {
                            self.schedule.clear();
                        }
                        self.proceed(pending)
                    }
                    UnsavedChoice::Cancel => Task::none(),
                }
            }
            Message::ScheduleFilePicked(path) => match path {
                Some(path) => open_schedule(path).map(Message::ScheduleOpened),
                None => Task::none(),
            },
            Message::ScheduleOpened(result) => {
                match result {
                    Ok((path, items, modified)) => {
                        let opened = fill(
                            t().status.opened,
                            &[(
                                "file",
                                &path.file_name().unwrap_or_default().to_string_lossy(),
                            )],
                        );
                        self.schedule.load(path, items, &self.settings.styles);
                        self.media.clear_all_failures();
                        self.saved_at = modified;
                        self.notices.retain(|notice| {
                            !matches!(notice, Notice::Recovered | Notice::Taken(_))
                        });
                        self.flash(if self.live.is_some() {
                            format!(
                                "{opened} · {} · {}",
                                t().status.rebuilt,
                                t().status.live_unchanged
                            )
                        } else {
                            format!("{opened} · {}", t().status.rebuilt)
                        });
                    }
                    Err(error) => self.notify(Notice::Failure(error)),
                }
                Task::none()
            }
            Message::ScheduleSaveRequested => self.request_schedule_save(false, None),
            Message::ScheduleSaveAsRequested => self.request_schedule_save(true, None),
            Message::ScheduleSavePathChosen(id, target) => {
                if self.schedule_save.is_none_or(|save| save.id != id) {
                    return Task::none();
                }
                match target {
                    Some(target) => self.write_schedule(id, target),
                    None => {
                        self.schedule_save = None;
                        Task::none()
                    }
                }
            }
            Message::ScheduleSaved(id, revision, result) => {
                let Some(save) = self.schedule_save.filter(|save| save.id == id) else {
                    return Task::none();
                };
                self.schedule_save = None;

                match result {
                    Ok(path) => {
                        self.schedule.mark_saved(path, revision);
                        self.saved_at = Some(SystemTime::now());
                        self.notices.retain(|notice| {
                            !matches!(notice, Notice::Recovered | Notice::Taken(_))
                        });

                        match save.pending {
                            Some(pending) if !self.schedule.is_dirty() => self.proceed(pending),
                            _ => Task::none(),
                        }
                    }
                    Err(SaveFailure::Taken(name)) => {
                        self.notices
                            .retain(|notice| !matches!(notice, Notice::Taken(_)));
                        self.notify(Notice::Taken(
                            fill(t().files.taken_title, &[("name", &name)]).into_boxed_str(),
                        ));
                        self.flash(format!(
                            "{} · {}",
                            t().status.not_saved,
                            t().status.name_taken
                        ));
                        Task::none()
                    }
                    Err(SaveFailure::Failed(error)) => {
                        self.notify(Notice::Failure(error));
                        Task::none()
                    }
                }
            }
            Message::Bible(message) => {
                if matches!(message, bible_tab::Message::BibleSelected(_)) {
                    self.dismiss_menus();
                }

                let action = self.bible.update(message);
                Task::batch([self.bible_action(action), self.load_bible_index()])
            }
            Message::BiblesLoaded(result) => match result {
                Ok(bibles) => {
                    if let Some(Modal::Bibles(manager)) = &mut self.modal {
                        manager.set_bibles(bibles.clone());
                    }

                    let action = self.bible.set_bibles(bibles);
                    Task::batch([self.bible_action(action), self.load_bible_index()])
                }
                Err(error) => {
                    self.library_error = Some(error);
                    Task::none()
                }
            },
            Message::BibleIndexLoaded(bible, result) => {
                match result {
                    Ok(index) => self.bible.set_index(bible, index),
                    Err(error) => self.library_error = Some(error),
                }
                Task::none()
            }
            Message::PassageFound(bible, reference, result) => {
                let action = self.bible.found_with_style(
                    bible,
                    &reference,
                    result,
                    &self.settings.styles.scripture,
                );
                self.bible_action(action)
            }
            Message::BibleManagerRequested => {
                if self.modal.is_none() {
                    self.open_modal(Modal::Bibles(Box::new(BibleManager::new(
                        self.bible.bibles().to_vec(),
                    ))));
                }
                Task::none()
            }
            Message::BibleManager(message) => {
                let ticket = self.modal_ticket;
                let Some(Modal::Bibles(manager)) = &mut self.modal else {
                    return Task::none();
                };

                match manager.update(message) {
                    bible_manager::Action::None => Task::none(),
                    bible_manager::Action::Close => {
                        self.modal = None;
                        Task::none()
                    }
                    bible_manager::Action::PickFile => match self.control {
                        Some(control) => files::pick_bible(control).map(|path| {
                            Message::BibleManager(bible_manager::Message::FilePicked(path))
                        }),
                        None => Task::none(),
                    },
                    bible_manager::Action::Import { path, abbreviation } => self.store.run(
                        move |library| {
                            let file = File::open(&path)?;
                            library.import_zefania(
                                BufReader::with_capacity(IMPORT_BUFFER, file),
                                &abbreviation,
                            )
                        },
                        move |result| Message::BibleImported(ticket, result),
                    ),
                    bible_manager::Action::Delete(id) => self.store.run(
                        move |library| library.delete_bible(id),
                        move |result| Message::BibleDeleted(ticket, result),
                    ),
                }
            }
            Message::BibleImported(ticket, result) => {
                match (self.modal_for(ticket), result) {
                    (Some(Modal::Bibles(manager)), result) => manager.imported(result),
                    (_, Err(error)) => self.library_error = Some(error),
                    (_, Ok(_)) => {}
                }
                self.load_bibles()
            }
            Message::BibleDeleted(ticket, result) => {
                match (self.modal_for(ticket), result) {
                    (Some(Modal::Bibles(manager)), result) => manager.deleted(result),
                    (_, Err(error)) => self.library_error = Some(error),
                    (_, Ok(())) => {}
                }
                self.load_bibles()
            }
            Message::BugReportRequested => {
                if self.modal.is_none() {
                    self.open_modal(Modal::Report(Box::new(BugReport::manual())));
                }
                Task::none()
            }
            Message::CrashReportRequested => {
                if self.modal.is_none()
                    && let Some(crash) = self.pending_crash.clone()
                {
                    self.open_modal(Modal::Report(Box::new(BugReport::from_crash(crash))));
                }
                Task::none()
            }
            Message::BugReport(message) => {
                let ticket = self.modal_ticket;
                let Some(Modal::Report(dialog)) = &mut self.modal else {
                    return Task::none();
                };

                match dialog.update(message) {
                    bug_report::Action::None => Task::none(),
                    bug_report::Action::Close => {
                        self.modal = None;
                        Task::none()
                    }
                    bug_report::Action::DiscardCrash => {
                        self.modal = None;
                        self.clear_pending_crash();
                        Task::none()
                    }
                    bug_report::Action::Submit(payload) => {
                        let is_crash = dialog.is_crash();
                        work::background(move || report::submit_report(&payload))
                            .map(move |result| Message::ReportSubmitted(ticket, is_crash, result))
                    }
                }
            }
            Message::ReportSubmitted(ticket, is_crash, result) => {
                match result {
                    Ok(()) => {
                        if is_crash {
                            self.clear_pending_crash();
                        }
                        self.close_modal(ticket);
                        self.show_toast(Toast::Done(t().report.sent.into()));
                        self.flash(t().report.sent.to_owned());
                    }
                    Err(error) => {
                        if let Some(Modal::Report(dialog)) = self.modal_for(ticket) {
                            dialog.fail(&error);
                        }
                    }
                }
                Task::none()
            }

            Message::MediaLoaded(result) => {
                match result {
                    Ok(items) => {
                        self.media_results = items;
                        return self.request_media_thumbnails();
                    }
                    Err(error) => self.library_error = Some(error),
                }
                Task::none()
            }
            Message::MediaFilterSelected(kind) => {
                self.media_filter = kind;
                self.load_media()
            }
            Message::MediaViewChanged(view) => {
                self.media_view = view;
                self.dismiss_menus();
                Task::none()
            }
            Message::MediaSearchChanged(query) => {
                self.media_search = query;
                self.load_media()
            }
            Message::MediaImportRequested => match self.control {
                Some(control) => files::pick_media(control).map(Message::MediaImportPicked),
                None => Task::none(),
            },
            Message::MediaImportPicked(path) => {
                let Some(path) = path else {
                    return Task::none();
                };
                self.media_imports_in_flight += 1;
                let media_dir = paths::media_dir();
                let thumb_dir = paths::thumb_cache_dir();
                let store = self.store.clone();
                let cas_locks = self.media.cas_locks();
                let src_path = path.clone();
                let commit_media_dir = media_dir.clone();
                let commit_thumb_dir = thumb_dir.clone();
                let commit_locks = cas_locks.clone();
                work::background(move || {
                    media_engine::prepare_media_import(&path, &media_dir, &thumb_dir, &cas_locks)
                })
                .then(move |prepared| match prepared {
                    Ok(new_media) => {
                        let src_path = src_path.clone();
                        let media_dir = commit_media_dir.clone();
                        let thumb_dir = commit_thumb_dir.clone();
                        let cas_locks = commit_locks.clone();
                        store.run(
                            move |library| {
                                media_engine::commit_media_import(
                                    library, &src_path, &media_dir, &thumb_dir, &new_media,
                                    &cas_locks,
                                )
                            },
                            Message::MediaImported,
                        )
                    }
                    Err(error) => Task::done(Message::MediaImported(Err(error))),
                })
            }
            Message::MediaImported(result) => {
                self.media_imports_in_flight = self.media_imports_in_flight.saturating_sub(1);
                match result {
                    Ok(summary) => {
                        self.media.clear_media_failures(&summary.sha256);
                        let text = fill(t().library.media_imported, &[("title", &summary.title)]);
                        self.show_toast(Toast::Done(text.into_boxed_str()));
                        self.load_media()
                    }
                    Err(error) => {
                        self.library_error = Some(error);
                        Task::none()
                    }
                }
            }
            Message::MediaPreviewed(id) => {
                let is_double = self
                    .media_click
                    .is_some_and(|(last, when)| last == id && when.elapsed() <= DOUBLE_CLICK);
                if is_double {
                    self.media_click = None;
                    return self.handle(Message::MediaPicked(id));
                }
                self.media_click = Some((id, Instant::now()));
                self.preview_ticket += 1;
                if let Some(summary) = self.media_results.iter().find(|item| item.id == id) {
                    self.schedule.preview_item(
                        ScheduleItem::Media(media_engine::media_ref(summary)),
                        None,
                        &self.settings.styles,
                    );
                }
                Task::none()
            }
            Message::MediaPicked(id) => {
                self.preview_ticket += 1;
                if let Some(summary) = self.media_results.iter().find(|item| item.id == id) {
                    self.schedule.push(
                        ScheduleItem::Media(media_engine::media_ref(summary)),
                        None,
                        &self.settings.styles,
                    );
                }
                Task::none()
            }
            Message::MediaDeleteRequested(id) => {
                let media_dir = paths::media_dir();
                let thumb_dir = paths::thumb_cache_dir();
                let cas_locks = self.media.cas_locks();
                self.store.run(
                    move |library| {
                        media_engine::delete_media_with_files(
                            library, id, &media_dir, &thumb_dir, &cas_locks,
                        )
                    },
                    Message::MediaDeleted,
                )
            }
            Message::MediaDeleted(result) => match result {
                Ok(Some(summary)) => {
                    self.media.evict_media(&summary.sha256);
                    let text = fill(t().library.media_deleted, &[("title", &summary.title)]);
                    self.show_toast(Toast::Done(text.into_boxed_str()));
                    self.schedule
                        .clear_backgrounds_of(&summary.sha256, &self.settings.styles);
                    let clear_bg_task = self.clear_deleted_backgrounds(&summary.sha256);
                    Task::batch([clear_bg_task, self.load_media()])
                }
                Ok(None) => Task::none(),
                Err(error) => {
                    self.library_error = Some(error);
                    Task::none()
                }
            },
            Message::MediaSetBackground(kind, id) => {
                let Some(summary) = self.media_results.iter().find(|item| item.id == id) else {
                    return Task::none();
                };
                let Some(bg) = BackgroundMedia::for_media(media_engine::media_ref(summary)) else {
                    return Task::none();
                };
                self.set_theme_background(kind, Some(bg))
            }
            Message::MediaClearBackground(kind) => self.set_theme_background(kind, None),
            Message::MediaImageDecoded(key, result) => {
                match result {
                    Ok(decoded) => self.media.store_decoded_image(decoded),
                    Err(_) => self.media.mark_image_failed(key),
                }
                Task::none()
            }
            Message::MediaPlayerOpened(slot, generation, result) => {
                if let Some(error) = self.media.finish_open(slot, generation, result) {
                    self.flash(error.to_string());
                }
                Task::none()
            }
            Message::MediaEngineEvent(event) => {
                if let MediaEvent::Error { ref message, .. } = event {
                    self.flash(message.to_string());
                }
                self.media.apply_event(event);
                Task::none()
            }
            Message::MediaPlayToggle(slot) => {
                if self
                    .media
                    .status(slot)
                    .is_some_and(|status| status.state == PlaybackState::Playing)
                {
                    self.media.pause(slot);
                } else {
                    self.media.play(slot);
                }
                Task::none()
            }
            Message::MediaStop(slot) => {
                self.media.stop(slot);
                Task::none()
            }
            Message::MediaSeekChanged(slot, pos_ms) => {
                self.media.seek(slot, pos_ms);
                Task::none()
            }
            Message::MediaSeekCommitted(slot) => {
                self.media.commit_seek(slot);
                Task::none()
            }
            Message::MediaMuteToggle(slot) => {
                if let Some(status) = self.media.status(slot) {
                    self.media.set_muted(slot, !status.muted);
                }
                Task::none()
            }
            Message::MediaLoopToggle(slot) => {
                if let Some(status) = self.media.status(slot) {
                    self.media.set_looping(slot, !status.looping);
                }
                Task::none()
            }
        }
    }

    fn view(&self, window: window::Id) -> Element<'_, Message> {
        if self.output == Some(window) {
            return render::output::view(
                self.live_frame(),
                self.live_backdrop(ViewportSlot::OutputWindow),
            );
        }

        if self.splash == Some(window) {
            let (status, step) = self.splash_status();
            return panes::splash::view(status, step);
        }

        panes::control::view(self)
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            // NOTE: both windows use exit_on_close_request: false, so the OS close
            // button does nothing without this subscription.
            window::close_requests().map(Message::WindowCloseRequested),
            window::close_events().map(Message::WindowClosed),
            window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
        ];

        match self.phase {
            Phase::Splash if self.splash_ready => {
                subscriptions.push(iced::time::every(SPLASH_STEP).map(|_| Message::SplashElapsed))
            }
            Phase::Splash => {}
            Phase::Operator if self.modal.is_some() => {
                subscriptions.push(event::listen_with(|event, status, _window| {
                    modal_shortcut(event, status)
                }));
            }
            Phase::Operator => subscriptions.push(event::listen_with(operator_shortcut)),
        }

        if self.has_animation() {
            subscriptions.push(window::frames().map(Message::AnimationFrame));
        }

        match &self.drag {
            Some(Drag::Row { .. }) => {
                subscriptions.push(event::listen_with(|event, _status, _window| match event {
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(_)) => {
                        Some(Message::DragEnded)
                    }
                    _ => None,
                }));
            }
            Some(Drag::Song { .. } | Drag::Media { .. }) => {
                subscriptions.push(event::listen_with(|event, _status, window| match event {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                        Some(Message::DragMoved(window, position))
                    }
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Some(Message::DragEnded),
                    _ => None,
                }));
            }
            None => {}
        }

        if self.toast.is_some() {
            subscriptions.push(
                iced::time::every(TOAST_TIME)
                    .with(self.toast_serial)
                    .map(|(serial, _)| Message::ToastExpired(serial)),
            );
        }

        if self.flash.is_some() {
            subscriptions.push(
                iced::time::every(TOAST_TIME)
                    .with(self.flash_serial)
                    .map(|(serial, _)| Message::FlashExpired(serial)),
            );
        }

        if self.zoom_save_pending.is_some() {
            subscriptions.push(
                iced::time::every(ZOOM_SAVE_DELAY)
                    .with(self.zoom_save_serial)
                    .map(|(serial, _)| Message::ZoomSaveDue(serial)),
            );
        }

        subscriptions.push(self.media.subscription().map(Message::MediaEngineEvent));

        Subscription::batch(subscriptions)
    }

    fn splash_status(&self) -> (&'static str, usize) {
        match self.splash_step {
            0 => (t().app.checking_screens, 0),
            1 => (t().app.opening_library, 1),
            _ => (t().app.preparing_window, 2),
        }
    }

    fn leave_splash(&mut self) -> Task<Message> {
        if self.splash_waiting {
            if self.splash_step == 0 && self.displays_loaded {
                self.splash_step = 1;
                self.splash_waiting = false;
            } else if self.splash_step == 1 && self.library_ready {
                self.splash_step = 2;
                self.splash_waiting = false;
            }
        }

        if self.phase != Phase::Splash
            || !self.displays_loaded
            || !self.library_ready
            || !self.recovery_loaded
            || self.resume_pending
            || !self.fonts_loaded
            || !self.splash_elapsed
        {
            return Task::none();
        }

        self.phase = Phase::Operator;

        let scale = self.ui_scale_factor();
        let (id, opened) = window::open(windows::control(scale));
        self.control = Some(id);
        self.control_width = windows::CONTROL_SIZE.width / scale;
        self.control_height = windows::CONTROL_SIZE.height / scale;

        // The splash closes only after the control window has actually opened, so there
        // is never a gap with no window at all.
        opened.then(move |_| {
            Task::batch([
                Task::done(Message::ControlOpened),
                window::size(id).map(move |size| Message::WindowResized(id, size)),
            ])
        })
    }

    fn remove_entry(&mut self, index: usize) {
        self.dismiss_menus();
        self.preview_ticket += 1;
        let Some(entry) = self.schedule.remove(index) else {
            return;
        };

        self.hovered_row = None;
        self.drag = None;
        let text = fill(t().schedule.removed, &[("title", &entry.deck().title)]).into_boxed_str();
        self.show_toast(Toast::Removed {
            index,
            entry: Box::new(entry),
            text,
        });
    }

    fn flash(&mut self, text: String) {
        self.flash_serial += 1;
        self.flash = Some(text.into_boxed_str());
    }

    fn show_toast(&mut self, toast: Toast) {
        self.toast_serial += 1;
        self.toast = Some(toast);
    }

    fn notify(&mut self, notice: Notice) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    fn count_songs(&self) -> Task<Message> {
        self.store
            .run(|library| library.song_count(), Message::SongsCounted)
    }

    fn sync_recovery(&mut self) {
        if let Some(job) = self.recovery.sync(&self.schedule) {
            self.store.run_detached(move || job.run());
        }
    }

    fn guard(&mut self, pending: Pending) -> Task<Message> {
        if self.modal.is_some() {
            return Task::none();
        }

        if self.schedule.is_dirty() {
            self.open_modal(Modal::Unsaved(pending));
            return Task::none();
        }

        self.proceed(pending)
    }

    fn proceed(&mut self, pending: Pending) -> Task<Message> {
        match pending {
            Pending::New => {
                self.schedule.clear();
                self.saved_at = None;
                self.notices
                    .retain(|notice| !matches!(notice, Notice::Recovered | Notice::Taken(_)));
                self.flash(match &self.live {
                    Some(live) => format!(
                        "{} · {}",
                        t().status.new_schedule,
                        fill(t().status.live_kept, &[("title", &live.deck().title)])
                    ),
                    None => t().status.new_schedule.to_owned(),
                });
                Task::none()
            }
            Pending::Open => match self.control {
                Some(control) => files::pick_schedule(control).map(Message::ScheduleFilePicked),
                None => Task::none(),
            },
            Pending::Quit => {
                self.flush_shutdown();
                self.close_control()
            }
            Pending::Update => self.install_update(false),
        }
    }

    fn flush_shutdown(&mut self) -> bool {
        if let Some(scale) = self.zoom_save_pending.take() {
            let _ = self.save_ui_scale(scale);
        }
        self.sync_recovery();
        self.store.flush(QUIT_FLUSH)
    }

    fn close_control(&self) -> Task<Message> {
        match self.control {
            Some(control) => window::close(control),
            None => iced::exit(),
        }
    }

    fn request_schedule_save(&mut self, save_as: bool, pending: Option<Pending>) -> Task<Message> {
        self.dismiss_menus();
        if let Some(save) = &mut self.schedule_save {
            if pending.is_some() {
                save.pending = pending;
            }
            self.flash(t().status.saving_schedule.to_owned());
            return Task::none();
        }
        let target = self
            .schedule
            .path()
            .filter(|_| !save_as)
            .map(|path| SaveTarget::existing(path.to_path_buf()));
        if self.control.is_none() && target.is_none() {
            return Task::none();
        }

        self.schedule_save_id += 1;
        let id = self.schedule_save_id;
        self.schedule_save = Some(ScheduleSave { id, pending });
        match target {
            Some(target) => self.write_schedule(id, target),
            None => {
                let control = self.control.expect("save dialog requires a control window");
                files::choose_schedule_path(control, self.schedule.path())
                    .map(move |target| Message::ScheduleSavePathChosen(id, target))
            }
        }
    }

    fn write_schedule(&self, id: u64, target: SaveTarget) -> Task<Message> {
        let items = self.schedule.items();
        let revision = self.schedule.revision();

        work::background(move || {
            if target.is_taken() {
                let name = target.path.file_name().unwrap_or_default();
                return Ok(Err(SaveFailure::Taken(
                    name.to_string_lossy().into_owned().into_boxed_str(),
                )));
            }

            Ok(schedule_file::save(&target.path, &items)
                .map(|()| target.path)
                .map_err(|error| SaveFailure::Failed(work::describe(error))))
        })
        .map(move |result| {
            Message::ScheduleSaved(
                id,
                revision,
                result.unwrap_or_else(|error| Err(SaveFailure::Failed(error))),
            )
        })
    }

    fn save_ui_scale(&self, scale: u16) -> Task<Message> {
        self.store.run(
            move |library| {
                let mut settings = library.settings()?;
                settings.general.ui_scale = scale;
                library.save_settings(&settings)
            },
            Message::UiScaleSaved,
        )
    }

    fn save_settings(
        &self,
        ticket: u64,
        settings: Box<Settings>,
        close_after_save: bool,
    ) -> Task<Message> {
        self.store.run(
            move |library| {
                library.save_settings(&settings)?;
                Ok(settings)
            },
            move |result| Message::SettingsSaved(ticket, close_after_save, result),
        )
    }

    fn live_frame(&self) -> Frame<'_> {
        self.playback.as_ref().map_or_else(
            || {
                Frame::with_logo_background(
                    self.live.as_ref().map(Presentation::current),
                    self.scene_theme(),
                    self.output_state,
                    self.settings.output.logo_background,
                )
            },
            Playback::frame,
        )
    }

    fn scene_theme(&self) -> &SlideTheme {
        if self.live.is_some() {
            &self.live_theme
        } else {
            &self.settings.styles.song.theme
        }
    }

    fn scene(&self) -> Scene {
        Scene::with_logo_background(
            self.live.clone(),
            self.scene_theme().clone(),
            self.output_state,
            self.settings.output.logo_background,
        )
    }

    fn prepare_playback(&mut self) {
        if self.playback.is_none() {
            self.playback = Some(Playback::new(self.scene()));
        }
    }

    fn transition_live(&mut self, spec: TransitionSpec) {
        let scene = self.scene();
        if let Some(playback) = &mut self.playback {
            playback.retarget(scene, spec, Instant::now());
            if !playback.is_active() {
                self.playback = None;
            }
        }
    }

    fn has_animation(&self) -> bool {
        self.playback.as_ref().is_some_and(Playback::is_active)
            || matches!(&self.modal, Some(Modal::Theme(dialog)) if dialog.has_animation())
    }

    fn change_output_state(&mut self, state: OutputState) {
        if state == self.output_state {
            return;
        }
        self.prepare_playback();
        let option = if state == OutputState::Show {
            self.output_state
        } else {
            state
        };
        let spec = match option {
            OutputState::Show => self.settings.transitions.slides,
            OutputState::Black => self.settings.transitions.black,
            OutputState::Clear => self.settings.transitions.clear,
            OutputState::Logo => self.settings.transitions.logo,
        };
        let was_visible = matches!(self.output_state, OutputState::Show | OutputState::Clear);
        let will_be_visible = matches!(state, OutputState::Show | OutputState::Clear);
        self.output_state = state;
        if was_visible && !will_be_visible {
            self.media.pause(MediaSlot::Live);
        } else if !was_visible && will_be_visible {
            self.media.play(MediaSlot::Live);
        }
        self.transition_live(spec);
    }

    fn navigate_live(&mut self, index: usize) -> bool {
        let Some(live) = &self.live else {
            return false;
        };
        if index >= live.len() || index == live.index() {
            return false;
        }
        self.prepare_playback();
        let changed = self.live.as_mut().is_some_and(|live| live.go_to(index));
        if changed {
            self.transition_live(self.settings.transitions.slides);
        }
        changed
    }

    fn navigate_section(&mut self, shortcut: char) -> bool {
        let Some(rule) = self.settings.labels.rule_for_shortcut(shortcut) else {
            return false;
        };
        let Some(index) = self.live.as_ref().and_then(|live| live.next_section(rule)) else {
            return false;
        };
        self.navigate_live(index)
    }

    fn apply_settings(&mut self, settings: Settings) -> Task<Message> {
        if self.settings.styles != settings.styles {
            self.schedule.recompile(&settings.styles);
            self.bible.set_style(&settings.styles.scripture);
        }
        style::set_shadows(settings.general.shadows);
        if !self.settings.general.telemetry && settings.general.telemetry {
            report::ping_telemetry(true);
        }
        let monitor_changed = self.settings.output.monitor != settings.output.monitor;
        self.settings = settings;
        if monitor_changed {
            self.resolve_monitor();
            if self.settings.output.monitor.is_none() {
                self.selected = None;
                self.reconnected();
            }
            if self.output.is_some() {
                self.reopen_output = self.selected.is_some();
                return self.close_output();
            }
        }
        Task::none()
    }

    fn open_editor(&mut self, origin: Option<SongId>, song: &Song) -> Task<Message> {
        self.open_modal(Modal::Editor(Box::new(Editor::with_style(
            origin,
            song,
            &self.settings.styles.song,
        ))));

        operation::focus(editor::TITLE_INPUT)
    }

    fn dismiss_menus(&mut self) {
        self.menu = None;
        self.schedule_menu = None;
    }

    fn open_modal(&mut self, modal: Modal) {
        self.dismiss_menus();
        self.drag = None;
        self.modal_ticket += 1;
        self.modal = Some(modal);
    }

    fn clear_pending_crash(&mut self) {
        self.pending_crash = None;
        self.notices.retain(|notice| *notice != Notice::Crash);
        let path = paths::crash_file();
        let _ = work::background(move || {
            report::clear_crash(&path);
            Ok(())
        });
    }

    fn insert_song(&mut self, index: Option<usize>, id: SongId, result: Outcome<Song>) {
        match result {
            Ok(song) => {
                let item = ScheduleItem::Song(song);
                match index {
                    Some(index) => {
                        self.schedule
                            .insert(index, item, Some(id), &self.settings.styles);
                    }
                    None => {
                        self.schedule.push(item, Some(id), &self.settings.styles);
                    }
                }
            }
            Err(error) => self.library_error = Some(error),
        }
    }

    fn modal_for(&mut self, ticket: u64) -> Option<&mut Modal> {
        (ticket == self.modal_ticket)
            .then_some(self.modal.as_mut())
            .flatten()
    }

    fn close_modal(&mut self, ticket: u64) {
        if ticket == self.modal_ticket {
            self.modal = None;
        }
    }

    fn editor_failed(&mut self, ticket: u64, error: Box<str>) -> Task<Message> {
        match self.modal_for(ticket) {
            Some(Modal::Editor(editor)) => editor.fail(error),
            _ => self.library_error = Some(error),
        }

        Task::none()
    }

    fn search_songs(&self) -> Task<Message> {
        if self.library_tab != LibraryTab::Songs
            || !self.library_ready
            || self.library_unavailable.is_some()
        {
            return Task::none();
        }

        let query: Box<str> = self.search.trim().into();
        let job_query = query.clone();

        self.store.run(
            move |library| library.search_songs(&job_query, SONG_LIMIT + 1),
            move |result| Message::SongsFound(query, result),
        )
    }

    fn pick_first_song(&mut self) -> Task<Message> {
        match self.song_results.first() {
            Some(song) => self.update(Message::SongPicked(song.id)),
            None => Task::none(),
        }
    }

    fn split_ratio(&self) -> f32 {
        if self.split_ratio <= 0.0 {
            DEFAULT_SPLIT
        } else {
            self.split_ratio.clamp(MIN_SPLIT, MAX_SPLIT)
        }
    }

    fn split_portions(&self) -> (u16, u16) {
        let top = (self.split_ratio() * SPLIT_SCALE).round() as u16;
        let bottom = (SPLIT_SCALE as u16).saturating_sub(top).max(1);
        (top.max(1), bottom)
    }

    fn columns(&self) -> crate::panes::Columns {
        self.pane_widths.resolve(self.control_width)
    }

    fn split_body_height(&self) -> f32 {
        (self.control_height - 91.0).max(200.0)
    }

    fn splitters_enabled(&self) -> bool {
        self.drag.is_none() && self.modal.is_none()
    }

    fn load_bibles(&self) -> Task<Message> {
        if self.library_unavailable.is_some() {
            return Task::none();
        }

        self.store
            .run(|library| library.bibles(), Message::BiblesLoaded)
    }

    fn load_bible_index(&self) -> Task<Message> {
        if self.library_unavailable.is_some() {
            return Task::none();
        }

        let Some(bible) = self.bible.index_target() else {
            return Task::none();
        };

        self.store.run(
            move |library| library.bible_index(bible),
            move |result| Message::BibleIndexLoaded(bible, result),
        )
    }

    fn bible_action(&mut self, action: bible_tab::Action) -> Task<Message> {
        match action {
            bible_tab::Action::None => Task::none(),
            bible_tab::Action::Lookup(bible, reference) => {
                let query = reference.clone();

                self.store.run(
                    move |library| match library.passage(bible, &query) {
                        Ok(passage) => Ok(Some(passage)),
                        Err(sdw_library::Error::NotFound) => Ok(None),
                        Err(error) => Err(error),
                    },
                    move |result| Message::PassageFound(bible, reference, result),
                )
            }
            bible_tab::Action::Add(passage) => {
                self.schedule
                    .push(ScheduleItem::Passage(passage), None, &self.settings.styles);
                Task::none()
            }
            bible_tab::Action::Manage => self.handle(Message::BibleManagerRequested),
        }
    }

    fn apply_displays(&mut self, displays: Vec<Display>) -> Task<Message> {
        let lost = match self.output_display {
            Some(id) => match same_screen(&self.displays, &displays, id) {
                Some(current) => {
                    self.output_display = Some(current);
                    None
                }
                None => self
                    .displays
                    .iter()
                    .find(|display| display.id == id)
                    .map(|display| display.name.clone()),
            },
            None => None,
        };

        if lost.is_some() {
            self.disconnected = lost.clone();
        }

        let kept = self
            .selected
            .and_then(|id| same_screen(&self.displays, &displays, id));
        self.displays = displays;

        if self.settings.output.monitor.is_some() {
            self.selected = kept;
            if kept.is_some() {
                self.reconnected();
            } else {
                self.resolve_monitor();
            }
        } else if self.disconnected.is_some() {
            self.selected = None;
        } else {
            self.selected = kept.or_else(|| self.displays.first().map(|display| display.id));
        }

        if lost.is_some() {
            self.reopen_output = false;
            self.notify(Notice::Disconnected);
            return self.close_output();
        }

        Task::none()
    }

    fn resolve_monitor(&mut self) {
        let Some(preference) = &self.settings.output.monitor else {
            return;
        };
        self.selected = display::matching(preference, &self.displays);
        if self.selected.is_some() {
            self.reconnected();
        } else {
            self.disconnected = Some(preference.friendly_name.clone());
        }
    }

    fn startup_output(&mut self) -> Task<Message> {
        if self.startup_output_done
            || !self.control_ready
            || !self.library_ready
            || !self.displays_loaded
        {
            return Task::none();
        }
        self.startup_output_done = true;
        if self.settings.general.open_output_on_startup
            && self.settings.output.monitor.is_some()
            && self.selected.is_some()
        {
            return self.open_output();
        }
        Task::none()
    }

    fn reconnected(&mut self) {
        self.disconnected = None;
        self.notices
            .retain(|notice| *notice != Notice::Disconnected);
    }

    fn schedule_name(&self) -> &str {
        self.schedule
            .path()
            .and_then(Path::file_stem)
            .and_then(OsStr::to_str)
            .unwrap_or(t().toolbar.untitled)
    }

    fn is_live(&self, entry: &Entry) -> bool {
        self.live.is_some() && self.live_entry == Some(entry.key())
    }

    fn selected_display(&self) -> Option<&Display> {
        self.displays
            .iter()
            .find(|display| Some(display.id) == self.selected)
    }

    fn select_display(&mut self, id: u32) -> Task<Message> {
        if self.selected == Some(id) {
            return Task::none();
        }

        self.selected = Some(id);

        // An open output is moved by closing it and reopening it on the new screen.
        // Reopening waits for WindowClosed so two output windows never live at the
        // same time.
        if self.output.is_some() {
            self.reopen_output = true;
            return self.close_output();
        }

        Task::none()
    }

    fn open_output(&mut self) -> Task<Message> {
        if self.output.is_some() {
            return Task::none();
        }

        let Some(display) = self.selected_display() else {
            self.notify(Notice::Failure(t().app.no_screen_selected.into()));
            return Task::none();
        };

        let display_id = display.id;
        let settings = windows::output(display);
        self.playback = None;
        let (id, opened) = window::open(settings);

        self.output = Some(id);
        self.output_display = Some(display_id);

        opened.map(Message::OutputOpened)
    }

    fn close_output(&mut self) -> Task<Message> {
        self.playback = None;
        match self.output {
            Some(id) => window::close(id),
            None => Task::none(),
        }
    }

    fn window_closed(&mut self, id: window::Id) -> Task<Message> {
        if self.splash == Some(id) {
            self.splash = None;
            return Task::none();
        }

        if self.control == Some(id) {
            self.control = None;
            return iced::exit();
        }

        if self.output == Some(id) {
            self.playback = None;
            self.output = None;
            self.output_display = None;
            self.media.stop(MediaSlot::Live);

            if std::mem::take(&mut self.reopen_output) && self.selected_display().is_some() {
                return self.open_output();
            }
            self.output_state = OutputState::default();
        }

        Task::none()
    }

    pub(crate) fn live_backdrop(&self, viewport: ViewportSlot) -> MediaBackdrop<'_> {
        let frame = self.live_frame();
        if !frame.background_media_visible {
            return MediaBackdrop::default();
        }
        self.media.stage_backdrop(
            frame.slide,
            frame.theme.background_media.as_ref(),
            MediaSlot::Live,
            viewport,
        )
    }

    pub(crate) fn preview_stage_backdrop<'a>(
        &'a self,
        slide: &'a Slide,
        background: Option<&'a BackgroundMedia>,
    ) -> MediaBackdrop<'a> {
        self.media.stage_backdrop(
            Some(slide),
            background,
            MediaSlot::Preview,
            ViewportSlot::Preview,
        )
    }

    pub(crate) fn thumbnail_backdrop<'a>(
        &'a self,
        slide: &'a Slide,
        background: Option<&'a BackgroundMedia>,
    ) -> MediaBackdrop<'a> {
        self.media.thumbnail_backdrop(slide, background)
    }

    fn load_media(&self) -> Task<Message> {
        if !self.library_ready || self.library_unavailable.is_some() {
            return Task::none();
        }
        let filter = self.media_filter;
        let query = self.media_search.clone();
        self.store.run(
            move |library| library.list_media(filter, &query, SONG_LIMIT),
            Message::MediaLoaded,
        )
    }

    fn request_media_thumbnails(&mut self) -> Task<Message> {
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        self.media
            .request_thumbnails(&self.media_results, &media_dir, &thumb_dir)
    }

    fn sync_media(&mut self) -> Task<Message> {
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        let mut tasks = Vec::new();

        let preview_plan = self.schedule.preview().and_then(|preview| {
            let slide = Some(preview.current());
            let theme = self.settings.styles.theme(preview.deck().kind);
            media_engine::plan_slot_media(slide, preview.deck().background_or(theme))
        });
        let preview_missing = media_engine::prepare_slot_sync(
            &mut self.media,
            MediaSlot::Preview,
            preview_plan,
            &media_dir,
            &thumb_dir,
            media_engine::SlotSyncPolicy {
                auto_play_visible: true,
                force_muted: true,
                require_standalone_for_video: true,
            },
            &mut tasks,
        );
        self.preview_media_missing = preview_missing;

        let live_visible = self.output.is_some()
            && matches!(self.output_state, OutputState::Show | OutputState::Clear);
        let live_plan = if self.live.is_none() && self.output.is_none() {
            None
        } else {
            let slide = self.live.as_ref().map(Presentation::current);
            let theme = self.scene_theme();
            media_engine::plan_slot_media(slide, theme.background_media.as_ref())
        };
        let live_missing = media_engine::prepare_slot_sync(
            &mut self.media,
            MediaSlot::Live,
            live_plan,
            &media_dir,
            &thumb_dir,
            media_engine::SlotSyncPolicy {
                auto_play_visible: live_visible,
                force_muted: false,
                require_standalone_for_video: false,
            },
            &mut tasks,
        );
        let was_live_missing = self.live_media_missing;
        self.live_media_missing = live_missing;
        if live_missing && !was_live_missing {
            self.flash(t().slides.media_missing.to_owned());
        }

        Task::batch(tasks)
    }

    fn apply_media_drop(&mut self, id: MediaId, drop: MediaDrop) {
        let Some(media) = self
            .media_results
            .iter()
            .find(|item| item.id == id)
            .map(media_engine::media_ref)
        else {
            return;
        };
        self.preview_ticket += 1;

        match drop {
            MediaDrop::Insert(index) => {
                self.schedule.insert(
                    index,
                    ScheduleItem::Media(media),
                    None,
                    &self.settings.styles,
                );
            }
            MediaDrop::Background(index) => {
                if !self.schedule.takes_background(index, media.kind) {
                    return;
                }
                let title = Arc::clone(&media.title);
                let background = BackgroundMedia::for_media(media);
                let _ = self
                    .schedule
                    .set_background(index, background, &self.settings.styles);
                self.schedule.select(index);
                let item = &self.schedule.entries()[index].deck().title;
                let text = fill(
                    t().schedule.background_set,
                    &[("title", &title), ("item", item)],
                );
                self.show_toast(Toast::Done(text.into_boxed_str()));
            }
        }
    }

    fn set_theme_background(
        &self,
        kind: ContentKind,
        background: Option<BackgroundMedia>,
    ) -> Task<Message> {
        let mut settings = self.settings.clone();
        match kind {
            ContentKind::Song => settings.styles.song.theme.background_media = background,
            ContentKind::Scripture => settings.styles.scripture.theme.background_media = background,
            ContentKind::Media => return Task::none(),
        }
        self.save_settings(self.modal_ticket, Box::new(settings), false)
    }

    fn clear_deleted_backgrounds(&self, sha256: &sdw_core::MediaHash) -> Task<Message> {
        let mut settings = self.settings.clone();
        let mut changed = false;
        for bg in [
            &mut settings.styles.song.theme.background_media,
            &mut settings.styles.scripture.theme.background_media,
        ] {
            let matches_sha = bg
                .as_ref()
                .is_some_and(|item| &item.media().sha256 == sha256);
            if matches_sha {
                *bg = None;
                changed = true;
            }
        }
        if changed {
            self.save_settings(self.modal_ticket, Box::new(settings), false)
        } else {
            Task::none()
        }
    }
}

// WHY: monitor enumeration calls OS APIs per screen — CreateDCW/GetDeviceCaps plus
// EDID reads on Windows, NSScreen::localizedName on macOS — slow enough to freeze
// the event loop, including the projector output window.
fn load_displays() -> Task<Message> {
    work::background(display::all).map(Message::DisplaysLoaded)
}

fn startup_library(
    library: &mut sdw_library::Library,
) -> Result<Box<StartupLibrary>, sdw_library::Error> {
    let settings = library.settings()?;
    let songs = library.search_songs("", SONG_LIMIT + 1)?;
    let song_count = library.song_count()?;
    let bibles = library.bibles()?;
    let bible_index = match bibles.first() {
        Some(bible) => Some((bible.id, library.bible_index(bible.id)?)),
        None => None,
    };
    let media = library.list_media(None, "", SONG_LIMIT)?;

    Ok(Box::new(StartupLibrary {
        settings,
        songs,
        song_count,
        bibles,
        bible_index,
        media,
    }))
}

fn same_screen(old: &[Display], new: &[Display], id: u32) -> Option<u32> {
    let previous = old.iter().find(|display| display.id == id)?;
    if new
        .iter()
        .any(|display| display.id == id && display.preference() == previous.preference())
    {
        return Some(id);
    }

    display::matching(&previous.preference(), new)
        .filter(|current| !old.iter().any(|display| display.id == *current))
}

fn sentence(template: &str, error: &str) -> Box<str> {
    fill(template, &[("error", &error.trim_end_matches('.'))]).into_boxed_str()
}

fn operator_shortcut(
    event: iced::Event,
    status: event::Status,
    window: window::Id,
) -> Option<Message> {
    match (event, status) {
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            }),
            event::Status::Ignored,
        ) if modifiers == keyboard::Modifiers::ALT => match key.as_ref() {
            keyboard::Key::Character(letter) => {
                let mut characters = letter.chars();
                let character = characters.next()?;
                (character.is_ascii_alphabetic() && characters.next().is_none()).then_some(
                    Message::SectionShortcutRequested(window, character.to_ascii_uppercase()),
                )
            }
            _ => None,
        },
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }),
            _,
        ) if modifiers.command() => {
            zoom_shortcut(&key, &modified_key, modifiers).or_else(|| command_shortcut(key))
        }
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }),
            event::Status::Ignored,
            // WHY: iced fills `key` from key_without_modifiers, so
            // Cmd+C/Ctrl+C also arrives as Character("c"). Without this check,
            // copying text would clear the projector screen.
        ) if modifiers.is_empty() => shortcut(key),
        _ => None,
    }
}

fn modal_shortcut(event: iced::Event, status: event::Status) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        }) if modifiers.command() => zoom_shortcut(&key, &modified_key, modifiers)
            .or_else(|| save_shortcut(key.clone()))
            .or_else(|| {
                (status == event::Status::Ignored)
                    .then(|| history_shortcut(key, modifiers))
                    .flatten()
            }),
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Escape),
            ..
        }) => Some(Message::ModalDismissed),
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Enter),
            ..
        }) if status == event::Status::Ignored => Some(Message::ModalSubmitted),
        _ => None,
    }
}

fn zoom_shortcut(
    key: &keyboard::Key,
    modified_key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
) -> Option<Message> {
    if !modifiers.command() || modifiers.alt() {
        return None;
    }

    match (key.as_ref(), modified_key.as_ref()) {
        (keyboard::Key::Character("=" | "+"), _) | (_, keyboard::Key::Character("+")) => {
            Some(Message::UiZoom(Zoom::In))
        }
        (keyboard::Key::Character("-" | "_"), _) | (_, keyboard::Key::Character("-" | "_")) => {
            Some(Message::UiZoom(Zoom::Out))
        }
        (keyboard::Key::Character("0"), _) | (_, keyboard::Key::Character("0")) => {
            Some(Message::UiZoom(Zoom::Reset))
        }
        _ => None,
    }
}

fn save_shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("s") => Some(Message::SaveShortcut),
        _ => None,
    }
}

fn history_shortcut(key: keyboard::Key, modifiers: keyboard::Modifiers) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("z") if modifiers.shift() => Some(Message::ModalRedo),
        keyboard::Key::Character("z") => Some(Message::ModalUndo),
        keyboard::Key::Character("y") => Some(Message::ModalRedo),
        _ => None,
    }
}

fn command_shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("o") => Some(Message::ScheduleOpenRequested),
        _ => save_shortcut(key),
    }
}

fn shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Named(Named::ArrowRight | Named::Space | Named::PageDown) => {
            Some(Message::LiveMoved(Step::Next))
        }
        keyboard::Key::Named(Named::ArrowLeft | Named::PageUp) => {
            Some(Message::LiveMoved(Step::Previous))
        }
        keyboard::Key::Named(Named::Enter) => Some(Message::GoLive),
        keyboard::Key::Character("b") => Some(Message::OutputStateToggled(OutputState::Black)),
        keyboard::Key::Character("c") => Some(Message::OutputStateToggled(OutputState::Clear)),
        keyboard::Key::Character("l") => Some(Message::OutputStateToggled(OutputState::Logo)),
        keyboard::Key::Named(Named::F5) => Some(Message::OutputRequested),
        keyboard::Key::Named(Named::Escape) => Some(Message::OutputDismissed),
        keyboard::Key::Named(Named::Delete | Named::Backspace) => Some(Message::SelectedRemoved),
        keyboard::Key::Character("/") => Some(Message::SearchFocused),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use iced::window;
    use sdw_core::{BackgroundMedia, MediaKind, OutputState, ScheduleItem, ScheduledItem, Song};

    use sdw_library::{Library, SongSummary};

    use iced::{Point, Size};

    use super::{App, Modal, Notice, SaveFailure};
    use crate::display::Display;
    use crate::editor;
    use crate::i18n::{fill, t};
    use crate::message::{LibraryTab, MediaDrop, MediaView, Menu, Message, Pending, UnsavedChoice};

    fn dirty_app() -> App {
        let mut app = App::default();
        app.schedule.push(
            ScheduleItem::Song(Song::new("A", "one", None)),
            None,
            &app.settings.styles,
        );
        app
    }

    fn pending(app: &App) -> Option<Pending> {
        match app.modal {
            Some(Modal::Unsaved(pending)) => Some(pending),
            _ => None,
        }
    }

    fn live_song() -> App {
        let mut app = App::default();
        app.schedule.push(
            ScheduleItem::Song(Song::new(
                "Sections",
                "[Verse 1]\nfirst\n\ncontinued\n\n[Chorus]\nchorus\n\n[Bait 2]\nsecond",
                None,
            )),
            None,
            &app.settings.styles,
        );
        let _ = app.update(Message::GoLive);
        app
    }

    #[test]
    fn output_section_shortcuts_interrupt_a_fade_and_keep_black_or_clear() {
        use sdw_core::transition::{TransitionMode, TransitionSpec};
        use std::time::{Duration, Instant};
        for state in [OutputState::Black, OutputState::Clear] {
            let mut app = live_song();
            let output = window::Id::unique();
            app.output = Some(output);
            let _ = app.update(Message::OutputStateChanged(state));
            app.settings.transitions.slides = TransitionSpec {
                mode: TransitionMode::Fade,
                duration_ms: 1000,
            };
            let _ = app.update(Message::LiveMoved(crate::message::Step::Next));
            let _ = app.update(Message::SectionShortcutRequested(output, 'v'));
            assert_eq!(app.live.as_ref().unwrap().index(), 3);
            assert_eq!(app.output_state, state);
            assert!(app.has_animation());
            let _ = app.update(Message::AnimationFrame(
                Instant::now() + Duration::from_secs(2),
            ));
            assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
            assert_eq!(app.live_frame().body_opacity, 0.0);
            assert!(!app.has_animation());
        }
    }

    #[test]
    fn opening_output_and_native_close_end_an_active_fade_immediately() {
        use sdw_core::transition::{TransitionMode, TransitionSpec};
        let mut app = live_song();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
        let _ = app.update(Message::DisplaySelected(1));
        app.settings.transitions.slides = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::LiveSlideSelected(2));
        assert!(app.has_animation());
        let _ = app.update(Message::OutputRequested);
        assert!(!app.has_animation());
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "chorus");
        let _ = app.update(Message::LiveSlideSelected(3));
        assert!(app.has_animation());
        let output = app.output.unwrap();
        let _ = app.update(Message::WindowCloseRequested(output));
        assert!(!app.has_animation());
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
        let _ = app.update(Message::WindowClosed(output));
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
    }

    #[test]
    fn ready_output_uses_applied_background_after_a_finished_mode_change() {
        let mut app = app_on_air();
        let _ = app.update(Message::OutputStateChanged(OutputState::Clear));
        let mut settings = app.settings.clone();
        let background = sdw_core::theme::Rgb::new(0.2, 0.3, 0.4);
        settings.styles.song.theme.background = background;
        let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
        assert_eq!(app.live_frame().background, background);
        assert!(!app.has_animation());
    }

    #[test]
    fn native_frames_advance_live_and_local_demo_then_unsubscribe_without_refreshing_captions() {
        use crate::theme_dialog::{Message as ThemeMessage, TransitionTarget};
        use sdw_core::transition::{TransitionMode, TransitionSpec};
        use std::time::{Duration, Instant};

        let mut app = live_song();
        app.phase = super::Phase::Operator;
        let idle_subscriptions = app.subscription().units();
        app.settings.transitions.slides = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 1000,
        };
        let now = Instant::now();
        let _ = app.update(Message::LiveMoved(crate::message::Step::Next));
        let _ = app.update(Message::ThemeRequested);
        let _ = app.update(Message::Theme(ThemeMessage::PreviewTransition(
            TransitionTarget::Slides,
        )));
        assert_eq!(app.subscription().units(), idle_subscriptions + 1);
        assert!(matches!(&app.modal, Some(Modal::Theme(dialog)) if dialog.has_animation()));
        app.captions.live_position = "unchanged during animation".into();
        let _ = app.update(Message::AnimationFrame(now + Duration::from_millis(250)));
        let opacity = app.live_frame().body_opacity;
        assert!(opacity > 0.45 && opacity < 0.55);
        let _ = app.update(Message::AnimationFrame(now));
        assert_eq!(app.live_frame().body_opacity, opacity);
        assert_eq!(
            app.captions.live_position.as_ref(),
            "unchanged during animation"
        );
        let _ = app.update(Message::AnimationFrame(now + Duration::from_secs(3)));
        assert!(!app.has_animation());
        assert_eq!(app.subscription().units(), idle_subscriptions);
        assert!(matches!(&app.modal, Some(Modal::Theme(dialog)) if !dialog.has_animation()));
        assert_eq!(app.live.as_ref().unwrap().index(), 1);
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "continued");
        let _ = app.update(Message::Theme(ThemeMessage::PreviewTransition(
            TransitionTarget::Slides,
        )));
        assert!(app.has_animation());
        let _ = app.update(Message::ModalDismissed);
        assert!(!app.has_animation());
        assert_eq!(app.live.as_ref().unwrap().index(), 1);
    }

    #[test]
    fn applied_settings_do_not_change_active_fade_or_live_style_until_next_go_live() {
        use sdw_core::transition::{TransitionMode, TransitionSpec};
        use std::time::{Duration, Instant};
        let mut app = live_song();
        let original_theme = app.live_theme.clone();
        app.settings.transitions.slides = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::LiveSlideSelected(2));
        let mut settings = app.settings.clone();
        settings.transitions.slides = TransitionSpec::default();
        settings.styles.song.theme.body = sdw_core::theme::Rgb::new(0.0, 1.0, 0.0);
        let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
        let now = Instant::now();
        let _ = app.update(Message::AnimationFrame(now + Duration::from_millis(600)));
        assert!(app.has_animation());
        assert_eq!(app.live_frame().theme, &original_theme);
        let _ = app.update(Message::AnimationFrame(now + Duration::from_secs(2)));
        let _ = app.update(Message::LiveSlideSelected(0));
        assert!(!app.has_animation());
        assert_eq!(app.live_frame().theme, &original_theme);
        let _ = app.update(Message::GoLive);
        assert_eq!(
            app.live_frame().theme.body,
            sdw_core::theme::Rgb::new(0.0, 1.0, 0.0)
        );
    }

    #[test]
    fn output_lifecycle_cuts_animation_without_changing_the_live_cursor_or_modes_on_move() {
        for state in [OutputState::Show, OutputState::Black, OutputState::Clear] {
            let mut app = live_with_two_songs();
            app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
                mode: sdw_core::transition::TransitionMode::Fade,
                duration_ms: 1000,
            };
            let _ = app.update(Message::OutputStateChanged(state));
            let _ = app.update(Message::LiveSlideSelected(1));
            assert!(app.has_animation());
            let old_output = app.output.unwrap();
            let _ = app.update(Message::DisplaySelected(2));
            assert!(!app.has_animation());
            assert_eq!(app.live.as_ref().unwrap().index(), 1);
            assert_eq!(app.output_state, state);
            let _ = app.update(Message::WindowClosed(old_output));
            assert_eq!(app.output_state, state);
            assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "two");
            let _ = app.update(Message::LiveSlideSelected(0));
            assert!(app.has_animation());
            let output = app.output.unwrap();
            let _ = app.update(Message::OutputDismissed);
            assert!(!app.has_animation());
            let _ = app.update(Message::WindowClosed(output));
            assert_eq!(app.output_state, OutputState::Show);
            assert_eq!(app.live_frame().body_opacity, 1.0);
        }
    }

    #[test]
    fn modes_use_destination_options_and_show_uses_the_departing_mode_option() {
        use sdw_core::transition::{TransitionMode, TransitionSpec};
        for (start, destination, toggled) in [
            (OutputState::Show, OutputState::Black, false),
            (OutputState::Show, OutputState::Clear, true),
            (OutputState::Clear, OutputState::Black, true),
            (OutputState::Black, OutputState::Clear, false),
            (OutputState::Black, OutputState::Show, true),
            (OutputState::Clear, OutputState::Show, false),
        ] {
            let mut app = live_song();
            app.output = Some(window::Id::unique());
            let _ = app.update(Message::OutputStateChanged(start));
            app.settings.transitions.black = TransitionSpec {
                mode: TransitionMode::Fade,
                duration_ms: 1000,
            };
            app.settings.transitions.clear = TransitionSpec {
                mode: TransitionMode::Fade,
                duration_ms: 2000,
            };
            let command = if toggled {
                Message::OutputStateToggled(if destination == OutputState::Show {
                    start
                } else {
                    destination
                })
            } else {
                Message::OutputStateChanged(destination)
            };
            let _ = app.update(command);
            assert_eq!(app.output_state, destination);
            assert!(app.has_animation(), "{start:?} to {destination:?}");
            let now = std::time::Instant::now();
            let _ = app.update(Message::AnimationFrame(
                now + std::time::Duration::from_millis(1100),
            ));
            let uses_clear = destination == OutputState::Clear
                || (destination == OutputState::Show && start == OutputState::Clear);
            assert_eq!(app.has_animation(), uses_clear);
            let _ = app.update(Message::AnimationFrame(
                now + std::time::Duration::from_secs(3),
            ));
            assert!(!app.has_animation());
            assert_eq!(
                app.live_frame().body_opacity,
                if destination == OutputState::Show {
                    1.0
                } else {
                    0.0
                }
            );
        }
    }

    #[test]
    fn go_live_retargets_the_frame_to_the_latest_preview_with_saved_slide_options() {
        let mut app = live_song();
        app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
            mode: sdw_core::transition::TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::PreviewSlideSelected(2));
        let _ = app.update(Message::GoLive);
        assert_eq!(app.live.as_ref().unwrap().index(), 2);
        assert!(app.has_animation());
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "first");
        let _ = app.update(Message::PreviewSlideSelected(3));
        let _ = app.update(Message::GoLive);
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
        let _ = app.update(Message::AnimationFrame(
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        ));
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
        assert!(!app.has_animation());
    }

    #[test]
    fn live_navigation_samples_a_shared_fade_and_ignores_duplicate_targets() {
        let mut app = live_song();
        app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
            mode: sdw_core::transition::TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::LiveSlideSelected(2));
        assert_eq!(app.live.as_ref().unwrap().index(), 2);
        assert!(app.has_animation());
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "first");
        let now = std::time::Instant::now();
        let _ = app.update(Message::AnimationFrame(
            now + std::time::Duration::from_millis(250),
        ));
        let opacity = app.live_frame().body_opacity;
        assert!(opacity > 0.45 && opacity < 0.55);
        let _ = app.update(Message::LiveSlideSelected(2));
        assert_eq!(app.live_frame().body_opacity, opacity);
        let _ = app.update(Message::AnimationFrame(
            now + std::time::Duration::from_secs(2),
        ));
        assert!(!app.has_animation());
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "chorus");
        assert_eq!(app.live_frame().body_opacity, 1.0);
    }

    #[test]
    fn logo_mode_works_when_ready_and_live_with_shortcut_l() {
        let mut app = App::default();
        let output = window::Id::unique();
        app.output = Some(output);
        app.settings.output.logo_background = sdw_core::theme::Rgb::from_rgb8(18, 24, 30);

        let Some(toggle_logo) = super::shortcut(iced::keyboard::Key::Character("l".into())) else {
            panic!("expected L shortcut");
        };
        let _ = app.update(toggle_logo.clone());
        assert_eq!(app.output_state, OutputState::Logo);
        assert_eq!(app.live_frame().logo_opacity, 1.0);
        assert_eq!(app.live_frame().body_opacity, 0.0);
        assert_eq!(
            app.live_frame().background,
            app.settings.output.logo_background
        );
        assert!(app.captions.mode_hint.contains(t().slides.logo_ready_hint));

        let _ = app.update(toggle_logo.clone());
        assert_eq!(app.output_state, OutputState::Show);
        assert_eq!(app.live_frame().logo_opacity, 0.0);

        let mut app = live_song();
        app.output = Some(window::Id::unique());
        app.settings.transitions.logo = sdw_core::transition::TransitionSpec {
            mode: sdw_core::transition::TransitionMode::Fade,
            duration_ms: 400,
        };
        let _ = app.update(toggle_logo);
        assert_eq!(app.output_state, OutputState::Logo);
        assert!(app.has_animation());
        assert!(app.captions.mode_hint.contains("1"));
        assert!(!app.captions.mode_hint.contains(t().slides.logo_ready_hint));
    }

    #[test]
    fn confirmed_section_shortcuts_cycle_without_changing_output_or_schedule() {
        let mut app = live_song();
        app.output_state = OutputState::Black;
        let revision = app.schedule.revision();
        for expected in [3, 0] {
            let _ = app.update(Message::SectionShortcutChecked(
                'v',
                app.modal_ticket,
                app.live_generation,
                false,
            ));
            assert_eq!(app.live.as_ref().unwrap().index(), expected);
        }
        assert_eq!(app.output_state, OutputState::Black);
        assert!(app.output.is_none());
        assert_eq!(app.schedule.revision(), revision);
    }

    #[test]
    fn section_shortcuts_ignore_focused_inputs_and_stale_focus_results() {
        let mut app = live_song();
        for (ticket, generation, focused) in [
            (app.modal_ticket, app.live_generation, true),
            (app.modal_ticket.wrapping_add(1), app.live_generation, false),
            (app.modal_ticket, app.live_generation.wrapping_sub(1), false),
        ] {
            let _ = app.update(Message::SectionShortcutChecked(
                'v', ticket, generation, focused,
            ));
            assert_eq!(app.live.as_ref().unwrap().index(), 0);
        }
        app.open_modal(Modal::Unsaved(Pending::Quit));
        let _ = app.update(Message::SectionShortcutChecked(
            'v',
            app.modal_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
    }

    fn alt_key(modifiers: iced::keyboard::Modifiers, repeat: bool) -> iced::Event {
        let key = iced::keyboard::Key::Character("v".into());
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            modified_key: iced::keyboard::Key::Character("√".into()),
            key,
            physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyV),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat,
        })
    }

    #[test]
    fn section_shortcut_events_require_exact_alt_without_repeat_or_capture() {
        use iced::event::Status;
        use iced::keyboard::Modifiers;
        let window = window::Id::unique();
        for (modifiers, repeat, status) in [
            (Modifiers::ALT, true, Status::Ignored),
            (Modifiers::ALT, false, Status::Captured),
            (Modifiers::ALT | Modifiers::CTRL, false, Status::Ignored),
            (Modifiers::ALT | Modifiers::SHIFT, false, Status::Ignored),
            (Modifiers::ALT | Modifiers::LOGO, false, Status::Ignored),
        ] {
            assert!(super::operator_shortcut(alt_key(modifiers, repeat), status, window).is_none());
        }
        assert!(matches!(
            super::operator_shortcut(alt_key(Modifiers::ALT, false), Status::Ignored, window),
            Some(Message::SectionShortcutRequested(id, 'V')) if id == window
        ));
    }

    #[test]
    fn output_section_shortcuts_bypass_control_input_focus_but_respect_modals() {
        let mut app = live_song();
        let output = window::Id::unique();
        app.output = Some(output);
        app.control = Some(window::Id::unique());
        let _ = app.update(Message::SectionShortcutRequested(app.control.unwrap(), 'V'));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
        let _ = app.update(Message::SectionShortcutRequested(output, 'V'));
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
        assert_eq!(&*app.captions.live_position, "4 / 4");
        app.open_modal(Modal::Unsaved(Pending::Quit));
        let _ = app.update(Message::SectionShortcutRequested(output, 'V'));
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
    }

    #[test]
    fn applied_labels_refresh_operator_rules_without_recompiling_live_or_source() {
        let mut app = live_song();
        let live = app.live.as_ref().unwrap().share();
        let revision = app.schedule.revision();
        let original_theme = app.live_theme.clone();
        let mut settings = app.settings.clone();
        settings.labels.rules[0].color = sdw_core::theme::Rgb::from_rgb8(250, 230, 30);
        settings.labels.rules[0].shortcut = Some('Z');
        let _ = app.apply_settings(settings);
        for index in [0, 1, 3] {
            let rule = crate::panes::label_rule(&live, index, &app.settings.labels).unwrap();
            assert_eq!(rule.color, sdw_core::theme::Rgb::from_rgb8(250, 230, 30));
        }
        let _ = app.update(Message::SectionShortcutChecked(
            'V',
            app.modal_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
        let _ = app.update(Message::SectionShortcutChecked(
            'Z',
            app.modal_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
        assert!(std::sync::Arc::ptr_eq(
            &live,
            &app.live.as_ref().unwrap().share()
        ));
        assert_eq!(app.schedule.revision(), revision);
        assert_eq!(app.live_theme, original_theme);
    }

    #[test]
    fn plain_output_keys_and_clipboard_shortcuts_keep_their_behavior() {
        use iced::event::Status;
        use iced::keyboard::{Event, Key, Modifiers};
        let window = window::Id::unique();
        for (letter, expected) in [("b", OutputState::Black), ("c", OutputState::Clear)] {
            let mut key = alt_key(Modifiers::empty(), false);
            let iced::Event::Keyboard(Event::KeyPressed { key: character, .. }) = &mut key else {
                unreachable!();
            };
            *character = Key::Character(letter.into());
            assert!(matches!(
                super::operator_shortcut(key.clone(), Status::Ignored, window),
                Some(Message::OutputStateToggled(state)) if state == expected
            ));
            for modifier in [Modifiers::CTRL, Modifiers::LOGO] {
                let iced::Event::Keyboard(Event::KeyPressed { modifiers, .. }) = &mut key else {
                    unreachable!();
                };
                *modifiers = modifier;
                assert!(super::operator_shortcut(key.clone(), Status::Ignored, window).is_none());
            }
        }
    }

    #[test]
    fn section_shortcuts_leave_scripture_and_unknown_sections_unchanged() {
        let mut app = App::default();
        let mut deck = sdw_core::compile::song(
            &Song::new("Custom", "[Custom]\none\n[Verse 1]\ntwo", None),
            4,
        );
        assert!(crate::panes::label_rule(&deck, 0, &app.settings.labels).is_none());
        deck.kind = sdw_core::slide::ContentKind::Scripture;
        assert!(crate::panes::label_rule(&deck, 1, &app.settings.labels).is_none());
        assert!(crate::panes::label_rule(&deck, 0, &app.settings.labels).is_none());
        app.live = sdw_core::Presentation::new(std::sync::Arc::new(deck));
        let _ = app.update(Message::SectionShortcutChecked(
            'V',
            app.modal_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
    }

    #[test]
    fn focus_results_from_previous_live_and_closed_modals_are_discarded() {
        let mut app = live_song();
        let old_generation = app.live_generation;
        let _ = app.update(Message::GoLive);
        let _ = app.update(Message::SectionShortcutChecked(
            'V',
            app.modal_ticket,
            old_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
        let old_ticket = app.modal_ticket;
        let _ = app.update(Message::ThemeRequested);
        let _ = app.update(Message::ModalDismissed);
        let _ = app.update(Message::SectionShortcutChecked(
            'V',
            old_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
    }

    #[test]
    fn new_without_changes_does_not_ask() {
        let mut app = App::default();

        let _ = app.update(Message::ScheduleNewRequested);

        assert!(app.modal.is_none());
    }

    #[test]
    fn new_with_unsaved_changes_asks_for_confirmation() {
        let mut app = dirty_app();

        let _ = app.update(Message::ScheduleNewRequested);

        assert_eq!(pending(&app), Some(Pending::New));
        assert!(!app.schedule.is_empty());
    }

    #[test]
    fn discard_runs_pending_action() {
        let mut app = dirty_app();
        let _ = app.update(Message::ScheduleNewRequested);

        let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

        assert!(app.modal.is_none());
        assert!(app.schedule.is_empty());
    }

    #[test]
    fn cancel_keeps_schedule() {
        let mut app = dirty_app();
        let _ = app.update(Message::ScheduleNewRequested);

        let _ = app.update(Message::Unsaved(UnsavedChoice::Cancel));

        assert!(app.modal.is_none());
        assert!(!app.schedule.is_empty());
    }

    #[test]
    fn cancelling_update_confirmation_keeps_the_dirty_schedule() {
        let mut app = dirty_app();

        let _ = app.guard(Pending::Update);
        assert_eq!(pending(&app), Some(Pending::Update));

        let _ = app.update(Message::Unsaved(UnsavedChoice::Cancel));
        assert!(app.modal.is_none());
        assert!(app.schedule.is_dirty());
        assert!(app.exit_handoff.lock().unwrap().is_none());
    }

    #[test]
    fn another_save_completion_leaves_the_confirmed_update_pending() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, None);
        let old_id = app.schedule_save_id;
        let _ = app.update(Message::ScheduleSavePathChosen(old_id, None));
        let _ = app.request_schedule_save(false, Some(Pending::Update));

        let _ = app.update(Message::ScheduleSaved(
            old_id,
            app.schedule.revision(),
            Ok("other.sdw".into()),
        ));

        assert!(app.schedule.is_dirty());
        assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::Update));
    }

    #[test]
    fn update_waits_for_each_media_import_result() {
        let mut app = App::default();
        let _ = app.update(Message::MediaImportPicked(Some("first.mp4".into())));
        let _ = app.update(Message::MediaImportPicked(Some("second.mp4".into())));
        assert!(app.update_work_in_flight());

        let _ = app.update(Message::MediaImported(Err("first failed".into())));
        assert!(app.update_work_in_flight());
        let _ = app.update(Message::MediaImported(Err("second failed".into())));
        assert!(!app.update_work_in_flight());
    }

    #[test]
    fn failed_schedule_save_cancels_update_restart() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, Some(Pending::Update));

        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            app.schedule.revision(),
            Err(crate::files::SaveFailure::Failed("save failed".into())),
        ));

        assert!(app.schedule_save.is_none());
        assert!(app.schedule.is_dirty());
        assert!(app.exit_handoff.lock().unwrap().is_none());
    }

    #[test]
    fn save_confirmation_attaches_action_to_running_save() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, None);
        let id = app.schedule_save_id;
        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Save));

        assert!(app.modal.is_none());
        assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::New));
        assert_eq!(app.schedule_save_id, id);
        let _ = app.update(Message::ScheduleSaved(
            id,
            app.schedule.revision(),
            Ok("sunday.sdw".into()),
        ));
        assert!(app.schedule.is_empty());
    }

    #[test]
    fn attached_action_does_not_discard_edits_made_after_save_started() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, None);
        let revision = app.schedule.revision();
        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
        app.schedule.remove(0);
        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            revision,
            Ok("sunday.sdw".into()),
        ));
        assert!(app.schedule.is_dirty());
        assert!(app.schedule_save.is_none());
    }

    #[test]
    fn successful_save_continues_pending_action() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
        let revision = app.schedule.revision();

        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            revision,
            Ok(PathBuf::from("sunday.sdw")),
        ));

        assert!(app.schedule.is_empty());
    }

    #[test]
    fn failed_save_cancels_pending_action() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
        let revision = app.schedule.revision();

        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            revision,
            Err(SaveFailure::Failed("broken".into())),
        ));

        assert!(!app.schedule.is_empty());
        assert!(app.schedule_save.is_none());
        assert_eq!(app.notices, [Notice::Failure("broken".into())]);
    }

    #[test]
    fn taken_file_name_is_explained_with_a_save_as_banner() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, None);
        let revision = app.schedule.revision();

        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            revision,
            Err(SaveFailure::Taken("sunday.sdw".into())),
        ));

        assert!(matches!(&app.notices[..], [Notice::Taken(title)] if title.contains("sunday.sdw")));
        assert!(app.captions.status.starts_with(t().status.not_saved));
        assert!(app.schedule.is_dirty());
    }

    #[test]
    fn enter_saves_from_the_unsaved_prompt() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.update(Message::ScheduleNewRequested);
        assert!(app.captions.unsaved_saved.contains(t().unsaved.never_saved));

        let _ = app.update(Message::ModalSubmitted);

        assert!(app.modal.is_none());
        assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::New));
    }

    #[test]
    fn new_schedule_says_what_stays_live() {
        let mut app = live_with_two_songs();

        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

        assert!(app.schedule.is_empty());
        assert!(app.captions.status.starts_with(t().status.new_schedule));
        assert!(app.captions.status.contains("First"));
    }

    #[test]
    fn saving_records_when_it_happened() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.request_schedule_save(false, None);
        let revision = app.schedule.revision();

        let _ = app.update(Message::ScheduleSaved(
            app.schedule_save_id,
            revision,
            Ok(PathBuf::from("sunday.sdw")),
        ));

        assert!(app.saved_at.is_some());
    }

    #[test]
    fn cancelling_save_location_cancels_pending_action() {
        let mut app = dirty_app();
        app.control = Some(window::Id::unique());
        let _ = app.update(Message::ScheduleNewRequested);
        let _ = app.update(Message::Unsaved(UnsavedChoice::Save));

        let _ = app.update(Message::ScheduleSavePathChosen(app.schedule_save_id, None));

        assert!(app.schedule_save.is_none());
        assert!(!app.schedule.is_empty());
    }

    #[test]
    fn closing_control_window_with_unsaved_changes_asks_for_confirmation() {
        let mut app = dirty_app();
        let control = window::Id::unique();
        app.control = Some(control);

        let _ = app.update(Message::WindowCloseRequested(control));

        assert_eq!(pending(&app), Some(Pending::Quit));
        assert_eq!(&*app.captions.unsaved_title, t().unsaved.quit_title);
        assert!(!app.captions.unsaved_body.is_empty());
        assert!(!app.captions.unsaved_file.is_empty());
        assert_eq!(&*app.captions.unsaved_saved, t().unsaved.never_saved);
    }

    #[test]
    fn close_request_is_ignored_while_another_dialog_is_open() {
        let mut app = dirty_app();
        let control = window::Id::unique();
        app.control = Some(control);
        let _ = app.update(Message::ThemeRequested);

        let _ = app.update(Message::WindowCloseRequested(control));

        assert!(matches!(app.modal, Some(Modal::Theme(_))));
    }

    fn summaries(titles: &[&str]) -> Vec<SongSummary> {
        let mut library = Library::open_in_memory().unwrap();

        for title in titles {
            library.insert_song(&Song::new(title, "one", None)).unwrap();
        }

        library.search_songs("", usize::MAX).unwrap()
    }

    #[test]
    fn enter_with_stale_result_waits_for_current_query() {
        let mut app = App {
            song_results: summaries(&["Allah Peduli"]),
            search: "kasih".into(),
            ..App::default()
        };

        let _ = app.update(Message::SearchSubmitted);

        assert!(app.pick_first_song);
    }

    #[test]
    fn current_query_result_fulfils_pending_enter() {
        let mut app = App {
            search: "kasih".into(),
            ..App::default()
        };
        let _ = app.update(Message::SearchSubmitted);

        let _ = app.update(Message::SongsFound(
            "kasih".into(),
            Ok(summaries(&["Kasih"])),
        ));

        assert!(!app.pick_first_song);
        assert_eq!(&*app.song_results_query, "kasih");
    }

    #[test]
    fn typing_again_cancels_pending_enter() {
        let mut app = App {
            search: "kas".into(),
            ..App::default()
        };
        let _ = app.update(Message::SearchSubmitted);

        let _ = app.update(Message::SearchChanged("kasih".into()));

        assert!(!app.pick_first_song);
    }

    #[test]
    fn old_query_results_are_not_used() {
        let mut app = App {
            search: "kasih".into(),
            ..App::default()
        };

        let _ = app.update(Message::SongsFound("ka".into(), Ok(summaries(&["Kami"]))));

        assert!(app.song_results.is_empty());
    }

    fn library_song() -> (sdw_library::SongId, Song) {
        let mut library = Library::open_in_memory().unwrap();
        let song = Song::new("A", "one", None);
        let id = library.insert_song(&song).unwrap();

        (id, song)
    }

    #[test]
    fn stale_editor_save_does_not_close_new_editor() {
        let (id, song) = library_song();
        let mut app = App::default();
        let _ = app.open_editor(Some(id), &song);
        let old_ticket = app.modal_ticket;
        let _ = app.update(Message::Editor(editor::Message::Save));
        let _ = app.update(Message::Editor(editor::Message::Cancel));
        let _ = app.update(Message::SongCreateRequested);

        let _ = app.update(Message::SongSaved(old_ticket, true, Ok((id, song))));

        assert!(matches!(app.modal, Some(Modal::Editor(_))));
    }

    #[test]
    fn editor_save_closes_requesting_editor() {
        let (id, song) = library_song();
        let mut app = App::default();
        let _ = app.open_editor(Some(id), &song);
        let ticket = app.modal_ticket;

        let _ = app.update(Message::SongSaved(ticket, true, Ok((id, song))));

        assert!(app.modal.is_none());
    }

    #[test]
    fn editor_apply_keeps_editor_open_and_records_origin() {
        let (id, song) = library_song();
        let mut app = App::default();
        let _ = app.open_editor(None, &Song::new("Draft", "one", None));
        let ticket = app.modal_ticket;

        let _ = app.update(Message::SongSaved(ticket, false, Ok((id, song))));

        let Some(Modal::Editor(editor)) = &mut app.modal else {
            panic!("editor should remain open after Apply");
        };
        let editor::Action::Save { origin, close, .. } = editor.update(editor::Message::Save)
        else {
            panic!("expected save action");
        };
        assert_eq!(origin, Some(id));
        assert!(close);
    }

    #[test]
    fn loaded_song_does_not_replace_other_dialog() {
        let (id, song) = library_song();
        let mut app = App::default();
        let _ = app.update(Message::ThemeRequested);

        let _ = app.update(Message::SongEditLoaded(id, Ok(song)));

        assert!(matches!(app.modal, Some(Modal::Theme(_))));
    }

    #[test]
    fn stale_theme_save_keeps_new_dialog_open_but_still_applies() {
        let mut app = App::default();
        let _ = app.update(Message::ThemeRequested);
        let old_ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::Cancel));
        let _ = app.update(Message::ThemeRequested);
        let mut settings = app.settings.clone();
        settings.styles.song.max_lines = 7;

        let _ = app.update(Message::SettingsSaved(
            old_ticket,
            true,
            Ok(Box::new(settings)),
        ));

        assert!(matches!(app.modal, Some(Modal::Theme(_))));
        assert_eq!(app.settings.styles.song.max_lines, 7);
    }

    #[test]
    fn stale_editor_save_failure_is_reported_in_library() {
        let mut app = App::default();
        let _ = app.update(Message::ThemeRequested);
        let ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::Cancel));

        let _ = app.update(Message::SongSaved(ticket, true, Err("broken".into())));

        assert_eq!(app.library_error.as_deref(), Some("broken"));
    }

    #[test]
    fn library_error_survives_other_successful_operations() {
        let mut app = App {
            search: "a".into(),
            library_error: Some("import failed".into()),
            ..App::default()
        };

        let _ = app.update(Message::SongsFound("a".into(), Ok(summaries(&["A"]))));
        let _ = app.update(Message::BibleDeleted(app.modal_ticket, Ok(())));

        assert_eq!(app.library_error.as_deref(), Some("import failed"));
    }

    #[test]
    fn library_error_can_be_dismissed() {
        let mut app = App {
            library_error: Some("import failed".into()),
            ..App::default()
        };

        let _ = app.update(Message::LibraryErrorDismissed);

        assert!(app.library_error.is_none());
    }

    #[test]
    fn library_open_failure_is_reported_clearly() {
        let mut app = App::default();

        let _ = app.update(Message::LibraryOpened(Err("disk full".into())));
        let _ = app.update(Message::SongLoaded(
            library_song().0,
            Err("disk full".into()),
        ));

        assert_eq!(
            app.library_unavailable.as_deref(),
            Some(
                "disk full. Songs, Bibles and saved themes are unavailable; schedules still work."
            )
        );
        assert_eq!(app.notices, [Notice::Library]);
    }

    fn numbered_summaries(count: usize) -> Vec<SongSummary> {
        let titles: Vec<String> = (0..count).map(|index| format!("Song {index:03}")).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();

        summaries(&titles)
    }

    #[test]
    fn results_are_truncated_only_beyond_limit() {
        let mut app = App::default();

        let _ = app.update(Message::SongsFound(
            "".into(),
            Ok(numbered_summaries(super::SONG_LIMIT)),
        ));
        assert!(!app.songs_truncated);
        assert_eq!(app.song_results.len(), super::SONG_LIMIT);

        let _ = app.update(Message::SongsFound(
            "".into(),
            Ok(numbered_summaries(super::SONG_LIMIT + 1)),
        ));
        assert!(app.songs_truncated);
        assert_eq!(app.song_results.len(), super::SONG_LIMIT);
    }

    #[test]
    fn schedule_is_restored_from_recovery_file() {
        let mut app = App::default();

        let _ = app.update(Message::RecoveryLoaded(Ok(Some(vec![ScheduledItem::new(
            ScheduleItem::Song(Song::new("Recovered", "one", None)),
        )]))));

        assert_eq!(app.schedule.entries().len(), 1);
        assert!(app.schedule.is_recovered());
    }

    #[test]
    fn recovery_does_not_overwrite_filled_schedule() {
        let mut app = dirty_app();

        let _ = app.update(Message::RecoveryLoaded(Ok(Some(vec![ScheduledItem::new(
            ScheduleItem::Song(Song::new("Recovered", "one", None)),
        )]))));

        assert!(!app.schedule.is_recovered());
        assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
    }

    #[test]
    fn discard_on_quit_drops_recovery() {
        let mut app = dirty_app();
        let control = window::Id::unique();
        app.control = Some(control);
        let _ = app.update(Message::WindowCloseRequested(control));

        let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

        assert!(app.schedule.is_empty());
        assert!(!app.schedule.is_dirty());
    }

    fn screen(id: u32, name: &str) -> Display {
        Display {
            id,
            backend_name: name.into(),
            physical_width: 1920,
            physical_height: 1080,
            name: name.into(),
            title: name.into(),
            resolution: "1920×1080".into(),
            detail: "1920×1080 · External".into(),
            origin: Point::ORIGIN,
            size: Size::new(1920.0, 1080.0),
            is_primary: false,
            is_builtin: false,
        }
    }

    fn app_on_air() -> App {
        let mut app = App::default();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![
            screen(1, "HDMI-1"),
            screen(2, "eDP-1"),
        ])));
        app.settings.output.monitor = Some(screen(1, "HDMI-1").preference());
        app.output = Some(window::Id::unique());
        app.output_display = Some(1);
        app
    }

    fn live_with_two_songs() -> App {
        let mut app = app_on_air();
        for title in ["First", "Second"] {
            app.schedule.push(
                ScheduleItem::Song(Song::new(title, "one\n\ntwo", None)),
                None,
                &app.settings.styles,
            );
        }
        app.schedule.select(0);
        let _ = app.update(Message::GoLive);
        app
    }

    #[test]
    fn status_names_the_live_item_while_another_is_previewed() {
        let mut app = live_with_two_songs();
        assert!(
            app.captions
                .status
                .starts_with(&*fill(t().status.on_air, &[("screen", &"HDMI-1")]))
        );

        app.schedule.select(1);
        let _ = app.update(Message::SearchFocused);

        let preview = fill(t().status.preview, &[("title", &"Second")]);
        assert!(app.captions.status.ends_with(&*preview));
    }

    #[test]
    fn black_and_clear_explain_how_to_return() {
        let mut app = live_with_two_songs();

        let _ = app.update(Message::OutputStateToggled(OutputState::Black));
        assert!(app.captions.status.starts_with(t().status.black));
        assert!(app.captions.live_position.starts_with(t().toolbar.black));
        assert!(app.captions.mode_hint.starts_with(t().slides.black_body));

        let _ = app.update(Message::OutputStateToggled(OutputState::Clear));
        assert!(app.captions.status.starts_with(t().status.clear));

        let _ = app.update(Message::OutputStateToggled(OutputState::Clear));
        assert!(app.captions.mode_hint.is_empty());
        assert_eq!(
            &*app.captions.live_position,
            fill(t().slides.position, &[("position", &1), ("total", &2)])
        );
    }

    #[test]
    fn unplugged_output_screen_is_not_replaced_silently() {
        let mut app = app_on_air();

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

        assert_eq!(app.disconnected.as_deref(), Some("HDMI-1"));
        assert_eq!(app.selected, None);
        assert!(app.notices.contains(&Notice::Disconnected));
    }

    #[test]
    fn reconnected_screen_is_selected_again() {
        let mut app = app_on_air();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![
            screen(7, "HDMI-1"),
            screen(2, "eDP-1"),
        ])));

        assert_eq!(app.selected, Some(7));
        assert!(app.disconnected.is_none());
        assert!(!app.notices.contains(&Notice::Disconnected));
    }

    #[test]
    fn picking_another_screen_clears_the_disconnect() {
        let mut app = app_on_air();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

        let _ = app.update(Message::DisplaySelected(2));

        assert_eq!(app.selected, Some(2));
        assert!(app.disconnected.is_none());
    }

    #[test]
    fn missing_or_ambiguous_remembered_monitor_prevents_startup_output() {
        for displays in [
            vec![screen(1, "Operator")],
            vec![screen(1, "Projector"), screen(2, "Projector")],
        ] {
            let mut app = App::default();
            let mut settings = sdw_core::Settings::default();
            settings.general.open_output_on_startup = true;
            settings.output.monitor = Some(screen(9, "Projector").preference());
            let _ = app.update(Message::LibraryOpened(Ok(Box::new(settings.into()))));
            let _ = app.update(Message::DisplaysLoaded(Ok(displays)));
            let _ = app.update(Message::ControlOpened);
            assert_eq!(app.selected, None);
            assert!(app.output.is_none());

            let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(3, "Projector")])));
            assert_eq!(app.selected, Some(3));
            assert!(app.output.is_none());
        }
    }

    #[test]
    fn settings_cancel_discards_draft_and_waits_while_saving() {
        let mut app = App::default();
        let settings = app.settings.clone();
        let _ = app.update(Message::ThemeRequested);
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
        let _ = app.update(Message::ModalDismissed);
        assert!(app.modal.is_none());
        assert_eq!(app.settings, settings);

        let _ = app.update(Message::ThemeRequested);
        let ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::Apply));
        let _ = app.update(Message::ModalDismissed);
        assert!(matches!(app.modal, Some(Modal::Theme(_))));
        assert_eq!(app.settings, settings);
        let _ = app.update(Message::SettingsSaved(
            ticket,
            false,
            Err("disk full".into()),
        ));
        let Some(Modal::Theme(dialog)) = &mut app.modal else {
            panic!("settings dialog stays open after a failed save");
        };
        let crate::theme_dialog::Action::SaveSettings(saved, _) =
            dialog.update(crate::theme_dialog::Message::Apply)
        else {
            panic!("failed save permits retry");
        };
        assert_eq!(saved.styles.song.max_lines, 7);
    }

    #[test]
    fn cancelled_settings_refresh_keeps_runtime_displays_and_output() {
        for result in [Ok(vec![screen(2, "eDP-1")]), Err("unavailable".into())] {
            let mut app = app_on_air();
            let displays = app.displays.clone();
            let output = app.output;
            let selected = app.selected;
            let _ = app.update(Message::ThemeRequested);
            let ticket = app.modal_ticket;
            let _ = app.update(Message::Theme(
                crate::theme_dialog::Message::RefreshDisplays,
            ));
            let _ = app.update(Message::ModalDismissed);

            let _ = app.update(Message::SettingsDisplaysLoaded(ticket, result));

            assert_eq!(app.displays, displays);
            assert_eq!(app.selected, selected);
            assert_eq!(app.output, output);
            assert_eq!(app.output_display, Some(1));
            assert!(app.disconnected.is_none());
            assert!(app.screens_error.is_none());
            assert!(app.modal.is_none());
        }
    }

    #[test]
    fn stale_settings_refresh_preserves_newer_monitors_output_and_draft() {
        for result in [
            Ok(vec![screen(1, "HDMI-1"), screen(2, "eDP-1")]),
            Err("unavailable".into()),
        ] {
            let mut app = live_with_two_songs();
            let _ = app.update(Message::OutputStateChanged(OutputState::Black));
            let live = app.live.as_ref().unwrap().share();
            let theme = app.live_theme.clone();
            let _ = app.update(Message::ThemeRequested);
            let old_ticket = app.modal_ticket;
            let _ = app.update(Message::Theme(
                crate::theme_dialog::Message::RefreshDisplays,
            ));
            let _ = app.update(Message::ModalDismissed);
            let _ = app.update(Message::ThemeRequested);
            let ticket = app.modal_ticket;
            let _ = app.update(Message::Theme(
                crate::theme_dialog::Message::RefreshDisplays,
            ));
            let displays = vec![
                screen(1, "HDMI-1"),
                screen(2, "eDP-1"),
                screen(3, "Projector"),
            ];
            let _ = app.update(Message::SettingsDisplaysLoaded(
                ticket,
                Ok(displays.clone()),
            ));
            let old_output = app.output.unwrap();
            let _ = app.update(Message::DisplaySelected(3));
            let _ = app.update(Message::WindowClosed(old_output));
            let output = app.output;
            let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
            let _ = app.update(Message::Theme(
                crate::theme_dialog::Message::MonitorSelected(Some(3)),
            ));

            let _ = app.update(Message::SettingsDisplaysLoaded(old_ticket, result));

            assert_eq!(app.displays, displays);
            assert_eq!(app.selected, Some(3));
            assert_eq!(app.output, output);
            assert_eq!(app.output_display, Some(3));
            assert_eq!(app.output_state, OutputState::Black);
            assert_eq!(app.live_theme, theme);
            assert!(std::sync::Arc::ptr_eq(
                &live,
                &app.live.as_ref().unwrap().share()
            ));
            assert!(app.disconnected.is_none());
            assert!(app.screens_error.is_none());
            let Some(Modal::Theme(dialog)) = &mut app.modal else {
                panic!("stale refresh keeps the newer settings dialog open");
            };
            let crate::theme_dialog::Action::SaveSettings(saved, _) =
                dialog.update(crate::theme_dialog::Message::Apply)
            else {
                panic!("newer settings draft remains editable");
            };
            assert_eq!(saved.styles.song.max_lines, 7);
            assert_eq!(
                saved.output.monitor,
                Some(screen(3, "Projector").preference())
            );
        }
    }

    #[test]
    fn stale_settings_refresh_and_save_keep_a_newer_draft() {
        let mut app = App::default();
        let _ = app.update(Message::ThemeRequested);
        let old_ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(
            crate::theme_dialog::Message::RefreshDisplays,
        ));
        let _ = app.update(Message::ModalDismissed);
        let _ = app.update(Message::ThemeRequested);
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
        let _ = app.update(Message::SettingsDisplaysLoaded(
            old_ticket,
            Err("unavailable".into()),
        ));
        let _ = app.update(Message::SettingsSaved(
            old_ticket,
            true,
            Ok(Box::new(app.settings.clone())),
        ));
        let Some(Modal::Theme(dialog)) = &mut app.modal else {
            panic!("stale callbacks keep the newer dialog open");
        };
        let crate::theme_dialog::Action::SaveSettings(saved, _) =
            dialog.update(crate::theme_dialog::Message::Apply)
        else {
            panic!("newer settings draft remains editable");
        };
        assert_eq!(saved.styles.song.max_lines, 7);
    }

    #[test]
    fn settings_monitor_moves_wait_for_close_and_keep_live_state() {
        let mut app = live_with_two_songs();
        let old_output = app.output.unwrap();
        let live = app.live.as_ref().unwrap().share();
        let theme = app.live_theme.clone();
        let _ = app.update(Message::OutputStateChanged(OutputState::Black));
        let mut settings = app.settings.clone();
        settings.output.monitor = Some(screen(2, "eDP-1").preference());
        let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
        assert_eq!(app.output, Some(old_output));
        assert_eq!(app.output_display, Some(1));
        let _ = app.update(Message::WindowClosed(old_output));
        assert_eq!(app.output_display, Some(2));
        assert_eq!(app.output_state, OutputState::Black);
        assert_eq!(app.live_theme, theme);
        assert!(std::sync::Arc::ptr_eq(
            &live,
            &app.live.as_ref().unwrap().share()
        ));
    }

    #[test]
    fn a_missing_move_target_cancels_reopening_output() {
        let mut app = live_with_two_songs();
        let old_output = app.output.unwrap();
        let _ = app.update(Message::DisplaySelected(2));
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
        let _ = app.update(Message::WindowClosed(old_output));
        assert!(app.output.is_none());
        assert_eq!(app.selected, None);
        assert!(!app.reopen_output);
    }

    #[test]
    fn rapid_monitor_changes_and_explicit_close_do_not_open_two_outputs() {
        let mut app = app_on_air();
        let old_output = app.output.unwrap();
        let _ = app.update(Message::DisplaySelected(2));
        let _ = app.update(Message::DisplaySelected(1));
        assert_eq!(app.output, Some(old_output));
        let _ = app.update(Message::WindowClosed(old_output));
        assert_eq!(app.output_display, Some(1));
        let output = app.output.unwrap();
        let _ = app.update(Message::DisplaySelected(2));
        let _ = app.update(Message::OutputDismissed);
        let _ = app.update(Message::WindowClosed(output));
        assert!(app.output.is_none());
    }

    #[test]
    fn unchanged_session_keeps_an_explicit_identical_monitor_selection() {
        let mut app = App::default();
        let displays = vec![screen(1, "Projector"), screen(2, "Projector")];
        let _ = app.update(Message::DisplaysLoaded(Ok(displays.clone())));
        let _ = app.update(Message::DisplaySelected(2));

        let _ = app.update(Message::DisplaysLoaded(Ok(displays)));

        assert_eq!(app.selected, Some(2));
        assert!(app.disconnected.is_none());
    }

    #[test]
    fn a_reused_display_id_cannot_move_live_to_another_monitor() {
        let mut app = app_on_air();
        let output = app.output.unwrap();

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![
            screen(1, "Replacement"),
            screen(2, "eDP-1"),
        ])));
        assert_eq!(app.disconnected.as_deref(), Some("HDMI-1"));
        let _ = app.update(Message::WindowClosed(output));

        assert_eq!(app.selected, None);
        assert!(app.output.is_none());
    }

    #[test]
    fn advance_after_go_live_copies_the_current_preview_first() {
        let mut app = live_with_two_songs();
        app.settings.general.advance_after_go_live = true;
        let _ = app.update(Message::PreviewSlideSelected(1));
        let _ = app.update(Message::GoLive);

        assert_eq!(&*app.live.as_ref().unwrap().deck().title, "First");
        assert_eq!(app.live.as_ref().unwrap().index(), 1);
        assert!(app.is_live(&app.schedule.entries()[0]));
        assert_eq!(app.schedule.selected(), Some(1));
        let _ = app.update(Message::GoLive);
        assert_eq!(&*app.live.as_ref().unwrap().deck().title, "Second");
        assert_eq!(app.schedule.selected(), Some(1));
    }

    #[test]
    fn moving_output_preserves_live_and_black_or_clear() {
        for state in [OutputState::Black, OutputState::Clear] {
            let mut app = live_with_two_songs();
            let live = app.live.as_ref().unwrap().share();
            let theme = app.live_theme.clone();
            let old_output = app.output.unwrap();
            let _ = app.update(Message::OutputStateChanged(state));

            let _ = app.update(Message::DisplaySelected(2));
            assert_eq!(app.output, Some(old_output));
            assert_eq!(app.output_display, Some(1));
            assert_eq!(
                app.settings.output.monitor,
                Some(screen(2, "eDP-1").preference())
            );
            let _ = app.update(Message::WindowClosed(old_output));

            assert_ne!(app.output, Some(old_output));
            assert_eq!(app.output_display, Some(2));
            assert_eq!(app.output_state, state);
            assert_eq!(app.live_theme, theme);
            assert!(std::sync::Arc::ptr_eq(
                &live,
                &app.live.as_ref().unwrap().share()
            ));
        }
    }

    #[test]
    fn settings_apply_recompiles_preview_and_keeps_live_snapshot() {
        let mut app = live_with_two_songs();
        app.schedule
            .mark_saved(PathBuf::from("service.sdw"), app.schedule.revision());
        let _ = app.update(Message::LiveSlideSelected(1));
        let live = app.live.as_ref().unwrap().share();
        let live_theme = app.live_theme.clone();
        let source = app.schedule.items();
        let _ = app.update(Message::ThemeRequested);
        let ticket = app.modal_ticket;
        let mut settings = app.settings.clone();
        settings.styles.song.license = "CCLI 123".into();
        settings.output.layout.format = sdw_core::settings::CanvasFormat::Standard;
        let settings = settings.clamped();

        let _ = app.update(Message::SettingsSaved(
            ticket,
            false,
            Ok(Box::new(settings)),
        ));

        assert!(matches!(app.modal, Some(Modal::Theme(_))));
        assert_eq!(
            app.schedule.preview().unwrap().current().footer.as_deref(),
            Some("CCLI 123")
        );
        assert!(std::sync::Arc::ptr_eq(
            &live,
            &app.live.as_ref().unwrap().share()
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 1);
        assert_eq!(app.live_theme, live_theme);
        assert_eq!(app.schedule.items(), source);
        assert!(!app.schedule.is_dirty());

        let _ = app.update(Message::ModalDismissed);
        assert!(app.modal.is_none());
        assert_eq!(&*app.settings.styles.song.license, "CCLI 123");
    }

    #[test]
    fn startup_uses_remembered_monitor_after_both_load_orders() {
        for preferences_first in [false, true] {
            let mut app = App::default();
            let remembered = screen(7, "Projector");
            let mut settings = sdw_core::Settings::default();
            settings.output.monitor = Some(remembered.preference());
            settings.general.open_output_on_startup = true;
            let preferences = Message::LibraryOpened(Ok(Box::new(settings.into())));
            let displays = Message::DisplaysLoaded(Ok(vec![screen(2, "Operator"), remembered]));
            let (first, second) = if preferences_first {
                (preferences, displays)
            } else {
                (displays, preferences)
            };

            let _ = app.update(first);
            let _ = app.update(second);
            assert_eq!(app.selected, Some(7));
            assert!(app.output.is_none());

            let _ = app.update(Message::ControlOpened);
            assert_eq!(app.output_display, Some(7));
            assert!(app.live.is_none());
            let output = app.output.unwrap();
            let _ = app.update(Message::OutputDismissed);
            let _ = app.update(Message::WindowClosed(output));
            let _ = app.update(Message::ControlOpened);
            assert!(app.output.is_none());
        }
    }

    #[test]
    fn saved_song_shows_a_toast_that_adds_it() {
        let (id, song) = library_song();
        let mut app = App::default();
        let _ = app.open_editor(None, &song);
        let ticket = app.modal_ticket;

        let _ = app.update(Message::SongSaved(ticket, true, Ok((id, song))));
        assert_eq!(app.toast.as_ref().and_then(super::Toast::saved), Some(id));

        let _ = app.update(Message::ToastAccepted);
        assert!(app.toast.is_none());
    }

    #[test]
    fn escape_cancels_the_unsaved_prompt() {
        let mut app = dirty_app();
        let _ = app.update(Message::ScheduleNewRequested);

        let _ = app.update(Message::ModalDismissed);

        assert!(app.modal.is_none());
        assert!(!app.schedule.is_empty());
    }

    #[test]
    fn unplugging_one_of_two_identical_screens_is_detected() {
        let mut app = App::default();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![
            screen(1, "DELL P2419H"),
            screen(2, "DELL P2419H"),
        ])));
        app.output = Some(window::Id::unique());
        app.output_display = Some(1);

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "DELL P2419H")])));

        assert_eq!(app.disconnected.as_deref(), Some("DELL P2419H"));
        assert_eq!(app.selected, None);
    }

    #[test]
    fn a_new_id_for_the_same_screen_keeps_the_output_on_it() {
        let mut app = app_on_air();
        app.selected = Some(1);

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![
            screen(9, "HDMI-1"),
            screen(2, "eDP-1"),
        ])));

        assert_eq!(app.output_display, Some(9));
        assert_eq!(app.selected, Some(9));
        assert!(app.disconnected.is_none());
    }

    #[test]
    fn dragging_a_row_reorders_the_schedule() {
        let mut app = dirty_app();
        app.schedule.push(
            ScheduleItem::Song(Song::new("B", "two", None)),
            None,
            &app.settings.styles,
        );

        let _ = app.update(Message::DragStarted(1));
        let _ = app.update(Message::DragOver(0));
        let _ = app.update(Message::DragEnded);

        assert_eq!(&*app.schedule.entries()[0].deck().title, "B");
        assert_eq!(app.schedule.selected(), Some(0));
        assert!(app.drag.is_none());
    }

    #[test]
    fn dragging_a_song_inserts_at_drop_target_and_ignores_drops_outside() {
        let mut app = dirty_app();
        app.schedule.push(
            ScheduleItem::Song(Song::new("C", "three", None)),
            None,
            &app.settings.styles,
        );
        let (id, song) = library_song();
        app.song_results = vec![SongSummary {
            id,
            title: song.title().into(),
        }];
        let control = window::Id::unique();
        let other = window::Id::unique();
        app.control = Some(control);
        app.control_width = 1280.0;
        app.control_height = 800.0;

        let _ = app.update(Message::SongDragStarted(id, iced::Point::new(500.0, 500.0)));
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song { target: None, .. })
        ));

        let _ = app.update(Message::DragMoved(other, iced::Point::new(10.0, 10.0)));
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song { cursor, .. }) if cursor == iced::Point::new(500.0, 500.0)
        ));

        let _ = app.update(Message::DragMoved(control, iced::Point::new(120.0, 140.0)));
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song { cursor, .. }) if cursor == iced::Point::new(120.0, 140.0)
        ));
        let _ = app.update(Message::DragEnteredSchedule);
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song {
                target: Some(2),
                ..
            })
        ));

        let _ = app.update(Message::SongDropTarget(Some(1)));
        let _ = app.update(Message::DragEnteredSchedule);
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song {
                target: Some(1),
                ..
            })
        ));

        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::DragExitedSchedule);
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song { target: None, .. })
        ));
        let _ = app.update(Message::DragEnded);
        assert!(app.drag.is_none());
        assert_eq!(app.schedule.entries().len(), 2);

        let _ = app.update(Message::SongDragStarted(id, iced::Point::new(500.0, 500.0)));
        let _ = app.update(Message::SongDropTarget(Some(1)));
        let _ = app.update(Message::DragEnded);
        assert!(app.drag.is_none());

        let _ = app.update(Message::SongInserted(1, id, Ok(song)));
        let titles: Vec<&str> = app
            .schedule
            .entries()
            .iter()
            .map(|entry| &*entry.deck().title)
            .collect();
        assert_eq!(titles, ["A", "A", "C"]);
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(app.schedule.entries()[1].origin(), Some(id));

        let _ = app.update(Message::SongInserted(0, id, Err("missing".into())));
        assert_eq!(app.library_error.as_deref(), Some("missing"));
    }

    #[test]
    fn dragging_a_song_over_empty_schedule_and_cancelling_with_escape() {
        let mut app = App::default();
        let (id, song) = library_song();
        app.song_results = vec![SongSummary {
            id,
            title: song.title().into(),
        }];
        app.control_width = 1280.0;
        app.control_height = 800.0;

        let _ = app.update(Message::SongDragStarted(id, iced::Point::new(400.0, 500.0)));
        let _ = app.update(Message::DragEnteredSchedule);
        assert!(matches!(
            app.drag,
            Some(super::Drag::Song {
                target: Some(0),
                ..
            })
        ));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::OutputDismissed);
        assert!(app.drag.is_none());
    }

    #[test]
    fn removing_a_row_can_be_undone() {
        let mut app = dirty_app();
        app.schedule.push(
            ScheduleItem::Song(Song::new("B", "two", None)),
            None,
            &app.settings.styles,
        );
        app.hovered_row = Some(1);
        let _ = app.update(Message::DragStarted(0));

        let _ = app.update(Message::SelectedRemoved);

        assert_eq!(app.schedule.entries().len(), 1);
        assert!(app.hovered_row.is_none());
        assert!(app.drag.is_none());
        assert!(matches!(app.toast, Some(super::Toast::Removed { .. })));

        let _ = app.update(Message::ToastAccepted);

        assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
        assert_eq!(app.schedule.selected(), Some(0));
    }

    #[test]
    fn live_item_stays_live_after_a_recompile() {
        let mut app = live_with_two_songs();
        let styles = app.settings.styles.clone();

        app.schedule.recompile(&styles);

        assert!(app.is_live(&app.schedule.entries()[0]));
        assert!(!app.is_live(&app.schedule.entries()[1]));
    }

    #[test]
    fn a_plain_click_selects_without_moving() {
        let mut app = dirty_app();
        app.schedule.push(
            ScheduleItem::Song(Song::new("B", "two", None)),
            None,
            &app.settings.styles,
        );

        let _ = app.update(Message::DragStarted(0));
        let _ = app.update(Message::DragEnded);

        assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
        assert_eq!(app.schedule.selected(), Some(0));
    }

    #[test]
    fn bottom_library_tabs_and_control_view_render_at_compact_and_wide_widths() {
        let mut app = live_with_two_songs();
        let _ = app.update(Message::SongsCounted(Ok(1234)));
        assert_eq!(&*app.captions.song_count, "1,234");

        for width in [1120.0, 1480.0] {
            app.control_width = width;
            for tab in crate::LibraryTab::ALL {
                let _ = app.update(Message::LibraryTabSelected(tab));
                assert_eq!(app.library_tab, tab);
                let _ = crate::panes::control::view(&app);
            }
        }

        let _ = app.update(Message::OutputStateChanged(OutputState::Black));
        let _ = crate::panes::control::view(&app);
    }

    #[test]
    fn splitter_drag_adjusts_and_clamps_split_ratio() {
        let mut app = live_with_two_songs();

        assert_eq!(app.split_portions(), (550, 450));

        let _ = app.update(Message::SplitResized(0.65));
        assert!((app.split_ratio() - 0.65).abs() < 0.001);

        let _ = app.update(Message::SplitResized(f32::NAN));
        assert!((app.split_ratio() - 0.65).abs() < 0.001);

        let _ = app.update(Message::SplitResized(1.5));
        assert!((app.split_ratio() - super::MAX_SPLIT).abs() < 0.001);

        let _ = app.update(Message::SplitResized(0.05));
        assert!((app.split_ratio() - super::MIN_SPLIT).abs() < 0.001);

        let _ = app.update(Message::SplitReset);
        assert!((app.split_ratio() - super::DEFAULT_SPLIT).abs() < 0.001);
        assert_eq!(app.split_portions(), (550, 450));
    }

    #[test]
    fn pane_resize_adjusts_clamps_and_resets_main_panes() {
        use crate::panes::ResizablePane;

        assert!(!Message::SplitResized(0.6).refreshes_captions());
        assert!(!Message::SplitReset.refreshes_captions());
        assert!(!Message::PaneResized(ResizablePane::Schedule, 300.0).refreshes_captions());
        assert!(!Message::PaneReset(ResizablePane::Schedule).refreshes_captions());

        let mut app = live_with_two_songs();
        app.control_width = 1480.0;
        app.control_height = 920.0;

        let _ = app.update(Message::PaneResized(ResizablePane::Schedule, 340.0));
        let _ = app.update(Message::PaneResized(ResizablePane::Live, 430.0));
        let _ = app.update(Message::PaneResized(ResizablePane::LibrarySidebar, 310.0));

        let cols = app.columns();
        assert_eq!(cols.schedule, 340.0);
        assert_eq!(cols.live, 430.0);
        assert_eq!(cols.library_sidebar, 310.0);

        for tab in crate::LibraryTab::ALL {
            let _ = app.update(Message::LibraryTabSelected(tab));
            let _ = crate::panes::control::view(&app);
        }

        let _ = app.update(Message::PaneResized(ResizablePane::LibrarySidebar, 900.0));
        assert_eq!(app.columns().library_sidebar, 440.0);

        let _ = app.update(Message::PaneReset(ResizablePane::LibrarySidebar));
        assert_eq!(app.columns().library_sidebar, 240.0);
        let _ = app.update(Message::PaneReset(ResizablePane::Schedule));
        let _ = app.update(Message::PaneReset(ResizablePane::Live));
        assert_eq!(app.columns().schedule, 270.0);
        assert_eq!(app.columns().live, 360.0);
    }

    #[test]
    fn single_click_previews_song_without_adding_to_schedule() {
        let mut app = App::default();
        let (id, song) = library_song();

        let _ = app.update(Message::SongPreviewed(id));
        let ticket = app.preview_ticket;
        assert!(app.song_click.is_some());

        let _ = app.update(Message::SongPreviewLoaded(
            ticket.saturating_sub(1),
            id,
            Ok(Song::new("Stale", "ignored", None)),
        ));
        assert!(app.schedule.preview().is_none());

        let _ = app.update(Message::SongPreviewLoaded(ticket, id, Ok(song)));
        assert!(app.schedule.is_empty());
        assert!(!app.schedule.is_dirty());
        assert_eq!(app.schedule.previewed_song(), Some(id));
        assert_eq!(
            app.schedule.preview().map(|preview| &*preview.deck().title),
            Some("A")
        );

        let _ = crate::panes::control::view(&app);
        let _ = app.update(Message::GoLive);
        assert!(app.schedule.is_empty());
        assert_eq!(app.live.as_ref().map(|live| &*live.deck().title), Some("A"));
    }

    #[test]
    fn double_click_within_window_triggers_add_and_resets_click() {
        let mut app = App::default();
        let mut library = Library::open_in_memory().unwrap();
        let first = library.insert_song(&Song::new("A", "one", None)).unwrap();
        let second = library.insert_song(&Song::new("B", "two", None)).unwrap();

        let _ = app.update(Message::SongPreviewed(first));
        let first_ticket = app.preview_ticket;

        let _ = app.update(Message::SongPreviewed(second));
        assert_eq!(app.song_click.map(|(id, _)| id), Some(second));
        assert_eq!(app.preview_ticket, first_ticket + 1);

        let _ = app.update(Message::SongPreviewed(second));
        assert!(app.song_click.is_none());
        assert_eq!(app.preview_ticket, first_ticket + 2);
    }

    #[test]
    fn schedule_context_menu_selects_row_or_targets_empty_space_and_renders() {
        let mut empty = App::default();
        let pos = iced::Point::new(50.0, 140.0);
        let _ = empty.update(Message::ScheduleContextMenu(None, pos));
        assert_eq!(empty.schedule_menu.map(|m| m.target), Some(None));
        let _ = empty.update(Message::ScheduleAddSubmenu(true));
        assert_eq!(empty.schedule_menu.map(|m| m.add_open), Some(true));
        let _ = crate::panes::control::view(&empty);

        let mut app = live_with_two_songs();
        let _ = app.update(Message::ScheduleContextMenu(Some(1), pos));
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(app.schedule_menu.map(|m| m.target), Some(Some(1)));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::ScheduleAddSubmenu(true));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::ScheduleContextMenu(None, pos));
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(app.schedule_menu.map(|m| m.target), Some(None));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::ScheduleContextMenu(Some(99), pos));
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(app.schedule_menu.map(|m| m.target), Some(None));

        let (id, song) = library_song();
        app.schedule
            .push(ScheduleItem::Song(song), Some(id), &app.settings.styles);
        let _ = app.update(Message::ScheduleContextMenu(Some(2), pos));
        assert_eq!(app.schedule_menu.map(|m| m.target), Some(Some(2)));
        assert_eq!(app.schedule.entries()[2].origin(), Some(id));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::MenuDismissed);
        assert!(app.schedule_menu.is_none());

        let _ = app.update(Message::SongCreateRequested);
        assert!(app.modal.is_some());
        let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
        assert!(app.schedule_menu.is_none());
    }

    #[test]
    fn schedule_context_menu_actions_update_schedule_and_dismiss_menu() {
        let mut app = live_with_two_songs();
        let pos = iced::Point::new(60.0, 90.0);
        let original_live_key = app.live_entry;
        assert_eq!(original_live_key, Some(app.schedule.entries()[0].key()));

        let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
        let _ = app.update(Message::ScheduleDuplicated(0));
        assert!(app.schedule_menu.is_none());
        assert_eq!(app.schedule.entries().len(), 3);
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(&*app.schedule.entries()[1].deck().title, "First");
        assert_eq!(app.live_entry, original_live_key);
        assert_ne!(Some(app.schedule.entries()[1].key()), app.live_entry);

        let _ = app.update(Message::ScheduleContextMenu(Some(2), pos));
        let _ = app.update(Message::ScheduleMoved(2, 1));
        assert!(app.schedule_menu.is_none());
        assert_eq!(&*app.schedule.entries()[1].deck().title, "Second");
        assert_eq!(app.schedule.selected(), Some(1));

        let _ = app.update(Message::ScheduleContextMenu(Some(1), pos));
        let _ = app.update(Message::GoLive);
        assert!(app.schedule_menu.is_none());
        assert_eq!(
            app.live.as_ref().map(|live| &*live.deck().title),
            Some("Second")
        );

        let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
        let _ = app.update(Message::ScheduleRemoved(0));
        assert!(app.schedule_menu.is_none());
        assert_eq!(app.schedule.entries().len(), 2);

        let _ = app.update(Message::ScheduleContextMenu(None, pos));
        let _ = app.update(Message::ScheduleScriptureRequested);
        assert!(app.schedule_menu.is_none());
        assert_eq!(app.library_tab, crate::LibraryTab::Scripture);

        let _ = app.update(Message::ScheduleContextMenu(None, pos));
        let _ = app.update(Message::SearchFocused);
        assert!(app.schedule_menu.is_none());
        assert_eq!(app.library_tab, crate::LibraryTab::Songs);

        let _ = app.update(Message::ScheduleContextMenu(None, pos));
        let _ = app.update(Message::ScheduleSaveRequested);
        assert!(app.schedule_menu.is_none());

        let _ = app.update(Message::ScheduleContextMenu(None, pos));
        let _ = app.update(Message::MenuToggled(crate::Menu::Schedule));
        assert!(app.schedule_menu.is_none());
        assert_eq!(app.menu, Some(crate::Menu::Schedule));
    }

    #[test]
    fn zoom_shortcuts_handle_layouts_and_ignore_alt() {
        use iced::event::Status;
        use iced::keyboard::{Event, Key, Location, Modifiers, key::Physical};

        use crate::Zoom;

        let window = window::Id::unique();
        let press = |key: &str, modified: &str, modifiers: Modifiers| {
            iced::Event::Keyboard(Event::KeyPressed {
                key: Key::Character(key.into()),
                modified_key: Key::Character(modified.into()),
                physical_key: Physical::Code(iced::keyboard::key::Code::Equal),
                location: Location::Standard,
                modifiers,
                text: None,
                repeat: false,
            })
        };

        assert!(matches!(
            super::operator_shortcut(
                press("=", "+", Modifiers::COMMAND | Modifiers::SHIFT),
                Status::Captured,
                window
            ),
            Some(Message::UiZoom(Zoom::In))
        ));
        assert!(matches!(
            super::operator_shortcut(press("=", "=", Modifiers::COMMAND), Status::Ignored, window),
            Some(Message::UiZoom(Zoom::In))
        ));
        assert!(matches!(
            super::operator_shortcut(
                press("-", "-", Modifiers::COMMAND),
                Status::Captured,
                window
            ),
            Some(Message::UiZoom(Zoom::Out))
        ));
        assert!(matches!(
            super::operator_shortcut(press("0", "0", Modifiers::COMMAND), Status::Ignored, window),
            Some(Message::UiZoom(Zoom::Reset))
        ));
        assert!(
            super::operator_shortcut(
                press("=", "+", Modifiers::COMMAND | Modifiers::ALT),
                Status::Ignored,
                window
            )
            .is_none()
        );
        assert!(matches!(
            super::modal_shortcut(
                press("=", "+", Modifiers::COMMAND | Modifiers::SHIFT),
                Status::Captured
            ),
            Some(Message::UiZoom(Zoom::In))
        ));
        assert!(matches!(
            super::modal_shortcut(press("s", "s", Modifiers::COMMAND), Status::Captured),
            Some(Message::SaveShortcut)
        ));
    }

    #[test]
    fn ui_zoom_scales_only_control_window_and_debounces_save() {
        use crate::Zoom;

        let mut app = App::default();
        let control = window::Id::unique();
        let output = window::Id::unique();
        let splash = window::Id::unique();
        app.control = Some(control);
        app.control_width = 1480.0;
        app.control_height = 920.0;
        app.output = Some(output);
        app.splash = Some(splash);

        assert_eq!(app.scale_factor(control), 1.0);
        assert_eq!(app.scale_factor(output), 1.0);
        assert_eq!(app.scale_factor(splash), 1.0);

        let _ = app.update(Message::UiZoom(Zoom::In));
        assert_eq!(app.settings.general.ui_scale, 110);
        assert!((app.scale_factor(control) - 1.1).abs() < 0.001);
        assert!((app.control_width - 1480.0 / 1.1).abs() < 0.05);
        assert!((app.control_height - 920.0 / 1.1).abs() < 0.05);
        assert_eq!(app.scale_factor(output), 1.0);
        assert_eq!(app.scale_factor(splash), 1.0);
        assert_eq!(app.zoom_save_pending, Some(110));
        let stale_serial = app.zoom_save_serial;
        assert!(app.captions.status.contains("110"));

        let _ = app.update(Message::UiZoom(Zoom::In));
        assert_eq!(app.settings.general.ui_scale, 120);
        assert!((app.control_width - 1480.0 / 1.2).abs() < 0.05);
        assert!((app.control_height - 920.0 / 1.2).abs() < 0.05);
        assert_eq!(app.zoom_save_pending, Some(120));
        assert_ne!(app.zoom_save_serial, stale_serial);

        let _ = app.update(Message::ZoomSaveDue(stale_serial));
        assert_eq!(app.zoom_save_pending, Some(120));

        let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
        assert_eq!(app.zoom_save_pending, None);

        let _ = app.update(Message::UiZoom(Zoom::Reset));
        assert_eq!(app.settings.general.ui_scale, 100);
        assert_eq!(app.scale_factor(control), 1.0);
        assert_eq!(app.zoom_save_pending, Some(100));

        let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
        assert_eq!(app.zoom_save_pending, None);
        let serial_before_noop = app.zoom_save_serial;
        let _ = app.update(Message::UiZoom(Zoom::Reset));
        assert_eq!(app.zoom_save_pending, None);
        assert_eq!(app.zoom_save_serial, serial_before_noop);
    }

    #[test]
    fn quitting_flushes_pending_ui_zoom_to_store() {
        use crate::{Store, Zoom};
        use std::fs;

        let dir = std::env::temp_dir().join(format!("sdw-quit-zoom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("library.db");

        let mut app = App {
            store: Store::spawn(db.clone()),
            ..App::default()
        };
        let control = window::Id::unique();
        app.control = Some(control);

        let _ = app.update(Message::UiZoom(Zoom::In));
        assert_eq!(app.zoom_save_pending, Some(110));

        let _ = app.update(Message::WindowCloseRequested(control));
        assert_eq!(app.zoom_save_pending, None);

        let library = Library::open(&db).unwrap();
        assert_eq!(library.settings().unwrap().general.ui_scale, 110);
        drop(library);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_saved_preserves_newer_pending_zoom_and_syncs_theme_dialog() {
        use crate::{ThemeDialog, Zoom, theme_dialog};

        let mut app = App::default();
        app.open_modal(Modal::Theme(Box::new(ThemeDialog::settings(
            &app.settings,
            None,
            &app.displays,
        ))));
        let inflight = Box::new(app.settings.clone());

        let _ = app.update(Message::UiZoom(Zoom::In));
        assert_eq!(app.settings.general.ui_scale, 110);
        assert_eq!(app.zoom_save_pending, Some(110));

        let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
        assert_eq!(app.zoom_save_pending, None);

        let _ = app.update(Message::SettingsSaved(
            app.modal_ticket,
            false,
            Ok(inflight),
        ));
        assert_eq!(app.settings.general.ui_scale, 110);
        let Some(Modal::Theme(dialog)) = &mut app.modal else {
            panic!("expected settings dialog");
        };
        assert_eq!(
            dialog.update(theme_dialog::Message::CategorySelected(
                theme_dialog::Category::General,
            )),
            theme_dialog::Action::None
        );
        let theme_dialog::Action::SaveSettings(saved, false) =
            dialog.update(theme_dialog::Message::Apply)
        else {
            panic!("expected SaveSettings");
        };
        assert_eq!(saved.general.ui_scale, 110);
    }

    #[test]
    fn splash_steps_advance_from_one_to_three_even_when_preloads_finish_early() {
        use super::Phase;

        let mut app = App::default();
        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
        let _ = app.update(Message::LibraryOpened(Ok(Box::default())));
        let _ = app.update(Message::RecoveryLoaded(Ok(None)));
        let _ = app.update(Message::FontsLoaded);
        let _ = app.update(Message::SplashOpened);

        assert_eq!(app.phase, Phase::Splash);
        assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.phase, Phase::Splash);
        assert_eq!(app.splash_status(), (t().app.opening_library, 1));

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.phase, Phase::Splash);
        assert_eq!(app.splash_status(), (t().app.preparing_window, 2));

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.phase, Phase::Operator);
        assert!(app.control.is_some());
    }

    #[test]
    fn splash_waits_for_displays_library_snapshot_recovery_and_fonts_before_leaving() {
        use super::{Phase, startup_library};

        let mut library = Library::open_in_memory().unwrap();
        for index in 0..=super::SONG_LIMIT {
            library
                .insert_song(&Song::new(&format!("Song {index:03}"), "one", None))
                .unwrap();
        }
        let report = library
            .import_zefania(
                b"<XMLBIBLE><BIBLEBOOK bnumber=\"43\"><CHAPTER cnumber=\"3\">\
                <VERS vnumber=\"16\">one</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>"
                    .as_slice(),
                "TB",
            )
            .unwrap();
        let snapshot = startup_library(&mut library).unwrap();

        let mut app = App::default();
        let _ = app.update(Message::SplashOpened);
        assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
        assert_eq!(app.splash_status(), (t().app.opening_library, 1));

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.splash_status(), (t().app.opening_library, 1));

        let _ = app.update(Message::LibraryOpened(Ok(snapshot)));
        assert_eq!(app.splash_status(), (t().app.preparing_window, 2));
        assert!(app.songs_truncated);
        assert_eq!(app.song_results.len(), super::SONG_LIMIT);
        assert_eq!(app.song_count, Some(super::SONG_LIMIT + 1));
        assert_eq!(app.bible.bibles(), &[report.bible]);
        assert!(app.bible.index_target().is_none());

        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.phase, Phase::Splash);

        let _ = app.update(Message::RecoveryLoaded(Ok(None)));
        assert_eq!(app.phase, Phase::Splash);

        let _ = app.update(Message::FontsLoaded);
        assert_eq!(app.phase, Phase::Operator);
        assert!(app.control.is_some());
    }

    #[test]
    fn unavailable_library_does_not_block_splash_progression() {
        use super::Phase;

        let mut app = App::default();
        let _ = app.update(Message::SplashOpened);
        let _ = app.update(Message::DisplaysLoaded(Err("no displays".into())));
        let _ = app.update(Message::LibraryOpened(Err("corrupt".into())));
        let _ = app.update(Message::RecoveryLoaded(Ok(None)));
        let _ = app.update(Message::FontsLoaded);

        assert_eq!(app.splash_status(), (t().app.checking_screens, 0));
        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.splash_status(), (t().app.opening_library, 1));
        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.splash_status(), (t().app.preparing_window, 2));
        let _ = app.update(Message::SplashElapsed);
        assert_eq!(app.phase, Phase::Operator);
    }

    #[test]
    fn crash_notice_opens_report_dialog_and_clears_after_submission() {
        let mut app = App::default();
        let crash = super::CrashRecord {
            app_version: "0.1.0-beta.2".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            thread: "main".into(),
            location: Some("crates/app/src/main.rs:99:1".into()),
            panic_message: "panic in operator".into(),
            occurred_at: 1_700_000_000,
        };

        let _ = app.update(Message::CrashLoaded(Ok(Some(crash))));
        assert!(app.notices.contains(&Notice::Crash));
        assert!(app.pending_crash.is_some());

        let _ = app.update(Message::CrashReportRequested);
        assert!(matches!(&app.modal, Some(Modal::Report(report)) if report.is_crash()));
        let ticket = app.modal_ticket;

        let _ = app.update(Message::ReportSubmitted(ticket, true, Ok(())));
        assert!(app.modal.is_none());
        assert!(app.pending_crash.is_none());
        assert!(!app.notices.contains(&Notice::Crash));
        assert!(app.toast.is_some());
    }

    #[test]
    fn media_preview_and_double_click_pick_update_preview_and_schedule() {
        let mut app = App::default();
        let sha = sdw_core::MediaHash::parse(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        )
        .unwrap();
        let ext = sdw_core::MediaExt::parse("mp4").unwrap();
        let summary = sdw_library::MediaSummary {
            id: sdw_library::MediaId(7),
            sha256: sha.clone(),
            kind: sdw_core::MediaKind::Video,
            title: std::sync::Arc::from("Motion Wave"),
            ext,
            width: Some(1920),
            height: Some(1080),
            duration_ms: Some(15_000),
            byte_size: 4096,
        };
        app.media_results.push(summary);

        let _ = app.update(Message::MediaPreviewed(sdw_library::MediaId(7)));
        assert_eq!(
            app.schedule.preview().map(|preview| preview.deck().kind),
            Some(sdw_core::slide::ContentKind::Media)
        );
        assert!(app.schedule.entries().is_empty());
        assert!(app.preview_media_missing);

        let _ = app.update(Message::MediaPreviewed(sdw_library::MediaId(7)));
        assert_eq!(app.schedule.entries().len(), 1);
        assert_eq!(
            app.schedule.entries()[0].deck().title.as_ref(),
            "Motion Wave"
        );
    }

    fn media_summary(id: i64, kind: MediaKind, digit: char) -> sdw_library::MediaSummary {
        sdw_library::MediaSummary {
            id: sdw_library::MediaId(id),
            sha256: sdw_core::MediaHash::parse(&digit.to_string().repeat(64)).unwrap(),
            kind,
            title: std::sync::Arc::from(format!("Media {id}")),
            ext: sdw_core::MediaExt::parse("png").unwrap(),
            width: None,
            height: None,
            duration_ms: None,
            byte_size: 1,
        }
    }

    fn background_of(summary: &sdw_library::MediaSummary) -> BackgroundMedia {
        BackgroundMedia::for_media(crate::media_engine::media_ref(summary)).unwrap()
    }

    #[test]
    fn go_live_snapshots_the_item_background_before_the_theme_background() {
        let mut app = App::default();
        let global = background_of(&media_summary(1, MediaKind::Video, 'a'));
        let own = background_of(&media_summary(2, MediaKind::Image, 'b'));
        app.settings.styles.song.theme.background_media = Some(global.clone());
        app.schedule.load(
            PathBuf::from("bg.sdw"),
            vec![
                ScheduledItem::with_background(
                    ScheduleItem::Song(Song::new("Own", "one", None)),
                    Some(own.clone()),
                ),
                ScheduledItem::new(ScheduleItem::Song(Song::new("Global", "one", None))),
            ],
            &app.settings.styles,
        );

        app.schedule.select(0);
        let _ = app.update(Message::GoLive);
        assert_eq!(app.live_theme.background_media.as_ref(), Some(&own));
        assert_eq!(
            app.settings.styles.song.theme.background_media.as_ref(),
            Some(&global)
        );

        app.schedule.select(1);
        let _ = app.update(Message::GoLive);
        assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));
    }

    fn media_drag_app() -> App {
        let mut app = dirty_app();
        app.schedule.push(
            ScheduleItem::Song(Song::new("B", "two", None)),
            None,
            &app.settings.styles,
        );
        app.media_results = vec![
            media_summary(1, MediaKind::Image, 'a'),
            media_summary(2, MediaKind::Video, 'b'),
            media_summary(3, MediaKind::Audio, 'c'),
        ];
        app.control = Some(window::Id::unique());
        app.control_width = 1280.0;
        app.control_height = 800.0;
        app
    }

    fn drag_media_onto(app: &mut App, id: i64, drop: Option<MediaDrop>) {
        let _ = app.update(Message::MediaDragStarted(
            sdw_library::MediaId(id),
            iced::Point::new(500.0, 500.0),
        ));
        let _ = app.update(Message::DragEnteredSchedule);
        let _ = app.update(Message::MediaDropTarget(drop));
        let _ = crate::panes::control::view(app);
        let _ = app.update(Message::DragEnded);
        assert!(app.drag.is_none());
    }

    #[test]
    fn dropping_media_onto_an_item_sets_only_that_item_background() {
        let mut app = media_drag_app();
        let image = background_of(&app.media_results[0]);
        app.schedule.select(0);

        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

        assert_eq!(app.schedule.entries().len(), 2);
        assert_eq!(app.schedule.entries()[0].background(), None);
        assert_eq!(app.schedule.entries()[1].background(), Some(&image));
        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(
            app.schedule.preview().unwrap().deck().background.as_ref(),
            Some(&image)
        );
        assert!(app.schedule.is_dirty());
        assert!(app.settings.styles.song.theme.background_media.is_none());
        assert!(matches!(app.toast, Some(super::Toast::Done(_))));
    }

    #[test]
    fn dropping_media_between_items_inserts_a_media_item() {
        let mut app = media_drag_app();

        let _ = app.update(Message::MediaDragStarted(
            sdw_library::MediaId(2),
            iced::Point::new(500.0, 500.0),
        ));
        let _ = app.update(Message::DragEnteredSchedule);
        assert!(matches!(
            app.drag,
            Some(super::Drag::Media {
                target: Some(MediaDrop::Insert(2)),
                ..
            })
        ));
        let _ = app.update(Message::MediaDropTarget(Some(MediaDrop::Insert(1))));
        let _ = app.update(Message::DragEnded);

        let kinds: Vec<_> = app
            .schedule
            .entries()
            .iter()
            .map(|entry| entry.deck().kind)
            .collect();
        assert_eq!(
            kinds,
            [
                sdw_core::slide::ContentKind::Song,
                sdw_core::slide::ContentKind::Media,
                sdw_core::slide::ContentKind::Song,
            ]
        );
        assert!(
            app.schedule
                .entries()
                .iter()
                .all(|entry| entry.background().is_none())
        );
    }

    #[test]
    fn media_drops_outside_the_schedule_or_onto_media_items_change_nothing() {
        let mut app = media_drag_app();

        let _ = app.update(Message::MediaDragStarted(
            sdw_library::MediaId(1),
            iced::Point::new(500.0, 500.0),
        ));
        let _ = app.update(Message::DragEnteredSchedule);
        let _ = app.update(Message::DragExitedSchedule);
        let _ = app.update(Message::DragEnded);
        assert_eq!(app.schedule.entries().len(), 2);
        assert!(
            !app.schedule
                .entries()
                .iter()
                .any(|entry| entry.background().is_some())
        );

        drag_media_onto(&mut app, 3, Some(MediaDrop::Background(0)));
        assert_eq!(app.schedule.entries()[0].background(), None);

        drag_media_onto(&mut app, 2, Some(MediaDrop::Insert(0)));
        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
        assert_eq!(app.schedule.entries()[0].background(), None);
        assert_eq!(app.schedule.entries().len(), 3);
    }

    #[test]
    fn clearing_an_item_background_falls_back_to_the_global_background() {
        let mut app = media_drag_app();
        let global = background_of(&app.media_results[1]);
        app.settings.styles.song.theme.background_media = Some(global.clone());
        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

        let _ = app.update(Message::ScheduleContextMenu(
            Some(1),
            iced::Point::new(40.0, 40.0),
        ));
        let _ = crate::panes::control::view(&app);
        let _ = app.update(Message::ScheduleBackgroundCleared(1));

        assert!(app.schedule_menu.is_none());
        assert_eq!(app.schedule.entries()[1].background(), None);
        let preview = app.schedule.preview().unwrap().deck();
        assert_eq!(
            preview.background_or(&app.settings.styles.song.theme),
            Some(&global)
        );

        let _ = app.update(Message::ScheduleBackgroundCleared(0));
        let _ = app.update(Message::ScheduleBackgroundCleared(99));
        assert!(
            app.schedule
                .entries()
                .iter()
                .all(|entry| entry.background().is_none())
        );
    }

    #[test]
    fn dropping_the_same_background_again_still_selects_the_item() {
        let mut app = media_drag_app();
        let image = background_of(&app.media_results[0]);
        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));
        app.schedule.select(0);
        app.toast = None;
        let revision = app.schedule.revision();

        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

        assert_eq!(app.schedule.selected(), Some(1));
        assert_eq!(app.schedule.entries()[1].background(), Some(&image));
        assert_eq!(app.schedule.revision(), revision);
        assert!(matches!(app.toast, Some(super::Toast::Done(_))));

        app.schedule.select(0);
        app.toast = None;
        drag_media_onto(&mut app, 3, Some(MediaDrop::Background(1)));

        assert_eq!(app.schedule.selected(), Some(0));
        assert_eq!(app.schedule.entries()[1].background(), Some(&image));
        assert!(app.toast.is_none());
    }

    #[test]
    fn deleting_media_from_the_library_clears_item_backgrounds_that_use_it() {
        let mut app = media_drag_app();
        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
        drag_media_onto(&mut app, 2, Some(MediaDrop::Background(1)));
        let video = background_of(&app.media_results[1]);
        let deleted = app.media_results[0].clone();

        let _ = app.update(Message::MediaDeleted(Ok(Some(deleted))));

        assert_eq!(app.schedule.entries()[0].background(), None);
        assert_eq!(app.schedule.entries()[0].deck().background, None);
        assert_eq!(app.schedule.entries()[1].background(), Some(&video));
    }

    #[test]
    fn a_new_item_background_reaches_the_projector_only_on_the_next_go_live() {
        let mut app = media_drag_app();
        let global = background_of(&app.media_results[1]);
        app.settings.styles.song.theme.background_media = Some(global.clone());
        app.schedule.select(0);
        let _ = app.update(Message::GoLive);
        assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));

        drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
        assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));
        assert_eq!(app.live.as_ref().unwrap().deck().background, None);

        let _ = app.update(Message::GoLive);
        let image = background_of(&app.media_results[0]);
        assert_eq!(app.live_theme.background_media.as_ref(), Some(&image));
    }

    #[test]
    fn prepare_media_import_hashes_stores_cas_and_writes_webp_thumbnail() {
        let dir = std::env::temp_dir().join(format!("sdw-app-media-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let src = dir.join("AppIcon.png");
        let media_dir = dir.join("cas");
        let thumb_dir = dir.join("thumbs");
        std::fs::write(
            &src,
            include_bytes!("../../../assets/logo/png/app-icon-32.png"),
        )
        .unwrap();

        let prepared = crate::media_engine::prepare_media_import(
            &src,
            &media_dir,
            &thumb_dir,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(prepared.kind, sdw_core::MediaKind::Image);
        assert_eq!(prepared.title.as_ref(), "AppIcon");
        assert_eq!(prepared.ext.as_str(), "png");
        assert_eq!((prepared.width, prepared.height), (Some(32), Some(32)));
        assert!(prepared.byte_size > 0);
        assert!(sdw_library::cas_file_path(&media_dir, &prepared.sha256, &prepared.ext).is_file());
        assert!(sdw_library::thumb_file_path(&thumb_dir, &prepared.sha256).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_view_menu_and_modes_render_cleanly_and_bible_empty_cta_opens_manager() {
        let mut app = App {
            control_width: 1280.0,
            ..App::default()
        };
        assert_eq!(app.media_view, MediaView::List);

        let all_modes = [
            MediaView::LargeIcons,
            MediaView::MediumIcons,
            MediaView::SmallIcons,
            MediaView::List,
            MediaView::Details,
        ];

        let _ = app.update(Message::LibraryTabSelected(LibraryTab::Media));

        for mode in all_modes {
            assert!(!Message::MediaViewChanged(mode).refreshes_captions());
            let _ = app.update(Message::MenuToggled(Menu::MediaView));
            assert_eq!(app.menu, Some(Menu::MediaView));
            let _ = crate::panes::control::view(&app);

            let _ = app.update(Message::MediaViewChanged(mode));
            assert_eq!(app.media_view, mode);
            assert!(app.menu.is_none());
            let _ = crate::panes::control::view(&app);
        }

        app.media_results = vec![
            media_summary(1, MediaKind::Image, 'a'),
            media_summary(2, MediaKind::Video, 'b'),
            media_summary(3, MediaKind::Audio, 'c'),
        ];
        for mode in all_modes {
            let _ = app.update(Message::MediaViewChanged(mode));
            let _ = crate::panes::control::view(&app);
        }

        let _ = app.update(Message::MenuToggled(Menu::MediaView));
        assert_eq!(app.menu, Some(Menu::MediaView));
        let _ = app.update(Message::LibraryTabSelected(LibraryTab::Songs));
        assert!(app.menu.is_none());

        assert!(app.modal.is_none());
        let _ = app.update(Message::Bible(crate::bible_tab::Message::ManageRequested));
        assert!(matches!(app.modal, Some(Modal::Bibles(_))));
    }
}

#[cfg(test)]
mod allocation_probe {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static TRACK: Cell<bool> = const { Cell::new(false) };
        static COPIES: Cell<usize> = const { Cell::new(0) };
    }

    struct Probe;

    unsafe impl GlobalAlloc for Probe {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if layout.size() == 61 && TRACK.try_with(Cell::get).unwrap_or(false) {
                let _ = COPIES.try_with(|count| count.set(count.get() + 1));
            }
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Probe = Probe;

    pub(super) fn measure(f: impl FnOnce()) -> usize {
        COPIES.set(0);
        TRACK.set(true);
        f();
        TRACK.set(false);
        COPIES.get()
    }
}
