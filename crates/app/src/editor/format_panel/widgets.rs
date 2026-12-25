use iced::widget::{button, column, container, row, slider, space, stack, text, text_input};
use iced::{Center, Element, Fill, Padding, alignment};
use sdw_core::format::VerticalAlign;
use sdw_core::theme::Rgb;

use super::{CanvasAlign, ColorSlot, FormatMessage, SectionKind};
use crate::editor::Message;
use crate::icon;
use crate::render::slide;
use crate::style::{self, Tone};
use crate::ui::label;

pub(super) fn collapsible_section<'a>(
    title: &'a str,
    open: bool,
    kind: SectionKind,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let header = button(
        row![
            icon::view(
                if open {
                    icon::CHEVRON_DOWN
                } else {
                    icon::ARROW_RIGHT
                },
                11.0,
                style::TEXT_3,
            ),
            label(title, 11.0, style::SEMIBOLD, style::TEXT_3),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Center),
    )
    .on_press(Message::Format(FormatMessage::ToggleSection(kind)))
    .padding([3, 2])
    .width(Fill)
    .style(style::pressable(Tone::Ghost, 4.0));

    if open {
        column![header, body].spacing(8).into()
    } else {
        header.into()
    }
}

pub(super) fn tab_btn<'a>(
    text_str: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(label(
            text_str,
            12.0,
            if active {
                style::SEMIBOLD
            } else {
                style::MEDIUM
            },
            if active { style::TEXT } else { style::TEXT_2 },
        ))
        .center_x(Fill),
    )
    .on_press(on_press)
    .padding([5, 6])
    .width(Fill)
    .style(style::pressable(
        if active { Tone::Selected } else { Tone::Ghost },
        6.0,
    ))
    .into()
}

pub(super) fn segmented_btn<'a>(
    text_str: &'a str,
    active: bool,
    enabled: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(label(
            text_str,
            11.0,
            if active { style::MEDIUM } else { style::INTER },
            if active {
                style::TEXT
            } else {
                style::fade(style::TEXT_2, enabled)
            },
        ))
        .center_x(Fill),
    )
    .on_press_maybe(enabled.then_some(on_press))
    .padding([4, 6])
    .width(Fill)
    .style(style::pressable(
        if active {
            Tone::Selected
        } else {
            Tone::Secondary
        },
        5.0,
    ))
    .into()
}

pub(super) fn order_btn<'a>(
    text_str: &'a str,
    enabled: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(label(
            text_str,
            11.0,
            style::MEDIUM,
            style::fade(style::TEXT, enabled),
        ))
        .center_x(Fill),
    )
    .on_press_maybe(enabled.then_some(on_press))
    .padding([4, 6])
    .width(Fill)
    .style(style::pressable(Tone::Secondary, 5.0))
    .into()
}

pub(super) fn toggle_glyph_btn<'a>(
    glyph: &'a str,
    font: iced::Font,
    active: bool,
    enabled: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(
        container(text(glyph).font(font).size(12).color(if active {
            style::TEXT
        } else {
            style::TEXT_2
        }))
        .center_x(Fill),
    )
    .on_press_maybe(enabled.then_some(on_press))
    .padding([4, 8])
    .style(style::pressable(
        if active {
            Tone::Toggled
        } else {
            Tone::Secondary
        },
        5.0,
    ))
    .into()
}

pub(super) fn icon_toggle<'a>(
    glyph: &'a str,
    active: bool,
    enabled: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(icon::view(
        glyph,
        12.0,
        if active { style::TEXT } else { style::TEXT_2 },
    ))
    .on_press_maybe(enabled.then_some(on_press))
    .padding([5, 6])
    .style(style::pressable(
        if active {
            Tone::Toggled
        } else {
            Tone::Secondary
        },
        5.0,
    ))
    .into()
}

pub(super) fn valign_btn<'a>(
    align: VerticalAlign,
    active: bool,
    enabled: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let fg = if active { style::TEXT } else { style::TEXT_2 };
    let bar = |w: f32| {
        container(space::horizontal())
            .width(w)
            .height(1.5)
            .style(style::fill(fg))
    };
    let bars = column![bar(10.0), bar(6.0), bar(10.0)]
        .spacing(1.5)
        .align_x(Center);
    let inner = container(bars)
        .width(14)
        .height(14)
        .center_x(14)
        .align_y(match align {
            VerticalAlign::Top => alignment::Vertical::Top,
            VerticalAlign::Middle => alignment::Vertical::Center,
            VerticalAlign::Bottom => alignment::Vertical::Bottom,
        });

    button(inner)
        .on_press_maybe(enabled.then_some(on_press))
        .padding([4, 5])
        .style(style::pressable(
            if active {
                Tone::Toggled
            } else {
                Tone::Secondary
            },
            5.0,
        ))
        .into()
}

pub(super) fn align_glyph_btn<'a>(align: CanvasAlign, enabled: bool) -> Element<'a, Message> {
    let fg = style::fade(style::TEXT_2, enabled);
    let accent = style::fade(style::TEXT, enabled);
    let line_v = || {
        container(space::vertical())
            .width(1.5)
            .height(12)
            .style(style::fill(fg))
    };
    let line_h = || {
        container(space::horizontal())
            .width(12)
            .height(1.5)
            .style(style::fill(fg))
    };
    let box_sm = |w: f32, h: f32| {
        container(space::horizontal())
            .width(w)
            .height(h)
            .style(style::fill(accent))
    };

    let diagram: Element<'a, Message> = match align {
        CanvasAlign::Left => row![
            line_v(),
            column![box_sm(8.0, 3.0), box_sm(5.0, 3.0)].spacing(2)
        ]
        .spacing(2)
        .align_y(Center)
        .into(),
        CanvasAlign::CenterH => column![box_sm(10.0, 3.0), box_sm(6.0, 3.0)]
            .spacing(2)
            .align_x(Center)
            .into(),
        CanvasAlign::Right => row![
            column![box_sm(8.0, 3.0), box_sm(5.0, 3.0)]
                .spacing(2)
                .align_x(alignment::Horizontal::Right),
            line_v(),
        ]
        .spacing(2)
        .align_y(Center)
        .into(),
        CanvasAlign::Top => column![
            line_h(),
            row![box_sm(3.0, 8.0), box_sm(3.0, 5.0)].spacing(2),
        ]
        .spacing(2)
        .align_x(Center)
        .into(),
        CanvasAlign::CenterV => row![box_sm(3.0, 10.0), box_sm(3.0, 6.0)]
            .spacing(2)
            .align_y(Center)
            .into(),
        CanvasAlign::Bottom => column![
            row![box_sm(3.0, 8.0), box_sm(3.0, 5.0)]
                .spacing(2)
                .align_y(alignment::Vertical::Bottom),
            line_h(),
        ]
        .spacing(2)
        .align_x(Center)
        .into(),
        CanvasAlign::CenterBoth => container(box_sm(6.0, 6.0))
            .width(14)
            .height(12)
            .center_x(14)
            .center_y(12)
            .style(style::boxed(None, fg, 2.0))
            .into(),
        CanvasAlign::FitSafe => container(box_sm(9.0, 7.0))
            .width(14)
            .height(12)
            .center_x(14)
            .center_y(12)
            .style(style::boxed(None, fg, 2.0))
            .into(),
        CanvasAlign::FullWidth => row![line_v(), box_sm(8.0, 5.0), line_v()]
            .spacing(1.5)
            .align_y(Center)
            .into(),
    };

    button(
        container(diagram)
            .width(16)
            .height(14)
            .center_x(16)
            .center_y(14),
    )
    .on_press_maybe(enabled.then_some(Message::Format(FormatMessage::Align(align))))
    .padding([4, 5])
    .style(style::pressable(Tone::Secondary, 5.0))
    .into()
}

pub(super) fn color_block<'a>(
    caption: &'a str,
    hex_value: &'a str,
    current: Rgb,
    slot: ColorSlot,
    busy: bool,
    reset_msg: Option<Message>,
) -> Element<'a, Message> {
    let hex_field = stack![
        text_input("#rrggbb", hex_value)
            .on_input_maybe(
                (!busy)
                    .then_some(move |s| Message::Format(FormatMessage::ColorHexChanged(slot, s))),
            )
            .on_submit(Message::Format(FormatMessage::CommitInput))
            .font(style::MONO)
            .size(11.5)
            .padding(Padding {
                top: 4.0,
                right: 6.0,
                bottom: 4.0,
                left: 26.0,
            })
            .style(if Rgb::from_hex(hex_value).is_none() {
                style::invalid_field
            } else {
                style::field
            }),
        container(
            container(space::horizontal())
                .width(14)
                .height(14)
                .style(style::sample(slide::color(current)))
        )
        .padding(Padding::ZERO.left(6))
        .center_y(Fill),
    ]
    .width(Fill)
    .height(26);

    let mut top = row![label(caption, 11.5, style::INTER, style::TEXT_2), hex_field,]
        .spacing(8)
        .align_y(Center);

    if let Some(reset) = reset_msg {
        top = top.push(
            button(icon::view(icon::ROTATE_CCW, 11.0, style::TEXT_2))
                .on_press_maybe((!busy).then_some(reset))
                .padding([4, 5])
                .style(style::pressable(Tone::Ghost, 5.0)),
        );
    }

    let swatches = style::COLOR_PRESETS
        .into_iter()
        .fold(row![].spacing(4), |list, preset| {
            list.push(
                button(space::horizontal())
                    .width(16)
                    .height(16)
                    .padding(0)
                    .on_press_maybe((!busy).then_some(Message::Format(
                        FormatMessage::ColorPresetPicked(slot, preset),
                    )))
                    .style(style::swatch(slide::color(preset), preset == current)),
            )
        });

    column![top, swatches].spacing(6).into()
}

pub(super) fn opacity_row<'a>(
    caption: &'a str,
    value: f32,
    input_value: &'a str,
    busy: bool,
    on_slide: impl Fn(f32) -> Message + 'a,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let pct = (value.clamp(0.0, 1.0) * 100.0).round();
    row![
        label(caption, 11.0, style::INTER, style::TEXT_2),
        slider(0.0..=100.0, pct, on_slide).step(1.0_f32).width(Fill),
        text_input("100", input_value)
            .on_input_maybe((!busy).then_some(on_input))
            .on_submit(Message::Format(FormatMessage::CommitInput))
            .font(style::MONO)
            .size(11.5)
            .padding([3, 5])
            .width(38)
            .style(style::field),
        label("%", 11.0, style::INTER, style::TEXT_3),
    ]
    .spacing(5)
    .align_y(Center)
    .into()
}

pub(super) fn labeled_input<'a>(
    caption: &'a str,
    value: &'a str,
    unit: &'a str,
    disabled: bool,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    column![
        label(caption, 10.5, style::INTER, style::TEXT_3),
        row![
            text_input("", value)
                .on_input_maybe((!disabled).then_some(on_input))
                .on_submit(Message::Format(FormatMessage::CommitInput))
                .font(style::MONO)
                .size(11.5)
                .padding([4, 6])
                .width(Fill)
                .style(style::field),
            label(unit, 10.5, style::INTER, style::TEXT_3),
        ]
        .spacing(3)
        .align_y(Center),
    ]
    .spacing(3)
    .width(Fill)
    .into()
}
