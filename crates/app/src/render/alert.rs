use iced::advanced::graphics::text::Paragraph;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self as typography, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::widget::{center, container, responsive, stack, text};
use iced::{
    Alignment, Color, Element, Fill, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
    alignment, mouse,
};
use sdw_core::alert::{AlertMotion, AlertPosition, AlertSample, AlertStyle};
use sdw_core::settings::OutputLayout;
use sdw_core::theme::{CANVAS_WIDTH, Rgb};

use crate::render::slide::color_with_opacity;
use crate::style;

const LINE_HEIGHT: f32 = 1.25;

#[derive(Clone, Copy)]
pub struct ActiveAlertView<'a> {
    pub text: &'a str,
    pub style: &'a AlertStyle,
    pub position: AlertPosition,
    pub motion: AlertMotion,
    pub background: Option<Rgb>,
    pub sample: AlertSample,
}

pub fn measure_text_width(content: &str, font_size_canvas: f32) -> f32 {
    if content.is_empty() {
        return 0.0;
    }
    let paragraph = Paragraph::with_text(typography::Text {
        content,
        bounds: Size::new(f32::INFINITY, f32::INFINITY),
        size: font_size_canvas.max(1.0).into(),
        line_height: typography::LineHeight::Relative(LINE_HEIGHT),
        font: style::SEMIBOLD,
        align_x: typography::Alignment::Left,
        align_y: alignment::Vertical::Top,
        shaping: typography::Shaping::Auto,
        wrapping: typography::Wrapping::None,
    });
    paragraph.min_bounds().width.max(0.0)
}

/// Renders the alert overlay sized to the active slide canvas (`16:9` or `4:3`) so it
/// hugs the slide edge instead of spilling into projector letterbox bars.
pub fn overlay<'a, Message: 'a>(
    alert: ActiveAlertView<'a>,
    layout: OutputLayout,
) -> Element<'a, Message> {
    responsive(move |size| {
        let width = size.width.min(size.height * layout.ratio()).max(1.0);
        let height = (width / layout.ratio()).max(1.0);
        let scale = width / CANVAS_WIDTH;

        let bar = render_bar(alert, width, scale);
        let aligned = match alert.position {
            AlertPosition::Top => container(bar)
                .width(width)
                .height(height)
                .align_y(alignment::Vertical::Top),
            AlertPosition::Bottom => container(bar)
                .width(width)
                .height(height)
                .align_y(alignment::Vertical::Bottom),
        };
        center(aligned).into()
    })
    .into()
}

pub fn layer<'a, Message: 'a>(
    base: Element<'a, Message>,
    alert: Option<ActiveAlertView<'a>>,
    layout: OutputLayout,
) -> Element<'a, Message> {
    match alert {
        Some(alert) if alert.sample.opacity > 0.0 && !alert.text.is_empty() => {
            stack![base, overlay(alert, layout)].into()
        }
        _ => base,
    }
}

fn render_bar<'a, Message: 'a>(
    alert: ActiveAlertView<'a>,
    canvas_width: f32,
    scale: f32,
) -> Element<'a, Message> {
    let font_size = (alert.style.font_size * scale).max(6.0);
    let pad_y = (alert.style.padding_y * scale).max(2.0);
    let pad_x = (alert.style.padding_x * scale).max(0.0);
    let (fg_rgb, bg_rgb) = alert.style.resolved_colors(alert.background);
    let background = color_with_opacity(
        bg_rgb,
        alert.style.background_opacity * alert.sample.opacity,
    );
    let foreground = color_with_opacity(fg_rgb, alert.sample.opacity);

    let inner: Element<'a, Message> = match alert.motion {
        AlertMotion::Scroll => Element::new(TickerText {
            content: alert.text,
            size: font_size,
            color: foreground,
            scroll_x: alert.sample.scroll_x * scale,
        }),
        AlertMotion::Static => container(
            text(alert.text)
                .font(style::SEMIBOLD)
                .size(font_size)
                .line_height(LINE_HEIGHT)
                .color(foreground)
                .align_x(Alignment::Center)
                .wrapping(text::Wrapping::Word),
        )
        .width(Fill)
        .padding(Padding::from([0.0, pad_x]))
        .center_x(Fill)
        .into(),
    };

    container(inner)
        .width(canvas_width)
        .padding(Padding::from([pad_y, 0.0]))
        .clip(true)
        .style(move |_theme| container::Style {
            background: Some(background.into()),
            ..container::Style::default()
        })
        .into()
}

#[derive(Default)]
struct TickerState {
    cached_text: Box<str>,
    cached_size_bits: u32,
    paragraph: Option<Paragraph>,
}

struct TickerText<'a> {
    content: &'a str,
    size: f32,
    color: Color,
    scroll_x: f32,
}

impl<Message> Widget<Message, Theme, Renderer> for TickerText<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TickerState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TickerState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let width = limits.max().width.max(1.0);
        let size_bits = self.size.to_bits();
        let state = tree.state.downcast_mut::<TickerState>();
        if state.paragraph.is_none()
            || state.cached_size_bits != size_bits
            || state.cached_text.as_ref() != self.content
        {
            state.paragraph = Some(Paragraph::with_text(typography::Text {
                content: self.content,
                bounds: Size::new(f32::INFINITY, f32::INFINITY),
                size: self.size.into(),
                line_height: typography::LineHeight::Relative(LINE_HEIGHT),
                font: style::SEMIBOLD,
                align_x: typography::Alignment::Left,
                align_y: alignment::Vertical::Top,
                shaping: typography::Shaping::Auto,
                wrapping: typography::Wrapping::None,
            }));
            state.cached_text = self.content.into();
            state.cached_size_bits = size_bits;
        }
        let height = state
            .paragraph
            .as_ref()
            .map_or(self.size * LINE_HEIGHT, |p| p.min_bounds().height)
            .max(self.size * LINE_HEIGHT);
        layout::Node::new(Size::new(width, height))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(paragraph) = &tree.state.downcast_ref::<TickerState>().paragraph else {
            return;
        };
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let text_height = paragraph.min_bounds().height;
        let anchor = Point::new(
            bounds.x + self.scroll_x,
            bounds.y + (bounds.height - text_height) * 0.5,
        );
        renderer.fill_paragraph(paragraph, anchor, self.color, clip);
    }
}
