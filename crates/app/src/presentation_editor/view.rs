use iced::widget::{
    Column, Space, button, center, column, container, row, scrollable, slider, text_editor,
    text_input,
};
use iced::{Center, Element, Fill, Padding, Size};
use sdw_core::format::BoxFill;
use sdw_core::labels::LabelSettings;
use sdw_core::theme::{CANVAS_WIDTH, FontWeight, SlideTheme, TextAlign};
use sdw_core::{MediaFit, ShapeKind, SlideElement, ZOrderAction};
use sdw_media::ImageTier;

use super::canvas::{ElementCanvas, ElementItem};
use super::{
    BG_HEX_INPUT, BORDER_HEX_INPUT, CHROME_HEIGHT, DEFAULT_SIDEBAR_W, FILL_HEX_INPUT,
    INLINE_TEXT_INPUT, INSPECTOR_W, LABEL_INPUT, MAX_MODAL_H, MAX_MODAL_W, MAX_ZOOM, MIN_MODAL_H,
    MIN_MODAL_W, MIN_ZOOM, Message, PresentationEditor, STAGE_PADDING, TEXT_COLOR_INPUT,
    TITLE_INPUT,
};
use crate::editor::inline_editor::AlignedEditor;
use crate::i18n::t;
use crate::icon;
use crate::panes::{Card, label_rule, slide_card};
use crate::render::slide::{self, ElementImageLookup};
use crate::style::{self, Tone};
use crate::ui::{self, action, hint, label};

const SIDEBAR_PAD: f32 = 10.0;

impl PresentationEditor {
    pub fn view<'a>(
        &'a self,
        theme: &'a SlideTheme,
        labels: &'a LabelSettings,
        images: &'a dyn ElementImageLookup,
        window_width: f32,
        window_height: f32,
    ) -> Element<'a, Message> {
        let modal_w = (window_width - 80.0).clamp(MIN_MODAL_W, MAX_MODAL_W);
        let modal_h = (window_height - 80.0).clamp(MIN_MODAL_H, MAX_MODAL_H);

        let body = row![
            self.sidebar(theme, labels),
            crate::splitter::vertical(self.sidebar_width, Message::SidebarResized)
                .on_reset(Message::SidebarResized(DEFAULT_SIDEBAR_W))
                .leading_background(style::SURFACE),
            self.stage_pane(theme, images, modal_w, modal_h),
            container(Space::new())
                .width(1)
                .height(Fill)
                .style(style::fill(style::BORDER)),
            self.inspector(),
        ]
        .height(Fill);

        ui::sheet(
            column![
                self.top_bar(),
                ui::hrule(style::BORDER),
                body,
                ui::sheet_footer(self.footer()),
            ]
            .height(Fill),
            modal_w,
            modal_h,
        )
    }

    fn top_bar(&self) -> Element<'_, Message> {
        let heading = if self.origin.is_some() {
            t().pres_editor.edit_title
        } else {
            t().pres_editor.new_title
        };

        let title_input = text_input(t().pres_editor.title_placeholder, &self.title)
            .id(TITLE_INPUT)
            .on_input(Message::TitleChanged)
            .on_submit(Message::Save)
            .size(13)
            .padding([5, 8])
            .width(220)
            .style(style::field);

        container(
            row![
                label(heading, 13.5, style::SEMIBOLD, style::TEXT),
                ui::vrule(18.0),
                title_input,
                ui::vrule(18.0),
                hint(
                    ui::icon_button(
                        icon::ROTATE_CCW,
                        style::TEXT_2,
                        28.0,
                        (self.history.can_undo() && !self.busy).then_some(Message::Undo),
                    ),
                    t().editor.undo,
                ),
                hint(
                    ui::icon_button(
                        icon::REFRESH_CW,
                        style::TEXT_2,
                        28.0,
                        (self.history.can_redo() && !self.busy).then_some(Message::Redo),
                    ),
                    t().editor.redo,
                ),
                ui::vrule(18.0),
                action(
                    Tone::Secondary,
                    Some(icon::PLUS),
                    t().pres_editor.add_text,
                    None,
                    (!self.busy).then_some(Message::AddText),
                )
                .height(28),
                action(
                    Tone::Secondary,
                    Some(icon::SQUARE),
                    t().pres_editor.add_shape,
                    None,
                    (!self.busy).then_some(Message::AddShape(ShapeKind::RoundedRectangle)),
                )
                .height(28),
                Space::new().width(Fill),
                ui::kbd("Esc", 20.0, 11.0, true),
                ui::icon_button(icon::X, style::TEXT_2, 28.0, Some(Message::Cancel)),
            ]
            .spacing(6)
            .align_y(Center),
        )
        .padding(Padding {
            top: 8.0,
            right: 12.0,
            bottom: 8.0,
            left: 14.0,
        })
        .width(Fill)
        .into()
    }

    fn sidebar<'a>(
        &'a self,
        theme: &'a SlideTheme,
        labels: &'a LabelSettings,
    ) -> Element<'a, Message> {
        let current_label = self
            .slides
            .get(self.selected)
            .and_then(|slide| slide.label.as_deref())
            .unwrap_or("");

        let label_bar = row![
            label(
                t().pres_editor.slide_label,
                11.0,
                style::MEDIUM,
                style::TEXT_3,
            ),
            text_input(t().pres_editor.slide_label_placeholder, current_label)
                .id(LABEL_INPUT)
                .on_input_maybe((!self.busy).then_some(Message::SlideLabelChanged))
                .on_submit(Message::FinishInlineEdit)
                .size(12)
                .padding([4, 8])
                .style(style::field),
        ]
        .spacing(8)
        .padding([8.0, SIDEBAR_PAD])
        .align_y(Center);

        let card_width = (self.sidebar_width - SIDEBAR_PAD * 2.0 - ui::SCROLL_GUTTER).max(110.0);
        let cards = self.deck.slides.iter().enumerate().fold(
            Column::new().spacing(10).padding(Padding {
                top: 10.0,
                right: SIDEBAR_PAD - ui::SCROLL_GUTTER,
                bottom: 10.0,
                left: SIDEBAR_PAD,
            }),
            |col, (index, item)| {
                col.push(slide_card(
                    Card {
                        slide: item,
                        label_rule: label_rule(&self.deck, index, labels),
                        theme,
                        number: ui::number(index + 1),
                        width: card_width,
                        is_selected: self.selected == index,
                        is_live: false,
                        compact: true,
                    },
                    Message::SlideSelected(index),
                ))
            },
        );

        let count = self.slides.len();
        let can_up = self.selected > 0 && !self.busy;
        let can_down = self.selected + 1 < count && !self.busy;
        let can_delete = count > 1 && !self.busy;

        let bottom = row![
            hint(
                ui::icon_button(
                    icon::PLUS,
                    style::TEXT,
                    28.0,
                    (!self.busy).then_some(Message::AddSlide),
                ),
                t().editor.add_slide,
            ),
            Space::new().width(Fill),
            hint(
                ui::icon_button(
                    icon::FILE_PLUS,
                    style::TEXT_2,
                    28.0,
                    (!self.busy).then_some(Message::DuplicateSlide),
                ),
                t().editor.duplicate_slide,
            ),
            hint(
                ui::icon_button(
                    icon::ARROW_LEFT,
                    style::TEXT_2,
                    28.0,
                    can_up.then_some(Message::MoveSlideUp),
                ),
                t().editor.move_up,
            ),
            hint(
                ui::icon_button(
                    icon::ARROW_RIGHT,
                    style::TEXT_2,
                    28.0,
                    can_down.then_some(Message::MoveSlideDown),
                ),
                t().editor.move_down,
            ),
            hint(
                ui::icon_button(
                    icon::TRASH_2,
                    style::LIVE,
                    28.0,
                    can_delete.then_some(Message::DeleteSlide),
                ),
                t().editor.delete_slide,
            ),
        ]
        .spacing(2)
        .padding([6, 8])
        .align_y(Center);

        container(
            column![
                row![
                    label(t().editor.slides, 11.0, style::SEMIBOLD, style::TEXT_3).width(Fill),
                    label(&self.summary, 11.0, style::INTER, style::TEXT_3),
                ]
                .padding(Padding::from([10.0, SIDEBAR_PAD]))
                .align_y(Center),
                ui::hrule(style::BORDER),
                label_bar,
                ui::hrule(style::BORDER),
                container(ui::scroll(cards)).height(Fill).width(Fill),
                ui::hrule(style::BORDER),
                bottom,
            ]
            .height(Fill),
        )
        .width(self.sidebar_width)
        .height(Fill)
        .style(style::fill(style::SURFACE))
        .into()
    }

    fn fit_scale(&self, theme: &SlideTheme, modal_w: f32, modal_h: f32) -> f32 {
        let avail_w = (modal_w
            - self.sidebar_width
            - crate::splitter::THICKNESS
            - INSPECTOR_W
            - 1.0
            - STAGE_PADDING * 2.0)
            .max(160.0);
        let avail_h = (modal_h - CHROME_HEIGHT - STAGE_PADDING * 2.0).max(120.0);
        (avail_w / CANVAS_WIDTH)
            .min(avail_h / theme.layout.height())
            .clamp(MIN_ZOOM, MAX_ZOOM)
    }

    fn stage_pane<'a>(
        &'a self,
        theme: &'a SlideTheme,
        images: &'a dyn ElementImageLookup,
        modal_w: f32,
        modal_h: f32,
    ) -> Element<'a, Message> {
        let fit_scale = self.fit_scale(theme, modal_w, modal_h);
        let scale = if self.zoom_fit { fit_scale } else { self.zoom };
        let canvas_w = (CANVAS_WIDTH * scale).round();
        let canvas_h = (canvas_w / theme.layout.ratio()).round();

        let current_slide = &self.slides[self.selected];
        let backdrop = slide::presentation_canvas(
            &current_slide.elements,
            current_slide.background_color,
            theme,
            canvas_w,
            Some((images, ImageTier::Stage)),
            self.editing_text,
        );
        let items: Vec<ElementItem> = current_slide
            .elements
            .iter()
            .map(|el| ElementItem {
                id: el.id(),
                bounds: el.bounds(),
                editable_text: matches!(el, SlideElement::Text { .. }),
            })
            .collect();
        let inline_editor = self.inline_editor(theme, scale);

        let interactive = ElementCanvas::new(
            backdrop,
            inline_editor,
            Size::new(canvas_w, canvas_h),
            items,
            self.selected_element,
            self.editing_text,
            Message::ElementSelected,
            Message::EditStarted,
            Message::ElementBoundsChanged,
            Message::ElementBoundsCommitted,
        );
        let stage_content = container(interactive).padding(1).style(style::boxed(
            Some(style::SLIDE_BG),
            style::BORDER_STRONG,
            4.0,
        ));
        let canvas_area: Element<'_, Message> = if self.zoom_fit {
            center(stage_content).padding(STAGE_PADDING).into()
        } else {
            scrollable(container(center(stage_content)).padding(STAGE_PADDING))
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(4).scroller_width(4),
                    horizontal: scrollable::Scrollbar::new().width(4).scroller_width(4),
                })
                .width(Fill)
                .height(Fill)
                .style(style::scrollbar)
                .into()
        };

        let done_edit = self.editing_text.is_some().then(|| {
            action(
                Tone::Secondary,
                Some(icon::CHECK),
                t().editor.done_editing,
                None,
                Some(Message::FinishInlineEdit),
            )
            .height(26)
        });
        let zoom_bar = container(
            row![
                container(row![].push(done_edit)).width(Fill),
                button(label(
                    t().editor.zoom_fit,
                    11.5,
                    style::MEDIUM,
                    if self.zoom_fit {
                        style::TEXT
                    } else {
                        style::TEXT_3
                    },
                ))
                .height(24)
                .padding([0, 8])
                .on_press(Message::ToggleZoomFit)
                .style(style::pressable(
                    if self.zoom_fit {
                        Tone::Selected
                    } else {
                        Tone::Outline
                    },
                    5.0,
                )),
                label(&self.zoom_label, 11.5, style::MEDIUM, style::TEXT_2).width(38),
                container(slider(MIN_ZOOM..=MAX_ZOOM, scale, Message::ZoomChanged).step(0.01_f32))
                    .width(120),
            ]
            .spacing(10)
            .align_y(Center),
        )
        .padding([6, 14])
        .width(Fill)
        .style(style::fill(style::SURFACE));

        column![
            container(canvas_area).width(Fill).height(Fill),
            ui::hrule(style::BORDER),
            zoom_bar,
        ]
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn inline_editor(&self, theme: &SlideTheme, scale: f32) -> Option<Element<'_, Message>> {
        let edit_id = self.editing_text?;
        let slide = self.slides.get(self.selected)?;
        let SlideElement::Text {
            bounds,
            text,
            style,
            box_style,
            ..
        } = slide.elements.iter().find(|el| el.id() == edit_id)?
        else {
            return None;
        };
        let resolved = slide::resolve_element_text_style(text, style, box_style, theme, *bounds);
        let text_color = slide::color_with_opacity(resolved.color, resolved.opacity.max(0.2));
        let size = (resolved.size * scale).max(10.0);
        let padding = Padding {
            top: resolved.padding.top * scale,
            right: resolved.padding.right * scale,
            bottom: resolved.padding.bottom * scale,
            left: resolved.padding.left * scale,
        };
        Some(
            AlignedEditor::new(
                INLINE_TEXT_INPUT,
                &self.inline_text,
                text.as_ref(),
                t().pres_editor.text_placeholder,
                resolved.font,
                size.into(),
                resolved.line_height.into(),
                resolved.align_x,
                resolved.align_y,
                padding,
                style::canvas_text_editor(text_color),
                Message::InlineTextEdited,
            )
            .into(),
        )
    }

    fn inspector(&self) -> Element<'_, Message> {
        let mut content = Column::new().spacing(12).padding(12);

        let bg_section = column![
            ui::eyebrow(t().pres_editor.slide_bg),
            row![
                text_input("#111827", &self.bg_hex)
                    .id(BG_HEX_INPUT)
                    .on_input_maybe((!self.busy).then_some(Message::BackgroundHexChanged))
                    .on_submit(Message::FinishInlineEdit)
                    .size(12)
                    .padding([5, 8])
                    .style(style::field),
                action(
                    Tone::Ghost,
                    None,
                    t().pres_editor.clear,
                    None,
                    (!self.busy && !self.bg_hex.is_empty()).then_some(Message::ClearBackground),
                )
                .height(26),
            ]
            .spacing(6)
            .align_y(Center),
        ]
        .spacing(6);
        let bg_section = if self.bg_hex_invalid {
            bg_section.push(label(
                t().pres_editor.invalid_hex,
                11.0,
                style::INTER,
                style::LIVE,
            ))
        } else {
            bg_section
        };
        content = content.push(bg_section).push(ui::hrule(style::BORDER));

        match self.selected_element_ref() {
            Some(element) => {
                let heading = match element {
                    SlideElement::Text { .. } => t().pres_editor.element_text,
                    SlideElement::Shape { .. } => t().pres_editor.element_shape,
                    SlideElement::Image { .. } => t().pres_editor.element_image,
                };
                content = content.push(ui::eyebrow(heading));
                content = content.push(label(&self.bounds_label, 11.0, style::MONO, style::TEXT_3));

                let layer_row = column![
                    label(t().pres_editor.layer, 11.0, style::MEDIUM, style::TEXT_2),
                    row![
                        mini_btn(
                            t().pres_editor.front,
                            Message::ReorderElement(ZOrderAction::BringToFront)
                        ),
                        mini_btn(
                            t().pres_editor.forward,
                            Message::ReorderElement(ZOrderAction::BringForward)
                        ),
                        mini_btn(
                            t().pres_editor.backward,
                            Message::ReorderElement(ZOrderAction::SendBackward)
                        ),
                        mini_btn(
                            t().pres_editor.back,
                            Message::ReorderElement(ZOrderAction::SendToBack)
                        ),
                    ]
                    .spacing(4),
                ]
                .spacing(5);
                content = content.push(layer_row);

                let actions_row = row![
                    action(
                        Tone::Secondary,
                        Some(icon::FILE_PLUS),
                        t().pres_editor.duplicate_element,
                        None,
                        (!self.busy).then_some(Message::DuplicateElement),
                    )
                    .height(26),
                    action(
                        Tone::Destructive,
                        Some(icon::TRASH_2),
                        t().pres_editor.delete_element,
                        None,
                        (!self.busy).then_some(Message::DeleteElement),
                    )
                    .height(26),
                ]
                .spacing(6);
                content = content.push(actions_row).push(ui::hrule(style::BORDER));

                match element {
                    SlideElement::Text {
                        text,
                        style,
                        box_style,
                        ..
                    } => {
                        content = content.push(
                            column![
                                text_editor(&self.inline_text)
                                    .placeholder(t().pres_editor.text_placeholder)
                                    .on_action(Message::InlineTextEdited)
                                    .font(style::INTER)
                                    .size(12.0)
                                    .height(76)
                                    .padding([6, 8])
                                    .style(style::lyrics),
                                row![
                                    label(t().pres_editor.size, 11.0, style::MEDIUM, style::TEXT_2)
                                        .width(Fill),
                                    mini_btn("-", Message::TextSizeDelta(-4.0)),
                                    label(&self.size_label, 11.5, style::MEDIUM, style::TEXT),
                                    mini_btn("+", Message::TextSizeDelta(4.0)),
                                ]
                                .spacing(4)
                                .align_y(Center),
                                row![
                                    toggle_btn(
                                        "B",
                                        style.font_weight == Some(FontWeight::Bold),
                                        Message::ToggleBold
                                    ),
                                    toggle_btn("I", style.italic, Message::ToggleItalic),
                                    toggle_btn("U", style.underline, Message::ToggleUnderline),
                                ]
                                .spacing(4),
                                row![
                                    label(
                                        t().pres_editor.align,
                                        11.0,
                                        style::MEDIUM,
                                        style::TEXT_2
                                    )
                                    .width(Fill),
                                    toggle_icon(
                                        icon::TEXT_ALIGN_START,
                                        style.align_x == Some(TextAlign::Left),
                                        Message::SetAlign(TextAlign::Left),
                                    ),
                                    toggle_icon(
                                        icon::TEXT_ALIGN_CENTER,
                                        matches!(style.align_x, None | Some(TextAlign::Center)),
                                        Message::SetAlign(TextAlign::Center),
                                    ),
                                    toggle_icon(
                                        icon::TEXT_ALIGN_END,
                                        style.align_x == Some(TextAlign::Right),
                                        Message::SetAlign(TextAlign::Right),
                                    ),
                                ]
                                .spacing(4)
                                .align_y(Center),
                                hex_row(
                                    t().pres_editor.color,
                                    TEXT_COLOR_INPUT,
                                    "#FFFFFF",
                                    &self.text_color_hex,
                                    self.text_color_invalid,
                                    Message::TextColorChanged,
                                    None,
                                ),
                            ]
                            .spacing(8),
                        );
                        let _ = text;
                        content = content.push(self.box_style_controls(box_style));
                    }
                    SlideElement::Shape {
                        kind, box_style, ..
                    } => {
                        content = content.push(
                            column![
                                label(t().pres_editor.shape, 11.0, style::MEDIUM, style::TEXT_2),
                                row![
                                    toggle_btn(
                                        t().pres_editor.rect,
                                        *kind == ShapeKind::Rectangle,
                                        Message::ShapeKindSelected(ShapeKind::Rectangle)
                                    ),
                                    toggle_btn(
                                        t().pres_editor.rounded,
                                        *kind == ShapeKind::RoundedRectangle,
                                        Message::ShapeKindSelected(ShapeKind::RoundedRectangle)
                                    ),
                                ]
                                .spacing(4),
                                row![
                                    toggle_btn(
                                        t().pres_editor.ellipse,
                                        *kind == ShapeKind::Ellipse,
                                        Message::ShapeKindSelected(ShapeKind::Ellipse)
                                    ),
                                    toggle_btn(
                                        t().pres_editor.line,
                                        *kind == ShapeKind::Line,
                                        Message::ShapeKindSelected(ShapeKind::Line)
                                    ),
                                ]
                                .spacing(4),
                            ]
                            .spacing(5),
                        );
                        content = content.push(self.box_style_controls(box_style));
                    }
                    SlideElement::Image { fit, opacity, .. } => {
                        content = content.push(
                            column![
                                label(t().pres_editor.fit, 11.0, style::MEDIUM, style::TEXT_2),
                                row![
                                    toggle_btn(
                                        t().pres_editor.fit_contain,
                                        *fit == MediaFit::Contain,
                                        Message::ImageFitSelected(MediaFit::Contain)
                                    ),
                                    toggle_btn(
                                        t().pres_editor.fit_cover,
                                        *fit == MediaFit::Cover,
                                        Message::ImageFitSelected(MediaFit::Cover)
                                    ),
                                    toggle_btn(
                                        t().pres_editor.fit_stretch,
                                        *fit == MediaFit::Fill,
                                        Message::ImageFitSelected(MediaFit::Fill)
                                    ),
                                ]
                                .spacing(4),
                                label(t().pres_editor.opacity, 11.0, style::MEDIUM, style::TEXT_2),
                                slider(0.0..=1.0, *opacity, Message::ImageOpacityChanged)
                                    .step(0.05_f32),
                            ]
                            .spacing(6),
                        );
                    }
                }
            }
            None => {
                content = content.push(
                    label(
                        t().pres_editor.select_hint,
                        12.0,
                        style::INTER,
                        style::TEXT_3,
                    )
                    .line_height(1.45),
                );
            }
        }

        container(ui::scroll(content))
            .width(INSPECTOR_W)
            .height(Fill)
            .style(style::fill(style::SURFACE))
            .into()
    }

    fn box_style_controls<'a>(
        &'a self,
        box_style: &'a sdw_core::format::BoxFormat,
    ) -> Element<'a, Message> {
        let fill_opacity = match box_style.fill {
            Some(BoxFill::Solid { opacity, .. }) => Some(opacity),
            _ => None,
        };
        let border_width = box_style.border.map(|b| b.width).unwrap_or(0.0);
        let corner_radius = box_style.border.map(|b| b.radius).unwrap_or(0.0);

        let mut col = column![hex_row(
            t().pres_editor.fill,
            FILL_HEX_INPUT,
            "#3B82F6",
            &self.fill_hex,
            self.fill_hex_invalid,
            Message::FillHexChanged,
            (!self.fill_hex.is_empty()).then_some(Message::ClearFill),
        )]
        .spacing(8);

        if let Some(opacity) = fill_opacity {
            col = col.push(
                column![
                    label(t().pres_editor.opacity, 11.0, style::MEDIUM, style::TEXT_2),
                    slider(0.0..=1.0, opacity, Message::FillOpacityChanged).step(0.05_f32),
                ]
                .spacing(4),
            );
        }

        col = col
            .push(hex_row(
                t().pres_editor.border,
                BORDER_HEX_INPUT,
                "#FFFFFF",
                &self.border_hex,
                self.border_hex_invalid,
                Message::BorderHexChanged,
                (!self.border_hex.is_empty()).then_some(Message::ClearBorder),
            ))
            .push(
                column![
                    label(
                        t().pres_editor.border_width,
                        11.0,
                        style::MEDIUM,
                        style::TEXT_2,
                    ),
                    slider(0.0..=24.0, border_width, Message::BorderWidthChanged).step(1.0_f32),
                ]
                .spacing(4),
            )
            .push(
                column![
                    label(t().pres_editor.radius, 11.0, style::MEDIUM, style::TEXT_2),
                    slider(0.0..=64.0, corner_radius, Message::CornerRadiusChanged).step(2.0_f32),
                ]
                .spacing(4),
            );
        col.into()
    }

    fn footer(&self) -> Element<'_, Message> {
        let status: Element<'_, Message> = if self.confirm_delete {
            row![
                icon::view(icon::CIRCLE_ALERT, 14.0, style::LIVE),
                label(&self.confirm, 13.0, style::MEDIUM, style::TEXT),
                action(
                    Tone::Danger,
                    Some(icon::TRASH_2),
                    t().common.confirm_delete,
                    None,
                    (!self.busy).then_some(Message::DeleteConfirmed),
                ),
                action(
                    Tone::Secondary,
                    None,
                    t().editor.keep,
                    None,
                    Some(Message::DeleteCancelled),
                ),
            ]
            .spacing(10)
            .align_y(Center)
            .into()
        } else if self.busy {
            ui::note(icon::LOADER_CIRCLE, t().editor.saving, style::TEXT_3)
        } else if let Some(error) = &self.error {
            ui::note(icon::CIRCLE_ALERT, error, style::LIVE)
        } else if let Some(notice) = &self.notice {
            let banner = ui::note(icon::CIRCLE_CHECK, notice, style::SUCCESS);
            if self.origin.is_some() {
                row![
                    action(
                        Tone::Destructive,
                        Some(icon::TRASH_2),
                        t().pres_editor.delete_deck,
                        None,
                        Some(Message::Delete),
                    ),
                    banner,
                ]
                .spacing(12)
                .align_y(Center)
                .into()
            } else {
                banner
            }
        } else if self.origin.is_some() {
            action(
                Tone::Destructive,
                Some(icon::TRASH_2),
                t().pres_editor.delete_deck,
                None,
                Some(Message::Delete),
            )
            .into()
        } else if self.title.trim().is_empty() {
            ui::note(icon::CIRCLE_DASHED, t().editor.needs_title, style::TEXT_3)
        } else {
            Space::new().into()
        };

        let can_save = !self.busy && !self.confirm_delete && !self.title.trim().is_empty();
        let ok = if self.busy && !self.deleting {
            action(
                Tone::Primary,
                Some(icon::LOADER_CIRCLE),
                t().common.saving,
                None,
                None,
            )
        } else {
            action(
                Tone::Primary,
                Some(icon::CHECK),
                t().editor.ok,
                Some(ui::SAVE_KEY),
                can_save.then_some(Message::Save),
            )
        };

        row![
            container(status).width(Fill),
            action(
                Tone::Secondary,
                None,
                t().editor.apply,
                None,
                can_save.then_some(Message::Apply),
            ),
            ok,
            action(
                Tone::Ghost,
                None,
                t().common.cancel,
                None,
                Some(Message::Cancel),
            ),
        ]
        .spacing(10)
        .align_y(Center)
        .into()
    }
}

fn mini_btn(caption: &'static str, message: Message) -> Element<'static, Message> {
    button(label(caption, 11.0, style::MEDIUM, style::TEXT_2))
        .height(24)
        .padding([0, 7])
        .on_press(message)
        .style(style::pressable(Tone::Outline, 5.0))
        .into()
}

fn toggle_btn(caption: &'static str, active: bool, message: Message) -> Element<'static, Message> {
    button(label(
        caption,
        11.0,
        style::SEMIBOLD,
        if active { style::TEXT } else { style::TEXT_3 },
    ))
    .height(26)
    .padding([0, 9])
    .on_press(message)
    .style(style::pressable(
        if active {
            Tone::Selected
        } else {
            Tone::Outline
        },
        5.0,
    ))
    .into()
}

fn toggle_icon(glyph: &'static str, active: bool, message: Message) -> Element<'static, Message> {
    button(icon::view(
        glyph,
        13.0,
        if active { style::TEXT } else { style::TEXT_3 },
    ))
    .height(26)
    .padding([0, 8])
    .on_press(message)
    .style(style::pressable(
        if active {
            Tone::Selected
        } else {
            Tone::Outline
        },
        5.0,
    ))
    .into()
}

fn hex_row<'a>(
    caption: &'static str,
    id: &'static str,
    placeholder: &'static str,
    value: &'a str,
    invalid: bool,
    on_input: impl Fn(String) -> Message + 'a,
    on_clear: Option<Message>,
) -> Element<'a, Message> {
    let mut input_row = row![
        text_input(placeholder, value)
            .id(id)
            .on_input(on_input)
            .on_submit(Message::FinishInlineEdit)
            .size(12)
            .padding([4, 8])
            .style(style::field),
    ]
    .spacing(4)
    .align_y(Center);
    if let Some(clear_msg) = on_clear {
        input_row = input_row.push(
            action(
                Tone::Ghost,
                None,
                t().pres_editor.clear,
                None,
                Some(clear_msg),
            )
            .height(24),
        );
    }
    let mut col = column![
        label(caption, 11.0, style::MEDIUM, style::TEXT_2),
        input_row,
    ]
    .spacing(4);
    if invalid {
        col = col.push(label(
            t().pres_editor.invalid_hex,
            10.5,
            style::INTER,
            style::LIVE,
        ));
    }
    col.into()
}
