use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::time::Duration;

use crate::settings::SettingsError;
use crate::theme::Rgb;

pub const FONT_SIZE: RangeInclusive<f32> = 24.0..=120.0;
pub const PADDING_X: RangeInclusive<f32> = 0.0..=160.0;
pub const PADDING_Y: RangeInclusive<f32> = 4.0..=80.0;
pub const SPEED_PX_PER_SEC: RangeInclusive<f32> = 40.0..=600.0;
pub const STATIC_DURATION_SECS: RangeInclusive<u16> = 3..=60;
pub const BACKGROUND_OPACITY: RangeInclusive<f32> = 0.2..=1.0;
pub const FADE_MS: RangeInclusive<u16> = 0..=1000;
pub const REPEAT_TIMES: RangeInclusive<u8> = 1..=10;
pub const MAX_PRESETS: usize = 20;
pub const MAX_TEXT_CHARS: usize = 500;
pub const MAX_LABEL_CHARS: usize = 64;
pub const LOOP_GAP_RATIO: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertPosition {
    Top,
    #[default]
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertMotion {
    #[default]
    Scroll,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertRepeat {
    Times(u8),
    Infinite,
}

impl Default for AlertRepeat {
    fn default() -> Self {
        Self::Times(2)
    }
}

impl AlertRepeat {
    pub fn clamped(self) -> Self {
        match self {
            Self::Times(times) => {
                Self::Times(times.clamp(*REPEAT_TIMES.start(), *REPEAT_TIMES.end()))
            }
            Self::Infinite => Self::Infinite,
        }
    }

    pub fn is_valid(self) -> bool {
        match self {
            Self::Times(times) => REPEAT_TIMES.contains(&times),
            Self::Infinite => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertStyle {
    pub position: AlertPosition,
    pub motion: AlertMotion,
    pub font_size: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub speed_px_per_sec: f32,
    pub static_duration_secs: u16,
    pub foreground: Rgb,
    pub background: Rgb,
    pub background_opacity: f32,
    pub fade_ms: u16,
}

impl Default for AlertStyle {
    fn default() -> Self {
        Self {
            position: AlertPosition::Bottom,
            motion: AlertMotion::Scroll,
            font_size: 52.0,
            padding_x: 48.0,
            padding_y: 18.0,
            speed_px_per_sec: 180.0,
            static_duration_secs: 8,
            foreground: Rgb::from_rgb8(255, 255, 255),
            background: Rgb::from_rgb8(30, 58, 95),
            background_opacity: 0.92,
            fade_ms: 250,
        }
    }
}

impl AlertStyle {
    pub fn clamped(self) -> Self {
        Self {
            position: self.position,
            motion: self.motion,
            font_size: clamp(self.font_size, &FONT_SIZE, 52.0),
            padding_x: clamp(self.padding_x, &PADDING_X, 48.0),
            padding_y: clamp(self.padding_y, &PADDING_Y, 18.0),
            speed_px_per_sec: clamp(self.speed_px_per_sec, &SPEED_PX_PER_SEC, 180.0),
            static_duration_secs: self
                .static_duration_secs
                .clamp(*STATIC_DURATION_SECS.start(), *STATIC_DURATION_SECS.end()),
            foreground: self.foreground.clamped(),
            background: self.background.clamped(),
            background_opacity: clamp(self.background_opacity, &BACKGROUND_OPACITY, 0.90),
            fade_ms: self.fade_ms.clamp(*FADE_MS.start(), *FADE_MS.end()),
        }
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        let ok = FONT_SIZE.contains(&self.font_size)
            && PADDING_X.contains(&self.padding_x)
            && PADDING_Y.contains(&self.padding_y)
            && SPEED_PX_PER_SEC.contains(&self.speed_px_per_sec)
            && STATIC_DURATION_SECS.contains(&self.static_duration_secs)
            && BACKGROUND_OPACITY.contains(&self.background_opacity)
            && FADE_MS.contains(&self.fade_ms)
            && self.foreground.is_valid()
            && self.background.is_valid();
        if ok {
            Ok(())
        } else {
            Err(SettingsError::InvalidAlerts)
        }
    }

    pub fn resolved_colors(&self, background_override: Option<Rgb>) -> (Rgb, Rgb) {
        match background_override {
            Some(bg) => {
                let bg = bg.clamped();
                (bg.contrasting_foreground(), bg)
            }
            None => (self.foreground, self.background),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertPreset {
    pub label: Box<str>,
    pub text: Box<str>,
    pub background: Option<Rgb>,
}

impl AlertPreset {
    pub fn new(label: impl AsRef<str>, text: impl AsRef<str>) -> Option<Self> {
        Self::with_background(label, text, None)
    }

    pub fn with_background(
        label: impl AsRef<str>,
        text: impl AsRef<str>,
        background: Option<Rgb>,
    ) -> Option<Self> {
        let text = normalize_alert_text(text.as_ref())?;
        let label = label.as_ref().trim();
        let label = if label.is_empty() {
            truncate_chars(&text, MAX_LABEL_CHARS)
        } else {
            truncate_chars(label, MAX_LABEL_CHARS)
        };
        Some(Self {
            label,
            text,
            background: background.map(Rgb::clamped),
        })
    }

    pub fn normalized(self) -> Option<Self> {
        Self::with_background(&*self.label, &*self.text, self.background)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertSettings {
    pub style: AlertStyle,
    pub default_repeat: AlertRepeat,
    pub show_on_logo: bool,
    pub show_on_black: bool,
    pub presets: Vec<AlertPreset>,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            style: AlertStyle::default(),
            default_repeat: AlertRepeat::default(),
            show_on_logo: true,
            show_on_black: true,
            presets: Vec::new(),
        }
    }
}

impl AlertSettings {
    pub fn clamped(mut self) -> Self {
        self.style = self.style.clamped();
        self.default_repeat = self.default_repeat.clamped();
        self.presets = self
            .presets
            .into_iter()
            .filter_map(AlertPreset::normalized)
            .take(MAX_PRESETS)
            .collect();
        self
    }

    pub fn validate(&self) -> Result<(), SettingsError> {
        self.style.validate()?;
        if !self.default_repeat.is_valid() || self.presets.len() > MAX_PRESETS {
            return Err(SettingsError::InvalidAlerts);
        }
        let valid_presets = self.presets.iter().all(|preset| {
            let label_len = preset.label.chars().count();
            let text_len = preset.text.chars().count();
            label_len > 0
                && label_len <= MAX_LABEL_CHARS
                && text_len > 0
                && text_len <= MAX_TEXT_CHARS
                && preset.text.trim() == preset.text.as_ref()
                && preset.background.is_none_or(Rgb::is_valid)
        });
        if valid_presets {
            Ok(())
        } else {
            Err(SettingsError::InvalidAlerts)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlertSpec {
    pub id: u64,
    pub text: Box<str>,
    pub position: AlertPosition,
    pub motion: AlertMotion,
    pub repeat: AlertRepeat,
    pub background: Option<Rgb>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlertSample {
    pub scroll_x: f32,
    pub opacity: f32,
    pub finished: bool,
}

impl AlertSample {
    pub const HIDDEN: Self = Self {
        scroll_x: 0.0,
        opacity: 0.0,
        finished: true,
    };

    pub fn is_fading(self) -> bool {
        self.opacity > 0.0 && self.opacity < 1.0
    }
}

#[derive(Debug, Default, Clone)]
pub struct AlertQueue {
    next_id: u64,
    active: Option<AlertSpec>,
    queued: VecDeque<AlertSpec>,
}

impl AlertQueue {
    pub fn active(&self) -> Option<&AlertSpec> {
        self.active.as_ref()
    }

    pub fn queued(&self) -> &VecDeque<AlertSpec> {
        &self.queued
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn enqueue(
        &mut self,
        text: &str,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
    ) -> Option<(u64, bool)> {
        let spec = self.build(text, position, motion, repeat, background)?;
        let id = spec.id;
        let started_immediately = if self.active.is_none() {
            self.active = Some(spec);
            true
        } else {
            self.queued.push_back(spec);
            false
        };
        Some((id, started_immediately))
    }

    pub fn replace(
        &mut self,
        text: &str,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
    ) -> Option<u64> {
        let spec = self.build(text, position, motion, repeat, background)?;
        let id = spec.id;
        self.active = Some(spec);
        Some(id)
    }

    pub fn advance(&mut self) -> Option<&AlertSpec> {
        self.active = self.queued.pop_front();
        self.active.as_ref()
    }

    pub fn clear_active(&mut self) -> Option<&AlertSpec> {
        self.advance()
    }

    pub fn clear_all(&mut self) {
        self.active = None;
        self.queued.clear();
    }

    pub fn clear_queue(&mut self) {
        self.queued.clear();
    }

    pub fn remove_queued(&mut self, id: u64) -> bool {
        let Some(index) = self.queued.iter().position(|item| item.id == id) else {
            return false;
        };
        self.queued.remove(index);
        true
    }

    fn build(
        &mut self,
        text: &str,
        position: AlertPosition,
        motion: AlertMotion,
        repeat: AlertRepeat,
        background: Option<Rgb>,
    ) -> Option<AlertSpec> {
        let text = normalize_alert_text(text)?;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        Some(AlertSpec {
            id: self.next_id,
            text,
            position,
            motion,
            repeat: repeat.clamped(),
            background: background.map(Rgb::clamped),
        })
    }
}

pub fn normalize_alert_text(raw: &str) -> Option<Box<str>> {
    let mut normalized = String::with_capacity(raw.len());
    for word in raw.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(word);
    }
    if normalized.is_empty() {
        return None;
    }
    Some(truncate_chars(&normalized, MAX_TEXT_CHARS))
}

fn truncate_chars(text: &str, max_chars: usize) -> Box<str> {
    if text.chars().count() <= max_chars {
        return text.into();
    }
    text.chars().take(max_chars).collect::<String>().into()
}

pub fn evaluate_scroll(
    elapsed: Duration,
    canvas_width: f32,
    text_width: f32,
    speed_px_per_sec: f32,
    repeat: AlertRepeat,
    fade_ms: u16,
) -> AlertSample {
    let width = canvas_width.max(1.0);
    let text_w = text_width.max(0.0);
    let speed = speed_px_per_sec.clamp(*SPEED_PX_PER_SEC.start(), *SPEED_PX_PER_SEC.end());
    let fade = f32::from(fade_ms) / 1000.0;
    let t = elapsed.as_secs_f32().max(0.0);

    let pass_distance = width + text_w;
    let pass_duration = pass_distance / speed;

    match repeat.clamped() {
        AlertRepeat::Infinite => {
            let gap = width * LOOP_GAP_RATIO;
            let cycle_distance = pass_distance + gap;
            let travel = (t * speed).rem_euclid(cycle_distance);
            let opacity = fade_in(t, fade);
            AlertSample {
                scroll_x: width - travel,
                opacity,
                finished: false,
            }
        }
        AlertRepeat::Times(times) => {
            let gap = if times > 1 {
                width * LOOP_GAP_RATIO
            } else {
                0.0
            };
            let cycle_duration = (pass_distance + gap) / speed;
            let content_duration =
                pass_duration + cycle_duration * f32::from(times.saturating_sub(1));
            let total_duration = content_duration + fade;
            if t >= total_duration {
                return AlertSample::HIDDEN;
            }
            let scroll_x = if t >= content_duration {
                -text_w
            } else {
                let travel = (t * speed).rem_euclid(pass_distance + gap);
                width - travel
            };
            let opacity = fade_in(t, fade).min(fade_out(total_duration - t, fade));
            AlertSample {
                scroll_x,
                opacity,
                finished: false,
            }
        }
    }
}

pub fn evaluate_static(
    elapsed: Duration,
    duration_secs: u16,
    repeat: AlertRepeat,
    fade_ms: u16,
) -> AlertSample {
    let hold =
        f32::from(duration_secs.clamp(*STATIC_DURATION_SECS.start(), *STATIC_DURATION_SECS.end()));
    let fade = f32::from(fade_ms) / 1000.0;
    let t = elapsed.as_secs_f32().max(0.0);

    match repeat.clamped() {
        AlertRepeat::Infinite => AlertSample {
            scroll_x: 0.0,
            opacity: fade_in(t, fade),
            finished: false,
        },
        AlertRepeat::Times(times) => {
            let hold_total = hold * f32::from(times);
            let content_end = fade + hold_total;
            let total = content_end + fade;
            if t >= total {
                return AlertSample::HIDDEN;
            }
            let opacity = fade_in(t, fade).min(fade_out(total - t, fade));
            AlertSample {
                scroll_x: 0.0,
                opacity,
                finished: false,
            }
        }
    }
}

pub fn static_needs_frame(
    elapsed: Duration,
    duration_secs: u16,
    repeat: AlertRepeat,
    fade_ms: u16,
) -> bool {
    let fade = f32::from(fade_ms) / 1000.0;
    if fade <= 0.0 {
        return false;
    }
    let t = elapsed.as_secs_f32().max(0.0);
    if t < fade {
        return true;
    }
    match repeat.clamped() {
        AlertRepeat::Infinite => false,
        AlertRepeat::Times(times) => {
            let hold = f32::from(
                duration_secs.clamp(*STATIC_DURATION_SECS.start(), *STATIC_DURATION_SECS.end()),
            );
            let content_end = fade + hold * f32::from(times);
            let total = content_end + fade;
            t >= content_end && t < total
        }
    }
}

pub fn static_next_transition(
    elapsed: Duration,
    duration_secs: u16,
    repeat: AlertRepeat,
    fade_ms: u16,
) -> Option<Duration> {
    let fade = f32::from(fade_ms) / 1000.0;
    let t = elapsed.as_secs_f32().max(0.0);
    match repeat.clamped() {
        AlertRepeat::Infinite => None,
        AlertRepeat::Times(times) => {
            let hold = f32::from(
                duration_secs.clamp(*STATIC_DURATION_SECS.start(), *STATIC_DURATION_SECS.end()),
            );
            let content_end = fade + hold * f32::from(times);
            if t < content_end {
                Some(Duration::from_secs_f32((content_end - t).max(0.001)))
            } else {
                None
            }
        }
    }
}

fn fade_in(elapsed: f32, fade: f32) -> f32 {
    if fade <= 0.0 {
        1.0
    } else {
        (elapsed / fade).clamp(0.0, 1.0)
    }
}

fn fade_out(remaining: f32, fade: f32) -> f32 {
    if fade <= 0.0 {
        1.0
    } else {
        (remaining / fade).clamp(0.0, 1.0)
    }
}

fn clamp(value: f32, range: &RangeInclusive<f32>, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        AlertMotion, AlertPosition, AlertPreset, AlertQueue, AlertRepeat, AlertSettings,
        AlertStyle, LOOP_GAP_RATIO, MAX_PRESETS, MAX_TEXT_CHARS, evaluate_scroll, evaluate_static,
        normalize_alert_text, static_needs_frame, static_next_transition,
    };

    #[test]
    fn defaults_keep_alerts_visible_on_black_and_logo() {
        let settings = AlertSettings::default();
        assert!(settings.show_on_black);
        assert!(settings.show_on_logo);
        assert_eq!(settings.validate(), Ok(()));
    }

    #[test]
    fn normalize_collapses_whitespace_and_rejects_blank() {
        assert_eq!(normalize_alert_text("   \n\t  "), None);
        assert_eq!(
            normalize_alert_text("  Parkir\n  B 1234  XYZ \t "),
            Some("Parkir B 1234 XYZ".into())
        );
        let long = "a".repeat(MAX_TEXT_CHARS + 50);
        assert_eq!(
            normalize_alert_text(&long).unwrap().chars().count(),
            MAX_TEXT_CHARS
        );
    }

    #[test]
    fn single_scroll_pass_moves_from_right_to_left_and_finishes() {
        let start = evaluate_scroll(
            Duration::ZERO,
            1920.0,
            480.0,
            240.0,
            AlertRepeat::Times(1),
            0,
        );
        assert!(!start.finished);
        assert!((start.scroll_x - 1920.0).abs() < 0.01);
        assert_eq!(start.opacity, 1.0);

        let mid = evaluate_scroll(
            Duration::from_secs(5),
            1920.0,
            480.0,
            240.0,
            AlertRepeat::Times(1),
            0,
        );
        assert!((mid.scroll_x - 720.0).abs() < 0.01);

        let done = evaluate_scroll(
            Duration::from_secs(10),
            1920.0,
            480.0,
            240.0,
            AlertRepeat::Times(1),
            0,
        );
        assert!(done.finished);
        assert_eq!(done.opacity, 0.0);
    }

    #[test]
    fn multi_pass_scroll_includes_gap_and_fades_out_at_end() {
        let gap = 1920.0 * LOOP_GAP_RATIO;
        let pass = 1920.0 + 480.0;
        let cycle = pass + gap;
        let speed = 200.0;
        let content_end = (pass + cycle) / speed;

        let second_pass_start = evaluate_scroll(
            Duration::from_secs_f32(cycle / speed + 0.01),
            1920.0,
            480.0,
            speed,
            AlertRepeat::Times(2),
            200,
        );
        assert!(!second_pass_start.finished);
        assert!(second_pass_start.scroll_x > 1900.0);

        let fading = evaluate_scroll(
            Duration::from_secs_f32(content_end + 0.1),
            1920.0,
            480.0,
            speed,
            AlertRepeat::Times(2),
            200,
        );
        assert!(!fading.finished);
        assert!(fading.opacity > 0.0 && fading.opacity < 1.0);

        let done = evaluate_scroll(
            Duration::from_secs_f32(content_end + 0.25),
            1920.0,
            480.0,
            speed,
            AlertRepeat::Times(2),
            200,
        );
        assert!(done.finished);
    }

    #[test]
    fn infinite_scroll_loops_continuously() {
        let sample = evaluate_scroll(
            Duration::from_secs(120),
            1920.0,
            600.0,
            200.0,
            AlertRepeat::Infinite,
            250,
        );
        assert!(!sample.finished);
        assert_eq!(sample.opacity, 1.0);
    }

    #[test]
    fn static_alert_fades_holds_and_reports_idle_period() {
        let fading_in = evaluate_static(Duration::from_millis(125), 8, AlertRepeat::Times(1), 250);
        assert!(fading_in.is_fading());
        assert!(static_needs_frame(
            Duration::from_millis(125),
            8,
            AlertRepeat::Times(1),
            250
        ));

        let holding = evaluate_static(Duration::from_secs(2), 8, AlertRepeat::Times(1), 250);
        assert_eq!(holding.opacity, 1.0);
        assert!(!static_needs_frame(
            Duration::from_secs(2),
            8,
            AlertRepeat::Times(1),
            250
        ));
        assert!(
            static_next_transition(Duration::from_secs(2), 8, AlertRepeat::Times(1), 250).is_some()
        );

        let done = evaluate_static(Duration::from_secs(9), 8, AlertRepeat::Times(1), 250);
        assert!(done.finished);
    }

    #[test]
    fn queue_enqueues_replaces_advances_and_removes() {
        let mut queue = AlertQueue::default();
        let (first, immediate) = queue
            .enqueue(
                "First",
                AlertPosition::Bottom,
                AlertMotion::Scroll,
                AlertRepeat::Times(1),
                None,
            )
            .unwrap();
        assert!(immediate);

        let red = crate::theme::Rgb::from_rgb8(153, 27, 27);
        let (second, immediate) = queue
            .enqueue(
                "Second",
                AlertPosition::Top,
                AlertMotion::Static,
                AlertRepeat::Times(1),
                Some(red),
            )
            .unwrap();
        assert!(!immediate);
        assert_eq!(queue.active().unwrap().id, first);
        assert_eq!(queue.queued().len(), 1);
        assert_eq!(queue.queued()[0].background, Some(red));

        let (third, _) = queue
            .enqueue(
                "Third",
                AlertPosition::Bottom,
                AlertMotion::Scroll,
                AlertRepeat::Times(1),
                None,
            )
            .unwrap();
        assert!(queue.remove_queued(second));
        assert!(!queue.remove_queued(second));

        assert_eq!(queue.advance().unwrap().id, third);
        let urgent = queue
            .replace(
                "Urgent",
                AlertPosition::Top,
                AlertMotion::Static,
                AlertRepeat::Infinite,
                Some(crate::theme::Rgb::from_rgb8(234, 179, 8)),
            )
            .unwrap();
        assert_eq!(queue.active().unwrap().id, urgent);

        let style = AlertStyle::default();
        let (fg_default, bg_default) = style.resolved_colors(None);
        assert_eq!(
            (fg_default, bg_default),
            (style.foreground, style.background)
        );
        let (fg_yellow, _) = style.resolved_colors(Some(crate::theme::Rgb::from_rgb8(234, 179, 8)));
        assert_eq!(fg_yellow, crate::theme::Rgb::from_rgb8(0, 0, 0));

        queue.clear_all();
        assert!(!queue.is_active());
        assert!(queue.queued().is_empty());
    }

    #[test]
    fn clamped_caps_presets_and_invalid_values() {
        let style = AlertStyle {
            font_size: f32::NAN,
            speed_px_per_sec: 9999.0,
            background_opacity: 0.0,
            ..AlertStyle::default()
        };
        assert!(style.validate().is_err());
        assert!(style.clamped().validate().is_ok());

        let presets = (0..MAX_PRESETS + 5)
            .filter_map(|i| AlertPreset::new(format!("P{i}"), format!("Text {i}")))
            .collect();
        let settings = AlertSettings {
            presets,
            ..AlertSettings::default()
        };
        assert!(settings.validate().is_err());
        assert_eq!(settings.clamped().presets.len(), MAX_PRESETS);
    }
}
