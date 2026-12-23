//! The backend seam: a symbolic command list, recorded once and executed by a
//! backend.
//!
//! ```text
//! Scene ──record────> RenderList ──execute──> SoftwareBackend -> Canvas
//!                          │                                     (PNG, window, goldens)
//!                          └────────execute──> D3d11Backend    -> swapchain
//! ```
//!
//! **Symbolic** is the whole of it. A command says *what to draw* and never how
//! a pixel is reached: a fill carries a `&Path` and a `Transform` rather than
//! flattened contours, because flattening tolerance belongs to the output
//! device; a clip carries a [`ClipId`] into an interned chain rather than a
//! rasterized mask, because a mask is sized and offset to the canvas it is
//! drawn into; an image names a resource rather than holding a `&Texture`. That
//! is §63 applied to the seam itself — the representation between the scene and
//! the screen keeps its structure, and a backend is the first thing allowed to
//! decide what a pixel is.
//!
//! It is also what makes one recording valid for every band of a threaded
//! frame, which a mask never could be.
//!
//! Design: `docs/design/adr-0015-render-command-seam.md`

use stage_core::{FillRule, Paint, Path, Rect, Stroke, Transform};
use stage_scene::{GlyphSource, Image, Shape};

/// A clip in the interned table, identified by position.
///
/// Interned rather than inlined on every command because a clip is a property
/// of a *subtree*: repeating the chain per command would make an executor
/// rebuild the same mask for each of them. One id per distinct chain lets an
/// executor memoize `ClipId -> realized clip` and build each exactly once.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct ClipId(u32);

impl ClipId {
    /// Position in the list's clip table.
    #[inline]
    #[must_use]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Something a command refers to: borrowed from the scene, or owned.
///
/// The owned half is boxed so that a command is the size of a pointer either
/// way. `Cow` was the first choice and doubled the size of every command --
/// `Cow<Shape>` is as large as a `Shape` -- which `tests/command_size.rs` exists
/// to refuse: every band of a threaded frame streams the whole list.
#[derive(Debug)]
pub enum Held<'a, T> {
    /// Points into the scene the list was recorded from.
    Borrowed(&'a T),
    /// Carried by the list itself, so it may leave that scene behind.
    Owned(Box<T>),
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
        }
    }
}

impl<T: Clone> Clone for Held<'_, T> {
    fn clone(&self) -> Self {
        match self {
            Self::Borrowed(value) => Self::Borrowed(value),
            Self::Owned(value) => Self::Owned(value.clone()),
        }
    }
}

impl<T: Clone> Held<'_, T> {
    /// The same value, owned, so it borrows nothing.
    #[must_use]
    pub fn into_owned(self) -> Held<'static, T> {
        match self {
            Self::Borrowed(value) => Held::Owned(Box::new(value.clone())),
            Self::Owned(value) => Held::Owned(value),
        }
    }
}

/// One link in a clip chain: a path, and whatever it narrows.
///
/// `parent` is the clip already in force where this one was applied, so a
/// realized clip is the intersection down the chain. `None` means this is the
/// first clip on its branch — which is not the same as "no clip", because an
/// executor may have been handed a root clip from outside the scene.
#[derive(Clone, Debug)]
pub struct ClipShape<'a> {
    /// The clip this one narrows, if any.
    pub parent: Option<ClipId>,
    /// The clipping outline, in scene-local coordinates.
    pub path: Held<'a, Path>,
    /// Local coordinates to device pixels.
    pub transform: Transform,
    /// How to decide what is inside `path`.
    pub fill_rule: FillRule,
}

impl ClipShape<'_> {
    /// The same clip with its path copied, so it borrows nothing.
    #[must_use]
    pub fn into_owned(self) -> ClipShape<'static> {
        ClipShape {
            parent: self.parent,
            path: self.path.into_owned(),
            transform: self.transform,
            fill_rule: self.fill_rule,
        }
    }
}

/// One drawing instruction.
///
/// Ordered: a list is executed front to back, and that order *is* the z-order
/// (§12). Nothing here is a backend resource.
#[derive(Clone, Debug)]
pub enum RenderCommand<'a> {
    /// Draw a shape: fill it, stroke it, or both.
    ///
    /// One command per shape node rather than separate fill and stroke
    /// commands, for two reasons. It keeps *fill first, then stroke* — the
    /// order SVG and PDF both define, and the one the reference pie charts rely
    /// on — a structural property a backend cannot get wrong, rather than an
    /// ordering convention it is asked to honour. And it keeps "how many shapes
    /// did this pass draw" a countable thing: as two commands, a shape that is
    /// both filled and stroked counts twice.
    Shape {
        /// What to draw: outline, fill, stroke, and whether it is a glyph.
        ///
        /// A borrow of the scene's own node rather than a copy of its fields.
        /// The scene is data (§62), it outlives the recording, and copying it
        /// made a command 160 bytes — which every band of a threaded frame then
        /// streamed. Use [`RenderCommand::fill`] and
        /// [`RenderCommand::stroke`] rather than reading the paints directly,
        /// or a backend will draw at the wrong opacity.
        shape: Held<'a, Shape>,
        /// Local coordinates to device pixels.
        transform: Transform,
        /// Opacity inherited from the groups above, to be folded into the
        /// shape's own paints.
        opacity: f32,
        /// The clip in force, if any.
        clip: Option<ClipId>,
    },
    /// Draw an image or the current frame of a video.
    ///
    /// The two are one command because nothing about *drawing* them differs;
    /// what differs is who fills the texture (§26).
    Image {
        /// Which asset, at what size, cropped how. A backend resolves
        /// [`stage_scene::Image::resource`] against its own textures; the
        /// recording never holds one.
        image: Held<'a, Image>,
        /// Local coordinates to device pixels, before the source-to-destination
        /// mapping — which needs the texture's own size and so is
        /// [`RenderCommand::placement`]'s job, at the point where a backend has
        /// the texture in hand.
        transform: Transform,
        /// Inherited opacity.
        opacity: f32,
        /// The clip in force, if any.
        clip: Option<ClipId>,
    },
    /// Begin compositing into a separate layer.
    ///
    /// Paired with the matching [`RenderCommand::PopLayer`]. A tree of opacity
    /// groups flattens to nested pairs, which is what lets the list be a `Vec`
    /// rather than another graph.
    PushLayer,
    /// Composite the current layer into what is beneath it.
    PopLayer {
        /// The group opacity to composite with.
        opacity: f32,
    },
}

impl RenderCommand<'_> {
    /// The same command with anything it borrowed copied, so it borrows
    /// nothing.
    ///
    /// What lets a recorded list leave the thread that recorded it: a backend
    /// running on its own thread (`stage_runtime::guard`) must hold nothing
    /// that points back into a scene the frame loop is about to change.
    #[must_use]
    pub fn into_owned(self) -> RenderCommand<'static> {
        match self {
            Self::Shape { shape, transform, opacity, clip } => {
                RenderCommand::Shape { shape: shape.into_owned(), transform, opacity, clip }
            }
            Self::Image { image, transform, opacity, clip } => {
                RenderCommand::Image { image: image.into_owned(), transform, opacity, clip }
            }
            Self::PushLayer => RenderCommand::PushLayer,
            Self::PopLayer { opacity } => RenderCommand::PopLayer { opacity },
        }
    }

    /// The fill to use, with inherited opacity folded in.
    ///
    /// A method rather than a field so that folding opacity has exactly one
    /// definition. Two backends that each did it themselves would be two
    /// chances to disagree, and disagreeing by a rounding step is the failure
    /// nobody sees until a slide is compared pixel by pixel.
    #[must_use]
    pub fn fill(&self) -> Option<Paint> {
        let Self::Shape { shape, opacity, .. } = self else { return None };
        shape.fill.map(|paint| paint.with_opacity(paint.opacity * opacity))
    }

    /// The stroke to use, with inherited opacity folded into its colour.
    #[must_use]
    pub fn stroke(&self) -> Option<(Stroke, Paint)> {
        let Self::Shape { shape, opacity, .. } = self else { return None };
        shape
            .stroke
            .map(|style| (style.stroke, style.paint.with_opacity(style.paint.opacity * opacity)))
    }

    /// Which glyph this shape is, when it is one a cached mask could stand in
    /// for.
    ///
    /// Advisory: a backend may key a cache on it — a coverage mask in the
    /// software renderer, an atlas quad on a GPU — and must draw the identical
    /// picture from the outline when it misses. `None` for anything a mask
    /// would not reproduce exactly: not a glyph, stroked as well as filled, or
    /// a fill rule or antialiasing setting a mask was not built under.
    #[must_use]
    pub fn glyph(&self) -> Option<GlyphSource> {
        let Self::Shape { shape, .. } = self else { return None };
        glyph_hint(shape)
    }

    /// Whether this command could touch any of `height` rows from `y_origin`.
    ///
    /// **Conservative**: control-point bounds contain the curve they came from,
    /// and a stroke is wider than its outline by half its width, so this errs
    /// towards keeping. A command wrongly kept is drawn exactly as before; one
    /// wrongly dropped would be a hole.
    ///
    /// Exists because every band of a threaded frame executes the whole list,
    /// and discovering "not in these rows" inside the rasterizer costs a
    /// flattening pass first.
    #[must_use]
    pub fn touches_rows(&self, y_origin: u32, height: u32) -> bool {
        let Some(bounds) = self.device_bounds() else { return true };
        let (top, bottom) = (bounds.min.y.to_pt(), bounds.max.y.to_pt());
        if !top.is_finite() || !bottom.is_finite() {
            return true;
        }
        // Half a pixel of slack, because coverage at a boundary reaches into
        // the pixel either side of the exact edge.
        bottom >= f64::from(y_origin) - 0.5 && top <= f64::from(y_origin + height) + 0.5
    }

    /// Where this command could put ink, in device pixels.
    ///
    /// **Conservative and never tight**: control-point bounds contain the curve
    /// they came from, and a stroke is inflated by half its width times its
    /// miter limit. `None` for a command that is not geometry.
    ///
    /// Everything built on this treats "outside" as certain and "inside" as a
    /// maybe, which is the direction that is safe: a shape wrongly kept is
    /// drawn as before, one wrongly dropped is a hole.
    #[must_use]
    pub fn device_bounds(&self) -> Option<Rect> {
        match self {
            Self::PushLayer | Self::PopLayer { .. } => None,
            Self::Shape { shape, transform, .. } => {
                let mut bounds = transform.apply_rect(shape.path.control_bounds());
                if let Some((stroke, _)) = self.stroke() {
                    // A stroke straddles its outline, and a join may reach
                    // further still; the miter limit bounds how much further.
                    let reach = stroke.width.to_pt() * transform.scale_factor() / 2.0
                        * stroke.miter_limit.max(1.0);
                    bounds = bounds.inflate(stage_core::Abs::pt(reach));
                }
                Some(bounds)
            }
            Self::Image { image, transform, .. } => Some(
                transform.apply_rect(Rect::from_origin_size(stage_core::Point::ZERO, image.size)),
            ),
        }
    }

    /// The region of the source to draw, given the whole texture's extent.
    ///
    /// `whole` is what an uncropped image means, which only a backend holding
    /// the texture knows — which is why the recording does not.
    #[must_use]
    pub fn source(&self, whole: Rect) -> Option<Rect> {
        let Self::Image { image, .. } = self else { return None };
        Some(image.crop.unwrap_or(whole))
    }

    /// Source pixels to device pixels, for the region [`Self::source`] gave.
    ///
    /// Maps the source region onto the node's destination rectangle and
    /// composes that with the node's own transform.
    #[must_use]
    pub fn placement(&self, source: Rect) -> Option<Transform> {
        let Self::Image { image, transform, .. } = self else { return None };
        let scale_x = image.size.width.to_pt() / source.width().to_pt();
        let scale_y = image.size.height.to_pt() / source.height().to_pt();
        let place = Transform::scale(scale_x, scale_y)
            .pre_concat(Transform::translate(-source.min.x, -source.min.y));
        Some(transform.pre_concat(place))
    }
}

/// A clip chain reduced to one rectangle and the transform that places it.
///
/// **The rectangle is axis-aligned in `transform`'s space, and not necessarily
/// in device space.** Those were the same thing while this returned a bare
/// device `Rect`, and they stop being the same the moment a camera rotates —
/// which is the whole reason the transform is carried rather than baked in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ClipRegion {
    /// The region, in `transform`'s space.
    pub rect: Rect,
    /// What maps [`ClipRegion::rect`] to device pixels.
    pub transform: Transform,
}

impl ClipRegion {
    /// Whether everything in a device-space `bounds` is inside this clip.
    ///
    /// The bounds are carried back through the transform, so this is exact for
    /// a clip at any orientation. Conservative in the safe direction: an
    /// inverse-mapped bounding box is never smaller than the shape it came
    /// from, so this can answer "no" where the truth is "yes" — which keeps a
    /// clip that does nothing, rather than dropping one that does something.
    #[must_use]
    pub fn contains(&self, bounds: Rect) -> bool {
        let Some(back) = self.transform.invert() else { return false };
        let local = back.apply_rect(bounds);
        self.rect.min.x <= local.min.x
            && self.rect.min.y <= local.min.y
            && self.rect.max.x >= local.max.x
            && self.rect.max.y >= local.max.y
    }

    /// The four corners in device space, anticlockwise from the minimum.
    #[must_use]
    pub fn corners(&self) -> [stage_core::Point; 4] {
        let (x0, y0) = (self.rect.min.x, self.rect.min.y);
        let (x1, y1) = (self.rect.max.x, self.rect.max.y);
        [
            self.transform.apply(stage_core::Point::new(x0, y0)),
            self.transform.apply(stage_core::Point::new(x1, y0)),
            self.transform.apply(stage_core::Point::new(x1, y1)),
            self.transform.apply(stage_core::Point::new(x0, y1)),
        ]
    }
}

/// How a backend should lay a clip chain down.
///
/// A chain is **every clip from one node up to the root, intersected**, and a
/// backend is handed all of them. It used to be handed "rectangles, and at most
/// one path that is not a rectangle", with everything else refused -- and the
/// refusals turned out to be ordinary decks rather than exotic ones: a clipped
/// box turned a few degrees inside a pane is two rectangles that share no
/// orientation, and a rounded box inside a rounded box is two paths. A refused
/// chain is a frame that is never presented, so each of those was a slide that
/// stopped changing on the default renderer while the software one drew it.
///
/// What made the general case affordable is that a backend does not need the
/// *intersection* as geometry. It needs each clip's outside taken away in turn,
/// which is one winding pass and one cover per clip whatever shape it is. See
/// `stage_render_d3d11::Device::set_clip`.
#[derive(Clone, Copy)]
pub struct ClipPlan<'a> {
    /// Which clip this is, for a backend deciding whether the one it has laid
    /// down is still the right one.
    ///
    /// Identity rather than geometry, because comparing a `&Path` for equality
    /// every command would be the wrong kind of expensive.
    pub id: ClipId,
    /// The whole chain as one rectangle, when that is what it is: every clip a
    /// rectangle, all of them sharing an orientation.
    ///
    /// The overwhelmingly common case -- a pane, a clipped box, a figure's own
    /// viewport -- and worth keeping separate from the general one for two
    /// reasons: it is one quad rather than a pass per clip, and it is the only
    /// kind of chain [`ClipPlan::cuts_nothing`] can answer about exactly.
    /// `None` for anything else, which is not a refusal: see
    /// [`ClipPlan::shapes`].
    pub rect: Option<ClipRegion>,
    /// The table the chain lives in.
    clips: &'a [ClipShape<'a>],
}

impl<'a> ClipPlan<'a> {
    /// Whether this provably leaves a device-space `bounds` untouched.
    ///
    /// Only ever answers yes for a chain that is **all rectangles**. A path's
    /// bounding box containing a shape says nothing about whether the path
    /// does, and answering yes wrongly is the one direction that puts ink
    /// through a clip.
    #[must_use]
    pub fn cuts_nothing(&self, bounds: Rect) -> bool {
        self.rect.is_some_and(|rect| rect.contains(bounds))
    }

    /// Every clip in the chain, innermost first.
    ///
    /// The order does not matter to the result -- intersection commutes -- and
    /// is stated only so that two backends walking it agree about which clip
    /// they are on when one of them reports something.
    pub fn shapes(&self) -> impl Iterator<Item = &'a ClipShape<'a>> + use<'a> {
        let clips = self.clips;
        let mut next = Some(self.id);
        std::iter::from_fn(move || {
            let shape = clips.get(next?.index())?;
            next = shape.parent;
            Some(shape)
        })
    }
}

/// Reduces a clip chain to something a backend can lay down.
///
/// `None` only for a chain that is not one: an id, or a parent, that names no
/// entry in `clips`. A recorder never produces that, and a backend that meets
/// it has nothing it could draw the commands under.
#[must_use]
pub fn clip_plan<'a>(
    clips: &'a [ClipShape<'a>],
    id: ClipId,
    tolerance: f64,
) -> Option<ClipPlan<'a>> {
    // Walked once here so that `shapes` cannot come up short later: a parent
    // that names nothing would otherwise read as a chain that simply ended,
    // and the clips above the break would silently stop applying.
    let mut next = Some(id);
    // A chain cannot be longer than the table it lives in, so a count is all a
    // cycle needs to be caught by. A recorder cannot write one -- a parent is
    // always an earlier entry -- but an executor is handed a list, not a
    // promise.
    let mut left = clips.len();
    while let Some(current) = next {
        left = left.checked_sub(1)?;
        next = clips.get(current.index())?.parent;
    }
    Some(ClipPlan { id, rect: rectangular_clip(clips, id, tolerance), clips })
}

/// The region a clip chain cuts to, when every clip in it is a rectangle
/// sharing one orientation.
///
/// `None` when any of them is not — a star-shaped clip's *bounds* are not what
/// it cuts to, and treating them as if they were would keep ink the clip is
/// there to remove.
///
/// Exists so a caller can ask the one question that has an exact answer without
/// building a mask: **does this clip cut anything?** A rectangle that contains
/// everything drawn under it is not doing anything, and a backend that cannot
/// clip can draw those commands anyway rather than declining them.
///
/// # Why the chain is intersected in the first clip's space
///
/// The obvious version tests each clip for being axis-aligned *in device space*
/// and intersects device rectangles. It is wrong as soon as the camera rotates:
/// a clip that is a rectangle on the page is a rotated quad on the screen, so
/// every clip in both reference decks stopped being recognised and the commands
/// under them were declined. A declined frame is not presented, so rotating the
/// camera froze the slide.
///
/// Carrying each clip back into the first one's space instead asks the question
/// that actually matters — *are these rectangles sharing an orientation?* — and
/// leaves the orientation to the transform that comes back. A camera is a
/// transform applied to every clip alike, so it cancels here and never reaches
/// the test.
#[must_use]
pub fn rectangular_clip(clips: &[ClipShape<'_>], id: ClipId, tolerance: f64) -> Option<ClipRegion> {
    let base = clips.get(id.index())?.transform;
    let into_base = base.invert()?;
    let mut region: Option<Rect> = None;
    let mut next = Some(id);
    while let Some(current) = next {
        let shape = clips.get(current.index())?;
        // Flattened in base space rather than device space, which is what makes
        // the camera cancel. The tolerance is unchanged and does not matter: a
        // path with curves in it is not four points at any tolerance.
        let rect =
            axis_aligned_rectangle(&shape.path, into_base.pre_concat(shape.transform), tolerance)?;
        region = Some(match region {
            Some(outer) => outer.intersect(rect),
            None => rect,
        });
        next = shape.parent;
    }
    Some(ClipRegion { rect: region?, transform: base })
}

/// The device rectangle a path covers, if it is an axis-aligned one.
fn axis_aligned_rectangle(path: &Path, transform: Transform, tolerance: f64) -> Option<Rect> {
    let contours = path.flatten(transform, tolerance);
    let [contour] = contours.as_slice() else { return None };
    let points = contour.points.as_slice();
    let corners: [[f64; 2]; 4] = match points {
        [a, b, c, d] => [*a, *b, *c, *d],
        [a, b, c, d, e] if e == a => [*a, *b, *c, *d],
        _ => return None,
    };
    let xs = corners.map(|p| p[0]);
    let ys = corners.map(|p| p[1]);
    let x0 = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let x1 = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let y0 = ys.iter().copied().fold(f64::INFINITY, f64::min);
    let y1 = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);

    // Compared against a slack proportional to the rectangle's own size, not
    // for equality. These coordinates have been through a matrix inverse
    // (`rectangular_clip` carries every clip into the first one's space), which
    // leaves off-diagonal terms around 1e-17 where exact zero is meant — so a
    // vertical edge comes back very slightly not vertical, and exact equality
    // called a rectangle a parallelogram and declined the commands under it.
    //
    // The slack cannot admit anything real: a rotation that mattered displaces
    // a corner by a fraction of the extent, and this is a billionth of it.
    let slack = ((x1 - x0).abs() + (y1 - y0).abs()) * 1e-9;
    let near = |a: f64, b: f64| (a - b).abs() <= slack;
    for (index, corner) in corners.iter().enumerate() {
        // Every corner on the bounding box, and every edge horizontal or
        // vertical. A parallelogram passes the first and fails the second.
        if (!near(corner[0], x0) && !near(corner[0], x1))
            || (!near(corner[1], y0) && !near(corner[1], y1))
        {
            return None;
        }
        let next = corners[(index + 1) % 4];
        if !near(corner[0], next[0]) && !near(corner[1], next[1]) {
            return None;
        }
    }
    Some(Rect::from_corners(
        stage_core::Point::new(stage_core::Abs::pt(x0), stage_core::Abs::pt(y0)),
        stage_core::Point::new(stage_core::Abs::pt(x1), stage_core::Abs::pt(y1)),
    ))
}

/// Whether a shape is a glyph a cached mask could stand in for.
///
/// Independent of where the shape is, which is the half of the question a
/// recording can answer; whether *this* transform is one a mask can be reused
/// under is the other half, and belongs to whoever keeps the cache.
#[must_use]
pub fn glyph_hint(shape: &Shape) -> Option<GlyphSource> {
    let source = shape.glyph?;
    let fill = shape.fill?;
    (shape.stroke.is_none() && fill.fill_rule == FillRule::NonZero && fill.anti_alias)
        .then_some(source)
}

/// A recorded frame: commands, and the clips they refer to.
///
/// Borrows from the [`stage_scene::Scene`] it was recorded from, which is the
/// honest lifetime — a backend executes within the frame that recorded it — and
/// is what keeps recording free of path copies.
#[derive(Clone, Debug, Default)]
pub struct RenderList<'a> {
    commands: Vec<RenderCommand<'a>>,
    clips: Vec<ClipShape<'a>>,
}

impl<'a> RenderList<'a> {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self { commands: Vec::new(), clips: Vec::new() }
    }

    /// Forgets everything recorded, keeping the allocation.
    pub fn clear(&mut self) {
        self.commands.clear();
        self.clips.clear();
    }

    /// The commands, in draw order.
    #[must_use]
    pub fn commands(&self) -> &[RenderCommand<'a>] {
        &self.commands
    }

    /// The interned clip chains, which [`ClipId`] indexes.
    #[must_use]
    pub fn clips(&self) -> &[ClipShape<'a>] {
        &self.clips
    }

    /// How many commands were recorded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Whether nothing was recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Makes room for at least `additional` more commands.
    pub fn reserve(&mut self, additional: usize) {
        self.commands.reserve(additional);
    }

    /// Appends a command.
    pub fn push(&mut self, command: RenderCommand<'a>) {
        self.commands.push(command);
    }

    /// A copy of the list that borrows nothing from the scene it was recorded
    /// from.
    ///
    /// Every shape, image handle and clip path is copied -- an [`Image`] is a
    /// handle to a texture rather than the pixels, so that copy is small. The cost
    /// is proportional to the geometry on the slide -- a few hundred kilobytes
    /// for a dense one -- and is what buys a frame loop the right to hand a
    /// frame to another thread and, if that thread never answers, walk away
    /// from it (`stage_runtime::guard`).
    #[must_use]
    pub fn to_owned(&self) -> RenderList<'static> {
        RenderList {
            commands: self.commands.iter().cloned().map(RenderCommand::into_owned).collect(),
            clips: self.clips.iter().cloned().map(ClipShape::into_owned).collect(),
        }
    }

    /// Interns a clip and returns its id.
    ///
    /// No deduplication: the recorder applies each scene clip once and passes
    /// the id down, so two entries are two different clips in the scene.
    pub fn push_clip(&mut self, shape: ClipShape<'a>) -> ClipId {
        let id = ClipId(u32::try_from(self.clips.len()).unwrap_or(u32::MAX));
        self.clips.push(shape);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{Abs, Color, Point, Size};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )
    }

    fn unit_path() -> Path {
        Path::rect(Rect::from_origin_size(
            Point::new(Abs::pt(0.0), Abs::pt(0.0)),
            Size::new(Abs::pt(1.0), Abs::pt(1.0)),
        ))
    }

    #[test]
    fn clip_ids_index_the_table() {
        let path = unit_path();
        let mut list = RenderList::new();
        let outer = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let inner = list.push_clip(ClipShape {
            parent: Some(outer),
            path: Held::Borrowed(&path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        assert_eq!(outer.index(), 0);
        assert_eq!(inner.index(), 1);
        assert_eq!(list.clips()[inner.index()].parent, Some(outer));
    }

    #[test]
    fn clearing_keeps_nothing_and_stays_usable() {
        let path = unit_path();
        let mut list = RenderList::new();
        list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let shape = Shape::filled(path.clone(), Paint::solid(Color::BLACK));
        list.push(RenderCommand::Shape {
            shape: Held::Borrowed(&shape),
            transform: Transform::IDENTITY,
            opacity: 1.0,
            clip: None,
        });
        assert_eq!(list.len(), 1);
        list.clear();
        assert!(list.is_empty());
        assert!(list.clips().is_empty());
        // And the ids restart, which is why a cleared list must not be mixed
        // with ids taken from it before.
        let id = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        assert_eq!(id.index(), 0);
    }

    #[test]
    fn a_rectangular_clip_chain_intersects_to_a_rectangle() {
        let outer = Path::rect(rect(0.0, 0.0, 100.0, 100.0));
        let inner = Path::rect(rect(20.0, 30.0, 100.0, 40.0));
        let mut list = RenderList::new();
        let a = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&outer),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let b = list.push_clip(ClipShape {
            parent: Some(a),
            path: Held::Borrowed(&inner),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let region = rectangular_clip(list.clips(), b, 0.1).expect("both are rectangles");
        assert_eq!(region.rect, rect(20.0, 30.0, 80.0, 40.0), "the intersection, not either one");
        assert_eq!(region.transform, Transform::IDENTITY);
    }

    #[test]
    fn a_rotated_clip_chain_keeps_its_orientation_rather_than_being_declined() {
        // What a camera does. Both clips are rectangles on the page and neither
        // is one on the screen, and the answer has to be the same region seen
        // from a different angle -- not `None`, which declines the commands
        // under it, and not the bounding box, which would keep ink the clip
        // removes.
        let outer = Path::rect(rect(0.0, 0.0, 100.0, 100.0));
        let inner = Path::rect(rect(20.0, 30.0, 100.0, 40.0));
        let camera = Transform::rotate(stage_core::Angle::deg(30.0));
        let mut list = RenderList::new();
        let a = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&outer),
            transform: camera,
            fill_rule: FillRule::NonZero,
        });
        let b = list.push_clip(ClipShape {
            parent: Some(a),
            path: Held::Borrowed(&inner),
            transform: camera,
            fill_rule: FillRule::NonZero,
        });
        let region = rectangular_clip(list.clips(), b, 0.1).expect("rectangles, merely turned");
        assert_eq!(region.rect, rect(20.0, 30.0, 80.0, 40.0), "the same intersection");
        assert_eq!(region.transform, camera, "carried, not baked in");

        // And the corners really are turned, so nothing downstream can treat
        // this as axis-aligned by accident.
        let corners = region.corners();
        assert!(
            corners.iter().any(|p| (p.y.to_pt() - corners[0].y.to_pt()).abs() > 1.0),
            "a rotated quad has no two corners sharing a row: {corners:?}"
        );

        // Containment still answers in device space, where the caller asks.
        let inside = Transform::rotate(stage_core::Angle::deg(30.0))
            .apply_rect(rect(30.0, 40.0, 20.0, 10.0));
        assert!(region.contains(inside), "a shape well inside the clip is untouched by it");
        assert!(
            !region.contains(
                Transform::rotate(stage_core::Angle::deg(30.0))
                    .apply_rect(rect(0.0, 0.0, 200.0, 200.0))
            ),
            "a shape larger than the clip is cut by it"
        );
    }

    #[test]
    fn a_path_inside_a_rectangle_keeps_both() {
        // The chain a deck writes when it clips a figure to a rounded shape
        // inside a group that is already clipped. The plan must carry the path
        // *and* the rectangle -- drop either and the clip stops cutting what it
        // was asked to -- and must not call the pair a rectangle.
        let outer = Path::rect(rect(10.0, 20.0, 100.0, 60.0));
        let inner = Path::ellipse(
            Point::new(Abs::pt(80.0), Abs::pt(60.0)),
            Size::new(Abs::pt(70.0), Abs::pt(55.0)),
        );
        let mut list = RenderList::new();
        let a = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&outer),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let b = list.push_clip(ClipShape {
            parent: Some(a),
            path: Held::Borrowed(&inner),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let plan = clip_plan(list.clips(), b, 0.1).expect("one path and one rectangle");
        assert!(plan.rect.is_none(), "an ellipse in the chain means it is not a rectangle");
        let shapes: Vec<_> = plan.shapes().collect();
        assert_eq!(shapes.len(), 2, "both clips, innermost first");
        assert!(std::ptr::eq(&*shapes[0].path, &inner));
        assert!(std::ptr::eq(&*shapes[1].path, &outer));
        assert!(
            !plan.cuts_nothing(rect(40.0, 40.0, 2.0, 2.0)),
            "a path's bounds containing a shape proves nothing about the path"
        );
    }

    #[test]
    fn two_paths_in_one_chain_are_a_plan_like_any_other() {
        // This used to answer `None`, on the grounds that two paths need their
        // intersection and that is a much larger problem. It is -- as geometry.
        // A backend does not need the geometry: it takes each clip's outside
        // away in turn. Refusing meant a rounded box inside a rounded box was a
        // frame the GPU never presented.
        let a_path = Path::ellipse(
            Point::new(Abs::pt(40.0), Abs::pt(40.0)),
            Size::new(Abs::pt(30.0), Abs::pt(20.0)),
        );
        let b_path = Path::ellipse(
            Point::new(Abs::pt(70.0), Abs::pt(50.0)),
            Size::new(Abs::pt(30.0), Abs::pt(20.0)),
        );
        let mut list = RenderList::new();
        let a = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&a_path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let b = list.push_clip(ClipShape {
            parent: Some(a),
            path: Held::Borrowed(&b_path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let plan = clip_plan(list.clips(), b, 0.1).expect("two paths are still a chain");
        assert!(plan.rect.is_none());
        assert_eq!(plan.shapes().count(), 2);
    }

    #[test]
    fn two_rectangles_at_different_angles_are_a_plan_and_not_a_rectangle() {
        // A clipped box turned fifteen degrees inside a pane. Each is a
        // rectangle and together they are a hexagon or so, which no single
        // rotated rectangle describes -- so `rect` must say nothing, and the
        // plan must still exist. It used to be `None`: the second rectangle
        // failed the "axis-aligned in the first one's space" test and took the
        // whole plan with it through a `?`.
        let pane = Path::rect(rect(0.0, 0.0, 100.0, 100.0));
        let turned = Path::rect(rect(20.0, 30.0, 60.0, 40.0));
        let mut list = RenderList::new();
        let a = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&pane),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        let b = list.push_clip(ClipShape {
            parent: Some(a),
            path: Held::Borrowed(&turned),
            transform: Transform::rotate(stage_core::Angle::deg(15.0)),
            fill_rule: FillRule::NonZero,
        });
        let plan = clip_plan(list.clips(), b, 0.1).expect("two rectangles are a chain");
        assert!(plan.rect.is_none(), "their intersection is not a rectangle");
        assert_eq!(plan.shapes().count(), 2);
    }

    #[test]
    fn a_chain_that_names_a_clip_that_is_not_there_has_no_plan() {
        // The one refusal left, and it is about the list rather than about what
        // a backend can draw.
        let path = unit_path();
        let clips = [ClipShape {
            parent: Some(ClipId(7)),
            path: Held::Borrowed(&path),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        }];
        assert!(clip_plan(&clips, ClipId(0), 0.1).is_none());
        assert!(clip_plan(&clips, ClipId(3), 0.1).is_none());
    }

    #[test]
    fn a_clip_that_is_not_a_rectangle_has_no_rectangle() {
        // The case that makes this sound. A star's *bounds* are not what it
        // cuts to, so answering with them would keep ink the clip removes.
        let star = Path::ellipse(
            Point::new(Abs::pt(50.0), Abs::pt(50.0)),
            Size::new(Abs::pt(40.0), Abs::pt(40.0)),
        );
        let mut list = RenderList::new();
        let id = list.push_clip(ClipShape {
            parent: None,
            path: Held::Borrowed(&star),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        assert_eq!(rectangular_clip(list.clips(), id, 0.1), None);

        // And one rectangle in a chain with it is not enough.
        let box_ = Path::rect(rect(0.0, 0.0, 100.0, 100.0));
        let nested = list.push_clip(ClipShape {
            parent: Some(id),
            path: Held::Borrowed(&box_),
            transform: Transform::IDENTITY,
            fill_rule: FillRule::NonZero,
        });
        assert_eq!(rectangular_clip(list.clips(), nested, 0.1), None);
    }

    #[test]
    fn device_bounds_contain_a_stroke_as_well_as_its_outline() {
        // A stroke straddles its path, so bounds taken from the path alone
        // would call a shape safely inside a clip that in fact cuts its edge.
        let path = Path::rect(rect(10.0, 10.0, 20.0, 20.0));
        let mut shape = Shape::filled(path, Paint::solid(Color::BLACK));
        let bare = RenderCommand::Shape {
            shape: Held::Borrowed(&shape),
            transform: Transform::IDENTITY,
            opacity: 1.0,
            clip: None,
        }
        .device_bounds()
        .expect("a shape has bounds");

        shape.stroke = Some(stage_scene::StrokeStyle {
            stroke: Stroke::new(Abs::pt(8.0)),
            paint: Paint::solid(Color::BLACK),
        });
        let stroked = RenderCommand::Shape {
            shape: Held::Borrowed(&shape),
            transform: Transform::IDENTITY,
            opacity: 1.0,
            clip: None,
        }
        .device_bounds()
        .expect("a shape has bounds");

        assert!(stroked.min.x < bare.min.x, "the stroke reaches further: {stroked:?}");
        assert!(stroked.max.y > bare.max.y);
    }
}
