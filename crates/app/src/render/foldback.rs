use iced::widget::{center, column, container, row, text};
use iced::{Center, Color, Element, Fill, Font, Padding, Size};
use sdw_core::Slide;
use sdw_core::theme::{CANVAS_HEIGHT, CANVAS_WIDTH};

use crate::i18n::t;
use crate::render::slide::fitted_text_size;
use crate::style;

const REFERENCE: Size = Size::new(CANVAS_WIDTH, CANVAS_HEIGHT);
const PADDING: f32 = 48.0;
const HEADER: f32 = 132.0;
const MESSAGE: f32 = 200.0;
const MESSAGE_PADDING: f32 = 24.0;
const LINE_HEIGHT: f32 = 1.2;
const MIN_TEXT: f32 = 20.0;
const MAX_BODY: f32 = 190.0;
const MAX_MESSAGE: f32 = 84.0;
const BODY_FONT: Font = style::SEMIBOLD;
const MESSAGE_FONT: Font = style::BOLD;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fit {
    pub body: f32,
    pub message: f32,
}

#[derive(Clone, Copy)]
pub struct FoldbackView<'a> {
    pub slide: Option<&'a Slide>,
    pub title: &'a str,
    pub section: &'a str,
    pub projector_mode: Option<&'a str>,
    pub clock: &'a str,
    pub timer: Option<(&'a str, bool)>,
    pub message: Option<&'a str>,
    pub size: Size,
    pub fit: Fit,
}

fn scale(size: Size) -> f32 {
    (size.width / REFERENCE.width)
        .min(size.height / REFERENCE.height)
        .max(0.1)
}

pub fn body_text(slide: &Slide) -> &str {
    let body = slide.display_body();
    if body.trim().is_empty() {
        slide.media.as_ref().map_or("", |media| &media.title)
    } else {
        body
    }
}

pub fn fit(slide: Option<&Slide>, message: Option<&str>, size: Size) -> Fit {
    let scale = scale(size);
    let bar = message.map_or(0.0, |_| MESSAGE * scale);
    let width = size.width - 2.0 * PADDING * scale;
    let body_height = size.height - (HEADER + 2.0 * PADDING) * scale - bar;

    Fit {
        body: fitted_text_size(
            slide.map_or("", body_text),
            BODY_FONT,
            LINE_HEIGHT,
            Size::new(width, body_height),
            MIN_TEXT * scale..=MAX_BODY * scale,
        ),
        message: fitted_text_size(
            message.unwrap_or_default(),
            MESSAGE_FONT,
            LINE_HEIGHT,
            Size::new(width, bar - 2.0 * MESSAGE_PADDING * scale),
            MIN_TEXT * scale..=MAX_MESSAGE * scale,
        ),
    }
}

pub fn view<'a, Message: 'a>(view: FoldbackView<'a>) -> Element<'a, Message> {
    let scale = scale(view.size);
    let line = |content: &'a str, size: f32, font: Font, color: Color| {
        text(content)
            .font(font)
            .size(size * scale)
            .line_height(LINE_HEIGHT)
            .color(color)
            .wrapping(text::Wrapping::None)
    };

    let status = view.projector_mode.map(|mode| {
        container(
            row![
                line(t().foldback.projector, 26.0, style::MEDIUM, style::TEXT_2),
                line(mode, 26.0, style::BOLD, style::TEXT),
            ]
            .spacing(10.0 * scale),
        )
        .padding([4.0 * scale, 14.0 * scale])
        .style(style::rounded(style::ACTIVE, 8.0 * scale))
    });
    let heading = container(
        column![
            line(view.title, 34.0, style::MEDIUM, style::TEXT_2),
            row![line(view.section, 30.0, style::BOLD, style::TEXT)]
                .push(status)
                .spacing(20.0 * scale)
                .align_y(Center),
        ]
        .spacing(4.0 * scale),
    )
    .width(Fill)
    .clip(true);

    let timer = view.timer.map(|(reading, overtime)| {
        line(
            reading,
            80.0,
            style::BOLD,
            if overtime { style::LIVE } else { Color::WHITE },
        )
    });
    let header = container(
        row![heading]
            .push(timer)
            .push(line(view.clock, 80.0, style::MEDIUM, style::TEXT_2))
            .spacing(56.0 * scale)
            .align_y(Center),
    )
    .height(HEADER * scale)
    .padding(Padding::ZERO.horizontal(PADDING * scale))
    .center_y(HEADER * scale);

    let block = |content: &'a str, font: Font, size: f32, color: Color| {
        text(content)
            .font(font)
            .size(size)
            .line_height(LINE_HEIGHT)
            .color(color)
            .align_x(Center)
            .wrapping(text::Wrapping::Word)
    };
    let body = block(
        view.slide.map_or("", body_text),
        BODY_FONT,
        view.fit.body,
        Color::WHITE,
    );

    let message = view.message.map(|content| {
        container(block(
            content,
            MESSAGE_FONT,
            view.fit.message,
            style::ON_INVERSE,
        ))
        .padding([MESSAGE_PADDING * scale, PADDING * scale])
        .center_x(Fill)
        .center_y(MESSAGE * scale)
        .clip(true)
        .style(style::fill(style::INVERSE))
    });

    container(
        column![header, center(body).padding(PADDING * scale).clip(true)]
            .push(message)
            .width(Fill)
            .height(Fill),
    )
    .style(style::fill(Color::BLACK))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(body: &str) -> Slide {
        Slide {
            body: body.into(),
            ..Slide::default()
        }
    }

    #[test]
    fn long_slides_shrink_and_a_message_takes_room_from_the_lyrics() {
        let short = fit(Some(&slide("Haleluya")), None, REFERENCE);
        assert_eq!(short.body, MAX_BODY);

        let long = slide(&"Besar setia-Mu di sepanjang hidupku\n".repeat(8));
        let alone = fit(Some(&long), None, REFERENCE);
        let with_message = fit(Some(&long), Some("Ulang chorus"), REFERENCE);
        assert!(alone.body < MAX_BODY);
        assert!(with_message.body < alone.body);
        assert!(with_message.body >= MIN_TEXT);
        assert!(with_message.message > MIN_TEXT);
    }

    #[test]
    fn lyric_lines_stay_whole_when_that_costs_little_size() {
        let lines = "Besar setia-Mu, ya Allah Bapaku\nTiada berubah kasih-Mu Tuhan\n\
                     Engkau tetap sama dahulu, sekarang\nSampai selamanya Engkau setia";
        let size = fit(Some(&slide(lines)), None, REFERENCE).body;
        let one_line = fit(
            Some(&slide("Engkau tetap sama dahulu, sekarang")),
            None,
            REFERENCE,
        );
        assert!(size <= one_line.body);
        assert!(size > MAX_BODY / 2.0);

        let paragraph = "Karena begitu besar kasih Allah akan dunia ini, sehingga Ia telah \
                         mengaruniakan Anak-Nya yang tunggal, supaya setiap orang selamat.";
        assert!(fit(Some(&slide(paragraph)), None, REFERENCE).body > 100.0);
    }

    #[test]
    fn text_scales_with_the_screen() {
        let half = Size::new(960.0, 540.0);
        let slide = slide("Haleluya");
        assert_eq!(fit(Some(&slide), None, half).body, MAX_BODY / 2.0);
    }
}
