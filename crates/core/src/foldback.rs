use std::fmt;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

pub const COUNTDOWN_MINUTES: RangeInclusive<u16> = 1..=600;
pub const COUNTDOWN_MINUTES_DEFAULT: u16 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimerMode {
    #[default]
    Countdown,
    Stopwatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldbackTimer {
    mode: TimerMode,
    minutes: u16,
    elapsed: Duration,
    started_at: Option<Instant>,
}

impl Default for FoldbackTimer {
    fn default() -> Self {
        Self {
            mode: TimerMode::default(),
            minutes: COUNTDOWN_MINUTES_DEFAULT,
            elapsed: Duration::ZERO,
            started_at: None,
        }
    }
}

impl FoldbackTimer {
    pub fn mode(&self) -> TimerMode {
        self.mode
    }

    pub fn minutes(&self) -> u16 {
        self.minutes
    }

    pub fn is_running(&self) -> bool {
        self.started_at.is_some()
    }

    pub fn is_idle(&self) -> bool {
        !self.is_running() && self.elapsed.is_zero()
    }

    pub fn set_mode(&mut self, mode: TimerMode) {
        if self.mode != mode {
            self.mode = mode;
            self.reset();
        }
    }

    pub fn set_minutes(&mut self, minutes: u16) {
        self.minutes = minutes.clamp(*COUNTDOWN_MINUTES.start(), *COUNTDOWN_MINUTES.end());
    }

    pub fn start(&mut self, now: Instant) {
        self.started_at.get_or_insert(now);
    }

    pub fn pause(&mut self, now: Instant) {
        self.elapsed = Duration::from_secs(self.rounded_seconds(now));
        self.started_at = None;
    }

    pub fn reset(&mut self) {
        self.elapsed = Duration::ZERO;
        self.started_at = None;
    }

    pub fn reading(&self, now: Instant) -> TimerReading {
        let elapsed = self.rounded_seconds(now);
        match self.mode {
            TimerMode::Stopwatch => TimerReading {
                seconds: elapsed,
                overtime: false,
            },
            TimerMode::Countdown => {
                let target = u64::from(self.minutes) * 60;
                TimerReading {
                    seconds: target.abs_diff(elapsed),
                    overtime: elapsed > target,
                }
            }
        }
    }
    fn rounded_seconds(&self, now: Instant) -> u64 {
        (self.elapsed_at(now) + Duration::from_millis(500)).as_secs()
    }

    fn elapsed_at(&self, now: Instant) -> Duration {
        self.elapsed
            + self.started_at.map_or(Duration::ZERO, |started| {
                now.saturating_duration_since(started)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimerReading {
    pub seconds: u64,
    pub overtime: bool,
}

impl fmt::Display for TimerReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.overtime {
            f.write_str("+")?;
        }
        let (hours, minutes, seconds) = (
            self.seconds / 3600,
            self.seconds / 60 % 60,
            self.seconds % 60,
        );
        if hours > 0 {
            write!(f, "{hours}:")?;
        }
        write!(f, "{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn shown(timer: &FoldbackTimer, now: Instant) -> String {
        timer.reading(now).to_string()
    }

    #[test]
    fn countdown_runs_past_zero_as_overtime() {
        let start = Instant::now();
        let mut timer = FoldbackTimer::default();
        timer.set_minutes(1);
        assert_eq!(shown(&timer, start), "01:00");

        timer.start(start);
        assert_eq!(shown(&timer, at(start, 1_000)), "00:59");
        assert_eq!(
            timer.reading(at(start, 60_000)),
            TimerReading {
                seconds: 0,
                overtime: false
            }
        );
        assert_eq!(shown(&timer, at(start, 140_000)), "+01:20");
    }

    #[test]
    fn pause_keeps_the_reading_and_start_resumes_it() {
        let start = Instant::now();
        let mut timer = FoldbackTimer::default();
        timer.set_mode(TimerMode::Stopwatch);
        timer.start(start);
        timer.start(at(start, 5_000));
        timer.pause(at(start, 10_400));
        assert_eq!(shown(&timer, at(start, 60_000)), "00:10");
        assert!(!timer.is_running());
        assert!(!timer.is_idle());

        timer.start(at(start, 60_000));
        assert_eq!(shown(&timer, at(start, 65_000)), "00:15");
        timer.reset();
        assert!(timer.is_idle());
        assert_eq!(shown(&timer, at(start, 90_000)), "00:00");
    }

    #[test]
    fn ticks_that_drift_around_a_second_never_repeat_or_skip() {
        let start = Instant::now();
        let mut timer = FoldbackTimer::default();
        timer.set_mode(TimerMode::Stopwatch);
        timer.start(start);
        let shown: Vec<u64> = [998, 2_003, 2_997, 4_001]
            .map(|millis| timer.reading(at(start, millis)).seconds)
            .to_vec();
        assert_eq!(shown, [1, 2, 3, 4]);
    }

    #[test]
    fn changing_mode_resets_but_selecting_the_same_mode_does_not() {
        let start = Instant::now();
        let mut timer = FoldbackTimer::default();
        timer.start(start);
        timer.set_mode(TimerMode::Countdown);
        assert!(timer.is_running());
        timer.set_mode(TimerMode::Stopwatch);
        assert!(timer.is_idle());
    }

    #[test]
    fn long_readings_show_hours_and_minutes_stay_in_range() {
        let start = Instant::now();
        let mut timer = FoldbackTimer::default();
        timer.set_minutes(90);
        assert_eq!(shown(&timer, start), "1:30:00");
        timer.set_minutes(0);
        assert_eq!(timer.minutes(), 1);
        timer.set_minutes(u16::MAX);
        assert_eq!(timer.minutes(), 600);
    }
}
