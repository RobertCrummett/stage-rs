//! The camera: a view onto the world the presentation lives in.
//!
//! §18 calls this one of the most important Version 1 features, and §19 builds
//! semantic targeting on top of it. The rule that shapes everything here is
//! §18's last line: **do not implement zoom by rendering a screenshot and
//! scaling it.** A camera is a transform applied before rasterization, so the
//! renderer re-rasterizes at the new resolution and text stays sharp at any
//! magnification. That is exactly what ADR-0005's size ladder exists to make
//! affordable, and it is the whole difference between this and a PDF viewer.
//!
//! # The camera is data
//!
//! §62: a camera is data, like everything else. It holds a centre, a zoom and
//! a rotation, and answers with a `Transform`. It does not know what a window
//! is, it does not own a scene, and it cannot draw. That is what lets a test
//! check a framing without a renderer, and what will let a recording replay one
//! deterministically (§59).
//!
//! # Interpolation is between cameras, not between images
//!
//! A move from one framing to another interpolates the *parameters* and
//! rebuilds the transform each frame. Interpolating the resulting matrices
//! instead would slide and skew through the middle of the move, because a
//! matrix lerp is not a lerp of the things that made it.
//!
//! Zoom interpolates **geometrically**: half way between 1x and 4x is 2x, not
//! 2.5x. A linear zoom decelerates visibly at the far end and looks wrong for
//! the same reason a linear fade sounds wrong.

use stage_core::{Abs, Angle, Point, Rect, Size, Transform};

/// Where the camera is and what it is looking at.
///
/// `zoom` is a magnification: 2.0 shows half as much world in the same
/// viewport. `centre` is the world point that lands in the middle of the
/// viewport.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Camera {
    /// The world point at the centre of the viewport.
    pub centre: Point,
    /// Magnification. Always positive.
    pub zoom: f64,
    /// Rotation of the world under the camera.
    pub rotation: Angle,
}

/// The smallest and largest magnification the camera will hold.
///
/// Not a matter of taste: at zero or negative zoom the view transform is
/// singular or mirrored, and past the upper bound the glyph atlas would be
/// asked for sizes no font describes. Clamping here means no caller has to.
pub const MIN_ZOOM: f64 = 0.01;
/// See [`MIN_ZOOM`].
pub const MAX_ZOOM: f64 = 1000.0;

impl Camera {
    /// A camera framing a page exactly.
    ///
    /// The starting point for every presentation: the whole slide, unrotated.
    pub fn framing(page: Size) -> Self {
        Self {
            centre: Point::new(page.width / 2.0, page.height / 2.0),
            zoom: 1.0,
            rotation: Angle::ZERO,
        }
    }

    /// A camera with an explicit centre and zoom.
    pub fn new(centre: Point, zoom: f64) -> Self {
        Self { centre, zoom: clamp_zoom(zoom), rotation: Angle::ZERO }
    }

    /// The transform from world coordinates to viewport coordinates.
    ///
    /// Built in the order a reader would describe it: move the centre to the
    /// origin, rotate, scale, then move to the middle of the viewport. Writing
    /// it any other way produces a camera that rotates about a corner, which is
    /// the classic version of this bug.
    pub fn view(&self, viewport: Size) -> Transform {
        let middle = Point::new(viewport.width / 2.0, viewport.height / 2.0);
        Transform::translate(middle.x, middle.y)
            .pre_concat(Transform::uniform_scale(self.zoom))
            .pre_concat(stage_core::path::rotate_about(self.rotation, Point::ZERO))
            .pre_concat(Transform::translate(-self.centre.x, -self.centre.y))
    }

    /// The region of the world currently visible.
    ///
    /// Exact only when the camera is unrotated; with rotation it is the
    /// axis-aligned box that contains the rotated view, which is what a culler
    /// wants anyway.
    pub fn visible(&self, viewport: Size) -> Rect {
        let half =
            Size::new(viewport.width / (2.0 * self.zoom), viewport.height / (2.0 * self.zoom));
        let unrotated = Rect::from_corners(
            Point::new(self.centre.x - half.width, self.centre.y - half.height),
            Point::new(self.centre.x + half.width, self.centre.y + half.height),
        );
        if self.rotation.to_deg() == 0.0 {
            return unrotated;
        }
        // Rotate the corners about the centre and take their bounds.
        let rotate = stage_core::path::rotate_about(-self.rotation, self.centre);
        let corners = [
            unrotated.min,
            Point::new(unrotated.max.x, unrotated.min.y),
            unrotated.max,
            Point::new(unrotated.min.x, unrotated.max.y),
        ];
        let mut bounds = Rect::nothing();
        for corner in corners {
            let p = rotate.apply(corner);
            bounds = bounds.union(Rect::from_corners(p, p));
        }
        bounds
    }

    /// The camera that frames `target` within `viewport`, with padding.
    ///
    /// This is what §19's `camera.zoom_to(<figure>)` resolves to: give it the
    /// bounds of a named scene object and it produces the framing. Deriving the
    /// camera from bounds rather than from hand-tuned numbers is what makes the
    /// targeting *semantic* — the framing follows the object when the object
    /// moves.
    ///
    /// Fits the tighter axis, so the whole target is visible rather than
    /// cropped. Padding is in world units and applies on every side.
    pub fn focus(target: Rect, viewport: Size, padding: Abs) -> Self {
        let centre =
            Point::new((target.min.x + target.max.x) / 2.0, (target.min.y + target.max.y) / 2.0);
        let width = (target.max.x - target.min.x + padding * 2.0).to_pt();
        let height = (target.max.y - target.min.y + padding * 2.0).to_pt();
        // A degenerate target -- an empty group, a zero-width rule -- would
        // otherwise divide by zero and fly off to infinite zoom.
        if width <= 0.0 || height <= 0.0 {
            return Self { centre, zoom: 1.0, rotation: Angle::ZERO };
        }
        let zoom = (viewport.width.to_pt() / width).min(viewport.height.to_pt() / height);
        Self { centre, zoom: clamp_zoom(zoom), rotation: Angle::ZERO }
    }

    /// Moves the camera by a **world-space** delta.
    ///
    /// Deliberately a bare translation with no interface policy in it. An
    /// earlier version took a viewport-space *drag*: it negated the delta so
    /// content followed the pointer, and divided by the zoom so a drag covered
    /// the same screen distance at any magnification. Both are the right
    /// behaviour, and neither belongs here.
    ///
    /// Two reasons they moved to [`crate::control`]. The camera is data (§62),
    /// and a method that knows which way a mouse ought to drag is an input
    /// concern wearing a geometry name. More concretely, that version divided
    /// by the zoom but ignored the rotation, so dragging a rotated camera moved
    /// the view off at an angle to the hand -- a bug that could not be seen
    /// from inside a function whose argument was already half-converted.
    ///
    /// `control` now converts a drag through [`Camera::world_at`], which gets
    /// zoom and rotation right by construction because it is the inverse of the
    /// transform actually used to render.
    pub fn translated(&self, dx: Abs, dy: Abs) -> Self {
        Self { centre: Point::new(self.centre.x + dx, self.centre.y + dy), ..*self }
    }

    /// Zooms by a factor, keeping `anchor` fixed in the viewport.
    ///
    /// The anchor is where the pointer is. Keeping it still is what makes a
    /// wheel zoom feel like it is zooming *at* something rather than at the
    /// middle of the screen — the difference between a map that follows the
    /// cursor and one that does not.
    pub fn zoomed_at(&self, factor: f64, anchor: Point, viewport: Size) -> Self {
        let before = self.world_at(anchor, viewport);
        let zoom = clamp_zoom(self.zoom * factor);
        let after = Self { zoom, ..*self }.world_at(anchor, viewport);
        // Shift the centre by however far the anchored point moved.
        Self {
            centre: Point::new(
                self.centre.x + before.x - after.x,
                self.centre.y + before.y - after.y,
            ),
            zoom,
            rotation: self.rotation,
        }
    }

    /// The world point under a viewport point.
    ///
    /// The inverse of [`Camera::view`], for hit-testing and for anchored zoom.
    pub fn world_at(&self, viewport_point: Point, viewport: Size) -> Point {
        match self.view(viewport).invert() {
            Some(inverse) => inverse.apply(viewport_point),
            // A singular view means the zoom clamp failed, which cannot happen
            // through the public API; returning the centre keeps a caller from
            // seeing NaN coordinates.
            None => self.centre,
        }
    }

    /// Interpolates towards another camera.
    ///
    /// `t` runs 0 to 1 and is clamped. Zoom moves geometrically: halfway from
    /// 1x to 4x is 2x, because that is what "halfway" means to an eye. A linear
    /// zoom spends most of the move at the far end and reads as a lurch.
    pub fn lerp(&self, other: &Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            centre: Point::new(
                self.centre.x + (other.centre.x - self.centre.x) * t,
                self.centre.y + (other.centre.y - self.centre.y) * t,
            ),
            // Geometric: exp(lerp(log a, log b)).
            zoom: clamp_zoom(self.zoom * (other.zoom / self.zoom).powf(t)),
            rotation: Angle::deg(
                self.rotation.to_deg()
                    + shortest_turn(self.rotation.to_deg(), other.rotation.to_deg()) * t,
            ),
        }
    }

    /// Whether two cameras are close enough to stop animating.
    ///
    /// A move that never quite arrives keeps the renderer busy forever, so an
    /// animation needs a definition of "there".
    pub fn close_to(&self, other: &Self, tolerance: f64) -> bool {
        (self.centre.x - other.centre.x).to_pt().abs() < tolerance
            && (self.centre.y - other.centre.y).to_pt().abs() < tolerance
            && (self.zoom / other.zoom - 1.0).abs() < tolerance
            && shortest_turn(self.rotation.to_deg(), other.rotation.to_deg()).abs() < tolerance
    }
}

/// Keeps the zoom inside the range the renderer can serve.
fn clamp_zoom(zoom: f64) -> f64 {
    if zoom.is_finite() { zoom.clamp(MIN_ZOOM, MAX_ZOOM) } else { 1.0 }
}

/// The signed turn from `from` to `to`, never more than half a circle.
///
/// Rotating from 350° to 10° should go forward 20°, not back 340°. Without
/// this a camera takes the long way round on any move that crosses zero.
fn shortest_turn(from: f64, to: f64) -> f64 {
    let mut delta = (to - from) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport() -> Size {
        Size::new(Abs::pt(1920.0), Abs::pt(1080.0))
    }

    fn page() -> Size {
        Size::new(Abs::inches(16.0), Abs::inches(9.0))
    }

    #[test]
    fn a_framing_camera_centres_the_page() {
        let camera = Camera::framing(page());
        assert_eq!(camera.zoom, 1.0);
        assert_eq!(camera.centre.x, page().width / 2.0);
        assert_eq!(camera.centre.y, page().height / 2.0);
    }

    #[test]
    fn the_centre_of_the_world_lands_in_the_middle_of_the_viewport() {
        let camera = Camera::framing(page());
        let at = camera.view(viewport()).apply(camera.centre);
        assert!((at.x.to_pt() - 960.0).abs() < 1e-9, "got {at:?}");
        assert!((at.y.to_pt() - 540.0).abs() < 1e-9, "got {at:?}");
    }

    #[test]
    fn the_view_and_its_inverse_agree() {
        // Hit-testing depends on this, and so does anchored zoom.
        let camera = Camera {
            centre: Point::new(Abs::pt(100.0), Abs::pt(50.0)),
            zoom: 2.5,
            rotation: Angle::deg(15.0),
        };
        let point = Point::new(Abs::pt(640.0), Abs::pt(360.0));
        let world = camera.world_at(point, viewport());
        let back = camera.view(viewport()).apply(world);
        assert!((back.x - point.x).to_pt().abs() < 1e-6, "{back:?}");
        assert!((back.y - point.y).to_pt().abs() < 1e-6, "{back:?}");
    }

    #[test]
    fn zoom_shows_less_of_the_world() {
        let camera = Camera::framing(page());
        let wide = camera.visible(viewport());
        let close = Camera { zoom: 4.0, ..camera }.visible(viewport());
        assert!(close.width() < wide.width(), "zooming in must show less");
        assert!(
            (wide.width() / close.width() - 4.0).abs() < 1e-9,
            "4x zoom shows a quarter of the width"
        );
    }

    #[test]
    fn focus_frames_a_target_with_room_around_it() {
        // §19's camera.zoom_to, as a measurement: after focusing, the target is
        // inside the visible region and roughly fills it.
        let target = Rect::from_corners(
            Point::new(Abs::pt(100.0), Abs::pt(100.0)),
            Point::new(Abs::pt(300.0), Abs::pt(200.0)),
        );
        let camera = Camera::focus(target, viewport(), Abs::pt(10.0));
        let visible = camera.visible(viewport());
        assert!(visible.min.x <= target.min.x, "the target must fit: {visible:?}");
        assert!(visible.max.x >= target.max.x, "{visible:?}");
        assert!(visible.min.y <= target.min.y, "{visible:?}");
        assert!(visible.max.y >= target.max.y, "{visible:?}");
        // And it is not lost in a huge empty view.
        assert!(visible.width() < target.width() * 3.0, "the framing should be tight: {visible:?}");
    }

    #[test]
    fn focus_fits_the_tighter_axis_so_nothing_is_cropped() {
        // A wide target in a tall viewport must be fitted by width.
        let wide = Rect::from_corners(Point::ZERO, Point::new(Abs::pt(1000.0), Abs::pt(10.0)));
        let camera = Camera::focus(wide, Size::new(Abs::pt(500.0), Abs::pt(500.0)), Abs::ZERO);
        let visible = camera.visible(Size::new(Abs::pt(500.0), Abs::pt(500.0)));
        assert!(visible.min.x <= wide.min.x && visible.max.x >= wide.max.x, "{visible:?}");
    }

    #[test]
    fn focusing_on_nothing_does_not_produce_infinite_zoom() {
        // §34: an empty group or a zero-width rule is a plausible target, and
        // dividing by its size would send the camera to infinity.
        let empty = Rect::from_corners(Point::ZERO, Point::ZERO);
        let camera = Camera::focus(empty, viewport(), Abs::ZERO);
        assert!(camera.zoom.is_finite());
        assert_eq!(camera.zoom, 1.0);
    }

    #[test]
    fn zoom_is_clamped_to_what_the_renderer_can_serve() {
        for factor in [0.0, -1.0, f64::INFINITY, f64::NAN, 1e12] {
            let camera = Camera::new(Point::ZERO, factor);
            assert!(
                camera.zoom >= MIN_ZOOM && camera.zoom <= MAX_ZOOM,
                "{factor} -> {}",
                camera.zoom
            );
        }
    }

    #[test]
    fn translation_is_exactly_additive_and_ignores_zoom_and_rotation() {
        // The counterpart to the note on `translated`: this is a bare move in
        // world units, and stays one whatever the camera is doing. The drag
        // behaviour that used to live here is tested through `control`, where
        // it now belongs.
        let camera = Camera {
            centre: Point::new(Abs::pt(10.0), Abs::pt(20.0)),
            zoom: 7.5,
            rotation: Angle::deg(40.0),
        };
        let moved = camera.translated(Abs::pt(3.0), Abs::pt(-4.0));
        assert!((moved.centre.x - Abs::pt(13.0)).to_pt().abs() < 1e-9);
        assert!((moved.centre.y - Abs::pt(16.0)).to_pt().abs() < 1e-9);
        assert_eq!(moved.zoom, camera.zoom);
        assert_eq!(moved.rotation, camera.rotation);
    }

    #[test]
    fn an_anchored_zoom_keeps_the_pointer_over_the_same_place() {
        // The property that makes a wheel zoom feel like it is zooming at
        // something rather than at the middle of the screen.
        let camera = Camera::framing(page());
        let pointer = Point::new(Abs::pt(300.0), Abs::pt(200.0));
        let before = camera.world_at(pointer, viewport());
        let zoomed = camera.zoomed_at(2.5, pointer, viewport());
        let after = zoomed.world_at(pointer, viewport());
        assert!((before.x - after.x).to_pt().abs() < 1e-6, "{before:?} vs {after:?}");
        assert!((before.y - after.y).to_pt().abs() < 1e-6, "{before:?} vs {after:?}");
        assert!(zoomed.zoom > camera.zoom);
    }

    #[test]
    fn zoom_interpolates_geometrically() {
        // Halfway from 1x to 4x is 2x. A linear zoom spends most of the move at
        // the far end and reads as a lurch.
        let a = Camera { centre: Point::ZERO, zoom: 1.0, rotation: Angle::ZERO };
        let b = Camera { zoom: 4.0, ..a };
        let mid = a.lerp(&b, 0.5);
        assert!((mid.zoom - 2.0).abs() < 1e-9, "got {}", mid.zoom);
        // The linear answer would be 2.5, so this is a real distinction.
        assert!((mid.zoom - 2.5).abs() > 0.4);
    }

    #[test]
    fn interpolation_reaches_both_ends_exactly() {
        let a = Camera::new(Point::new(Abs::pt(10.0), Abs::pt(20.0)), 1.0);
        let b = Camera::new(Point::new(Abs::pt(90.0), Abs::pt(80.0)), 8.0);
        assert!(a.lerp(&b, 0.0).close_to(&a, 1e-9));
        assert!(a.lerp(&b, 1.0).close_to(&b, 1e-9));
        // And out-of-range values clamp rather than overshooting past the
        // target, which would look like the camera bouncing.
        assert!(a.lerp(&b, 2.0).close_to(&b, 1e-9));
        assert!(a.lerp(&b, -1.0).close_to(&a, 1e-9));
    }

    #[test]
    fn rotation_takes_the_short_way_round() {
        // 350 degrees to 10 degrees is forward 20, not back 340. Without this
        // the camera spins almost all the way round on a small correction.
        assert!((shortest_turn(350.0, 10.0) - 20.0).abs() < 1e-9);
        assert!((shortest_turn(10.0, 350.0) + 20.0).abs() < 1e-9);
        assert!((shortest_turn(0.0, 180.0) - 180.0).abs() < 1e-9);

        let a = Camera { centre: Point::ZERO, zoom: 1.0, rotation: Angle::deg(350.0) };
        let b = Camera { rotation: Angle::deg(10.0), ..a };
        let mid = a.lerp(&b, 0.5);
        assert!((mid.rotation.to_deg() - 360.0).abs() < 1e-6, "got {}", mid.rotation.to_deg());
    }

    #[test]
    fn rotation_turns_about_the_centre_not_a_corner() {
        // The classic version of this bug: build the transform in the wrong
        // order and the world swings away instead of turning in place.
        let camera = Camera {
            centre: Point::new(Abs::pt(500.0), Abs::pt(300.0)),
            zoom: 1.0,
            rotation: Angle::deg(90.0),
        };
        let at = camera.view(viewport()).apply(camera.centre);
        assert!((at.x.to_pt() - 960.0).abs() < 1e-6, "the centre must stay centred: {at:?}");
        assert!((at.y.to_pt() - 540.0).abs() < 1e-6, "{at:?}");
    }

    #[test]
    fn a_camera_is_data_and_compares_by_value() {
        // §62. Two cameras with the same numbers are the same camera, which is
        // what lets a state be stored and replayed.
        let a = Camera::framing(page());
        assert_eq!(a, Camera::framing(page()));
        assert_ne!(a, Camera { zoom: 2.0, ..a });
    }
}
