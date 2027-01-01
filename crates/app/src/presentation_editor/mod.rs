mod canvas;
mod view;

#[cfg(test)]
mod tests;

use iced::widget::text_editor;
use sdw_core::format::{BoxBorder, BoxFill, BoxFormat, TextFormat, TextSize};
use sdw_core::slide::SlideDeck;
use sdw_core::theme::{BODY_SIZE, FontWeight, Rgb, TextAlign};
use sdw_core::{
    MediaFit, PresentationDoc, PresentationSlide, PresentationSource, ShapeKind, SlideBox,
    SlideElement, ZOrderAction, compile,
};
use sdw_library::PresentationId;

use crate::i18n::{count, fill, t};

pub const TITLE_INPUT: &str = "pres-editor-title";
pub const LABEL_INPUT: &str = "pres-editor-slide-label";
pub const INLINE_TEXT_INPUT: &str = "pres-editor-inline-text";
pub const BG_HEX_INPUT: &str = "pres-editor-bg-hex";
pub const TEXT_COLOR_INPUT: &str = "pres-editor-text-color";
pub const FILL_HEX_INPUT: &str = "pres-editor-fill-hex";
pub const BORDER_HEX_INPUT: &str = "pres-editor-border-hex";

const MAX_HISTORY: usize = 100;
const MIN_MODAL_W: f32 = 720.0;
const MAX_MODAL_W: f32 = 1040.0;
const MIN_MODAL_H: f32 = 500.0;
const MAX_MODAL_H: f32 = 680.0;
const DEFAULT_SIDEBAR_W: f32 = 210.0;
const MIN_SIDEBAR_W: f32 = 160.0;
const MAX_SIDEBAR_W: f32 = 340.0;
const INSPECTOR_W: f32 = 260.0;
const MIN_ZOOM: f32 = 0.12;
const MAX_ZOOM: f32 = 1.50;
const DEFAULT_ZOOM: f32 = 0.50;
const STAGE_PADDING: f32 = 16.0;
const CHROME_HEIGHT: f32 = 150.0;

#[derive(Debug, Clone)]
pub enum Message {
    TitleChanged(String),
    SidebarResized(f32),
    SlideSelected(usize),
    SlideLabelChanged(String),
    AddSlide,
    DuplicateSlide,
    DeleteSlide,
    MoveSlideUp,
    MoveSlideDown,
    BackgroundHexChanged(String),
    ClearBackground,
    ElementSelected(Option<u32>),
    EditStarted(u32),
    FinishInlineEdit,
    InlineTextEdited(text_editor::Action),
    ElementBoundsChanged(u32, SlideBox),
    ElementBoundsCommitted,
    AddText,
    AddShape(ShapeKind),
    DuplicateElement,
    DeleteElement,
    ReorderElement(ZOrderAction),
    TextSizeDelta(f32),
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    SetAlign(TextAlign),
    TextColorChanged(String),
    FillHexChanged(String),
    ClearFill,
    FillOpacityChanged(f32),
    BorderHexChanged(String),
    ClearBorder,
    BorderWidthChanged(f32),
    CornerRadiusChanged(f32),
    ShapeKindSelected(ShapeKind),
    ImageFitSelected(MediaFit),
    ImageOpacityChanged(f32),
    ZoomChanged(f32),
    ToggleZoomFit,
    Undo,
    Redo,
    Apply,
    Save,
    Delete,
    DeleteConfirmed,
    DeleteCancelled,
    Cancel,
    Dismiss,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    None,
    Focus(&'static str),
    Save {
        origin: Option<PresentationId>,
        doc: PresentationDoc,
        close: bool,
    },
    Delete(PresentationId),
    Close,
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    title: String,
    slides: Vec<PresentationSlide>,
    selected: usize,
    selected_element: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditGroup {
    Title,
    SlideLabel(usize),
    ElementText(usize, u32),
    BgHex(usize),
    TextColor(usize, u32),
    FillHex(usize, u32),
    BorderHex(usize, u32),
    Slider(usize, u32),
}

#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    active_group: Option<EditGroup>,
}

impl History {
    fn push(&mut self, snapshot: Snapshot) {
        self.active_group = None;
        self.push_raw(snapshot);
    }

    fn begin_group(&mut self, group: EditGroup, before: Snapshot) {
        if self.active_group == Some(group) && !self.undo.is_empty() {
            return;
        }
        self.push_raw(before);
        self.active_group = Some(group);
    }

    fn break_group(&mut self) {
        self.active_group = None;
    }

    fn push_raw(&mut self, snapshot: Snapshot) {
        if self.undo.last().is_some_and(|last| *last == snapshot) {
            return;
        }
        if self.undo.len() >= MAX_HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(snapshot);
        self.redo.clear();
    }

    fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.active_group = None;
        let prev = self.undo.pop()?;
        self.redo.push(current);
        Some(prev)
    }

    fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        self.active_group = None;
        let next = self.redo.pop()?;
        self.undo.push(current);
        Some(next)
    }

    fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

pub struct PresentationEditor {
    origin: Option<PresentationId>,
    original: PresentationDoc,
    title: String,
    source: PresentationSource,
    slides: Vec<PresentationSlide>,
    selected: usize,
    selected_element: Option<u32>,
    editing_text: Option<u32>,
    inline_text: text_editor::Content,
    bg_hex: String,
    bg_hex_invalid: bool,
    text_color_hex: String,
    text_color_invalid: bool,
    fill_hex: String,
    fill_hex_invalid: bool,
    border_hex: String,
    border_hex_invalid: bool,
    bounds_label: Box<str>,
    size_label: Box<str>,
    sidebar_width: f32,
    zoom: f32,
    zoom_fit: bool,
    zoom_label: Box<str>,
    deck: SlideDeck,
    summary: Box<str>,
    history: History,
    pending_drag_snapshot: Option<Snapshot>,
    confirm_delete: bool,
    confirm: Box<str>,
    busy: bool,
    deleting: bool,
    error: Option<Box<str>>,
    notice: Option<Box<str>>,
}

impl PresentationEditor {
    pub fn new_deck() -> Self {
        let slide = PresentationSlide {
            label: Some("Slide 1".into()),
            elements: vec![SlideElement::Text {
                id: 1,
                bounds: SlideBox::new(0.1, 0.35, 0.8, 0.3),
                text: t().pres_editor.default_text.into(),
                style: TextFormat {
                    align_x: Some(TextAlign::Center),
                    ..TextFormat::default()
                },
                box_style: BoxFormat::default(),
            }],
            ..PresentationSlide::default()
        };
        let doc = PresentationDoc::new("", PresentationSource::Custom, vec![slide]);
        Self::from_doc(None, doc)
    }

    pub fn edit(id: PresentationId, doc: PresentationDoc) -> Self {
        Self::from_doc(Some(id), doc)
    }

    fn from_doc(origin: Option<PresentationId>, doc: PresentationDoc) -> Self {
        let mut slides = doc.slides().to_vec();
        if slides.is_empty() {
            slides.push(PresentationSlide {
                label: Some("Slide 1".into()),
                ..PresentationSlide::default()
            });
        }
        let selected_element = slides[0].elements.first().map(SlideElement::id);
        let deck = compile::presentation(&doc);
        let mut editor = Self {
            origin,
            original: doc.clone(),
            title: doc.title().to_owned(),
            source: doc.source(),
            slides,
            selected: 0,
            selected_element,
            editing_text: None,
            inline_text: text_editor::Content::new(),
            bg_hex: String::new(),
            bg_hex_invalid: false,
            text_color_hex: String::new(),
            text_color_invalid: false,
            fill_hex: String::new(),
            fill_hex_invalid: false,
            border_hex: String::new(),
            border_hex_invalid: false,
            bounds_label: Box::default(),
            size_label: Box::default(),
            sidebar_width: DEFAULT_SIDEBAR_W,
            zoom: DEFAULT_ZOOM,
            zoom_fit: true,
            zoom_label: Box::default(),
            deck,
            summary: Box::default(),
            history: History::default(),
            pending_drag_snapshot: None,
            confirm_delete: false,
            confirm: Box::default(),
            busy: false,
            deleting: false,
            error: None,
            notice: None,
        };
        editor.sync_inline_text();
        editor.sync_inspector();
        editor.update_zoom_label(DEFAULT_ZOOM);
        editor.recompile();
        editor
    }

    pub fn name(&self) -> &str {
        self.original.title()
    }

    pub fn mark_applied(&mut self, id: PresentationId, doc: &PresentationDoc) {
        self.origin = Some(id);
        self.original = doc.clone();
        self.busy = false;
        self.deleting = false;
        self.error = None;
        self.notice = Some(t().editor.changes_saved.into());
    }

    pub fn fail(&mut self, error: Box<str>) {
        self.error = Some(if self.deleting {
            error
        } else {
            fill(
                t().editor.save_failed,
                &[("error", &error.trim_end_matches('.'))],
            )
            .into_boxed_str()
        });
        self.busy = false;
        self.deleting = false;
        self.confirm_delete = false;
    }

    pub fn update(&mut self, message: Message) -> Action {
        match message {
            Message::TitleChanged(title) => {
                if title != self.title {
                    self.history.begin_group(EditGroup::Title, self.snapshot());
                    self.title = title;
                    self.notice = None;
                    self.error = None;
                    self.recompile();
                }
            }
            Message::SidebarResized(width) => {
                self.sidebar_width = width.clamp(MIN_SIDEBAR_W, MAX_SIDEBAR_W);
            }
            Message::SlideSelected(index) => {
                if index < self.slides.len() {
                    self.history.break_group();
                    self.selected = index;
                    self.editing_text = None;
                    self.selected_element =
                        self.slides[index].elements.first().map(SlideElement::id);
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                }
            }
            Message::SlideLabelChanged(next) => {
                if let Some(slide) = self.slides.get(self.selected) {
                    let trimmed = next.trim();
                    let label = (!trimmed.is_empty()).then(|| Box::<str>::from(trimmed));
                    if slide.label != label {
                        let before = self.snapshot();
                        self.history
                            .begin_group(EditGroup::SlideLabel(self.selected), before);
                        self.slides[self.selected].label = label;
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::AddSlide => {
                self.push_history();
                let insert_at = (self.selected + 1).min(self.slides.len());
                self.slides.insert(
                    insert_at,
                    PresentationSlide {
                        label: Some(format!("Slide {}", insert_at + 1).into()),
                        ..PresentationSlide::default()
                    },
                );
                self.selected = insert_at;
                self.selected_element = None;
                self.editing_text = None;
                self.notice = None;
                self.sync_inline_text();
                self.sync_inspector();
                self.recompile();
            }
            Message::DuplicateSlide => {
                if let Some(copy) = self.slides.get(self.selected).cloned() {
                    self.push_history();
                    let insert_at = self.selected + 1;
                    self.slides.insert(insert_at, copy);
                    self.selected = insert_at;
                    self.selected_element = self.slides[insert_at]
                        .elements
                        .first()
                        .map(SlideElement::id);
                    self.editing_text = None;
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::DeleteSlide => {
                if self.slides.len() > 1 && self.selected < self.slides.len() {
                    self.push_history();
                    self.slides.remove(self.selected);
                    self.selected = self.selected.min(self.slides.len().saturating_sub(1));
                    self.selected_element = self.slides[self.selected]
                        .elements
                        .first()
                        .map(SlideElement::id);
                    self.editing_text = None;
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::MoveSlideUp => {
                if self.selected > 0 && self.selected < self.slides.len() {
                    self.push_history();
                    self.slides.swap(self.selected, self.selected - 1);
                    self.selected -= 1;
                    self.editing_text = None;
                    self.notice = None;
                    self.recompile();
                }
            }
            Message::MoveSlideDown => {
                if self.selected + 1 < self.slides.len() {
                    self.push_history();
                    self.slides.swap(self.selected, self.selected + 1);
                    self.selected += 1;
                    self.editing_text = None;
                    self.notice = None;
                    self.recompile();
                }
            }
            Message::BackgroundHexChanged(input) => {
                self.bg_hex = input.clone();
                let trimmed = input.trim();
                if trimmed.is_empty() {
                    self.bg_hex_invalid = false;
                    if let Some(slide) = self.slides.get(self.selected)
                        && slide.background_color.is_some()
                    {
                        let before = self.snapshot();
                        self.history
                            .begin_group(EditGroup::BgHex(self.selected), before);
                        self.slides[self.selected].background_color = None;
                        self.notice = None;
                        self.recompile();
                    }
                } else if let Some(rgb) = Rgb::from_hex(trimmed) {
                    self.bg_hex_invalid = false;
                    if let Some(slide) = self.slides.get(self.selected)
                        && slide.background_color != Some(rgb)
                    {
                        let before = self.snapshot();
                        self.history
                            .begin_group(EditGroup::BgHex(self.selected), before);
                        self.slides[self.selected].background_color = Some(rgb);
                        self.notice = None;
                        self.recompile();
                    }
                } else {
                    self.bg_hex_invalid = true;
                }
            }
            Message::ClearBackground => {
                if let Some(slide) = self.slides.get(self.selected)
                    && (slide.background_color.is_some() || !self.bg_hex.is_empty())
                {
                    if slide.background_color.is_some() {
                        self.push_history();
                        self.slides[self.selected].background_color = None;
                        self.recompile();
                    }
                    self.bg_hex.clear();
                    self.bg_hex_invalid = false;
                    self.notice = None;
                }
            }
            Message::ElementSelected(id) => {
                if self.editing_text != id {
                    self.editing_text = None;
                    self.history.break_group();
                }
                self.selected_element = id;
                self.sync_inline_text();
                self.sync_inspector();
            }
            Message::EditStarted(id) => {
                let is_text = self.slides.get(self.selected).is_some_and(|slide| {
                    slide.elements.iter().any(
                        |el| matches!(el, SlideElement::Text { id: el_id, .. } if *el_id == id),
                    )
                });
                if !is_text {
                    return Action::None;
                }
                self.history.break_group();
                self.selected_element = Some(id);
                self.editing_text = Some(id);
                self.sync_inline_text();
                self.sync_inspector();
                return Action::Focus(INLINE_TEXT_INPUT);
            }
            Message::FinishInlineEdit => {
                self.editing_text = None;
                self.history.break_group();
            }
            Message::InlineTextEdited(action) => {
                let is_edit = action.is_edit();
                self.inline_text.perform(action);
                if is_edit && let Some(id) = self.selected_element {
                    let next_text = self.inline_text.text().into_boxed_str();
                    let changed = self
                        .slides
                        .get(self.selected)
                        .and_then(|slide| slide.elements.iter().find(|el| el.id() == id))
                        .is_some_and(|el| {
                            matches!(el, SlideElement::Text { text, .. } if *text != next_text)
                        });
                    if changed {
                        let before = self.snapshot();
                        self.history
                            .begin_group(EditGroup::ElementText(self.selected, id), before);
                        if let Some(SlideElement::Text { text, .. }) = self.selected_element_mut() {
                            *text = next_text;
                        }
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ElementBoundsChanged(id, rect) => {
                if self.pending_drag_snapshot.is_none() {
                    self.pending_drag_snapshot = Some(self.snapshot());
                }
                if let Some(slide) = self.slides.get_mut(self.selected)
                    && let Some(el) = slide.elements.iter_mut().find(|el| el.id() == id)
                {
                    el.set_bounds(rect);
                    self.notice = None;
                    self.sync_bounds_label();
                    self.recompile();
                }
            }
            Message::ElementBoundsCommitted => {
                if let Some(snapshot) = self.pending_drag_snapshot.take() {
                    self.history.push(snapshot);
                }
            }
            Message::AddText => {
                if let Some(slide) = self.slides.get(self.selected) {
                    let id = slide.next_element_id();
                    let offset = ((slide.elements.len() % 5) as f32) * 0.03;
                    self.push_history();
                    self.slides[self.selected]
                        .elements
                        .push(SlideElement::Text {
                            id,
                            bounds: SlideBox::new(0.15 + offset, 0.35 + offset, 0.7, 0.2),
                            text: t().pres_editor.default_text.into(),
                            style: TextFormat {
                                align_x: Some(TextAlign::Center),
                                ..TextFormat::default()
                            },
                            box_style: BoxFormat::default(),
                        });
                    self.selected_element = Some(id);
                    self.editing_text = None;
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::AddShape(kind) => {
                if let Some(slide) = self.slides.get(self.selected) {
                    let id = slide.next_element_id();
                    let offset = ((slide.elements.len() % 5) as f32) * 0.03;
                    self.push_history();
                    let bounds = if kind == ShapeKind::Line {
                        SlideBox::new(0.2 + offset, 0.48 + offset, 0.6, 0.04)
                    } else {
                        SlideBox::new(0.3 + offset, 0.3 + offset, 0.4, 0.3)
                    };
                    self.slides[self.selected]
                        .elements
                        .push(SlideElement::Shape {
                            id,
                            bounds,
                            kind,
                            box_style: BoxFormat {
                                fill: Some(BoxFill::Solid {
                                    color: Rgb::from_rgb8(0x3B, 0x82, 0xF6),
                                    opacity: 0.85,
                                }),
                                border: Some(BoxBorder {
                                    width: 0.0,
                                    color: Rgb::from_rgb8(0xFF, 0xFF, 0xFF),
                                    radius: if kind == ShapeKind::RoundedRectangle {
                                        16.0
                                    } else {
                                        0.0
                                    },
                                }),
                                ..BoxFormat::default()
                            },
                        });
                    self.selected_element = Some(id);
                    self.editing_text = None;
                    self.notice = None;
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::DuplicateElement => {
                if let Some(id) = self.selected_element
                    && let Some(slide) = self.slides.get(self.selected)
                    && let Some(mut copy) = slide.elements.iter().find(|el| el.id() == id).cloned()
                {
                    let new_id = slide.next_element_id();
                    let b = copy.bounds();
                    copy.set_bounds(SlideBox::new(
                        (b.x + 0.03).min(1.0 - b.width),
                        (b.y + 0.03).min(1.0 - b.height),
                        b.width,
                        b.height,
                    ));
                    set_element_id(&mut copy, new_id);
                    self.push_history();
                    self.slides[self.selected].elements.push(copy);
                    self.selected_element = Some(new_id);
                    self.editing_text = None;
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::DeleteElement => {
                if let Some(id) = self.selected_element
                    && let Some(slide) = self.slides.get(self.selected)
                    && let Some(pos) = slide.element_index(id)
                {
                    self.push_history();
                    self.slides[self.selected].elements.remove(pos);
                    self.editing_text = None;
                    self.selected_element = self.slides[self.selected]
                        .elements
                        .last()
                        .map(SlideElement::id);
                    self.notice = None;
                    self.sync_inline_text();
                    self.sync_inspector();
                    self.recompile();
                }
            }
            Message::ReorderElement(action) => {
                if let Some(id) = self.selected_element
                    && self.selected < self.slides.len()
                {
                    let before = self.snapshot();
                    if self.slides[self.selected].reorder_element(id, action) {
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::TextSizeDelta(delta) => {
                if let Some(id) = self.selected_element {
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut() {
                        let current = match style.font_size {
                            Some(TextSize::Fixed(px)) => px,
                            _ => 64.0,
                        };
                        let next = (current + delta).clamp(*BODY_SIZE.start(), *BODY_SIZE.end());
                        style.font_size = Some(TextSize::Fixed(next));
                        self.history
                            .begin_group(EditGroup::Slider(self.selected, id), before);
                        self.notice = None;
                        self.sync_inspector();
                        self.recompile();
                    }
                }
            }
            Message::ToggleBold => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut() {
                        style.font_weight = match style.font_weight {
                            Some(FontWeight::Bold) => Some(FontWeight::Normal),
                            _ => Some(FontWeight::Bold),
                        };
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ToggleItalic => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut() {
                        style.italic = !style.italic;
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ToggleUnderline => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut() {
                        style.underline = !style.underline;
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::SetAlign(align) => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut() {
                        style.align_x = Some(align);
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::TextColorChanged(input) => {
                self.text_color_hex = input.clone();
                let trimmed = input.trim();
                let Some(id) = self.selected_element else {
                    return Action::None;
                };
                if trimmed.is_empty() {
                    self.text_color_invalid = false;
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut()
                        && style.color.is_some()
                    {
                        style.color = None;
                        self.history
                            .begin_group(EditGroup::TextColor(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else if let Some(rgb) = Rgb::from_hex(trimmed) {
                    self.text_color_invalid = false;
                    let before = self.snapshot();
                    if let Some(SlideElement::Text { style, .. }) = self.selected_element_mut()
                        && style.color != Some(rgb)
                    {
                        style.color = Some(rgb);
                        self.history
                            .begin_group(EditGroup::TextColor(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else {
                    self.text_color_invalid = true;
                }
            }
            Message::FillHexChanged(input) => {
                self.fill_hex = input.clone();
                let trimmed = input.trim();
                let Some(id) = self.selected_element else {
                    return Action::None;
                };
                if trimmed.is_empty() {
                    self.fill_hex_invalid = false;
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut()
                        && box_style.fill.is_some()
                    {
                        box_style.fill = Some(BoxFill::None);
                        self.history
                            .begin_group(EditGroup::FillHex(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else if let Some(rgb) = Rgb::from_hex(trimmed) {
                    self.fill_hex_invalid = false;
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        let opacity = match box_style.fill {
                            Some(BoxFill::Solid { opacity, .. }) => opacity,
                            _ => 0.85,
                        };
                        box_style.fill = Some(BoxFill::Solid {
                            color: rgb,
                            opacity,
                        });
                        self.history
                            .begin_group(EditGroup::FillHex(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else {
                    self.fill_hex_invalid = true;
                }
            }
            Message::ClearFill => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        box_style.fill = Some(BoxFill::None);
                        self.history.push(before);
                    }
                    self.fill_hex.clear();
                    self.fill_hex_invalid = false;
                    self.notice = None;
                    self.recompile();
                }
            }
            Message::FillOpacityChanged(opacity) => {
                if let Some(id) = self.selected_element {
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut()
                        && let Some(BoxFill::Solid { color, .. }) = box_style.fill
                    {
                        box_style.fill = Some(BoxFill::Solid {
                            color,
                            opacity: opacity.clamp(0.0, 1.0),
                        });
                        self.history
                            .begin_group(EditGroup::Slider(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::BorderHexChanged(input) => {
                self.border_hex = input.clone();
                let trimmed = input.trim();
                let Some(id) = self.selected_element else {
                    return Action::None;
                };
                if trimmed.is_empty() {
                    self.border_hex_invalid = false;
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut()
                        && box_style.border.is_some()
                    {
                        box_style.border = None;
                        self.history
                            .begin_group(EditGroup::BorderHex(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else if let Some(rgb) = Rgb::from_hex(trimmed) {
                    self.border_hex_invalid = false;
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        let mut border = box_style.border.unwrap_or_default();
                        border.color = rgb;
                        if border.width <= 0.0 {
                            border.width = 2.0;
                        }
                        box_style.border = Some(border);
                        self.history
                            .begin_group(EditGroup::BorderHex(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                } else {
                    self.border_hex_invalid = true;
                }
            }
            Message::ClearBorder => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        box_style.border = None;
                        self.history.push(before);
                    }
                    self.border_hex.clear();
                    self.border_hex_invalid = false;
                    self.notice = None;
                    self.recompile();
                }
            }
            Message::BorderWidthChanged(width) => {
                if let Some(id) = self.selected_element {
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        let mut border = box_style.border.unwrap_or_default();
                        border.width = width.clamp(0.0, 24.0);
                        box_style.border = Some(border);
                        self.history
                            .begin_group(EditGroup::Slider(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::CornerRadiusChanged(radius) => {
                if let Some(id) = self.selected_element {
                    let before = self.snapshot();
                    if let Some(box_style) = self.selected_box_style_mut() {
                        let mut border = box_style.border.unwrap_or_default();
                        border.radius = radius.clamp(0.0, 64.0);
                        box_style.border = Some(border);
                        self.history
                            .begin_group(EditGroup::Slider(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ShapeKindSelected(next_kind) => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Shape { kind, .. }) = self.selected_element_mut()
                        && *kind != next_kind
                    {
                        *kind = next_kind;
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ImageFitSelected(next_fit) => {
                if self.selected_element.is_some() {
                    let before = self.snapshot();
                    if let Some(SlideElement::Image { fit, .. }) = self.selected_element_mut()
                        && *fit != next_fit
                    {
                        *fit = next_fit;
                        self.history.push(before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ImageOpacityChanged(next_opacity) => {
                if let Some(id) = self.selected_element {
                    let before = self.snapshot();
                    if let Some(SlideElement::Image { opacity, .. }) = self.selected_element_mut() {
                        *opacity = next_opacity.clamp(0.0, 1.0);
                        self.history
                            .begin_group(EditGroup::Slider(self.selected, id), before);
                        self.notice = None;
                        self.recompile();
                    }
                }
            }
            Message::ZoomChanged(zoom) => {
                self.zoom_fit = false;
                self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
                self.update_zoom_label(self.zoom);
            }
            Message::ToggleZoomFit => {
                self.zoom_fit = !self.zoom_fit;
                if !self.zoom_fit {
                    self.update_zoom_label(self.zoom);
                }
            }
            Message::Undo => {
                if let Some(prev) = self.history.undo(self.snapshot()) {
                    self.restore(prev);
                }
            }
            Message::Redo => {
                if let Some(next) = self.history.redo(self.snapshot()) {
                    self.restore(next);
                }
            }
            Message::Apply => return self.save(false),
            Message::Save => return self.save(true),
            Message::Delete => {
                if self.origin.is_some() && !self.busy {
                    self.confirm_delete = true;
                    self.confirm = fill(
                        t().pres_editor.confirm_delete,
                        &[("title", &self.original.title())],
                    )
                    .into_boxed_str();
                }
            }
            Message::DeleteCancelled => self.confirm_delete = false,
            Message::DeleteConfirmed => {
                if let Some(id) = self.origin.filter(|_| self.confirm_delete && !self.busy) {
                    self.busy = true;
                    self.deleting = true;
                    self.error = None;
                    return Action::Delete(id);
                }
            }
            Message::Cancel => return Action::Close,
            Message::Dismiss if self.confirm_delete && !self.busy => {
                self.confirm_delete = false;
            }
            Message::Dismiss if self.editing_text.is_some() => {
                self.editing_text = None;
                self.history.break_group();
            }
            Message::Dismiss => {
                if !self.busy && !self.has_changes() {
                    return Action::Close;
                }
            }
        }
        Action::None
    }

    fn doc(&self) -> PresentationDoc {
        PresentationDoc::new(&self.title, self.source, self.slides.clone())
    }

    pub(crate) fn has_changes(&self) -> bool {
        if self.origin.is_none()
            && self.title.trim().is_empty()
            && self.slides == self.original.slides()
        {
            return false;
        }
        self.doc() != self.original
    }

    fn save(&mut self, close: bool) -> Action {
        if self.busy {
            return Action::None;
        }
        let doc = self.doc();
        if doc.title().is_empty() {
            self.error = Some(t().errors.empty_title.into());
            return Action::None;
        }
        self.busy = true;
        self.error = None;
        Action::Save {
            origin: self.origin,
            doc,
            close,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            title: self.title.clone(),
            slides: self.slides.clone(),
            selected: self.selected,
            selected_element: self.selected_element,
        }
    }

    fn push_history(&mut self) {
        self.history.push(self.snapshot());
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.title = snapshot.title;
        self.slides = snapshot.slides;
        self.selected = snapshot.selected.min(self.slides.len().saturating_sub(1));
        self.selected_element = snapshot.selected_element.filter(|id| {
            self.slides
                .get(self.selected)
                .is_some_and(|s| s.elements.iter().any(|el| el.id() == *id))
        });
        self.editing_text = None;
        self.notice = None;
        self.sync_inline_text();
        self.sync_inspector();
        self.recompile();
    }

    fn recompile(&mut self) {
        let doc = self.doc();
        self.deck = compile::presentation(&doc);
        self.selected = self.selected.min(self.slides.len().saturating_sub(1));
        self.summary = count(
            self.slides.len(),
            t().slides.count_one,
            t().slides.count_other,
        );
    }

    fn selected_element_ref(&self) -> Option<&SlideElement> {
        let id = self.selected_element?;
        self.slides
            .get(self.selected)?
            .elements
            .iter()
            .find(|el| el.id() == id)
    }

    fn selected_element_mut(&mut self) -> Option<&mut SlideElement> {
        let id = self.selected_element?;
        self.slides
            .get_mut(self.selected)?
            .elements
            .iter_mut()
            .find(|el| el.id() == id)
    }

    fn selected_box_style_mut(&mut self) -> Option<&mut BoxFormat> {
        match self.selected_element_mut()? {
            SlideElement::Text { box_style, .. } | SlideElement::Shape { box_style, .. } => {
                Some(box_style)
            }
            SlideElement::Image { .. } => None,
        }
    }

    fn sync_inline_text(&mut self) {
        let text = match self.selected_element_ref() {
            Some(SlideElement::Text { text, .. }) => text.as_ref(),
            _ => "",
        };
        self.inline_text = text_editor::Content::with_text(text);
    }

    fn sync_inspector(&mut self) {
        self.bg_hex = self
            .slides
            .get(self.selected)
            .and_then(|s| s.background_color)
            .map(Rgb::to_hex)
            .unwrap_or_default();
        self.bg_hex_invalid = false;

        self.text_color_hex.clear();
        self.text_color_invalid = false;
        self.fill_hex.clear();
        self.fill_hex_invalid = false;
        self.border_hex.clear();
        self.border_hex_invalid = false;
        self.size_label = Box::default();

        match self.selected_element_ref() {
            Some(SlideElement::Text {
                style, box_style, ..
            }) => {
                let text_color_hex = style.color.map(Rgb::to_hex).unwrap_or_default();
                let size_px = match style.font_size {
                    Some(TextSize::Fixed(px)) => px.round() as u16,
                    _ => 0,
                };
                let fill_hex = match box_style.fill {
                    Some(BoxFill::Solid { color, .. }) => color.to_hex(),
                    _ => String::new(),
                };
                let border_hex = box_style
                    .border
                    .map(|b| b.color.to_hex())
                    .unwrap_or_default();
                self.text_color_hex = text_color_hex;
                self.size_label = if size_px > 0 {
                    format!("{size_px} px").into_boxed_str()
                } else {
                    "Auto".into()
                };
                self.fill_hex = fill_hex;
                self.border_hex = border_hex;
            }
            Some(SlideElement::Shape { box_style, .. }) => {
                let fill_hex = match box_style.fill {
                    Some(BoxFill::Solid { color, .. }) => color.to_hex(),
                    _ => String::new(),
                };
                let border_hex = box_style
                    .border
                    .map(|b| b.color.to_hex())
                    .unwrap_or_default();
                self.fill_hex = fill_hex;
                self.border_hex = border_hex;
            }
            _ => {}
        }
        self.sync_bounds_label();
    }

    fn sync_bounds_label(&mut self) {
        self.bounds_label = match self.selected_element_ref() {
            Some(el) => {
                let b = el.bounds();
                format!(
                    "{}%, {}% · {}% × {}%",
                    (b.x * 100.0).round() as i32,
                    (b.y * 100.0).round() as i32,
                    (b.width * 100.0).round() as i32,
                    (b.height * 100.0).round() as i32,
                )
                .into_boxed_str()
            }
            None => Box::default(),
        };
    }

    fn update_zoom_label(&mut self, zoom: f32) {
        let pct = (zoom * 100.0).round() as u16;
        self.zoom_label = format!("{pct}%").into_boxed_str();
    }
}

fn set_element_id(element: &mut SlideElement, next_id: u32) {
    match element {
        SlideElement::Text { id, .. }
        | SlideElement::Image { id, .. }
        | SlideElement::Shape { id, .. } => *id = next_id,
    }
}
