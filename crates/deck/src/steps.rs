//! Writing a slide that changes while it is on screen.
//!
//! §20 and ADR-0013. A slide is a body and a list of steps; its *k*th state is
//! the body with the first *k* steps applied. Each step names objects the body
//! tagged and says what is different about them.
//!
//! ```
//! use stage_deck::prelude::*;
//!
//! let s = slide(content![
//!     place(Top + Left).body(tag("map", "a figure")),
//!     place(Bottom + Left).body(tag("note", "what it shows")),
//! ])
//! .step(show("note").look_at("note"))
//! .step(dim("map", 0.3))
//! .step(whole_slide());
//! assert_eq!(Slide::from(s).states(), 4);
//! ```
//!
//! # Why free functions that are also builders
//!
//! `show("note")` is a whole step, and most steps are one change. `.look_at()`
//! on the result adds a second. The alternative — `step().show("note")` — costs
//! a word on every step to save nothing, and the common case is what the API is
//! measured by (§15).

use stage_doc::{Relative, Slide, Step};

use crate::IntoContent;

/// A slide with states.
///
/// Also reachable as `Slide::new(content)`; this exists so a deck writes
/// `slide(...)` beside `place(...)` and `text(...)` rather than reaching for a
/// type name.
///
/// It returns a [`Slide`] rather than a builder wrapping one. There was a
/// `SlideBuilder`, and it held exactly one field, guarded no invariant --
/// `Slide::body` and `Slide::steps` are both public -- and charged for itself
/// at the end of every stepped slide, where a deck that named `Slide` as its
/// return type had to write `.into()` to convert a slide into a slide.
pub fn slide(body: impl IntoContent) -> Slide {
    Slide::new(body.into_content())
}

// --- steps -------------------------------------------------------------------

/// A step with nothing in it, for a pause: one more press of the key, and
/// nothing changes but the state number.
///
/// Rare, and worth having: a talk sometimes wants a beat.
pub fn hold() -> Step {
    Step::default()
}

/// Reveals a named object, which was hidden until this step (ADR-0013).
pub fn show(name: impl Into<String>) -> Step {
    hold().show(name)
}

/// Hides a named object.
pub fn hide(name: impl Into<String>) -> Step {
    hold().hide(name)
}

/// Sets a named object's opacity, where 1 is unchanged.
pub fn dim(name: impl Into<String>, opacity: f64) -> Step {
    hold().dim(name, opacity)
}

/// Moves a named object from where it was laid out.
pub fn shift(name: impl Into<String>, dx: impl Into<Relative>, dy: impl Into<Relative>) -> Step {
    hold().shift(name, dx, dy)
}

/// Scales a named object about its own centre.
pub fn scale(name: impl Into<String>, factor: f64) -> Step {
    hold().scale(name, factor)
}

/// Frames a named object (§19). The camera derives the transform from its
/// bounds; the deck does not write a coordinate.
pub fn look_at(name: impl Into<String>) -> Step {
    hold().look_at(name)
}

/// Frames the whole slide again, and puts every pane back with it (§19b).
pub fn whole_slide() -> Step {
    hold().whole_slide()
}

/// Dissolves a blend to one of its layers, or to a mix between two (§19c).
///
/// ```
/// # use stage_deck::prelude::*;
/// blend_to("field", "gravity").label("the anomaly");
/// // Or held half way, which is the thing a name cannot say:
/// blend_to("field", 0.5);
/// ```
///
/// See [`Step::blend_to`].
pub fn blend_to(name: impl Into<String>, to: impl Into<stage_doc::Mix>) -> Step {
    hold().blend_to(name, to)
}

/// Starts a named video, or carries it on from where it is (§26).
///
/// ```
/// # use stage_deck::prelude::*;
/// slide(content![tag("film", video("wavefield.mp4"))])
///     .step(play("film").label("the source fires"))
///     .step(seek("film", 1.4).pause("film").label("the reflection"))
///     .step(seek("film", 0.0).speed("film", 0.25).play("film"));
/// ```
///
/// What `v` does by hand, said by the deck: reproducible, recorded by
/// `record`, and about *one* video where a key is about every video on the
/// slide. A step that says nothing about a video leaves it alone, so the film
/// keeps running while the next step reveals a label over it. See
/// [`Step::play`].
pub fn play(name: impl Into<String>) -> Step {
    hold().play(name)
}

/// Stops a named video where it is. See [`play`].
pub fn pause(name: impl Into<String>) -> Step {
    hold().pause(name)
}

/// Sends a named video to a time in seconds, playing or stopped as it was.
/// See [`play`].
pub fn seek(name: impl Into<String>, seconds: f64) -> Step {
    hold().seek(name, seconds)
}

/// Shows part of a named plot: from one value to another along each axis
/// (§25).
///
/// ```
/// # use stage_deck::prelude::*;
/// slide(content![plot().name("decay").series(line(&[[0.0, 1.0], [6.0, 0.1]]))])
///     .step(zoom_plot("decay", (2.0, 3.0), (0.2, 0.5)).label("the knee"))
///     .step(zoom_plot_x("decay", 0.0, 1.0))
///     .step(whole_plot("decay"));
/// ```
///
/// What the wheel does by hand, said by the deck: reproducible, recorded by
/// `record`, exported by `pdf`. The ranges are in the plot's own units, and
/// the plot is drawn again over them rather than magnified — round ticks at
/// whatever step now suits, axes still on the edges of the frame. See
/// [`Step::zoom_plot`].
pub fn zoom_plot(name: impl Into<String>, x: (f64, f64), y: (f64, f64)) -> Step {
    hold().zoom_plot(name, x, y)
}

/// Shows part of a named plot along its horizontal axis only. See
/// [`zoom_plot`].
pub fn zoom_plot_x(name: impl Into<String>, lo: f64, hi: f64) -> Step {
    hold().zoom_plot_x(name, lo, hi)
}

/// Shows part of a named plot along its vertical axis only. See [`zoom_plot`].
pub fn zoom_plot_y(name: impl Into<String>, lo: f64, hi: f64) -> Step {
    hold().zoom_plot_y(name, lo, hi)
}

/// Shows a named plot whole again, as the deck gave it. See [`zoom_plot`].
pub fn whole_plot(name: impl Into<String>) -> Step {
    hold().whole_plot(name)
}

/// Points every pane on a coordinate plane at a place (§19b).
///
/// ```
/// # use stage_deck::prelude::*;
/// look_on("survey", (516_500.0, 4_311_500.0), 1_500.0).label("the anomaly");
/// // Or move the windows and leave the magnification alone:
/// look_on("survey", (516_500.0, 4_311_500.0), None);
/// ```
///
/// `across` is how much ground to show, in the plane's own units. See
/// [`Step::look_on`].
pub fn look_on(
    plane: impl Into<String>,
    at: impl Into<stage_core::PlanePoint>,
    across: impl Into<Option<f64>>,
) -> Step {
    hold().look_on(plane, at, across)
}

#[cfg(test)]
mod tests {
    use stage_doc::Change;

    use super::*;
    use crate::prelude::*;

    #[test]
    fn a_slide_with_no_steps_has_one_state() {
        assert_eq!(slide("just text").states(), 1);
    }

    #[test]
    fn each_step_is_one_press_of_the_key() {
        let s = slide("body").step(show("a")).step(show("b")).step(whole_slide());
        assert_eq!(s.states(), 4);
    }

    #[test]
    fn several_changes_can_happen_on_one_press() {
        // Revealing a figure and flying to it is one beat of a talk, not two.
        let s = slide("body").step(show("figure").look_at("figure"));
        assert_eq!(s.steps[0].changes.len(), 2);
        assert_eq!(s.states(), 2, "still one press");
    }

    #[test]
    fn steps_can_be_generated() {
        // A slide revealing a row at a time needs a loop, not a feature.
        let s = slide("body").steps((1..=4).map(|n| show(format!("row{n}"))));
        assert_eq!(s.states(), 5);
        assert_eq!(s.named(), ["row1", "row2", "row3", "row4"]);
    }

    #[test]
    fn a_hold_is_a_press_that_changes_nothing() {
        let s = slide("body").step(hold());
        assert_eq!(s.states(), 2);
        assert!(s.steps[0].changes.is_empty());
    }

    #[test]
    fn opacity_is_clamped_rather_than_refused() {
        let s = slide("body").step(dim("x", 2.0));
        assert_eq!(s.steps[0].changes, [Change::Dim { name: "x".into(), opacity: 1.0 }]);
    }

    #[test]
    fn a_step_can_be_labelled() {
        let s = slide("body").step(show("x").label("the anomaly"));
        assert_eq!(s.steps[0].label.as_deref(), Some("the anomaly"));
    }

    #[test]
    fn changes_keep_the_order_they_were_written_in() {
        // Two changes to the same object on one press must compose the way the
        // deck reads, not the way a map happens to iterate.
        let s = slide("body").step(dim("x", 0.5).dim("x", 0.2));
        assert_eq!(
            s.steps[0].changes,
            [
                Change::Dim { name: "x".into(), opacity: 0.5 },
                Change::Dim { name: "x".into(), opacity: 0.2 },
            ]
        );
    }

    #[test]
    fn a_scale_that_cannot_be_applied_is_made_tiny_rather_than_singular() {
        // The free function goes through `Step::scale`, which is where the
        // clamp lives; this is what says the two agree. A factor of zero is a
        // matrix with no inverse, and the runtime composes it with every later
        // change to the same object -- so a `shift` afterwards moved nothing
        // and said nothing.
        for bad in [0.0, -2.0, f64::NAN] {
            let Change::Scale { factor, .. } =
                slide("body").step(scale("x", bad)).steps[0].changes[0]
            else {
                panic!("a scale")
            };
            assert!(factor.is_finite() && factor > 0.0, "{bad} became {factor}");
        }
    }

    #[test]
    fn a_shift_may_be_relative_or_absolute() {
        let s = slide("body").step(shift("x", inches(1.0), em(2.0)));
        let Change::Shift { dx, dy, .. } = &s.steps[0].changes[0] else { panic!("a shift") };
        assert_eq!(dx.abs, Abs::inches(1.0));
        assert_eq!(dy.em, 2.0);
    }
}
