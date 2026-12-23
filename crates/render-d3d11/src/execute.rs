//! Executing a [`RenderList`] on the GPU.
//!
//! This is the point of the crate. It fills **general paths** — non-convex,
//! multi-contour, under either fill rule — through [`Device::fill`]'s
//! stencil-then-cover passes, and declines anything it cannot yet draw
//! *exactly*.
//!
//! # Declining is the whole design
//!
//! A backend that draws what it understands and silently ignores the rest
//! produces a picture that is wrong in a way nothing reports — which is the
//! failure shape this project has met four separate times.
//! So [`execute`] counts what it could not draw, by reason, and
//! [`Executed::complete`] says whether the frame is the whole frame. Nothing
//! may present a frame that is not, and the cross-backend comparison asserts
//! completeness before it compares a single pixel.
//!
//! That is also what makes growth safe: each new capability moves a count from
//! one column to another, and the reference decks say how much is left.
//!
//! Design: `docs/architecture/render-d3d11.md`

use crate::com::Result;
use crate::device::{Coverage, Device, RenderTarget};
use crate::tessellations::{self, Built, Key, Tessellations};
use stage_core::stroke::{Stamps, stroke_into};
use stage_core::{Contour, Transform};
use stage_render::{RenderCommand, RenderList};

/// Flattening tolerance, in device pixels.
///
/// **Must match what the software renderer uses**, now that curves are drawn.
/// Two backends that flatten one curve to different polygons disagree along its
/// edge, and that disagreement looks exactly like an antialiasing one — so it
/// would be excused by the tolerance the agreement tests need for coverage
/// quantisation, and would hide there indefinitely.
///
/// So it is **taken** from the software renderer rather than restated. A
/// literal here that happened to match would stop matching the day somebody
/// tuned the other one, and nothing would say so.
///
/// A `Canvas` may be given a tolerance other than the default, and a
/// `RenderTarget` has no equivalent yet. When it does, this becomes a property
/// of the target rather than a constant.
const TOLERANCE: f64 = stage_render::raster::DEFAULT_TOLERANCE;

/// What a GPU pass drew, and what it could not.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Executed {
    /// Shapes filled.
    pub shapes_drawn: usize,
    /// Shapes declined because this device offers no multisampling.
    ///
    /// Was 94-98% of both reference decks before the target became
    /// multisampled, and is normally zero now: every desktop GPU supports at
    /// least four samples, and WARP supports eight. It stays as a count rather
    /// than an assumption because a device that offers none would otherwise
    /// draw every edge hard and say nothing.
    pub needs_antialiasing: usize,
    /// Commands under a clip chain that could not be read.
    ///
    /// Not "under a clip this backend cannot draw": every chain a recorder can
    /// write is drawn, whatever is in it (`Device::set_clip`). What is left is
    /// a chain that names a clip the list does not hold, which is a malformed
    /// list and should be zero for ever. It was not always so narrow -- two
    /// paths in one chain, or two rectangles at different angles, used to land
    /// here, and each was a slide the GPU would not show.
    pub clipped: usize,
    /// Shapes that asked *not* to be antialiased.
    ///
    /// The mirror of [`Executed::needs_antialiasing`], and easy to confuse with
    /// it: that one is a shape needing smooth edges on a device that offers
    /// none, this one is a shape wanting hard edges on a target that
    /// multisamples everything. `Paint::anti_alias` exists so a test can reason
    /// about exact pixel membership, and the software renderer honours it.
    ///
    /// A multisampled target computes coverage per sample for every triangle;
    /// there is no per-draw way to ask it not to. So this is declined rather
    /// than drawn smooth — the alternative was to ignore the flag, which is
    /// what this backend did until a parity census caught it at a worst channel
    /// difference of 64, sitting exactly on the threshold that would have
    /// called it agreement.
    pub wants_hard_edges: usize,
    /// Shapes whose stroke had no geometry, and so drew nothing.
    ///
    /// **Not a decline.** A stroke becomes a fill through
    /// `stage_core::stroke_contours`, the same function the software renderer
    /// uses, and that function answers with nothing for a stroke of no width
    /// and for a butt-capped segment of no length. The software renderer then
    /// fills nothing and carries on, so nothing is the right picture here too.
    ///
    /// This used to count against [`Executed::complete`], and the shape's
    /// *fill* was skipped with it. A box with a zero-width border -- which is
    /// how an author turns a border off without deleting the line -- was then a
    /// frame the GPU refused to present, on the default renderer, with the
    /// software one drawing the same slide perfectly. Kept as a count because
    /// "this many strokes drew nothing" is still worth a line in a census.
    pub stroked: usize,
    /// Images drawn.
    pub images_drawn: usize,
    /// Opacity groups that could not be given a layer target.
    ///
    /// Layers are **drawn**, not declined: a group with opacity draws into a
    /// target from [`Device::take_layer`]'s pool, cleared to transparent, and
    /// is composited back as one premultiplied quad at the group's opacity by
    /// [`Device::composite_layer`]. That is what made the backend
    /// premultiplied — straight-alpha source-over onto a transparent backdrop
    /// darkens every edge — and the parity census compares the result against
    /// the software renderer's layer.
    ///
    /// So this counts only the frames where the *target* could not be had: a
    /// texture allocation refused, which on a card that is out of memory is
    /// what happens. The subtree is then not drawn at all, rather than drawn
    /// at full opacity with nothing said, and the frame is incomplete.
    ///
    /// "Not drawn at all" was for a long time only what this comment said. The
    /// failed push was recorded and its commands went on being drawn, into the
    /// parent and at full strength -- harmless to a presentation, which does
    /// not show an incomplete frame, and wrong for anything that reads the
    /// target back. `execute` now skips them.
    pub layers: usize,
}

impl Executed {
    /// Whether everything in the list was drawn.
    ///
    /// A frame that is not complete is not a frame. Nothing may present one,
    /// and the comparison against the software renderer asserts this *before*
    /// comparing pixels — otherwise a backend that draws nothing at all agrees
    /// beautifully with a blank page.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.declined() == 0
    }

    /// How many commands were not drawn, whatever the reason.
    #[must_use]
    pub fn declined(&self) -> usize {
        // `stroked` is deliberately absent: a stroke with no geometry is drawn
        // correctly by drawing nothing.
        self.needs_antialiasing + self.clipped + self.layers + self.wants_hard_edges
    }
}

/// Draws as much of a list as this backend understands, into `target`.
///
/// Does **not** clear: a caller decides what the background is, exactly as with
/// the software renderer. A caller must clear at least once, though, because
/// [`Device::clear`] is also what resets the stencil buffer a fill depends on.
pub fn execute(
    device: &mut Device,
    target: &RenderTarget,
    list: &RenderList<'_>,
    frame: &stage_render::scene_render::Frame<'_>,
) -> Result<Executed> {
    // Strokes are written over the last list's stamps (`Device::stamps`), and
    // large shapes drawn before are drawn from what was kept of them
    // (`Device::tessellations`). Both are taken from the device for the length
    // of this list, so that they can be read while it draws, and put back
    // however it ends.
    let mut stamps = std::mem::take(&mut device.stamps);
    let mut kept = std::mem::take(&mut device.tessellations);
    let executed = execute_with(device, target, list, frame, &mut stamps, &mut kept);
    device.stamps = stamps;
    device.tessellations = kept;
    executed
}

/// [`execute`], stroking into `stamps` and drawing large shapes it has seen
/// before from `kept`.
fn execute_with(
    device: &mut Device,
    target: &RenderTarget,
    list: &RenderList<'_>,
    frame: &stage_render::scene_render::Frame<'_>,
    stamps: &mut Stamps,
    kept: &mut Tessellations,
) -> Result<Executed> {
    // Clips are numbered per list, so what the device remembers from the list
    // before means nothing here (`Device::forget_clip`).
    device.forget_clip();
    kept.begin_list();
    let mut stats = Executed::default();
    // Open opacity layers, innermost last. Empty for the overwhelming majority
    // of frames, which is why this is a `Vec` and not a fixed depth. It is
    // `execute`'s rather than the device's so that a target can be borrowed
    // while the device is borrowed mutably for every draw.
    let mut stack: Vec<RenderTarget> = Vec::new();
    // How many layers deep inside a layer that could not be had. Nonzero means
    // "skip": everything up to the pop that closes the failed layer belongs to
    // a subtree that cannot be composited as a unit, and drawing it any other
    // way is a different picture.
    let mut inside_failed_layer = 0usize;

    for command in list.commands() {
        if inside_failed_layer > 0 {
            match command {
                RenderCommand::PushLayer => inside_failed_layer += 1,
                RenderCommand::PopLayer { .. } => inside_failed_layer -= 1,
                RenderCommand::Shape { .. } | RenderCommand::Image { .. } => {}
            }
            continue;
        }
        // A clip blocks a command whatever kind it is, so it is asked about
        // first and for every kind. Asking inside the `Shape` arm attributed a
        // clipped *image* to `images`, which read as "clipping does not appear
        // in these decks" when six clips were in the recording -- a count that
        // would have sent the next increment to the wrong subsystem.
        //
        // A clip chain becomes a region in the depth buffer, whatever is in it;
        // see `Device::set_clip`. A rectangular one that provably contains
        // everything drawn under it is skipped entirely, which is exact and
        // saves the depth work. The only chain with no plan is one the list
        // itself does not hold together.
        let mut region = None;
        if let RenderCommand::Shape { clip, .. } | RenderCommand::Image { clip, .. } = command
            && let Some(clip) = *clip
        {
            match stage_render::clip_plan(list.clips(), clip, TOLERANCE) {
                Some(plan) if cuts_nothing(plan, command) => {}
                Some(plan) => region = Some(plan),
                None => {
                    stats.clipped += 1;
                    continue;
                }
            }
        }
        match command {
            RenderCommand::PushLayer => {
                // Everything after this draws into the layer instead, until the
                // matching pop.
                let (width, height) = target.size();
                let onto = stack.last().unwrap_or(target);
                match device.take_layer(onto, width, height) {
                    Ok(layer) => stack.push(layer),
                    Err(_) => {
                        // No target, so the subtree cannot composite as a unit.
                        // Counted and skipped rather than drawn at full
                        // opacity, which would be a different picture with
                        // nothing said.
                        stats.layers += 1;
                        inside_failed_layer = 1;
                    }
                }
            }
            RenderCommand::PopLayer { opacity } => {
                if let Some(layer) = stack.pop() {
                    let onto = stack.last().unwrap_or(target);
                    device.composite_layer(onto, &layer, *opacity)?;
                    device.return_layer(layer);
                }
            }
            RenderCommand::Image { image, opacity, .. } => {
                let Some(texture) = frame.textures.get(image.resource) else { continue };
                let Some(source) = command.source(texture.unit_rect()) else { continue };
                let Some(place) = command.placement(source) else { continue };
                device.draw_image(
                    stack.last().unwrap_or(target),
                    texture,
                    source,
                    place,
                    *opacity,
                    region,
                )?;
                stats.images_drawn += 1;
            }
            RenderCommand::Shape { shape, transform, .. } => {
                let transform = *transform;
                // Everything a shape needs is decided *before* anything is
                // drawn. A shape that is filled and then declined at its stroke
                // would leave a partial shape on the target while `complete()`
                // still reported the frame whole -- the exact thing this struct
                // exists to make impossible.
                let fill = command.fill();
                let stroke = command.stroke();

                // Asked for hard edges, which a multisampled target cannot give
                // per draw. Checked here with the rest of the up-front refusals
                // so that nothing is drawn before the shape is known to be
                // drawable in full.
                if fill.is_some_and(|paint| !paint.anti_alias)
                    || stroke.is_some_and(|(_, paint)| !paint.anti_alias)
                {
                    stats.wants_hard_edges += 1;
                    continue;
                }

                // A large shape drawn the same before -- the same path to the
                // bit, through the same transform, in the same paint, on a
                // target of the same size -- is queued from the vertices kept
                // then, which are exactly the ones making it again would give
                // (`crate::tessellations`). On a multisampled target only,
                // which is every target a presentation draws into: the one
                // check below that asks about the geometry is for a target
                // with none.
                let onto = stack.last().unwrap_or(target);
                let key = match onto.samples() > 1 {
                    true => Key::of(&shape.path, transform, fill, stroke, onto.size()),
                    false => None,
                };
                if let Some(key) = &key
                    && let Some(shape) = kept.get(key, &shape.path)
                {
                    if shape.stroke_drew_nothing {
                        stats.stroked += 1;
                    }
                    for built in [&shape.fill, &shape.stroke].into_iter().flatten() {
                        device.queue_built(
                            onto,
                            &built.vertices,
                            built.stencil,
                            built.rule,
                            region,
                        )?;
                    }
                    stats.shapes_drawn += 1;
                    continue;
                }
                // Kept the second time it is drawn the same, so that a shape
                // made anew every frame -- a plot being zoomed -- is never
                // copied for nothing.
                let keep = key.filter(|key| kept.wanted(key));

                let outline = flatten(&shape.path, transform);
                if outline.is_empty() {
                    continue;
                }
                // A stroke becomes a fill, through the *same* function the
                // software renderer uses -- `stroke_contours` is `stroke_into`
                // with storage of its own -- so the two cannot disagree about
                // where a join or a cap goes. The stamps overlap by
                // construction and are drawn as their union, for the reason
                // the software renderer forces the non-zero rule: even-odd
                // would turn every overlap into a hole at exactly the joins.
                let stroked = match stroke {
                    Some((stroke, paint)) => {
                        let half_width = stroke.width.to_pt() * transform.scale_factor() / 2.0;
                        Some((stroke_into(stamps, &outline, &stroke, half_width, TOLERANCE), paint))
                    }
                    None => None,
                };
                // A stroke with no stamps is a stroke that draws nothing: no
                // width, or a segment of no length with no cap to show for it.
                // That is the software renderer's answer too -- it fills the
                // empty list and moves on -- so it is dropped here and the
                // shape's fill, if it has one, is still drawn. See
                // `Executed::stroked` for what treating it as a refusal cost.
                let stroked = stroked.filter(|(stamps, _)| {
                    if stamps.is_empty() {
                        stats.stroked += 1;
                    }
                    !stamps.is_empty()
                });

                // Hard edges where the software renderer computes exact area
                // would be a different picture rather than a slightly worse
                // one, so a device with no multisampling declines rather than
                // drawing something that cannot be compared.
                let hard = target.samples() == 1
                    && (fill.is_some() && !lands_on_whole_pixels(&outline)
                        || stroked.as_ref().is_some_and(|(s, _)| !lands_on_whole_pixels(s)));
                if hard {
                    stats.needs_antialiasing += 1;
                    continue;
                }

                let mut keeping = keep.map(|_| tessellations::Shape {
                    stroke_drew_nothing: stroke.is_some() && stroked.is_none(),
                    ..tessellations::Shape::default()
                });
                // Fill first, then stroke: the order SVG and PDF both define.
                if let Some(paint) = fill {
                    let color = paint.effective_color();
                    let rgba = [color.r, color.g, color.b, color.a];
                    let rule = Coverage::Path(paint.fill_rule);
                    let written = device.queue(onto, &outline, rule, rgba, region)?;
                    if let (Some(shape), Some(written)) = (keeping.as_mut(), written) {
                        shape.fill = Some(Built::of(written, device.written(written), rule));
                    }
                }
                if let Some((stamps, paint)) = stroked {
                    let color = paint.effective_color();
                    let rgba = [color.r, color.g, color.b, color.a];
                    // As a union rather than under the non-zero rule, which is
                    // the same picture until 256 stamps overlap and then is
                    // not. See `Pipeline::begin_union`.
                    let rule = Coverage::Union;
                    let written = device.queue(onto, stamps, rule, rgba, region)?;
                    if let (Some(shape), Some(written)) = (keeping.as_mut(), written) {
                        shape.stroke = Some(Built::of(written, device.written(written), rule));
                    }
                }
                if let (Some(key), Some(made)) = (keep, keeping) {
                    kept.keep(key, &shape.path, made);
                }
                stats.shapes_drawn += 1;
            }
        }
    }

    // Whatever is still queued. A frame that ends with fills -- most of them --
    // submits here, in one buffer.
    // Any layer still open is a list that ended mid-group, which a well-formed
    // recording never produces -- but unwinding it costs nothing and leaving a
    // target out of the pool would leak a full-size texture per frame.
    while let Some(layer) = stack.pop() {
        let onto = stack.last().unwrap_or(target);
        device.composite_layer(onto, &layer, 1.0)?;
        device.return_layer(layer);
    }
    device.flush(target)?;
    Ok(stats)
}

/// Whether drawing `list` into a target of `size` could come out any
/// differently multisampled than not.
///
/// Multisampling exists for edges that cross a pixel: the samples inside the
/// shape and outside it are averaged into coverage. A pixel a draw covers
/// entirely gets the same colour in every sample, and averaging identical
/// samples changes nothing -- so a list of images whose every edge lies on a
/// boundary between pixels, or outside the target, draws the same pixels
/// into a plain target as into a multisampled one and its resolve. That is a
/// film filling the screen, or a picture at its own size. For it the eight
/// samples, their clear and their resolve are memory traffic for nothing: at
/// 3840 x 2160 on an integrated card, most of a frame (`Presenter`, which
/// asks this before each list).
///
/// Anything else is answered yes: a shape, a layer, a clip that cuts, a
/// detail window (a second quad with edges of its own inside the picture), an
/// image rotated or sheared, or one whose edge falls part way across a pixel.
#[must_use]
pub fn needs_multisampling(
    list: &RenderList<'_>,
    frame: &stage_render::scene_render::Frame<'_>,
    size: (u32, u32),
) -> bool {
    list.commands().iter().any(|command| {
        // A clip is laid into the depth buffer and tested a sample at a time,
        // so one whose edges are on pixel boundaries keeps or drops whole
        // pixels too: the page's own clip round a film that fills it.
        let clipped = match command {
            RenderCommand::Image { clip, .. } | RenderCommand::Shape { clip, .. } => *clip,
            RenderCommand::PushLayer | RenderCommand::PopLayer { .. } => return true,
        };
        if let Some(clip) = clipped {
            match stage_render::clip_plan(list.clips(), clip, TOLERANCE) {
                Some(plan) if cuts_nothing(plan, command) => {}
                Some(plan)
                    if plan.rect.is_some_and(|region| {
                        lands_between_pixels(region.rect, region.transform, size)
                    }) => {}
                _ => return true,
            }
        }
        match command {
            RenderCommand::Image { image, .. } => {
                // An image with no texture is not drawn at all, in either
                // target.
                let Some(texture) = frame.textures.get(image.resource) else { return false };
                if texture.detail_region().is_some() {
                    return true;
                }
                let Some(source) = command.source(texture.unit_rect()) else { return false };
                let Some(place) = command.placement(source) else { return false };
                !lands_between_pixels(source, place, size)
            }
            // A fill whose every edge runs along the pixel grid: the page's
            // background, a plain box at a whole-pixel place. Anything
            // stroked, or with a slanting or curved edge, has pixels it only
            // partly covers.
            RenderCommand::Shape { shape, transform, .. } => {
                let Some(paint) = command.fill() else { return command.stroke().is_some() };
                if command.stroke().is_some() || !paint.anti_alias {
                    return true;
                }
                let outline = flatten(&shape.path, *transform);
                !(lands_on_whole_pixels(&outline) && outline.iter().all(runs_along_the_grid))
            }
            RenderCommand::PushLayer | RenderCommand::PopLayer { .. } => true,
        }
    })
}

/// Whether every edge of a contour, the closing one included, is horizontal
/// or vertical.
fn runs_along_the_grid(contour: &Contour) -> bool {
    let points = &contour.points;
    points.iter().zip(points.iter().cycle().skip(1)).all(|(a, b)| a[0] == b[0] || a[1] == b[1])
}

/// How far from a pixel boundary an edge may be and still be on it: well
/// inside the sixteenth of a pixel between a pixel's edge and the nearest of
/// eight standard sample positions, so an edge this close covers exactly the
/// samples the boundary would.
const ON_A_BOUNDARY: f64 = 1.0 / 64.0;

/// Whether `source` drawn through `place` is a rectangle along the pixel grid
/// with every edge on a boundary between pixels or outside a target of
/// `size`.
fn lands_between_pixels(source: stage_core::Rect, place: Transform, size: (u32, u32)) -> bool {
    if place.b.abs() > 1e-9 || place.c.abs() > 1e-9 {
        return false;
    }
    let corner = |x: stage_core::Abs, y: stage_core::Abs| {
        let point = place.apply(stage_core::Point::new(x, y));
        (point.x.to_pt(), point.y.to_pt())
    };
    let (x0, y0) = corner(source.min.x, source.min.y);
    let (x1, y1) = corner(source.max.x, source.max.y);
    let on = |edge: f64, extent: u32| {
        edge.is_finite()
            && (edge <= 0.0
                || edge >= f64::from(extent)
                || (edge - edge.round()).abs() < ON_A_BOUNDARY)
    };
    on(x0, size.0) && on(x1, size.0) && on(y0, size.1) && on(y1, size.1)
}

/// Whether a clip provably leaves this command untouched.
fn cuts_nothing(region: stage_render::ClipPlan<'_>, command: &RenderCommand<'_>) -> bool {
    let Some(bounds) = command.device_bounds() else { return true };
    // The command's bounds *grown* by half a pixel, which is the same as
    // shrinking the clip and works at any orientation. Coverage at an edge
    // reaches into the pixel either side, so a shape ending exactly on the
    // clip's boundary is one the clip does touch. Erring the other way would
    // call it safe when it is not, which is the only direction that can put a
    // hole in a slide.
    region.cuts_nothing(bounds.inflate(stage_core::Abs::pt(0.5)))
}

/// The path in device pixels, keeping every contour it has.
///
/// **Nothing is filtered here, and that is why this has a comment.** It used to
/// drop every contour with fewer than three points, reasoning that such a
/// contour encloses no area and so cannot be filled. True of a fill — and
/// [`Device::fill`] already skips them for exactly that reason, so the filter
/// bought nothing.
///
/// What it cost was every straight line in the project. A `move_to` and one
/// `line_to` is a two-point contour: it encloses no area, and it is *precisely*
/// what a stroke turns into a visible quad. Dropping it before
/// `stroke_contours` ever saw it deleted the whole developer grid (§58) and the
/// leader lines of the bounds overlay — on the GPU only, because the software
/// renderer hands `path.flatten` to the stroker unfiltered.
///
/// And it was worse than a missing overlay. The drop was a silent `continue`:
/// nothing counted it, so [`Executed::complete`] called the frame whole and the
/// backend **presented a wrong picture**. Declining is the design (see this
/// module's header); this was the one path that neither drew nor declined.
fn flatten(path: &stage_core::Path, transform: Transform) -> Vec<Contour> {
    path.flatten(transform, TOLERANCE)
}

/// Whether every vertex sits on a pixel corner.
///
/// The condition under which a *hard-edged* rasterizer and the software
/// renderer agree exactly: every pixel is then wholly inside the path or wholly
/// outside it, so exact area and a binary decision compute the same thing.
///
/// Only consulted when a device offers no multisampling at all. Deliberately an
/// equality rather than a nearness: a shape *almost* on whole pixels is one such
/// a device would draw slightly wrong, and "slightly wrong, silently" is what
/// the whole [`Executed`] struct exists to prevent.
fn lands_on_whole_pixels(contours: &[Contour]) -> bool {
    contours
        .iter()
        .flat_map(|contour| &contour.points)
        .all(|point| point[0].fract() == 0.0 && point[1].fract() == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{Abs, Angle, Path, Point, Rect, Size};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )
    }

    #[test]
    fn a_picture_needs_no_samples_only_where_every_edge_is_between_pixels() {
        let size = (100, 60);
        let source = rect(0.0, 0.0, 200.0, 120.0);
        let half = Transform::scale(0.5, 0.5);
        assert!(lands_between_pixels(source, half, size), "filling the target exactly");
        let moved = Transform::translate(Abs::pt(0.5), Abs::pt(0.0)).pre_concat(half);
        assert!(!lands_between_pixels(source, moved, size), "half a pixel in");
        // Zoomed in, with every edge off the target: nothing it covers is
        // covered in part.
        let zoomed = Transform::translate(Abs::pt(-37.3), Abs::pt(-20.1))
            .pre_concat(Transform::scale(3.0, 3.0));
        assert!(lands_between_pixels(source, zoomed, size));
        // Within a sixty-fourth of a boundary is on it; a tenth is not.
        let near = Transform::translate(Abs::pt(1e-3), Abs::pt(0.0)).pre_concat(half);
        assert!(lands_between_pixels(source, near, size));
        let off = Transform::translate(Abs::pt(0.1), Abs::pt(0.0)).pre_concat(half);
        assert!(!lands_between_pixels(source, off, size));
        let turned = Transform::rotate(Angle::deg(90.0)).pre_concat(half);
        assert!(!lands_between_pixels(source, turned, size), "turned, it is off the grid");
    }

    #[test]
    fn a_fill_needs_no_samples_only_where_every_edge_runs_along_the_grid() {
        let boxed = flatten(&Path::rect(rect(2.0, 3.0, 10.0, 5.0)), Transform::IDENTITY);
        assert!(boxed.iter().all(runs_along_the_grid));
        let slanted = Path::builder()
            .move_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)))
            .line_to(Point::new(Abs::pt(10.0), Abs::pt(0.0)))
            .line_to(Point::new(Abs::pt(0.0), Abs::pt(10.0)))
            .close()
            .finish();
        let slanted = flatten(&slanted, Transform::IDENTITY);
        assert!(lands_on_whole_pixels(&slanted), "every corner is on a pixel's corner");
        assert!(!slanted.iter().all(runs_along_the_grid), "and its long edge crosses pixels");
    }

    #[test]
    fn a_rectangle_on_whole_pixels_is_accepted() {
        let path = Path::rect(rect(0.0, 0.0, 10.0, 5.0));
        let moved = Transform::translate(Abs::pt(3.0), Abs::pt(4.0));
        assert!(lands_on_whole_pixels(&flatten(&path, moved)));
    }

    #[test]
    fn half_a_pixel_off_is_declined() {
        // The case this backend would draw hard where the software renderer
        // computes partial coverage.
        let path = Path::rect(rect(0.0, 0.0, 10.0, 5.0));
        let moved = Transform::translate(Abs::pt(3.5), Abs::pt(4.0));
        assert!(!lands_on_whole_pixels(&flatten(&path, moved)));
    }

    #[test]
    fn a_rotated_rectangle_is_declined() {
        let path = Path::rect(rect(0.0, 0.0, 10.0, 5.0));
        let turned = Transform::rotate(Angle::deg(30.0));
        assert!(!lands_on_whole_pixels(&flatten(&path, turned)));
    }

    #[test]
    fn an_ellipse_is_declined() {
        let path = Path::ellipse(
            Point::new(Abs::pt(5.0), Abs::pt(5.0)),
            Size::new(Abs::pt(5.0), Abs::pt(5.0)),
        );
        assert!(!lands_on_whole_pixels(&flatten(&path, Transform::IDENTITY)));
    }

    #[test]
    fn declining_is_counted_rather_than_silent() {
        // The property the whole module rests on: `complete` is false whenever
        // anything was skipped, whatever the reason.
        for stats in [
            Executed { needs_antialiasing: 1, ..Executed::default() },
            Executed { clipped: 1, ..Executed::default() },
            Executed { wants_hard_edges: 1, ..Executed::default() },
            Executed { layers: 1, ..Executed::default() },
        ] {
            assert!(!stats.complete(), "{stats:?} should not read as a complete frame");
            assert_eq!(stats.declined(), 1);
        }
        assert!(Executed { shapes_drawn: 3, ..Executed::default() }.complete());
    }

    #[test]
    fn a_stroke_that_drew_nothing_is_not_a_refusal() {
        // A stroke of no width has no geometry, and the right picture of it is
        // nothing. Counting it as declined made the whole frame incomplete, so
        // a box with `stroke(colour, pt(0.0))` was a slide the GPU would not
        // present.
        let stats = Executed { stroked: 2, shapes_drawn: 2, ..Executed::default() };
        assert_eq!(stats.declined(), 0);
        assert!(stats.complete());
    }

    fn device() -> Option<Device> {
        match Device::new() {
            Ok(device) => Some(device),
            Err(error @ crate::DeviceError::Vtable { .. }) => panic!("{error}"),
            Err(error) => {
                println!("no device on this machine ({error}); skipping");
                None
            }
        }
    }

    #[test]
    fn a_layer_that_could_not_be_had_leaves_its_subtree_undrawn() {
        // The doc on `Executed::layers` said so for a long time and the code
        // did the other thing: the push was counted and every command under it
        // was drawn anyway, into the parent, at full opacity. Nothing presents
        // an incomplete frame, so no presenter saw it -- but a read-back did,
        // and "counted *and* drawn wrongly" is two answers to one question.
        let Some(mut device) = device() else { return };
        use stage_core::{Color, Paint};
        use stage_scene::{Scene, Shape};

        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        for x in [10.0, 30.0] {
            scene.add_shape(
                Some(group),
                Shape::filled(
                    Path::rect(rect(x, 10.0, 30.0, 30.0)),
                    Paint::solid(Color::rgb(255, 255, 255)),
                ),
            );
        }
        // And something after the group, which must still be drawn: the skip
        // ends at the pop that closes the failed layer.
        scene.add_shape(
            None,
            Shape::filled(
                Path::rect(rect(0.0, 50.0, 8.0, 8.0)),
                Paint::solid(Color::rgb(0, 255, 0)),
            ),
        );

        let textures = stage_render::TextureCache::new();
        let frame = stage_render::scene_render::Frame::new(&textures);
        let mut list = RenderList::new();
        stage_render::scene_render::record(&scene, Transform::IDENTITY, &frame, &mut list);

        let target = device.render_target(64, 64).expect("a render target");
        device.clear(&target, [0.0, 0.0, 0.0, 1.0]);
        device.refuse_layers(true);
        let drawn = execute(&mut device, &target, &list, &frame).expect("execute");
        device.refuse_layers(false);
        assert_eq!(drawn.layers, 1, "the layer was wanted and refused");
        assert!(!drawn.complete());

        let pixels = device.read_back(&target).expect("read back");
        let at = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 3];
        assert_eq!(at(25, 25), [0, 0, 0], "nothing of the group reached the target");
        assert_eq!(at(4, 54), [0, 255, 0], "and what follows the group is still drawn");
    }
}
