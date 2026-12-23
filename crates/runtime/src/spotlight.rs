//! The spotlight: the screen in shadow, and a circle of it left lit around the
//! pointer (§18b).
//!
//! The camera answers *where are we looking*. This answers the question a
//! presenter asks next, standing in front of the figure they have just zoomed
//! into: *which part of it do I mean?* A hand waved at a projection screen does
//! not answer that for the back of the room, and the pointer is twelve pixels.
//!
//! # A layer over the view, and nothing more
//!
//! The light is **screen space**. It is drawn after the slide, through the
//! device transform and not through the camera, so it is the same size on
//! screen however far in the camera has gone and it does not move when the
//! camera does: it is where the hand is. Nothing in the scene, the layout or
//! either renderer learns that it exists -- it is a black path with a hole in
//! it, which is what a glyph with a counter is, and both backends have been
//! drawing those since the first word.
//!
//! That is also why it is not in a picture `render`, `record` or `pdf` writes:
//! those have no hand. A spotlight a *step* could put on a named object is a
//! different thing with the same look, and is left open (ADR-0022).
//!
//! # One hole, wound the other way
//!
//! The shadow is a single path: the window, and a circle inside it going round
//! the opposite way. Under the non-zero rule the two cancel inside the circle
//! and under the even-odd rule they would too, so the hole does not depend on
//! which rule a backend was handed. One path rather than four rectangles and a
//! corner piece, because abutting anti-aliased edges each cover half a pixel
//! and composite to less than a whole one: a seam, exactly where the eye is.
//!
//! # A rim, because most of these slides are black
//!
//! On a white page the edge of the light is the most visible thing on the
//! screen. On a black one it is nothing at all: shadow over black is black, so
//! a light held over an empty part of the slide could not be seen, and nor
//! could the wheel making it bigger -- which is the first thing anybody does
//! with it. That was found by opening a real deck, which like the decks this
//! was built for is white on black. So the circle has a thin pale rim. It is
//! faint enough to read as the edge of the light and not as a ring drawn on the
//! slide, and it is the same on any page, where the alternative -- choosing a
//! shadow colour from the page's -- would make the light look different on
//! every deck.
//!
//! # The edge is hard
//!
//! A soft edge is a radial gradient, and there is no gradient paint (§10 has
//! solid fills only). Faking one with rings costs either a full-screen fill per
//! ring, which the software renderer cannot afford on every movement of the
//! mouse, or rings that meet at a seam. A hard, anti-aliased edge is what the
//! tool this was asked to resemble draws, and it says exactly what is being
//! pointed at.

use std::time::Duration;

use stage_core::paint::Paint;
use stage_core::stroke::Stroke;
use stage_core::{Abs, Color, Path, Point, Rect, Size};
use stage_scene::{Scene, Shape};

use crate::anim::{Easing, Tween};

/// How much of what is behind the shadow it takes away.
///
/// Three quarters. Enough that the lit part is unmistakably the subject from
/// the back of a room, on a white page and on a black one; little enough that
/// what is in shadow can still be made out, because a presenter moves the light
/// *towards* something and has to be able to see it to aim.
pub const SHADE: f32 = 0.75;

/// How long the light takes to come on, and to go.
///
/// A quarter of a second: long enough to watch the shadow close on the pointer,
/// which is what tells a room where the light *is* before the presenter has
/// moved it, and short enough not to be waited for.
pub const ARRIVES_IN: Duration = Duration::from_millis(260);

/// How long the light takes to reach the size a wheel notch asked for.
///
/// What a notch of zoom takes ([`crate::Session::zoom_duration`]), because it
/// is the same hand on the same wheel.
pub const SIZES_IN: Duration = Duration::from_millis(110);

/// The smallest radius the light can be turned down to.
///
/// A quarter of an inch on the page: about the size of a word in a caption.
/// Smaller than that is a dot, and the pointer is already one.
pub const SMALLEST: Abs = Abs::pt(18.0);

/// The radius the light opens at, as a fraction of the page's shorter side.
///
/// A sixth: an inch and a half on a sixteen-by-nine page, which is a fifth of
/// a screen's height across the whole circle -- one panel of a figure, or a
/// term of an equation with its neighbours.
const OPENS_AT: f64 = 1.0 / 6.0;

/// The largest radius, as a fraction of the page's shorter side.
///
/// A half, so the widest light is a circle exactly as tall as the page. Any
/// larger and there are places to hold the pointer from which nothing is in
/// shadow at all -- a mode that is on, has taken the wheel, and cannot be seen.
const LARGEST: f64 = 0.5;

/// How wide the rim round the light is, in viewport units.
///
/// A point and a half: two pixels on a projector, which is the least that
/// survives one.
const RIM: Abs = Abs::pt(1.5);

/// How much of the rim there is.
///
/// A third of white. Over the shadow on a white page it is a slightly paler
/// line; over black it is the only thing saying where the light ends.
const RIM_SHOWS: f32 = 0.34;

/// How far past the window the shadow is drawn, in viewport units.
///
/// So that its own outer edge is never on screen: an anti-aliased edge that
/// landed part way across the last row of pixels would be a lighter line along
/// the bottom of the window.
const BEYOND: Abs = Abs::pt(8.0);

/// The light, as a presenter left it.
///
/// Session state for the reason the panes' views are (§19b): the deck says what
/// is on the slide, and where a presenter is pointing is theirs. It outlives a
/// slide, though, which a pane's view does not -- it is not about any one
/// slide. It is a way of presenting, like how the slide is fitted to the
/// window.
#[derive(Clone, PartialEq, Debug)]
pub struct Spotlight {
    /// Whether it has been asked for.
    on: bool,
    /// How much of it has arrived: none of it at 0, all of it at 1.
    ///
    /// Kept as plain progress rather than as a [`Tween`], so that turning it
    /// off half way through coming on goes back from *there* and takes half as
    /// long, with nothing to redirect.
    arrived: f64,
    /// The radius a hand asked for: where a run of notches is heading.
    ///
    /// Successive notches compound from this rather than from wherever the
    /// easing has got to, so spinning the wheel quickly arrives where spinning
    /// it slowly would -- the rule the camera's own wheel follows.
    asked: Abs,
    /// The radius on its way there.
    sizing: Option<Tween<Abs>>,
    /// The widest it may be asked to be.
    largest: Abs,
}

impl Spotlight {
    /// A light for a page of this size, not yet on.
    #[must_use]
    pub fn new(page: Size) -> Self {
        let side = page.width.min(page.height);
        let largest = (side * LARGEST).max(SMALLEST);
        Self {
            on: false,
            arrived: 0.0,
            asked: (side * OPENS_AT).clamp(SMALLEST, largest),
            sizing: None,
            largest,
        }
    }

    /// Takes its limits from a page of a different size, keeping the light the
    /// same fraction of it.
    pub fn fit_page(&mut self, page: Size) {
        let fresh = Self::new(page);
        let scale = fresh.largest.to_pt() / self.largest.to_pt();
        self.largest = fresh.largest;
        self.sizing = None;
        self.asked = if scale.is_finite() && scale > 0.0 {
            (self.asked * scale).clamp(SMALLEST, self.largest)
        } else {
            fresh.asked
        };
    }

    /// Whether the light has been asked for.
    ///
    /// What decides whose the wheel is. Not [`Spotlight::is_lit`]: a light on
    /// its way out has been dismissed, and the wheel is the view's again from
    /// the moment it was.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether any of it is on screen, coming or going.
    ///
    /// What decides whether a movement of the pointer changes the picture.
    #[must_use]
    pub fn is_lit(&self) -> bool {
        self.arrived > 0.0 || self.on
    }

    /// Turns it on if it is off and off if it is on.
    pub fn toggle(&mut self) {
        self.on = !self.on;
    }

    /// Turns it off, saying whether it had been on.
    pub fn put_out(&mut self) -> bool {
        std::mem::take(&mut self.on)
    }

    /// The radius a hand has asked for.
    ///
    /// Kept while the light is off, so that turning it on again gives back the
    /// size it was found at rather than the size it opens at.
    #[must_use]
    pub fn radius(&self) -> Abs {
        self.asked
    }

    /// Makes the light bigger or smaller by a factor, easing there.
    ///
    /// A factor rather than a radius, for the reason a wheel notch is a factor
    /// of zoom: the gesture says *how much more*, and a tenth more of a small
    /// light and of a large one are both one notch's worth to the eye.
    ///
    /// Returns whether that asked for anything, which it does not at either
    /// limit or for a factor that is not one.
    pub fn size_by(&mut self, factor: f64) -> bool {
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        let to = (self.asked * factor).clamp(SMALLEST, self.largest);
        if to == self.asked {
            return false;
        }
        self.sizing = Some(Tween::new(self.shown(), to, SIZES_IN, Easing::EaseOut));
        self.asked = to;
        true
    }

    /// Puts the light on at a given radius, at once: for opening where a
    /// previous run was left (§58).
    ///
    /// Arrived rather than arriving, because a rebuilt deck taking over from
    /// one whose light was on should be the same picture, and an iris closing
    /// on every save is a thing happening that nobody asked for.
    pub fn open_at(&mut self, radius: Abs) {
        self.on = true;
        self.arrived = 1.0;
        self.sizing = None;
        if radius.to_pt().is_finite() {
            self.asked = radius.clamp(SMALLEST, self.largest);
        }
    }

    /// The radius as it is drawn now, part way to what was asked.
    fn shown(&self) -> Abs {
        self.sizing.as_ref().map_or(self.asked, Tween::value)
    }

    /// Advances the light by a time step, saying whether the picture changed.
    ///
    /// Time arrives as an argument, as it does everywhere in this runtime
    /// (§59).
    pub fn advance(&mut self, delta: Duration) -> bool {
        let mut changed = false;
        let towards = if self.on { 1.0 } else { 0.0 };
        if self.arrived != towards {
            let step = delta.as_secs_f64() / ARRIVES_IN.as_secs_f64();
            self.arrived = if self.on {
                (self.arrived + step).min(1.0)
            } else {
                (self.arrived - step).max(0.0)
            };
            changed = true;
        }
        if let Some(tween) = &mut self.sizing {
            if !tween.advance(delta) {
                self.sizing = None;
            }
            changed = true;
        }
        changed
    }

    /// What to draw: the light on a point, over a window.
    ///
    /// `over` is the window in viewport units, which is the page only while the
    /// window is the page's shape (`crate::fit`). The bars beside a fitted
    /// slide are part of the screen and go dark with the rest of it.
    ///
    /// `None` while there is no light at all, which is nearly always.
    ///
    /// # Coming on
    ///
    /// The shadow deepens while the circle closes from past the window's
    /// farthest corner down to its size. Both at once, because either alone is
    /// worse: a shadow that only faded up would say *something changed* and
    /// leave the room to find the bright part, and a circle that only closed
    /// would be a hard black iris sweeping across a slide.
    #[must_use]
    pub fn light(&self, at: Point, over: Rect) -> Option<Light> {
        if self.arrived <= 0.0 {
            return None;
        }
        let eased = Easing::EaseInOut.apply(self.arrived);
        // Far enough that nothing in the window is outside the circle.
        let reach = |a: Abs, b: Abs| (a - b).abs();
        let across = reach(at.x, over.min.x).max(reach(at.x, over.max.x));
        let down = reach(at.y, over.min.y).max(reach(at.y, over.max.y));
        let far = Abs::pt(across.to_pt().hypot(down.to_pt())) + BEYOND * 2.0;
        let radius = self.shown();
        Some(Light {
            at,
            // From the far corner in, never out: a pointer held well outside
            // the window can be farther from it than the light is wide.
            radius: far.max(radius).lerp(radius, eased),
            shade: SHADE * eased as f32,
            over,
        })
    }
}

/// The light as it is drawn on one frame.
///
/// Plain numbers, so the frame loop can keep the last one and build a scene
/// only when it differs -- its rule for every overlay (§68).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Light {
    /// The middle of the circle, in viewport units.
    pub at: Point,
    /// How wide the circle is, from its middle.
    pub radius: Abs,
    /// How much of what is behind the shadow it takes away.
    pub shade: f32,
    /// The window it darkens, in viewport units.
    pub over: Rect,
}

impl Light {
    /// The shadow, as a scene in viewport units.
    ///
    /// Two shapes: the shadow, and the rim of the light. See the module's
    /// notes on why the shadow is one path, why the circle in it goes round
    /// the other way, and what the rim is for.
    #[must_use]
    pub fn scene(&self) -> Scene {
        let mut scene = Scene::new();
        let mut path = Path::builder();

        // The window and a little more, clockwise as `Path::rect` goes.
        let (x0, y0) = (self.over.min.x - BEYOND, self.over.min.y - BEYOND);
        let (x1, y1) = (self.over.max.x + BEYOND, self.over.max.y + BEYOND);
        path.move_to(Point::new(x0, y0));
        path.line_to(Point::new(x1, y0));
        path.line_to(Point::new(x1, y1));
        path.line_to(Point::new(x0, y1));
        path.close();

        // And the circle, going round the other way.
        let circle = self.circle();
        path.extend(&circle);

        scene.add_shape(
            None,
            Shape::filled(path.finish(), Paint::solid(Color::BLACK.fade(self.shade))),
        );
        // The rim, arriving with the shadow it edges. See the module's note.
        scene.add_shape(
            None,
            Shape::stroked(
                circle,
                Stroke::new(RIM),
                Paint::solid(Color::WHITE.fade(RIM_SHOWS * self.shade / SHADE)),
            ),
        );
        scene
    }

    /// The edge of the light, anticlockwise: east, north, west, south.
    ///
    /// Four cubics, which is a circle to within three parts in ten thousand of
    /// its radius -- a twelfth of a point on the widest light there is.
    fn circle(&self) -> Path {
        const KAPPA: f64 = 0.552_284_749_830_793_4;
        let (cx, cy) = (self.at.x, self.at.y);
        let r = self.radius;
        let k = r * KAPPA;
        let mut path = Path::builder();
        path.move_to(Point::new(cx + r, cy));
        path.cubic_to(
            Point::new(cx + r, cy - k),
            Point::new(cx + k, cy - r),
            Point::new(cx, cy - r),
        );
        path.cubic_to(
            Point::new(cx - k, cy - r),
            Point::new(cx - r, cy - k),
            Point::new(cx - r, cy),
        );
        path.cubic_to(
            Point::new(cx - r, cy + k),
            Point::new(cx - k, cy + r),
            Point::new(cx, cy + r),
        );
        path.cubic_to(
            Point::new(cx + k, cy + r),
            Point::new(cx + r, cy + k),
            Point::new(cx + r, cy),
        );
        path.close();
        path.finish()
    }
}

/// A light worth coming back to: how wide, and where it was pointing.
///
/// What travels on a `resume:` line as `--spotlight <radius>,<x>,<y>`, in
/// inches of viewport. Present only while the light is on, so the common line
/// stays short.
///
/// The place travels with the size because a deck rebuilt under `watch` opens
/// a window the mouse has not yet moved over, and a light that came back in
/// the middle of the slide would be a light that jumped.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SpotLook {
    /// The radius, in inches.
    pub radius: f64,
    /// Where it was pointing, in inches from the viewport's corner.
    pub at: (f64, f64),
}

impl SpotLook {
    /// Reads `<radius>,<x>,<y>`, or `None` if it is not one.
    ///
    /// Three fields exactly, each a number that is one: `inf` and `NaN` parse
    /// as `f64` and are neither a size nor a place.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(',').map(str::parse::<f64>);
        let (radius, x, y) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
        if parts.next().is_some() {
            return None;
        }
        (radius.is_finite() && radius > 0.0 && x.is_finite() && y.is_finite())
            .then_some(Self { radius, at: (x, y) })
    }

    /// The same, as it is written.
    #[must_use]
    pub fn argument(&self) -> String {
        format!("{:.3},{:.3},{:.3}", self.radius, self.at.0, self.at.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use stage_core::Transform;
    use stage_render::{Canvas, scene_render};

    fn page() -> Size {
        Size::new(Abs::inches(16.0), Abs::inches(9.0))
    }

    fn window() -> Rect {
        Rect::from_corners(Point::ZERO, Point::new(Abs::inches(16.0), Abs::inches(9.0)))
    }

    fn at(x: f64, y: f64) -> Point {
        Point::new(Abs::inches(x), Abs::inches(y))
    }

    fn settle(light: &mut Spotlight) {
        for _ in 0..200 {
            if !light.advance(Duration::from_millis(16)) {
                return;
            }
        }
        panic!("the light never came to rest");
    }

    #[test]
    fn a_light_that_is_off_draws_nothing() {
        let light = Spotlight::new(page());
        assert!(!light.is_on() && !light.is_lit());
        assert_eq!(light.light(at(8.0, 4.5), window()), None);
    }

    #[test]
    fn it_opens_at_a_sixth_of_the_shorter_side() {
        let light = Spotlight::new(page());
        assert!((light.radius().to_inches() - 1.5).abs() < 1e-9, "{:?}", light.radius());
        // Whichever side is the shorter one.
        let tall = Spotlight::new(Size::new(Abs::inches(9.0), Abs::inches(16.0)));
        assert_eq!(tall.radius(), light.radius());
    }

    #[test]
    fn it_arrives_and_then_is_still() {
        let mut light = Spotlight::new(page());
        light.toggle();
        assert!(light.is_on() && light.is_lit());
        // Nothing of it yet: it comes on over time, and no time has passed.
        assert_eq!(light.light(at(8.0, 4.5), window()), None);

        assert!(light.advance(Duration::from_millis(130)), "half way is a change");
        let half = light.light(at(8.0, 4.5), window()).expect("some of it");
        assert!(half.shade > 0.0 && half.shade < SHADE, "{half:?}");
        assert!(half.radius > light.radius(), "the circle is still closing: {half:?}");

        settle(&mut light);
        let whole = light.light(at(8.0, 4.5), window()).expect("all of it");
        assert_eq!(whole.shade, SHADE);
        assert_eq!(whole.radius, light.radius());
        assert!(!light.advance(Duration::from_millis(16)), "at rest it asks for no frames");
    }

    #[test]
    fn it_starts_from_past_the_farthest_corner() {
        // The first of it must not be a shadow that appears somewhere: the
        // circle begins wider than the window and closes.
        let mut light = Spotlight::new(page());
        light.toggle();
        light.advance(Duration::from_millis(1));
        let first = light.light(at(2.0, 1.0), window()).expect("a little of it");
        let far = (14.0f64).hypot(8.0);
        assert!(first.radius.to_inches() > far - 0.5, "{first:?}");
        assert!(first.shade < 0.01, "{first:?}");
    }

    #[test]
    fn turned_off_part_way_it_goes_back_from_there() {
        let mut light = Spotlight::new(page());
        light.toggle();
        light.advance(Duration::from_millis(130));
        let before = light.light(at(8.0, 4.5), window()).expect("some of it").shade;
        light.toggle();
        assert!(!light.is_on() && light.is_lit(), "going, and not gone");
        light.advance(Duration::from_millis(16));
        let after = light.light(at(8.0, 4.5), window()).expect("still some").shade;
        assert!(after < before, "{after} should be less than {before}");
        settle(&mut light);
        assert!(!light.is_lit());
        assert_eq!(light.light(at(8.0, 4.5), window()), None);
    }

    #[test]
    fn notches_compound_from_where_they_are_heading() {
        // Two notches arriving in one frame land where two arriving a second
        // apart do.
        let mut fast = Spotlight::new(page());
        assert!(fast.size_by(1.1));
        assert!(fast.size_by(1.1));
        let mut slow = Spotlight::new(page());
        slow.size_by(1.1);
        settle(&mut slow);
        slow.size_by(1.1);
        assert!((fast.radius().to_pt() - slow.radius().to_pt()).abs() < 1e-9);
        assert!((fast.radius().to_inches() - 1.5 * 1.21).abs() < 1e-9);
    }

    #[test]
    fn a_notch_is_eased_rather_than_jumped() {
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(1.0));
        light.size_by(2.0);
        light.advance(Duration::from_millis(30));
        let part = light.light(at(8.0, 4.5), window()).expect("lit").radius.to_inches();
        assert!(part > 1.0 && part < 2.0, "{part}");
        settle(&mut light);
        let whole = light.light(at(8.0, 4.5), window()).expect("lit").radius.to_inches();
        assert!((whole - 2.0).abs() < 1e-9, "{whole}");
    }

    #[test]
    fn it_cannot_be_made_a_dot_or_the_whole_screen() {
        let mut light = Spotlight::new(page());
        for _ in 0..200 {
            light.size_by(0.5);
        }
        assert_eq!(light.radius(), SMALLEST);
        assert!(!light.size_by(0.5), "at the limit a notch asks for nothing");
        for _ in 0..200 {
            light.size_by(2.0);
        }
        // A circle as tall as the page, so there is always shadow to see.
        assert!((light.radius().to_inches() - 4.5).abs() < 1e-9, "{:?}", light.radius());
        assert!(!light.size_by(2.0));
    }

    #[test]
    fn a_factor_that_is_not_one_is_refused() {
        let mut light = Spotlight::new(page());
        let before = light.radius();
        for factor in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(!light.size_by(factor), "{factor}");
        }
        assert_eq!(light.radius(), before);
    }

    #[test]
    fn its_size_is_kept_while_it_is_off() {
        let mut light = Spotlight::new(page());
        light.toggle();
        light.size_by(1.5);
        let chosen = light.radius();
        light.toggle();
        settle(&mut light);
        light.toggle();
        assert_eq!(light.radius(), chosen);
    }

    #[test]
    fn opened_where_it_was_left_it_is_already_there() {
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(2.0));
        assert!(light.is_on());
        let lit = light.light(at(8.0, 4.5), window()).expect("lit at once");
        assert_eq!((lit.shade, lit.radius), (SHADE, Abs::inches(2.0)));
        assert!(!light.advance(Duration::from_millis(16)), "and nothing is in motion");
        // A size no light can be is brought inside the limits, not refused.
        light.open_at(Abs::inches(40.0));
        assert!((light.radius().to_inches() - 4.5).abs() < 1e-9);
    }

    /// The shadow drawn at a pixel a unit across, on white: 0 is black.
    fn drawn(light: &Light, over: Rect) -> impl Fn(f64, f64) -> f32 {
        let scale = 10.0 / 72.0;
        let (width, height) = (
            ((over.max.x - over.min.x).to_pt() * scale).round() as u32,
            ((over.max.y - over.min.y).to_pt() * scale).round() as u32,
        );
        let mut canvas = Canvas::filled(width, height, Color::WHITE);
        let onto = Transform::uniform_scale(scale)
            .pre_concat(Transform::translate(-over.min.x, -over.min.y));
        let textures = stage_render::TextureCache::new();
        scene_render::render(&light.scene(), &mut canvas, onto, None, &textures);
        let pixels: Vec<f32> = canvas.pixels().iter().map(|c| c.r).collect();
        move |x: f64, y: f64| {
            let (px, py) = (
                ((Abs::inches(x) - over.min.x).to_pt() * scale) as usize,
                ((Abs::inches(y) - over.min.y).to_pt() * scale) as usize,
            );
            pixels[py * width as usize + px]
        }
    }

    #[test]
    fn the_circle_is_lit_and_the_rest_is_in_shadow() {
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(1.5));
        let lit = light.light(at(5.0, 4.0), window()).expect("lit");
        let seen = drawn(&lit, window());

        // Inside the circle nothing was drawn at all.
        for (x, y) in [(5.0, 4.0), (6.3, 4.0), (5.0, 2.7), (4.0, 5.0)] {
            assert_eq!(seen(x, y), 1.0, "({x}, {y}) is inside the light");
        }
        // Outside it, a quarter of the page is left -- in every corner, and
        // just past the circle's edge on each side.
        for (x, y) in [
            (0.05, 0.05),
            (15.95, 0.05),
            (0.05, 8.95),
            (15.95, 8.95),
            (6.7, 4.0),
            (3.3, 4.0),
            (5.0, 5.7),
            (5.0, 2.3),
        ] {
            let left = seen(x, y);
            assert!((left - (1.0 - SHADE)).abs() < 0.01, "({x}, {y}) is in shadow: {left}");
        }
    }

    #[test]
    fn the_bars_beside_a_fitted_slide_go_dark_too() {
        // A window wider than the page, with the slide centred in it: the
        // viewport's plane runs two inches past the page on either side.
        let over = Rect::from_corners(at(-2.0, 0.0), at(18.0, 9.0));
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(1.5));
        let lit = light.light(at(8.0, 4.5), over).expect("lit");
        let seen = drawn(&lit, over);
        for (x, y) in [(-1.9, 0.1), (-1.9, 8.9), (17.9, 0.1), (17.9, 8.9)] {
            assert!((seen(x, y) - (1.0 - SHADE)).abs() < 0.01, "({x}, {y}) is a bar");
        }
        assert_eq!(seen(8.0, 4.5), 1.0);
    }

    #[test]
    fn a_pointer_outside_the_window_still_shades_all_of_it() {
        // The mouse has left the window. The light is where it was last seen,
        // which may be off the edge, and nothing on screen is lit.
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(1.0));
        let lit = light.light(at(-3.0, 4.5), window()).expect("lit");
        let seen = drawn(&lit, window());
        for (x, y) in [(0.05, 4.5), (8.0, 4.5), (15.95, 8.95)] {
            assert!((seen(x, y) - (1.0 - SHADE)).abs() < 0.01, "({x}, {y})");
        }
    }

    #[test]
    fn on_a_black_page_the_rim_is_what_shows_where_the_light_is() {
        // Shadow over black is black. Without a rim a light held over an
        // empty part of a dark slide cannot be seen at all, and nor can the
        // wheel sizing it.
        let mut light = Spotlight::new(page());
        light.open_at(Abs::inches(1.5));
        let lit = light.light(at(5.0, 4.0), window()).expect("lit");

        // Forty pixels to the inch, so the rim is most of a pixel wide.
        let scale = 40.0 / 72.0;
        let mut canvas = Canvas::filled(640, 360, Color::BLACK);
        let textures = stage_render::TextureCache::new();
        scene_render::render(
            &lit.scene(),
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &textures,
        );
        // The palest of the pixels at a place and its neighbours: the rim is
        // centred on a pixel boundary here and may be in either.
        let seen = |x: f64, y: f64| {
            let (px, py) = ((x * 40.0) as usize, (y * 40.0) as usize);
            let mut most = 0.0f32;
            for row in py - 1..=py + 1 {
                for column in px - 1..=px + 1 {
                    most = most.max(canvas.pixels()[row * 640 + column].r);
                }
            }
            most
        };
        // On the edge, east and south of the middle, something pale...
        assert!(seen(6.5, 4.0) > 0.1, "{}", seen(6.5, 4.0));
        assert!(seen(5.0, 5.5) > 0.1, "{}", seen(5.0, 5.5));
        // ...and neither inside nor outside it, anything at all.
        assert_eq!(seen(5.0, 4.0), 0.0);
        assert_eq!(seen(6.0, 4.0), 0.0);
        assert_eq!(seen(7.0, 4.0), 0.0);
    }

    #[test]
    fn a_look_reads_back_as_it_was_written() {
        let look = SpotLook { radius: 1.5, at: (5.25, 3.125) };
        assert_eq!(look.argument(), "1.500,5.250,3.125");
        assert_eq!(SpotLook::parse(&look.argument()), Some(look));
    }

    #[test]
    fn a_look_that_is_not_one_is_refused() {
        for value in [
            "",
            "1.5",
            "1.5,2",
            "1.5,2,3,4",
            "wide,2,3",
            "0,2,3",
            "-1,2,3",
            "inf,2,3",
            "1.5,NaN,3",
            "1.5,2,inf",
        ] {
            assert_eq!(SpotLook::parse(value), None, "{value:?}");
        }
        // Off the page is a place: a pointer can be in a bar.
        assert!(SpotLook::parse("1.5,-2,3").is_some());
    }
}
