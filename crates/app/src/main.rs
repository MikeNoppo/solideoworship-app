#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod app_alerts;
mod app_foldback;
mod app_live;
mod app_media;
mod app_modals;
mod app_presentations;
mod app_schedule;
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
mod foldback_dialog;
mod i18n;
mod icon;
mod illustration;
mod logo;
mod media_engine;
mod message;
mod panes;
mod paths;
mod popover;
mod presentation_editor;
mod recovery;
mod render;
mod report;
mod schedule;
mod shortcuts;
mod splitter;
mod style;
mod theme_dialog;
mod ui;
mod windows;
mod work;

#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use iced::widget::operation;
use iced::{Element, Subscription, Task, Theme, event, window};
use sdw_app::update::Restart;
use sdw_core::theme::SlideTheme;
use sdw_core::{MediaKind, OutputState, Presentation, ScheduleItem, Settings, Song};
use sdw_library::{MediaId, MediaSummary, SongId, SongSummary};

use crate::alerts::{AlertDialog, AlertRuntime};
use crate::app_foldback::Foldback;
use crate::app_live::load_displays;
use crate::app_schedule::open_schedule;
use crate::app_update::{ExitHandoff, Updater};
use crate::bible_manager::BibleManager;
use crate::bible_tab::BibleTab;
use crate::bug_report::BugReport;
use crate::captions::Captions;
use crate::display::Display;
use crate::editor::Editor;
#[cfg(test)]
use crate::files::SaveFailure;
use crate::foldback_dialog::FoldbackDialog;
use crate::i18n::{fill, t};
use crate::media_engine::{MediaEngine, MediaEvent, MediaSlot, ViewportSlot};
#[cfg(test)]
use crate::message::Zoom;
use crate::message::{
    LibraryTab, MediaDrop, MediaView, Menu, Message, Notice, Pending, StartupLibrary, UnsavedChoice,
};
use crate::recovery::Recovery;
use crate::render::transition::Playback;
use crate::report::CrashRecord;
use crate::schedule::{Entry, Schedule};
#[cfg(test)]
use crate::shortcuts::shortcut;
use crate::shortcuts::{modal_shortcut, operator_shortcut};
use crate::theme_dialog::ThemeDialog;
use crate::work::Store;

// The splash stays up at least this long even if loading finishes sooner, so it
// does not flash and vanish. Measured from when its window actually opens, not from
// process start: wgpu initialisation alone takes hundreds of milliseconds before
// anything is visible.
const SPLASH_MINIMUM: Duration = Duration::from_millis(1200);
const SPLASH_STEP: Duration = Duration::from_millis(SPLASH_MINIMUM.as_millis() as u64 / 3);

const SONG_LIMIT: usize = 100;

const TOAST_TIME: Duration = Duration::from_secs(6);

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
    PresentationEditor(Box<presentation_editor::PresentationEditor>),
    Theme(Box<ThemeDialog>),
    Unsaved(Pending),
    Bibles(Box<BibleManager>),
    Report(Box<BugReport>),
    Alerts(Box<AlertDialog>),
    Foldback(Box<FoldbackDialog>),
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
    alerts: AlertRuntime,
    foldback: Foldback,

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

    presentation_results: Vec<sdw_library::PresentationSummary>,
    presentation_filter: Option<sdw_core::PresentationSource>,
    presentation_search: String,
    presentation_click: Option<(sdw_library::PresentationId, Instant)>,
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
        if self.foldback.window == Some(window) {
            return t().foldback.window_title.to_owned();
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
        self.fit_foldback();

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
                self.alerts.advance(now, &self.settings.alerts);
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
            Message::LibraryOpened(result) => self.handle_library_opened(result),
            Message::RecoveryLoaded(result) => self.handle_recovery_loaded(result),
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
                self.foldback.selected = None;
                self.screens_error = Some(sentence(t().notice.screens_body, &error));
                self.notify(Notice::Screens);

                Task::batch([self.leave_splash(), self.startup_output()])
            }
            Message::DisplaySelected(id) => self.handle_display_selected(id),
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
            Message::EscapePressed(window) => {
                if self.foldback.window == Some(window) {
                    self.dismiss_foldback()
                } else {
                    self.handle(Message::OutputDismissed)
                }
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
                } else if self.foldback.window == Some(id) {
                    return self.dismiss_foldback();
                }
                window::close(id)
            }
            Message::WindowClosed(id) => self.window_closed(id),
            Message::WindowResized(id, size) => {
                if self.control == Some(id) {
                    self.control_width = size.width;
                    self.control_height = size.height;
                } else if self.foldback.window == Some(id) {
                    self.resize_foldback(size);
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
                self.handle_schedule_context_menu(target, position);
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
            Message::DragEnded => self.handle_drag_ended(),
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
                if let Some(index) = self.live.as_ref().and_then(|live| step.target_index(live)) {
                    self.navigate_live(index);
                }
                Task::none()
            }
            Message::SectionShortcutRequested(window, shortcut) => {
                self.handle_section_shortcut_requested(window, shortcut)
            }
            Message::SectionShortcutChecked(shortcut, ticket, generation, focused) => {
                self.handle_section_shortcut_checked(shortcut, ticket, generation, focused);
                Task::none()
            }
            Message::GoLive => {
                self.go_live();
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
                    LibraryTab::Presentations => self.load_presentations(),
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
            Message::Editor(message) => self.handle_editor_message(message),
            Message::SongSaved(ticket, close, result) => {
                self.handle_song_saved(ticket, close, result)
            }
            Message::SongDeleted(ticket, id, title, result) => {
                self.handle_song_deleted(ticket, id, title, result)
            }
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
            Message::ModalDismissed => self.handle_modal_dismissed(),
            Message::ModalUndo => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Undo)),
                Some(Modal::PresentationEditor(_)) => self.update(Message::PresentationEditor(
                    presentation_editor::Message::Undo,
                )),
                _ => Task::none(),
            },
            Message::ModalRedo => match &self.modal {
                Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Redo)),
                Some(Modal::PresentationEditor(_)) => self.update(Message::PresentationEditor(
                    presentation_editor::Message::Redo,
                )),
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
            Message::Theme(message) => self.handle_theme_message(message),
            Message::SettingsSaved(ticket, close_after_save, result) => {
                self.handle_settings_saved(ticket, close_after_save, result)
            }
            Message::SettingsDisplaysLoaded(ticket, result) => {
                self.handle_settings_displays_loaded(ticket, result)
            }
            Message::MonitorSaved(result) | Message::UiScaleSaved(result) => {
                if let Err(error) = result {
                    self.library_error = Some(error);
                }
                Task::none()
            }
            Message::UiZoom(zoom) => self.handle_ui_zoom(zoom),
            Message::ZoomSaveDue(serial) => {
                if serial == self.zoom_save_serial
                    && let Some(scale) = self.zoom_save_pending.take()
                {
                    return self.save_ui_scale(scale);
                }
                Task::none()
            }
            Message::SaveShortcut => self.handle_save_shortcut(),
            Message::ScheduleNewRequested => {
                self.dismiss_menus();
                self.guard(Pending::New)
            }
            Message::ScheduleOpenRequested => {
                self.dismiss_menus();
                self.guard(Pending::Open)
            }
            Message::Unsaved(choice) => self.handle_unsaved_choice(choice),
            Message::ScheduleFilePicked(path) => match path {
                Some(path) => open_schedule(path).map(Message::ScheduleOpened),
                None => Task::none(),
            },
            Message::ScheduleOpened(result) => {
                self.handle_schedule_opened(result);
                Task::none()
            }
            Message::ScheduleSaveRequested => self.request_schedule_save(false, None),
            Message::ScheduleSaveAsRequested => self.request_schedule_save(true, None),
            Message::ScheduleSavePathChosen(id, target) => {
                self.handle_schedule_save_path(id, target)
            }
            Message::ScheduleSaved(id, revision, result) => {
                self.handle_schedule_saved(id, revision, result)
            }
            Message::Bible(message) => {
                if matches!(
                    message,
                    bible_tab::Message::BibleSelected(_) | bible_tab::Message::ParallelToggled(_)
                ) {
                    self.dismiss_menus();
                }

                let focus = if message.returns_to_input() {
                    operation::focus(bible_tab::INPUT)
                } else {
                    Task::none()
                };
                let action = self.bible.update(message);
                Task::batch([self.bible_action(action), self.load_bible_index(), focus])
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
            Message::PassageFound(lookup, result) => {
                let action =
                    self.bible
                        .found_with_style(&lookup, result, &self.settings.styles.scripture);
                self.bible_action(action)
            }
            Message::VersesFound(bible, query, result) => {
                let action = self.bible.verses_found(bible, &query, result);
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
            Message::BibleManager(message) => self.handle_bible_manager_message(message),
            Message::BibleImported(ticket, result) => self.handle_bible_imported(ticket, result),
            Message::BibleDeleted(ticket, result) => self.handle_bible_deleted(ticket, result),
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
            Message::BugReport(message) => self.handle_bug_report_message(message),
            Message::ReportSubmitted(ticket, is_crash, result) => {
                self.handle_report_submitted(ticket, is_crash, result);
                Task::none()
            }

            Message::AlertsRequested => self.handle_alerts_requested(),
            Message::AlertDialog(message) => self.handle_alert_dialog(message),
            Message::AlertStopped => {
                self.alerts
                    .stop_active(&self.settings.alerts, Instant::now());
                Task::none()
            }
            Message::AlertTimer => {
                self.alerts.advance(Instant::now(), &self.settings.alerts);
                Task::none()
            }
            Message::AlertPresetsSaved(result) => {
                self.handle_alert_presets_saved(result);
                Task::none()
            }

            Message::FoldbackRequested => {
                self.handle_foldback_requested();
                Task::none()
            }
            Message::FoldbackDialog(message) => self.handle_foldback_dialog(message),
            Message::FoldbackOpened(id) => self.foldback_opened(id),
            Message::FoldbackTick => {
                self.tick_foldback();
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
            Message::MediaImportPicked(path) => self.handle_media_import_picked(path),
            Message::MediaImported(result) => self.handle_media_imported(result),
            Message::MediaPreviewed(id) => self.handle_media_previewed(id),
            Message::MediaPicked(id) => {
                self.handle_media_picked(id);
                Task::none()
            }
            Message::MediaDeleteRequested(id) => self.handle_media_delete_requested(id),
            Message::MediaDeleted(result) => self.handle_media_deleted(result),
            Message::MediaSetBackground(kind, id) => self.handle_media_set_background(kind, id),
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
                self.toggle_media_play(slot);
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
                self.toggle_media_mute(slot);
                Task::none()
            }
            Message::MediaLoopToggle(slot) => {
                self.toggle_media_loop(slot);
                Task::none()
            }
            Message::PresentationsLoaded(result) => {
                match result {
                    Ok(items) => self.presentation_results = items,
                    Err(error) => self.library_error = Some(error),
                }
                Task::none()
            }
            Message::PresentationFilterSelected(source) => {
                self.presentation_filter = source;
                self.load_presentations()
            }
            Message::PresentationSearchChanged(query) => {
                self.presentation_search = query;
                self.load_presentations()
            }
            Message::PresentationNewRequested => self.handle_presentation_new_requested(),
            Message::PresentationEditRequested(id) => self.handle_presentation_edit_requested(id),
            Message::PresentationLoadedForEdit(id, result) => {
                self.handle_presentation_loaded_for_edit(id, result)
            }
            Message::PresentationEditor(message) => {
                self.handle_presentation_editor_message(message)
            }
            Message::PresentationSaved(ticket, close, result) => {
                self.handle_presentation_saved(ticket, close, result)
            }
            Message::PresentationImportRequested => match self.control {
                Some(control) => {
                    files::pick_presentation(control).map(Message::PresentationImportPicked)
                }
                None => Task::none(),
            },
            Message::PresentationImportPicked(path) => self.handle_presentation_import_picked(path),
            Message::PresentationImported(result) => self.handle_presentation_imported(result),
            Message::PresentationPreviewed(id) => self.handle_presentation_previewed(id),
            Message::PresentationPicked(id) => self.handle_presentation_picked(id),
            Message::PresentationDocLoadedForPreview(ticket, result) => {
                self.handle_presentation_doc_preview(ticket, result);
                Task::none()
            }
            Message::PresentationDocLoadedForSchedule(result) => {
                self.handle_presentation_doc_schedule(result);
                Task::none()
            }
            Message::PresentationDeleteRequested(id) => {
                self.handle_presentation_delete_requested(id)
            }
            Message::PresentationDeleted(ticket, result) => {
                self.handle_presentation_deleted(ticket, result)
            }
        }
    }

    fn handle_library_opened(
        &mut self,
        result: work::Outcome<Box<StartupLibrary>>,
    ) -> Task<Message> {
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
                self.resolve_foldback_monitor();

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

    fn handle_recovery_loaded(
        &mut self,
        result: work::Outcome<Option<Vec<sdw_core::ScheduledItem>>>,
    ) -> Task<Message> {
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

    fn view(&self, window: window::Id) -> Element<'_, Message> {
        if self.output == Some(window) {
            return render::output::view(
                self.live_frame(),
                self.live_backdrop(ViewportSlot::OutputWindow),
                self.active_alert_view(),
                self.scene_theme().layout,
            );
        }

        if self.foldback.window == Some(window) {
            return render::foldback::view(self.foldback_view());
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
        } else if self.alerts.needs_hold_timer(&self.settings.alerts) {
            subscriptions
                .push(iced::time::every(Duration::from_millis(200)).map(|_| Message::AlertTimer));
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

        subscriptions.push(
            self.foldback
                .subscription(matches!(self.modal, Some(Modal::Foldback(_)))),
        );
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

    fn dismiss_menus(&mut self) {
        self.menu = None;
        self.schedule_menu = None;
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
            bible_tab::Action::Lookup(lookup) => {
                let query = lookup.clone();

                self.store.run(
                    move |library| match library.passage_with_parallel(
                        query.bible,
                        query.parallel,
                        &query.reference,
                    ) {
                        Ok(found) => Ok(Some(found)),
                        Err(sdw_library::Error::NotFound) => Ok(None),
                        Err(error) => Err(error),
                    },
                    move |result| Message::PassageFound(lookup, result),
                )
            }
            bible_tab::Action::Search(bible, query) => {
                let job_query = query.clone();

                self.store.run(
                    move |library| {
                        library.search_verses(bible, &job_query, bible_tab::SEARCH_LIMIT + 1)
                    },
                    move |result| Message::VersesFound(bible, query, result),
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

fn sentence(template: &str, error: &str) -> Box<str> {
    fill(template, &[("error", &error.trim_end_matches('.'))]).into_boxed_str()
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
