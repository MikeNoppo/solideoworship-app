use std::fmt;
use std::ops::RangeInclusive;

use crate::alert::AlertSettings;
use crate::labels::LabelSettings;
use crate::theme::{
    BODY_SIZE, CANVAS_WIDTH, FOOTER_SIZE, LINE_HEIGHT, MARGIN, MAX_CHARS, MAX_LINES, Rgb, Styles,
};
use crate::transition::TransitionSettings;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    pub styles: Styles,
    pub general: GeneralSettings,
    pub output: OutputSettings,
    pub labels: LabelSettings,
    pub transitions: TransitionSettings,
    pub alerts: AlertSettings,
    pub foldback: FoldbackSettings,
}

impl Settings {
    pub fn clamped(mut self) -> Self {
        self.styles = self.styles.clamped();
        self.general = self.general.clamped();
        self.labels = self.labels.clamped();
        self.transitions = self.transitions.clamped();
        self.alerts = self.alerts.clamped();
        self.output.layout = self.output.layout.clamped();
        self.output.logo_background = self.output.logo_background.clamped();
        self.output.monitor = self.output.monitor.filter(MonitorPreference::is_valid);
        self.foldback.monitor = self.foldback.monitor.filter(MonitorPreference::is_valid);

        if [&self.styles.song.theme, &self.styles.scripture.theme]
            .into_iter()
            .any(|theme| self.output.layout.content_area(theme.margin).is_none())
        {
            self.output.layout.margins = ScreenMargins::default();
        }

        self.styles.song.theme.layout = self.output.layout;
        self.styles.scripture.theme.layout = self.output.layout;
        self.styles.media.layout = self.output.layout;
        self
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        self.labels.validate()?;
        self.transitions.validate()?;
        self.alerts.validate()?;
        let themes = [&self.styles.song.theme, &self.styles.scripture.theme];
        let valid_themes = themes.into_iter().all(|theme| {
            BODY_SIZE.contains(&theme.body_size)
                && FOOTER_SIZE.contains(&theme.footer_size)
                && LINE_HEIGHT.contains(&theme.line_height)
                && MARGIN.contains(&theme.margin)
                && [theme.background, theme.body, theme.footer]
                    .into_iter()
                    .all(Rgb::is_valid)
        });
        let margins = self.output.layout.margins;

        if [&self.output.monitor, &self.foldback.monitor]
            .into_iter()
            .flatten()
            .any(|monitor| !monitor.is_valid())
            || !self.output.logo_background.is_valid()
            || !valid_themes
            || !UI_SCALE.contains(&self.general.ui_scale)
            || !MAX_LINES.contains(&self.styles.song.max_lines)
            || !MAX_CHARS.contains(&self.styles.scripture.max_chars)
            || ![margins.left, margins.right, margins.top, margins.bottom]
                .into_iter()
                .all(|value| value.is_finite() && value >= 0.0)
        {
            return Err(SettingsError::InvalidValues);
        }

        if themes
            .into_iter()
            .any(|theme| self.output.layout.content_area(theme.margin).is_none())
        {
            return Err(SettingsError::EmptyContentArea);
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsError {
    InvalidValues,
    EmptyContentArea,
    InvalidLabels,
    ConflictingLabels,
    InvalidTransitions,
    InvalidAlerts,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAlerts => f.write_str("Alert settings contain an invalid value."),
            Self::InvalidTransitions => {
                f.write_str("Transition duration must be 100 to 2000 milliseconds in steps of 50.")
            }
            Self::InvalidLabels => f.write_str("Song label rules contain an invalid value."),
            Self::ConflictingLabels => {
                f.write_str("Song label names, aliases, or shortcuts conflict.")
            }
            Self::InvalidValues => f.write_str("Settings contain an invalid value."),
            Self::EmptyContentArea => {
                f.write_str("The safe margins and padding leave no content area.")
            }
        }
    }
}

impl std::error::Error for SettingsError {}

pub const UI_SCALE: RangeInclusive<u16> = 75..=150;
pub const UI_SCALE_DEFAULT: u16 = 100;
const UI_SCALE_STEPS: [u16; 9] = [75, 80, 90, 100, 110, 120, 130, 140, 150];

pub fn step_ui_scale(current: u16, larger: bool) -> u16 {
    if larger {
        UI_SCALE_STEPS
            .into_iter()
            .find(|&step| step > current)
            .unwrap_or(*UI_SCALE.end())
    } else {
        UI_SCALE_STEPS
            .into_iter()
            .rev()
            .find(|&step| step < current)
            .unwrap_or(*UI_SCALE.start())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneralSettings {
    pub open_output_on_startup: bool,
    pub advance_after_go_live: bool,
    pub shadows: bool,
    pub telemetry: bool,
    pub ui_scale: u16,
}

impl GeneralSettings {
    pub fn clamped(mut self) -> Self {
        self.ui_scale = self.ui_scale.clamp(*UI_SCALE.start(), *UI_SCALE.end());
        self
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            open_output_on_startup: false,
            advance_after_go_live: false,
            shadows: true,
            telemetry: true,
            ui_scale: UI_SCALE_DEFAULT,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputSettings {
    pub monitor: Option<MonitorPreference>,
    pub layout: OutputLayout,
    pub logo_background: Rgb,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            monitor: None,
            layout: OutputLayout::default(),
            logo_background: Rgb::from_rgb8(20, 20, 22),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FoldbackSettings {
    pub monitor: Option<MonitorPreference>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorPreference {
    pub backend_name: Box<str>,
    pub friendly_name: Box<str>,
    pub width: u32,
    pub height: u32,
}

impl MonitorPreference {
    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && !self.backend_name.trim().is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasFormat {
    #[default]
    Wide,
    Standard,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScreenMargins {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OutputLayout {
    pub format: CanvasFormat,
    pub margins: ScreenMargins,
}

impl OutputLayout {
    pub fn clamped(mut self) -> Self {
        if self.content_area(0.0).is_none() {
            self.margins = ScreenMargins::default();
        }

        self
    }

    pub fn ratio(self) -> f32 {
        match self.format {
            CanvasFormat::Wide => 16.0 / 9.0,
            CanvasFormat::Standard => 4.0 / 3.0,
        }
    }

    pub fn height(self) -> f32 {
        CANVAS_WIDTH / self.ratio()
    }

    pub fn content_area(self, padding: f32) -> Option<ContentArea> {
        if ![
            self.margins.left,
            self.margins.right,
            self.margins.top,
            self.margins.bottom,
            padding,
        ]
        .into_iter()
        .all(|value| value.is_finite() && value >= 0.0)
        {
            return None;
        }

        let width = CANVAS_WIDTH - self.margins.left - self.margins.right - 2.0 * padding;
        let height = self.height() - self.margins.top - self.margins.bottom - 2.0 * padding;

        (width > 0.0 && height > 0.0).then_some(ContentArea {
            x: self.margins.left + padding,
            y: self.margins.top + padding,
            width,
            height,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContentArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSpec {
    pub family: Box<str>,
    pub weight: FontWeight,
}

impl FontSpec {
    pub fn clamped(mut self) -> Self {
        if self.family.trim().is_empty() {
            self.family = Self::default().family;
        }

        self
    }
}

impl Default for FontSpec {
    fn default() -> Self {
        Self {
            family: "Inter".into(),
            weight: FontWeight::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontWeight {
    #[default]
    Normal,
    Medium,
    Semibold,
    Bold,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_scale_steps_cover_bounds_and_return_to_default() {
        let mut scale = UI_SCALE_DEFAULT;
        for expected in [110, 120, 130, 140, 150, 150] {
            scale = step_ui_scale(scale, true);
            assert_eq!(scale, expected);
        }
        for expected in [140, 130, 120, 110, 100, 90, 80, 75, 75] {
            scale = step_ui_scale(scale, false);
            assert_eq!(scale, expected);
        }
        assert_eq!(step_ui_scale(scale, true), 80);
    }

    #[test]
    fn settings_clamp_and_validate_ui_scale() {
        let mut settings = Settings::default();
        settings.general.ui_scale = 25;
        assert_eq!(settings.validate(), Err(SettingsError::InvalidValues));
        assert_eq!(settings.clone().clamped().general.ui_scale, 75);

        settings.general.ui_scale = 200;
        assert_eq!(settings.validate(), Err(SettingsError::InvalidValues));
        assert_eq!(settings.clamped().general.ui_scale, 150);
    }

    #[test]
    fn general_settings_enable_telemetry_by_default() {
        assert!(GeneralSettings::default().telemetry);
    }
}
