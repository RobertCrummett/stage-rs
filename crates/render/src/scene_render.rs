//! Rendering a retained scene onto a canvas.
//!
//! Completes AGENTS.md §40's grouping and z-order, both of which are scene
//! properties rather than rasterizer ones — which is why they waited for the
//! scene graph rather than being faked in the rasterizer.
//!
//! # Group opacity needs a layer
//!
//! This is the one genuinely subtle part. Applying a group's opacity by
//! multiplying it into each child's paint is *wrong* wherever children overlap:
//! two overlapping shapes at 50% each composite to 75%, not 50%, so the overlap
//! shows through as a brighter seam. The group has to be composited as a unit.
//!
//! Doing that means rendering the subtree to its own layer and compositing the
//! result once — which costs a full-canvas allocation, so it is done only when
//! it can matter: a group whose opacity is below one *and* which has more than
//! one drawable descendant. A group with a single child cannot overlap itself,
//! and the cheap path is exact there.
//!
//! The overlap test is deliberately conservative. Over-estimating costs a
//! layer; under-estimating produces a wrong image.

use crate::clip::Grid;

use crate::command::{ClipId, ClipShape, RenderCommand, RenderList, glyph_hint};
use crate::glyph_atlas;
use crate::{Canvas, Clip, GlyphAtlas, GlyphKey, GlyphMask, TextureCache};
use stage_core::{Color, Paint, Transform};
use stage_scene::{GlyphSource, Node, NodeKind, Scene, Shape};

/// What a render pass actually did.
///
/// Returned rather than discarded because several of these are otherwise
/// invisible. In particular an `Image` node whose texture never loaded draws
/// **nothing**, silently — the diagnostic for that was emitted at load time, so
/// re-reporting per frame would bury everything else, but a caller with no way
/// to notice at all is worse. `images_skipped` is that signal, and §58's
/// developer overlay wants the rest.
///
/// # Two passes, two kinds of number
///
/// Since ADR-0015 these arise in one of two places, and it changes what they
/// mean when a frame is banded across threads.
///
/// [`record`] fills the ones that describe **the scene**: `nodes_visited`, and
/// `images_skipped` because an absent texture is a fact about the asset rather
/// than about a drawing pass. A frame records once, so these count each thing
/// once however many bands draw it. They used to be summed across bands, which
/// meant a sixteen-band frame reported sixteen times the nodes in it.
///
/// [`execute`] fills the ones that describe **a drawing pass**: `shapes_drawn`,
/// `images_drawn`, `layers_created`, `clipped_away`, `glyphs_blitted`. Bands
/// sum these, as they always did. Counting the first two here rather than while
/// recording is not bookkeeping: a shape a clip left nothing of was recorded
/// and not drawn, and `shapes_drawn` has to be able to say so.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct RenderStats {
    /// Nodes visited, excluding hidden subtrees.
    pub nodes_visited: usize,
    /// Shape nodes that produced a fill or a stroke.
    pub shapes_drawn: usize,
    /// Image nodes drawn.
    pub images_drawn: usize,
    /// Image nodes whose texture was not resident, and so drew nothing.
    pub images_skipped: usize,
    /// Groups that needed their own layer for correct opacity.
    ///
    /// Each costs a full-canvas allocation, so an unexpectedly large number
    /// here is the first thing to look at when a frame is slow.
    pub layers_created: usize,
    /// Draw commands skipped because a clip left nothing of them.
    ///
    /// Commands rather than subtrees since ADR-0015: whether a clip excludes
    /// everything depends on the rows being drawn, so it is a question the
    /// executor answers and the recorder cannot. Pruning a whole subtree at
    /// record time would need a mask, and a mask is what a recording must not
    /// contain if one is to serve every band.
    pub clipped_away: usize,
    /// Glyph outlines drawn from a cached coverage mask rather than scanned.
    ///
    /// A subset of `shapes_drawn`, and the number that says whether the glyph
    /// cache is earning its place on this deck. Zero with a cache attached
    /// means either a moving picture -- where that is correct, see
    /// [`crate::glyph_atlas`] -- or a cache that is not being fed.
    pub glyphs_blitted: usize,
    /// Bands whose thread did not finish, and whose rows are therefore blank.
    ///
    /// A band is a thread, and a thread that unwinds hands back no tally. That
    /// used to be dropped on the floor by a `filter_map`: the band's rows kept
    /// whatever was in them — the previous frame, or half a drawing — and were
    /// presented with nothing anywhere saying so, which is the one thing §34
    /// rules out. The rows are now re-seeded, so the worst case is a blank
    /// stripe, and this is how a caller can report it (§58's overlay).
    ///
    /// Nonzero means a bug in the renderer, not in a deck.
    pub failed_bands: usize,
}

impl RenderStats {
    /// Folds another tally into this one.
    ///
    /// Every field is a count, so folding is addition — which is what merges a
    /// recording's tally with an execution's, and what sums the bands. It works
    /// for both because each pass leaves the other's fields at zero: a band's
    /// tally carries no `nodes_visited` to be counted sixteen times.
    ///
    /// Written out rather than derived, so that adding a field to the struct
    /// fails to compile here instead of silently going unreported.
    pub fn add(&mut self, other: &Self) {
        let Self {
            nodes_visited,
            shapes_drawn,
            images_drawn,
            images_skipped,
            layers_created,
            clipped_away,
            glyphs_blitted,
            failed_bands,
        } = other;
        self.nodes_visited += nodes_visited;
        self.shapes_drawn += shapes_drawn;
        self.images_drawn += images_drawn;
        self.images_skipped += images_skipped;
        self.layers_created += layers_created;
        self.clipped_away += clipped_away;
        self.glyphs_blitted += glyphs_blitted;
        self.failed_bands += failed_bands;
    }
}

/// One unit of work in the iterative traversal.
#[derive(Copy, Clone)]
enum Step {
    /// Record this node's own geometry, then schedule its children.
    ///
    /// Carries the clip in force on this branch. A clip is a property of a
    /// subtree, so it travels with the walk rather than living in one variable
    /// that every sibling would share. An id rather than a realized clip, which
    /// is what makes this `Copy` and the walk free of mask work.
    Draw(stage_core::NodeId, Transform, f32, Option<ClipId>),
    /// Emit the `PopLayer` closing a group that needed one.
    EndLayer(f32),
}

/// What a render pass may consult besides the scene itself.
///
/// Gathered into one value rather than added as parameters, because the list
/// grows: textures were the first, glyph masks the second, and every addition
/// would otherwise churn thirty call sites that do not care.
///
/// Everything here is a *cache*. A `Frame` holding nothing but textures draws
/// the same pixels as one holding a full glyph cache, only slower — §63's
/// requirement, and what [`crate::glyph_atlas`] is tested against.
#[derive(Copy, Clone)]
pub struct Frame<'a> {
    /// Decoded images, for `Image` and `Video` nodes.
    pub textures: &'a TextureCache,
    /// Rasterized glyphs, when one is being kept.
    pub glyphs: Option<&'a GlyphAtlas>,
}

impl<'a> Frame<'a> {
    /// A frame with textures and no glyph cache.
    pub fn new(textures: &'a TextureCache) -> Self {
        Self { textures, glyphs: None }
    }

    /// Attaches a glyph cache prepared by [`prepare`].
    #[must_use]
    pub fn with_glyphs(mut self, atlas: &'a GlyphAtlas) -> Self {
        self.glyphs = Some(atlas);
        self
    }
}

/// Tells `atlas` which glyphs this frame is about to draw.
///
/// Must run before the frame is drawn, and on one thread: the draw pass may be
/// split across bands that share `atlas` immutably, so this is where the cache
/// is allowed to change. See [`crate::glyph_atlas`] for why sighting and
/// drawing are separate passes at all.
///
/// The walk deliberately ignores clips. Evaluating them would mean rasterizing
/// every clip mask twice, and the cost of being wrong is only that a glyph
/// hidden behind a clip gets a mask built for it — bounded by the scene, freed
/// at [`GlyphAtlas::end_frame`], and never visible in the output.
///
/// Sights **everything**, on or off the canvas. See [`prepare_within`] for the
/// version that is given the rectangle being drawn, which is what anything on a
/// frame path should use.
pub fn prepare(scene: &Scene, camera: Transform, tolerance: f64, atlas: &mut GlyphAtlas) {
    prepare_within(scene, camera, tolerance, None, atlas);
}

/// The same, sighting only glyphs that land inside `viewport`.
///
/// `viewport` is the device rectangle about to be drawn — a canvas's
/// [`crate::Canvas::bounds`] — and `None` means sight everything, which is
/// [`prepare`].
///
/// # Why culling is not merely an optimisation here
///
/// A camera zoomed in far enough puts most of a slide off the canvas, and a
/// glyph off the canvas is one the draw pass will never ask about. Sighting it
/// anyway means building a mask on its second frame, for a letter nobody can
/// see, at whatever size the zoom has made it — the very glyphs that are
/// largest are the ones furthest out of view. The budget bounds each mask
/// (see [`GlyphMask::rasterize_within`]); this stops them being built at all.
///
/// Conservative in the safe direction: control-point bounds contain the
/// outline, so a glyph wrongly sighted merely costs what it always cost, and
/// one genuinely on screen is never dropped.
pub fn prepare_within(
    scene: &Scene,
    camera: Transform,
    tolerance: f64,
    viewport: Option<stage_core::Rect>,
    atlas: &mut GlyphAtlas,
) {
    atlas.begin_frame();
    let mut stack: Vec<(stage_core::NodeId, Transform)> =
        scene.roots().iter().map(|&root| (root, camera)).collect();
    while let Some((id, parent)) = stack.pop() {
        let Some(node) = scene.get(id) else { continue };
        if node.is_hidden() {
            continue;
        }
        let transform = parent.pre_concat(node.transform);
        if let NodeKind::Shape(shape) = &node.kind
            && let Some(key) = cache_key(shape, transform)
            && on_screen(shape, transform, viewport)
        {
            atlas.note(key, |budget| {
                GlyphMask::rasterize_within(&shape.path, transform, tolerance, budget)
            });
        }
        stack.extend(node.children.iter().map(|&child| (child, transform)));
    }
    atlas.end_frame();
}

/// Whether a shape reaches the rectangle being drawn.
///
/// `None` for the viewport means "everywhere", which is the honest answer for a
/// caller that did not say.
fn on_screen(shape: &Shape, transform: Transform, viewport: Option<stage_core::Rect>) -> bool {
    let Some(viewport) = viewport else { return true };
    let local = shape.path.control_bounds();
    if local.is_empty() {
        return false;
    }
    !transform.apply_rect(local).intersect(viewport).is_empty()
}

/// The cache key for a shape, when it is a glyph a mask can stand in for.
///
/// `None` for anything the mask path would not reproduce exactly: a shape that
/// is not a glyph, one that is stroked as well as filled, a fill rule or an
/// antialiasing setting the mask was not rasterized under, or a transform that
/// cannot be split into whole pixels and a fraction.
fn cache_key(shape: &Shape, transform: Transform) -> Option<GlyphKey> {
    glyph_key(glyph_hint(shape)?, transform)
}

/// The other half: whether *this* transform is one a mask can be reused under.
fn glyph_key(source: GlyphSource, transform: Transform) -> Option<GlyphKey> {
    glyph_atlas::is_cacheable(transform)
        .then(|| GlyphKey::new(source.font, source.glyph, transform))
}

/// Draws a scene onto a canvas.
///
/// `camera` maps scene root coordinates into device pixels — the whole of the
/// camera's contribution (§18), applied once here rather than baked into node
/// transforms, so panning and zooming never touch the scene.
///
/// The traversal is iterative. A scene's nesting depth is author-supplied and
/// unbounded, and recursing over it turned a deeply nested presentation into a
/// stack overflow — a crash, which §34 forbids. Group layers make an explicit
/// stack slightly more involved than the usual conversion, but only slightly:
/// an `EndLayer` step is scheduled before a group's children, so it is popped
/// after them.
pub fn render(
    scene: &Scene,
    canvas: &mut Canvas,
    camera: Transform,
    clip: Option<&Clip>,
    textures: &TextureCache,
) -> RenderStats {
    render_with(scene, canvas, camera, clip, &Frame::new(textures))
}

/// Draws a scene onto a canvas, consulting whatever caches `frame` carries.
///
/// The same picture as [`render`] in every case; see [`Frame`].
///
/// Record and execute in one call, which is what most callers want. The two
/// passes are separable for the reason ADR-0015 gives: a second backend
/// executes the same list.
pub fn render_with(
    scene: &Scene,
    canvas: &mut Canvas,
    camera: Transform,
    clip: Option<&Clip>,
    frame: &Frame<'_>,
) -> RenderStats {
    let mut list = RenderList::new();
    let mut stats = record(scene, camera, frame, &mut list);
    stats.add(&execute(&list, canvas, clip, frame));
    stats
}

/// Walks a scene and records what to draw, without drawing any of it.
///
/// The traversal is iterative. A scene's nesting depth is author-supplied and
/// unbounded, and recursing over it turned a deeply nested presentation into a
/// stack overflow — a crash, which §34 forbids. Group layers make an explicit
/// stack slightly more involved than the usual conversion, but only slightly:
/// an `EndLayer` step is scheduled before a group's children, so it is popped
/// after them and its `PopLayer` lands after everything it encloses.
///
/// Clips are **interned, not evaluated**. Whether a clip leaves anything of a
/// subtree depends on the rows being drawn, so it is a question only an
/// executor can answer — and not asking it here is exactly what lets one
/// recording serve every band of a threaded frame.
///
/// The stats returned are the ones that describe the *scene*: what it contains,
/// and what could not be resolved. See [`RenderStats`].
pub fn record<'a>(
    scene: &'a Scene,
    camera: Transform,
    frame: &Frame<'_>,
    list: &mut RenderList<'a>,
) -> RenderStats {
    let mut stats = RenderStats::default();
    // A scene of `n` nodes records at most `n` commands plus one `PopLayer` per
    // group, so its own size is the right first guess. Growing a list of ten
    // thousand commands by doubling copies it fourteen times.
    list.reserve(scene.len());
    let mut steps: Vec<Step> = Vec::new();
    for &root in scene.roots().iter().rev() {
        steps.push(Step::Draw(root, camera, 1.0, None));
    }

    while let Some(step) = steps.pop() {
        match step {
            Step::EndLayer(opacity) => list.push(RenderCommand::PopLayer { opacity }),
            Step::Draw(id, parent_transform, inherited_opacity, clip) => {
                let Some(node) = scene.get(id) else { continue };
                if node.is_hidden() {
                    continue;
                }
                stats.nodes_visited += 1;
                let transform = parent_transform.pre_concat(node.transform);

                // A clip narrows this node and everything under it, and
                // *intersects* whatever was already in force rather than
                // replacing it — which is what makes five levels of nesting in
                // `TernaryArrow.svg` fall out with no special case (ADR-0007).
                // The chain is recorded rather than the intersection, so the
                // executor builds one mask per clip however many leaves are
                // under it.
                let clip = match &node.clip {
                    None => clip,
                    Some(path) => Some(list.push_clip(ClipShape {
                        parent: clip,
                        path: crate::command::Held::Borrowed(path),
                        transform,
                        // The node's own rule, not an assumption. A `clipPath`
                        // of two same-wound circles is a disc under non-zero
                        // and a ring under even-odd, and hard-coding the first
                        // clipped an even-odd SVG clip to the wrong region
                        // without saying so.
                        fill_rule: node.clip_rule,
                    })),
                };

                if node.opacity < 1.0 && drawable_descendants(scene, id) > 1 {
                    // Composite this subtree as a unit; see the module note.
                    let opacity = inherited_opacity * node.opacity;
                    list.push(RenderCommand::PushLayer);
                    record_self(node, transform, 1.0, clip, frame, list, &mut stats);
                    steps.push(Step::EndLayer(opacity));
                    for &child in node.children.iter().rev() {
                        steps.push(Step::Draw(child, transform, 1.0, clip));
                    }
                } else {
                    let opacity = inherited_opacity * node.opacity;
                    record_self(node, transform, opacity, clip, frame, list, &mut stats);
                    for &child in node.children.iter().rev() {
                        steps.push(Step::Draw(child, transform, opacity, clip));
                    }
                }
            }
        }
    }
    stats
}

/// Draws a recorded list onto a canvas.
///
/// `root` is a clip from outside the scene, in force over everything and
/// already realized for this canvas — the one thing an executor cannot derive
/// from the list, because it did not come from the scene.
///
/// The stats returned are the ones that describe *this drawing pass*: layers
/// allocated, commands a clip left nothing of, glyphs served from a cache.
/// Bands sum them, and should.
pub fn execute(
    list: &RenderList<'_>,
    canvas: &mut Canvas,
    root: Option<&Clip>,
    frame: &Frame<'_>,
) -> RenderStats {
    let mut stats = RenderStats::default();
    let (width, height) = (canvas.width(), canvas.height());
    // A mask has to cover the rows it will be asked about, which for a band
    // are not rows zero upwards.
    let y_origin = canvas.y_origin();
    let grid = Grid { width, y_origin, height };
    let tolerance = canvas.tolerance();

    let mut layers: Vec<Canvas> = Vec::new();
    // `None` means "not realized yet"; a realized clip that excludes everything
    // is `Some` and empty. Lazily filled, so a clip on a subtree that turns out
    // to draw nothing costs nothing.
    let mut clips: Vec<Option<Clip>> = vec![None; list.clips().len()];

    for command in list.commands() {
        // A band draws every command in the list, and most of them are not in
        // its rows. Letting the rasterizer discover that costs a whole
        // flattening pass per command per band -- sixteen bands times four
        // hundred commands is six thousand flattenings where four hundred would
        // do, and it is why banding *lost* on a third of the states it was
        // measured over (history: the two reference decks, removed since --
        // ADR-0017)
        // until this was here.
        //
        // Conservative: control-point bounds contain the curve, and a shape
        // wrongly kept is merely drawn as before.
        if !command.touches_rows(y_origin, height) {
            continue;
        }
        match command {
            RenderCommand::PushLayer => {
                // Same rows as what it will be composited onto, origin
                // included: a band's layer holds the band's rows, and
                // everything drawn into it uses absolute coordinates. From the
                // *canvas*, not the enclosing layer, so nesting cannot drift.
                layers.push(Canvas::band(width, canvas.y_origin(), height, tolerance));
                stats.layers_created += 1;
            }
            RenderCommand::PopLayer { opacity } => {
                let Some(layer) = layers.pop() else { continue };
                let target: &mut Canvas = layers.last_mut().unwrap_or(&mut *canvas);
                target.composite(&layer, *opacity);
            }
            RenderCommand::Shape { shape, transform, clip, .. } => {
                let (transform, clip) = (*transform, *clip);
                let Some(clip) = realize(list, clip, &mut clips, root, grid, tolerance) else {
                    stats.clipped_away += 1;
                    continue;
                };
                let target: &mut Canvas = layers.last_mut().unwrap_or(&mut *canvas);
                // Fill first, then stroke — which the command's shape enforces
                // rather than asking a backend to remember. The paints come
                // from the command so that folding in inherited opacity has one
                // definition across backends.
                if let Some(paint) = command.fill() {
                    if blit_glyph(command.glyph(), target, transform, &paint, clip, frame) {
                        stats.glyphs_blitted += 1;
                    } else {
                        target.fill_path(&shape.path, transform, &paint, clip);
                    }
                }
                if let Some((stroke, paint)) = command.stroke() {
                    target.stroke_path(&shape.path, transform, &stroke, &paint, clip);
                }
                stats.shapes_drawn += 1;
            }
            RenderCommand::Image { image, opacity, clip, .. } => {
                let (opacity, clip) = (*opacity, *clip);
                let Some(clip) = realize(list, clip, &mut clips, root, grid, tolerance) else {
                    stats.clipped_away += 1;
                    continue;
                };
                // Recording already reported an absent texture (`images_skipped`)
                // and would not have emitted this command; a miss here means
                // the cache changed under the list, and drawing nothing is the
                // same answer as before.
                let Some(texture) = frame.textures.get(image.resource) else { continue };
                let Some(source) = command.source(texture.unit_rect()) else { continue };
                let Some(place) = command.placement(source) else { continue };
                let target: &mut Canvas = layers.last_mut().unwrap_or(&mut *canvas);
                target.draw_image_region(texture, source, place, opacity, clip);
                stats.images_drawn += 1;
            }
        }
    }
    stats
}

/// The clip in force for a command, building it if this is its first use.
///
/// `Ok(None)` and `Ok(Some(..))` would be the honest signature; `None` here
/// means *excluded entirely*, which is the caller's cue to skip. Memoized, so
/// a group clipping fifty shapes rasterizes one mask.
fn realize<'c>(
    list: &RenderList<'_>,
    id: Option<ClipId>,
    clips: &'c mut [Option<Clip>],
    root: Option<&'c Clip>,
    grid: Grid,
    tolerance: f64,
) -> Option<Option<&'c Clip>> {
    let Some(id) = id else {
        // No clip from the scene, so whatever came from outside it. An empty
        // one there excludes the whole frame.
        return match root {
            Some(clip) if clip.is_empty() => None,
            other => Some(other),
        };
    };

    // Root-ward to the first clip already built, then back down. Iterative for
    // the same reason the traversal is: chain length is scene depth, which the
    // author decides.
    let mut chain: Vec<ClipId> = Vec::new();
    let mut next = Some(id);
    while let Some(current) = next {
        if clips[current.index()].is_some() {
            break;
        }
        chain.push(current);
        next = list.clips()[current.index()].parent;
    }
    for &current in chain.iter().rev() {
        let shape = &list.clips()[current.index()];
        // Cloning a `Clip` is a rectangle and an `Arc`, which is why the memo
        // can hand one out without borrowing the table for the rest of the loop.
        let parent = shape.parent.and_then(|parent| clips[parent.index()].clone());
        let outer = parent.as_ref().or(root);
        let clip = match outer {
            // Nothing under an empty clip can be seen, and intersecting an
            // empty mask at every level below it is the work this avoids.
            Some(outer) if outer.is_empty() => outer.clone(),
            Some(outer) => {
                outer.intersect_path(&shape.path, shape.transform, shape.fill_rule, grid, tolerance)
            }
            None => Clip::from_path(&shape.path, shape.transform, shape.fill_rule, grid, tolerance),
        };
        clips[current.index()] = Some(clip);
    }

    let clip = clips[id.index()].as_ref().expect("just realized");
    (!clip.is_empty()).then_some(Some(clip))
}

/// Records a node's own geometry, ignoring its children.
fn record_self<'a>(
    node: &'a Node,
    transform: Transform,
    opacity: f32,
    clip: Option<ClipId>,
    frame: &Frame<'_>,
    list: &mut RenderList<'a>,
    stats: &mut RenderStats,
) {
    match &node.kind {
        NodeKind::Group => {}
        NodeKind::Shape(shape) => {
            if shape.fill.is_none() && shape.stroke.is_none() {
                return;
            }
            list.push(RenderCommand::Shape {
                shape: crate::command::Held::Borrowed(shape),
                transform,
                opacity,
                clip,
            });
        }
        // A video is a texture whose pixels change between frames. Nothing
        // about *drawing* one differs from an image, which is why they carry
        // the same fields — the difference is who fills the texture.
        NodeKind::Image(image) | NodeKind::Video(image) => {
            // A texture that never loaded draws nothing. The diagnostic was
            // already produced at load time (§34) -- re-reporting it here would
            // emit it sixty times a second.
            //
            // Resolved while recording rather than while drawing because the
            // source rectangle a whole image means is the texture's own size,
            // and that is a fact about the asset rather than a backend's
            // decision. A command carries the id, never the texture.
            let Some(texture) = frame.textures.get(image.resource) else {
                stats.images_skipped += 1;
                return;
            };
            if image.crop.unwrap_or_else(|| texture.unit_rect()).is_empty() {
                return;
            }
            list.push(RenderCommand::Image {
                image: crate::command::Held::Borrowed(image),
                transform,
                opacity,
                clip,
            });
        }
    }
}

/// Draws a glyph from a cached mask, if there is one to draw it from.
///
/// Returns whether it drew. `false` means the caller must fill the outline, and
/// is the *normal* answer while the picture is moving — see
/// [`crate::glyph_atlas`] for why a miss deliberately costs nothing rather than
/// building a mask nobody will reuse.
fn blit_glyph(
    glyph: Option<GlyphSource>,
    canvas: &mut Canvas,
    transform: Transform,
    paint: &Paint,
    clip: Option<&Clip>,
    frame: &Frame<'_>,
) -> bool {
    let Some(atlas) = frame.glyphs else { return false };
    let Some(key) = glyph.and_then(|source| glyph_key(source, transform)) else { return false };
    let Some(mask) = atlas.peek(&key) else { return false };
    // `paint` carries the node's inherited opacity already; the mask carries
    // only coverage, so the two multiply exactly as `fill_contours` would.
    canvas.blit_mask(mask, paint.effective_color(), clip);
    true
}

/// Counts drawable nodes in a subtree, stopping once more than one is found.
///
/// Only the "is it more than one" answer is used, so counting the whole subtree
/// of a large group would be wasted work. Iterative, for the same reason the
/// traversal above is.
///
/// **Every kind that puts ink on the canvas counts, not only shapes.** Counting
/// shapes alone said "one drawable" about a figure with a black panel over it —
/// the §12 stack exactly — so each was faded on its own and the backdrop showed
/// through their overlap at 1-(1-a)² instead of the group's a. The rule is the
/// one `record_self` uses: a `Group` draws nothing itself, an `Image`, a
/// `Video` and a `Shape` each draw something. A new drawable kind must be added
/// in both places, which is why they are written the same way round.
fn drawable_descendants(scene: &Scene, id: stage_core::NodeId) -> usize {
    let mut count = 0;
    let mut stack = vec![id];
    while let Some(node_id) = stack.pop() {
        let Some(node) = scene.get(node_id) else { continue };
        if node.is_hidden() {
            continue;
        }
        match node.kind {
            NodeKind::Group => {}
            NodeKind::Shape(_) | NodeKind::Image(_) | NodeKind::Video(_) => {
                count += 1;
                if count > 1 {
                    return count;
                }
            }
        }
        stack.extend(node.children.iter().copied());
    }
    count
}

impl Canvas {
    /// Composites another canvas of the same size over this one.
    ///
    /// Used for group opacity; `opacity` scales the source's alpha.
    ///
    /// The origin has to match as well as the size. A layer is made by
    /// `PushLayer` from the *canvas*, origin included, precisely so that a
    /// band's layer holds the band's rows — and two canvases of the same shape
    /// holding different rows would composite row `y_origin + k` of one onto
    /// row `y_origin' + k` of the other, silently, which is the failure the
    /// size check was already there to prevent.
    ///
    /// Reads `source` in place. It used to be copied into a `Vec` first, for no
    /// reason anyone recorded: thirty-three megabytes allocated, filled and
    /// dropped per opacity layer per frame, and a slide can have several.
    pub fn composite(&mut self, source: &Canvas, opacity: f32) {
        if source.width() != self.width()
            || source.height() != self.height()
            || source.y_origin() != self.y_origin()
        {
            return;
        }
        if opacity <= 0.0 {
            return;
        }
        for (dst, src) in self.pixels_mut().iter_mut().zip(source.pixels()) {
            if src.a <= 0.0 {
                continue;
            }
            *dst = src.fade(opacity).over(*dst);
        }
    }
}

/// The most bands to cut, however many cores there are.
///
/// One band is one spawned thread, and a spawn is tens of microseconds against
/// a frame of about fifteen milliseconds. Measured on twenty cores: sixteen
/// bands gave a mean frame of 15.1 ms, thirty-two 15.3, and sixty-four **19.9**
/// — past this the spawning costs more than the drawing saves.
///
/// A pool of workers pulling bands off a queue would remove the cliff rather
/// than avoid it, and is the tidier answer if this ever needs more.
const MAX_BANDS: usize = 16;

/// How many bands to cut per thread.
///
/// More than one, because the work is not spread evenly down a slide: a figure
/// in the middle puts most of the drawing in one band, and with a band per
/// thread everybody else finishes early and waits. Cutting finer lets the
/// scheduler even it out.
const BANDS_PER_THREAD: usize = 4;

/// The fewest rows worth giving a thread.
///
/// Below this the fixed costs — a band canvas, a scene traversal, two copies of
/// the rows — outweigh the drawing. Sixty-four rows of 1920 is an eighth of a
/// megabyte, which is a real amount of work.
const MIN_BAND_ROWS: u32 = 16;

/// Draws a scene across several threads, one horizontal band each.
///
/// Scanline rendering is embarrassingly parallel: a band's pixels depend on the
/// scene and on nothing in any other band. The renderer was using one core on a
/// machine with twenty, which is worth more than every micro-optimisation in
/// this file put together.
///
/// # How a band is rendered
///
/// Each thread draws the **whole scene** into a canvas that holds only its own
/// rows and *knows which rows those are*: a band canvas carries a `y_origin`
/// (`Canvas::band`), and every coordinate anywhere below stays in absolute
/// device space. The camera is not touched, the transform a band draws under is
/// the transform every other band draws under, and a clip mask, a layer canvas
/// and a glyph blit are all built on the same [`Grid`] the band reports.
///
/// That is worth stating because it replaced the obvious design and is better
/// for one specific reason. The first version shifted the camera up by the
/// band's origin so each band drew into rows starting at zero — a wrapper, with
/// nothing under it aware of banding. It also meant a band drew a *different*
/// transform from its neighbour, so a shape straddling a seam was flattened
/// twice at two origins, and flattening is not translation-invariant in `f64`
/// (Wang's formula takes a second difference): the two halves disagreed in the
/// last place along the seam. Absolute coordinates make the seam exact by
/// construction, which is what `tests/command_seam.rs` and
/// `tests/integer_shift.rs` hold it to.
///
/// The band is seeded from the rows it will replace and copied back afterwards,
/// rather than composited: a copy is cheaper than a blend, and starting from
/// what is already there means a band that draws nothing leaves it alone. See
/// [`Bands`] for the arrangement that removes both passes.
///
/// # When it does not
///
/// With a clip arriving from **outside** the scene, because such a mask was
/// realized for the whole canvas by a caller and carries that caller's origin
/// rather than this band's. Clips from *inside* the scene are fine — they reach
/// the executor as a `ClipShape` chain and each band rasterizes its own over
/// its own rows — which is the whole reason a recording holds no masks.
pub fn render_across(
    scene: &Scene,
    canvas: &mut Canvas,
    camera: Transform,
    clip: Option<&Clip>,
    textures: &TextureCache,
    threads: usize,
) -> RenderStats {
    render_across_with(scene, canvas, camera, clip, &Frame::new(textures), threads)
}

/// Draws a scene across several threads, consulting whatever caches `frame`
/// carries.
///
/// The bands share `frame` immutably, which is why a glyph cache is prepared by
/// [`prepare`] before this rather than filled during it: a cache mutated here
/// would need a lock on the hottest path in the renderer.
pub fn render_across_with(
    scene: &Scene,
    canvas: &mut Canvas,
    camera: Transform,
    clip: Option<&Clip>,
    frame: &Frame<'_>,
    threads: usize,
) -> RenderStats {
    let (width, height) = (canvas.width(), canvas.height());
    let bands = (threads * BANDS_PER_THREAD).min(MAX_BANDS).min((height / MIN_BAND_ROWS) as usize);
    // A clip arriving from *outside* is still a reason not to split: its mask was
    // built for the whole canvas and carries that origin. Clips from inside the
    // scene are fine — each band builds its own, over its own rows.
    if bands < 2 || clip.is_some() || width == 0 {
        return render_with(scene, canvas, camera, clip, frame);
    }

    // Once for the frame, not once per band. The scene walk and the flattening
    // of every clip path used to be repeated by each of up to sixteen bands;
    // a recording is band-independent precisely because it holds no masks
    let mut list = RenderList::new();
    let mut stats = record(scene, camera, frame, &mut list);
    stats.add(&execute_across(&list, canvas, frame, threads));
    stats
}

/// Draws a recorded list across several threads.
///
/// The banded half of [`render_across_with`], separated so a caller that has
/// already recorded — a second backend, or one comparing the two — does not
/// record again. That symmetry is the point: both backends record once and then
/// execute, so a stat means the same thing whichever drew it.
///
/// Falls back to one band for the same reasons [`render_across_with`] does.
pub fn execute_across(
    list: &RenderList<'_>,
    canvas: &mut Canvas,
    frame: &Frame<'_>,
    threads: usize,
) -> RenderStats {
    // A throwaway pool, which is what every caller had before [`Bands`]
    // existed. A caller drawing frame after frame into a window should hold one
    // instead: the allocation this leaves in is a third of a banded draw.
    Bands::new().execute_across(list, canvas, frame, threads)
}

/// The band machinery itself.
/// What a band starts from.
///
/// A band has to begin with whatever is already in its rows, or a band that
/// draws nothing would hand back something else. Usually that means copying
/// them out of the canvas — but the *first* draw of a frame begins on a canvas
/// that was just filled with one colour, and copying a uniform fill out of a
/// buffer that was written only in order to be copied is two passes to achieve
/// what one does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Seed {
    /// Copy the rows out of the canvas. What an overlay, drawn over a slide,
    /// requires.
    Canvas,
    /// Fill with a colour, and leave the canvas unread.
    ///
    /// The caller is promising the canvas holds exactly this colour, or is
    /// about to be wholly overwritten by the copy back — which it is, since the
    /// bands together cover every row.
    Fill(Color),
}

/// Band buffers, kept between frames.
///
/// A band is a canvas of some of the frame's rows, drawn on its own thread.
/// Allocating and zeroing sixteen of those every frame is **a third of the
/// banded draw** — 6.3 ms of 18.8 on the radiometric deck, 6.0 of 16.5 on the
/// ergodic one, measured by `frame_cost.rs::what_the_two_remedies_would_buy`.
/// (History: those decks were removed, ADR-0017, and these numbers have not
/// been retaken.) Holding them costs one canvas of memory and nothing else.
///
/// # Two arrangements, and which one a frame loop uses
///
/// [`Bands::draw`] is the frame-loop path: the bands **are** the frame. Nothing
/// is seeded from a canvas and nothing is copied back, because there is no
/// canvas — [`Bands::write_bgra8_into`] hands the rows straight to the window.
///
/// [`Bands::execute_across_from`] is the other one, kept for a caller that owns
/// a `Canvas` and wants it filled: each band is scratch, seeded from the rows it
/// owns and copied back afterwards. That costs two extra passes over the frame
/// and is why the frame loop does not use it; `docs/architecture/rendering.md`
/// has what removing it was measured to be worth, which was almost nothing.
#[derive(Default)]
pub struct Bands {
    /// One canvas per band, reshaped rather than remade while the size holds.
    bands: Vec<Canvas>,
    /// A frame [`Bands::keep`] copied, band by band, for [`Bands::resume`] to
    /// put back; empty when none is kept at this shape.
    kept: Vec<Vec<Color>>,
}

/// Folds each band's tally in, and says which bands did not finish.
///
/// `None` is what [`std::thread::ScopedJoinHandle::join`] gives for a thread
/// that unwound. Those used to be dropped by a `filter_map`, which is how a
/// band could contribute nothing to the tally, keep whatever was in its rows,
/// and be presented with no indication anywhere that a sixteenth of the frame
/// was not drawn.
///
/// What to *do* about it differs between the two arrangements — the bands are
/// the frame in one and scratch beside it in the other — so this counts and
/// reports and the caller repairs. A free function rather than a method for the
/// same reason: it needs no bands, and having none is what lets a test hand it
/// a failure directly. Nothing can make a real draw unwind, so a recovery path
/// with no test over it is one that rots.
fn fold(tallies: &[Option<RenderStats>]) -> (RenderStats, Vec<usize>) {
    let mut stats = RenderStats::default();
    // Does not allocate until something has actually failed.
    let mut failed = Vec::new();
    for (index, tally) in tallies.iter().enumerate() {
        match tally {
            Some(tally) => stats.add(tally),
            None => {
                stats.failed_bands += 1;
                failed.push(index);
            }
        }
    }
    (stats, failed)
}

impl Bands {
    /// An empty pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many band buffers are held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bands.len()
    }

    /// Whether the pool holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bands.is_empty()
    }

    /// Reshapes the pool to `count` bands of `rows` rows over `width` pixels.
    ///
    /// Keeps what fits and remakes what does not, so a window resized once does
    /// not cost an allocation every frame thereafter.
    fn fit(&mut self, width: u32, height: u32, rows: u32, count: usize, tolerance: f64) {
        // A frame kept at another shape is of no use to this one, and keeping
        // it whenever the shape held would be a comparison per band per frame
        // for something a resize does once.
        self.kept.clear();
        self.bands.truncate(count);
        for (index, band) in self.bands.iter_mut().enumerate() {
            let y0 = index as u32 * rows;
            let band_rows = rows.min(height.saturating_sub(y0));
            if band.width() != width || !band.rebind(y0, band_rows, tolerance) {
                *band = Canvas::band(width, y0, band_rows, tolerance);
            }
        }
        while self.bands.len() < count {
            let y0 = self.bands.len() as u32 * rows;
            let band_rows = rows.min(height.saturating_sub(y0));
            self.bands.push(Canvas::band(width, y0, band_rows, tolerance));
        }
    }

    /// Sizes the pool to be a whole frame in its own right.
    ///
    /// After this the bands *are* the frame: [`Bands::draw`] writes into them
    /// and nothing is copied anywhere. See that method for why.
    ///
    /// A frame of no rows is a pool of no bands rather than a panic. A window
    /// minimised on Windows reports a client area of zero, and the frame loop
    /// resizes before it draws: `height.div_ceil(0)` is a division by zero,
    /// which §34 does not allow a presentation to die of.
    pub fn fit_frame(&mut self, width: u32, height: u32, threads: usize, tolerance: f64) {
        let bands = (threads * BANDS_PER_THREAD)
            .min(MAX_BANDS)
            .min((height / MIN_BAND_ROWS) as usize)
            .max(1);
        // At least one row per band, so the second `div_ceil` has a divisor. A
        // height below `MIN_BAND_ROWS` already collapses to one band, and a
        // height that does not divide evenly leaves the last band short --
        // which `fit` sizes with `saturating_sub`.
        let rows = height.div_ceil(bands as u32).max(1);
        let count = height.div_ceil(rows) as usize;
        self.fit(width, height, rows, count, tolerance);
    }

    /// Draws a recorded list into the bands themselves.
    ///
    /// # Why there is no canvas
    ///
    /// [`Bands::execute_across`] keeps the frame in a `Canvas` and treats the
    /// bands as scratch: each is seeded from the canvas, drawn into, and copied
    /// back. That is three passes over thirty-three megabytes per frame — the
    /// copy back reads and writes, and handing the frame to the window reads it
    /// again.
    ///
    /// If the bands hold the frame instead there is one. A second draw — an
    /// overlay over a slide — needs no seeding at all, because the bands
    /// already hold what it is drawing over.
    ///
    /// The cost is that there is no single buffer to hand anybody. That turned
    /// out to matter only to tests, which is why this exists.
    pub fn draw(
        &mut self,
        list: &RenderList<'_>,
        frame: &Frame<'_>,
        seed: Option<Color>,
    ) -> RenderStats {
        // `Option<RenderStats>` per band rather than a compacted list: a band
        // that did not finish has to be identified, not merely counted, because
        // its rows hold half a drawing and have to be put back to something.
        let tallies: Vec<Option<RenderStats>> = std::thread::scope(|scope| {
            let handles: Vec<_> = self
                .bands
                .iter_mut()
                .map(|band| {
                    scope.spawn(move || {
                        if let Some(color) = seed {
                            band.clear(color);
                        }
                        execute(list, band, None, frame)
                    })
                })
                .collect();
            handles.into_iter().map(|handle| handle.join().ok()).collect()
        });
        let (stats, failed) = fold(&tallies);
        // The bands *are* the frame here, so whatever a band that stopped got
        // to is what the window would show. A flat stripe is the least
        // misleading thing to put there — visibly wrong rather than plausibly
        // stale — and `failed_bands` is what says it happened.
        for index in failed {
            if let Some(band) = self.bands.get_mut(index) {
                band.clear(seed.unwrap_or(Color::TRANSPARENT));
            }
        }
        stats
    }

    /// Copies the frame as it stands, for [`Bands::resume`] to put back.
    ///
    /// What the crosses on joined plots are drawn over (§25): the pointer
    /// moves and nothing under the crosses changes, so a frame that would
    /// otherwise rasterise the whole slide again for each movement copies it
    /// back instead. Across the cores, a band to a thread, like everything
    /// else here; the buffers are kept between keeps.
    pub fn keep(&mut self) {
        self.kept.resize_with(self.bands.len(), Vec::new);
        std::thread::scope(|scope| {
            for (band, kept) in self.bands.iter().zip(self.kept.iter_mut()) {
                scope.spawn(move || {
                    kept.clear();
                    kept.extend_from_slice(band.pixels());
                });
            }
        });
    }

    /// Puts back the frame [`Bands::keep`] copied, exactly; `false`, having
    /// changed nothing, when none is kept at this shape.
    pub fn resume(&mut self) -> bool {
        let fits = self.kept.len() == self.bands.len()
            && self
                .bands
                .iter()
                .zip(&self.kept)
                .all(|(band, kept)| band.pixels().len() == kept.len());
        if !fits || self.kept.is_empty() {
            return false;
        }
        std::thread::scope(|scope| {
            for (band, kept) in self.bands.iter_mut().zip(&self.kept) {
                scope.spawn(move || band.pixels_mut().copy_from_slice(kept));
            }
        });
        true
    }

    /// Fills every band with one colour.
    pub fn clear(&mut self, color: Color) {
        std::thread::scope(|scope| {
            for band in &mut self.bands {
                scope.spawn(move || band.clear(color));
            }
        });
    }

    /// Writes the frame as BGRA8, band by band, into one buffer.
    ///
    /// The window's own channel order, straight into the window's own storage,
    /// across the cores — and reading the bands rather than a copy of them,
    /// which is the pass this whole arrangement removes.
    pub fn write_bgra8_into(&self, out: &mut [u8]) {
        let stride = self
            .bands
            .first()
            .map_or(0, |band| (band.width() as usize) * (band.height() as usize) * 4);
        if stride == 0 {
            return;
        }
        std::thread::scope(|scope| {
            for (band, chunk) in self.bands.iter().zip(out.chunks_mut(stride)) {
                scope.spawn(move || {
                    let wanted = (band.width() as usize) * (band.height() as usize) * 4;
                    let end = wanted.min(chunk.len());
                    band.write_bgra8_into(&mut chunk[..end], 1);
                });
            }
        });
    }

    /// One pixel of the frame, in device coordinates.
    ///
    /// For tests and for the developer overlay's "what is under the pointer";
    /// nothing on a frame path reads single pixels.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        self.bands
            .iter()
            .find(|band| y >= band.y_origin() && y < band.y_origin() + band.height())
            // A device row, not a local one: `Canvas::pixel` subtracts the
            // band's origin itself, and subtracting it here too reads the wrong
            // row -- or, when that goes negative, no row at all.
            .map_or(Color::TRANSPARENT, |band| band.pixel(x, y))
    }

    /// The whole frame as one buffer, assembled.
    ///
    /// Allocates and copies, which is exactly what the rest of this type exists
    /// to avoid — so it is for tests and comparisons, not for drawing.
    #[must_use]
    pub fn to_pixels(&self) -> Vec<Color> {
        self.bands.iter().flat_map(|band| band.pixels().iter().copied()).collect()
    }

    /// Draws a recorded list across several threads, reusing the buffers.
    ///
    /// The same pixels as [`execute`] on one thread, exactly; see
    /// `frame_cost.rs::bands_draw_the_same_pixels_as_one_thread`.
    pub fn execute_across(
        &mut self,
        list: &RenderList<'_>,
        canvas: &mut Canvas,
        frame: &Frame<'_>,
        threads: usize,
    ) -> RenderStats {
        self.execute_across_from(list, canvas, frame, threads, Seed::Canvas)
    }

    /// The same, saying what a band should start from.
    ///
    /// [`Seed::Fill`] skips reading the canvas, which for the first draw of a
    /// frame also means the canvas never had to be cleared: the fill and the
    /// clear are the same write, done once instead of twice.
    pub fn execute_across_from(
        &mut self,
        list: &RenderList<'_>,
        canvas: &mut Canvas,
        frame: &Frame<'_>,
        threads: usize,
        seed: Seed,
    ) -> RenderStats {
        let (width, height) = (canvas.width(), canvas.height());
        let bands =
            (threads * BANDS_PER_THREAD).min(MAX_BANDS).min((height / MIN_BAND_ROWS) as usize);
        if bands < 2 || width == 0 {
            // One band is the canvas itself, so a `Fill` seed is the clear the
            // caller did not do.
            if let Seed::Fill(color) = seed {
                canvas.clear(color);
            }
            return execute(list, canvas, None, frame);
        }

        let rows = height.div_ceil(bands as u32);
        let row_pixels = width as usize;
        let band_pixels = row_pixels * rows as usize;
        let count = canvas.pixels().chunks(band_pixels).count();
        self.fit(width, height, rows, count, canvas.tolerance());

        // Seed each band from the rows it owns, so a band that draws nothing
        // gives them back unchanged. Both copies happen on the band's own
        // thread: done between them it is serial, and no thread count improves
        // it.
        let tallies: Vec<Option<RenderStats>> = {
            let source: &[Color] = canvas.pixels();
            std::thread::scope(|scope| {
                let handles: Vec<_> = self
                    .bands
                    .iter_mut()
                    .zip(source.chunks(band_pixels))
                    .map(|(band, chunk)| {
                        scope.spawn(move || {
                            // The band carries the row it starts at and the
                            // flattening tolerance. Without the origin every
                            // band draws band zero's content; without the
                            // tolerance it flattens curves to different
                            // polygons from the canvas it is part of. Both were
                            // caught by comparing pixels rather than by
                            // reasoning that bands are independent — they are,
                            // of everything except the canvas they came from.
                            match seed {
                                Seed::Canvas => {
                                    band.pixels_mut()[..chunk.len()].copy_from_slice(chunk);
                                }
                                Seed::Fill(color) => band.clear(color),
                            }
                            // The *same* commands. The band knows which rows it
                            // holds, so every coordinate is the one it would
                            // have been undivided, and every mask is built over
                            // its own rows.
                            execute(list, band, None, frame)
                        })
                    })
                    .collect();
                handles.into_iter().map(|handle| handle.join().ok()).collect()
            })
        };
        let (stats, failed) = fold(&tallies);
        if let Seed::Fill(color) = seed {
            // A `Fill` seed means the caller never cleared the canvas — the
            // fill *is* the clear, done once in the band — so a band that did
            // not finish leaves the previous frame in those rows unless they
            // are filled here.
            let total = canvas.pixels().len();
            for &index in &failed {
                let start = (index * band_pixels).min(total);
                let end = (start + band_pixels).min(total);
                canvas.pixels_mut()[start..end].fill(color);
            }
        }

        // And back, likewise: `chunks_mut` hands each thread a slice nothing
        // else can reach, which is what makes writing them concurrently sound
        // without a word of `unsafe`.
        //
        // A band that did not finish is skipped rather than copied. Here the
        // band is scratch and the canvas still holds the rows the band was
        // seeded from, so not copying is exactly "this band drew nothing" —
        // which is better than a half-finished drawing and cheaper than
        // re-seeding in order to copy the same pixels back over themselves.
        std::thread::scope(|scope| {
            for (index, (chunk, band)) in
                canvas.pixels_mut().chunks_mut(band_pixels).zip(&self.bands).enumerate()
            {
                if failed.contains(&index) {
                    continue;
                }
                scope.spawn(move || chunk.copy_from_slice(&band.pixels()[..chunk.len()]));
            }
        });
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Paint;
    use stage_core::{Abs, Path, Point, Rect, Size};
    use stage_scene::Shape;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )
    }

    fn white_square(x: f64, y: f64, size: f64) -> Shape {
        Shape::filled(Path::rect(rect(x, y, size, size)), Paint::solid(Color::WHITE))
    }

    #[test]
    fn an_empty_scene_leaves_the_canvas_alone() {
        let scene = Scene::new();
        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert!(canvas.pixels().iter().all(|c| *c == Color::BLACK));
    }

    #[test]
    fn later_siblings_are_drawn_over_earlier_ones() {
        // §12: source order is z-order.
        let mut scene = Scene::new();
        scene.add_shape(
            None,
            Shape::filled(Path::rect(rect(0.0, 0.0, 20.0, 20.0)), Paint::solid(Color::RED)),
        );
        scene.add_shape(
            None,
            Shape::filled(Path::rect(rect(0.0, 0.0, 20.0, 20.0)), Paint::solid(Color::BLUE)),
        );

        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(10, 10), Color::BLUE);
    }

    #[test]
    fn nested_transforms_place_geometry() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(group, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)));
        let shape = scene.add_shape(Some(group), white_square(0.0, 0.0, 5.0));
        scene.set_transform(shape, Transform::translate(Abs::pt(5.0), Abs::pt(5.0)));

        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(17, 17).a, 1.0);
        assert_eq!(canvas.pixel(17, 17), Color::WHITE);
        assert_eq!(canvas.pixel(2, 2), Color::BLACK);
    }

    #[test]
    fn the_camera_transform_applies_to_everything() {
        let mut scene = Scene::new();
        scene.add_shape(None, white_square(0.0, 0.0, 5.0));
        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(
            &scene,
            &mut canvas,
            Transform::translate(Abs::pt(20.0), Abs::pt(20.0)),
            None,
            &TextureCache::new(),
        );
        assert_eq!(canvas.pixel(22, 22), Color::WHITE);
        assert_eq!(canvas.pixel(2, 2), Color::BLACK);
    }

    #[test]
    fn hidden_nodes_draw_nothing() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.add_shape(Some(group), white_square(0.0, 0.0, 20.0));
        scene.set_visible(group, false);

        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert!(canvas.pixels().iter().all(|c| *c == Color::BLACK));
    }

    #[test]
    fn group_opacity_composites_the_group_as_a_unit() {
        // The whole reason this module renders to a layer. Two overlapping
        // opaque squares inside a 50% group must read as 50% everywhere --
        // including where they overlap. Multiplying opacity into each child
        // instead would give 75% in the overlap: a visible brighter seam.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        scene.add_shape(Some(group), white_square(0.0, 0.0, 20.0));
        scene.add_shape(Some(group), white_square(10.0, 0.0, 20.0));

        let mut canvas = Canvas::filled(40, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());

        let single = canvas.pixel(5, 10);
        let overlap = canvas.pixel(15, 10);
        assert!(
            single.approx_eq(overlap, 1e-5),
            "overlap {overlap:?} differs from single coverage {single:?}"
        );
        assert!(single.approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), 1e-5), "got {single:?}");
    }

    #[test]
    fn a_single_child_group_takes_the_cheap_path_with_the_same_result() {
        // No overlap is possible, so the layer is skipped -- and the result must
        // be identical to what the layer would have produced.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        scene.add_shape(Some(group), white_square(0.0, 0.0, 20.0));

        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert!(canvas.pixel(10, 10).approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), 1e-5));
    }

    #[test]
    fn nested_group_opacities_multiply() {
        let mut scene = Scene::new();
        let outer = scene.add_group(None);
        scene.set_opacity(outer, 0.5);
        let inner = scene.add_group(Some(outer));
        scene.set_opacity(inner, 0.5);
        scene.add_shape(Some(inner), white_square(0.0, 0.0, 20.0));

        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert!(canvas.pixel(10, 10).approx_eq(Color::new(0.25, 0.25, 0.25, 1.0), 1e-5));
    }

    #[test]
    fn fill_is_drawn_before_stroke() {
        // SVG and PDF both define this order, and the pie-chart assets rely on
        // it: a stroke drawn first would be half-covered by its own fill.
        let mut scene = Scene::new();
        let shape =
            Shape::filled(Path::rect(rect(5.0, 5.0, 20.0, 20.0)), Paint::solid(Color::WHITE))
                .with_stroke(stage_core::Stroke::new(Abs::pt(4.0)), Paint::solid(Color::RED));
        scene.add_shape(None, shape);

        let mut canvas = Canvas::filled(30, 30, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(15, 15), Color::WHITE, "interior should be the fill");
        assert_eq!(canvas.pixel(5, 15), Color::RED, "the border should be the stroke");
    }

    #[test]
    fn a_nodes_clip_confines_its_subtree() {
        // §10. Half a square, cut by a clip on the group above it.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_clip(group, Path::rect(rect(0.0, 0.0, 20.0, 40.0)));
        scene.add_shape(
            Some(group),
            Shape::filled(Path::rect(rect(0.0, 0.0, 40.0, 40.0)), Paint::solid(Color::WHITE)),
        );

        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(5, 20).to_rgba8()[0], 255, "inside the clip");
        assert_eq!(canvas.pixel(30, 20).to_rgba8()[0], 0, "outside it");
    }

    #[test]
    fn nested_clips_intersect_rather_than_replace() {
        // ADR-0007: `TernaryArrow.svg` nests `clipPath` five levels deep. An
        // inner clip that replaced the outer one would let the figure spill
        // back out again, which is the failure that looks deliberate.
        let mut scene = Scene::new();
        let outer = scene.add_group(None);
        scene.set_clip(outer, Path::rect(rect(0.0, 0.0, 20.0, 40.0)));
        let inner = scene.add_group(Some(outer));
        scene.set_clip(inner, Path::rect(rect(0.0, 0.0, 40.0, 20.0)));
        scene.add_shape(
            Some(inner),
            Shape::filled(Path::rect(rect(0.0, 0.0, 40.0, 40.0)), Paint::solid(Color::WHITE)),
        );

        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(5, 5).to_rgba8()[0], 255, "in both clips");
        assert_eq!(canvas.pixel(30, 5).to_rgba8()[0], 0, "outside the first");
        assert_eq!(canvas.pixel(5, 30).to_rgba8()[0], 0, "outside the second");
    }

    #[test]
    fn a_clip_travels_with_the_transform_above_it() {
        // The clip is in the node's own coordinates, so moving a clipped group
        // moves the window with it. A clip resolved in device space would stay
        // behind and cut the wrong half.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(group, Transform::translate(Abs::pt(20.0), Abs::ZERO));
        scene.set_clip(group, Path::rect(rect(0.0, 0.0, 20.0, 40.0)));
        scene.add_shape(
            Some(group),
            Shape::filled(Path::rect(rect(0.0, 0.0, 40.0, 40.0)), Paint::solid(Color::WHITE)),
        );

        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(canvas.pixel(5, 20).to_rgba8()[0], 0, "left of where the group moved to");
        assert_eq!(canvas.pixel(30, 20).to_rgba8()[0], 255, "inside the moved clip");
    }

    #[test]
    fn a_subtree_clipped_to_nothing_is_skipped() {
        // Not an optimisation: it is what stops an empty mask being intersected
        // again at every level below it.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_clip(group, Path::rect(rect(100.0, 100.0, 1.0, 1.0)));
        scene.add_shape(
            Some(group),
            Shape::filled(Path::rect(rect(0.0, 0.0, 40.0, 40.0)), Paint::solid(Color::WHITE)),
        );

        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        let stats = render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
        assert_eq!(stats.clipped_away, 1);
        assert_eq!(stats.shapes_drawn, 0);
    }

    #[test]
    fn a_clip_applies_to_the_whole_scene() {
        let mut scene = Scene::new();
        scene.add_shape(None, white_square(0.0, 0.0, 40.0));
        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        render(
            &scene,
            &mut canvas,
            Transform::IDENTITY,
            Some(&Clip::rect(rect(0.0, 0.0, 20.0, 40.0))),
            &TextureCache::new(),
        );
        assert_eq!(canvas.pixel(10, 20), Color::WHITE);
        assert_eq!(canvas.pixel(30, 20), Color::BLACK);
    }

    #[test]
    fn compositing_rejects_a_size_mismatch_rather_than_corrupting() {
        let mut canvas = Canvas::filled(10, 10, Color::BLACK);
        let other = Canvas::filled(5, 5, Color::WHITE);
        canvas.composite(&other, 1.0);
        assert!(canvas.pixels().iter().all(|c| *c == Color::BLACK));
    }

    #[test]
    fn compositing_rejects_a_layer_from_different_rows() {
        // Same shape, different rows. `PushLayer` takes the canvas's origin
        // precisely so a band's layer holds the band's rows; two that disagree
        // would composite row 40 onto row 0 with nothing saying so.
        let mut band = Canvas::band(10, 40, 10, crate::raster::DEFAULT_TOLERANCE);
        band.clear(Color::BLACK);
        let mut elsewhere = Canvas::band(10, 0, 10, crate::raster::DEFAULT_TOLERANCE);
        elsewhere.clear(Color::WHITE);

        band.composite(&elsewhere, 1.0);
        assert!(band.pixels().iter().all(|c| *c == Color::BLACK), "rows were composited blind");

        // And the matching case still composites.
        let mut same = Canvas::band(10, 40, 10, crate::raster::DEFAULT_TOLERANCE);
        same.clear(Color::WHITE);
        band.composite(&same, 1.0);
        assert!(band.pixels().iter().all(|c| *c == Color::WHITE));
    }

    /// Sizes that are not a whole number of bands, and the one that used to
    /// divide by zero.
    #[test]
    fn a_frame_of_any_height_can_be_banded() {
        let heights = [0, 1, 15, 16, 17, 33, 1079, 1080];
        for height in heights {
            for threads in [1usize, 4, 20] {
                let mut bands = Bands::new();
                bands.fit_frame(64, height, threads, crate::raster::DEFAULT_TOLERANCE);
                let rows: u32 = bands.bands.iter().map(Canvas::height).sum();
                assert_eq!(rows, height, "{height} rows over {threads} threads came out as {rows}");
                // And every row of the frame is held exactly once, in order.
                let mut next = 0;
                for band in &bands.bands {
                    assert_eq!(band.y_origin(), next, "a gap or an overlap at {height} rows");
                    next += band.height();
                }
                // A zero-height frame holds nothing, and writing it out is a
                // no-op rather than a panic.
                bands.write_bgra8_into(&mut vec![0u8; (64 * height * 4) as usize]);
            }
        }
    }

    /// A frame kept and put back is the frame, to the last bit; and one kept
    /// at another shape is not put back at all.
    #[test]
    fn a_kept_frame_comes_back_exactly_and_only_at_its_own_shape() {
        let textures = TextureCache::new();
        let frame = Frame::new(&textures);
        let mut slide = Scene::new();
        slide.add_shape(
            None,
            Shape::filled(
                Path::ellipse(
                    Point::new(Abs::pt(30.3), Abs::pt(40.7)),
                    Size::new(Abs::pt(21.0), Abs::pt(17.5)),
                ),
                Paint::solid(Color::rgb(230, 120, 40)),
            ),
        );
        let mut cross = Scene::new();
        cross.add_shape(None, white_square(25.5, 35.25, 9.0));

        let (mut under_list, mut cross_list) = (RenderList::new(), RenderList::new());
        record(&slide, Transform::IDENTITY, &frame, &mut under_list);
        record(&cross, Transform::IDENTITY, &frame, &mut cross_list);

        let mut bands = Bands::new();
        bands.fit_frame(64, 80, 4, crate::raster::DEFAULT_TOLERANCE);
        assert!(!bands.resume(), "nothing kept yet");
        bands.draw(&under_list, &frame, Some(Color::BLACK));
        let under = bands.to_pixels();
        bands.keep();
        bands.draw(&cross_list, &frame, None);
        assert_ne!(bands.to_pixels(), under, "the cross is drawn");
        assert!(bands.resume());
        assert_eq!(bands.to_pixels(), under, "and gone again, exactly");

        bands.fit_frame(48, 80, 4, crate::raster::DEFAULT_TOLERANCE);
        assert!(!bands.resume(), "a frame of another shape is not put back");
    }

    /// A glyph the camera has taken off the canvas gets no mask.
    ///
    /// The glyphs furthest out of view are exactly the ones a zoom has made
    /// largest, so sighting everything means the biggest masks are built for
    /// the letters nobody can see.
    #[test]
    fn preparing_within_a_viewport_ignores_what_is_off_it() {
        let glyph = || white_square(0.0, 0.0, 6.0).from_glyph(1, 7);
        let mut scene = Scene::new();
        let on = scene.add_shape(None, glyph());
        scene.set_transform(on, Transform::translate(Abs::pt(4.0), Abs::pt(4.0)));
        let off = scene.add_shape(None, glyph());
        scene.set_transform(off, Transform::translate(Abs::pt(4000.0), Abs::pt(4.0)));

        let canvas = Canvas::new(64, 64);
        let key_at = |x: f64| GlyphKey::new(1, 7, Transform::translate(Abs::pt(x), Abs::pt(4.0)));
        let (near, far) = (key_at(4.0), key_at(4000.0));

        // Twice, because admission builds nothing on a first sighting.
        let mut bounded = GlyphAtlas::new();
        for _ in 0..2 {
            prepare_within(
                &scene,
                Transform::IDENTITY,
                canvas.tolerance(),
                Some(canvas.bounds()),
                &mut bounded,
            );
        }
        assert!(bounded.peek(&near).is_some(), "the glyph on the canvas must still be cached");
        assert!(bounded.peek(&far).is_none(), "a glyph off the canvas must not be");

        // And without a viewport, which is what `prepare` is, both are sighted.
        let mut unbounded = GlyphAtlas::new();
        for _ in 0..2 {
            prepare(&scene, Transform::IDENTITY, canvas.tolerance(), &mut unbounded);
        }
        assert!(unbounded.peek(&near).is_some());
        assert!(unbounded.peek(&far).is_some());
    }

    /// A band thread that did not finish is counted and named, not dropped.
    ///
    /// The repair differs between the two arrangements — see [`fold`] — so what
    /// is asserted here is the part they share: a missing tally contributes
    /// nothing, raises `failed_bands`, and says which band it was.
    #[test]
    fn a_band_that_did_not_finish_is_counted_rather_than_ignored() {
        let one = RenderStats { shapes_drawn: 3, ..RenderStats::default() };
        let (stats, failed) = fold(&[Some(one), None, Some(one)]);
        assert_eq!(stats.shapes_drawn, 6, "the bands that finished still count");
        assert_eq!(stats.failed_bands, 1);
        assert_eq!(failed, vec![1]);

        // The ordinary case allocates nothing and reports nothing.
        let (stats, failed) = fold(&[Some(one), Some(one)]);
        assert_eq!(stats.failed_bands, 0);
        assert!(failed.is_empty());
    }
}
