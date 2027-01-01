use sdw_core::format::{BoxFill, TextSize};
use sdw_core::theme::{FontWeight, Rgb, TextAlign};
use sdw_core::{
    MediaExt, MediaFit, MediaHash, MediaKind, MediaRef, PresentationDoc, PresentationSlide,
    PresentationSource, ShapeKind, SlideBox, SlideElement, ZOrderAction,
};
use sdw_library::PresentationId;

use super::{Action, Message, PresentationEditor};

fn sample_doc() -> PresentationDoc {
    PresentationDoc::new(
        "Announcements",
        PresentationSource::Custom,
        vec![PresentationSlide {
            label: Some("Intro".into()),
            elements: vec![
                SlideElement::Text {
                    id: 1,
                    bounds: SlideBox::new(0.1, 0.2, 0.8, 0.2),
                    text: "Welcome".into(),
                    style: Default::default(),
                    box_style: Default::default(),
                },
                SlideElement::Shape {
                    id: 2,
                    bounds: SlideBox::new(0.2, 0.5, 0.6, 0.2),
                    kind: ShapeKind::Rectangle,
                    box_style: Default::default(),
                },
            ],
            ..PresentationSlide::default()
        }],
    )
}

#[test]
fn new_deck_starts_clean_and_blocks_empty_title_save() {
    let mut editor = PresentationEditor::new_deck();
    assert!(!editor.has_changes());
    assert_eq!(editor.update(Message::Dismiss), Action::Close);

    assert_eq!(editor.update(Message::Save), Action::None);
    assert!(editor.error.is_some());

    editor.update(Message::TitleChanged("Sunday".into()));
    assert!(editor.has_changes());
    assert_eq!(editor.update(Message::Dismiss), Action::None);

    let action = editor.update(Message::Save);
    assert!(matches!(
        action,
        Action::Save {
            origin: None,
            close: true,
            ..
        }
    ));
}

#[test]
fn slide_crud_reorder_and_undo_redo_work() {
    let mut editor = PresentationEditor::edit(PresentationId(7), sample_doc());
    assert_eq!(editor.slides.len(), 1);

    editor.update(Message::AddSlide);
    assert_eq!(editor.slides.len(), 2);
    assert_eq!(editor.selected, 1);

    editor.update(Message::SlideLabelChanged("Offerings".into()));
    assert_eq!(editor.slides[1].label.as_deref(), Some("Offerings"));

    editor.update(Message::MoveSlideUp);
    assert_eq!(editor.selected, 0);
    assert_eq!(editor.slides[0].label.as_deref(), Some("Offerings"));

    editor.update(Message::MoveSlideDown);
    assert_eq!(editor.selected, 1);

    editor.update(Message::DuplicateSlide);
    assert_eq!(editor.slides.len(), 3);

    editor.update(Message::DeleteSlide);
    assert_eq!(editor.slides.len(), 2);

    editor.update(Message::Undo);
    assert_eq!(editor.slides.len(), 3);

    editor.update(Message::Redo);
    assert_eq!(editor.slides.len(), 2);
}

#[test]
fn element_crud_zorder_and_formatting_update_doc() {
    let mut editor = PresentationEditor::edit(PresentationId(3), sample_doc());
    assert_eq!(editor.selected_element, Some(1));

    editor.update(Message::ReorderElement(ZOrderAction::BringToFront));
    assert_eq!(editor.slides[0].elements[1].id(), 1);

    editor.update(Message::TextSizeDelta(8.0));
    editor.update(Message::ToggleBold);
    editor.update(Message::ToggleItalic);
    editor.update(Message::ToggleUnderline);
    editor.update(Message::SetAlign(TextAlign::Left));
    editor.update(Message::TextColorChanged("#FACC15".into()));
    editor.update(Message::FillHexChanged("#112233".into()));
    editor.update(Message::FillOpacityChanged(0.5));
    editor.update(Message::BorderHexChanged("#FFFFFF".into()));
    editor.update(Message::BorderWidthChanged(4.0));
    editor.update(Message::CornerRadiusChanged(12.0));

    let el = editor.slides[0]
        .elements
        .iter()
        .find(|el| el.id() == 1)
        .unwrap();
    let SlideElement::Text {
        style, box_style, ..
    } = el
    else {
        panic!("expected text element");
    };
    assert_eq!(style.font_size, Some(TextSize::Fixed(72.0)));
    assert_eq!(style.font_weight, Some(FontWeight::Bold));
    assert!(style.italic);
    assert!(style.underline);
    assert_eq!(style.align_x, Some(TextAlign::Left));
    assert_eq!(style.color, Rgb::from_hex("#FACC15"));
    assert_eq!(
        box_style.fill,
        Some(BoxFill::Solid {
            color: Rgb::from_hex("#112233").unwrap(),
            opacity: 0.5,
        })
    );
    assert_eq!(box_style.border.unwrap().width, 4.0);
    assert_eq!(box_style.border.unwrap().radius, 12.0);

    editor.update(Message::AddShape(ShapeKind::Ellipse));
    assert_eq!(editor.slides[0].elements.len(), 3);
    editor.update(Message::ShapeKindSelected(ShapeKind::Line));
    editor.update(Message::DuplicateElement);
    assert_eq!(editor.slides[0].elements.len(), 4);
    editor.update(Message::DeleteElement);
    assert_eq!(editor.slides[0].elements.len(), 3);
}

#[test]
fn background_hex_validation_and_image_element_controls() {
    let image_doc = PresentationDoc::new(
        "Photo Deck",
        PresentationSource::Pptx,
        vec![PresentationSlide {
            label: Some("Photo".into()),
            elements: vec![SlideElement::Image {
                id: 1,
                bounds: SlideBox::new(0.0, 0.0, 1.0, 1.0),
                media: MediaRef {
                    sha256: MediaHash::parse(&"a".repeat(64)).unwrap(),
                    kind: MediaKind::Image,
                    ext: MediaExt::parse("png").unwrap(),
                    title: "bg".into(),
                    width: None,
                    height: None,
                    duration_ms: None,
                },
                fit: MediaFit::Contain,
                opacity: 1.0,
            }],
            ..PresentationSlide::default()
        }],
    );
    let mut editor = PresentationEditor::edit(PresentationId(9), image_doc);
    editor.update(Message::BackgroundHexChanged("not-a-hex".into()));
    assert!(editor.bg_hex_invalid);
    assert_eq!(editor.slides[0].background_color, None);

    editor.update(Message::BackgroundHexChanged("#102030".into()));
    assert!(!editor.bg_hex_invalid);
    assert_eq!(editor.slides[0].background_color, Rgb::from_hex("#102030"));

    editor.update(Message::ClearBackground);
    assert_eq!(editor.slides[0].background_color, None);

    editor.update(Message::ImageFitSelected(MediaFit::Cover));
    editor.update(Message::ImageOpacityChanged(0.6));
    let SlideElement::Image { fit, opacity, .. } = &editor.slides[0].elements[0] else {
        panic!("expected image element");
    };
    assert_eq!(*fit, MediaFit::Cover);
    assert!((*opacity - 0.6).abs() < 1e-5);
}

#[test]
fn delete_requires_confirmation_and_esc_cancels_it_first() {
    let mut editor = PresentationEditor::edit(PresentationId(42), sample_doc());
    editor.update(Message::Delete);
    assert!(editor.confirm_delete);
    assert_eq!(editor.update(Message::Dismiss), Action::None);
    assert!(!editor.confirm_delete);

    editor.update(Message::Delete);
    assert_eq!(
        editor.update(Message::DeleteConfirmed),
        Action::Delete(PresentationId(42))
    );
}
