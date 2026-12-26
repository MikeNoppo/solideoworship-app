use std::time::Instant;

use iced::{Task, window};
use sdw_core::slide::ContentKind;
use sdw_core::theme::SlideTheme;
use sdw_core::transition::TransitionSpec;
use sdw_core::{OutputState, Presentation};

use crate::display::{self, Display};
use crate::focus;
use crate::i18n::t;
use crate::media_engine::MediaSlot;
use crate::message::{Message, Notice};
use crate::render::transition::{Frame, Playback, Scene};
use crate::schedule::Entry;
use crate::{App, Modal, windows, work};

// WHY: monitor enumeration calls OS APIs per screen — CreateDCW/GetDeviceCaps plus
// EDID reads on Windows, NSScreen::localizedName on macOS — slow enough to freeze
// the event loop, including the projector output window.
pub(crate) fn load_displays() -> Task<Message> {
    work::background(display::all).map(Message::DisplaysLoaded)
}

impl App {
    pub(crate) fn handle_display_selected(&mut self, id: u32) -> Task<Message> {
        let Some(display) = self.displays.iter().find(|display| display.id == id) else {
            return Task::none();
        };
        let preference = display.preference();
        self.dismiss_menus();
        self.reconnected();
        let save = self.update_settings(
            move |settings| settings.output.monitor = Some(preference.clone()),
            Message::MonitorSaved,
        );
        Task::batch([self.select_display(id), save])
    }

    pub(crate) fn handle_section_shortcut_requested(
        &mut self,
        window: window::Id,
        shortcut: char,
    ) -> Task<Message> {
        if self.modal.is_some() || self.live.is_none() {
            return Task::none();
        }
        if self.output == Some(window) || self.foldback.window == Some(window) {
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

    pub(crate) fn handle_section_shortcut_checked(
        &mut self,
        shortcut: char,
        ticket: u64,
        generation: u64,
        focused: bool,
    ) {
        if !focused
            && self.modal.is_none()
            && ticket == self.modal_ticket
            && generation == self.live_generation
        {
            self.navigate_section(shortcut);
        }
    }

    pub(crate) fn go_live(&mut self) {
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
    }

    pub(crate) fn live_frame(&self) -> Frame<'_> {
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

    pub(crate) fn scene_theme(&self) -> &SlideTheme {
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

    pub(crate) fn has_animation(&self) -> bool {
        self.playback.as_ref().is_some_and(Playback::is_active)
            || matches!(&self.modal, Some(Modal::Theme(dialog)) if dialog.has_animation())
            || self.alerts.needs_frame(&self.settings.alerts)
    }

    pub(crate) fn change_output_state(&mut self, state: OutputState) {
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

    pub(crate) fn navigate_live(&mut self, index: usize) -> bool {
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

    pub(crate) fn navigate_section(&mut self, shortcut: char) -> bool {
        let Some(rule) = self.settings.labels.rule_for_shortcut(shortcut) else {
            return false;
        };
        let Some(index) = self.live.as_ref().and_then(|live| live.next_section(rule)) else {
            return false;
        };
        self.navigate_live(index)
    }

    pub(crate) fn apply_displays(&mut self, displays: Vec<Display>) -> Task<Message> {
        let lost = track_screen(&self.displays, &displays, &mut self.output_display);

        if lost.is_some() {
            self.disconnected = lost.clone();
        }

        let kept = self
            .selected
            .and_then(|id| same_screen(&self.displays, &displays, id));
        let previous = std::mem::replace(&mut self.displays, displays);
        let foldback = self.apply_foldback_displays(&previous);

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
            return Task::batch([foldback, self.close_output()]);
        }

        foldback
    }

    pub(crate) fn resolve_monitor(&mut self) {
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

    pub(crate) fn startup_output(&mut self) -> Task<Message> {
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

    pub(crate) fn reconnected(&mut self) {
        self.disconnected = None;
        self.notices
            .retain(|notice| *notice != Notice::Disconnected);
    }

    pub(crate) fn selected_display(&self) -> Option<&Display> {
        self.displays
            .iter()
            .find(|display| Some(display.id) == self.selected)
    }

    pub(crate) fn select_display(&mut self, id: u32) -> Task<Message> {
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

    pub(crate) fn open_output(&mut self) -> Task<Message> {
        if self.output.is_some() {
            return Task::none();
        }

        let Some(display) = self.selected_display() else {
            self.notify(Notice::Failure(t().app.no_screen_selected.into()));
            return Task::none();
        };

        let display_id = display.id;
        let settings = windows::output(display);
        let foldback = self.yield_foldback_to_projector(display_id);
        self.playback = None;
        let (id, opened) = window::open(settings);

        self.output = Some(id);
        self.output_display = Some(display_id);

        Task::batch([foldback, opened.map(Message::OutputOpened)])
    }

    pub(crate) fn close_output(&mut self) -> Task<Message> {
        self.playback = None;
        match self.output {
            Some(id) => window::close(id),
            None => Task::none(),
        }
    }

    pub(crate) fn window_closed(&mut self, id: window::Id) -> Task<Message> {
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

        if self.foldback.window == Some(id) {
            return self.foldback_closed();
        }

        Task::none()
    }
}

pub(crate) fn track_screen(
    old: &[Display],
    new: &[Display],
    tracked: &mut Option<u32>,
) -> Option<Box<str>> {
    let id = (*tracked)?;
    match same_screen(old, new, id) {
        Some(current) => {
            *tracked = Some(current);
            None
        }
        None => old
            .iter()
            .find(|display| display.id == id)
            .map(|display| display.name.clone()),
    }
}

pub(crate) fn same_screen(old: &[Display], new: &[Display], id: u32) -> Option<u32> {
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
