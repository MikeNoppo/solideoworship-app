mod update;
mod view;
mod widgets;

use sdw_core::format::{
    BoxFill, BoxFormat, BulletStyle, SlideFormat, TextShadow, TextShadowOverride, TextSize,
    VerticalAlign,
};
use sdw_core::slide::SlideBox;
use sdw_core::theme::{CANVAS_WIDTH, Rgb, SlideTheme, TextAlign};

use super::Editor;
use super::canvas::Target;

pub(super) const FORMAT_PANEL_W: f32 = 252.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatTab {
    #[default]
    Style,
    Text,
    Arrange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextSubTab {
    #[default]
    Style,
    Layout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Fill,
    Border,
    BoxShadow,
    Font,
    Outline,
    TextShadow,
    Bullets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    Default,
    None,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderMode {
    None,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxShadowMode {
    None,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSizeMode {
    Theme,
    AutoFit,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextShadowMode {
    Theme,
    None,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSlot {
    Fill,
    Border,
    BoxShadow,
    Text,
    Outline,
    TextShadow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderAction {
    Back,
    Front,
    Backward,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasAlign {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
    CenterBoth,
    FitSafe,
    FullWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimField {
    Left,
    Top,
    Width,
    Height,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaddingSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone)]
pub enum FormatMessage {
    TargetSelected(Target),
    TabSelected(FormatTab),
    TextSubTabSelected(TextSubTab),
    ToggleSection(SectionKind),
    ResetTarget,
    FillMode(FillMode),
    FillOpacity(f32),
    FillOpacityInput(String),
    BorderMode(BorderMode),
    BorderWidth(String),
    BorderRadius(String),
    BoxShadowMode(BoxShadowMode),
    BoxShadowOpacity(f32),
    BoxShadowOpacityInput(String),
    BoxShadowBlur(String),
    BoxShadowOffsetX(String),
    BoxShadowOffsetY(String),
    ElementOpacity(f32),
    ElementOpacityInput(String),
    ColorHexChanged(ColorSlot, String),
    ColorPresetPicked(ColorSlot, Rgb),
    ResetTextColor,
    ToggleFontPicker,
    FontQueryChanged(String),
    FontFamilyPicked(Option<String>),
    TextSizeMode(TextSizeMode),
    TextSizeInput(String),
    TextSizeStep(f32),
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    StepIndent(f32),
    AlignX(Option<TextAlign>),
    AlignY(Option<VerticalAlign>),
    OutlineEnabled(bool),
    OutlineWidth(String),
    TextShadowMode(TextShadowMode),
    TextShadowOpacity(f32),
    TextShadowOpacityInput(String),
    TextShadowOffsetX(String),
    TextShadowOffsetY(String),
    BulletStyle(BulletStyle),
    ToggleLineHeightFixed(bool),
    LineHeightChanged(f32),
    LineHeightInput(String),
    PaddingChanged(PaddingSide, String),
    Order(OrderAction),
    Align(CanvasAlign),
    DimChanged(DimField, String),
    ToggleConstrainProportions(bool),
    SetLocked(bool),
    CommitInput,
}

#[derive(Debug, Clone)]
pub(super) struct FormatState {
    pub tab: FormatTab,
    pub text_subtab: TextSubTab,
    pub fill_open: bool,
    pub border_open: bool,
    pub box_shadow_open: bool,
    pub font_open: bool,
    pub outline_open: bool,
    pub text_shadow_open: bool,
    pub bullets_open: bool,
    pub font_picker_open: bool,
    pub font_query: String,
    pub constrain_proportions: bool,
    pub fill_hex: String,
    pub fill_opacity: String,
    pub border_hex: String,
    pub border_width: String,
    pub border_radius: String,
    pub box_shadow_hex: String,
    pub box_shadow_opacity: String,
    pub box_shadow_blur: String,
    pub box_shadow_x: String,
    pub box_shadow_y: String,
    pub element_opacity: String,
    pub font_size: String,
    pub text_hex: String,
    pub outline_hex: String,
    pub outline_width: String,
    pub text_shadow_hex: String,
    pub text_shadow_opacity: String,
    pub text_shadow_x: String,
    pub text_shadow_y: String,
    pub line_height: String,
    pub pad_left: String,
    pub pad_right: String,
    pub pad_top: String,
    pub pad_bottom: String,
    pub dim_left: String,
    pub dim_top: String,
    pub dim_width: String,
    pub dim_height: String,
}

impl Default for FormatState {
    fn default() -> Self {
        Self {
            tab: FormatTab::Style,
            text_subtab: TextSubTab::Style,
            fill_open: true,
            border_open: true,
            box_shadow_open: true,
            font_open: true,
            outline_open: false,
            text_shadow_open: false,
            bullets_open: false,
            font_picker_open: false,
            font_query: String::new(),
            constrain_proportions: false,
            fill_hex: String::new(),
            fill_opacity: String::new(),
            border_hex: String::new(),
            border_width: String::new(),
            border_radius: String::new(),
            box_shadow_hex: String::new(),
            box_shadow_opacity: String::new(),
            box_shadow_blur: String::new(),
            box_shadow_x: String::new(),
            box_shadow_y: String::new(),
            element_opacity: String::new(),
            font_size: String::new(),
            text_hex: String::new(),
            outline_hex: String::new(),
            outline_width: String::new(),
            text_shadow_hex: String::new(),
            text_shadow_opacity: String::new(),
            text_shadow_x: String::new(),
            text_shadow_y: String::new(),
            line_height: String::new(),
            pad_left: String::new(),
            pad_right: String::new(),
            pad_top: String::new(),
            pad_bottom: String::new(),
            dim_left: String::new(),
            dim_top: String::new(),
            dim_width: String::new(),
            dim_height: String::new(),
        }
    }
}

impl FormatState {
    pub fn sync_from(
        &mut self,
        fmt: &BoxFormat,
        rect: SlideBox,
        canvas_h: f32,
        default_size: f32,
        default_lh: f32,
        default_text_color: Rgb,
    ) {
        let (fill_color, fill_alpha) = match fmt.fill {
            Some(BoxFill::Solid { color, opacity }) => (color, opacity),
            _ => (Rgb::new(0.0, 0.0, 0.0), 0.7),
        };
        self.fill_hex = fill_color.to_hex();
        self.fill_opacity = pct_string(fill_alpha);

        let border = fmt.border.unwrap_or_default();
        self.border_hex = border.color.to_hex();
        self.border_width = round_string(border.width);
        self.border_radius = round_string(border.radius);

        let bshadow = fmt.shadow.unwrap_or_default();
        self.box_shadow_hex = bshadow.color.to_hex();
        self.box_shadow_opacity = pct_string(bshadow.opacity);
        self.box_shadow_blur = round_string(bshadow.blur);
        self.box_shadow_x = round_string(bshadow.offset_x);
        self.box_shadow_y = round_string(bshadow.offset_y);

        self.element_opacity = pct_string(fmt.opacity);

        let text = &fmt.text;
        let resolved_size = match text.font_size {
            Some(TextSize::Fixed(px)) => px,
            _ => default_size,
        };
        self.font_size = round_string(resolved_size);
        self.text_hex = text.color.unwrap_or(default_text_color).to_hex();

        let outline = text.outline.unwrap_or_default();
        self.outline_hex = outline.color.to_hex();
        self.outline_width = round_string(outline.width);

        let tshadow = match text.shadow {
            Some(TextShadowOverride::Drop(s)) => s,
            _ => TextShadow::default(),
        };
        self.text_shadow_hex = tshadow.color.to_hex();
        self.text_shadow_opacity = pct_string(tshadow.opacity);
        self.text_shadow_x = round_string(tshadow.offset_x);
        self.text_shadow_y = round_string(tshadow.offset_y);

        self.line_height = format!("{:.2}", text.line_height.unwrap_or(default_lh));
        self.pad_left = round_string(text.padding.left);
        self.pad_right = round_string(text.padding.right);
        self.pad_top = round_string(text.padding.top);
        self.pad_bottom = round_string(text.padding.bottom);

        self.dim_left = round_string(rect.x * CANVAS_WIDTH);
        self.dim_top = round_string(rect.y * canvas_h);
        self.dim_width = round_string(rect.width * CANVAS_WIDTH);
        self.dim_height = round_string(rect.height * canvas_h);
    }

    pub fn toggle_section(&mut self, kind: SectionKind) {
        let target = match kind {
            SectionKind::Fill => &mut self.fill_open,
            SectionKind::Border => &mut self.border_open,
            SectionKind::BoxShadow => &mut self.box_shadow_open,
            SectionKind::Font => &mut self.font_open,
            SectionKind::Outline => &mut self.outline_open,
            SectionKind::TextShadow => &mut self.text_shadow_open,
            SectionKind::Bullets => &mut self.bullets_open,
        };
        *target = !*target;
    }
}

pub(super) fn box_format_mut(format: &mut SlideFormat, target: Target) -> &mut BoxFormat {
    match target {
        Target::Body | Target::Element(_) => &mut format.body,
        Target::Footer => &mut format.footer,
    }
}

pub(super) fn box_format(format: &SlideFormat, target: Target) -> &BoxFormat {
    match target {
        Target::Body | Target::Element(_) => &format.body,
        Target::Footer => &format.footer,
    }
}

pub(super) fn pct_string(fraction: f32) -> String {
    ((fraction * 100.0).round() as i32).to_string()
}

fn round_string(value: f32) -> String {
    (value.round() as i32).to_string()
}

pub(super) fn align_box_on_canvas(
    rect: SlideBox,
    theme: &SlideTheme,
    target: Target,
    align: CanvasAlign,
) -> SlideBox {
    let rect = rect.clamped();
    match align {
        CanvasAlign::Left => SlideBox::new(0.0, rect.y, rect.width, rect.height),
        CanvasAlign::CenterH => {
            SlideBox::new((1.0 - rect.width) * 0.5, rect.y, rect.width, rect.height)
        }
        CanvasAlign::Right => SlideBox::new(1.0 - rect.width, rect.y, rect.width, rect.height),
        CanvasAlign::Top => SlideBox::new(rect.x, 0.0, rect.width, rect.height),
        CanvasAlign::CenterV => {
            SlideBox::new(rect.x, (1.0 - rect.height) * 0.5, rect.width, rect.height)
        }
        CanvasAlign::Bottom => SlideBox::new(rect.x, 1.0 - rect.height, rect.width, rect.height),
        CanvasAlign::CenterBoth => SlideBox::new(
            (1.0 - rect.width) * 0.5,
            (1.0 - rect.height) * 0.5,
            rect.width,
            rect.height,
        ),
        CanvasAlign::FitSafe => match target {
            Target::Body | Target::Element(_) => SlideBox::from_theme_body(theme),
            Target::Footer => SlideBox::from_theme_footer(theme),
        },
        CanvasAlign::FullWidth => SlideBox::new(0.0, rect.y, 1.0, rect.height),
    }
}

impl Editor {
    pub(super) fn format_target(&self) -> Target {
        self.selected_box.unwrap_or(Target::Body)
    }

    pub(super) fn active_box_rect(&self, theme: &SlideTheme, target: Target) -> SlideBox {
        let current = self.slides.get(self.selected);
        match target {
            Target::Body => current
                .and_then(|s| s.body_box)
                .unwrap_or_else(|| SlideBox::from_theme_body(theme)),
            Target::Footer => current
                .and_then(|s| s.footer_box)
                .unwrap_or_else(|| SlideBox::from_theme_footer(theme)),
            Target::Element(id) => current
                .and_then(|s| s.elements.iter().find(|el| el.id() == id))
                .map(|el| el.bounds())
                .unwrap_or_else(|| SlideBox::from_theme_body(theme)),
        }
    }

    pub(super) fn sync_format_inputs_with(&mut self, theme: &SlideTheme) {
        let target = self.format_target();
        let rect = self.active_box_rect(theme, target);
        let fmt = box_format(&self.format, target);
        let (default_size, default_lh, default_color) = match target {
            Target::Body | Target::Element(_) => (theme.body_size, theme.line_height, theme.body),
            Target::Footer => (theme.footer_size, 1.3, theme.footer),
        };
        self.format_ui.sync_from(
            fmt,
            rect,
            theme.layout.height(),
            default_size,
            default_lh,
            default_color,
        );
    }
}
