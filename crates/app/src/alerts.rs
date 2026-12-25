use std::time::{Duration, Instant};

use iced::widget::{Column, Row, Space, button, column, container, row, space, text_input};
use iced::{Center, Element, Fill, Padding};
use sdw_core::alert::{
    AlertMotion, AlertPosition, AlertPreset, AlertQueue, AlertRepeat, AlertSample, AlertSettings,
    AlertSpec, AlertStyle, MAX_LABEL_CHARS, MAX_PRESETS, MAX_TEXT_CHARS, evaluate_scroll,
    evaluate_static, normalize_alert_text, static_needs_frame, static_next_transition,
};
use sdw_core::settings::OutputLayout;
use sdw_core::theme::{CANVAS_WIDTH, Rgb, SlideTheme};

use crate::i18n::{Label, count, fill, t};
use crate::icon;
use crate::render::alert::{self, ActiveAlertView};
use crate::render::slide::{self, Visibility, color};
use crate::style::{self, Tone};
use crate::ui::{self, action, label};

const WIDTH: f32 = 940.0;
const HEIGHT: f32 = 696.0;
const RIGHT_WIDTH: f32 = 300.0;
const PADDING: f32 = 20.0;
const REPEAT_CHOICES: [AlertRepeat; 4] = [
    AlertRepeat::Times(1),
    AlertRepeat::Times(2),
    AlertRepeat::Times(3),
    AlertRepeat::Infinite,
];
const ALERT_BG_PRESETS: [Rgb; 8] = [
    Rgb::from_rgb8(30, 58, 95),  // slate blue
    Rgb::from_rgb8(153, 27, 27), // urgent red
    Rgb::from_rgb8(146, 64, 14), // amber
    Rgb::from_rgb8(22, 101, 52), // forest green
    Rgb::from_rgb8(88, 28, 135), // royal purple
    Rgb::from_rgb8(17, 94, 89),  // teal
    Rgb::from_rgb8(24, 24, 27),  // charcoal
    Rgb::from_rgb8(234, 179, 8), // gold (auto black text)
];

#[derive(Debug, Default)]
pub struct AlertRuntime {
    queue: AlertQueue,
    active_started_at: Option<Instant>,
    active_text_width: f32,
    last_now: Option<Instant>,
}

impl AlertRuntime {
    pub fn active(&self) -> Option<&AlertSpec> {
        self.queue.active()
    }

    pub fn queued(&self) -> impl Iterator<Item = &AlertSpec> {
        self.queue.queued().iter()
    }

    pub fn queued_len(&self) -> usize {
        self.queue.queued().len()
    }

    pub fn is_active(&self) -> bool {
        self.queue.is_active()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue(
        &mut self,
        text: &str,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
        settings: &AlertSettings,
        now: Instant,
    ) -> Option<(u64, bool)> {
        let (id, immediate) = self
            .queue
            .enqueue(text, position, motion, repeat, background)?;
        if immediate {
            self.start_active(settings, now);
        }
        Some((id, immediate))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn replace(
        &mut self,
        text: &str,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
        settings: &AlertSettings,
        now: Instant,
    ) -> Option<u64> {
        let id = self
            .queue
            .replace(text, position, motion, repeat, background)?;
        self.start_active(settings, now);
        Some(id)
    }

    pub fn stop_active(&mut self, settings: &AlertSettings, now: Instant) {
        if self.queue.clear_active().is_some() {
            self.start_active(settings, now);
        } else {
            self.active_started_at = None;
            self.active_text_width = 0.0;
            self.last_now = None;
        }
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear_queue();
    }

    pub fn remove_queued(&mut self, id: u64) -> bool {
        self.queue.remove_queued(id)
    }

    pub fn refresh_text_width(&mut self, settings: &AlertSettings) {
        if let Some(active) = self.queue.active() {
            self.active_text_width =
                alert::measure_text_width(&active.text, settings.style.font_size);
        }
    }

    pub fn advance(&mut self, now: Instant, settings: &AlertSettings) -> bool {
        let Some(active) = self.queue.active() else {
            return false;
        };
        let started = *self.active_started_at.get_or_insert(now);
        let effective_now = self.last_now.map_or(now, |last| now.max(last));
        self.last_now = Some(effective_now);
        let elapsed = effective_now.saturating_duration_since(started);
        let sample = evaluate_for(active, elapsed, self.active_text_width, &settings.style);
        if sample.finished {
            if self.queue.advance().is_some() {
                self.start_active(settings, effective_now);
            } else {
                self.active_started_at = None;
                self.active_text_width = 0.0;
                self.last_now = None;
            }
            return true;
        }
        false
    }

    pub fn sample(&self, settings: &AlertSettings) -> Option<AlertSample> {
        let active = self.queue.active()?;
        let elapsed = self.elapsed();
        let sample = evaluate_for(active, elapsed, self.active_text_width, &settings.style);
        (!sample.finished).then_some(sample)
    }

    pub fn view<'a>(&'a self, settings: &'a AlertSettings) -> Option<ActiveAlertView<'a>> {
        let active = self.queue.active()?;
        let sample = self.sample(settings)?;
        Some(ActiveAlertView {
            text: &active.text,
            style: &settings.style,
            position: active.position,
            motion: active.motion,
            background: active.background,
            sample,
        })
    }

    pub fn needs_frame(&self, settings: &AlertSettings) -> bool {
        let Some(active) = self.queue.active() else {
            return false;
        };
        match active.motion {
            AlertMotion::Scroll => true,
            AlertMotion::Static => static_needs_frame(
                self.elapsed(),
                settings.style.static_duration_secs,
                active.repeat,
                settings.style.fade_ms,
            ),
        }
    }

    pub fn needs_hold_timer(&self, settings: &AlertSettings) -> bool {
        let Some(active) = self.queue.active() else {
            return false;
        };
        if active.motion != AlertMotion::Static {
            return false;
        }
        let elapsed = self.elapsed();
        !static_needs_frame(
            elapsed,
            settings.style.static_duration_secs,
            active.repeat,
            settings.style.fade_ms,
        ) && static_next_transition(
            elapsed,
            settings.style.static_duration_secs,
            active.repeat,
            settings.style.fade_ms,
        )
        .is_some()
    }

    fn elapsed(&self) -> Duration {
        match (self.active_started_at, self.last_now) {
            (Some(started), Some(now)) => now.saturating_duration_since(started),
            _ => Duration::ZERO,
        }
    }

    fn start_active(&mut self, settings: &AlertSettings, now: Instant) {
        self.active_started_at = Some(now);
        self.last_now = Some(now);
        self.active_text_width = self.queue.active().map_or(0.0, |active| {
            alert::measure_text_width(&active.text, settings.style.font_size)
        });
    }
}

fn evaluate_for(
    active: &AlertSpec,
    elapsed: Duration,
    text_width: f32,
    style: &AlertStyle,
) -> AlertSample {
    match active.motion {
        AlertMotion::Scroll => evaluate_scroll(
            elapsed,
            CANVAS_WIDTH,
            text_width,
            style.speed_px_per_sec,
            active.repeat,
            style.fade_ms,
        ),
        AlertMotion::Static => evaluate_static(
            elapsed,
            style.static_duration_secs,
            active.repeat,
            style.fade_ms,
        ),
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    TextChanged(String),
    LabelChanged(String),
    PositionSelected(AlertPosition),
    MotionSelected(AlertMotion),
    RepeatSelected(AlertRepeat),
    BackgroundPicked(Rgb),
    BackgroundHexChanged(String),
    Enqueue,
    ShowNow,
    StopActive,
    ClearQueue,
    RemoveQueued(u64),
    SaveTemplate,
    LoadTemplate(usize),
    PlayTemplate(usize),
    DeleteTemplate(usize),
    Close,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    Close,
    Enqueue {
        text: Box<str>,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
    },
    Replace {
        text: Box<str>,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
    },
    StopActive,
    ClearQueue,
    RemoveQueued(u64),
    SaveTemplate(AlertPreset),
    DeleteTemplate(usize),
}

pub struct AlertDialog {
    text: String,
    label: String,
    position: AlertPosition,
    motion: AlertMotion,
    repeat: AlertRepeat,
    background: Option<Rgb>,
    bg_hex: String,
}

impl AlertDialog {
    pub fn open(settings: &AlertSettings) -> Self {
        Self {
            text: String::new(),
            label: String::new(),
            position: settings.style.position,
            motion: settings.style.motion,
            repeat: settings.default_repeat,
            background: None,
            bg_hex: settings.style.background.to_hex(),
        }
    }

    pub fn update(&mut self, message: Message, settings: &AlertSettings) -> Action {
        match message {
            Message::TextChanged(value) => {
                if value.chars().count() <= MAX_TEXT_CHARS {
                    self.text = value;
                }
                Action::None
            }
            Message::LabelChanged(value) => {
                if value.chars().count() <= MAX_LABEL_CHARS {
                    self.label = value;
                }
                Action::None
            }
            Message::PositionSelected(position) => {
                self.position = position;
                Action::None
            }
            Message::MotionSelected(motion) => {
                self.motion = motion;
                Action::None
            }
            Message::RepeatSelected(repeat) => {
                self.repeat = repeat;
                Action::None
            }
            Message::BackgroundPicked(rgb) => {
                self.background = if rgb == settings.style.background {
                    None
                } else {
                    Some(rgb)
                };
                self.bg_hex = rgb.to_hex();
                Action::None
            }
            Message::BackgroundHexChanged(value) => {
                if let Some(rgb) = Rgb::from_hex(&value) {
                    self.background = if rgb == settings.style.background {
                        None
                    } else {
                        Some(rgb)
                    };
                }
                self.bg_hex = value;
                Action::None
            }
            Message::Enqueue => {
                let Some(text) = normalize_alert_text(&self.text) else {
                    return Action::None;
                };
                self.text.clear();
                self.label.clear();
                Action::Enqueue {
                    text,
                    position: self.position,
                    motion: self.motion,
                    repeat: self.repeat,
                    background: self.background,
                }
            }
            Message::ShowNow => {
                let Some(text) = normalize_alert_text(&self.text) else {
                    return Action::None;
                };
                self.text.clear();
                self.label.clear();
                Action::Replace {
                    text,
                    position: self.position,
                    motion: self.motion,
                    repeat: self.repeat,
                    background: self.background,
                }
            }
            Message::StopActive => Action::StopActive,
            Message::ClearQueue => Action::ClearQueue,
            Message::RemoveQueued(id) => Action::RemoveQueued(id),
            Message::SaveTemplate => {
                if settings.presets.len() >= MAX_PRESETS {
                    return Action::None;
                }
                let Some(preset) =
                    AlertPreset::with_background(&self.label, &self.text, self.background)
                else {
                    return Action::None;
                };
                self.label.clear();
                Action::SaveTemplate(preset)
            }
            Message::LoadTemplate(index) => {
                if let Some(preset) = settings.presets.get(index) {
                    self.text = preset.text.to_string();
                    self.label = preset.label.to_string();
                    self.background = preset.background;
                    self.bg_hex = preset
                        .background
                        .unwrap_or(settings.style.background)
                        .to_hex();
                }
                Action::None
            }
            Message::PlayTemplate(index) => {
                let Some(preset) = settings.presets.get(index) else {
                    return Action::None;
                };
                Action::Enqueue {
                    text: preset.text.clone(),
                    position: self.position,
                    motion: self.motion,
                    repeat: self.repeat,
                    background: preset.background.or(self.background),
                }
            }
            Message::DeleteTemplate(index) => Action::DeleteTemplate(index),
            Message::Close => Action::Close,
        }
    }

    pub fn view<'a>(
        &'a self,
        settings: &'a AlertSettings,
        runtime: &'a AlertRuntime,
        preview_theme: &'a SlideTheme,
        layout: OutputLayout,
    ) -> Element<'a, Message> {
        let header = column![
            container(
                row![
                    column![
                        label(t().alert.title, 16.0, style::SEMIBOLD, style::TEXT),
                        label(t().alert.subtitle, 12.0, style::INTER, style::TEXT_3),
                    ]
                    .spacing(3)
                    .width(Fill),
                    ui::icon_button(icon::X, style::TEXT_2, 32.0, Some(Message::Close)),
                ]
                .spacing(16)
                .align_y(Center),
            )
            .padding(Padding {
                top: 0.0,
                right: 16.0,
                bottom: 0.0,
                left: PADDING,
            })
            .center_y(64),
            ui::hrule(style::BORDER),
        ];

        let composer = self.composer(settings, runtime, preview_theme, layout);
        let templates = self.templates_panel(settings);

        let body = row![composer, ui::line(style::BORDER), templates].height(Fill);

        let footer_status: Element<'_, Message> = if runtime.is_active() {
            let queued = runtime.queued_len();
            if queued > 0 {
                row![
                    ui::dot(7.0, style::LIVE),
                    label(t().alert.active_badge, 12.0, style::SEMIBOLD, style::LIVE),
                    label("·", 12.0, style::INTER, style::TEXT_3),
                    iced::widget::text(
                        count(queued, t().alert.queued_one, t().alert.queued_other).into_string(),
                    )
                    .font(style::INTER)
                    .size(12.0)
                    .color(style::TEXT_2),
                ]
                .spacing(6)
                .align_y(Center)
                .into()
            } else {
                row![
                    ui::dot(7.0, style::LIVE),
                    label(t().alert.running_status, 12.0, style::INTER, style::TEXT_2),
                ]
                .spacing(6)
                .align_y(Center)
                .into()
            }
        } else {
            label(t().alert.idle_hint, 12.0, style::INTER, style::TEXT_3).into()
        };

        let footer = row![
            footer_status,
            space::horizontal(),
            action(
                Tone::Secondary,
                None,
                t().common.close,
                Some("Esc"),
                Some(Message::Close),
            ),
        ]
        .spacing(12)
        .align_y(Center);

        ui::sheet(
            column![header, body, ui::sheet_footer(footer)],
            WIDTH,
            HEIGHT,
        )
    }

    fn composer<'a>(
        &'a self,
        settings: &'a AlertSettings,
        runtime: &'a AlertRuntime,
        preview_theme: &'a SlideTheme,
        layout: OutputLayout,
    ) -> Element<'a, Message> {
        let can_send = !self.text.trim().is_empty();
        let can_save_template = can_send && settings.presets.len() < MAX_PRESETS;
        let is_active = runtime.is_active();

        let input = text_input(t().alert.placeholder, &self.text)
            .on_input(Message::TextChanged)
            .on_submit(Message::Enqueue)
            .padding([10, 12])
            .size(13.5)
            .width(Fill)
            .style(style::field);

        let position_row = row![
            ui::eyebrow(t().alert.position).width(68),
            chip(
                AlertPosition::Top.label(),
                self.position == AlertPosition::Top,
                Message::PositionSelected(AlertPosition::Top),
            ),
            chip(
                AlertPosition::Bottom.label(),
                self.position == AlertPosition::Bottom,
                Message::PositionSelected(AlertPosition::Bottom),
            ),
        ]
        .spacing(6)
        .align_y(Center);

        let motion_row = row![
            ui::eyebrow(t().alert.motion).width(68),
            chip(
                AlertMotion::Scroll.label(),
                self.motion == AlertMotion::Scroll,
                Message::MotionSelected(AlertMotion::Scroll),
            ),
            chip(
                AlertMotion::Static.label(),
                self.motion == AlertMotion::Static,
                Message::MotionSelected(AlertMotion::Static),
            ),
        ]
        .spacing(6)
        .align_y(Center);

        let repeat_row = REPEAT_CHOICES.into_iter().fold(
            row![ui::eyebrow(t().alert.repeat).width(68)]
                .spacing(6)
                .align_y(Center),
            |list, choice| {
                let caption = repeat_label(choice);
                list.push(chip(
                    caption,
                    self.repeat == choice,
                    Message::RepeatSelected(choice),
                ))
            },
        );

        let selected_bg = self.background.unwrap_or(settings.style.background);
        let swatches =
            ALERT_BG_PRESETS
                .into_iter()
                .fold(row![].spacing(6).align_y(Center), |list, preset| {
                    list.push(
                        button(space::horizontal())
                            .width(20)
                            .height(20)
                            .padding(0)
                            .on_press(Message::BackgroundPicked(preset))
                            .style(style::swatch(color(preset), preset == selected_bg)),
                    )
                });
        let bg_hex_input = iced::widget::stack![
            text_input("#rrggbb", &self.bg_hex)
                .on_input(Message::BackgroundHexChanged)
                .on_submit(Message::Enqueue)
                .font(style::MONO)
                .size(12.0)
                .padding(Padding {
                    top: 5.0,
                    right: 8.0,
                    bottom: 5.0,
                    left: 30.0,
                })
                .style(if Rgb::from_hex(&self.bg_hex).is_none() {
                    style::invalid_field
                } else {
                    style::field
                }),
            container(
                container(space::horizontal())
                    .width(16)
                    .height(16)
                    .style(style::sample(color(selected_bg)))
            )
            .padding(Padding::ZERO.left(7))
            .center_y(Fill),
        ]
        .width(114)
        .height(28);
        let color_row = row![
            ui::eyebrow(t().alert.background_color).width(68),
            swatches,
            Space::new().width(6),
            bg_hex_input,
        ]
        .spacing(6)
        .align_y(Center);

        let mut actions = row![].spacing(8).align_y(Center);
        if is_active {
            actions = actions
                .push(action(
                    Tone::Primary,
                    Some(icon::PLUS),
                    t().alert.enqueue,
                    None,
                    can_send.then_some(Message::Enqueue),
                ))
                .push(action(
                    Tone::Secondary,
                    Some(icon::PLAY),
                    t().alert.show_now,
                    None,
                    can_send.then_some(Message::ShowNow),
                ))
                .push(action(
                    Tone::Danger,
                    Some(icon::SQUARE),
                    t().alert.stop,
                    None,
                    Some(Message::StopActive),
                ));
        } else {
            actions = actions.push(action(
                Tone::Primary,
                Some(icon::PLAY),
                t().alert.show_now,
                Some("Enter"),
                can_send.then_some(Message::Enqueue),
            ));
        }

        let template_bar = row![
            text_input(t().alert.label_placeholder, &self.label)
                .on_input(Message::LabelChanged)
                .on_submit(Message::SaveTemplate)
                .padding([7, 10])
                .size(12.5)
                .width(Fill)
                .style(style::field),
            action(
                Tone::Secondary,
                Some(icon::SAVE),
                t().alert.save_template,
                None,
                can_save_template.then_some(Message::SaveTemplate),
            ),
        ]
        .spacing(8)
        .align_y(Center);

        let preview_text = if self.text.trim().is_empty() {
            t().alert.preview_sample
        } else {
            self.text.trim()
        };
        let preview_sample = AlertSample {
            scroll_x: 120.0,
            opacity: 1.0,
            finished: false,
        };
        let preview_stage = alert::layer(
            slide::stage(None, preview_theme, Visibility::FULL),
            Some(ActiveAlertView {
                text: preview_text,
                style: &settings.style,
                position: self.position,
                motion: self.motion,
                background: self.background,
                sample: preview_sample,
            }),
            layout,
        );
        let preview_box = container(preview_stage)
            .width(Fill)
            .height(118)
            .padding(1)
            .clip(true)
            .style(style::boxed(
                Some(iced::Color::BLACK),
                style::BORDER_STRONG,
                8.0,
            ));

        let queue_section = self.queue_section(runtime, settings);

        container(ui::scroll(
            column![
                ui::eyebrow(t().alert.message),
                input,
                row![position_row, Space::new().width(12), motion_row]
                    .spacing(8)
                    .align_y(Center),
                repeat_row,
                color_row,
                actions,
                template_bar,
                preview_box,
                ui::hrule(style::BORDER),
                queue_section,
            ]
            .spacing(10),
        ))
        .padding(Padding {
            top: 18.0,
            right: PADDING,
            bottom: 18.0,
            left: PADDING,
        })
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn queue_section<'a>(
        &'a self,
        runtime: &'a AlertRuntime,
        settings: &'a AlertSettings,
    ) -> Element<'a, Message> {
        let mut header = row![ui::eyebrow(t().alert.queue).width(Fill)].align_y(Center);
        if runtime.queued_len() > 0 {
            header = header.push(
                button(label(
                    t().alert.clear_queue,
                    11.5,
                    style::MEDIUM,
                    style::TEXT_2,
                ))
                .padding([3, 8])
                .on_press(Message::ClearQueue)
                .style(style::pressable(Tone::Ghost, 6.0)),
            );
        }

        let mut list = Column::new().spacing(6).push(header);
        if let Some(active) = runtime.active() {
            let swatch = color(active.background.unwrap_or(settings.style.background));
            list = list.push(
                container(
                    row![
                        ui::dot(7.0, style::LIVE),
                        container(space::horizontal())
                            .width(10)
                            .height(10)
                            .style(style::sample(swatch)),
                        label(&active.text, 12.5, style::SEMIBOLD, style::TEXT).width(Fill),
                        label(
                            repeat_label(active.repeat),
                            11.0,
                            style::MEDIUM,
                            style::TEXT_3
                        ),
                        ui::icon_button(icon::SQUARE, style::LIVE, 24.0, Some(Message::StopActive)),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .padding([8, 10])
                .width(Fill)
                .style(style::boxed(Some(style::LIVE_SOFT), style::LIVE, 6.0)),
            );
        }

        let mut queued_any = false;
        for (index, item) in runtime.queued().enumerate() {
            queued_any = true;
            let swatch = color(item.background.unwrap_or(settings.style.background));
            let meta = fill(
                t().alert.queue_meta,
                &[
                    ("position", &item.position.label()),
                    ("motion", &item.motion.label()),
                    ("repeat", &repeat_label(item.repeat)),
                ],
            );
            list = list.push(
                container(
                    row![
                        label(ui::number(index + 1), 11.5, style::SEMIBOLD, style::TEXT_3),
                        container(space::horizontal())
                            .width(10)
                            .height(10)
                            .style(style::sample(swatch)),
                        column![
                            label(&item.text, 12.5, style::MEDIUM, style::TEXT),
                            iced::widget::text(meta)
                                .font(style::INTER)
                                .size(11.0)
                                .color(style::TEXT_3),
                        ]
                        .spacing(2)
                        .width(Fill),
                        ui::icon_button(
                            icon::X,
                            style::TEXT_3,
                            24.0,
                            Some(Message::RemoveQueued(item.id)),
                        ),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .padding([7, 10])
                .width(Fill)
                .style(style::boxed(Some(style::SURFACE), style::BORDER, 6.0)),
            );
        }

        if runtime.active().is_none() && !queued_any {
            list = list.push(
                container(label(
                    t().alert.empty_queue,
                    12.0,
                    style::INTER,
                    style::TEXT_3,
                ))
                .padding([6, 2]),
            );
        }

        list.into()
    }

    fn templates_panel<'a>(&'a self, settings: &'a AlertSettings) -> Element<'a, Message> {
        let header = row![
            ui::eyebrow(t().alert.templates).width(Fill),
            iced::widget::text(format!("{}/{}", settings.presets.len(), MAX_PRESETS))
                .font(style::INTER)
                .size(11.0)
                .color(style::TEXT_3),
        ]
        .align_y(Center);

        let body: Element<'_, Message> = if settings.presets.is_empty() {
            container(
                column![
                    icon::view(icon::FILE_TEXT, 20.0, style::TEXT_3),
                    label(
                        t().alert.empty_templates,
                        12.5,
                        style::SEMIBOLD,
                        style::TEXT_2,
                    ),
                    label(
                        t().alert.empty_templates_body,
                        11.5,
                        style::INTER,
                        style::TEXT_3,
                    ),
                ]
                .spacing(6)
                .align_x(Center),
            )
            .padding([24, 12])
            .center_x(Fill)
            .into()
        } else {
            let items = settings.presets.iter().enumerate().fold(
                Column::new().spacing(6),
                |list, (index, preset)| {
                    list.push(template_row(index, preset, settings.style.background))
                },
            );
            ui::scroll(items).into()
        };

        container(column![header, body].spacing(10).height(Fill))
            .width(RIGHT_WIDTH)
            .height(Fill)
            .padding(Padding {
                top: 18.0,
                right: 16.0,
                bottom: 18.0,
                left: 16.0,
            })
            .style(style::fill(style::SURFACE))
            .into()
    }
}

fn template_row<'a>(
    index: usize,
    preset: &'a AlertPreset,
    default_bg: Rgb,
) -> Element<'a, Message> {
    let swatch = color(preset.background.unwrap_or(default_bg));
    container(
        Row::new()
            .push(
                button(
                    column![
                        row![
                            container(space::horizontal())
                                .width(10)
                                .height(10)
                                .style(style::sample(swatch)),
                            label(&preset.label, 12.5, style::SEMIBOLD, style::TEXT),
                        ]
                        .spacing(6)
                        .align_y(Center),
                        label(&preset.text, 11.5, style::INTER, style::TEXT_3),
                    ]
                    .spacing(2)
                    .width(Fill),
                )
                .width(Fill)
                .padding([6, 6])
                .on_press(Message::LoadTemplate(index))
                .style(style::pressable(Tone::Row, 6.0)),
            )
            .push(ui::icon_button(
                icon::PLAY,
                style::TEXT_2,
                26.0,
                Some(Message::PlayTemplate(index)),
            ))
            .push(ui::icon_button(
                icon::TRASH_2,
                style::TEXT_3,
                26.0,
                Some(Message::DeleteTemplate(index)),
            ))
            .spacing(2)
            .align_y(Center),
    )
    .padding([2, 4])
    .width(Fill)
    .style(style::boxed(Some(style::RAISED), style::BORDER, 8.0))
    .into()
}

fn chip<'a>(caption: &'static str, selected: bool, on_press: Message) -> Element<'a, Message> {
    button(label(
        caption,
        12.0,
        if selected {
            style::SEMIBOLD
        } else {
            style::MEDIUM
        },
        if selected { style::TEXT } else { style::TEXT_2 },
    ))
    .padding([5, 10])
    .on_press(on_press)
    .style(style::pressable(
        if selected {
            Tone::Selected
        } else {
            Tone::Secondary
        },
        6.0,
    ))
    .into()
}

pub fn repeat_label(repeat: AlertRepeat) -> &'static str {
    match repeat {
        AlertRepeat::Times(1) => t().alert.repeat_once,
        AlertRepeat::Times(2) => t().alert.repeat_twice,
        AlertRepeat::Times(3) => t().alert.repeat_three,
        AlertRepeat::Infinite => t().alert.repeat_forever,
        AlertRepeat::Times(_) => t().alert.repeat_custom,
    }
}
