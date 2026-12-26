use std::time::{Duration, Instant};

use iced::{Size, Subscription, Task, window};
use sdw_core::alert::normalize_alert_text;
use sdw_core::foldback::FoldbackTimer;
use sdw_core::{OutputState, Presentation};

use crate::app_live::{same_screen, track_screen};
use crate::display::{self, Display};
use crate::foldback_dialog::{self, FoldbackDialog};
use crate::i18n::{Label, fill, t};
use crate::message::{Message, Notice};
use crate::render::foldback::{self, Fit, FoldbackView};
use crate::{App, Modal, windows};

const TIMER_TICK: Duration = Duration::from_secs(1);
const CLOCK_TICK: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Foldback {
    pub window: Option<window::Id>,
    pub display: Option<u32>,
    pub selected: Option<u32>,
    pub reopen: bool,
    pub timer: FoldbackTimer,
    pub message: Option<Box<str>>,
    pub timer_text: Box<str>,
    pub overtime: bool,
    clock: Box<str>,
    size: Size,
    fit: Fit,
    fitted_for: Option<FitKey>,
}
#[derive(Clone, Copy, PartialEq)]
struct FitKey {
    generation: u64,
    index: Option<usize>,
    size: Size,
}

impl Foldback {
    fn refresh_readouts(&mut self, now: Instant) {
        let reading = self.timer.reading(now);
        self.timer_text = reading.to_string().into_boxed_str();
        self.overtime = reading.overtime;
        self.clock = jiff::ZonedDateTime::now()
            .strftime("%H:%M")
            .to_string()
            .into_boxed_str();
    }

    fn set_message(&mut self, message: Option<Box<str>>) {
        self.message = message;
        self.fitted_for = None;
    }

    pub fn subscription(&self, dialog_open: bool) -> Subscription<Message> {
        let is_open = self.window.is_some();
        let period = if self.timer.is_running() && (is_open || dialog_open) {
            TIMER_TICK
        } else if is_open {
            CLOCK_TICK
        } else {
            return Subscription::none();
        };
        iced::time::every(period).map(|_| Message::FoldbackTick)
    }
}

impl App {
    pub(crate) fn is_presenting(&self) -> bool {
        self.output.is_some() || self.foldback.window.is_some()
    }

    pub(crate) fn projector_uses(&self, display: u32) -> bool {
        self.output.is_some() && self.output_display == Some(display)
    }

    pub(crate) fn handle_foldback_requested(&mut self) {
        if self.modal.is_none() {
            self.foldback.refresh_readouts(Instant::now());
            self.open_modal(Modal::Foldback(Box::new(FoldbackDialog::open(
                &self.foldback.timer,
            ))));
        }
    }

    pub(crate) fn handle_foldback_dialog(
        &mut self,
        message: foldback_dialog::Message,
    ) -> Task<Message> {
        let Some(Modal::Foldback(dialog)) = &mut self.modal else {
            return Task::none();
        };
        let now = Instant::now();
        match message {
            foldback_dialog::Message::ScreenSelected(id) => return self.select_foldback(id),
            foldback_dialog::Message::ReloadScreens => return crate::app_live::load_displays(),
            foldback_dialog::Message::Open => return self.open_foldback(),
            foldback_dialog::Message::Dismiss => return self.dismiss_foldback(),
            foldback_dialog::Message::ModeSelected(mode) => self.foldback.timer.set_mode(mode),
            foldback_dialog::Message::MinutesChanged(value) => {
                dialog.minutes = value;
                if let Some(minutes) = dialog.parsed_minutes() {
                    self.foldback.timer.set_minutes(minutes);
                }
            }
            foldback_dialog::Message::TimerToggled => {
                if self.foldback.timer.is_running() {
                    self.foldback.timer.pause(now);
                } else if dialog.can_start(&self.foldback.timer) {
                    self.foldback.timer.start(now);
                }
            }
            foldback_dialog::Message::MinutesSubmitted => {
                if self.foldback.timer.is_idle() && dialog.can_start(&self.foldback.timer) {
                    self.foldback.timer.start(now);
                }
            }
            foldback_dialog::Message::TimerReset => {
                self.foldback.timer.reset();
                dialog.minutes = self.foldback.timer.minutes().to_string();
            }
            foldback_dialog::Message::TextChanged(value) => dialog.set_message(value),
            foldback_dialog::Message::TextSent => {
                if let Some(text) = normalize_alert_text(&dialog.message) {
                    dialog.message.clear();
                    self.foldback.set_message(Some(text));
                }
            }
            foldback_dialog::Message::TextCleared => self.foldback.set_message(None),
            foldback_dialog::Message::Close => self.modal = None,
        }
        self.foldback.refresh_readouts(now);
        Task::none()
    }

    pub(crate) fn tick_foldback(&mut self) {
        self.foldback.refresh_readouts(Instant::now());
    }

    fn select_foldback(&mut self, id: u32) -> Task<Message> {
        if self.projector_uses(id) {
            return Task::none();
        }
        let Some(display) = self.displays.iter().find(|display| display.id == id) else {
            return Task::none();
        };
        let preference = display.preference();
        self.clear_foldback_notice();
        let save = self.update_settings(
            move |settings| settings.foldback.monitor = Some(preference.clone()),
            Message::MonitorSaved,
        );
        if self.foldback.selected == Some(id) {
            return save;
        }
        self.foldback.selected = Some(id);
        if self.foldback.window.is_some() {
            self.foldback.reopen = true;
            return Task::batch([self.close_foldback(), save]);
        }
        save
    }

    pub(crate) fn open_foldback(&mut self) -> Task<Message> {
        if self.foldback.window.is_some() {
            return Task::none();
        }
        let Some(display) = self
            .displays
            .iter()
            .find(|display| Some(display.id) == self.foldback.selected)
            .filter(|display| !self.projector_uses(display.id))
        else {
            return Task::none();
        };
        let (id, opened) = window::open(windows::output(display));
        self.foldback.size = display.size;
        self.foldback.display = Some(display.id);
        self.foldback.window = Some(id);
        self.foldback.refresh_readouts(Instant::now());
        self.clear_foldback_notice();
        opened.map(Message::FoldbackOpened)
    }

    pub(crate) fn foldback_opened(&self, id: window::Id) -> Task<Message> {
        let focus = self.control.map_or_else(Task::none, window::gain_focus);
        Task::batch([
            windows::go_fullscreen(id),
            window::size(id).map(move |size| Message::WindowResized(id, size)),
            focus,
        ])
    }

    fn close_foldback(&self) -> Task<Message> {
        self.foldback.window.map_or_else(Task::none, window::close)
    }

    pub(crate) fn dismiss_foldback(&mut self) -> Task<Message> {
        self.foldback.reopen = false;
        self.close_foldback()
    }

    pub(crate) fn foldback_closed(&mut self) -> Task<Message> {
        self.foldback.window = None;
        self.foldback.display = None;
        if std::mem::take(&mut self.foldback.reopen) {
            return self.open_foldback();
        }
        Task::none()
    }

    pub(crate) fn resize_foldback(&mut self, size: Size) {
        self.foldback.size = size;
    }

    pub(crate) fn yield_foldback_to_projector(&mut self, display: u32) -> Task<Message> {
        let target = if self.foldback.reopen {
            self.foldback.selected
        } else {
            self.foldback.display
        };
        if self.foldback.window.is_none() || target != Some(display) {
            return Task::none();
        }
        self.show_foldback_notice(Notice::FoldbackDisplaced);
        self.dismiss_foldback()
    }

    pub(crate) fn resolve_foldback_monitor(&mut self) {
        self.foldback.selected = self
            .settings
            .foldback
            .monitor
            .as_ref()
            .and_then(|preference| display::matching(preference, &self.displays));
    }

    pub(crate) fn apply_foldback_displays(&mut self, previous: &[Display]) -> Task<Message> {
        let lost = track_screen(previous, &self.displays, &mut self.foldback.display);
        let kept = self
            .foldback
            .selected
            .and_then(|id| same_screen(previous, &self.displays, id));
        self.resolve_foldback_monitor();
        self.foldback.selected = kept.or(self.foldback.selected);

        let Some(name) = lost else {
            return Task::none();
        };
        self.show_foldback_notice(Notice::FoldbackDisconnected(
            fill(t().foldback.disconnected, &[("screen", &name)]).into_boxed_str(),
        ));
        self.dismiss_foldback()
    }

    fn show_foldback_notice(&mut self, notice: Notice) {
        self.clear_foldback_notice();
        self.notify(notice);
    }

    fn clear_foldback_notice(&mut self) {
        self.notices.retain(|notice| {
            !matches!(
                notice,
                Notice::FoldbackDisconnected(_) | Notice::FoldbackDisplaced
            )
        });
    }

    pub(crate) fn fit_foldback(&mut self) {
        if self.foldback.window.is_none() {
            return;
        }
        let key = FitKey {
            generation: self.live_generation,
            index: self.live.as_ref().map(Presentation::index),
            size: self.foldback.size,
        };
        if self.foldback.fitted_for == Some(key) {
            return;
        }
        self.foldback.fit = foldback::fit(
            self.live.as_ref().map(Presentation::current),
            self.foldback.message.as_deref(),
            self.foldback.size,
        );
        self.foldback.fitted_for = Some(key);
    }

    pub(crate) fn foldback_view(&self) -> FoldbackView<'_> {
        let live = self.live.as_ref();
        FoldbackView {
            slide: live.map(Presentation::current),
            title: live.map_or("", |live| &live.deck().title),
            section: live
                .and_then(|live| self.live_sections.get(live.index()))
                .map_or("", |section| section),
            projector_mode: (self.output.is_some() && self.output_state != OutputState::Show)
                .then(|| self.output_state.label()),
            clock: &self.foldback.clock,
            timer: (!self.foldback.timer.is_idle())
                .then_some((&*self.foldback.timer_text, self.foldback.overtime)),
            message: self.foldback.message.as_deref(),
            size: self.foldback.size,
            fit: self.foldback.fit,
        }
    }
}
