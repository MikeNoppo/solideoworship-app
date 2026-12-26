use std::sync::Arc;

use crate::format::{BoxFormat, SlideFormat, TextFormat};
use crate::media::{BackgroundMedia, MediaFit, MediaRef};
use crate::slide::SlideBox;
use crate::theme::{BODY_SIZE, Rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresentationSource {
    #[default]
    Custom,
    Pdf,
    Pptx,
}

impl PresentationSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "custom" => Some(Self::Custom),
            "pdf" => Some(Self::Pdf),
            "pptx" => Some(Self::Pptx),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeKind {
    #[default]
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrderAction {
    BringForward,
    SendBackward,
    BringToFront,
    SendToBack,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SlideElement {
    Text {
        id: u32,
        bounds: SlideBox,
        text: Box<str>,
        style: TextFormat,
        box_style: BoxFormat,
    },
    Image {
        id: u32,
        bounds: SlideBox,
        media: MediaRef,
        fit: MediaFit,
        opacity: f32,
    },
    Shape {
        id: u32,
        bounds: SlideBox,
        kind: ShapeKind,
        box_style: BoxFormat,
    },
}

impl SlideElement {
    pub fn id(&self) -> u32 {
        match self {
            Self::Text { id, .. } | Self::Image { id, .. } | Self::Shape { id, .. } => *id,
        }
    }

    pub fn bounds(&self) -> SlideBox {
        match self {
            Self::Text { bounds, .. } | Self::Image { bounds, .. } | Self::Shape { bounds, .. } => {
                *bounds
            }
        }
    }

    pub fn set_bounds(&mut self, next: SlideBox) {
        let clamped = next.clamped();
        match self {
            Self::Text { bounds, .. } | Self::Image { bounds, .. } | Self::Shape { bounds, .. } => {
                *bounds = clamped
            }
        }
    }

    pub fn normalized(self) -> Self {
        match self {
            Self::Text {
                id,
                bounds,
                text,
                style,
                box_style,
            } => Self::Text {
                id,
                bounds: bounds.clamped(),
                text,
                style: style.clamped_for(&BODY_SIZE),
                box_style: box_style.clamped_for(&BODY_SIZE),
            },
            Self::Image {
                id,
                bounds,
                media,
                fit,
                opacity,
            } => Self::Image {
                id,
                bounds: bounds.clamped(),
                media,
                fit,
                opacity: if opacity.is_finite() {
                    opacity.clamp(0.0, 1.0)
                } else {
                    1.0
                },
            },
            Self::Shape {
                id,
                bounds,
                kind,
                box_style,
            } => Self::Shape {
                id,
                bounds: bounds.clamped(),
                kind,
                box_style: box_style.clamped_for(&BODY_SIZE),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PresentationSlide {
    pub label: Option<Box<str>>,
    pub background: Option<BackgroundMedia>,
    pub background_color: Option<Rgb>,
    pub elements: Vec<SlideElement>,
    pub full_media: Option<MediaRef>,
}

impl PresentationSlide {
    pub fn next_element_id(&self) -> u32 {
        self.elements
            .iter()
            .map(SlideElement::id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    pub fn element_index(&self, id: u32) -> Option<usize> {
        self.elements.iter().position(|el| el.id() == id)
    }

    pub fn reorder_element(&mut self, id: u32, action: ZOrderAction) -> bool {
        let Some(index) = self.element_index(id) else {
            return false;
        };
        let len = self.elements.len();
        let target = match action {
            ZOrderAction::BringForward => (index + 1).min(len.saturating_sub(1)),
            ZOrderAction::SendBackward => index.saturating_sub(1),
            ZOrderAction::BringToFront => len.saturating_sub(1),
            ZOrderAction::SendToBack => 0,
        };
        if target == index {
            return false;
        }
        let element = self.elements.remove(index);
        self.elements.insert(target, element);
        true
    }

    pub fn normalized(self) -> Self {
        Self {
            label: self
                .label
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(Box::from),
            background: self.background,
            background_color: self.background_color.map(Rgb::clamped),
            elements: self
                .elements
                .into_iter()
                .map(SlideElement::normalized)
                .collect(),
            full_media: self.full_media,
        }
    }

    pub fn shared_elements(&self) -> Option<Arc<[SlideElement]>> {
        (!self.elements.is_empty()).then(|| Arc::from(self.elements.as_slice()))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PresentationDoc {
    title: Box<str>,
    source: PresentationSource,
    slides: Vec<PresentationSlide>,
    format: Option<Box<SlideFormat>>,
}

impl PresentationDoc {
    pub fn new(title: &str, source: PresentationSource, slides: Vec<PresentationSlide>) -> Self {
        Self {
            title: title.trim().into(),
            source,
            slides: slides
                .into_iter()
                .map(PresentationSlide::normalized)
                .collect(),
            format: None,
        }
    }

    pub fn with_format(mut self, format: SlideFormat) -> Self {
        let clamped = format.clamped();
        self.format = (!clamped.is_default()).then(|| Box::new(clamped));
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn source(&self) -> PresentationSource {
        self.source
    }

    pub fn slides(&self) -> &[PresentationSlide] {
        &self.slides
    }

    pub fn format(&self) -> Option<&SlideFormat> {
        self.format.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{MediaExt, MediaHash, MediaKind};

    fn sample_text(id: u32, text: &str) -> SlideElement {
        SlideElement::Text {
            id,
            bounds: SlideBox::new(0.1, 0.1, 0.5, 0.2),
            text: text.into(),
            style: TextFormat::default(),
            box_style: BoxFormat::default(),
        }
    }

    #[test]
    fn presentation_source_round_trips() {
        for source in [
            PresentationSource::Custom,
            PresentationSource::Pdf,
            PresentationSource::Pptx,
        ] {
            assert_eq!(PresentationSource::parse(source.as_str()), Some(source));
        }
        assert_eq!(PresentationSource::parse("unknown"), None);
    }

    #[test]
    fn reorder_element_moves_in_z_order() {
        let mut slide = PresentationSlide {
            elements: vec![
                sample_text(1, "back"),
                sample_text(2, "mid"),
                sample_text(3, "front"),
            ],
            ..PresentationSlide::default()
        };

        assert!(slide.reorder_element(1, ZOrderAction::BringForward));
        assert_eq!(
            slide
                .elements
                .iter()
                .map(SlideElement::id)
                .collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert!(slide.reorder_element(1, ZOrderAction::BringToFront));
        assert_eq!(
            slide
                .elements
                .iter()
                .map(SlideElement::id)
                .collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert!(slide.reorder_element(1, ZOrderAction::SendToBack));
        assert_eq!(
            slide
                .elements
                .iter()
                .map(SlideElement::id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(!slide.reorder_element(1, ZOrderAction::SendBackward));
        assert!(!slide.reorder_element(99, ZOrderAction::BringForward));
    }

    #[test]
    fn image_opacity_and_bounds_are_clamped() {
        let media = MediaRef {
            sha256: MediaHash::parse(&"a".repeat(64)).unwrap(),
            ext: MediaExt::parse("png").unwrap(),
            title: Arc::from("img"),
            kind: MediaKind::Image,
            width: Some(100),
            height: Some(100),
            duration_ms: None,
        };
        let element = SlideElement::Image {
            id: 1,
            bounds: SlideBox::new(-1.0, 2.0, 0.01, 3.0),
            media,
            fit: MediaFit::Contain,
            opacity: 2.5,
        }
        .normalized();

        match element {
            SlideElement::Image {
                opacity, bounds, ..
            } => {
                assert_eq!(opacity, 1.0);
                assert!(bounds.x >= 0.0 && bounds.y >= 0.0);
                assert!(bounds.x + bounds.width <= 1.0);
                assert!(bounds.y + bounds.height <= 1.0);
            }
            _ => unreachable!(),
        }
    }
}
