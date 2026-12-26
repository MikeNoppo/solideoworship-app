use iced::widget::{Column, column, container, row, space, text_input};
use iced::{Center, Element, Fill, Padding};
use sdw_core::alert::MAX_TEXT_CHARS;
use sdw_core::foldback::{COUNTDOWN_MINUTES, FoldbackTimer, TimerMode};

use crate::App;
use crate::i18n::{Label, t};
use crate::icon;
use crate::panes::screen_option;
use crate::style::{self, Tone};
use crate::ui::{self, action, label};

const WIDTH: f32 = 860.0;
const HEIGHT: f32 = 560.0;
const SCREENS_WIDTH: f32 = 330.0;

#[derive(Debug, Clone)]
pub enum Message {
    ScreenSelected(u32),
    ReloadScreens,
    Open,
    Dismiss,
    ModeSelected(TimerMode),
    MinutesChanged(String),
    MinutesSubmitted,
    TimerToggled,
    TimerReset,
    TextChanged(String),
    TextSent,
    TextCleared,
    Close,
}

pub struct FoldbackDialog {
    pub minutes: String,
    pub message: String,
}

impl FoldbackDialog {
    pub fn open(timer: &FoldbackTimer) -> Self {
        Self {
            minutes: timer.minutes().to_string(),
            message: String::new(),
        }
    }

    pub fn parsed_minutes(&self) -> Option<u16> {
        self.minutes
            .trim()
            .parse()
            .ok()
            .filter(|minutes| COUNTDOWN_MINUTES.contains(minutes))
    }

    pub fn can_start(&self, timer: &FoldbackTimer) -> bool {
        timer.mode() == TimerMode::Stopwatch || !timer.is_idle() || self.parsed_minutes().is_some()
    }

    pub fn set_message(&mut self, value: String) {
        if value.chars().count() <= MAX_TEXT_CHARS {
            self.message = value;
        }
    }

    pub fn view<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let body = row![
            self.screens(app),
            ui::line(style::BORDER),
            container(ui::scroll(
                column![
                    self.timer(app),
                    ui::hrule(style::BORDER),
                    self.stage_message(app)
                ]
                .spacing(20),
            ))
            .padding(20)
            .width(Fill)
            .height(Fill),
        ]
        .height(Fill);

        let footer = row![
            label(t().foldback.close_hint, 12.0, style::INTER, style::TEXT_3).width(Fill),
            action(
                Tone::Secondary,
                None,
                t().common.close,
                None,
                Some(Message::Close)
            ),
        ]
        .spacing(12)
        .align_y(Center);

        ui::sheet(
            column![
                ui::sheet_header(t().foldback.title, t().foldback.subtitle, Message::Close),
                body,
                ui::sheet_footer(footer),
            ],
            WIDTH,
            HEIGHT,
        )
    }

    fn screens<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let foldback = &app.foldback;
        let is_open = foldback.window.is_some();
        let list = app
            .displays
            .iter()
            .fold(Column::new().spacing(2), |list, display| {
                let taken = app.projector_uses(display.id);
                list.push(screen_option(
                    display,
                    if taken {
                        t().foldback.used_by_projector
                    } else {
                        &display.detail
                    },
                    foldback.selected == Some(display.id),
                    (!taken).then_some(Message::ScreenSelected(display.id)),
                ))
            });

        let hint = if app.displays.is_empty() {
            Some(t().toolbar.menu_empty_title)
        } else if foldback.selected.is_none() {
            Some(if app.settings.foldback.monitor.is_some() {
                t().settings.unavailable_monitor
            } else {
                t().foldback.pick_screen
            })
        } else {
            None
        };

        let can_open = foldback.selected.is_some_and(|id| !app.projector_uses(id));
        let toggle = if is_open {
            action(
                Tone::Secondary,
                Some(icon::MONITOR_OFF),
                t().foldback.dismiss,
                None,
                Some(Message::Dismiss),
            )
        } else {
            action(
                Tone::Primary,
                Some(icon::MONITOR_UP),
                t().foldback.open,
                None,
                can_open.then_some(Message::Open),
            )
        };

        container(
            column![ui::eyebrow(t().foldback.screen)]
                .push(hint.map(|hint| label(hint, 12.0, style::INTER, style::TEXT_3)))
                .push(container(ui::scroll(list)).height(Fill))
                .push(
                    row![
                        toggle,
                        ui::hint(
                            ui::icon_button(
                                icon::REFRESH_CW,
                                style::TEXT_2,
                                32.0,
                                Some(Message::ReloadScreens),
                            ),
                            t().toolbar.reload,
                        ),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .spacing(10)
                .height(Fill),
        )
        .width(SCREENS_WIDTH)
        .height(Fill)
        .padding(Padding::new(16.0).top(20.0).bottom(20.0))
        .style(style::fill(style::SURFACE))
        .into()
    }

    fn timer<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let timer = &app.foldback.timer;
        let modes = [TimerMode::Countdown, TimerMode::Stopwatch]
            .into_iter()
            .fold(row![].spacing(6), |list, mode| {
                list.push(ui::chip(
                    mode.label(),
                    timer.mode() == mode,
                    Message::ModeSelected(mode),
                ))
            });

        let minutes = (timer.mode() == TimerMode::Countdown).then(|| {
            row![
                text_input("", &self.minutes)
                    .on_input_maybe(timer.is_idle().then_some(Message::MinutesChanged))
                    .on_submit(Message::MinutesSubmitted)
                    .padding([7, 10])
                    .size(13.0)
                    .width(72)
                    .style(if self.parsed_minutes().is_some() {
                        style::field
                    } else {
                        style::invalid_field
                    }),
                label(t().foldback.minutes, 12.0, style::INTER, style::TEXT_3),
            ]
            .spacing(8)
            .align_y(Center)
        });

        let reading = label(
            &app.foldback.timer_text,
            40.0,
            style::BOLD,
            if app.foldback.overtime {
                style::LIVE
            } else {
                style::TEXT
            },
        );

        let toggle = if timer.is_running() {
            action(
                Tone::Secondary,
                Some(icon::PAUSE),
                t().common.pause,
                None,
                Some(Message::TimerToggled),
            )
        } else {
            action(
                Tone::Primary,
                Some(icon::PLAY),
                if timer.is_idle() {
                    t().foldback.start
                } else {
                    t().foldback.resume
                },
                None,
                self.can_start(timer).then_some(Message::TimerToggled),
            )
        };

        column![
            ui::eyebrow(t().foldback.timer),
            row![modes, space::horizontal()]
                .push(minutes)
                .align_y(Center),
            row![
                reading.width(Fill),
                toggle,
                action(
                    Tone::Secondary,
                    Some(icon::ROTATE_CCW),
                    t().common.reset,
                    None,
                    (!timer.is_idle()).then_some(Message::TimerReset),
                ),
            ]
            .spacing(8)
            .align_y(Center),
            label(t().foldback.timer_hint, 11.0, style::INTER, style::TEXT_3),
        ]
        .spacing(12)
        .into()
    }

    fn stage_message<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let current = app.foldback.message.as_deref().map(|message| {
            container(
                row![
                    label(message, 13.0, style::MEDIUM, style::TEXT).width(Fill),
                    ui::hint(
                        ui::icon_button(icon::X, style::TEXT_2, 26.0, Some(Message::TextCleared)),
                        t().foldback.clear_message,
                    ),
                ]
                .spacing(8)
                .align_y(Center),
            )
            .padding([8, 10])
            .width(Fill)
            .style(style::boxed(Some(style::RAISED), style::BORDER, 8.0))
        });

        column![
            ui::eyebrow(t().foldback.message),
            row![
                text_input(t().foldback.message_placeholder, &self.message)
                    .on_input(Message::TextChanged)
                    .on_submit(Message::TextSent)
                    .padding([9, 12])
                    .size(13.0)
                    .width(Fill)
                    .style(style::field),
                action(
                    Tone::Primary,
                    None,
                    t().foldback.send,
                    None,
                    (!self.message.trim().is_empty()).then_some(Message::TextSent),
                ),
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .push(current)
        .push(label(
            t().foldback.message_hint,
            11.0,
            style::INTER,
            style::TEXT_3,
        ))
        .spacing(12)
        .into()
    }
}
