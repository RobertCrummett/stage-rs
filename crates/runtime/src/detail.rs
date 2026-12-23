//! What the current view wants at higher resolution (ADR-0014).
//!
//! `stage_render` can *hold* a detail window and the loader can *decode* one.
//! This decides whether one is wanted, over which part of which figure, and at
//! what resolution — which needs the camera and the scene together, and so
//! belongs here rather than in either.
//!
//! # The rule
//!
//! A figure is drawn from texels. If the camera is putting more device pixels
//! on the figure than the stored texture has texels, every device pixel is an
//! interpolation of one that is not there, and the figure is soft. That state
//! is detectable — compare device pixels per source pixel against the stored
//! texture's texels per source pixel — so it is asked about rather than
//! guessed at.
//!
//! # Only what is on screen
//!
//! The region asked for is the part of the figure inside the viewport, grown by
//! a margin so a small pan does not immediately invalidate it. That is what
//! bounds the cost: a window is the size of the screen however large the file
//! is, so zooming into a hundred-megapixel map costs the same as zooming into a
//! small one.
//!
//! # Nothing here blocks
//!
//! A request is a request. The coarse levels stay on screen and the window
//! arrives when it arrives (`stage_render::Loader`), so the worst case of a
//! camera moving faster than a decoder is a figure that stays as sharp as it
//! was — never a frame that waits, and never a frame that draws nothing.

use stage_core::{Abs, Point, Rect, ResourceId, Size, Transform};
use stage_render::TextureCache;
use stage_scene::{NodeKind, Scene};

/// How much finer the view must be than the texture before a window is worth
/// asking for.
///
/// Not 1.0: a figure drawn at a few percent over its stored resolution is not
/// visibly soft, and re-decoding a file for that would be work nobody asked
/// for. A quarter over is about where the softness becomes visible on a 4K
/// display.
const WORTH_IT: f64 = 1.25;

/// How much beyond the viewport to ask for, as a fraction of the visible part.
///
/// A window that stopped exactly at the screen edge would be invalidated by the
/// smallest pan. A fifth on each side costs 44% more pixels and survives an
/// ordinary nudge of the camera.
const MARGIN: f64 = 0.2;

/// The largest window that will be asked for, in pixels across.
///
/// The viewport is the real bound; this is the guard against a camera pose that
/// makes the arithmetic ask for something absurd.
const MOST: u32 = 8192;

/// One figure that would look better with more pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Request {
    /// Which figure.
    pub resource: ResourceId,
    /// The region of it wanted, in source pixels.
    pub region: Rect,
    /// The resolution to decode that region at: its width in pixels.
    pub across: u32,
}

/// What the view would like, most useful first.
///
/// `view` is the camera's world-to-viewport transform, and `viewport` its size
/// in the same units. Figures already holding a good enough window are not
/// asked for again, so this can be called every frame and usually returns
/// nothing.
pub fn wanted(
    scene: &Scene,
    view: Transform,
    viewport: Size,
    textures: &TextureCache,
) -> Vec<Request> {
    survey(scene, view, viewport, textures).1
}

/// Which figures the view is magnifying past what is stored for them.
///
/// A superset of what [`wanted`] asks for: a figure already holding a good
/// window is magnified but wants nothing. That distinction is the point — this
/// is what says "the camera is still close to this figure", and so what says
/// when the pixels held for it can be let go.
pub fn magnified(
    scene: &Scene,
    view: Transform,
    viewport: Size,
    textures: &TextureCache,
) -> Vec<ResourceId> {
    survey(scene, view, viewport, textures).0
}

/// Walks the visible figures once, answering both questions.
fn survey(
    scene: &Scene,
    view: Transform,
    viewport: Size,
    textures: &TextureCache,
) -> (Vec<ResourceId>, Vec<Request>) {
    let screen = Rect::from_corners(
        Point::ZERO,
        Point::new(Abs::pt(viewport.width.to_pt()), Abs::pt(viewport.height.to_pt())),
    );
    let mut close = Vec::new();
    let mut out: Vec<(f64, Request)> = Vec::new();

    for node in scene.nodes() {
        let (NodeKind::Image(image) | NodeKind::Video(image)) = &node.kind else { continue };
        if !visible(scene, node.id) {
            continue;
        }
        let Some(texture) = textures.get(image.resource) else { continue };
        // A video's texture is written by its decoder frame by frame; there is
        // no file to read a sharper region out of.
        if matches!(node.kind, NodeKind::Video(_)) {
            continue;
        }

        let source = image.crop.unwrap_or_else(|| texture.unit_rect());
        if source.is_empty() || image.size.width <= Abs::ZERO {
            continue;
        }
        // Source pixels to device pixels: the node's own placement, then the
        // mapping from the source region onto the node's box, then the camera.
        let onto = Transform::scale(
            image.size.width.to_pt() / source.width().to_pt(),
            image.size.height.to_pt() / source.height().to_pt(),
        )
        .pre_concat(Transform::translate(-source.min.x, -source.min.y));
        let to_device = view.pre_concat(scene.world_transform(node.id)).pre_concat(onto);

        let device_per_source = to_device.scale_factor();
        if !device_per_source.is_finite() || device_per_source <= 0.0 {
            continue;
        }
        let (stored, _) = texture.size();
        let (whole, _) = texture.source_size();
        let texels_per_source = f64::from(stored) / f64::from(whole.max(1));
        let shortfall = device_per_source / texels_per_source.max(f64::MIN_POSITIVE);
        if shortfall < WORTH_IT {
            continue;
        }
        close.push(image.resource);

        // The part of the figure the screen can see, back in source pixels.
        let Some(back) = to_device.invert() else { continue };
        let Some(visible_on_screen) = clip_to(to_device, source, screen) else { continue };
        let region = grow(map_rect(back, visible_on_screen), source, MARGIN);
        if region.is_empty() {
            continue;
        }

        // Enough texels to put one on each device pixel the region covers.
        let across = ((region.width().to_pt() * device_per_source).round() as u32)
            .clamp(1, MOST)
            .min(region.width().to_pt().ceil() as u32);
        if f64::from(across) <= region.width().to_pt() * texels_per_source * WORTH_IT {
            // The file itself has no more to give here.
            continue;
        }
        if already_good(texture, region, across) {
            continue;
        }
        out.push((shortfall, Request { resource: image.resource, region, across }));
    }

    // Sharpest shortfall first: with two figures on screen and one decoder
    // free, the softer one is the one worth fixing.
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    (close, out.into_iter().map(|(_, request)| request).collect())
}

/// Whether the window a texture already holds covers this region well enough.
fn already_good(texture: &stage_render::Texture, region: Rect, across: u32) -> bool {
    let Some(held) = texture.detail_region() else { return false };
    if !contains(held, region) {
        return false;
    }
    // Its resolution over the region it holds, against what is being asked for.
    let held_across = texture.detail_factor() * f64::from(texture.size().0)
        / f64::from(texture.source_size().0.max(1))
        * held.width().to_pt();
    held_across * (region.width().to_pt() / held.width().to_pt()) >= f64::from(across) / WORTH_IT
}

/// Whether `outer` covers `inner`.
fn contains(outer: Rect, inner: Rect) -> bool {
    outer.min.x <= inner.min.x
        && outer.min.y <= inner.min.y
        && outer.max.x >= inner.max.x
        && outer.max.y >= inner.max.y
}

/// A node is drawn only if it and every ancestor are visible.
fn visible(scene: &Scene, id: stage_core::NodeId) -> bool {
    let mut at = Some(id);
    while let Some(current) = at {
        let Some(node) = scene.get(current) else { return false };
        if !node.visible || node.opacity <= 0.0 {
            return false;
        }
        at = node.parent;
    }
    true
}

/// The part of a source rectangle that lands inside the screen, in device space.
fn clip_to(to_device: Transform, source: Rect, screen: Rect) -> Option<Rect> {
    let drawn = map_rect(to_device, source);
    let clipped = drawn.intersect(screen);
    if clipped.is_empty() { None } else { Some(clipped) }
}

/// A rectangle through a transform, as the box around its four mapped corners.
///
/// Axis-aligned rather than exact, so a rotated figure asks for a little more
/// than it strictly needs. Asking for slightly too much is a few more pixels;
/// asking for too little is a visible hole, so the bias is deliberate.
fn map_rect(transform: Transform, rect: Rect) -> Rect {
    let corners = [
        transform.apply(Point::new(rect.min.x, rect.min.y)),
        transform.apply(Point::new(rect.max.x, rect.min.y)),
        transform.apply(Point::new(rect.min.x, rect.max.y)),
        transform.apply(Point::new(rect.max.x, rect.max.y)),
    ];
    let mut bounds = Rect::from_corners(corners[0], corners[0]);
    for corner in &corners[1..] {
        bounds = bounds.union(Rect::from_corners(*corner, *corner));
    }
    bounds
}

/// Grows a rectangle by a fraction of itself, kept inside `limit`.
fn grow(rect: Rect, limit: Rect, fraction: f64) -> Rect {
    let dx = Abs::pt(rect.width().to_pt() * fraction);
    let dy = Abs::pt(rect.height().to_pt() * fraction);
    Rect::from_corners(
        Point::new((rect.min.x - dx).max(limit.min.x), (rect.min.y - dy).max(limit.min.y)),
        Point::new((rect.max.x + dx).min(limit.max.x), (rect.max.y + dy).min(limit.max.y)),
    )
}
