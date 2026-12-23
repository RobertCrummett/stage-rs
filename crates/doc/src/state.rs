//! Slides that have more than one state.
//!
//! §20: a slide is not limited to a single static state. A [`Slide`] is a body
//! and a list of [`Step`]s, and the slide's *k*th state is the body with the
//! first *k* steps applied. A slide with no steps has exactly one state, which
//! is what a slide has always had.
//!
//! Nothing here draws or measures anything. A [`Change`] names an object and
//! says what about it is different; resolving that name against a scene, and
//! writing the property, is the runtime's job (§64). That separation is what
//! lets a deck's states be asserted in a test with no fonts present, and what
//! lets PDF export consume the same states the window does.
//!
//! Design: `docs/design/adr-0013-presentation-states.md`

use crate::blend::Mix;
use crate::plot::Reach;
use crate::{Content, Relative};
use stage_core::PlanePoint;

/// A slide: what it holds, and how it changes while it is on screen.
///
/// `From<Content>` exists, so a deck that has no states writes exactly what it
/// wrote before.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Slide {
    /// Everything on the slide, in every state. A step can hide part of it, but
    /// the body is laid out once and does not change.
    pub body: Content,
    /// What each step after the first changes. `steps.len() + 1` states.
    pub steps: Vec<Step>,
}

impl Slide {
    /// A slide with one state.
    pub fn new(body: Content) -> Self {
        Self { body, steps: Vec::new() }
    }

    /// Adds one press of the forward key.
    ///
    /// Chained from [`crate::Slide::new`] or from `stage_deck::slide`, which is
    /// how a deck writes it.
    #[must_use]
    pub fn step(mut self, step: impl Into<Step>) -> Self {
        self.steps.push(step.into());
        self
    }

    /// Adds many steps, from anything that iterates.
    ///
    /// A slide that reveals a row of a table at a time does not need a feature
    /// for it; it needs a loop, which the deck already has.
    #[must_use]
    pub fn steps<I, S>(mut self, steps: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Step>,
    {
        self.steps.extend(steps.into_iter().map(Into::into));
        self
    }

    /// How many states it has, which is one more than it has steps.
    pub fn states(&self) -> usize {
        self.steps.len() + 1
    }

    /// Every object name any step mentions, in the order first mentioned.
    ///
    /// What a diagnostic needs: these are the names that must resolve against
    /// the laid-out slide, and the ones whose original state has to be
    /// remembered so that stepping backwards can restore it.
    pub fn named(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for step in &self.steps {
            for change in &step.changes {
                if let Some(name) = change.name()
                    && !out.contains(&name)
                {
                    out.push(name);
                }
            }
        }
        out
    }

    /// Objects hidden before the step that first shows them.
    ///
    /// The rule that makes an incremental reveal read the way a deck writes it:
    /// an object some step *shows* must have been hidden, or showing it would
    /// do nothing. Returns each such name with the index of the state it first
    /// appears in, so a state before that one knows to hide it.
    ///
    /// The alternative — making the body mark it hidden — says the same thing
    /// twice, in two places that can disagree.
    ///
    /// **Only where showing it is the first thing said about whether it can be
    /// seen.** An object a step *hides* was visible until then, whatever a
    /// later step does: `hide("legend")` and then `show("legend")` is a legend
    /// that goes away and comes back, and reading the later `show` as "this
    /// began hidden" made it absent from the opening state as well — three
    /// states, and the legend in one of them where the deck wrote two.
    pub fn revealed(&self) -> Vec<(&str, usize)> {
        let mut out: Vec<(&str, usize)> = Vec::new();
        // Names whose first visibility change has been seen, so that nothing
        // after it can change the answer.
        let mut settled: Vec<&str> = Vec::new();
        for (index, step) in self.steps.iter().enumerate() {
            for change in &step.changes {
                let (name, shows) = match change {
                    Change::Show(name) => (name.as_str(), true),
                    Change::Hide(name) => (name.as_str(), false),
                    _ => continue,
                };
                if settled.contains(&name) {
                    continue;
                }
                settled.push(name);
                if shows {
                    // State 0 is the body untouched, so step `index` produces
                    // state `index + 1`.
                    out.push((name, index + 1));
                }
            }
        }
        out
    }
}

impl From<Content> for Slide {
    fn from(body: Content) -> Self {
        Self::new(body)
    }
}

/// A bare string is a slide with one state, which is the smallest slide there
/// is and worth being able to write.
impl From<&str> for Slide {
    fn from(text: &str) -> Self {
        Self::new(Content::from(text))
    }
}

/// See [`Slide`]'s conversion from `&str`.
impl From<String> for Slide {
    fn from(text: String) -> Self {
        Self::new(Content::from(text))
    }
}

/// The smallest scale a step may ask for.
///
/// Small enough to be invisible, which is what `scale(name, 0.0)` means, and
/// large enough that the transform it produces still has an inverse — so a
/// later `shift` of the same object still moves it, and the camera can still
/// frame it. See [`Step::scale`].
///
/// Public so that the runtime, which is where a step's diagnostics are made,
/// can tell a factor that was clamped to this from one an author typed: the
/// builder carries no diagnostics of its own.
pub const MIN_SCALE: f64 = 1e-6;

/// One press of the forward key.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Step {
    /// What the presenter would call this state, for notes and diagnostics.
    pub label: Option<String>,
    /// What it changes, applied in order.
    pub changes: Vec<Change>,
    /// How long, in seconds, the camera, the windows and the plots take to
    /// move between this state and the one before it, either way; `None` is
    /// the presentation's own pace. See [`Step::taking`].
    pub taking: Option<f64>,
}

impl Step {
    /// Names the state this step arrives at, for notes and diagnostics.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// How long the camera, the windows and the plots take to get to this
    /// state, and back from it, in seconds.
    ///
    /// The presentation moves them in under half a second, which suits a
    /// glance at a figure. A zoom from a continent to a field is a journey,
    /// and reads better a little slower. Fades are not moves and keep their
    /// own pace. A number that is not a positive, finite time of seconds is
    /// ignored, and the step moves at the presentation's pace.
    #[must_use]
    pub fn taking(mut self, seconds: f64) -> Self {
        self.taking = Some(seconds);
        self
    }

    /// Reveals a named object, which was hidden until this step.
    #[must_use]
    pub fn show(mut self, name: impl Into<String>) -> Self {
        self.changes.push(Change::Show(name.into()));
        self
    }

    /// Hides a named object.
    #[must_use]
    pub fn hide(mut self, name: impl Into<String>) -> Self {
        self.changes.push(Change::Hide(name.into()));
        self
    }

    /// Fades a named object to an opacity, clamped to `0.0..=1.0`.
    ///
    /// A NaN becomes nothing, which hides the object. `f64::clamp` does not do
    /// that — it propagates a NaN through untouched — and an opacity of NaN
    /// reaches the renderer as a compositing factor that is neither opaque nor
    /// transparent, so what the object looks like is whatever the blend happens
    /// to produce. [`crate::blend::mixture`] documents the same trap; this is
    /// the same ordering, and the reason it is written out rather than
    /// `clamp`ed.
    #[must_use]
    pub fn dim(mut self, name: impl Into<String>, opacity: f64) -> Self {
        let opacity = if opacity > 0.0 { opacity.min(1.0) } else { 0.0 };
        self.changes.push(Change::Dim { name: name.into(), opacity });
        self
    }

    /// Moves a named object.
    #[must_use]
    pub fn shift(
        mut self,
        name: impl Into<String>,
        dx: impl Into<Relative>,
        dy: impl Into<Relative>,
    ) -> Self {
        self.changes.push(Change::Shift { name: name.into(), dx: dx.into(), dy: dy.into() });
        self
    }

    /// Scales a named object about its own centre.
    ///
    /// A factor of nothing or less, or a NaN, is made tiny rather than taken
    /// literally. Zero is the one that looks harmless: it reads as "make it
    /// vanish", and it produces a *singular* transform — a matrix with no
    /// inverse, which the runtime then composes with every later change to the
    /// same object, so a `shift` after a `scale(0.0)` moves nothing and says
    /// nothing. A NaN is worse: it spreads into the object's bounds, and a
    /// camera asked to frame bounds that are NaN blanks the slide.
    ///
    /// Clamped here rather than diagnosed, because a step carries no
    /// diagnostics of its own and the doc model has nowhere to put one — the
    /// runtime is where every other complaint about a change is made (see
    /// `Step::look_on`, whose `across` is checked there). The right home for a
    /// *message* about this is beside that one.
    #[must_use]
    pub fn scale(mut self, name: impl Into<String>, factor: f64) -> Self {
        let factor = if factor.is_finite() && factor > MIN_SCALE { factor } else { MIN_SCALE };
        self.changes.push(Change::Scale { name: name.into(), factor });
        self
    }

    /// Frames a named object (§19). The camera derives the transform from its
    /// bounds; the deck does not write a coordinate.
    #[must_use]
    pub fn look_at(mut self, name: impl Into<String>) -> Self {
        self.changes.push(Change::Look(Target::Object(name.into())));
        self
    }

    /// Frames the whole slide again.
    ///
    /// Puts every pane back to showing all of itself too (§19b): "the whole
    /// slide" with two windows still zoomed into a corner is not the whole of
    /// anything, and a step that returns to the overview would otherwise leave
    /// the presenter to undo the windows by hand.
    #[must_use]
    pub fn whole_slide(mut self) -> Self {
        self.changes.push(Change::Look(Target::Whole));
        self
    }

    /// Dissolves a blend to one of its layers, or to a mix between two
    /// (§19c, §20).
    ///
    /// ```
    /// # use stage_doc::{Slide, Content};
    /// Slide::new(Content::new())
    ///     .step(Step::default().blend_to("field", "gravity"))
    ///     .step(Step::default().blend_to("field", 0.5))
    ///     .step(Step::default().blend_to("field", "topography"));
    /// # use stage_doc::Step;
    /// ```
    ///
    /// A layer *name* is what a step should normally say: it reads as the
    /// sentence being spoken and survives a fourth map being inserted above the
    /// third. A *number* is for the thing a name cannot say — held half way
    /// between two — and is what the presenter's own hand produces.
    ///
    /// Like every other change, this is a property of the state rather than an
    /// action: stepping back lands on the mix the earlier state named, however
    /// far the presenter had scrubbed it by hand in between.
    #[must_use]
    pub fn blend_to(mut self, name: impl Into<String>, to: impl Into<Mix>) -> Self {
        self.changes.push(Change::Blend { name: name.into(), to: to.into() });
        self
    }

    /// Starts a named video, or carries it on from where it is (§26).
    ///
    /// A video that has run to its end starts again, which is what pressing
    /// the key a second time means.
    #[must_use]
    pub fn play(self, name: impl Into<String>) -> Self {
        self.cue(name, crate::video::Cue { playing: Some(true), ..Default::default() })
    }

    /// Stops a named video where it is.
    #[must_use]
    pub fn pause(self, name: impl Into<String>) -> Self {
        self.cue(name, crate::video::Cue { playing: Some(false), ..Default::default() })
    }

    /// Sends a named video to a time, in seconds from its start.
    ///
    /// Playing or stopped, it stays as it was: `seek("film", 1.4).pause("film")`
    /// is "go there and stop", and `seek("film", 0.0).play("film")` is "from
    /// the top". Past the end is the end.
    #[must_use]
    pub fn seek(self, name: impl Into<String>, seconds: f64) -> Self {
        self.cue(name, crate::video::Cue { at: Some(seconds), ..Default::default() })
    }

    /// Runs a named video faster or slower, where 1 is its own speed.
    #[must_use]
    pub fn speed(self, name: impl Into<String>, speed: f64) -> Self {
        self.cue(name, crate::video::Cue { speed: Some(speed), ..Default::default() })
    }

    fn cue(mut self, name: impl Into<String>, cue: crate::video::Cue) -> Self {
        self.changes.push(Change::Video { name: name.into(), cue });
        self
    }

    /// Shows part of a named plot: from one value to another along each axis
    /// (§20, §25).
    ///
    /// ```
    /// # use stage_doc::{Slide, Content, Step};
    /// Slide::new(Content::new())
    ///     .step(Step::default().zoom_plot("decay", (2.0, 3.0), (0.2, 0.5)))
    ///     .step(Step::default().whole_plot("decay"));
    /// ```
    ///
    /// What the wheel does by hand, said by the deck — and in the plot's own
    /// units, which are the ones an author knows: "from two kilometres to
    /// three" rather than a magnification. The plot is drawn again over those
    /// ranges, so its ticks are round values at whatever step now suits them
    /// and its axes are still on the edges of its frame.
    ///
    /// A property of the state, like the camera: stepping back lands on what
    /// the earlier state showed, however far a hand had gone in between. A step
    /// that says nothing about a plot leaves it wherever it is.
    ///
    /// The name is the plot's own, or a tag round it.
    #[must_use]
    pub fn zoom_plot(mut self, name: impl Into<String>, x: (f64, f64), y: (f64, f64)) -> Self {
        self.changes.push(Change::Plot {
            name: name.into(),
            x: Reach::Show(x.0, x.1),
            y: Reach::Show(y.0, y.1),
        });
        self
    }

    /// Shows part of a named plot along its horizontal axis, and leaves the
    /// vertical one however it is.
    #[must_use]
    pub fn zoom_plot_x(mut self, name: impl Into<String>, lo: f64, hi: f64) -> Self {
        self.changes.push(Change::Plot {
            name: name.into(),
            x: Reach::Show(lo, hi),
            y: Reach::Keep,
        });
        self
    }

    /// Shows part of a named plot along its vertical axis, and leaves the
    /// horizontal one however it is.
    #[must_use]
    pub fn zoom_plot_y(mut self, name: impl Into<String>, lo: f64, hi: f64) -> Self {
        self.changes.push(Change::Plot {
            name: name.into(),
            x: Reach::Keep,
            y: Reach::Show(lo, hi),
        });
        self
    }

    /// Shows a named plot whole again, as the deck gave it.
    #[must_use]
    pub fn whole_plot(mut self, name: impl Into<String>) -> Self {
        self.changes.push(Change::Plot { name: name.into(), x: Reach::Whole, y: Reach::Whole });
        self
    }

    /// Points every pane on a coordinate plane at a place (§19b, §20).
    ///
    /// The authorable half of matched zoom: a step can say "both windows, on
    /// the anomaly, showing fifteen hundred metres" without naming an object or
    /// writing a transform.
    ///
    /// `across` is how much ground to show, in the plane's own units, and is
    /// what a scale has to be stated in here — a zoom *factor* would mean
    /// something different in each pane, since the figures are drawn at
    /// different sizes, while an amount of ground means the same thing in both
    /// and is the number an author actually knows. `None` moves the panes and
    /// leaves their magnification alone.
    #[must_use]
    pub fn look_on(
        mut self,
        plane: impl Into<String>,
        at: impl Into<PlanePoint>,
        across: impl Into<Option<f64>>,
    ) -> Self {
        self.changes.push(Change::LookOn {
            plane: plane.into(),
            at: at.into(),
            across: across.into(),
        });
        self
    }
}

/// A single difference between one state and the one before it.
///
/// Every variant is a property the renderer already reads — visibility,
/// opacity, transform — or the camera. That is deliberate: applying a state is
/// then a handful of writes into the retained scene, with nothing measured and
/// no glyph reshaped (§24, §67).
#[derive(Clone, PartialEq, Debug)]
pub enum Change {
    /// Reveal a named object, which was hidden until now.
    Show(String),
    /// Hide a named object.
    Hide(String),
    /// Set a named object's opacity, where 1 is unchanged.
    ///
    /// A subtree property rather than a colour change: the whole group
    /// composites at this alpha, so a figure, its box and its label dim
    /// together and keep their relations to each other.
    Dim {
        /// What to dim.
        name: String,
        /// How opaque to make it.
        opacity: f64,
    },
    /// Move a named object from where it was laid out.
    Shift {
        /// What to move.
        name: String,
        /// How far across.
        dx: Relative,
        /// How far down.
        dy: Relative,
    },
    /// Scale a named object about its own centre.
    Scale {
        /// What to scale.
        name: String,
        /// The factor, where 1 is unchanged.
        factor: f64,
    },
    /// Where the camera looks.
    ///
    /// A property of the state rather than an action, so a state's framing is
    /// the same however the presenter arrived at it — including by pressing
    /// back.
    Look(Target),
    /// Which layer of a named blend is showing (§19c).
    ///
    /// The one change whose value is not directly a property of the node it
    /// names: a mix is resolved into the visibility and opacity of the blend's
    /// *layers*, which are properties the renderer already reads. The blend
    /// node itself is untouched.
    Blend {
        /// Which blend.
        name: String,
        /// Which of its layers, or where between two.
        to: Mix,
    },
    /// What a named video does (§26): run, stop, go somewhere, change speed.
    ///
    /// The one change that is an *instruction* rather than a property. Every
    /// other variant says what is true in a state, so that stepping back lands
    /// where stepping forward did; a video has a clock of its own, and "what
    /// time it is in the film" is not something a state can own without
    /// stopping the film. So a cue is carried out when its state is entered --
    /// from either direction -- and a state that says nothing about a video
    /// leaves it running, or stopped, or wherever a hand stepped it to.
    Video {
        /// Which video, by the name it was tagged with.
        name: String,
        /// What to do.
        cue: crate::video::Cue,
    },
    /// What part of a named plot is showing (§25).
    ///
    /// Not a property the renderer reads: a plot's view is the ranges it is
    /// *lowered* over, so entering a state that names one draws that plot
    /// again. Still a property of the state rather than an instruction — each
    /// state carries what every plot a step has named is showing, so stepping
    /// back lands where stepping forward did.
    Plot {
        /// Which plot, by its own name or a tag round it.
        name: String,
        /// What is said about its horizontal axis.
        x: Reach,
        /// What is said about its vertical axis.
        y: Reach,
    },
    /// Where every pane on a coordinate plane looks (§19b).
    ///
    /// A property of the state for the same reason [`Change::Look`] is. Not a
    /// variant of `Target`, because this frames *several* things at once and by
    /// a place rather than by a name — §19's camera targeting generalized from
    /// objects to coordinates.
    LookOn {
        /// Which plane, matching what a figure declared.
        plane: String,
        /// Where on it to look.
        at: PlanePoint,
        /// How much ground to show, in the plane's own units. `None` keeps
        /// each pane's current magnification.
        across: Option<f64>,
    },
}

impl Change {
    /// The object this change is about, if it is about one.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Show(name) | Self::Hide(name) => Some(name),
            Self::Dim { name, .. }
            | Self::Shift { name, .. }
            | Self::Scale { name, .. }
            | Self::Blend { name, .. }
            | Self::Plot { name, .. }
            | Self::Video { name, .. } => Some(name),
            Self::Look(Target::Object(name)) => Some(name),
            // A plane is not an object: it names a coordinate system that
            // several figures share, and it is checked against the panes on the
            // slide rather than against its tags.
            Self::Look(Target::Whole) | Self::LookOn { .. } => None,
        }
    }
}

/// What the camera frames.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Target {
    /// The slide, whole. The framing every slide starts at.
    #[default]
    Whole,
    /// A named object, framed with the padding §19 asks for.
    Object(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;

    fn step(changes: Vec<Change>) -> Step {
        Step { label: None, changes, taking: None }
    }

    fn slide_with(steps: Vec<Step>) -> Slide {
        Slide { body: Content::single(Item::Space), steps }
    }

    #[test]
    fn a_slide_without_steps_has_one_state() {
        // Which is what every slide has had until now, so nothing a deck
        // already says changes meaning.
        assert_eq!(Slide::new(Content::new()).states(), 1);
    }

    #[test]
    fn each_step_adds_a_state() {
        let slide = slide_with(vec![
            step(vec![Change::Show("a".into())]),
            step(vec![Change::Show("b".into())]),
        ]);
        assert_eq!(slide.states(), 3, "nothing, a, then a and b");
    }

    #[test]
    fn showing_an_object_means_it_was_hidden_until_then() {
        let slide = slide_with(vec![
            step(vec![Change::Show("first".into())]),
            step(vec![Change::Show("second".into())]),
        ]);
        assert_eq!(slide.revealed(), [("first", 1), ("second", 2)]);
    }

    #[test]
    fn an_object_shown_twice_appears_at_the_first_showing() {
        // Otherwise a step that re-shows something already visible would push
        // its first appearance later, which is not what the deck said.
        let slide = slide_with(vec![
            step(vec![Change::Show("a".into())]),
            step(vec![Change::Hide("a".into())]),
            step(vec![Change::Show("a".into())]),
        ]);
        assert_eq!(slide.revealed(), [("a", 1)]);
    }

    #[test]
    fn hiding_alone_does_not_make_something_start_hidden() {
        // A slide that hides a legend halfway through must show it at the
        // start, or the deck's first state is wrong.
        let slide = slide_with(vec![step(vec![Change::Hide("legend".into())])]);
        assert!(slide.revealed().is_empty());
    }

    #[test]
    fn something_hidden_and_then_shown_again_was_there_to_begin_with() {
        // The later `show` used to be read as "this began hidden", so a legend
        // a deck took away and brought back was missing from the opening state
        // too. What decides is the *first* thing said about it.
        let slide = slide_with(vec![
            step(vec![Change::Hide("legend".into())]),
            step(vec![Change::Show("legend".into())]),
        ]);
        assert!(slide.revealed().is_empty(), "{:?}", slide.revealed());

        // And on one press: hidden and shown in the same step is still an
        // object that was there before the step.
        let slide = slide_with(vec![step(vec![
            Change::Hide("legend".into()),
            Change::Show("legend".into()),
        ])]);
        assert!(slide.revealed().is_empty(), "{:?}", slide.revealed());
    }

    #[test]
    fn every_named_object_is_reported_once_in_the_order_written() {
        // These are the names that must resolve, and the nodes whose original
        // state has to be remembered.
        let slide = slide_with(vec![
            step(vec![Change::Show("map".into()), Change::Look(Target::Object("map".into()))]),
            step(vec![Change::Dim { name: "map".into(), opacity: 0.3 }]),
            step(vec![Change::Look(Target::Whole)]),
        ]);
        assert_eq!(slide.named(), ["map"]);
    }

    #[test]
    fn framing_the_whole_slide_names_nothing() {
        assert_eq!(Change::Look(Target::Whole).name(), None);
        assert_eq!(Change::Look(Target::Object("x".into())).name(), Some("x"));
    }

    #[test]
    fn content_is_a_slide() {
        // So a deck with no states writes exactly what it wrote before.
        let slide: Slide = Content::single(Item::Space).into();
        assert_eq!(slide.states(), 1);
    }

    #[test]
    fn a_dim_of_nan_hides_rather_than_compositing_by_nothing() {
        // `f64::clamp` hands a NaN straight back, so this used to reach the
        // renderer as a compositing factor that is neither opaque nor
        // transparent -- and what the object looked like was whatever the blend
        // happened to produce. `blend::mixture` documents the same trap.
        let step = Step::default().dim("x", f64::NAN);
        assert_eq!(step.changes, [Change::Dim { name: "x".into(), opacity: 0.0 }]);
    }

    #[test]
    fn a_dim_outside_the_range_is_still_clamped_to_the_nearer_end() {
        assert_eq!(
            Step::default().dim("x", 2.0).dim("y", -1.0).changes,
            [
                Change::Dim { name: "x".into(), opacity: 1.0 },
                Change::Dim { name: "y".into(), opacity: 0.0 },
            ]
        );
    }

    #[test]
    fn a_scale_of_nothing_is_made_tiny_rather_than_singular() {
        // Zero reads as "make it vanish" and produces a matrix with no inverse,
        // which the runtime then composes with every later change to the same
        // object -- so a `shift` after a `scale(0.0)` moved nothing and said
        // nothing. A NaN is worse: it spreads into the object's bounds, and a
        // camera asked to frame bounds that are NaN blanks the slide.
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let Change::Scale { factor, .. } = Step::default().scale("x", bad).changes[0] else {
                panic!("a scale")
            };
            assert!(factor.is_finite() && factor > 0.0, "{bad} became {factor}");
        }
    }

    #[test]
    fn an_ordinary_scale_is_taken_as_written() {
        let Change::Scale { factor, .. } = Step::default().scale("x", 1.5).changes[0] else {
            panic!("a scale")
        };
        assert_eq!(factor, 1.5);
    }
}
