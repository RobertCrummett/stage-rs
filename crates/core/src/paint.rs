//! Paint: how a shape is coloured.
//!
//! Lives in `stage-core` beside [`Path`](crate::Path) and
//! [`Stroke`](crate::Stroke) because a scene node carries one, and the scene
//! must not depend on a renderer (§64). `anti_alias` is a rendering hint rather
//! than style, but it travels with the paint because that is where a caller
//! naturally sets it.

use crate::{Color, FillRule};

/// How to fill a path.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Paint {
    /// The fill colour, including its own alpha.
    pub color: Color,
    /// Which regions of a self-overlapping path count as inside.
    pub fill_rule: FillRule,
    /// An additional opacity multiplier, as a group opacity applies.
    pub opacity: f32,
    /// Whether to antialias. Disabling it is for tests that need to reason
    /// about exact pixel membership, not a quality setting.
    pub anti_alias: bool,
}

impl Paint {
    /// An opaque solid fill.
    pub fn solid(color: Color) -> Self {
        Self { color, fill_rule: FillRule::NonZero, opacity: 1.0, anti_alias: true }
    }

    /// Sets the fill rule.
    #[must_use]
    pub fn with_fill_rule(mut self, rule: FillRule) -> Self {
        self.fill_rule = rule;
        self
    }

    /// Sets the opacity multiplier.
    #[must_use]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Disables antialiasing.
    #[must_use]
    pub fn aliased(mut self) -> Self {
        self.anti_alias = false;
        self
    }

    /// The effective colour, with the opacity multiplier folded into alpha.
    pub fn effective_color(&self) -> Color {
        self.color.fade(self.opacity)
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self::solid(Color::BLACK)
    }
}
