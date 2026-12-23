//! Plots that can be looked into (§25).
//!
//! A plot is a window onto data. The wheel over one makes its *ranges*
//! narrower about whatever value is under the pointer, a drag slides them, and
//! each time the plot is drawn again over the ranges it has been left with — so
//! the frame stays where the deck put it, the ticks are chosen again at round
//! values for what is showing, the axes stay on its edges, and a line is as
//! thick as it was. Nothing is magnified. That is the difference between this
//! and the camera, which makes a plot bigger the way it makes a photograph
//! bigger, and it is why a plot has a view of its own rather than borrowing
//! the slide's.
//!
//! # Shaped like a pane, and not one
//!
//! Everything about *who* moved a view and *where it comes back from* is
//! [`crate::panes`]' answer, reused: a hand and a step are both drivers, the
//! step wins where they meet, a wheel notch eases and a drag does not, Escape
//! puts it back, and only what a hand found travels on a `resume:` line (§58).
//!
//! What differs is what a view *is*. A pane's is a transform, which the
//! renderer already reads, so moving one is a write into the scene. A plot's is
//! a pair of ranges, and showing different ones means lowering the plot again —
//! measuring tick labels needs a font — so this module only decides what the
//! ranges should be and [`crate::Compiled::replot`] draws them.
//!
//! # Arithmetic along an axis, not on its values
//!
//! A [`Span`] holds positions *along* each axis: the value itself on an even
//! axis and its logarithm on a logarithmic one (`Scale::flat`). Zooming about a
//! point, sliding and easing are all done on those, so a zoom on a logarithmic
//! axis is a zoom by ratio and none of the code below asks which kind of axis
//! it is on.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use stage_core::paint::Paint;
use stage_core::{Abs, Color, Name, NodeId, Path, Point, Rect, Transform};
use stage_doc::plot::{Scale, View};
use stage_scene::{Plotted, Scene, Shape};

use crate::anim::{Animate, Tween};
use crate::deck::Compiled;
use crate::panes::Move;

/// A plot on a slide, as the runtime needs to see it.
#[derive(Clone, PartialEq, Debug)]
pub struct Window {
    /// The node everything it draws is under.
    pub node: NodeId,
    /// What it is known by: its name, or where it comes among its slide's
    /// plots, counting from one.
    ///
    /// A number can never be mistaken for a name, because a name cannot begin
    /// with a digit.
    pub key: String,
    /// What it is showing, as layout last drew it.
    pub drawn: Plotted,
    /// The plots it is looked into with: every plot on the slide with the same
    /// link shows the same ranges (`Plot::link`).
    pub link: Option<String>,
    /// Whether the slide draws the pointer over it (`Plot::pointer_drawn`): no
    /// crosshair over it, no cross on it, and the system pointer hidden there.
    pub pointer_drawn: bool,
    /// Whether a zoom keeps its axes in proportion (`Plot::keep_aspect`).
    pub keep_aspect: bool,
    /// The plot whose view it boxes, by name (`Plot::locates`): every gesture
    /// over this one is about that one, and this one is never looked into.
    pub locates: Option<String>,
    /// How that plot's coordinates sit in this one's, when they are not the
    /// same (`Plot::locates_map`). Only ever a map that can be undone: a plot
    /// whose map cannot is taken not to box anything.
    pub locate_map: Option<stage_doc::LocateMap>,
}

/// Which part of a plot a hand is over, and so which of its axes a gesture
/// there is about.
///
/// Over the data, both. Over the numbers along the bottom, only the horizontal
/// one; over the numbers up the side, only the vertical one — which is how a
/// presenter stretches a curve along time without also losing its height, and
/// needs no modifier to do it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// The plotting area, or anywhere on the plot that is not an axis.
    Data,
    /// The strip under the plotting area.
    Across,
    /// The strip to its left.
    Up,
}

impl Part {
    /// Which axes a gesture here moves: across, then up.
    pub fn axes(self) -> (bool, bool) {
        match self {
            Self::Data => (true, true),
            Self::Across => (true, false),
            Self::Up => (false, true),
        }
    }
}

/// A plot's two ranges, as positions along its axes.
///
/// `x` runs from the left of the plotting area to its right and `y` from its
/// bottom to its top, so a reversed axis has its larger end first and nothing
/// that uses one has to ask.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    /// Left, then right.
    pub x: (f64, f64),
    /// Bottom, then top.
    pub y: (f64, f64),
}

impl Animate for Span {
    fn lerp(self, other: Self, t: f64) -> Self {
        let between = |a: (f64, f64), b: (f64, f64)| (a.0.lerp(b.0, t), a.1.lerp(b.1, t));
        Self { x: between(self.x, other.x), y: between(self.y, other.y) }
    }
}

/// The furthest a plot can be zoomed out, as a multiple of what the deck gave
/// it.
///
/// Generous — an axis a million times wider than its data is a dot — and
/// there because a wheel left spinning should stop somewhere a presenter can
/// still find their way back from by hand.
const WIDEST: f64 = 1e6;

/// The narrowest a range can be, as a fraction of how far along its axis it is.
///
/// Past this two neighbouring ticks are the same `f64`, and the plot would draw
/// one tick where it meant five.
const NARROWEST: f64 = 1e-11;

/// How far along a logarithmic axis a view may reach, in decades either side
/// of one. Three hundred is where `f64` itself runs out.
const DECADES: f64 = 300.0;

impl Span {
    /// The same ranges made narrower by a factor about a place in the plotting
    /// area, on the axes asked for.
    ///
    /// `about` is fractions of the area, across and up, and what was at that
    /// place stays there — which is what makes a zoom feel attached to the
    /// pointer rather than to the frame. A factor above one moves closer.
    ///
    /// An axis that would end up narrower or wider than a plot can show is left
    /// as it was rather than clamped part of the way: a notch that half works
    /// would move the value out from under the pointer.
    #[must_use]
    pub fn zoomed(
        self,
        factor: f64,
        about: (f64, f64),
        axes: (bool, bool),
        home: Self,
        log: (bool, bool),
    ) -> Self {
        if !(factor.is_finite() && factor > 0.0) {
            return self;
        }
        let axis = |range: (f64, f64), at: f64, home: (f64, f64), log: bool| {
            let anchor = range.0 + (range.1 - range.0) * at;
            let next = (anchor + (range.0 - anchor) / factor, anchor + (range.1 - anchor) / factor);
            if usable(next, home, log) { next } else { range }
        };
        Self {
            x: if axes.0 { axis(self.x, about.0, home.x, log.0) } else { self.x },
            y: if axes.1 { axis(self.y, about.1, home.y, log.1) } else { self.y },
        }
    }

    /// The same ranges moved along, by fractions of the plotting area.
    ///
    /// Positive `across` shows what was further right and positive `up` what
    /// was higher, whichever way either axis runs.
    #[must_use]
    pub fn slid(
        self,
        across: f64,
        up: f64,
        axes: (bool, bool),
        home: Self,
        log: (bool, bool),
    ) -> Self {
        let axis = |range: (f64, f64), by: f64, home: (f64, f64), log: bool| {
            let step = (range.1 - range.0) * by;
            let next = (range.0 + step, range.1 + step);
            if step.is_finite() && usable(next, home, log) { next } else { range }
        };
        Self {
            x: if axes.0 { axis(self.x, across, home.x, log.0) } else { self.x },
            y: if axes.1 { axis(self.y, up, home.y, log.1) } else { self.y },
        }
    }

    /// Whether two views would draw the same plot, near enough.
    ///
    /// Measured against how wide the ranges are, because a difference that is
    /// nothing on an axis in kilometres is the whole of one in nanofarads.
    pub fn close_to(&self, other: &Self, tolerance: f64) -> bool {
        let near = |a: (f64, f64), b: (f64, f64)| {
            let scale = (a.1 - a.0).abs().max((b.1 - b.0).abs());
            (a.0 - b.0).abs() <= scale * tolerance && (a.1 - b.1).abs() <= scale * tolerance
        };
        near(self.x, other.x) && near(self.y, other.y)
    }
}

/// Whether a range is one a plot can be drawn over.
fn usable(range: (f64, f64), home: (f64, f64), log: bool) -> bool {
    let (lo, hi) = range;
    if !(lo.is_finite() && hi.is_finite()) {
        return false;
    }
    let width = (hi - lo).abs();
    let along = lo.abs().max(hi.abs()).max(f64::MIN_POSITIVE);
    if width < along * NARROWEST || width == 0.0 {
        return false;
    }
    if width > (home.1 - home.0).abs() * WIDEST {
        return false;
    }
    !log || (lo.abs() <= DECADES && hi.abs() <= DECADES)
}

impl Window {
    /// A zoom from `from`, by `factor` about `about`, as a hand over `part`
    /// asks for it.
    ///
    /// Over the numbers a zoom moves that axis alone, unless the plot keeps
    /// its aspect: then both axes move by the same factor wherever the hand is,
    /// and a zoom one of them cannot take is refused whole, since half of one
    /// would stretch the map it is there to keep.
    pub fn zoom(&self, from: Span, factor: f64, about: (f64, f64), part: Part) -> Span {
        let axes = if self.keep_aspect { (true, true) } else { part.axes() };
        let to = from.zoomed(factor, about, axes, self.home(), self.drawn.log);
        if self.keep_aspect && ((to.x == from.x) != (to.y == from.y)) { from } else { to }
    }

    /// How each axis is spaced.
    fn scales(&self) -> (Scale, Scale) {
        let of = |log: bool| if log { Scale::Log } else { Scale::Linear };
        (of(self.drawn.log.0), of(self.drawn.log.1))
    }

    /// A pair of ranges in the plot's own units, as positions along its axes.
    fn flat(&self, x: (f64, f64), y: (f64, f64)) -> Span {
        let (across, up) = self.scales();
        Span { x: (across.flat(x.0), across.flat(x.1)), y: (up.flat(y.0), up.flat(y.1)) }
    }

    /// What it is showing now.
    pub fn showing(&self) -> Span {
        self.flat(self.drawn.x, self.drawn.y)
    }

    /// What the deck gave it, which is where it goes back to.
    pub fn home(&self) -> Span {
        self.flat(self.drawn.home.0, self.drawn.home.1)
    }

    /// A view as the ranges it asks for, with the deck's own on any axis it
    /// says nothing about.
    pub fn span_of(&self, view: &View) -> Span {
        let (across, up) = self.scales();
        let home = self.home();
        // A range the axis cannot show is not one a view can ask for; the
        // lowering would ignore it too, and the two have to agree about where
        // the plot is.
        let pick = |seen: Option<(f64, f64)>, scale: Scale, own: (f64, f64)| match seen {
            Some((lo, hi)) if scale.can_show(lo, hi) && lo != hi => {
                (scale.flat(lo), scale.flat(hi))
            }
            _ => own,
        };
        Span { x: pick(view.x, across, home.x), y: pick(view.y, up, home.y) }
    }

    /// Positions along the axes, as a view in the plot's own units.
    ///
    /// `whole` says which axes are, exactly, as the deck gave them: those are
    /// left for the plot to fit, so a view that is back where it started draws
    /// the plot the deck drew rather than one a rounding away from it.
    pub fn view_of(&self, span: Span, whole: (bool, bool)) -> View {
        let (across, up) = self.scales();
        View {
            x: (!whole.0).then(|| (across.lift(span.x.0), across.lift(span.x.1))),
            y: (!whole.1).then(|| (up.lift(span.y.0), up.lift(span.y.1))),
        }
    }

    /// Where a point in the plot's own coordinates sits in its plotting area,
    /// as fractions across and up.
    ///
    /// Not confined to nought and one: a point over the axis numbers is a
    /// little outside the area, and zooming about a place just past the edge
    /// is what a hand there means.
    pub fn fractions(&self, local: Point) -> (f64, f64) {
        let area = self.drawn.area;
        (
            (local.x - area.min.x).to_pt() / area.width().to_pt(),
            (area.max.y - local.y).to_pt() / area.height().to_pt(),
        )
    }

    /// Where the plot this one boxes (`Plot::locates`) should look once a hand
    /// on this one has moved its box.
    ///
    /// `goal` is where that plot is heading; `hand` is how far the hand moved,
    /// as fractions of this plot's area across and up -- the hand's own
    /// movement, not the view's, since the box goes *with* the hand; and
    /// `held` is where the hand took hold, as fractions too, on the first
    /// movement of a drag. A drag that takes hold outside the box first brings
    /// the box to the hand, centred there, which is what reaching for another
    /// part of the survey means: nobody should have to find the box first.
    ///
    /// The box is the located plot's ranges drawn in this plot's units, so a
    /// distance along this plot is the same distance along that one -- the
    /// reason the two must share their units. What the result is refused by
    /// is that plot's own sliding: a box cannot be dragged anywhere the plot
    /// could not have been slid to by hand.
    pub fn steer(
        &self,
        target: &Self,
        goal: Span,
        held: Option<(f64, f64)>,
        hand: (f64, f64),
    ) -> Span {
        if let Some(carry) = self.locate_map {
            return self.steer_through(carry, target, goal, held, hand);
        }
        let shown = self.showing();
        let (wide, tall) = (shown.x.1 - shown.x.0, shown.y.1 - shown.y.0);
        let mut to = goal;
        if let Some((across, up)) = held {
            let at = (shown.x.0 + wide * across, shown.y.0 + tall * up);
            let within = |value: f64, range: (f64, f64)| {
                value >= range.0.min(range.1) && value <= range.0.max(range.1)
            };
            if !(within(at.0, goal.x) && within(at.1, goal.y)) {
                let half = ((goal.x.1 - goal.x.0) / 2.0, (goal.y.1 - goal.y.0) / 2.0);
                to = Span { x: (at.0 - half.0, at.0 + half.0), y: (at.1 - half.1, at.1 + half.1) };
            }
        }
        // Along this plot's axes, then as fractions of what that one shows,
        // which is the unit its own sliding is in.
        let (along, rise) = (hand.0 * wide, hand.1 * tall);
        let (its_wide, its_tall) = (to.x.1 - to.x.0, to.y.1 - to.y.0);
        to.slid(along / its_wide, rise / its_tall, (true, true), target.home(), target.drawn.log)
    }

    /// [`Self::steer`] when the plot this one boxes is drawn in other
    /// coordinates (`Plot::locates_map`): the box is that plot's view carried
    /// through `carry`, so where the hand took hold, and how far it moved, are
    /// carried back before they move that plot.
    ///
    /// Taking hold outside the box means outside the carried box itself -- a
    /// turned rectangle -- not outside the rectangle round it: a hand in the
    /// corner the turn leaves empty is reaching for another part of the
    /// ground, and the box comes to it.
    fn steer_through(
        &self,
        carry: stage_doc::LocateMap,
        target: &Self,
        goal: Span,
        held: Option<(f64, f64)>,
        hand: (f64, f64),
    ) -> Span {
        let (its_across, its_up) = target.scales();
        let mut to = goal;
        if let Some(fractions) = held
            && let Some(at) = carry.undo(self.value_at(fractions))
        {
            let at = (its_across.flat(at.0), its_up.flat(at.1));
            let within = |value: f64, range: (f64, f64)| {
                value >= range.0.min(range.1) && value <= range.0.max(range.1)
            };
            if !(within(at.0, goal.x) && within(at.1, goal.y)) {
                let half = ((goal.x.1 - goal.x.0) / 2.0, (goal.y.1 - goal.y.0) / 2.0);
                to = Span { x: (at.0 - half.0, at.0 + half.0), y: (at.1 - half.1, at.1 + half.1) };
            }
        }
        // The hand's movement in this plot's values, about its middle (exact
        // on the even axes a map has), then in that plot's.
        let from = self.value_at((0.5, 0.5));
        let past = self.value_at((0.5 + hand.0, 0.5 + hand.1));
        let Some((dx, dy)) = carry.undo_delta((past.0 - from.0, past.1 - from.1)) else {
            return goal;
        };
        let middle =
            (its_across.lift((to.x.0 + to.x.1) / 2.0), its_up.lift((to.y.0 + to.y.1) / 2.0));
        let (along, rise) = (
            its_across.flat(middle.0 + dx) - its_across.flat(middle.0),
            its_up.flat(middle.1 + dy) - its_up.flat(middle.1),
        );
        let (its_wide, its_tall) = (to.x.1 - to.x.0, to.y.1 - to.y.0);
        to.slid(along / its_wide, rise / its_tall, (true, true), target.home(), target.drawn.log)
    }

    /// Values in this plot's units as `other` has them: carried through the
    /// map between the two when one boxes the other through one
    /// (`Plot::locates_map`), and otherwise the same values, the two sharing
    /// their units.
    pub fn carried_to(&self, other: &Self, at: (f64, f64)) -> Option<(f64, f64)> {
        match (self.locate_map, other.locate_map) {
            (Some(carry), _) if self.locates.as_deref() == Some(other.key.as_str()) => {
                carry.undo(at)
            }
            (_, Some(carry)) if other.locates.as_deref() == Some(self.key.as_str()) => {
                Some(carry.apply(at))
            }
            _ => Some(at),
        }
    }

    /// The values at a place in the plotting area, given as fractions across
    /// and up ([`Self::fractions`]), in the plot's own units.
    pub fn value_at(&self, fractions: (f64, f64)) -> (f64, f64) {
        let (across, up) = self.scales();
        let span = self.showing();
        (
            across.lift(span.x.0 + (span.x.1 - span.x.0) * fractions.0),
            up.lift(span.y.0 + (span.y.1 - span.y.0) * fractions.1),
        )
    }

    /// Where values in the plot's own units sit in its plotting area, as
    /// fractions across and up: [`Self::value_at`] the other way round.
    pub fn fractions_of(&self, value: (f64, f64)) -> (f64, f64) {
        let (across, up) = self.scales();
        let span = self.showing();
        (
            (across.flat(value.0) - span.x.0) / (span.x.1 - span.x.0),
            (up.flat(value.1) - span.y.0) / (span.y.1 - span.y.0),
        )
    }

    /// Whether this plot and `other` show the same ground: looked into together
    /// (`Plot::link`), or one boxing the other (`Plot::locates`) -- in the same
    /// units, or through a map ([`Self::carried_to`]).
    pub fn joined_with(&self, other: &Self) -> bool {
        self.node != other.node
            && ((self.link.is_some() && self.link == other.link)
                || self.locates.as_deref() == Some(other.key.as_str())
                || other.locates.as_deref() == Some(self.key.as_str()))
    }

    /// Which part of the plot a point in its own coordinates is over, or `None`
    /// if it is not over the plot at all.
    pub fn part(&self, local: Point) -> Option<Part> {
        let (frame, area) = (self.drawn.frame, self.drawn.area);
        if area.contains(local) {
            return Some(Part::Data);
        }
        if !frame.contains(local) {
            return None;
        }
        let within_x = local.x >= area.min.x && local.x <= area.max.x;
        let within_y = local.y >= area.min.y && local.y <= area.max.y;
        Some(if within_x && local.y > area.max.y {
            Part::Across
        } else if within_y && local.x < area.min.x {
            Part::Up
        } else {
            Part::Data
        })
    }
}

/// Every plot on a slide that has something drawn, in the order the deck wrote
/// them.
///
/// The key counts every plot on the slide, drawn or not, so that a plot with
/// no name is still the second plot when the first is waiting for its solver.
pub fn windows(deck: &Compiled, slide: usize) -> Vec<Window> {
    let Some(scene) = deck.slide(slide) else { return Vec::new() };
    deck.plots_on(slide)
        .enumerate()
        .filter_map(|(index, slot)| {
            let drawn = **scene.get(slot.node)?.plot.as_ref()?;
            drawn.is_drawn().then(|| Window {
                node: slot.node,
                key: slot.plot.name.clone().unwrap_or_else(|| (index + 1).to_string()),
                drawn,
                link: slot.plot.link.clone(),
                pointer_drawn: slot.plot.pointer_drawn,
                keep_aspect: slot.plot.keep_aspect,
                // A map that cannot be undone boxes nothing: layout said so,
                // and drew no box.
                locates: slot
                    .plot
                    .locates
                    .clone()
                    .filter(|_| slot.plot.locates_map.is_none_or(|map| map.is_invertible())),
                locate_map: slot.plot.locates_map.filter(stage_doc::LocateMap::is_invertible),
            })
        })
        .collect()
}

/// Whether a node and everything above it is being drawn.
fn showing(scene: &Scene, id: NodeId) -> bool {
    let mut at = Some(id);
    while let Some(id) = at {
        let Some(node) = scene.get(id) else { return false };
        if !node.visible || node.opacity <= 0.0 {
            return false;
        }
        at = node.parent;
    }
    true
}

/// The plot a world point is over, the part of it, and the point in the plot's
/// own coordinates.
///
/// Latest in draw order first, like a pane. A plot that is hidden, or that the
/// deck has asked hands to be kept off, is not found: the gesture is then the
/// slide's, which is what a presenter pointing at empty space means.
pub fn under(scene: &Scene, plots: &[Window], world: Point) -> Option<(Window, Part, Point)> {
    plots.iter().rev().find_map(|plot| {
        if plot.drawn.fixed || !showing(scene, plot.node) {
            return None;
        }
        let local = scene.world_transform(plot.node).invert()?.apply(world);
        Some((plot.clone(), plot.part(local)?, local))
    })
}

/// A cross on a plot, at the place the pointer is over in a plot it shows the
/// same ground as (§25): the same values, in its own units.
///
/// Drawn as the system's crosshair pointer is drawn, and the same size on the
/// screen, so the two read as a pair: the pointer over one map, its twin over
/// the other (24 October 2026: "Both cross hairs should look the same. I like
/// how the real cursor side looks now, the other slide is too big").
#[derive(Clone, PartialEq, Debug)]
pub struct Crosshair {
    /// The plot it is drawn on, by its key.
    pub plot: String,
    /// Where, in the plot's own units: across, then up.
    pub at: (f64, f64),
    /// Where it is drawn, in world coordinates.
    pub centre: Point,
    /// The corners of the plot's plotting area, in world coordinates: the
    /// cross is cut off at its edge.
    pub area: [Point; 4],
}

/// A pointer over the plotting area of a plot that shows the same ground as
/// others: the pointer is a crosshair, and they draw crosses.
#[derive(Clone, PartialEq, Debug)]
pub struct Hover {
    /// The plot the pointer is over, by its key.
    pub plot: String,
    /// The values under the pointer, in its units.
    pub at: (f64, f64),
    /// A cross on each of the others that is showing those values. One that
    /// is looking somewhere else -- a close-up whose box is elsewhere on the
    /// survey -- draws none.
    pub crosses: Vec<Crosshair>,
}

/// What a pointer at a world point is over, if it is the plotting area of a
/// plot that shows the same ground as another (`Window::joined_with`).
///
/// Found as a gesture finds its plot ([`under`]), so a hidden plot is never the
/// one hovered, and nor is a fixed one: it takes no gestures, and a crosshair
/// over it would promise one. A fixed plot still draws its cross when another
/// is hovered -- it shows the same ground, which is all a cross says.
///
/// Nor is a plot whose pointer the slide draws (`Plot::pointer_drawn`), and no
/// cross is drawn on one: something else marks the place there.
pub fn hover(scene: &Scene, plots: &[Window], world: Point) -> Option<Hover> {
    let (plot, _, local) = under(scene, plots, world)?;
    if !plot.drawn.area.contains(local) || plot.pointer_drawn {
        return None;
    }
    let partners: Vec<&Window> = plots
        .iter()
        .filter(|other| {
            plot.joined_with(other) && !other.pointer_drawn && showing(scene, other.node)
        })
        .collect();
    if partners.is_empty() {
        return None;
    }
    let at = plot.value_at(plot.fractions(local));
    let crosses = partners
        .into_iter()
        .filter_map(|other| {
            let (fx, fy) = other.fractions_of(plot.carried_to(other, at)?);
            if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
                return None;
            }
            let area = other.drawn.area;
            let world = scene.world_transform(other.node);
            let (x, y) = (area.min.x + area.width() * fx, area.max.y - area.height() * fy);
            Some(Crosshair {
                plot: other.key.clone(),
                at,
                centre: world.apply(Point::new(x, y)),
                area: [
                    Point::new(area.min.x, area.min.y),
                    Point::new(area.max.x, area.min.y),
                    Point::new(area.max.x, area.max.y),
                    Point::new(area.min.x, area.max.y),
                ]
                .map(|corner| world.apply(corner)),
            })
        })
        .collect();
    Some(Hover { plot: plot.key, at, crosses })
}

/// Whether a world point is over the plotting area of a plot whose pointer the
/// slide draws (`Plot::pointer_drawn`), found as a gesture finds its plot.
pub fn over_drawn_pointer(scene: &Scene, plots: &[Window], world: Point) -> bool {
    under(scene, plots, world)
        .is_some_and(|(plot, _, local)| plot.pointer_drawn && plot.drawn.area.contains(local))
}

/// The crosses as a scene in **device pixels**, drawn with no transform:
/// `to_device` takes a world point to a pixel, and `per_point` is how many
/// pixels make one of the logical pixels `look` is measured in -- the
/// window's scale, so a cross is the size of the real pointer on that screen.
///
/// Each is the pointer's own figure, from `look` (`stage_platform::crosshair`):
/// a core with arms reaching `look.reach` from the centre, outlined all round,
/// set on the pixel grid so its edges are as sharp as the pointer's, and cut
/// off at the edge of its plot's plotting area. In screen space, so it is the
/// same size at any zoom, and part of nothing a `render` or `pdf` writes,
/// which have no hand.
pub fn crosshair_scene(
    crosses: &[Crosshair],
    to_device: Transform,
    look: &stage_platform::CrosshairLook,
    per_point: f64,
) -> Scene {
    let mut scene = Scene::new();
    let colour = |c: [u8; 4]| Color::rgba(c[0], c[1], c[2], c[3]);
    for cross in crosses {
        let centre = to_device.apply(cross.centre);
        // Snapped and built as the pointer's own picture is (`CrosshairLook::sprite`), by the same functions.
        let (cx, cy) =
            (look.snap(centre.x.to_pt(), per_point), look.snap(centre.y.to_pt(), per_point));
        let corners = cross.area.map(|corner| to_device.apply(corner));
        let low = corners.iter().fold(corners[0], |a, b| Point::new(a.x.min(b.x), a.y.min(b.y)));
        let high = corners.iter().fold(corners[0], |a, b| Point::new(a.x.max(b.x), a.y.max(b.y)));
        let group = scene.add_group(None);
        scene.set_clip(group, Path::rect(Rect::from_corners(low, high)));
        for ([left, top, right, bottom], rgba) in look.bars((cx, cy), per_point) {
            let rect = Rect::from_corners(
                Point::new(Abs::pt(left), Abs::pt(top)),
                Point::new(Abs::pt(right), Abs::pt(bottom)),
            );
            scene.add_shape(
                Some(group),
                Shape::filled(Path::rect(rect), Paint::solid(colour(rgba))),
            );
        }
    }
    scene
}

/// Every plot at a node or under it.
///
/// Under it, because the name a step uses goes round whatever the author put
/// it round: the plot's own, or a tag about the plot and its caption.
pub fn plots_under(scene: &Scene, id: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut pending = vec![id];
    while let Some(next) = pending.pop() {
        let Some(node) = scene.get(next) else { continue };
        if node.plot.is_some() {
            found.push(next);
        }
        pending.extend(node.children.iter().copied());
    }
    found
}

/// A screen distance in a plot's own coordinates.
///
/// A delta rather than a point, so the translation drops out — the same
/// reasoning, and the same arithmetic, as [`crate::panes::Aim::delta`].
pub fn local_delta(
    scene: &Scene,
    camera: &crate::Camera,
    viewport: stage_core::Size,
    plot: &Window,
    dx: Abs,
    dy: Abs,
) -> Option<(Abs, Abs)> {
    let to_page = camera.view(viewport).invert()?;
    let to_plot = scene.world_transform(plot.node).invert()?;
    let at = |point: Point| to_plot.apply(to_page.apply(point));
    let (origin, moved) = (at(Point::ZERO), at(Point::new(dx, dy)));
    Some((moved.x - origin.x, moved.y - origin.y))
}

/// One plot's view, in the form that travels on a `resume:` line (§58).
///
/// The plot's key and the two ranges it is showing, in its own units:
/// `--plot <key>,<x0>,<x1>,<y0>,<y1>`, once per plot a hand has moved. In data
/// units rather than as a zoom and a centre because that is what a plot's view
/// *is* — and so, unlike a pane's, it keeps its meaning across an edit: move
/// the plot on the slide, resize it, and "from two to three" still means from
/// two to three.
#[derive(Clone, PartialEq, Debug)]
pub struct PlotLook {
    /// Its name, or its place among the slide's plots.
    pub plot: String,
    /// Left, then right.
    pub x: (f64, f64),
    /// Bottom, then top.
    pub y: (f64, f64),
}

impl PlotLook {
    /// The view this asks for, or `None` if the numbers are not one.
    ///
    /// Refuses `inf` and `NaN` for the reason `--camera` does: both parse as
    /// `f64`, and a range with one in it draws nothing with nothing to say why.
    #[must_use]
    pub fn view(&self) -> Option<View> {
        let ok = |(lo, hi): (f64, f64)| lo.is_finite() && hi.is_finite() && lo != hi;
        (ok(self.x) && ok(self.y)).then_some(View { x: Some(self.x), y: Some(self.y) })
    }

    /// Whether the key is one a plot could have: a name, or a count from one.
    #[must_use]
    pub fn is_addressable(&self) -> bool {
        match self.plot.parse::<usize>() {
            Ok(place) => place >= 1,
            Err(_) => Name::new(self.plot.as_str()).is_some(),
        }
    }
}

/// One plot's view while it is anywhere but where the deck put it.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// What it is showing now.
    now: Span,
    /// Where it is heading, while it is easing there.
    ///
    /// Kept apart from `now` for the reason a pane keeps its own: a second
    /// wheel notch has to compound from the *destination* rather than from
    /// wherever the easing has reached, or spinning the wheel quickly arrives
    /// somewhere spinning it slowly would not.
    moving: Option<Tween<Span>>,
    /// Which axes will be, once it has arrived, as the deck gave them.
    whole: (bool, bool),
}

impl Held {
    fn goal(&self) -> Span {
        self.moving.as_ref().map_or(self.now, Tween::destination)
    }
}

/// The views a session is holding, by plot.
#[derive(Clone, Default, Debug)]
pub struct Views {
    held: HashMap<String, Held>,
    /// Which plots a *hand* put where they are, as against a step.
    ///
    /// The two draw the same and differ in where they come back from: a view a
    /// step set comes back because entering the state sets it again, and one a
    /// hand found has nowhere to come back from but a `resume:` line. So the
    /// line carries these and only these — see [`crate::panes::Views`], which
    /// drew this line first and learned why the hard way.
    by_hand: HashSet<String>,
}

impl Views {
    /// No views held: every plot as the deck gave it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Where a plot is heading, and which of its axes will be the deck's own
    /// when it gets there.
    ///
    /// What a wheel notch compounds from.
    pub fn goal(&self, plot: &Window) -> (Span, (bool, bool)) {
        match self.held.get(&plot.key) {
            Some(held) => (held.goal(), held.whole),
            None => (plot.home(), (true, true)),
        }
    }

    /// The view to draw a plot with *now*, or `None` if it is as the deck gave
    /// it.
    ///
    /// What puts a view back after something else has drawn the plot afresh: a
    /// live update lowers it from the deck's own model, and without this a
    /// plot a presenter had zoomed into would snap back on every value.
    pub fn view(&self, plot: &Window) -> Option<View> {
        let held = self.held.get(&plot.key)?;
        // While it is easing, every axis is somewhere in between.
        let whole = if held.moving.is_some() { (false, false) } else { held.whole };
        Some(plot.view_of(held.now, whole))
    }

    /// Sends a plot to a view, at once or over time.
    ///
    /// Returns the view to draw it with immediately, when there is one: a move
    /// made at once has to be drawn now, and one that eases is drawn by
    /// [`Views::advance`] as it goes.
    pub fn put(&mut self, plot: &Window, to: Span, whole: (bool, bool), how: Move) -> Option<View> {
        let from = self.held.get(&plot.key).map_or_else(|| plot.showing(), |held| held.now);
        match how {
            Move::Now => {
                if whole == (true, true) {
                    self.held.remove(&plot.key);
                } else {
                    self.held.insert(plot.key.clone(), Held { now: to, moving: None, whole });
                }
                Some(plot.view_of(to, whole))
            }
            Move::Over(duration, easing) => {
                // Redirects a move already in flight rather than restarting
                // it, so a run of notches reads as one movement (§51).
                let tween = match self.held.get(&plot.key).and_then(|held| held.moving.as_ref()) {
                    Some(active) => active.redirect(to, duration, easing),
                    None => Tween::new(from, to, duration, easing),
                };
                self.held.insert(plot.key.clone(), Held { now: from, moving: Some(tween), whole });
                None
            }
        }
    }

    /// Advances every plot easing towards a view, and says what to draw.
    ///
    /// Each entry is a plot's key and the view to draw it with on this tick.
    /// Empty when nothing is moving, which is nearly always. A plot that has
    /// just arrived is in the list one last time — the arriving frame has to be
    /// drawn — and one that has arrived back where the deck put it is let go
    /// of.
    pub fn advance(&mut self, plots: &[Window], delta: Duration) -> Vec<(String, View)> {
        let mut drawn = Vec::new();
        let mut home = Vec::new();
        for (key, held) in &mut self.held {
            let Some(tween) = &mut held.moving else { continue };
            let running = tween.advance(delta);
            held.now = tween.value();
            if !running {
                held.moving = None;
            }
            // A plot that is not on the slide any more -- a live region set
            // again without it -- has nothing to draw, and its view is kept
            // for when it is.
            let Some(plot) = plots.iter().find(|plot| &plot.key == key) else { continue };
            let whole = if running { (false, false) } else { held.whole };
            drawn.push((key.clone(), plot.view_of(held.now, whole)));
            if !running && held.whole == (true, true) {
                home.push(key.clone());
            }
        }
        for key in home {
            self.held.remove(&key);
        }
        drawn.sort_by(|a, b| a.0.cmp(&b.0));
        drawn
    }

    /// Says that a plot is where it is because a hand put it there.
    pub fn moved_by_hand(&mut self, plot: &Window) {
        self.by_hand.insert(plot.key.clone());
    }

    /// Says that a plot is where it is because a step put it there, or because
    /// it was put back: either way, entering the state brings it back.
    pub fn moved_by_a_step(&mut self, plot: &Window) {
        self.by_hand.remove(&plot.key);
    }

    /// Whether a hand, rather than a step, put this plot where it is.
    pub fn is_by_hand(&self, plot: &Window) -> bool {
        self.by_hand.contains(&plot.key)
    }

    /// Every plot a hand has moved, as the views that would put it back (§58).
    ///
    /// The hand's and not a step's, the *destination* rather than wherever an
    /// easing has reached, and sorted, each for the reason a pane's are.
    #[must_use]
    pub fn looks(&self, plots: &[Window]) -> Vec<PlotLook> {
        let mut out: Vec<PlotLook> = plots
            .iter()
            .filter(|plot| self.is_by_hand(plot))
            .filter_map(|plot| {
                let held = self.held.get(&plot.key)?;
                let view = plot.view_of(held.goal(), (false, false));
                Some(PlotLook { plot: plot.key.clone(), x: view.x?, y: view.y? })
            })
            .collect();
        out.sort_by(|a, b| a.plot.cmp(&b.plot));
        out
    }

    /// Forgets everything, for a move to another slide.
    pub fn clear(&mut self) {
        self.held.clear();
        self.by_hand.clear();
    }

    /// Whether no plot is easing anywhere.
    pub fn is_still(&self) -> bool {
        self.held.values().all(|held| held.moving.is_none())
    }

    /// Whether every plot is as the deck gave it.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The keys of every plot being held away from where the deck put it.
    pub fn held(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.held.keys().cloned().collect();
        keys.sort();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Rect;

    fn at(x: f64, y: f64) -> Point {
        Point::new(Abs::pt(x), Abs::pt(y))
    }

    /// A plot a hundred points square with its data in the upper right eighty,
    /// showing nought to ten both ways.
    fn a_plot() -> Window {
        Window {
            node: Scene::new().add_group(None),
            key: "decay".to_string(),
            drawn: Plotted {
                frame: Rect::from_corners(at(0.0, 0.0), at(100.0, 100.0)),
                area: Rect::from_corners(at(20.0, 0.0), at(100.0, 80.0)),
                x: (0.0, 10.0),
                y: (0.0, 10.0),
                log: (false, false),
                home: ((0.0, 10.0), (0.0, 10.0)),
                fixed: false,
            },
            link: None,
            pointer_drawn: false,
            keep_aspect: false,
            locates: None,
            locate_map: None,
        }
    }

    const LINEAR: (bool, bool) = (false, false);

    /// A survey 0-100 across and up over an area 80 points square, boxing a
    /// close-up drawn in its own frame: the close-up's x and y turned by -39.3
    /// degrees and moved to (50, 50).
    fn turned_pair() -> (Window, Window, stage_doc::LocateMap) {
        let (s, c) = (-39.3f64).to_radians().sin_cos();
        let carry = stage_doc::LocateMap { matrix: [[c, -s], [s, c]], offset: [50.0, 50.0] };
        let mut survey = a_plot();
        survey.key = "survey".to_string();
        survey.drawn.x = (0.0, 100.0);
        survey.drawn.y = (0.0, 100.0);
        survey.drawn.home = ((0.0, 100.0), (0.0, 100.0));
        survey.locates = Some("closeup".to_string());
        survey.locate_map = Some(carry);
        let mut close = a_plot();
        close.node = Scene::new().add_group(None);
        close.key = "closeup".to_string();
        close.drawn.x = (-4.0, 4.0);
        close.drawn.y = (-2.0, 2.0);
        close.drawn.home = ((-4.0, 4.0), (-2.0, 2.0));
        (survey, close, carry)
    }

    #[test]
    fn a_drag_on_a_turned_box_moves_the_close_up_by_the_drag_carried_back() {
        let (survey, close, carry) = turned_pair();
        let goal = close.showing();
        // The hand moves a fiftieth across and a hundredth up: 2 and 1 in the
        // survey's units, which the close-up sees turned back.
        let to = survey.steer(&close, goal, None, (0.02, 0.01));
        let (dx, dy) = carry.undo_delta((2.0, 1.0)).expect("a turn can be undone");
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(to.x.0, goal.x.0 + dx) && near(to.x.1, goal.x.1 + dx), "{to:?} against {dx}");
        assert!(near(to.y.0, goal.y.0 + dy) && near(to.y.1, goal.y.1 + dy), "{to:?} against {dy}");
        // Not the survey's own movement: the turn is what makes it differ.
        assert!((dx - 2.0).abs() > 0.1 && (dy - 1.0).abs() > 0.1);
    }

    #[test]
    fn a_hand_outside_a_turned_box_but_inside_its_bounds_brings_the_box_to_it() {
        let (survey, close, carry) = turned_pair();
        let goal = close.showing();
        let corners = [(-4.0, -2.0), (4.0, -2.0), (4.0, 2.0), (-4.0, 2.0)].map(|c| carry.apply(c));
        let (lo_x, hi_x) =
            corners.iter().fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.0), h.max(c.0)));
        let (lo_y, hi_y) =
            corners.iter().fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.1), h.max(c.1)));
        // Just inside the corner of the bounds the turn leaves empty.
        let at = (hi_x - 0.2, hi_y - 0.2);
        let back = carry.undo(at).expect("a turn can be undone");
        assert!(
            !(back.0.abs() <= 4.0 && back.1.abs() <= 2.0),
            "the test's point must be outside the turned box: {back:?}"
        );
        assert!(at.0 > lo_x && at.0 < hi_x && at.1 > lo_y && at.1 < hi_y, "and inside its bounds");
        let fractions = survey.fractions_of(at);
        let to = survey.steer(&close, goal, Some(fractions), (0.0, 0.0));
        // Not held where it was: brought to the hand, centred there.
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            near((to.x.0 + to.x.1) / 2.0, back.0) && near((to.y.0 + to.y.1) / 2.0, back.1),
            "{to:?}"
        );
        assert!(near(to.x.1 - to.x.0, 8.0) && near(to.y.1 - to.y.0, 4.0), "the same size: {to:?}");
        // A hand inside the turned box takes hold of it where it is.
        let inside = survey.fractions_of(carry.apply((1.0, 0.5)));
        assert_eq!(survey.steer(&close, goal, Some(inside), (0.0, 0.0)), goal);
    }

    #[test]
    fn a_cross_is_carried_through_the_map_both_ways() {
        let (survey, close, carry) = turned_pair();
        let on_close = (1.5, -0.75);
        let on_survey = carry.apply(on_close);
        let there = close.carried_to(&survey, on_close).expect("carried");
        let back = survey.carried_to(&close, on_survey).expect("carried back");
        let near =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        assert!(near(there, on_survey) && near(back, on_close));
        // Two plots that share their units carry nothing.
        assert_eq!(a_plot().carried_to(&a_plot(), on_close), Some(on_close));
    }

    #[test]
    fn a_plot_that_keeps_its_aspect_zooms_both_axes_over_its_numbers() {
        // A map stacked tight against another: a quick wheel drifts onto the
        // numbers, and a map must not be stretched by it.
        let mut plot = a_plot();
        plot.keep_aspect = true;
        let home = plot.home();
        let closer = plot.zoom(home, 2.0, (0.5, -0.1), Part::Across);
        assert!((closer.x.1 - closer.x.0 - 5.0).abs() < 1e-12);
        assert!((closer.y.1 - closer.y.0 - 5.0).abs() < 1e-12);
        // Without it, the axis under the hand alone, as before.
        plot.keep_aspect = false;
        assert_eq!(plot.zoom(home, 2.0, (0.5, -0.1), Part::Across).y, home.y);
    }

    #[test]
    fn a_plot_that_keeps_its_aspect_refuses_a_zoom_one_axis_cannot_take() {
        // The vertical range is already as narrow as can be drawn: the
        // horizontal one must not go on alone, or the map is stretched after all.
        let mut plot = a_plot();
        plot.keep_aspect = true;
        let home = plot.home();
        let narrow = Span { x: home.x, y: (5.0, 5.0 + 5.0e-12) };
        assert_eq!(plot.zoom(narrow, 2.0, (0.5, 0.5), Part::Data), narrow);
    }

    #[test]
    fn zooming_keeps_what_was_under_the_pointer_under_it() {
        // The whole of what makes a zoom feel attached to the hand. A quarter
        // of the way across is 2.5, and it must still be a quarter of the way
        // across afterwards.
        let home = a_plot().home();
        let closer = home.zoomed(2.0, (0.25, 0.5), (true, true), home, LINEAR);
        assert_eq!(closer.x, (1.25, 6.25));
        assert_eq!(closer.x.0 + (closer.x.1 - closer.x.0) * 0.25, 2.5);
        assert_eq!(closer.y, (2.5, 7.5));
    }

    #[test]
    fn zooming_in_and_out_again_comes_back() {
        let home = a_plot().home();
        let there = home.zoomed(1.1, (0.3, 0.7), (true, true), home, LINEAR);
        let back = there.zoomed(1.0 / 1.1, (0.3, 0.7), (true, true), home, LINEAR);
        assert!(back.close_to(&home, 1e-12), "{back:?}");
    }

    #[test]
    fn over_an_axis_only_that_axis_moves() {
        // Stretching a curve along time without losing its height, with no
        // modifier.
        let home = a_plot().home();
        let wider = home.zoomed(2.0, (0.5, 0.5), Part::Across.axes(), home, LINEAR);
        assert_eq!(wider.x, (2.5, 7.5));
        assert_eq!(wider.y, home.y, "y was not asked about");
        let taller = home.zoomed(2.0, (0.5, 0.5), Part::Up.axes(), home, LINEAR);
        assert_eq!(taller.x, home.x);
        assert_eq!(taller.y, (2.5, 7.5));
    }

    #[test]
    fn a_reversed_axis_zooms_about_the_same_place() {
        // A depth axis runs from ten at the bottom of the *range* to nought;
        // drawn, that is nought at the top. A zoom about the middle must keep
        // five in the middle and keep the axis the way up it was.
        let home = Span { x: (0.0, 10.0), y: (10.0, 0.0) };
        let closer = home.zoomed(2.0, (0.5, 0.5), (true, true), home, LINEAR);
        assert_eq!(closer.y, (7.5, 2.5));
    }

    #[test]
    fn a_logarithmic_axis_zooms_by_ratio() {
        // From one to ten thousand is four decades; half as much about the
        // middle is two, from ten to a thousand. In values, not in logarithms,
        // that is nothing like "half way between one and ten thousand".
        let mut plot = a_plot();
        plot.drawn.log = (true, false);
        plot.drawn.x = (1.0, 10_000.0);
        plot.drawn.home.0 = (1.0, 10_000.0);
        let home = plot.home();
        let closer = home.zoomed(2.0, (0.5, 0.5), (true, false), home, plot.drawn.log);
        let view = plot.view_of(closer, (false, true));
        let (lo, hi) = view.x.expect("a range");
        assert!((lo - 10.0).abs() < 1e-9 && (hi - 1000.0).abs() < 1e-6, "{lo} to {hi}");
        assert!(view.y.is_none(), "an axis left alone is left for the plot to fit");
    }

    #[test]
    fn sliding_follows_the_hand_whichever_way_an_axis_runs() {
        let home = a_plot().home();
        let moved = home.slid(0.1, -0.2, (true, true), home, LINEAR);
        assert_eq!(moved.x, (1.0, 11.0));
        assert_eq!(moved.y, (-2.0, 8.0));
    }

    #[test]
    fn a_zoom_past_what_can_be_drawn_is_refused_whole() {
        // Not clamped part of the way: a notch that half worked would move the
        // value out from under the pointer.
        let home = a_plot().home();
        let narrow = Span { x: (5.0, 5.0 + 5.0 * NARROWEST * 1.5), y: home.y };
        assert_eq!(narrow.zoomed(2.0, (0.5, 0.5), (true, false), home, LINEAR).x, narrow.x);
        let wide = Span { x: (0.0, 10.0 * WIDEST * 0.9), y: home.y };
        assert_eq!(wide.zoomed(0.5, (0.5, 0.5), (true, false), home, LINEAR).x, wide.x);
        // And a factor that is not one does nothing at all.
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            assert_eq!(home.zoomed(bad, (0.5, 0.5), (true, true), home, LINEAR), home, "{bad}");
        }
    }

    #[test]
    fn a_hand_over_the_numbers_is_about_that_axis() {
        let plot = a_plot();
        assert_eq!(plot.part(at(60.0, 40.0)), Some(Part::Data));
        assert_eq!(plot.part(at(60.0, 90.0)), Some(Part::Across), "under the area");
        assert_eq!(plot.part(at(10.0, 40.0)), Some(Part::Up), "left of it");
        assert_eq!(plot.part(at(10.0, 90.0)), Some(Part::Data), "the corner is nobody's axis");
        assert_eq!(plot.part(at(150.0, 40.0)), None, "and off the plot is not the plot");
    }

    #[test]
    fn a_point_is_found_as_fractions_of_the_plotting_area() {
        let plot = a_plot();
        // The area runs from 20 to 100 across and from 80 up to 0.
        assert_eq!(plot.fractions(at(60.0, 40.0)), (0.5, 0.5));
        assert_eq!(plot.fractions(at(20.0, 80.0)), (0.0, 0.0));
        assert_eq!(plot.fractions(at(100.0, 0.0)), (1.0, 1.0));
    }

    #[test]
    fn a_view_back_where_it_started_asks_for_nothing() {
        // So the plot drawn is the one the deck drew, and not one a rounding
        // away from it.
        let plot = a_plot();
        assert!(plot.view_of(plot.home(), (true, true)).is_whole());
        assert_eq!(plot.span_of(&View::WHOLE), plot.home());
    }

    #[test]
    fn a_view_the_axis_cannot_show_is_read_as_the_decks_own() {
        // The lowering ignores it too, and the two have to agree about where
        // the plot is.
        let plot = a_plot();
        let bad = View { x: Some((f64::NAN, 3.0)), y: Some((4.0, 4.0)) };
        assert_eq!(plot.span_of(&bad), plot.home());
    }

    #[test]
    fn a_notch_eases_and_a_second_one_compounds_from_where_the_first_was_going() {
        let plot = a_plot();
        let home = plot.home();
        let mut views = Views::new();
        let over = Move::Over(Duration::from_millis(100), crate::Easing::Linear);

        let first = home.zoomed(2.0, (0.5, 0.5), (true, true), home, LINEAR);
        assert!(views.put(&plot, first, (false, false), over).is_none(), "eased, so drawn later");
        // Before any time has passed the plot has not moved, and the goal is
        // already where the notch was going.
        assert_eq!(views.goal(&plot).0, first);

        let second = views.goal(&plot).0.zoomed(2.0, (0.5, 0.5), (true, true), home, LINEAR);
        views.put(&plot, second, (false, false), over);
        assert_eq!(views.goal(&plot).0.x, (3.75, 6.25));

        // Half way there it is somewhere in between, with both axes stated.
        let drawn = views.advance(std::slice::from_ref(&plot), Duration::from_millis(50));
        assert_eq!(drawn.len(), 1);
        let (lo, hi) = drawn[0].1.x.expect("a range while it moves");
        assert!(lo > 0.0 && lo < 3.75 && hi < 10.0 && hi > 6.25, "{lo} to {hi}");
        assert!(!views.is_still());

        // And it arrives, once, and then has nothing more to draw.
        let drawn = views.advance(std::slice::from_ref(&plot), Duration::from_millis(500));
        assert_eq!(drawn[0].1.x, Some((3.75, 6.25)));
        assert!(views.is_still());
        assert!(views.advance(std::slice::from_ref(&plot), Duration::from_millis(16)).is_empty());
    }

    #[test]
    fn a_plot_eased_back_home_is_let_go_of_and_drawn_as_the_deck_drew_it() {
        let plot = a_plot();
        let home = plot.home();
        let mut views = Views::new();
        let somewhere = home.zoomed(4.0, (0.5, 0.5), (true, true), home, LINEAR);
        assert!(views.put(&plot, somewhere, (false, false), Move::Now).is_some());
        assert!(!views.is_empty());

        let over = Move::Over(Duration::from_millis(100), crate::Easing::Linear);
        views.put(&plot, home, (true, true), over);
        let drawn = views.advance(std::slice::from_ref(&plot), Duration::from_millis(200));
        assert!(drawn[0].1.is_whole(), "the arriving frame is the deck's own plot");
        assert!(views.is_empty(), "and nothing is held any more");
    }

    #[test]
    fn only_what_a_hand_found_travels() {
        let plot = a_plot();
        let home = plot.home();
        let mut views = Views::new();
        let somewhere = home.zoomed(2.0, (0.5, 0.5), (true, true), home, LINEAR);
        views.put(&plot, somewhere, (false, false), Move::Now);
        assert!(
            views.looks(std::slice::from_ref(&plot)).is_empty(),
            "a step's comes back by itself"
        );

        views.moved_by_hand(&plot);
        let looks = views.looks(std::slice::from_ref(&plot));
        assert_eq!(looks.len(), 1);
        assert_eq!((looks[0].x, looks[0].y), ((2.5, 7.5), (2.5, 7.5)));
        assert_eq!(looks[0].view(), Some(View { x: Some((2.5, 7.5)), y: Some((2.5, 7.5)) }));
    }

    #[test]
    fn a_look_that_is_not_a_view_is_refused() {
        let look = |x, y| PlotLook { plot: "decay".into(), x, y };
        assert!(look((0.0, f64::NAN), (0.0, 1.0)).view().is_none());
        assert!(look((0.0, f64::INFINITY), (0.0, 1.0)).view().is_none());
        assert!(look((2.0, 2.0), (0.0, 1.0)).view().is_none(), "a range of no width");
        assert!(look((3.0, 2.0), (1.0, 0.0)).view().is_some(), "reversed is a range");

        let keyed = |key: &str| PlotLook { plot: key.into(), x: (0.0, 1.0), y: (0.0, 1.0) };
        assert!(keyed("decay").is_addressable());
        assert!(keyed("2").is_addressable(), "the second plot on the slide");
        assert!(!keyed("0").is_addressable(), "plots are counted from one");
        assert!(!keyed("9lives").is_addressable(), "no deck could name that plot");
    }
}
