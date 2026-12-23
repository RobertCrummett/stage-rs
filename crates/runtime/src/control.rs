//! Applying camera [`Action`]s to a [`Camera`].
//!
//! A third small module rather than a method on either side, because neither
//! should know the other exists: [`Camera`] is data describing a view (§62),
//! and [`crate::input`] is a translator that has never heard of a camera. This
//! is the seam, and it is the only place the two vocabularies meet.
//!
//! The conversion from viewport units to world units is done through the
//! camera's own inverse rather than by dividing by the zoom. Dividing is
//! correct only while the camera is unrotated; asking the camera where two
//! viewport points land is correct always, and cannot drift out of step with
//! [`Camera::view`] the way a second copy of the arithmetic would.

use stage_core::{Abs, Point, Rect, Size};

use crate::action::Action;
use crate::camera::Camera;

/// What a camera action did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Applied {
    /// The camera moved to a new pose.
    Moved,
    /// The action was not a camera action, and nothing happened.
    Ignored,
    /// The action was a camera action that this call could not serve.
    ///
    /// Distinct from [`Applied::Ignored`] on purpose. A `FocusOn` naming an
    /// object that does not exist is a mistake worth reporting (§34); a
    /// `NextSlide` arriving here is simply not this module's business.
    Unresolved,
}

/// Applies an action to a camera, returning the new pose.
///
/// `home` is what [`Action::ResetCamera`] returns to — normally
/// [`Camera::framing`] of the page, but a slide state may define its own
/// resting view (§20), and this function does not care which.
///
/// `bounds` resolves a named object to its world rectangle. Passing
/// `|_| None` disables [`Action::FocusOn`] without a separate code path, which
/// is what a test or a headless export wants.
pub fn apply<F>(
    camera: &Camera,
    action: &Action,
    viewport: Size,
    home: &Camera,
    bounds: F,
) -> (Camera, Applied)
where
    F: FnOnce(&stage_core::Name) -> Option<Rect>,
{
    match action {
        // The slide's camera treats the two alike: which of them arrived is a
        // question about *routing*, answered before this is called.
        Action::ZoomBy { factor, at } | Action::ZoomSlideBy { factor, at } => {
            (camera.zoomed_at(*factor, *at, viewport), Applied::Moved)
        }

        // About the middle, which is the only place a key can mean.
        Action::ZoomView { factor } => {
            let middle = Point::new(viewport.width / 2.0, viewport.height / 2.0);
            (camera.zoomed_at(*factor, middle, viewport), Applied::Moved)
        }

        Action::PanBy { dx, dy, .. } => {
            let (wx, wy) = world_delta(camera, viewport, *dx, *dy);
            (camera.translated(wx, wy), Applied::Moved)
        }

        Action::ResetCamera => (*home, Applied::Moved),

        Action::FocusOn(name) => match bounds(name) {
            Some(rect) => (Camera::focus(rect, viewport, FOCUS_PADDING), Applied::Moved),
            None => (*camera, Applied::Unresolved),
        },

        // Resolving "next" needs to know which slide is showing and what it
        // contains, which this module deliberately does not. The session turns
        // these into a `FocusOn` before they reach here; one arriving means
        // the slide has no named objects at all, which is worth reporting.
        Action::FocusNext | Action::FocusPrevious => (*camera, Applied::Unresolved),

        _ => (*camera, Applied::Ignored),
    }
}

/// How much room to leave around a focused object.
///
/// A target framed edge to edge reads as cropped even when it is not, because
/// nothing separates it from the bezel. A fifth of an inch is enough to look
/// deliberate at any zoom.
pub const FOCUS_PADDING: Abs = Abs::pt(14.4);

/// Converts a viewport-space delta into a world-space one.
///
/// By asking the camera where the origin and the delta land, so that zoom and
/// rotation are both accounted for without restating either.
fn world_delta(camera: &Camera, viewport: Size, dx: Abs, dy: Abs) -> (Abs, Abs) {
    let origin = camera.world_at(Point::ZERO, viewport);
    let moved = camera.world_at(Point::new(dx, dy), viewport);
    (moved.x - origin.x, moved.y - origin.y)
}
