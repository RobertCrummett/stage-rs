//! Time-based animation.
//!
//! §21 asks for an explicit animation subsystem on a time-based model, with
//! easing, designed so new animation types need no change to the renderer.
//!
//! Three decisions shape everything here.
//!
//! **Time arrives as an argument.** Nothing in this module reads a clock. A
//! caller advances an animation by a duration, which makes every animation
//! reproducible: the same sequence of `advance` calls always produces the same
//! frames, whether they come from a real frame loop, a test, or the frame-exact
//! playback §59 wants for recording. An animation that read the clock itself
//! could not be recorded twice the same way.
//!
//! **Animations produce values, they do not apply them.** [`Tween::value`]
//! returns a camera; something else decides what to do with it. The renderer
//! never learns that animation exists, which is what §21 means by adding
//! animation types without touching it.
//!
//! **Progress is a fraction, easing is a function of that fraction.** Every
//! easing is `f(t) -> t` on the unit interval, so adding one is adding a
//! function rather than a case in an interpolator.

use std::time::Duration;

use stage_core::{Abs, Point, Transform};

use crate::camera::Camera;

/// How a value moves between its endpoints.
///
/// Each is a function on the unit interval fixing 0 and 1. That is the whole
/// contract: an easing cannot change where an animation starts or ends, only
/// how it gets there, so no easing can strand the camera somewhere unintended.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Easing {
    /// Constant rate. Correct for a mechanical readout, wrong for a camera:
    /// the abrupt start and stop is what makes a move look like a jump cut.
    Linear,
    /// Starts slow, ends at full speed.
    EaseIn,
    /// Starts at full speed, settles.
    EaseOut,
    /// Slow at both ends, quick through the middle.
    ///
    /// The default, because it is what a camera move looks like when a person
    /// does it: nothing in the physical world starts or stops instantly.
    #[default]
    EaseInOut,
}

impl Easing {
    /// Maps progress to eased progress. Both run 0 to 1.
    ///
    /// Cubic rather than quadratic. The difference is visible on a long zoom:
    /// a quadratic ease-out still arrives with noticeable speed, while a cubic
    /// settles. Cheap enough that the smoother one wins.
    pub fn apply(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t * t,
            Self::EaseOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Self::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u / 2.0
                }
            }
        }
    }

    /// The name a diagnostic or a source file uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::EaseIn => "ease-in",
            Self::EaseOut => "ease-out",
            Self::EaseInOut => "ease-in-out",
        }
    }

    /// Parses an easing by name, for the source language.
    ///
    /// Returns `None` rather than defaulting, so a caller can say *which* name
    /// it did not recognise and list the ones it does (§34).
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "linear" => Some(Self::Linear),
            "ease-in" | "in" => Some(Self::EaseIn),
            "ease-out" | "out" => Some(Self::EaseOut),
            "ease-in-out" | "in-out" | "ease" => Some(Self::EaseInOut),
            _ => None,
        }
    }

    /// Every easing, for a diagnostic that lists what is available.
    pub const ALL: [Self; 4] = [Self::Linear, Self::EaseIn, Self::EaseOut, Self::EaseInOut];
}

/// A value that can be interpolated.
///
/// Extracted from two real cases rather than guessed at from one, which is what
/// the previous version of this module said should happen when a second
/// animated property arrived. The two are a [`Camera`] — whose zoom moves
/// geometrically and whose rotation takes the shortest turn — and the plain
/// numbers and transforms that carry a slide state (§20).
///
/// The trait exists so that adding a third needs no change to [`Tween`],
/// [`Timeline`] or the renderer, which is what §21 asks for.
pub trait Animate: Copy {
    /// The value a fraction of the way from `self` to `other`.
    ///
    /// Implementations must fix both ends: at `t = 0` the result is `self`, and
    /// at `t = 1` it is `other`. Everything else about an animation — easing,
    /// duration, interruption — is arranged so that no implementation can
    /// strand a value somewhere unintended, and this is the property that makes
    /// that true.
    fn lerp(self, other: Self, t: f64) -> Self;
}

impl Animate for f64 {
    fn lerp(self, other: Self, t: f64) -> Self {
        self + (other - self) * t
    }
}

impl Animate for f32 {
    fn lerp(self, other: Self, t: f64) -> Self {
        self + (other - self) * t as f32
    }
}

impl Animate for Abs {
    fn lerp(self, other: Self, t: f64) -> Self {
        self + (other - self) * t
    }
}

impl Animate for Point {
    fn lerp(self, other: Self, t: f64) -> Self {
        Self::new(self.x.lerp(other.x, t), self.y.lerp(other.y, t))
    }
}

/// Component-wise, which is right for the translation and scaling a slide state
/// produces and approximate for rotation: interpolating a rotation matrix
/// entry-wise passes through a slight shear rather than turning cleanly. The
/// decks rotate content at rest rather than *into* rotation, so the difference
/// has nowhere to show; a rotation that needs to look right should be decomposed
/// here rather than worked around by a caller.
impl Animate for Transform {
    fn lerp(self, other: Self, t: f64) -> Self {
        Transform::new(
            self.a.lerp(other.a, t),
            self.b.lerp(other.b, t),
            self.c.lerp(other.c, t),
            self.d.lerp(other.d, t),
            self.e.lerp(other.e, t),
            self.f.lerp(other.f, t),
        )
    }
}

impl Animate for Camera {
    fn lerp(self, other: Self, t: f64) -> Self {
        Camera::lerp(&self, &other, t)
    }
}

/// A value moving from one end to the other over a duration.
///
/// Generic over [`Animate`], so a camera move and a fading figure are the same
/// object with different contents. Nothing here reads a clock: time arrives as
/// an argument, which is what makes an animation reproducible frame for frame
/// and is the reason §59's deterministic playback is possible at all.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tween<T> {
    from: T,
    to: T,
    elapsed: Duration,
    duration: Duration,
    easing: Easing,
}

impl<T: Animate> Tween<T> {
    /// A move between two poses.
    ///
    /// A zero or negative duration produces a tween that is already finished
    /// and whose value is the destination, so "animate over no time" and "jump"
    /// are the same thing and no caller needs a special case.
    pub fn new(from: T, to: T, duration: Duration, easing: Easing) -> Self {
        Self { from, to, elapsed: Duration::ZERO, duration, easing }
    }

    /// A move using the default easing.
    pub fn between(from: T, to: T, duration: Duration) -> Self {
        Self::new(from, to, duration, Easing::default())
    }

    /// Advances by a time step, returning whether the tween is still running.
    ///
    /// Saturates at the duration rather than overshooting, so a long frame — a
    /// stall, a breakpoint, a laptop waking up — ends the animation at its
    /// destination instead of past it.
    pub fn advance(&mut self, delta: Duration) -> bool {
        self.elapsed = (self.elapsed + delta).min(self.duration);
        !self.is_finished()
    }

    /// Whether the tween has reached its destination.
    pub fn is_finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Progress through the move, before easing. 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.duration.is_zero() {
            return 1.0;
        }
        (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }

    /// The value at the current time.
    ///
    /// Exactly the endpoints at the ends, rather than whatever interpolating by
    /// 0 or 1 happens to produce. Floating point makes those differ: a fade
    /// landing on 0.35000002 instead of 0.35 is invisible on screen and a
    /// one-count difference in an exported image, which is enough to fail a
    /// golden comparison for no reason anybody can see.
    pub fn value(&self) -> T {
        if self.is_finished() {
            return self.to;
        }
        let t = self.progress();
        if t <= 0.0 {
            return self.from;
        }
        self.from.lerp(self.to, self.easing.apply(t))
    }

    /// Where the move ends.
    pub fn destination(&self) -> T {
        self.to
    }

    /// Restarts the move from wherever it currently is, towards a new pose.
    ///
    /// Interruption, per §51. Starting the new move from the *current* value
    /// rather than the old origin is what stops a redirected camera snapping
    /// backwards before setting off again.
    pub fn redirect(&self, to: T, duration: Duration, easing: Easing) -> Self {
        Self::new(self.value(), to, duration, easing)
    }

    /// The same move played backwards from here.
    pub fn reversed(&self) -> Self {
        Self {
            from: self.to,
            to: self.from,
            elapsed: self.duration.saturating_sub(self.elapsed),
            duration: self.duration,
            easing: self.easing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(x: f64, zoom: f64) -> Camera {
        Camera::new(Point::new(Abs::pt(x), Abs::ZERO), zoom)
    }

    #[test]
    fn every_easing_fixes_both_ends() {
        // The contract that makes easings safe to add: none can change where a
        // move starts or finishes.
        for easing in Easing::ALL {
            assert!((easing.apply(0.0) - 0.0).abs() < 1e-12, "{}", easing.name());
            assert!((easing.apply(1.0) - 1.0).abs() < 1e-12, "{}", easing.name());
        }
    }

    #[test]
    fn every_easing_is_monotonic() {
        // A camera that goes briefly backwards mid-move looks broken. None of
        // these do, and a new one that did would fail here.
        for easing in Easing::ALL {
            let mut previous = -1.0;
            for step in 0..=100 {
                let value = easing.apply(f64::from(step) / 100.0);
                assert!(value >= previous - 1e-12, "{} went backwards", easing.name());
                previous = value;
            }
        }
    }

    #[test]
    fn easings_are_clamped_outside_the_unit_interval() {
        for easing in Easing::ALL {
            assert!((easing.apply(-5.0) - 0.0).abs() < 1e-12, "{}", easing.name());
            assert!((easing.apply(5.0) - 1.0).abs() < 1e-12, "{}", easing.name());
        }
    }

    #[test]
    fn ease_in_starts_slower_than_linear_and_ease_out_starts_faster() {
        assert!(Easing::EaseIn.apply(0.25) < Easing::Linear.apply(0.25));
        assert!(Easing::EaseOut.apply(0.25) > Easing::Linear.apply(0.25));
    }

    #[test]
    fn ease_in_out_is_symmetric_about_the_middle() {
        // f(t) + f(1-t) == 1. Asymmetry shows up as a move that decelerates
        // more sharply than it accelerated, which reads as arriving late.
        for step in 0..=50 {
            let t = f64::from(step) / 50.0;
            let sum = Easing::EaseInOut.apply(t) + Easing::EaseInOut.apply(1.0 - t);
            assert!((sum - 1.0).abs() < 1e-12, "at t={t} the sum is {sum}");
        }
        assert!((Easing::EaseInOut.apply(0.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn easings_are_addressable_by_name_and_an_unknown_one_is_refused() {
        for easing in Easing::ALL {
            assert_eq!(Easing::parse(easing.name()), Some(easing), "{}", easing.name());
        }
        // §34: refused rather than silently defaulted, so the caller can say
        // which name it did not know.
        assert_eq!(Easing::parse("bouncy"), None);
    }

    #[test]
    fn a_tween_starts_at_its_origin_and_ends_at_its_destination() {
        let (from, to) = (camera(0.0, 1.0), camera(100.0, 4.0));
        let mut tween = Tween::between(from, to, Duration::from_millis(500));
        assert!(tween.value().close_to(&from, 1e-9));
        assert!(tween.advance(Duration::from_millis(250)));
        assert!(!tween.advance(Duration::from_millis(250)));
        assert!(tween.value().close_to(&to, 1e-9), "{:?}", tween.value());
    }

    #[test]
    fn a_long_frame_ends_the_move_rather_than_overshooting() {
        // A stall, a breakpoint or a laptop waking up produces one enormous
        // delta. Without saturation the camera sails past its target.
        let to = camera(100.0, 4.0);
        let mut tween = Tween::between(camera(0.0, 1.0), to, Duration::from_millis(300));
        assert!(!tween.advance(Duration::from_secs(30)));
        assert!(tween.value().close_to(&to, 1e-9));
        assert!(tween.progress() <= 1.0);
    }

    #[test]
    fn a_zero_duration_move_is_a_jump() {
        // So that "animate over no time" needs no special case at the call
        // site, which is where such a case would eventually be forgotten.
        let to = camera(50.0, 2.0);
        let tween = Tween::between(camera(0.0, 1.0), to, Duration::ZERO);
        assert!(tween.is_finished());
        assert!(tween.value().close_to(&to, 1e-9));
    }

    #[test]
    fn the_midpoint_of_a_zoom_is_geometric_not_arithmetic() {
        // The camera's own rule, surviving the trip through easing. Halfway
        // from 1x to 100x is 10x.
        let mut tween = Tween::new(
            camera(0.0, 1.0),
            camera(0.0, 100.0),
            Duration::from_secs(1),
            Easing::Linear,
        );
        tween.advance(Duration::from_millis(500));
        assert!((tween.value().zoom - 10.0).abs() < 1e-9, "{}", tween.value().zoom);
    }

    #[test]
    fn redirecting_continues_from_where_the_camera_is() {
        // Interruption, §51. Starting the new move from the old origin would
        // snap the camera backwards before setting off again.
        let mut tween =
            Tween::between(camera(0.0, 1.0), camera(100.0, 1.0), Duration::from_secs(1));
        tween.advance(Duration::from_millis(500));
        let midway = tween.value();

        let redirected =
            tween.redirect(camera(-50.0, 1.0), Duration::from_secs(1), Easing::default());
        assert!(
            redirected.value().close_to(&midway, 1e-9),
            "the redirected move must begin where the camera is"
        );
        assert!(redirected.destination().close_to(&camera(-50.0, 1.0), 1e-9));
    }

    #[test]
    fn reversing_retraces_the_move() {
        let (from, to) = (camera(0.0, 1.0), camera(100.0, 4.0));
        let mut tween = Tween::between(from, to, Duration::from_secs(1));
        tween.advance(Duration::from_millis(250));

        let mut back = tween.reversed();
        assert!(back.destination().close_to(&from, 1e-9));
        // A quarter of the way out is three quarters of the way back.
        assert!((back.progress() - 0.75).abs() < 1e-9, "{}", back.progress());
        assert!(!back.advance(Duration::from_millis(250)));
        assert!(back.value().close_to(&from, 1e-9));
    }
}
