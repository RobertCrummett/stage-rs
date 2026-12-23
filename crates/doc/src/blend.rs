//! Blends: several co-registered layers in one rectangle, and the mix that
//! says which is showing (§19c).
//!
//! Two pictures of the same ground, dissolved into one another rather than set
//! side by side. The whole of the idea is one number — the **mix** — and this
//! module is the rule that turns that number into what each layer looks like.
//!
//! # The rule, and why it is this one
//!
//! For a mix *m* over *n* layers, with *b* = ⌊*m*⌋:
//!
//! | layer | drawn |
//! |---|---|
//! | *i* ≤ *b* | yes, fully opaque |
//! | *i* = *b* + 1 | yes, at the fraction *m* − *b* |
//! | *i* > *b* + 1 | no |
//!
//! The surprising half is the first row: a layer that has been dissolved
//! *past* stays drawn, fully opaque, under the ones above it. It is a waste of
//! fill and it is the entire reason the dissolve is correct.
//!
//! The obvious rule — draw only the two layers either side of the mix — makes a
//! cross-fade in which both change at once: at the half-way point each is at
//! one half, so what an audience sees through the pair is a quarter of the
//! page, and two opaque maps fade through a flash of the slide's background.
//! Keeping the layer below at full opacity means the incoming one is
//! composited over a solid picture at every instant, and the two together are
//! exactly opaque all the way across.
//!
//! It costs one extra draw per layer already passed, which is why a blend is
//! two or three layers rather than twenty. The alternative was to keep only the
//! layer immediately below opaque, which bounds the cost at three draws and is
//! correct for a *one*-layer step — and wrong for `blend_to(.., 0)` from the
//! third layer, which is exactly what "back to the topography" is.
//!
//! # What it deliberately does not do
//!
//! Register anything. The layers are laid out at one origin and drawn at the
//! size the deck gave them; two figures of the same ground at different sizes
//! do not line up, and nothing here resamples, stretches or crops to make them.
//! That is the same boundary [`crate::Plane`] draws (§19b, ADR-0018): this is a
//! presentation system, and one that resampled figures to fit each other would
//! be a different one. Layout says so when it can see that two layers came out
//! different sizes, which is the honest half of the check.
//!
//! Design: `docs/architecture/blend.md`.

use crate::Content;

/// One layer of a blend.
///
/// Named, always. A step says `blend_to("field", "gravity")` rather than
/// `blend_to("field", 1)`, which reads as the sentence the presenter is about
/// to speak and survives somebody inserting a third map above it. The numeric
/// form still exists for the thing a name cannot say — a mix held part way
/// between two layers — and that is the only thing it is for.
#[derive(Clone, PartialEq, Debug)]
pub struct BlendLayer {
    /// What the deck calls it. Local to the blend, so two blends on one slide
    /// may each have a layer called `gravity` without colliding — a layer name
    /// is not an [`crate::Item::Tagged`] name and is never in the scene's name
    /// table.
    pub name: String,
    /// What is drawn.
    pub body: Content,
}

/// Which layer of a blend a step wants, or where between two.
///
/// Two forms because they answer different questions. A name says *what* — the
/// gravity, the topography — and is what a step in a talk is about. A number
/// says *how far*, which only matters when the answer is "part way", and is
/// what the presenter's own hand produces when they scrub the mix.
#[derive(Clone, PartialEq, Debug)]
pub enum Mix {
    /// A layer, by the name the deck gave it.
    Layer(String),
    /// A position on the stack: 0 is the first layer, 1 the second, and 0.5 is
    /// half of each.
    At(f64),
}

impl From<&str> for Mix {
    fn from(name: &str) -> Self {
        Self::Layer(name.to_string())
    }
}

impl From<String> for Mix {
    fn from(name: String) -> Self {
        Self::Layer(name)
    }
}

impl From<f64> for Mix {
    fn from(at: f64) -> Self {
        Self::At(at)
    }
}

/// So `blend_to("field", 1)` is not a type error over a spelling.
impl From<i32> for Mix {
    fn from(at: i32) -> Self {
        Self::At(f64::from(at))
    }
}

/// See [`Mix`]'s conversion from `i32`.
impl From<usize> for Mix {
    #[allow(clippy::cast_precision_loss)]
    fn from(at: usize) -> Self {
        Self::At(at as f64)
    }
}

impl Mix {
    /// Where on a stack of these layers this is, or `None` for a name none of
    /// them has.
    ///
    /// The first layer of that name, where two share one -- which layout
    /// reports separately, and which is why a step "can only reach the first".
    /// A number is returned as it was written, in or out of the stack:
    /// [`mixture`] clamps it, so the picture is still a picture.
    pub fn position(&self, layers: &[BlendLayer]) -> Option<f64> {
        match self {
            Self::At(position) => Some(*position),
            #[allow(clippy::cast_precision_loss)]
            Self::Layer(name) => {
                layers.iter().position(|layer| layer.name == *name).map(|index| index as f64)
            }
        }
    }
}

/// How opaque each layer of a stack of `count` is at mix `at`.
///
/// Yields `(drawn, opacity)` per layer, bottom first — exactly the two
/// properties the renderer already reads, which is what makes a blend cost
/// nothing new anywhere below the runtime (§24, §62).
///
/// `at` is clamped into `0..=count-1`; a mix outside the stack is an author
/// error that the state resolver diagnoses, and clamping here means the picture
/// is still a picture while it says so. A `NaN` clamps to the first layer.
pub fn mixture(count: usize, at: f64) -> impl Iterator<Item = (bool, f32)> {
    #[allow(clippy::cast_precision_loss)]
    let top = count.saturating_sub(1) as f64;
    // `f64::clamp` panics on a NaN bound and propagates a NaN value, so it is
    // not used: this ordering sends a NaN to zero, which is the first layer.
    let at = if at > 0.0 { at.min(top) } else { 0.0 };
    let base = at.floor();
    let fraction = at - base;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let base = base as usize;
    #[allow(clippy::cast_possible_truncation)]
    (0..count).map(move |i| {
        if i <= base {
            // Passed, and kept opaque: see the module note. It is covered by
            // whatever is above it, and it is what the dissolve composites
            // against.
            (true, 1.0)
        } else if i == base + 1 && fraction > 0.0 {
            (true, fraction as f32)
        } else {
            (false, 1.0)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(count: usize, mix: f64) -> Vec<(bool, f32)> {
        mixture(count, mix).collect()
    }

    #[test]
    fn a_name_is_a_position_only_among_the_layers_that_have_it() {
        let layers: Vec<BlendLayer> = ["topography", "gravity"]
            .into_iter()
            .map(|name| BlendLayer { name: name.to_string(), body: Content::new() })
            .collect();
        assert_eq!(Mix::from("topography").position(&layers), Some(0.0));
        assert_eq!(Mix::from("gravity").position(&layers), Some(1.0));
        // The thing a caller has to be able to tell apart from "the first":
        // it is what turns a misspelling into a diagnostic rather than into
        // the wrong map.
        assert_eq!(Mix::from("gravty").position(&layers), None);
        // A number is not looked up, and not corrected here either.
        assert_eq!(Mix::from(0.5).position(&layers), Some(0.5));
        assert_eq!(Mix::from(7).position(&layers), Some(7.0));
    }

    #[test]
    fn the_first_layer_alone_shows_at_zero() {
        assert_eq!(at(2, 0.0), [(true, 1.0), (false, 1.0)]);
    }

    #[test]
    fn the_second_layer_covers_the_first_at_one() {
        // And the first stays drawn. That is the whole of the dissolve being
        // correct: the incoming layer composites over a solid picture rather
        // than over the page.
        assert_eq!(at(2, 1.0), [(true, 1.0), (true, 1.0)]);
    }

    #[test]
    fn a_fraction_is_a_dissolve_over_an_opaque_layer() {
        assert_eq!(at(2, 0.25), [(true, 1.0), (true, 0.25)]);
    }

    #[test]
    fn every_layer_already_passed_stays_opaque() {
        // So `blend_to(.., 0)` from the top fades two layers out over one that
        // never moves, and no background is ever seen through the middle of it.
        assert_eq!(at(3, 2.0), [(true, 1.0), (true, 1.0), (true, 1.0)]);
    }

    #[test]
    fn the_composite_is_exactly_opaque_at_every_mix() {
        // The property the rule exists for, asserted rather than argued:
        // source-over of the whole stack leaves nothing of the page showing.
        for step in 0..=40 {
            let mix = f64::from(step) / 10.0;
            let mut through = 1.0_f32;
            let mut opaque_below = false;
            for (drawn, alpha) in mixture(5, mix) {
                if !drawn {
                    continue;
                }
                through *= 1.0 - alpha;
                opaque_below |= alpha >= 1.0;
            }
            assert!(opaque_below, "nothing is opaque at {mix}");
            assert!(through <= 1e-6, "{through} of the page shows through at {mix}");
        }
    }

    #[test]
    fn a_mix_past_the_top_is_the_top() {
        assert_eq!(at(2, 7.0), [(true, 1.0), (true, 1.0)]);
        assert_eq!(at(2, -3.0), [(true, 1.0), (false, 1.0)]);
    }

    #[test]
    fn a_nan_is_the_first_layer_rather_than_nothing() {
        // `f64::clamp` propagates a NaN, which would have made every layer's
        // opacity a NaN and the slide blank with no diagnostic anywhere.
        assert_eq!(at(3, f64::NAN), [(true, 1.0), (false, 1.0), (false, 1.0)]);
    }

    #[test]
    fn one_layer_is_a_figure() {
        assert_eq!(at(1, 0.0), [(true, 1.0)]);
        assert_eq!(at(1, 5.0), [(true, 1.0)]);
    }

    #[test]
    fn an_empty_blend_yields_nothing() {
        assert!(at(0, 0.0).is_empty());
    }

    #[test]
    fn a_name_and_a_number_are_both_a_mix() {
        assert_eq!(Mix::from("gravity"), Mix::Layer("gravity".into()));
        assert_eq!(Mix::from(1), Mix::At(1.0));
        assert_eq!(Mix::from(0.5), Mix::At(0.5));
    }
}
