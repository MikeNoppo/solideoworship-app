use std::ops::RangeInclusive;

use sdw_core::format::{
    BORDER_WIDTH, BOX_PADDING, BoxBorder, BoxFill, BoxFormat, BoxShadow, CORNER_RADIUS, OPACITY,
    OUTLINE_WIDTH, SHADOW_BLUR, SHADOW_OFFSET, TextOutline, TextShadow, TextShadowOverride,
    TextSize,
};
use sdw_core::slide::{MIN_BOX_SIZE, SlideBox};
use sdw_core::theme::{
    BODY_SIZE, CANVAS_WIDTH, FOOTER_SIZE, FontWeight, LINE_HEIGHT, Rgb, SlideTheme,
};

use super::{
    BorderMode, BoxShadowMode, ColorSlot, DimField, FillMode, FormatMessage, FormatState,
    OrderAction, PaddingSide, TextShadowMode, TextSizeMode, align_box_on_canvas, box_format,
    box_format_mut, pct_string, round_string,
};
use crate::editor::Editor;
use crate::editor::canvas::Target;
use crate::editor::history::EditGroup;
use crate::render::slide;

impl Editor {
    pub(in crate::editor) fn apply_format(&mut self, msg: FormatMessage) {
        let target = self.format_target();
        let theme = self.style.theme.clone();
        let size_range = match target {
            Target::Body | Target::Element(_) => &BODY_SIZE,
            Target::Footer => &FOOTER_SIZE,
        };
        let default_size = match target {
            Target::Body | Target::Element(_) => theme.body_size,
            Target::Footer => theme.footer_size,
        };
        let default_lh = match target {
            Target::Body | Target::Element(_) => theme.line_height,
            Target::Footer => 1.3,
        };

        match msg {
            FormatMessage::TargetSelected(next) => {
                self.selected_box = Some(next);
                self.editing = None;
                self.history.break_group();
                self.format_ui.font_picker_open = false;
                self.sync_format_inputs();
            }
            FormatMessage::TabSelected(tab) => {
                self.format_ui.tab = tab;
                self.format_ui.font_picker_open = false;
            }
            FormatMessage::TextSubTabSelected(sub) => {
                self.format_ui.text_subtab = sub;
                self.format_ui.font_picker_open = false;
            }
            FormatMessage::ToggleSection(kind) => {
                self.format_ui.toggle_section(kind);
            }
            FormatMessage::ToggleFontPicker => {
                self.format_ui.font_picker_open = !self.format_ui.font_picker_open;
            }
            FormatMessage::FontQueryChanged(query) => {
                self.format_ui.font_query = query;
            }
            FormatMessage::ToggleConstrainProportions(constrain) => {
                self.format_ui.constrain_proportions = constrain;
            }
            FormatMessage::CommitInput => {
                self.history.break_group();
                self.sync_format_inputs();
            }
            FormatMessage::ResetTarget => {
                self.commit_format_discrete(|fmt| *fmt = BoxFormat::default());
            }
            FormatMessage::FillMode(mode) => {
                self.commit_format_discrete(|fmt| {
                    fmt.fill = match mode {
                        FillMode::Default => None,
                        FillMode::None => Some(BoxFill::None),
                        FillMode::Solid => Some(BoxFill::Solid {
                            color: Rgb::new(0.0, 0.0, 0.0),
                            opacity: 0.7,
                        }),
                    };
                });
            }
            FormatMessage::FillOpacity(pct) => {
                self.commit_opacity_slider(
                    pct,
                    |ui| &mut ui.fill_opacity,
                    |fmt, alpha| {
                        if let Some(BoxFill::Solid { opacity, .. }) = &mut fmt.fill {
                            *opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::FillOpacityInput(raw) => {
                self.commit_opacity_input(
                    raw,
                    |ui| &mut ui.fill_opacity,
                    |fmt, alpha| {
                        if let Some(BoxFill::Solid { opacity, .. }) = &mut fmt.fill {
                            *opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::BorderMode(mode) => {
                self.commit_format_discrete(|fmt| {
                    fmt.border = match mode {
                        BorderMode::None => None,
                        BorderMode::Solid => Some(BoxBorder::default()),
                    };
                });
            }
            FormatMessage::BorderWidth(raw) => {
                self.commit_clamped_input(
                    raw,
                    &BORDER_WIDTH,
                    |ui| &mut ui.border_width,
                    |fmt, width| {
                        if let Some(border) = &mut fmt.border {
                            border.width = width;
                        }
                    },
                );
            }
            FormatMessage::BorderRadius(raw) => {
                self.commit_clamped_input(
                    raw,
                    &CORNER_RADIUS,
                    |ui| &mut ui.border_radius,
                    |fmt, radius| {
                        if let Some(border) = &mut fmt.border {
                            border.radius = radius;
                        }
                    },
                );
            }
            FormatMessage::BoxShadowMode(mode) => {
                self.commit_format_discrete(|fmt| {
                    fmt.shadow = match mode {
                        BoxShadowMode::None => None,
                        BoxShadowMode::Drop => Some(BoxShadow::default()),
                    };
                });
            }
            FormatMessage::BoxShadowOpacity(pct) => {
                self.commit_opacity_slider(
                    pct,
                    |ui| &mut ui.box_shadow_opacity,
                    |fmt, alpha| {
                        if let Some(shadow) = &mut fmt.shadow {
                            shadow.opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::BoxShadowOpacityInput(raw) => {
                self.commit_opacity_input(
                    raw,
                    |ui| &mut ui.box_shadow_opacity,
                    |fmt, alpha| {
                        if let Some(shadow) = &mut fmt.shadow {
                            shadow.opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::BoxShadowBlur(raw) => {
                self.commit_clamped_input(
                    raw,
                    &SHADOW_BLUR,
                    |ui| &mut ui.box_shadow_blur,
                    |fmt, blur| {
                        if let Some(shadow) = &mut fmt.shadow {
                            shadow.blur = blur;
                        }
                    },
                );
            }
            FormatMessage::BoxShadowOffsetX(raw) => {
                self.commit_clamped_input(
                    raw,
                    &SHADOW_OFFSET,
                    |ui| &mut ui.box_shadow_x,
                    |fmt, offset| {
                        if let Some(shadow) = &mut fmt.shadow {
                            shadow.offset_x = offset;
                        }
                    },
                );
            }
            FormatMessage::BoxShadowOffsetY(raw) => {
                self.commit_clamped_input(
                    raw,
                    &SHADOW_OFFSET,
                    |ui| &mut ui.box_shadow_y,
                    |fmt, offset| {
                        if let Some(shadow) = &mut fmt.shadow {
                            shadow.offset_y = offset;
                        }
                    },
                );
            }
            FormatMessage::ElementOpacity(pct) => {
                self.commit_opacity_slider(
                    pct,
                    |ui| &mut ui.element_opacity,
                    |fmt, alpha| fmt.opacity = alpha,
                );
            }
            FormatMessage::ElementOpacityInput(raw) => {
                self.commit_opacity_input(
                    raw,
                    |ui| &mut ui.element_opacity,
                    |fmt, alpha| fmt.opacity = alpha,
                );
            }
            FormatMessage::ColorHexChanged(slot, raw) => {
                *hex_buffer_mut(&mut self.format_ui, slot) = raw.clone();
                if let Some(rgb) = Rgb::from_hex(raw.trim()) {
                    self.commit_format_grouped(EditGroup::FormatHex, |fmt| {
                        apply_slot_color(fmt, slot, rgb);
                    });
                }
            }
            FormatMessage::ColorPresetPicked(slot, rgb) => {
                self.commit_format_discrete(|fmt| apply_slot_color(fmt, slot, rgb));
            }
            FormatMessage::ResetTextColor => {
                self.commit_format_discrete(|fmt| fmt.text.color = None);
            }
            FormatMessage::FontFamilyPicked(family) => {
                self.format_ui.font_picker_open = false;
                self.commit_format_discrete(|fmt| fmt.text.font_family = family.map(Box::from));
            }
            FormatMessage::TextSizeMode(mode) => {
                self.commit_format_discrete(|fmt| {
                    fmt.text.font_size = match mode {
                        TextSizeMode::Theme => None,
                        TextSizeMode::AutoFit => Some(TextSize::AutoFit),
                        TextSizeMode::Fixed => Some(TextSize::Fixed(default_size)),
                    };
                });
            }
            FormatMessage::TextSizeInput(raw) => {
                self.commit_clamped_input(
                    raw,
                    size_range,
                    |ui| &mut ui.font_size,
                    |fmt, px| fmt.text.font_size = Some(TextSize::Fixed(px)),
                );
            }
            FormatMessage::TextSizeStep(delta) => {
                let box_rect = self.active_box_rect(&theme, target);
                let current_px = match box_format(&self.format, target).text.font_size {
                    Some(TextSize::Fixed(px)) => px,
                    _ => self
                        .deck
                        .slides
                        .get(self.selected)
                        .map(|s| {
                            slide::resolved_box_text_style(
                                s,
                                target == Target::Footer,
                                &theme,
                                box_rect,
                            )
                            .size
                        })
                        .unwrap_or(default_size),
                };
                let next = (current_px + delta).clamp(*size_range.start(), *size_range.end());
                self.commit_format_discrete(|fmt| {
                    fmt.text.font_size = Some(TextSize::Fixed(next));
                });
            }
            FormatMessage::ToggleBold => {
                let default_weight = match target {
                    Target::Body | Target::Element(_) => theme.body_font.weight,
                    Target::Footer => theme.footer_font.weight,
                };
                self.commit_format_discrete(|fmt| {
                    let is_bold =
                        fmt.text.font_weight.unwrap_or(default_weight) == FontWeight::Bold;
                    fmt.text.font_weight = if is_bold {
                        if default_weight == FontWeight::Bold {
                            Some(FontWeight::Normal)
                        } else {
                            None
                        }
                    } else {
                        Some(FontWeight::Bold)
                    };
                });
            }
            FormatMessage::ToggleItalic => {
                self.commit_format_discrete(|fmt| fmt.text.italic = !fmt.text.italic);
            }
            FormatMessage::ToggleUnderline => {
                self.commit_format_discrete(|fmt| fmt.text.underline = !fmt.text.underline);
            }
            FormatMessage::StepIndent(delta) => {
                self.commit_format_discrete(|fmt| {
                    fmt.text.padding.left = (fmt.text.padding.left + delta)
                        .clamp(*BOX_PADDING.start(), *BOX_PADDING.end());
                });
            }
            FormatMessage::AlignX(ax) => {
                self.commit_format_discrete(|fmt| fmt.text.align_x = ax);
            }
            FormatMessage::AlignY(ay) => {
                self.commit_format_discrete(|fmt| fmt.text.align_y = ay);
            }
            FormatMessage::OutlineEnabled(enabled) => {
                self.commit_format_discrete(|fmt| {
                    fmt.text.outline = enabled.then(TextOutline::default);
                });
            }
            FormatMessage::OutlineWidth(raw) => {
                self.commit_clamped_input(
                    raw,
                    &OUTLINE_WIDTH,
                    |ui| &mut ui.outline_width,
                    |fmt, width| {
                        if let Some(outline) = &mut fmt.text.outline {
                            outline.width = width;
                        }
                    },
                );
            }
            FormatMessage::TextShadowMode(mode) => {
                self.commit_format_discrete(|fmt| {
                    fmt.text.shadow = match mode {
                        TextShadowMode::Theme => None,
                        TextShadowMode::None => Some(TextShadowOverride::None),
                        TextShadowMode::Drop => {
                            Some(TextShadowOverride::Drop(TextShadow::default()))
                        }
                    };
                });
            }
            FormatMessage::TextShadowOpacity(pct) => {
                self.commit_opacity_slider(
                    pct,
                    |ui| &mut ui.text_shadow_opacity,
                    |fmt, alpha| {
                        if let Some(TextShadowOverride::Drop(shadow)) = &mut fmt.text.shadow {
                            shadow.opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::TextShadowOpacityInput(raw) => {
                self.commit_opacity_input(
                    raw,
                    |ui| &mut ui.text_shadow_opacity,
                    |fmt, alpha| {
                        if let Some(TextShadowOverride::Drop(shadow)) = &mut fmt.text.shadow {
                            shadow.opacity = alpha;
                        }
                    },
                );
            }
            FormatMessage::TextShadowOffsetX(raw) => {
                self.commit_clamped_input(
                    raw,
                    &SHADOW_OFFSET,
                    |ui| &mut ui.text_shadow_x,
                    |fmt, offset| {
                        if let Some(TextShadowOverride::Drop(shadow)) = &mut fmt.text.shadow {
                            shadow.offset_x = offset;
                        }
                    },
                );
            }
            FormatMessage::TextShadowOffsetY(raw) => {
                self.commit_clamped_input(
                    raw,
                    &SHADOW_OFFSET,
                    |ui| &mut ui.text_shadow_y,
                    |fmt, offset| {
                        if let Some(TextShadowOverride::Drop(shadow)) = &mut fmt.text.shadow {
                            shadow.offset_y = offset;
                        }
                    },
                );
            }
            FormatMessage::BulletStyle(style) => {
                self.commit_format_discrete(|fmt| fmt.text.bullets = style);
            }
            FormatMessage::ToggleLineHeightFixed(fixed) => {
                self.commit_format_discrete(|fmt| {
                    fmt.text.line_height =
                        fixed.then(|| fmt.text.line_height.unwrap_or(default_lh));
                });
            }
            FormatMessage::LineHeightChanged(lh) => {
                let clamped = lh.clamp(*LINE_HEIGHT.start(), *LINE_HEIGHT.end());
                self.format_ui.line_height = format!("{clamped:.2}");
                self.commit_format_grouped(EditGroup::FormatSlider, |fmt| {
                    fmt.text.line_height = Some(clamped);
                });
            }
            FormatMessage::LineHeightInput(raw) => {
                self.commit_clamped_input(
                    raw,
                    &LINE_HEIGHT,
                    |ui| &mut ui.line_height,
                    |fmt, clamped| fmt.text.line_height = Some(clamped),
                );
            }
            FormatMessage::PaddingChanged(side, raw) => {
                self.commit_clamped_input(
                    raw,
                    &BOX_PADDING,
                    |ui| match side {
                        PaddingSide::Left => &mut ui.pad_left,
                        PaddingSide::Right => &mut ui.pad_right,
                        PaddingSide::Top => &mut ui.pad_top,
                        PaddingSide::Bottom => &mut ui.pad_bottom,
                    },
                    |fmt, px| match side {
                        PaddingSide::Left => fmt.text.padding.left = px,
                        PaddingSide::Right => fmt.text.padding.right = px,
                        PaddingSide::Top => fmt.text.padding.top = px,
                        PaddingSide::Bottom => fmt.text.padding.bottom = px,
                    },
                );
            }
            FormatMessage::Order(action) => {
                let footer_on_top = match (target, action) {
                    (Target::Body, OrderAction::Front | OrderAction::Forward)
                    | (Target::Footer, OrderAction::Back | OrderAction::Backward) => false,
                    (Target::Footer, OrderAction::Front | OrderAction::Forward)
                    | (Target::Body, OrderAction::Back | OrderAction::Backward) => true,
                    (Target::Element(_), _) => return,
                };
                if self.format.footer_on_top != footer_on_top {
                    self.push_history();
                    self.format.footer_on_top = footer_on_top;
                    self.notice = None;
                    self.recompile();
                }
            }
            FormatMessage::Align(align) => {
                if box_format(&self.format, target).locked || self.selected >= self.slides.len() {
                    return;
                }
                let next = align_box_on_canvas(
                    self.active_box_rect(&theme, target),
                    &theme,
                    target,
                    align,
                );
                self.push_history();
                self.set_selected_box_rect(target, next);
                self.sync_format_inputs();
                self.recompile();
            }
            FormatMessage::DimChanged(field, raw) => {
                self.apply_dim_change(target, &theme, field, raw);
            }
            FormatMessage::SetLocked(locked) => {
                if box_format(&self.format, target).locked != locked {
                    self.commit_format_discrete(|fmt| fmt.locked = locked);
                }
            }
        }
    }

    fn apply_dim_change(
        &mut self,
        target: Target,
        theme: &SlideTheme,
        field: DimField,
        raw: String,
    ) {
        *match field {
            DimField::Left => &mut self.format_ui.dim_left,
            DimField::Top => &mut self.format_ui.dim_top,
            DimField::Width => &mut self.format_ui.dim_width,
            DimField::Height => &mut self.format_ui.dim_height,
        } = raw.clone();
        if box_format(&self.format, target).locked || self.selected >= self.slides.len() {
            return;
        }
        let Some(val) = parse_f32(&raw) else {
            return;
        };
        let canvas_h = theme.layout.height();
        let current = self.active_box_rect(theme, target).clamped();
        let prev_w_px = (current.width * CANVAS_WIDTH).max(1.0);
        let prev_h_px = (current.height * canvas_h).max(1.0);
        let mut next = current;
        match field {
            DimField::Left => {
                next.x = (val / CANVAS_WIDTH).clamp(0.0, 1.0 - current.width);
            }
            DimField::Top => {
                next.y = (val / canvas_h).clamp(0.0, 1.0 - current.height);
            }
            DimField::Width => {
                let w_norm = (val / CANVAS_WIDTH).clamp(MIN_BOX_SIZE, 1.0 - next.x);
                next.width = w_norm;
                if self.format_ui.constrain_proportions && prev_w_px > 0.0 {
                    let h_px = (w_norm * CANVAS_WIDTH) * (prev_h_px / prev_w_px);
                    next.height = (h_px / canvas_h).clamp(MIN_BOX_SIZE, 1.0 - next.y);
                    self.format_ui.dim_height = round_string(next.height * canvas_h);
                }
            }
            DimField::Height => {
                let h_norm = (val / canvas_h).clamp(MIN_BOX_SIZE, 1.0 - next.y);
                next.height = h_norm;
                if self.format_ui.constrain_proportions && prev_h_px > 0.0 {
                    let w_px = (h_norm * canvas_h) * (prev_w_px / prev_h_px);
                    next.width = (w_px / CANVAS_WIDTH).clamp(MIN_BOX_SIZE, 1.0 - next.x);
                    self.format_ui.dim_width = round_string(next.width * CANVAS_WIDTH);
                }
            }
        }
        let next = next.clamped();
        self.history
            .begin_group(EditGroup::FormatDimension, self.snapshot());
        self.set_selected_box_rect(target, next);
        self.recompile();
    }

    fn commit_opacity_slider(
        &mut self,
        pct: f32,
        buffer: impl FnOnce(&mut FormatState) -> &mut String,
        mutate: impl FnOnce(&mut BoxFormat, f32),
    ) {
        let alpha = pct_to_opacity(pct);
        *buffer(&mut self.format_ui) = pct_string(alpha);
        self.commit_format_grouped(EditGroup::FormatSlider, |fmt| mutate(fmt, alpha));
    }

    fn commit_opacity_input(
        &mut self,
        raw: String,
        buffer: impl FnOnce(&mut FormatState) -> &mut String,
        mutate: impl FnOnce(&mut BoxFormat, f32),
    ) {
        *buffer(&mut self.format_ui) = raw.clone();
        if let Some(pct) = parse_f32(&raw) {
            let alpha = pct_to_opacity(pct);
            self.commit_format_grouped(EditGroup::FormatSlider, |fmt| mutate(fmt, alpha));
        }
    }

    fn commit_clamped_input(
        &mut self,
        raw: String,
        range: &RangeInclusive<f32>,
        buffer: impl FnOnce(&mut FormatState) -> &mut String,
        mutate: impl FnOnce(&mut BoxFormat, f32),
    ) {
        *buffer(&mut self.format_ui) = raw.clone();
        if let Some(val) = parse_f32(&raw) {
            let clamped = val.clamp(*range.start(), *range.end());
            self.commit_format_grouped(EditGroup::FormatSlider, |fmt| mutate(fmt, clamped));
        }
    }

    fn commit_format_discrete(&mut self, mutate: impl FnOnce(&mut BoxFormat)) {
        let target = self.format_target();
        self.push_history();
        mutate(box_format_mut(&mut self.format, target));
        self.notice = None;
        self.sync_format_inputs();
        self.recompile();
    }

    fn commit_format_grouped(&mut self, group: EditGroup, mutate: impl FnOnce(&mut BoxFormat)) {
        let target = self.format_target();
        let before = self.snapshot();
        self.history.begin_group(group, before);
        mutate(box_format_mut(&mut self.format, target));
        self.notice = None;
        self.recompile();
    }

    fn set_selected_box_rect(&mut self, target: Target, rect: SlideBox) {
        if let Some(slide) = self.slides.get_mut(self.selected) {
            match target {
                Target::Body => slide.body_box = Some(rect.clamped()),
                Target::Footer => slide.footer_box = Some(rect.clamped()),
                Target::Element(id) => {
                    if let Some(el) = slide.elements.iter_mut().find(|el| el.id() == id) {
                        el.set_bounds(rect);
                    }
                }
            }
            self.customized = true;
            self.notice = None;
        }
    }
}

fn parse_f32(raw: &str) -> Option<f32> {
    let value: f32 = raw.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

fn pct_to_opacity(pct: f32) -> f32 {
    (pct / 100.0).clamp(*OPACITY.start(), *OPACITY.end())
}

fn hex_buffer_mut(ui: &mut FormatState, slot: ColorSlot) -> &mut String {
    match slot {
        ColorSlot::Fill => &mut ui.fill_hex,
        ColorSlot::Border => &mut ui.border_hex,
        ColorSlot::BoxShadow => &mut ui.box_shadow_hex,
        ColorSlot::Text => &mut ui.text_hex,
        ColorSlot::Outline => &mut ui.outline_hex,
        ColorSlot::TextShadow => &mut ui.text_shadow_hex,
    }
}

fn apply_slot_color(fmt: &mut BoxFormat, slot: ColorSlot, rgb: Rgb) {
    let rgb = rgb.clamped();
    match slot {
        ColorSlot::Fill => {
            if let Some(BoxFill::Solid { color, .. }) = &mut fmt.fill {
                *color = rgb;
            }
        }
        ColorSlot::Border => {
            if let Some(border) = &mut fmt.border {
                border.color = rgb;
            }
        }
        ColorSlot::BoxShadow => {
            if let Some(shadow) = &mut fmt.shadow {
                shadow.color = rgb;
            }
        }
        ColorSlot::Text => {
            fmt.text.color = Some(rgb);
        }
        ColorSlot::Outline => {
            if let Some(outline) = &mut fmt.text.outline {
                outline.color = rgb;
            }
        }
        ColorSlot::TextShadow => {
            if let Some(TextShadowOverride::Drop(shadow)) = &mut fmt.text.shadow {
                shadow.color = rgb;
            }
        }
    }
}
