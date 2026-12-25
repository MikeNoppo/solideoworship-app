use super::*;
use iced::widget::column;
use sdw_core::alert::{
    BACKGROUND_OPACITY, FADE_MS, FONT_SIZE, SPEED_PX_PER_SEC, STATIC_DURATION_SECS,
};

use crate::alerts::repeat_label;
use crate::render::alert::{self, ActiveAlertView};

const ALERT_REPEAT_CHOICES: [AlertRepeat; 4] = [
    AlertRepeat::Times(1),
    AlertRepeat::Times(2),
    AlertRepeat::Times(3),
    AlertRepeat::Infinite,
];

impl ThemeDialog {
    pub(super) fn sync_alert_hex(&mut self) {
        self.alert_hex = [
            self.draft.alerts.style.foreground.to_hex(),
            self.draft.alerts.style.background.to_hex(),
        ];
    }

    pub(super) fn alerts_form(&self) -> Column<'_, Message> {
        let style = &self.draft.alerts.style;

        let position = self.segmented(
            [AlertPosition::Top, AlertPosition::Bottom],
            style.position,
            Message::AlertPosition,
        );
        let motion = self.segmented(
            [AlertMotion::Scroll, AlertMotion::Static],
            style.motion,
            Message::AlertMotion,
        );

        let repeat = ALERT_REPEAT_CHOICES
            .into_iter()
            .fold(row![].spacing(6), |list, choice| {
                let selected = self.draft.alerts.default_repeat == choice;
                list.push(
                    button(
                        container(label(
                            repeat_label(choice),
                            12.0,
                            style::MEDIUM,
                            style::TEXT,
                        ))
                        .center(Fill),
                    )
                    .width(Fill)
                    .height(34)
                    .padding(0)
                    .on_press_maybe((!self.busy).then_some(Message::AlertDefaultRepeat(choice)))
                    .style(style::pressable(
                        if selected { Tone::Selected } else { Tone::Row },
                        8.0,
                    )),
                )
            });

        let font_size = slider_row(
            t().alert.font_size,
            format!("{:.0} px", style.font_size),
            FONT_SIZE,
            style.font_size,
            2.0,
            self.busy,
            Message::AlertFontSize,
        );
        let speed = slider_row(
            t().alert.speed,
            format!("{:.0} px/s", style.speed_px_per_sec),
            SPEED_PX_PER_SEC,
            style.speed_px_per_sec,
            10.0,
            self.busy,
            Message::AlertSpeed,
        );
        let duration = slider_row(
            t().alert.duration,
            format!("{} s", style.static_duration_secs),
            f32::from(*STATIC_DURATION_SECS.start())..=f32::from(*STATIC_DURATION_SECS.end()),
            f32::from(style.static_duration_secs),
            1.0,
            self.busy,
            |value| Message::AlertDuration(value.round() as u16),
        );
        let opacity = slider_row(
            t().alert.bg_opacity,
            format!("{:.0}%", style.background_opacity * 100.0),
            BACKGROUND_OPACITY,
            style.background_opacity,
            0.05,
            self.busy,
            Message::AlertOpacity,
        );
        let fade = slider_row(
            t().alert.fade_duration,
            format!("{} ms", style.fade_ms),
            f32::from(*FADE_MS.start())..=f32::from(*FADE_MS.end()),
            f32::from(style.fade_ms),
            50.0,
            self.busy,
            |value| Message::AlertFadeMs(value.round() as u16),
        );

        let fg_color = column![
            label(t().theme.text, 12.0, style::MEDIUM, style::TEXT_2),
            form::hex_input(
                &self.alert_hex[0],
                style.foreground,
                self.busy,
                Message::AlertFgHex,
            ),
            form::preset_swatches(style.foreground, self.busy, Message::AlertFgColor),
        ]
        .spacing(6);

        let bg_color = column![
            label(t().theme.background, 12.0, style::MEDIUM, style::TEXT_2),
            form::hex_input(
                &self.alert_hex[1],
                style.background,
                self.busy,
                Message::AlertBgHex,
            ),
            form::preset_swatches(style.background, self.busy, Message::AlertBgColor),
        ]
        .spacing(6);

        column![
            ui::eyebrow(t().alert.defaults_heading),
            column![
                label(t().alert.position, 12.0, style::MEDIUM, style::TEXT_2),
                position,
            ]
            .spacing(6),
            column![
                label(t().alert.motion, 12.0, style::MEDIUM, style::TEXT_2),
                motion,
            ]
            .spacing(6),
            column![
                label(t().alert.repeat, 12.0, style::MEDIUM, style::TEXT_2),
                repeat,
            ]
            .spacing(6),
            ui::hrule(style::BORDER),
            ui::eyebrow(t().alert.appearance_heading),
            fg_color,
            bg_color,
            opacity,
            font_size,
            speed,
            duration,
            fade,
            ui::hrule(style::BORDER),
            ui::eyebrow(t().alert.visibility_heading),
            self.toggle(
                t().alert.show_on_black,
                Some(t().alert.show_on_black_hint),
                self.draft.alerts.show_on_black,
                Message::AlertShowOnBlack,
            ),
            self.toggle(
                t().alert.show_on_logo,
                Some(t().alert.show_on_logo_hint),
                self.draft.alerts.show_on_logo,
                Message::AlertShowOnLogo,
            ),
        ]
        .spacing(14)
    }

    pub(super) fn alerts_preview(&self, sheet_width: f32) -> Element<'_, Message> {
        let theme = &self.preview_settings.styles.song.theme;
        let inner = sheet_width - SIDEBAR_WIDTH - FORM_WIDTH - 2.0 - PADDING * 2.0;
        let stage_height = (inner / theme.layout.ratio()).floor();
        let alert_style = &self.preview_settings.alerts.style;
        let sample = sdw_core::alert::AlertSample {
            scroll_x: 160.0,
            opacity: 1.0,
            finished: false,
        };
        let stage = alert::layer(
            slide::stage(self.deck.slides.first(), theme, Visibility::FULL),
            Some(ActiveAlertView {
                text: t().alert.preview_sample,
                style: alert_style,
                position: alert_style.position,
                motion: alert_style.motion,
                background: None,
                sample,
            }),
            theme.layout,
        );

        container(
            column![
                label(t().common.preview, 13.0, style::SEMIBOLD, style::TEXT),
                label(t().alert.settings_hint, 12.0, style::INTER, style::TEXT_2),
                container(stage)
                    .width(Fill)
                    .height(stage_height)
                    .padding(1)
                    .clip(true)
                    .style(style::boxed(
                        Some(iced::Color::BLACK),
                        style::BORDER_STRONG,
                        8.0
                    )),
                container(ui::note(
                    icon::INFO,
                    t().alert.settings_live_note,
                    style::TEXT_2,
                ))
                .padding([10, 14])
                .width(Fill)
                .style(style::boxed(Some(style::SURFACE), style::BORDER, 8.0)),
            ]
            .spacing(14),
        )
        .padding(Padding {
            top: 20.0,
            right: PADDING,
            bottom: 20.0,
            left: PADDING,
        })
        .width(Fill)
        .height(Fill)
        .style(style::fill(style::SURFACE))
        .into()
    }
}

fn slider_row<'a>(
    caption: &'static str,
    value_text: String,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    busy: bool,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    let mut control = slider(range, value, on_change).step(step).width(Fill);
    if busy {
        control = control.height(18);
    }
    column![
        row![
            label(caption, 12.0, style::MEDIUM, style::TEXT_2).width(Fill),
            iced::widget::text(value_text)
                .font(style::INTER)
                .size(12.0)
                .color(style::TEXT_3),
        ]
        .align_y(Center),
        control,
    ]
    .spacing(6)
    .into()
}
