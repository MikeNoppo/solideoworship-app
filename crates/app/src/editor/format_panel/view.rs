use iced::widget::{
    button, checkbox, column, container, row, scrollable, slider, space, text, text_input,
};
use iced::{Center, Element, Fill};
use sdw_core::format::{
    BoxFill, BoxFormat, BulletStyle, TextFormat, TextOutline, TextShadowOverride, TextSize,
    VerticalAlign,
};
use sdw_core::theme::{FontSpec, FontWeight, SlideTheme, TextAlign};

use super::widgets::{
    align_glyph_btn, collapsible_section, color_block, icon_toggle, labeled_input, opacity_row,
    order_btn, segmented_btn, tab_btn, toggle_glyph_btn, valign_btn,
};
use super::{
    BorderMode, BoxShadowMode, CanvasAlign, ColorSlot, DimField, FORMAT_PANEL_W, FillMode,
    FormatMessage, FormatTab, OrderAction, PaddingSide, SectionKind, TextShadowMode, TextSizeMode,
    TextSubTab, box_format,
};
use crate::editor::canvas::Target;
use crate::editor::{Editor, Message};
use crate::i18n::t;
use crate::icon;
use crate::render::fonts;
use crate::style::{self, Tone};
use crate::ui::{action, label};

impl Editor {
    pub(in crate::editor) fn format_panel<'a>(
        &'a self,
        theme: &'a SlideTheme,
    ) -> Element<'a, Message> {
        let target = self.format_target();
        let fmt = box_format(&self.format, target);
        let ui = &self.format_ui;
        let copy = &t().format;
        let msg = Message::Format;

        let target_bar = row![
            segmented_btn(
                copy.target_body,
                target == Target::Body,
                !self.busy,
                msg(FormatMessage::TargetSelected(Target::Body)),
            ),
            segmented_btn(
                copy.target_footer,
                target == Target::Footer,
                !self.busy,
                msg(FormatMessage::TargetSelected(Target::Footer)),
            ),
            space::horizontal(),
            action(
                Tone::Ghost,
                Some(icon::ROTATE_CCW),
                t().common.reset,
                None,
                (!self.busy && *fmt != BoxFormat::default())
                    .then_some(msg(FormatMessage::ResetTarget)),
            )
            .height(24),
        ]
        .spacing(4)
        .align_y(Center);

        let tabs = row![
            tab_btn(
                copy.tab_style,
                ui.tab == FormatTab::Style,
                msg(FormatMessage::TabSelected(FormatTab::Style)),
            ),
            tab_btn(
                copy.tab_text,
                ui.tab == FormatTab::Text,
                msg(FormatMessage::TabSelected(FormatTab::Text)),
            ),
            tab_btn(
                copy.tab_arrange,
                ui.tab == FormatTab::Arrange,
                msg(FormatMessage::TabSelected(FormatTab::Arrange)),
            ),
        ]
        .spacing(2);

        let tab_body = match ui.tab {
            FormatTab::Style => self.style_tab(fmt),
            FormatTab::Text => self.text_tab(fmt, theme, target),
            FormatTab::Arrange => self.arrange_tab(fmt, target),
        };

        let scroll = scrollable(container(tab_body).padding(10).width(Fill))
            .height(Fill)
            .style(style::scrollbar);

        container(
            column![
                container(target_bar).padding([6, 8]),
                crate::ui::hrule(style::BORDER),
                container(tabs).padding([4, 8]),
                crate::ui::hrule(style::BORDER),
                scroll,
            ]
            .height(Fill),
        )
        .width(FORMAT_PANEL_W)
        .height(Fill)
        .style(style::fill(style::SURFACE))
        .into()
    }

    fn style_tab<'a>(&'a self, fmt: &'a BoxFormat) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;

        let fill_mode = match fmt.fill {
            None => FillMode::Default,
            Some(BoxFill::None) => FillMode::None,
            Some(BoxFill::Solid { .. }) => FillMode::Solid,
        };
        let mut fill_col = column![
            row![
                segmented_btn(
                    copy.default,
                    fill_mode == FillMode::Default,
                    !busy,
                    msg(FormatMessage::FillMode(FillMode::Default)),
                ),
                segmented_btn(
                    copy.none,
                    fill_mode == FillMode::None,
                    !busy,
                    msg(FormatMessage::FillMode(FillMode::None)),
                ),
                segmented_btn(
                    copy.solid,
                    fill_mode == FillMode::Solid,
                    !busy,
                    msg(FormatMessage::FillMode(FillMode::Solid)),
                ),
            ]
            .spacing(4)
        ]
        .spacing(8);

        if let Some(BoxFill::Solid { color, opacity }) = fmt.fill {
            fill_col = fill_col
                .push(color_block(
                    copy.color,
                    &ui.fill_hex,
                    color,
                    ColorSlot::Fill,
                    busy,
                    None,
                ))
                .push(opacity_row(
                    copy.opacity,
                    opacity,
                    &ui.fill_opacity,
                    busy,
                    move |v| msg(FormatMessage::FillOpacity(v)),
                    move |s| msg(FormatMessage::FillOpacityInput(s)),
                ));
        }

        let border_mode = if fmt.border.is_some() {
            BorderMode::Solid
        } else {
            BorderMode::None
        };
        let mut border_col = column![
            row![
                segmented_btn(
                    copy.none,
                    border_mode == BorderMode::None,
                    !busy,
                    msg(FormatMessage::BorderMode(BorderMode::None)),
                ),
                segmented_btn(
                    copy.solid,
                    border_mode == BorderMode::Solid,
                    !busy,
                    msg(FormatMessage::BorderMode(BorderMode::Solid)),
                ),
            ]
            .spacing(4)
        ]
        .spacing(8);

        if let Some(border) = fmt.border {
            border_col = border_col
                .push(color_block(
                    copy.color,
                    &ui.border_hex,
                    border.color,
                    ColorSlot::Border,
                    busy,
                    None,
                ))
                .push(
                    row![
                        labeled_input(copy.width, &ui.border_width, "px", busy, move |s| {
                            msg(FormatMessage::BorderWidth(s))
                        }),
                        labeled_input(copy.radius, &ui.border_radius, "px", busy, move |s| {
                            msg(FormatMessage::BorderRadius(s))
                        }),
                    ]
                    .spacing(6),
                );
        }

        let shadow_mode = if fmt.shadow.is_some() {
            BoxShadowMode::Drop
        } else {
            BoxShadowMode::None
        };
        let mut shadow_col = column![
            row![
                segmented_btn(
                    copy.none,
                    shadow_mode == BoxShadowMode::None,
                    !busy,
                    msg(FormatMessage::BoxShadowMode(BoxShadowMode::None)),
                ),
                segmented_btn(
                    copy.drop,
                    shadow_mode == BoxShadowMode::Drop,
                    !busy,
                    msg(FormatMessage::BoxShadowMode(BoxShadowMode::Drop)),
                ),
            ]
            .spacing(4)
        ]
        .spacing(8);

        if let Some(bshadow) = fmt.shadow {
            shadow_col = shadow_col
                .push(color_block(
                    copy.color,
                    &ui.box_shadow_hex,
                    bshadow.color,
                    ColorSlot::BoxShadow,
                    busy,
                    None,
                ))
                .push(opacity_row(
                    copy.opacity,
                    bshadow.opacity,
                    &ui.box_shadow_opacity,
                    busy,
                    move |v| msg(FormatMessage::BoxShadowOpacity(v)),
                    move |s| msg(FormatMessage::BoxShadowOpacityInput(s)),
                ))
                .push(
                    row![
                        labeled_input(copy.blur, &ui.box_shadow_blur, "px", busy, move |s| {
                            msg(FormatMessage::BoxShadowBlur(s))
                        }),
                        labeled_input(copy.offset_x, &ui.box_shadow_x, "px", busy, move |s| {
                            msg(FormatMessage::BoxShadowOffsetX(s))
                        }),
                        labeled_input(copy.offset_y, &ui.box_shadow_y, "px", busy, move |s| {
                            msg(FormatMessage::BoxShadowOffsetY(s))
                        }),
                    ]
                    .spacing(4),
                );
        }

        let elem_opacity = column![
            label(copy.element_opacity, 11.0, style::SEMIBOLD, style::TEXT_3),
            opacity_row(
                copy.opacity,
                fmt.opacity,
                &ui.element_opacity,
                busy,
                move |v| msg(FormatMessage::ElementOpacity(v)),
                move |s| msg(FormatMessage::ElementOpacityInput(s)),
            ),
        ]
        .spacing(6);

        column![
            collapsible_section(copy.fill, ui.fill_open, SectionKind::Fill, fill_col.into()),
            crate::ui::hrule(style::BORDER),
            collapsible_section(
                copy.border,
                ui.border_open,
                SectionKind::Border,
                border_col.into(),
            ),
            crate::ui::hrule(style::BORDER),
            collapsible_section(
                copy.shadow,
                ui.box_shadow_open,
                SectionKind::BoxShadow,
                shadow_col.into(),
            ),
            crate::ui::hrule(style::BORDER),
            elem_opacity,
        ]
        .spacing(10)
        .into()
    }

    fn text_tab<'a>(
        &'a self,
        fmt: &'a BoxFormat,
        theme: &'a SlideTheme,
        target: Target,
    ) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let msg = Message::Format;

        let subtabs = row![
            segmented_btn(
                copy.subtab_style,
                ui.text_subtab == TextSubTab::Style,
                true,
                msg(FormatMessage::TextSubTabSelected(TextSubTab::Style)),
            ),
            segmented_btn(
                copy.subtab_layout,
                ui.text_subtab == TextSubTab::Layout,
                true,
                msg(FormatMessage::TextSubTabSelected(TextSubTab::Layout)),
            ),
        ]
        .spacing(4);

        let body = match ui.text_subtab {
            TextSubTab::Style => self.text_style_subtab(fmt, theme, target),
            TextSubTab::Layout => self.text_layout_subtab(fmt, theme),
        };

        column![subtabs, body].spacing(10).into()
    }

    fn text_style_subtab<'a>(
        &'a self,
        fmt: &'a BoxFormat,
        theme: &'a SlideTheme,
        target: Target,
    ) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let tf = &fmt.text;

        column![
            collapsible_section(
                copy.font,
                ui.font_open,
                SectionKind::Font,
                self.font_section(tf, theme, target),
            ),
            crate::ui::hrule(style::BORDER),
            collapsible_section(
                copy.outline,
                ui.outline_open,
                SectionKind::Outline,
                self.outline_section(tf),
            ),
            crate::ui::hrule(style::BORDER),
            collapsible_section(
                copy.shadow,
                ui.text_shadow_open,
                SectionKind::TextShadow,
                self.text_shadow_section(tf),
            ),
            crate::ui::hrule(style::BORDER),
            collapsible_section(
                copy.bullets,
                ui.bullets_open,
                SectionKind::Bullets,
                self.bullets_section(tf),
            ),
        ]
        .spacing(10)
        .into()
    }

    fn font_section<'a>(
        &'a self,
        tf: &'a TextFormat,
        theme: &'a SlideTheme,
        target: Target,
    ) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;

        let default_font = match target {
            Target::Body | Target::Element(_) => &theme.body_font,
            Target::Footer => &theme.footer_font,
        };
        let default_color = match target {
            Target::Body | Target::Element(_) => theme.body,
            Target::Footer => theme.footer,
        };

        let family_label = tf.font_family.as_deref().unwrap_or(&default_font.family);
        let family_btn = button(
            row![
                text(family_label)
                    .size(12)
                    .color(style::TEXT)
                    .font(fonts::resolve(&font_spec(family_label))),
                space::horizontal(),
                icon::view(icon::CHEVRON_DOWN, 12.0, style::TEXT_3),
            ]
            .align_y(Center),
        )
        .on_press_maybe((!busy).then_some(msg(FormatMessage::ToggleFontPicker)))
        .padding([5, 8])
        .width(Fill)
        .style(style::pressable(Tone::Secondary, 6.0));

        let mut font_col = column![family_btn].spacing(8);
        if ui.font_picker_open {
            font_col = font_col.push(self.font_picker(tf));
        }

        let size_mode = match tf.font_size {
            None => TextSizeMode::Theme,
            Some(TextSize::AutoFit) => TextSizeMode::AutoFit,
            Some(TextSize::Fixed(_)) => TextSizeMode::Fixed,
        };
        let mut size_row = row![
            segmented_btn(
                copy.theme,
                size_mode == TextSizeMode::Theme,
                !busy,
                msg(FormatMessage::TextSizeMode(TextSizeMode::Theme)),
            ),
            segmented_btn(
                copy.auto,
                size_mode == TextSizeMode::AutoFit,
                !busy,
                msg(FormatMessage::TextSizeMode(TextSizeMode::AutoFit)),
            ),
            segmented_btn(
                copy.fixed,
                size_mode == TextSizeMode::Fixed,
                !busy,
                msg(FormatMessage::TextSizeMode(TextSizeMode::Fixed)),
            ),
        ]
        .spacing(4)
        .align_y(Center);
        if size_mode == TextSizeMode::Fixed {
            size_row = size_row.push(
                text_input("", &ui.font_size)
                    .on_input_maybe(
                        (!busy).then_some(move |s| msg(FormatMessage::TextSizeInput(s))),
                    )
                    .on_submit(msg(FormatMessage::CommitInput))
                    .font(style::MONO)
                    .size(11.5)
                    .padding([4, 6])
                    .width(44)
                    .style(style::field),
            );
        }

        let size_step = row![
            label(copy.size, 11.5, style::INTER, style::TEXT_2),
            space::horizontal(),
            button(label(copy.size_down, 11.5, style::SEMIBOLD, style::TEXT))
                .on_press_maybe((!busy).then_some(msg(FormatMessage::TextSizeStep(-2.0))))
                .padding([3, 8])
                .style(style::pressable(Tone::Secondary, 5.0)),
            button(label(copy.size_up, 11.5, style::SEMIBOLD, style::TEXT))
                .on_press_maybe((!busy).then_some(msg(FormatMessage::TextSizeStep(2.0))))
                .padding([3, 8])
                .style(style::pressable(Tone::Secondary, 5.0)),
        ]
        .spacing(4)
        .align_y(Center);

        let text_color = tf.color.unwrap_or(default_color);
        let bold_active = tf.font_weight.unwrap_or(default_font.weight) == FontWeight::Bold;

        let biu_indent = row![
            toggle_glyph_btn(
                copy.bold_key,
                style::BOLD,
                bold_active,
                !busy,
                msg(FormatMessage::ToggleBold),
            ),
            toggle_glyph_btn(
                copy.italic_key,
                style::MEDIUM,
                tf.italic,
                !busy,
                msg(FormatMessage::ToggleItalic),
            ),
            toggle_glyph_btn(
                copy.underline_key,
                style::MEDIUM,
                tf.underline,
                !busy,
                msg(FormatMessage::ToggleUnderline),
            ),
            space::horizontal(),
            label(copy.indent, 11.0, style::INTER, style::TEXT_3),
            button(icon::view(icon::MINUS, 11.0, style::TEXT))
                .on_press_maybe(
                    (!busy && tf.padding.left > 0.0)
                        .then_some(msg(FormatMessage::StepIndent(-20.0))),
                )
                .padding([4, 6])
                .style(style::pressable(Tone::Secondary, 5.0)),
            button(icon::view(icon::PLUS, 11.0, style::TEXT))
                .on_press_maybe((!busy).then_some(msg(FormatMessage::StepIndent(20.0))))
                .padding([4, 6])
                .style(style::pressable(Tone::Secondary, 5.0)),
        ]
        .spacing(3)
        .align_y(Center);

        let cur_ax = tf.align_x;
        let cur_ay = tf.align_y.unwrap_or_default();
        let align_x_btn = |glyph: &'a str, align: TextAlign| {
            let active = cur_ax == Some(align);
            let next = (!active).then_some(align);
            icon_toggle(glyph, active, !busy, msg(FormatMessage::AlignX(next)))
        };
        let align_row = row![
            label(copy.align, 11.0, style::INTER, style::TEXT_3),
            space::horizontal(),
            align_x_btn(icon::TEXT_ALIGN_START, TextAlign::Left),
            align_x_btn(icon::TEXT_ALIGN_CENTER, TextAlign::Center),
            align_x_btn(icon::TEXT_ALIGN_END, TextAlign::Right),
            crate::ui::vrule(16.0),
            valign_btn(
                VerticalAlign::Top,
                cur_ay == VerticalAlign::Top,
                !busy,
                msg(FormatMessage::AlignY(Some(VerticalAlign::Top))),
            ),
            valign_btn(
                VerticalAlign::Middle,
                cur_ay == VerticalAlign::Middle,
                !busy,
                msg(FormatMessage::AlignY(Some(VerticalAlign::Middle))),
            ),
            valign_btn(
                VerticalAlign::Bottom,
                cur_ay == VerticalAlign::Bottom,
                !busy,
                msg(FormatMessage::AlignY(Some(VerticalAlign::Bottom))),
            ),
        ]
        .spacing(2)
        .align_y(Center);

        font_col
            .push(size_step)
            .push(size_row)
            .push(color_block(
                copy.color,
                &ui.text_hex,
                text_color,
                ColorSlot::Text,
                busy,
                tf.color.map(|_| msg(FormatMessage::ResetTextColor)),
            ))
            .push(biu_indent)
            .push(align_row)
            .into()
    }

    fn font_picker<'a>(&'a self, tf: &'a TextFormat) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;

        let mut picker = column![
            button(label(
                copy.use_theme_font,
                11.5,
                style::MEDIUM,
                if tf.font_family.is_none() {
                    style::TEXT
                } else {
                    style::TEXT_2
                },
            ))
            .on_press_maybe((!busy).then_some(msg(FormatMessage::FontFamilyPicked(None))))
            .padding([4, 6])
            .width(Fill)
            .style(style::pressable(
                if tf.font_family.is_none() {
                    Tone::Selected
                } else {
                    Tone::Row
                },
                4.0,
            )),
            text_input(t().settings.font_search, &ui.font_query)
                .on_input(move |s| msg(FormatMessage::FontQueryChanged(s)))
                .on_submit(msg(FormatMessage::CommitInput))
                .size(12)
                .padding([4, 8])
                .style(style::field),
        ]
        .spacing(4);

        let matches = fonts::search(&ui.font_query, 7);
        let has_more = matches.len() > 6;
        if matches.is_empty() {
            picker = picker.push(label(
                t().settings.font_empty,
                11.5,
                style::INTER,
                style::TEXT_3,
            ));
        } else {
            for family in matches.into_iter().take(6) {
                let selected = tf.font_family.as_deref() == Some(family);
                picker = picker.push(
                    button(
                        text(family)
                            .size(12)
                            .color(style::TEXT)
                            .font(fonts::resolve(&font_spec(family))),
                    )
                    .on_press_maybe((!busy).then_some(msg(FormatMessage::FontFamilyPicked(Some(
                        family.to_owned(),
                    )))))
                    .padding([4, 6])
                    .width(Fill)
                    .style(style::pressable(
                        if selected { Tone::Selected } else { Tone::Row },
                        4.0,
                    )),
                );
            }
            if has_more {
                picker = picker.push(label(
                    t().settings.font_limit,
                    10.5,
                    style::INTER,
                    style::TEXT_3,
                ));
            }
        }

        container(picker)
            .padding(6)
            .width(Fill)
            .style(style::boxed(Some(style::BG), style::BORDER_STRONG, 6.0))
            .into()
    }

    fn outline_section<'a>(&'a self, tf: &'a TextFormat) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;
        let has_outline = tf.outline.is_some();

        let mut outline_col = column![
            row![
                segmented_btn(
                    copy.none,
                    !has_outline,
                    !busy,
                    msg(FormatMessage::OutlineEnabled(false)),
                ),
                segmented_btn(
                    copy.solid,
                    has_outline,
                    !busy,
                    msg(FormatMessage::OutlineEnabled(true)),
                ),
            ]
            .spacing(4)
        ]
        .spacing(8);

        if let Some(TextOutline { color, .. }) = tf.outline {
            outline_col = outline_col
                .push(color_block(
                    copy.color,
                    &ui.outline_hex,
                    color,
                    ColorSlot::Outline,
                    busy,
                    None,
                ))
                .push(labeled_input(
                    copy.width,
                    &ui.outline_width,
                    "px",
                    busy,
                    move |s| msg(FormatMessage::OutlineWidth(s)),
                ));
        }

        outline_col.into()
    }

    fn text_shadow_section<'a>(&'a self, tf: &'a TextFormat) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;
        let tshadow_mode = match tf.shadow {
            None => TextShadowMode::Theme,
            Some(TextShadowOverride::None) => TextShadowMode::None,
            Some(TextShadowOverride::Drop(_)) => TextShadowMode::Drop,
        };

        let mut tshadow_col = column![
            row![
                segmented_btn(
                    copy.theme,
                    tshadow_mode == TextShadowMode::Theme,
                    !busy,
                    msg(FormatMessage::TextShadowMode(TextShadowMode::Theme)),
                ),
                segmented_btn(
                    copy.none,
                    tshadow_mode == TextShadowMode::None,
                    !busy,
                    msg(FormatMessage::TextShadowMode(TextShadowMode::None)),
                ),
                segmented_btn(
                    copy.drop,
                    tshadow_mode == TextShadowMode::Drop,
                    !busy,
                    msg(FormatMessage::TextShadowMode(TextShadowMode::Drop)),
                ),
            ]
            .spacing(4)
        ]
        .spacing(8);

        if let Some(TextShadowOverride::Drop(ts)) = tf.shadow {
            tshadow_col = tshadow_col
                .push(color_block(
                    copy.color,
                    &ui.text_shadow_hex,
                    ts.color,
                    ColorSlot::TextShadow,
                    busy,
                    None,
                ))
                .push(opacity_row(
                    copy.opacity,
                    ts.opacity,
                    &ui.text_shadow_opacity,
                    busy,
                    move |v| msg(FormatMessage::TextShadowOpacity(v)),
                    move |s| msg(FormatMessage::TextShadowOpacityInput(s)),
                ))
                .push(
                    row![
                        labeled_input(copy.offset_x, &ui.text_shadow_x, "px", busy, move |s| {
                            msg(FormatMessage::TextShadowOffsetX(s))
                        }),
                        labeled_input(copy.offset_y, &ui.text_shadow_y, "px", busy, move |s| {
                            msg(FormatMessage::TextShadowOffsetY(s))
                        }),
                    ]
                    .spacing(6),
                );
        }

        tshadow_col.into()
    }

    fn bullets_section<'a>(&'a self, tf: &'a TextFormat) -> Element<'a, Message> {
        let copy = &t().format;
        let busy = self.busy;
        let msg = Message::Format;

        row![
            segmented_btn(
                copy.none,
                tf.bullets == BulletStyle::None,
                !busy,
                msg(FormatMessage::BulletStyle(BulletStyle::None)),
            ),
            segmented_btn(
                copy.disc,
                tf.bullets == BulletStyle::Disc,
                !busy,
                msg(FormatMessage::BulletStyle(BulletStyle::Disc)),
            ),
            segmented_btn(
                copy.numbered,
                tf.bullets == BulletStyle::Numbered,
                !busy,
                msg(FormatMessage::BulletStyle(BulletStyle::Numbered)),
            ),
        ]
        .spacing(4)
        .into()
    }

    fn text_layout_subtab<'a>(
        &'a self,
        fmt: &'a BoxFormat,
        theme: &'a SlideTheme,
    ) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let tf = &fmt.text;
        let msg = Message::Format;
        let custom_lh = tf.line_height.is_some();

        let mut lh_col = column![
            label(copy.line_spacing, 11.0, style::SEMIBOLD, style::TEXT_3),
            row![
                segmented_btn(
                    copy.theme,
                    !custom_lh,
                    !busy,
                    msg(FormatMessage::ToggleLineHeightFixed(false)),
                ),
                segmented_btn(
                    copy.fixed,
                    custom_lh,
                    !busy,
                    msg(FormatMessage::ToggleLineHeightFixed(true)),
                ),
            ]
            .spacing(4),
        ]
        .spacing(6);

        if let Some(lh) = tf.line_height {
            lh_col = lh_col.push(
                row![
                    slider(0.8..=2.5, lh.clamp(0.8, 2.5), move |v| {
                        msg(FormatMessage::LineHeightChanged(v))
                    })
                    .step(0.05_f32)
                    .width(Fill),
                    text_input("", &ui.line_height)
                        .on_input_maybe(
                            (!busy).then_some(move |s| msg(FormatMessage::LineHeightInput(s))),
                        )
                        .on_submit(msg(FormatMessage::CommitInput))
                        .font(style::MONO)
                        .size(11.5)
                        .padding([4, 6])
                        .width(48)
                        .style(style::field),
                ]
                .spacing(6)
                .align_y(Center),
            );
        } else {
            lh_col = lh_col.push(
                text(format!("{:.2}", theme.line_height))
                    .size(11.5)
                    .font(style::MONO)
                    .color(style::TEXT_3),
            );
        }

        let padding_col = column![
            label(copy.inner_padding, 11.0, style::SEMIBOLD, style::TEXT_3),
            row![
                labeled_input(t().settings.left, &ui.pad_left, "px", busy, move |s| {
                    msg(FormatMessage::PaddingChanged(PaddingSide::Left, s))
                }),
                labeled_input(t().settings.right, &ui.pad_right, "px", busy, move |s| {
                    msg(FormatMessage::PaddingChanged(PaddingSide::Right, s))
                }),
            ]
            .spacing(6),
            row![
                labeled_input(t().settings.top, &ui.pad_top, "px", busy, move |s| {
                    msg(FormatMessage::PaddingChanged(PaddingSide::Top, s))
                }),
                labeled_input(t().settings.bottom, &ui.pad_bottom, "px", busy, move |s| {
                    msg(FormatMessage::PaddingChanged(PaddingSide::Bottom, s))
                }),
            ]
            .spacing(6),
        ]
        .spacing(8);

        column![lh_col, crate::ui::hrule(style::BORDER), padding_col]
            .spacing(12)
            .into()
    }

    fn arrange_tab<'a>(&'a self, fmt: &'a BoxFormat, target: Target) -> Element<'a, Message> {
        let ui = &self.format_ui;
        let copy = &t().format;
        let busy = self.busy;
        let locked = fmt.locked;
        let msg = Message::Format;

        let is_in_front = match target {
            Target::Body => !self.format.footer_on_top,
            Target::Footer => self.format.footer_on_top,
            Target::Element(id) => self
                .slides
                .get(self.selected)
                .and_then(|s| s.elements.last().map(|el| el.id() == id))
                .unwrap_or(false),
        };
        let can_back = !busy && is_in_front;
        let can_front = !busy && !is_in_front;

        let z_order = column![
            row![
                order_btn(
                    copy.send_to_back,
                    can_back,
                    msg(FormatMessage::Order(OrderAction::Back)),
                ),
                order_btn(
                    copy.bring_to_front,
                    can_front,
                    msg(FormatMessage::Order(OrderAction::Front)),
                ),
            ]
            .spacing(4),
            row![
                order_btn(
                    copy.send_backward,
                    can_back,
                    msg(FormatMessage::Order(OrderAction::Backward)),
                ),
                order_btn(
                    copy.bring_forward,
                    can_front,
                    msg(FormatMessage::Order(OrderAction::Forward)),
                ),
            ]
            .spacing(4),
        ]
        .spacing(4);

        let align_grid = column![
            label(copy.canvas_align, 11.0, style::SEMIBOLD, style::TEXT_3),
            row![
                align_glyph_btn(CanvasAlign::Left, !busy && !locked),
                align_glyph_btn(CanvasAlign::CenterH, !busy && !locked),
                align_glyph_btn(CanvasAlign::Right, !busy && !locked),
                crate::ui::vrule(16.0),
                align_glyph_btn(CanvasAlign::Top, !busy && !locked),
                align_glyph_btn(CanvasAlign::CenterV, !busy && !locked),
                align_glyph_btn(CanvasAlign::Bottom, !busy && !locked),
            ]
            .spacing(3)
            .align_y(Center),
            row![
                align_glyph_btn(CanvasAlign::CenterBoth, !busy && !locked),
                align_glyph_btn(CanvasAlign::FitSafe, !busy && !locked),
                align_glyph_btn(CanvasAlign::FullWidth, !busy && !locked),
            ]
            .spacing(3),
        ]
        .spacing(6);

        let dim_disabled = busy || locked;
        let dims = column![
            label(copy.dimensions, 11.0, style::SEMIBOLD, style::TEXT_3),
            row![
                labeled_input(
                    t().settings.left,
                    &ui.dim_left,
                    "px",
                    dim_disabled,
                    move |s| msg(FormatMessage::DimChanged(DimField::Left, s)),
                ),
                labeled_input(copy.width, &ui.dim_width, "px", dim_disabled, move |s| {
                    msg(FormatMessage::DimChanged(DimField::Width, s))
                }),
            ]
            .spacing(6),
            row![
                labeled_input(
                    t().settings.top,
                    &ui.dim_top,
                    "px",
                    dim_disabled,
                    move |s| msg(FormatMessage::DimChanged(DimField::Top, s)),
                ),
                labeled_input(copy.height, &ui.dim_height, "px", dim_disabled, move |s| {
                    msg(FormatMessage::DimChanged(DimField::Height, s))
                }),
            ]
            .spacing(6),
            checkbox(ui.constrain_proportions)
                .label(copy.constrain_proportions)
                .size(14)
                .text_size(12)
                .on_toggle_maybe(
                    (!busy).then_some(move |v| msg(FormatMessage::ToggleConstrainProportions(v))),
                ),
        ]
        .spacing(8);

        let lock_row = row![
            segmented_btn(
                copy.lock,
                locked,
                !busy && !locked,
                msg(FormatMessage::SetLocked(true)),
            ),
            segmented_btn(
                copy.unlock,
                !locked,
                !busy && locked,
                msg(FormatMessage::SetLocked(false)),
            ),
        ]
        .spacing(6);

        let mut col = column![
            z_order,
            crate::ui::hrule(style::BORDER),
            align_grid,
            crate::ui::hrule(style::BORDER),
            dims,
            crate::ui::hrule(style::BORDER),
            lock_row,
        ]
        .spacing(10);

        if locked {
            col = col.push(text(copy.locked_hint).size(11.0).color(style::LOCKED));
        }

        col.into()
    }
}

fn font_spec(family: &str) -> FontSpec {
    FontSpec {
        family: family.into(),
        weight: FontWeight::Normal,
    }
}
