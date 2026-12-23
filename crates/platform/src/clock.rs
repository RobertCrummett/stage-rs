//! A monotonic high-resolution clock.
//!
//! AGENTS.md §30 asks for a 60 FPS baseline and §68 asks for real frame-time
//! measurements, both of which need a clock with sub-millisecond resolution
//! that cannot run backwards.
//!
//! `QueryPerformanceCounter` is used rather than `std::time::Instant` for one
//! specific reason: §59's deterministic recording requires that the frame clock
//! be *steppable*. [`Clock`] therefore exposes elapsed time as a value the
//! runtime reads, and a recording mode can substitute a fixed increment without
//! anything downstream knowing the difference. `Instant::now()` cannot be
//! substituted.

#[cfg(windows)]
use crate::sys;

/// A monotonic clock backed by the platform performance counter.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    frequency: i64,
    origin: i64,
}

impl Clock {
    /// Starts a clock, taking the current instant as its origin.
    pub fn new() -> Self {
        Self { frequency: Self::frequency(), origin: Self::raw() }
    }

    /// The raw counter value.
    #[cfg(windows)]
    fn raw() -> i64 {
        let mut value = 0i64;
        // SAFETY: `value` is a valid out-parameter. The call cannot fail on
        // any Windows version this project targets, and a zero result would
        // leave `value` at zero rather than reading uninitialised memory.
        unsafe { sys::QueryPerformanceCounter(&mut value) };
        value
    }

    /// The raw counter value: nanoseconds since the first time it was asked.
    ///
    /// Elsewhere the standard library's monotonic clock is the performance
    /// counter (`mach_absolute_time` on a Mac), and reading it through
    /// `Instant` keeps the steppable shape the note above wants.
    #[cfg(not(windows))]
    fn raw() -> i64 {
        static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let origin = *ORIGIN.get_or_init(std::time::Instant::now);
        i64::try_from(origin.elapsed().as_nanos()).unwrap_or(i64::MAX)
    }

    /// Nanoseconds.
    #[cfg(not(windows))]
    fn frequency() -> i64 {
        1_000_000_000
    }

    /// The counter frequency in ticks per second.
    #[cfg(windows)]
    fn frequency() -> i64 {
        let mut value = 0i64;
        // SAFETY: `value` is a valid out-parameter.
        unsafe { sys::QueryPerformanceFrequency(&mut value) };
        // Guard against a zero frequency so `elapsed` can never divide by zero,
        // however implausible that is (§34: no crash where a value will do).
        if value <= 0 { 1 } else { value }
    }

    /// Seconds since the clock was created.
    #[inline]
    pub fn elapsed(&self) -> f64 {
        (Self::raw() - self.origin) as f64 / self.frequency as f64
    }

    /// Resets the origin to now.
    #[inline]
    pub fn reset(&mut self) {
        self.origin = Self::raw();
    }

    /// Seconds since the last lap, resetting the origin.
    ///
    /// The frame delta an animation advances by. Reading and resetting in one
    /// operation is the point: doing it as `elapsed()` then `reset()` drops
    /// whatever time passes between the two calls, and a loop that loses a
    /// little time every frame runs animations slow by an amount that depends
    /// on how busy the machine is.
    #[inline]
    pub fn lap(&mut self) -> std::time::Duration {
        let now = Self::raw();
        let ticks = (now - self.origin).max(0);
        self.origin = now;
        std::time::Duration::from_secs_f64(ticks as f64 / self.frequency as f64)
    }

    /// The counter resolution in seconds.
    #[inline]
    pub fn resolution(&self) -> f64 {
        1.0 / self.frequency as f64
    }

    /// The performance counter as it reads now, in seconds.
    ///
    /// On the counter's own scale, which is the one the display's frame
    /// statistics are stamped in (`QueryPerformanceCounter`), so a moment the
    /// loop saw and a vertical blank the display reported can be compared.
    #[must_use]
    pub fn counter_now() -> f64 {
        Self::counter_seconds(Self::raw())
    }

    /// A raw reading of the performance counter, in seconds.
    #[must_use]
    pub fn counter_seconds(ticks: i64) -> f64 {
        ticks as f64 / Self::frequency() as f64
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

/// A rolling frame-time average, for the development overlay §39 asks for.
#[derive(Clone, Debug)]
pub struct FrameCounter {
    clock: Clock,
    last: f64,
    /// Ring buffer of recent frame durations in seconds.
    samples: [f64; Self::WINDOW],
    next: usize,
    filled: usize,
}

impl FrameCounter {
    /// How many frames are averaged. At 60 FPS this is a two-second window,
    /// long enough to be stable and short enough to notice a stall.
    const WINDOW: usize = 120;

    /// Creates a counter.
    pub fn new() -> Self {
        let clock = Clock::new();
        let last = clock.elapsed();
        Self { clock, last, samples: [0.0; Self::WINDOW], next: 0, filled: 0 }
    }

    /// Records a frame boundary and returns the duration of the frame that
    /// just ended, in seconds.
    pub fn tick(&mut self) -> f64 {
        let now = self.clock.elapsed();
        let delta = now - self.last;
        self.last = now;
        self.samples[self.next] = delta;
        self.next = (self.next + 1) % Self::WINDOW;
        self.filled = (self.filled + 1).min(Self::WINDOW);
        delta
    }

    /// The mean frame duration in seconds, or `None` before the first tick.
    pub fn mean_frame_time(&self) -> Option<f64> {
        (self.filled > 0)
            .then(|| self.samples[..self.filled].iter().sum::<f64>() / self.filled as f64)
    }

    /// Frames per second, or `None` before the first tick.
    pub fn fps(&self) -> Option<f64> {
        self.mean_frame_time().filter(|&t| t > 0.0).map(|t| 1.0 / t)
    }

    /// The worst frame duration in the window, which is what actually shows up
    /// as a visible stutter — a good mean hides a dropped frame.
    pub fn worst_frame_time(&self) -> Option<f64> {
        (self.filled > 0).then(|| self.samples[..self.filled].iter().copied().fold(0.0, f64::max))
    }
}

impl Default for FrameCounter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_lap_resets_the_origin() {
        // Two laps in a row must not both report the time since creation, or
        // an animation advances twice as fast as the clock.
        let mut clock = Clock::new();
        let first = clock.lap();
        let second = clock.lap();
        assert!(second <= first + std::time::Duration::from_millis(50), "{first:?} {second:?}");
    }

    #[test]
    fn a_lap_is_never_negative() {
        let mut clock = Clock::new();
        for _ in 0..8 {
            let _ = clock.lap();
        }
        assert!(clock.lap() < std::time::Duration::from_secs(1));
    }
    use super::*;

    #[test]
    fn clock_has_sub_millisecond_resolution() {
        let clock = Clock::new();
        // Win32 guarantees at least 1 MHz on any supported platform; anything
        // coarser than a millisecond would be useless for a 16ms frame budget.
        assert!(clock.resolution() < 1e-3, "resolution was {}", clock.resolution());
    }

    #[test]
    fn clock_starts_near_zero_and_advances_monotonically() {
        let clock = Clock::new();
        let first = clock.elapsed();
        assert!((0.0..1.0).contains(&first));

        let mut previous = first;
        for _ in 0..1000 {
            let now = clock.elapsed();
            assert!(now >= previous, "clock went backwards: {now} < {previous}");
            previous = now;
        }
        assert!(previous >= first);
    }

    #[test]
    fn reset_returns_to_zero() {
        let mut clock = Clock::new();
        for _ in 0..10_000 {
            std::hint::black_box(clock.elapsed());
        }
        clock.reset();
        assert!(clock.elapsed() < 0.1);
    }

    #[test]
    fn frame_counter_reports_nothing_before_the_first_tick() {
        let counter = FrameCounter::new();
        assert_eq!(counter.mean_frame_time(), None);
        assert_eq!(counter.fps(), None);
        assert_eq!(counter.worst_frame_time(), None);
    }

    #[test]
    fn frame_counter_averages_after_ticking() {
        let mut counter = FrameCounter::new();
        for _ in 0..10 {
            // Burn a little time so the deltas are not all zero.
            for _ in 0..1000 {
                std::hint::black_box(counter.clock.elapsed());
            }
            counter.tick();
        }
        let mean = counter.mean_frame_time().expect("has samples");
        assert!(mean > 0.0);
        let fps = counter.fps().expect("has samples");
        assert!(fps > 0.0 && fps.is_finite());
        assert!(counter.worst_frame_time().unwrap() >= mean);
    }

    #[test]
    fn frame_counter_window_wraps_without_growing() {
        let mut counter = FrameCounter::new();
        for _ in 0..(FrameCounter::WINDOW * 3) {
            counter.tick();
        }
        // The ring buffer must saturate, not overflow its index.
        assert_eq!(counter.filled, FrameCounter::WINDOW);
        assert!(counter.next < FrameCounter::WINDOW);
    }
}
