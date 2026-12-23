//! The retained scene graph (AGENTS.md §16).
//!
//! This is the central architectural object. Source compiles into it, the
//! renderer consumes it, PDF export consumes it, the camera targets objects in
//! it, animation mutates it, and live data updates it in place. Nothing here
//! knows about pixels, GPUs or files.
//!
//! # Storage: an arena, not a pointer tree
//!
//! Nodes live in one `Vec` and refer to each other by [`NodeId`]. That is worth
//! stating because the obvious alternative — `Rc<RefCell<Node>>` — is worse in
//! every way that matters here: traversal fights the borrow checker, a cycle
//! leaks silently, and §41's inspection tooling cannot cheaply walk upward from
//! a node to its ancestors. An arena makes parent links free, keeps traversal
//! cache-friendly, and makes the whole scene trivially serialisable for
//! debugging.
//!
//! # Two kinds of identity
//!
//! [`NodeId`] is a handle valid within one compilation. [`Name`] is what the
//! author wrote — `<residual>` — and survives recompilation, which is what
//! makes §24's `update(<curve>, data)` and §19's `camera.zoom_to(<figure>)`
//! meaningful after a source edit. §17 warns against relying on array indices
//! for identity; a `NodeId` *is* derived from a slot, which is exactly why
//! `Name` exists alongside it and why anything outward-facing uses the name.
//!
//! # Z-order
//!
//! Children are drawn in insertion order, and insertion order is source order.
//! §12 is explicit that ordering must not be inferred from node type, so
//! nothing here sorts or reorders — the only way to change what covers what is
//! to change the source.

#![forbid(unsafe_code)]

use stage_core::{
    Abs, Color, FillRule, Link, Name, NodeId, Origin, Paint, Path, PlaneMap, Point, Rect,
    ResourceId, Size, Span, Stroke, Transform,
};
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU32, Ordering};

/// Distinguishes scenes, so a handle from one cannot address a node in another.
static NEXT_SCENE_TAG: AtomicU32 = AtomicU32::new(1);

pub mod inspect;
pub mod resources;

pub use resources::{ResourceEntry, Resources};

/// A drawable shape: geometry plus how it is painted.
///
/// Fill and stroke are both optional and both may be present, because SVG
/// shapes routinely specify both — the pie-chart assets fill *and* stroke every
/// slice (ADR-0007). Fill is drawn first, then stroke, which is the order SVG
/// and PDF both define.
#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    /// The geometry, in the node's local coordinates.
    pub path: Path,
    /// How to fill it, if at all.
    pub fill: Option<Paint>,
    /// How to stroke it, if at all.
    pub stroke: Option<StrokeStyle>,
    /// Which glyph this outline is, when it is one.
    ///
    /// Text lowers to ordinary filled paths -- §63 requires outlines in the
    /// scene rather than pixels -- which leaves the renderer unable to tell a
    /// letter from a rectangle. This says. It is *advisory*: dropping it costs
    /// speed and changes nothing about what is drawn.
    pub glyph: Option<GlyphSource>,
}

/// Which glyph of which font an outline came from.
///
/// Two small integers and no font machinery, so the scene stays independent of
/// the text engine. `font` is whatever id the producer assigns; the only
/// requirement is that two different fonts never share one within a scene, or a
/// cache keyed on this will serve one font's outline for another's.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct GlyphSource {
    /// Producer-assigned font identity.
    pub font: u64,
    /// Glyph index within that font.
    pub glyph: u16,
}

impl Shape {
    /// A filled shape.
    pub fn filled(path: Path, paint: Paint) -> Self {
        Self { path, fill: Some(paint), stroke: None, glyph: None }
    }

    /// A stroked shape.
    pub fn stroked(path: Path, stroke: Stroke, paint: Paint) -> Self {
        Self { path, fill: None, stroke: Some(StrokeStyle { stroke, paint }), glyph: None }
    }

    /// Records which glyph this outline is.
    ///
    /// Only worth setting on a shape that is exactly one glyph's outline, drawn
    /// as a plain fill. A renderer may use it to reuse a rasterization across
    /// frames; anything else about the shape must remain true without it.
    #[must_use]
    pub fn from_glyph(mut self, font: u64, glyph: u16) -> Self {
        self.glyph = Some(GlyphSource { font, glyph });
        self
    }

    /// Adds a stroke to a shape.
    #[must_use]
    pub fn with_stroke(mut self, stroke: Stroke, paint: Paint) -> Self {
        self.stroke = Some(StrokeStyle { stroke, paint });
        self
    }
}

/// A stroke and the paint it is drawn with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct StrokeStyle {
    /// Width, joins, caps and miter limit.
    pub stroke: Stroke,
    /// The stroke colour.
    pub paint: Paint,
}

/// A raster image placed in the scene.
///
/// Holds a [`ResourceId`], never pixels. The renderer resolves it against its
/// own texture cache; the scene stays usable without a GPU (§64).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Image {
    /// Which asset to draw.
    pub resource: ResourceId,
    /// The destination size in logical units.
    ///
    /// Layout computes this from the authored width or height and the image's
    /// intrinsic aspect ratio; by the time it reaches the scene the decision is
    /// already made, so rendering never needs to know the file's dimensions.
    pub size: Size,
    /// The region of the source to draw, in **source pixels**.
    ///
    /// `None` draws the whole image. Pixels rather than a fraction because a
    /// crop is authored against what the image actually contains, and a
    /// fractional crop would silently shift if the asset were re-exported at a
    /// different resolution.
    pub crop: Option<Rect>,
}

impl Image {
    /// An image drawn whole at the given size.
    pub fn new(resource: ResourceId, size: Size) -> Self {
        Self { resource, size, crop: None }
    }

    /// Restricts the drawn region to a rectangle of the source, in pixels.
    #[must_use]
    pub fn with_crop(mut self, crop: Rect) -> Self {
        self.crop = Some(crop);
        self
    }
}

/// What a node actually is.
///
/// Text, math and video variants join this as their phases land; the hierarchy
/// machinery around them is complete already, which is the point of building
/// the scene graph before its contents.
#[derive(Clone, PartialEq, Debug)]
pub enum NodeKind {
    /// A container. Carries no geometry of its own.
    Group,
    /// A drawable shape.
    Shape(Shape),
    /// A raster image.
    Image(Image),
    /// A video, drawn from whatever its decoder last produced (§26).
    ///
    /// Its own kind rather than an image with a note attached, because §26 asks
    /// the scene to *contain* a video: an inspector should be able to say what
    /// a node is, and PDF export has to know that what it is writing is one
    /// frame of something moving (§27). What it draws is a texture either way,
    /// which is why the two carry the same fields.
    Video(Image),
}

impl NodeKind {
    /// A short label for diagnostics and the inspector.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Shape(_) => "shape",
            Self::Image(_) => "image",
            Self::Video(_) => "video",
        }
    }
}

/// What a group of glyph outlines says.
///
/// §16 lists "semantic metadata where applicable" among a node's properties,
/// and this is the case it was written for. A run of text reaches the scene as
/// filled outlines, because that is what a rasterizer draws and what makes the
/// live renderer need no fonts at all. But an outline has forgotten that it was
/// a letter, and two consumers care: PDF export, which can write a *searchable*
/// page only if it knows the glyphs and the font (ADR-0008), and an eventual
/// glyph atlas, which needs glyph identity to cache anything.
///
/// So the geometry stays where it is and the meaning is recorded beside it. A
/// consumer that wants the shapes descends into the children and never notices;
/// one that wants the text reads this and skips them.
#[derive(Clone, PartialEq, Debug)]
pub struct TextRun {
    /// The characters, in reading order.
    ///
    /// What a reader selects and what a search matches. Kept as well as the
    /// glyphs because the mapping from one to the other is not invertible:
    /// ligatures and marks mean a glyph is not a character.
    pub text: String,
    /// Which font drew them, as an index into the font chain the scene was laid
    /// out with.
    ///
    /// An index rather than a [`ResourceId`] because the chain is what layout
    /// was handed and what a shaped run already reports. Anyone holding the same
    /// chain — the runtime does, and rebuilds it identically for export —
    /// resolves it to the same file.
    pub font: u16,
    /// The size the glyphs are drawn at, in points.
    pub size: f64,
    /// What colour they are.
    pub fill: Color,
    /// Each glyph, in order.
    pub glyphs: Vec<PlacedGlyph>,
}

/// One glyph of a [`TextRun`].
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct PlacedGlyph {
    /// The glyph in its font.
    pub glyph: u16,
    /// How far along the baseline it sits, in points from the run's origin.
    pub x: f64,
    /// Where in [`TextRun::text`] it came from, as a byte offset.
    ///
    /// What makes a selection map back to characters. Several glyphs may share
    /// a cluster, and a cluster may produce several glyphs.
    pub cluster: u32,
}

/// Which end of an axis a placement anchored to.
///
/// Deliberately not `stage_doc`'s `HAlign`/`VAlign`: the scene sits below the
/// document model and cannot see it. Naming the *sides* rather than the
/// alignments keeps this crate honest, and whatever reads it back has the
/// vocabulary to say `Top + Left` in the words an author actually types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    /// Left, or top.
    Start,
    /// Centre, or horizon.
    Middle,
    /// Right, or bottom.
    End,
}

/// A window onto its contents, with a view of its own (§19b).
///
/// Marks the node that *is* the window: it carries the clip, and its single
/// child carries the view transform the runtime drives. Two nodes rather than
/// one because a clip is expressed in the node's own coordinates, so a clip and
/// a moving view on the same node would move together — and a window whose
/// frame slides about when you zoom is not a window.
///
/// The name is on the node itself, like any other named object, so a pane is
/// findable, framable by the camera and addressable from a step without any of
/// them being taught what a pane is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pane {
    /// The window's size, in its own coordinates. Its origin is its top-left.
    pub size: Size,
}

/// A plot, as the runtime needs to see it (§25): where its data is drawn, and
/// what part of the data that is.
///
/// Marks the node that *is* the plot. Layout writes it whenever it draws one,
/// so it always describes what is on screen — which is what lets a wheel notch
/// be turned into "these values, under the pointer" without anything outside
/// layout knowing how a plot is put together, and lets a zoomed plot be zoomed
/// again from where it is rather than from where the deck left it.
///
/// Plain numbers rather than the document's own range and scale types, because
/// a scene does not depend on the document model (§29) and this is only a
/// record of what was drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plotted {
    /// The whole plot, tick labels and titles included, in the node's own
    /// coordinates.
    pub frame: Rect,
    /// The part of it the data is drawn in.
    pub area: Rect,
    /// The values at the left and right of the area. Left first, so a reversed
    /// axis has the larger one first.
    pub x: (f64, f64),
    /// The values at the bottom and top of the area. Bottom first.
    pub y: (f64, f64),
    /// Whether each axis is logarithmic, across and then up.
    pub log: (bool, bool),
    /// The ranges the deck gave it, across and then up: where it goes back to.
    pub home: ((f64, f64), (f64, f64)),
    /// Whether the presenter's hand is kept off it.
    pub fixed: bool,
}

impl Plotted {
    /// A plot that drew nothing: no data yet, or no room.
    ///
    /// Still marked, because "is this a plot?" has to have the same answer
    /// before its solver has spoken as after — a step that names it is not
    /// naming something that is not a plot.
    pub fn nothing(frame: Rect, fixed: bool) -> Self {
        Self {
            frame,
            area: Rect::ZERO,
            x: (0.0, 0.0),
            y: (0.0, 0.0),
            log: (false, false),
            home: ((0.0, 0.0), (0.0, 0.0)),
            fixed,
        }
    }

    /// Whether there is anything on it to look into.
    pub fn is_drawn(&self) -> bool {
        self.area.width() > Abs::ZERO && self.area.height() > Abs::ZERO
    }
}

/// A stack of co-registered layers with a mix over them (§19c).
///
/// Marks the node that *is* the blend. Its children, in order, are the layers:
/// one group each, bottom first, all laid out at the same origin. Nothing here
/// records the mix — the mix *is* the layers' visibility and opacity, which are
/// properties the renderer already reads, so a blend needs no second copy of
/// its own state and cannot have one that disagrees.
///
/// The name is on the node itself, like any other named object, so a blend is
/// findable, framable by the camera and addressable from a step without any of
/// them being taught what a blend is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Blend {
    /// What the deck called each layer, in the order they are drawn.
    ///
    /// Plain strings rather than [`Name`]s, and deliberately not in the scene's
    /// name table: a layer name is local to its blend, so two blends on one
    /// slide may each hold a `gravity` without one unnaming the other.
    pub layers: Vec<String>,
}

impl Blend {
    /// Which layer a name refers to.
    pub fn position(&self, name: &str) -> Option<usize> {
        self.layers.iter().position(|layer| layer == name)
    }
}

/// A size an author *stated*, as opposed to one that fell out of layout.
///
/// The distinction the overlay could not draw. A box reports whatever size it
/// ended up, and "6.20 x 4.10 in" says nothing about whether either number is
/// in the deck: a figure given `.width(inches(6.2))` has a width somebody can
/// change, and one that fits its contents has no width in the source at all.
/// Editing the first is a number; editing the second is a different question.
///
/// Either axis may be stated on its own, which is the usual case for a figure:
/// a width, and a height that follows from the aspect ratio.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sizing {
    /// The width the deck asked for, resolved to an absolute length.
    pub width: Option<Abs>,
    /// The height it asked for.
    pub height: Option<Abs>,
}

/// Where a placement was anchored, and how far from it its content sits.
///
/// The arithmetic an author *wrote*. `place(Top + Left).at(inches(1.0),
/// inches(2.6))` anchors at the frame's top-left corner and offsets an inch
/// across and 2.6 down; layout adds the two together and would otherwise throw
/// both away. But the sum is not what anybody typed, and a tool that shows you
/// where a thing is should show you the arithmetic you meant rather than its
/// answer (§41, §66).
///
/// Either offset may be negative: one measured from a right or bottom anchor is
/// measured inward.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placement {
    /// The point the offset is measured from, in the node's own parent's
    /// coordinates.
    pub anchor: Point,
    /// How far from it, across and down.
    pub offset: (Abs, Abs),
    /// Which sides the anchor was taken from, horizontally then vertically.
    ///
    /// The anchor *point* is derived from these and from how big the content
    /// turned out to be, so the point alone cannot be turned back into the
    /// expression that produced it: an anchor at (7.1, 0) could be a right
    /// anchor, or a left one with a 7.1-inch offset. Keeping the sides is what
    /// lets a tool show an author the line they wrote rather than a line that
    /// merely lands in the same place.
    pub from: (Side, Side),
}

/// One node of the scene graph.
#[derive(Clone, PartialEq, Debug)]
pub struct Node {
    /// Handle, valid within this scene.
    pub id: NodeId,
    /// The containing node, or `None` for a root.
    pub parent: Option<NodeId>,
    /// Children in draw order.
    pub children: Vec<NodeId>,
    /// What this node is.
    pub kind: NodeKind,
    /// Placement relative to the parent's coordinate system.
    pub transform: Transform,
    /// Opacity applied to this node and its subtree, 0..=1.
    pub opacity: f32,
    /// Whether this node and its subtree are drawn at all.
    pub visible: bool,
    /// The author's label, if any.
    pub name: Option<Name>,
    /// Which line of the deck wrote this, if the builders were used (§66).
    ///
    /// `Span` was the mechanism for this and is byte offsets into a parsed
    /// file. Nothing parses a deck — it is a Rust program — so no span was ever
    /// set on a node, and the mapping §66 asks for was a dead wire. This is the
    /// live one: `#[track_caller]` on `place` and `tag`.
    pub origin: Option<Origin>,
    /// A size the deck stated for this node, if it stated one.
    ///
    /// Boxed with the same reasoning as `placement`: almost no node has one.
    pub sizing: Option<Box<Sizing>>,
    /// Where a placement anchored this node, if a placement did.
    ///
    /// Boxed because almost no node is a placement, and a field every node pays
    /// for should be one word.
    pub placement: Option<Box<Placement>>,
    /// Where this node leads when it is clicked (§13).
    ///
    /// A field rather than a specially-formatted [`Name`]. It was a name —
    /// `link:https://example` — and that could never work, because a `Name` is
    /// restricted to letters, digits, `-` and `_` so that names stay usable as
    /// identifiers in source syntax and in the IPC protocol. `Name::new`
    /// returned `None` for every URL ever written, the link was silently not
    /// set, and no link in any deck was clickable.
    ///
    /// It also belongs here on its own merits: PDF export writes links as
    /// rectangular annotations over a region (§56), which is a property of the
    /// region rather than a name for it.
    ///
    /// A [`Link`], so it can lead within the deck as well as out of it -- to
    /// the slide carrying a name -- without that being spelled as a string
    /// either. Boxed for the reason `placement` is: almost no node has one.
    pub link: Option<Box<Link>>,
    /// How many times this arena slot has been used.
    ///
    /// Part of the handle, so a handle to a node that has been removed is
    /// refused rather than addressing whatever took its place.
    generation: u16,
    /// A region this node and its subtree are confined to, in the node's own
    /// coordinates.
    ///
    /// §10 lists a clipping region among the primitives, and ADR-0007 sets the
    /// shape of it: `TernaryArrow.svg` nests `clipPath` five levels deep, so
    /// clips have to *compose* down the tree rather than replace one another.
    /// Keeping the region here rather than in a node kind of its own is what
    /// makes that free — a clip is a property of a subtree, like opacity, and
    /// composing properties is what the tree walk already does.
    ///
    /// In the node's own coordinates, so a clipped group can be moved or scaled
    /// and take its clip with it.
    pub clip: Option<Path>,
    /// Which side of [`Node::clip`] is inside.
    ///
    /// SVG's `clip-rule` is a real distinction rather than a formality: a
    /// `clipPath` holding two same-wound circles is a disc under the non-zero
    /// rule and a ring under the even-odd one, and the renderer used to
    /// hard-code non-zero and clip to the wrong region with no diagnostic.
    /// Meaningless when `clip` is `None`, and left at the SVG and PostScript
    /// default so that everything that never sets it behaves as before.
    pub clip_rule: FillRule,
    /// What this node's subtree says, when it is a run of text.
    ///
    /// Boxed, because a `TextRun` is four times the size of everything else on
    /// a node put together and the overwhelming majority of nodes are not text.
    pub text: Option<Box<TextRun>>,
    /// Whether this node is a window with a view of its own (§19b).
    ///
    /// Boxed for the same reason as the rest: a deck has a handful of panes at
    /// most, and every node would otherwise pay for the field.
    pub pane: Option<Box<Pane>>,
    /// Whether this node is a plot, and what it is showing (§25).
    ///
    /// Boxed, and absent on all but a handful of nodes, like the rest.
    pub plot: Option<Box<Plotted>>,
    /// Whether this node is a stack of co-registered layers (§19c).
    ///
    /// Boxed, and absent on all but a handful of nodes, like the rest.
    pub blend: Option<Box<Blend>>,
    /// The correspondence between this node's own coordinates and a named
    /// plane, when a figure declared one (§19b).
    ///
    /// Boxed, and absent on essentially every node: a figure is a picture
    /// unless a deck says otherwise. Recorded here rather than derived on
    /// demand because the map depends on the size the figure *ended up*, which
    /// only layout knows, and because §16 already calls this kind of thing
    /// semantic metadata that travels with the node.
    pub plane: Option<Box<PlaneMap>>,
    /// Where in the source this came from (§66).
    pub span: Span,
}

impl Node {
    /// Whether the node contributes nothing visible.
    ///
    /// Checked before descending, since an invisible group's children are
    /// invisible however they are configured.
    pub fn is_hidden(&self) -> bool {
        !self.visible || self.opacity <= 0.0
    }
}

/// A retained scene.
#[derive(Clone, Debug)]
pub struct Scene {
    /// Identifies this scene inside every handle it mints.
    tag: u32,
    nodes: Vec<Node>,
    names: HashMap<Name, NodeId>,
    roots: Vec<NodeId>,
    /// Arena slots whose nodes have been removed and can be used again.
    ///
    /// Live data (§24) replaces a region's contents as often as a solver
    /// produces them. Without reuse a talk that updates a readout ten times a
    /// second would accumulate a few hundred thousand dead nodes, so the slots
    /// come back — and a generation counter in the handle is what keeps a stale
    /// one from silently addressing whatever moved in.
    free: Vec<usize>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    /// Creates an empty scene.
    pub fn new() -> Self {
        Self {
            tag: NEXT_SCENE_TAG.fetch_add(1, Ordering::Relaxed),
            nodes: Vec::new(),
            names: HashMap::new(),
            roots: Vec::new(),
            free: Vec::new(),
        }
    }

    /// Turns a handle into an arena slot, or `None` if it is not ours.
    ///
    /// The tag check is not paranoia. Without it, a handle minted by a
    /// different scene silently addresses whatever node happens to sit at the
    /// same slot here — and returns a plausible node rather than an error, so
    /// the mistake surfaces as wrong output much later. Handles carry their
    /// scene in the high 32 bits precisely so this is catchable.
    fn slot(&self, id: NodeId) -> Option<usize> {
        let raw = id.get();
        if ((raw >> 48) as u16) != (self.tag as u16) {
            return None;
        }
        let index = ((raw & 0xFFFF_FFFF) as usize).checked_sub(1)?;
        // A handle to a slot that has since been reused addresses a node that
        // no longer exists. Refusing it is the whole reason the generation is
        // in the handle.
        let generation = ((raw >> 32) & 0xFFFF) as u16;
        if self.nodes.get(index)?.generation != generation {
            return None;
        }
        Some(index)
    }

    /// Turns an arena slot into a handle.
    fn handle(&self, slot: usize) -> NodeId {
        // Scene tag, then the slot's generation, then slot + 1:
        //
        //     63    48 47      32 31          0
        //     [  tag  ][ generation ][ slot + 1 ]
        //
        // The tag catches a handle minted by a different scene; the generation
        // catches one minted before this slot was reused. Sixteen bits of tag
        // is a one-in-65536 chance of accepting a foreign handle whose slot also
        // matches, which is worth the sixteen bits the generation needs.
        //
        // Identity that survives *recompilation* is `Name`'s job (§17); this is
        // only about handles within one scene's lifetime.
        let generation = u64::from(self.nodes.get(slot).map_or(0, |node| node.generation));
        let raw = (u64::from(self.tag as u16) << 48) | (generation << 32) | (slot as u64 + 1);
        NodeId::from_raw(NonZeroU64::new(raw).expect("slot + 1 is non-zero"))
    }

    /// The scene-local number of a node, or `None` if the handle is not ours.
    ///
    /// A [`NodeId`] carries its scene in the high bits, so printing one raw
    /// gives an unreadable eleven-digit number. Diagnostics and the inspector
    /// use this instead.
    pub fn local_index(&self, id: NodeId) -> Option<u32> {
        self.slot(id).map(|slot| slot as u32 + 1)
    }

    /// How many nodes the scene contains.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the scene has no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The root nodes, in draw order.
    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    /// Borrows a node.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.slot(id).and_then(|i| self.nodes.get(i))
    }

    /// Mutably borrows a node.
    ///
    /// The entry point for §24's live updates and §21's animation: changing a
    /// transform, an opacity or a paint does not rebuild anything.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.slot(id).and_then(|i| self.nodes.get_mut(i))
    }

    /// Every node, in arena order.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Adds a node under `parent`, or as a root when `parent` is `None`.
    pub fn add(&mut self, parent: Option<NodeId>, kind: NodeKind) -> NodeId {
        // A slot that has been given back is reused, with its generation bumped
        // so that a handle minted before it was removed no longer matches.
        let slot = match self.free.pop() {
            // The generation was bumped when the slot was given back, so a
            // handle to the node that was there is already refused — including
            // in the window before anything moves in.
            Some(slot) => slot,
            None => {
                self.nodes.push(Node {
                    id: NodeId::from_raw(NonZeroU64::new(1).expect("non-zero")),
                    parent: None,
                    children: Vec::new(),
                    kind: NodeKind::Group,
                    transform: Transform::IDENTITY,
                    opacity: 1.0,
                    visible: true,
                    name: None,
                    origin: None,
                    sizing: None,
                    placement: None,
                    link: None,
                    clip: None,
                    clip_rule: FillRule::NonZero,
                    pane: None,
                    plot: None,
                    blend: None,
                    plane: None,
                    text: None,
                    generation: 0,
                    span: Span::DETACHED,
                });
                self.nodes.len() - 1
            }
        };

        let id = self.handle(slot);
        self.nodes[slot] = Node {
            id,
            parent,
            children: Vec::new(),
            kind,
            transform: Transform::IDENTITY,
            opacity: 1.0,
            visible: true,
            name: None,
            origin: None,
            sizing: None,
            placement: None,
            link: None,
            clip: None,
            clip_rule: FillRule::NonZero,
            pane: None,
            plot: None,
            blend: None,
            plane: None,
            text: None,
            generation: self.nodes[slot].generation,
            span: Span::DETACHED,
        };
        // A parent from another scene would otherwise attach the node to an
        // unrelated one. Falling back to a root keeps the scene well-formed
        // rather than quietly corrupt.
        let attached = match parent {
            Some(parent) => match self.slot(parent) {
                Some(index) => {
                    self.nodes[index].children.push(id);
                    true
                }
                None => false,
            },
            None => false,
        };
        if !attached {
            // And the node has to *say* it is a root, not merely be drawn as
            // one. Leaving the unusable handle on `parent` made every walk
            // upward — `is_drawn`, `ancestors`, `world_transform` — reach a
            // node that does not exist: `is_drawn` answered false about
            // something the renderer was drawing, so a link on it was visible
            // and not clickable.
            self.nodes[slot].parent = None;
            self.roots.push(id);
        }
        id
    }

    /// Adds a group.
    pub fn add_group(&mut self, parent: Option<NodeId>) -> NodeId {
        self.add(parent, NodeKind::Group)
    }

    /// Adds a shape.
    pub fn add_shape(&mut self, parent: Option<NodeId>, shape: Shape) -> NodeId {
        self.add(parent, NodeKind::Shape(shape))
    }

    /// Adds an image.
    pub fn add_image(&mut self, parent: Option<NodeId>, image: Image) -> NodeId {
        self.add(parent, NodeKind::Image(image))
    }

    /// Adds a video.
    pub fn add_video(&mut self, parent: Option<NodeId>, video: Image) -> NodeId {
        self.add(parent, NodeKind::Video(video))
    }

    /// Removes a node's children and gives their slots back.
    ///
    /// For live data (§24): a region whose value changes is emptied and set
    /// again, and without this a talk that updates a readout ten times a second
    /// would accumulate a few hundred thousand dead nodes.
    ///
    /// Every removed node is reset to something inert — no name, no link, not
    /// drawn, no parent — so that a scan over the whole arena, of which there
    /// are several, sees nothing rather than a ghost.
    pub fn clear_children(&mut self, id: NodeId) {
        let Some(slot) = self.slot(id) else { return };
        let children = std::mem::take(&mut self.nodes[slot].children);
        let mut stack = children;
        while let Some(child) = stack.pop() {
            let Some(index) = self.slot(child) else { continue };
            stack.extend(std::mem::take(&mut self.nodes[index].children));
            if let Some(name) = self.nodes[index].name.take() {
                self.names.remove(&name);
            }
            let node = &mut self.nodes[index];
            // Bumped here rather than on reuse, so that "removed" and "invalid"
            // are the same moment: a handle to a node that is gone must be
            // refused whether or not anything has taken its slot yet.
            node.generation = node.generation.wrapping_add(1);
            node.parent = None;
            node.kind = NodeKind::Group;
            node.transform = Transform::IDENTITY;
            node.opacity = 1.0;
            node.visible = false;
            node.link = None;
            node.clip = None;
            node.clip_rule = FillRule::NonZero;
            node.text = None;
            // Every field, not the handful somebody remembered. A scan over
            // `nodes()` — the pane router, the plane index, the inspector —
            // reads these directly and would otherwise see a removed figure's
            // plane and match a live one to it. The list is the one
            // `Scene::add` writes, so a new field is caught by the two going
            // out of step.
            node.pane = None;
            node.plot = None;
            node.blend = None;
            node.plane = None;
            node.placement = None;
            node.sizing = None;
            node.origin = None;
            node.span = Span::DETACHED;
            self.free.push(index);
        }
    }

    /// Records what a node's subtree says, when it is a run of text.
    ///
    /// See [`TextRun`]: the geometry is unchanged and this is read only by a
    /// consumer that wants the text rather than the shapes.
    pub fn set_text(&mut self, id: NodeId, run: TextRun) {
        if let Some(node) = self.get_mut(id) {
            node.text = Some(Box::new(run));
        }
    }

    /// Confines a node and its subtree to a region (§10).
    ///
    /// The path is in the node's own coordinates. A clip already in force
    /// further up the tree still applies: the two intersect.
    pub fn set_clip(&mut self, id: NodeId, clip: Path) {
        self.set_clip_with_rule(id, clip, FillRule::NonZero);
    }

    /// Confines a node and its subtree to a region, saying which side is inside.
    ///
    /// SVG's `clip-rule`. Separate from [`Scene::set_clip`] rather than an extra
    /// argument on it, because the overwhelming majority of clips are a
    /// rectangle, for which the two rules agree.
    pub fn set_clip_with_rule(&mut self, id: NodeId, clip: Path, rule: FillRule) {
        if let Some(node) = self.get_mut(id) {
            node.clip = Some(clip);
            node.clip_rule = rule;
        }
    }

    /// Gives a shape node its geometry, replacing whatever it had.
    ///
    /// Does nothing for a node that is not a shape, which is the honest answer:
    /// a group has no geometry to replace.
    ///
    /// # Why a shape can be made before it is known
    ///
    /// Draw order is source order (§12), so a box's border has to be added
    /// *before* the body it sits under — and a box that fits its contents does
    /// not know how big it is until the body has been laid out. Without this,
    /// the only way round is to lay the body out twice: once to measure and
    /// once to draw. That is what layout used to do, and it made the cost of
    /// nested boxes grow about fourfold per level.
    ///
    /// So the border is added empty, the body is laid out, and the border is
    /// given its rectangle afterwards. §24's live updates want the same
    /// primitive for the same reason: a node's data can change without the
    /// tree around it being rebuilt.
    pub fn set_shape(&mut self, id: NodeId, shape: Shape) {
        if let Some(node) = self.get_mut(id)
            && matches!(node.kind, NodeKind::Shape(_))
        {
            node.kind = NodeKind::Shape(shape);
        }
    }

    /// Moves a node, and everything under it, to a different parent.
    ///
    /// Returns whether it moved. Refuses to make a node its own ancestor, which
    /// would build a cycle that every traversal in this crate would then walk
    /// forever.
    ///
    /// # Why a node might need to move after it is drawn
    ///
    /// Because its size can decide where it goes. An inline box has to be laid
    /// out to be measured, and a box that turns out not to fit the line it was
    /// started on belongs on the next one — so it is drawn under the line it
    /// was begun on and moved when that turns out to be wrong. The alternative
    /// is to lay it out twice, which is what made nested boxes cost
    /// exponentially.
    ///
    /// Draw order within the new parent is the order things arrive (§12), so a
    /// node moved here is drawn last among its new siblings. That is what a
    /// wrapped item wants: it is the first thing on its new line, and nothing
    /// else is there yet.
    pub fn reparent(&mut self, id: NodeId, new_parent: NodeId) -> bool {
        if id == new_parent || self.is_ancestor(id, new_parent) {
            return false;
        }
        let Some(old) = self.get(id).and_then(|node| node.parent) else { return false };
        if old == new_parent {
            return true;
        }
        if self.get(new_parent).is_none() {
            return false;
        }
        if let Some(parent) = self.get_mut(old) {
            parent.children.retain(|child| *child != id);
        }
        if let Some(parent) = self.get_mut(new_parent) {
            parent.children.push(id);
        }
        if let Some(node) = self.get_mut(id) {
            node.parent = Some(new_parent);
        }
        true
    }

    /// Whether `maybe` is `id` or sits under it.
    pub fn is_ancestor(&self, id: NodeId, maybe: NodeId) -> bool {
        let mut at = Some(maybe);
        while let Some(current) = at {
            if current == id {
                return true;
            }
            at = self.get(current).and_then(|node| node.parent);
        }
        false
    }

    /// Removes a node's clip, if it had one.
    pub fn clear_clip(&mut self, id: NodeId) {
        if let Some(node) = self.get_mut(id) {
            node.clip = None;
            node.clip_rule = FillRule::NonZero;
        }
    }

    /// Sets a node's local transform.
    pub fn set_transform(&mut self, id: NodeId, transform: Transform) {
        if let Some(node) = self.get_mut(id) {
            node.transform = transform;
        }
    }

    /// Sets a node's opacity, clamped to 0..=1.
    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) {
        if let Some(node) = self.get_mut(id) {
            node.opacity = opacity.clamp(0.0, 1.0);
        }
    }

    /// Records which line of the deck wrote a node (§66).
    pub fn set_origin(&mut self, id: NodeId, origin: Origin) {
        if let Some(node) = self.get_mut(id) {
            node.origin = Some(origin);
        }
    }

    /// Records a size the deck asked for.
    ///
    /// See [`Sizing`]: what was *stated*, which is not what a node ends up being
    /// and is the only one of the two an author can edit.
    pub fn set_sizing(&mut self, id: NodeId, sizing: Sizing) {
        if let Some(node) = self.get_mut(id) {
            node.sizing = Some(Box::new(sizing));
        }
    }

    /// Marks a node as a window with a view of its own.
    ///
    /// Its single child carries the view; see [`Pane`].
    pub fn set_pane(&mut self, id: NodeId, pane: Pane) {
        if let Some(node) = self.get_mut(id) {
            node.pane = Some(Box::new(pane));
        }
    }

    /// Marks a node as a plot, and records what it is showing.
    pub fn set_plot(&mut self, id: NodeId, plot: Plotted) {
        if let Some(node) = self.get_mut(id) {
            node.plot = Some(Box::new(plot));
        }
    }

    /// Marks a node as a stack of co-registered layers.
    ///
    /// Its children are the layers, bottom first; see [`Blend`].
    pub fn set_blend(&mut self, id: NodeId, blend: Blend) {
        if let Some(node) = self.get_mut(id) {
            node.blend = Some(Box::new(blend));
        }
    }

    /// Records the plane a figure declared, once layout knows how big it is.
    ///
    /// See [`stage_core::PlaneMap`]: the map is total, so this is a
    /// correspondence and never a boundary.
    pub fn set_plane(&mut self, id: NodeId, plane: PlaneMap) {
        if let Some(node) = self.get_mut(id) {
            node.plane = Some(Box::new(plane));
        }
    }

    /// Records where a placement anchored a node, and how far from it it sits.
    ///
    /// See [`Placement`]: the arithmetic an author wrote, kept so that a tool
    /// can show it back to them rather than only its result.
    pub fn set_placement(&mut self, id: NodeId, placement: Placement) {
        if let Some(node) = self.get_mut(id) {
            node.placement = Some(Box::new(placement));
        }
    }

    /// Shows or hides a node and its subtree.
    pub fn set_visible(&mut self, id: NodeId, visible: bool) {
        if let Some(node) = self.get_mut(id) {
            node.visible = visible;
        }
    }

    /// Records where in the source a node came from (§66).
    pub fn set_span(&mut self, id: NodeId, span: Span) {
        if let Some(node) = self.get_mut(id) {
            node.span = span;
        }
    }

    /// Gives a node an author-visible name.
    ///
    /// Returns the node that previously held the name, if any. Names are
    /// unique: two objects answering to `<figure>` would make
    /// `camera.zoom_to(<figure>)` ambiguous, and silently picking one is worse
    /// than reporting the clash (§34).
    pub fn set_name(&mut self, id: NodeId, name: Name) -> Option<NodeId> {
        // Whatever this node was called before has to leave the index with it.
        // Without this, renaming `<figure>` to `<map>` left `<figure>` pointing
        // at the same node, so `find` answered with a node whose own `name`
        // says something else — and `camera.zoom_to(<figure>)` still worked
        // long after the deck had stopped using the word.
        if let Some(slot) = self.slot(id)
            && let Some(old) = self.nodes[slot].name.take()
        {
            self.names.remove(&old);
        }
        let previous = self.names.insert(name.clone(), id);
        if let Some(previous) = previous
            && let Some(node) = self.slot(previous).and_then(|i| self.nodes.get_mut(i))
        {
            node.name = None;
        }
        if let Some(node) = self.slot(id).and_then(|i| self.nodes.get_mut(i)) {
            node.name = Some(name);
        }
        previous.filter(|&p| p != id)
    }

    /// Makes a node and its subtree lead somewhere when clicked (§13).
    ///
    /// A string is a URL, as it always was; a [`Name`] leads within the deck.
    pub fn set_link(&mut self, id: NodeId, link: impl Into<Link>) {
        if let Some(node) = self.slot(id).and_then(|i| self.nodes.get_mut(i)) {
            node.link = Some(Box::new(link.into()));
        }
    }

    /// Every linked region, with the world rectangle it covers.
    ///
    /// In draw order, so a caller wanting the topmost takes the last match.
    /// Rectangles rather than exact geometry: that is what a PDF annotation is,
    /// what a pointer is tested against, and what a reader believes a link to
    /// be after seeing it underlined.
    ///
    /// A region with no extent is skipped — an empty link is not clickable and
    /// would otherwise swallow clicks at the origin.
    /// A link is clickable only if it is *drawn*: hidden by its own flag, by an
    /// ancestor's, or faded to nothing anywhere up the chain, and it is not
    /// here. Filtering on the node's own `visible` alone meant a figure a step
    /// had hidden — hidden by clearing the flag on the group above it, which is
    /// what a step does — still opened its URL when clicked, and a `Faded` at
    /// zero did too. The renderer's rule is the one to match: `is_hidden` on
    /// any node from here to the root stops the subtree.
    ///
    /// # Draw order means the draw walk, not the arena
    ///
    /// This used to iterate `self.nodes`, which is arena order — and arena
    /// order *is* draw order only until a slot is given back and reused (§24's
    /// live updates do exactly that, as often as a solver produces values).
    /// After one reuse a node created late sits early in the arena, so
    /// [`Scene::link_at`]'s "the last match is the topmost" named whichever
    /// link happened to hold the later slot. Walking the tree is the only
    /// definition of draw order there is.
    ///
    /// A clip anywhere above a link narrows it, for the same reason hiding
    /// does: §19b pans a figure inside a pane's window, and the half that has
    /// been panned out of the window is not on screen to have been clicked.
    pub fn links(&self) -> Vec<(&Link, Rect)> {
        // Two passes, because the visitor is handed a node whose borrow does
        // not outlive the call, and the answer borrows the URL out of it. The
        // ids are collected in draw order and resolved afterwards.
        let mut found: Vec<(NodeId, Rect)> = Vec::new();
        self.visit_clipped(|node, transform, _, clip| {
            // The cheapest question first: essentially no node carries a link,
            // and measuring a subtree's bounds for every drawn node would walk
            // the whole scene once per node in it.
            if node.link.is_none() {
                return;
            }
            // What is *drawn* under the link, not everything under it: a child
            // a step has hidden is not on screen to be clicked, and counting it
            // made a link's region the size of what it would become rather
            // than of what was showing.
            let local = self.bounds_within(node.id, true);
            if local.is_empty() {
                return;
            }
            let bounds = match clip {
                Some(clip) => transform.apply_rect(local).intersect(clip),
                None => transform.apply_rect(local),
            };
            if !bounds.is_empty() {
                found.push((node.id, bounds));
            }
        });
        found
            .into_iter()
            .filter_map(|(id, bounds)| Some((self.get(id)?.link.as_deref()?, bounds)))
            .collect()
    }

    /// Whether a node would put ink on the canvas: neither it nor any ancestor
    /// is hidden or faded away.
    ///
    /// The same test [`crate::scene_render`]'s traversal makes, in the same
    /// order, so that "invisible" means one thing across the project.
    #[must_use]
    pub fn is_drawn(&self, id: NodeId) -> bool {
        let mut at = Some(id);
        while let Some(node_id) = at {
            let Some(node) = self.get(node_id) else { return false };
            if node.is_hidden() {
                return false;
            }
            at = node.parent;
        }
        true
    }

    /// The linked region under a point, if any.
    ///
    /// The topmost, since later nodes draw over earlier ones and a reader
    /// clicks what they can see.
    pub fn link_at(&self, point: Point) -> Option<&Link> {
        self.links()
            .into_iter()
            .rev()
            .find(|(_, bounds)| bounds.contains(point))
            .map(|(url, _)| url)
    }

    /// Looks a node up by name.
    pub fn find(&self, name: &Name) -> Option<NodeId> {
        self.names.get(name).copied()
    }

    /// Every named node, in document order.
    ///
    /// Order matters and a `HashMap` does not have one, so this walks the
    /// **tree** rather than the index: roots in order, each node before its
    /// children, children in the order they are drawn. That is the order the
    /// deck wrote them in, which is what a presenter cycling through a slide's
    /// targets expects, and what makes the sequence the same on every run
    /// (§34).
    ///
    /// Hidden nodes are included. A step that has not revealed a figure yet has
    /// not un-named it, and a list of targets that changed length as the talk
    /// advanced would be a different list at every step.
    ///
    /// # Not the arena
    ///
    /// This used to iterate `self.nodes` and say "node order *is* document
    /// order", which is true only until a slot is given back and used again --
    /// and §24's live updates do exactly that, as often as a solver produces
    /// values. A named node made after one update sat in a slot freed by it,
    /// ahead of everything the deck wrote before it. [`Scene::links`] was
    /// corrected for the same mistake and has the longer account of it.
    pub fn named(&self) -> impl Iterator<Item = (&Name, NodeId)> {
        let mut found: Vec<(&Name, NodeId)> = Vec::with_capacity(self.names.len());
        let mut stack: Vec<NodeId> = self.roots.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(node) = self.get(id) else { continue };
            if let Some(name) = &node.name {
                found.push((name, node.id));
            }
            stack.extend(node.children.iter().rev().copied());
        }
        found.into_iter()
    }

    /// The transform from a node's local space to the scene's root space.
    pub fn world_transform(&self, id: NodeId) -> Transform {
        let mut chain = Vec::new();
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.get(node_id) else { break };
            chain.push(node.transform);
            current = node.parent;
        }
        // Walk root-downwards so each transform is applied inside its parent's.
        chain.iter().rev().fold(Transform::IDENTITY, |acc, &t| acc.pre_concat(t))
    }

    /// The bounds of a node and its descendants, in the node's own coordinates.
    ///
    /// A group has no geometry of its own, so its bounds are the union of its
    /// children's, each mapped through that child's transform.
    ///
    /// Iterative rather than recursive. A scene is author-supplied data and its
    /// nesting depth is not bounded by anything; recursing over it turned a
    /// deeply nested presentation into a stack overflow, which §34 forbids
    /// outright. Union is order-independent, so an explicit stack costs nothing.
    ///
    /// **Hidden descendants are counted.** A camera framing a named group must
    /// frame the same rectangle before and after a step reveals something in
    /// it, or the view would lurch as the talk advanced. Where "what is on
    /// screen now" is the question instead -- [`Scene::links`] asks it -- the
    /// answer leaves them out.
    pub fn local_bounds(&self, id: NodeId) -> Rect {
        self.bounds_within(id, false)
    }

    /// [`Scene::local_bounds`], optionally leaving out what is not drawn.
    ///
    /// `drawn_only` skips every descendant that is hidden or faded to nothing,
    /// and everything under it. It says nothing about `id` itself or its
    /// ancestors, which the caller has already decided about.
    fn bounds_within(&self, id: NodeId, drawn_only: bool) -> Rect {
        if self.get(id).is_none() {
            return Rect::ZERO;
        }
        let mut bounds = Rect::nothing();
        // The transform carried is relative to `id`, whose own transform does
        // not apply to its own local bounds.
        let mut stack = vec![(id, Transform::IDENTITY)];
        while let Some((node_id, transform)) = stack.pop() {
            let Some(node) = self.get(node_id) else { continue };
            if let Some(local) = node_bounds(&node.kind)
                && !local.is_empty()
            {
                bounds = bounds.union(transform.apply_rect(local));
            }
            for &child in &node.children {
                let Some(below) = self.get(child) else { continue };
                if drawn_only && below.is_hidden() {
                    continue;
                }
                stack.push((child, transform.pre_concat(below.transform)));
            }
        }
        if bounds.is_empty() { Rect::ZERO } else { bounds }
    }

    /// The bounds of a node and its descendants, in root space.
    ///
    /// This is what §19's `camera.zoom_to(<figure>)` derives a camera transform
    /// from.
    pub fn world_bounds(&self, id: NodeId) -> Rect {
        let local = self.local_bounds(id);
        if local.is_empty() {
            return Rect::ZERO;
        }
        self.world_transform(id).apply_rect(local)
    }

    /// The bounds of everything in the scene, in root space.
    pub fn bounds(&self) -> Rect {
        let bounds = self
            .roots
            .iter()
            .map(|&id| self.world_bounds(id))
            .filter(|b| !b.is_empty())
            .fold(Rect::nothing(), Rect::union);
        if bounds.is_empty() { Rect::ZERO } else { bounds }
    }

    /// Visits every visible node in draw order.
    ///
    /// The visitor receives each node, its accumulated world transform, and its
    /// accumulated opacity. Hidden subtrees are skipped entirely rather than
    /// visited and discarded, so hiding a group costs nothing.
    ///
    /// Iterative, for the same reason [`Scene::local_bounds`] is. Children are
    /// pushed in reverse so popping yields source order, which is draw order
    /// (§12).
    pub fn visit_visible(&self, mut f: impl FnMut(&Node, Transform, f32)) {
        self.visit_clipped(|node, transform, opacity, _| f(node, transform, opacity));
    }

    /// The same walk, carrying the world rectangle a node's clipping ancestors
    /// confine it to.
    ///
    /// `None` means nothing above it clips. The rectangle is each clip path's
    /// **control** bounds mapped into world space and intersected down the
    /// chain — conservative in the safe direction, since a curve lies inside
    /// its control points, so a region is never narrowed past what is actually
    /// drawn. Bounds rather than a mask: this answers questions about where an
    /// object is (§13's links, §41's inspection), and a mask is the renderer's
    /// business.
    ///
    /// Private because every caller so far wants one of the two questions
    /// above; a public clip-aware visitor would want to say what it means by a
    /// clip, and that is a decision worth making when something needs it.
    fn visit_clipped(&self, mut f: impl FnMut(&Node, Transform, f32, Option<Rect>)) {
        let mut stack: Vec<(NodeId, Transform, f32, Option<Rect>)> = Vec::new();
        for &root in self.roots.iter().rev() {
            stack.push((root, Transform::IDENTITY, 1.0, None));
        }
        while let Some((id, parent_transform, parent_opacity, parent_clip)) = stack.pop() {
            let Some(node) = self.get(id) else { continue };
            if node.is_hidden() {
                continue;
            }
            let transform = parent_transform.pre_concat(node.transform);
            let opacity = parent_opacity * node.opacity;
            // A clip narrows the node it is on as well as everything under it,
            // and intersects whatever was already in force rather than
            // replacing it — the rule `scene_render::record` follows, stated
            // once more here so the two cannot drift.
            let clip = match &node.clip {
                None => parent_clip,
                Some(path) => {
                    let local = path.control_bounds();
                    // An empty clip path confines the subtree to nothing.
                    // Mapping the empty rectangle itself through a transform
                    // would give NaN, since its corners are infinite.
                    let here =
                        if local.is_empty() { Rect::ZERO } else { transform.apply_rect(local) };
                    Some(parent_clip.map_or(here, |outer| outer.intersect(here)))
                }
            };
            f(node, transform, opacity, clip);
            for &child in node.children.iter().rev() {
                stack.push((child, transform, opacity, clip));
            }
        }
    }

    /// Whether a point in root space is outside the clip in force on a node:
    /// its own and every ancestor's, each by its control bounds in world space,
    /// as [`Scene::hit_test_bounds`] has them. What is clipped away there is
    /// not on screen, and so not there to be pointed at -- a picture in a plot
    /// that has been looked into runs far past the plot's frame, and its
    /// hidden part may lie over another plot entirely.
    pub fn clipped_out(&self, id: NodeId, point: Point) -> bool {
        std::iter::once(id).chain(self.ancestors(id)).any(|a| {
            let Some(path) = self.get(a).and_then(|node| node.clip.as_ref()) else { return false };
            let local = path.control_bounds();
            local.is_empty() || !self.world_transform(a).apply_rect(local).contains(point)
        })
    }

    /// The chain of ancestors from a node up to its root, nearest first.
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut current = self.get(id).and_then(|n| n.parent);
        while let Some(node_id) = current {
            out.push(node_id);
            current = self.get(node_id).and_then(|n| n.parent);
        }
        out
    }

    /// The topmost visible shape whose **bounding box** contains a point in
    /// root space.
    ///
    /// Bounds, not geometry: a click inside the bounding box of a curved shape
    /// but outside the curve itself still hits. That is adequate for §13's
    /// links, which are attached to rectangular regions anyway, and it avoids
    /// flattening every path on every mouse move.
    ///
    /// The name says `bounds` because a method called `hit_test` would imply a
    /// precision this does not have.
    ///
    /// A clip above the node narrows what can be hit, because a clip is what is
    /// on screen: §19b's panes move a figure inside a fixed window, and the
    /// part of it that has been panned out of the window is not there to click.
    ///
    /// TODO(P1): exact point-in-path testing, once something needs it.
    pub fn hit_test_bounds(&self, point: Point) -> Option<NodeId> {
        let mut hit = None;
        self.visit_clipped(|node, transform, _, clip| {
            if let Some(local) = node_bounds(&node.kind) {
                let bounds = match clip {
                    Some(clip) => transform.apply_rect(local).intersect(clip),
                    None => transform.apply_rect(local),
                };
                if bounds.contains(point) {
                    // Keep overwriting: the last visited match is the topmost.
                    hit = Some(node.id);
                }
            }
        });
        hit
    }

    /// Everything drawn under a point in root space, bottom first.
    ///
    /// The whole stack rather than its top, which is what
    /// [`Scene::hit_test_bounds`] answers: a tool that moves things has to be
    /// able to reach the panel *under* the caption, and "what is beneath this?"
    /// needs every answer in the order they were drawn.
    ///
    /// Two things count as being there. A node with geometry of its own, by
    /// its bounding box, exactly as `hit_test_bounds` has it. And a **run of
    /// text**, by the box round the whole run: a word is solid from its first
    /// letter to its last as far as a hand is concerned, and testing glyph by
    /// glyph would make the gap between two letters a hole straight through to
    /// whatever is behind.
    ///
    /// Hidden nodes are not in it and a clip narrows what is, for the reason
    /// the links give: what is not on screen is not there to be pointed at.
    pub fn drawn_at(&self, point: Point) -> Vec<NodeId> {
        let mut found = Vec::new();
        self.visit_clipped(|node, transform, _, clip| {
            let local = match (&node.text, node_bounds(&node.kind)) {
                (Some(_), _) => self.bounds_within(node.id, true),
                (None, Some(local)) => local,
                (None, None) => return,
            };
            if local.is_empty() {
                return;
            }
            let bounds = match clip {
                Some(clip) => transform.apply_rect(local).intersect(clip),
                None => transform.apply_rect(local),
            };
            if bounds.contains(point) {
                found.push(node.id);
            }
        });
        found
    }

    /// Every placement that is on screen, with the part of it showing, in the
    /// order they are drawn.
    ///
    /// In root space. A placement that is hidden, faded away, under something
    /// that is, or clipped out of sight altogether is not in the list, and
    /// hidden *descendants* are left out of each rectangle, as they are for a
    /// link: this is where the thing is on screen now, not where it would be
    /// once a step had revealed the rest of it.
    ///
    /// One walk for all of them, because the question is asked of every
    /// placement at once and on every movement of a pointer.
    pub fn placed_showing(&self) -> Vec<(NodeId, Rect)> {
        let mut found = Vec::new();
        self.visit_clipped(|node, transform, _, clip| {
            if node.placement.is_none() {
                return;
            }
            let local = self.bounds_within(node.id, true);
            if local.is_empty() {
                return;
            }
            let bounds = match clip {
                Some(clip) => transform.apply_rect(local).intersect(clip),
                None => transform.apply_rect(local),
            };
            if !bounds.is_empty() {
                found.push((node.id, bounds));
            }
        });
        found
    }
}

/// The bounds a node occupies in its own coordinates, or `None` for a node with
/// no geometry of its own.
fn node_bounds(kind: &NodeKind) -> Option<Rect> {
    match kind {
        NodeKind::Group => None,
        NodeKind::Shape(shape) => Some(shape_bounds(shape)),
        // An image occupies its destination rectangle from the local origin.
        // The crop changes which source pixels are drawn, never how much space
        // the node takes up.
        NodeKind::Image(image) | NodeKind::Video(image) => {
            Some(Rect::from_origin_size(Point::ZERO, image.size))
        }
    }
}

/// The bounds of a shape's geometry, including any stroke overhang.
///
/// A stroke straddles the path, so half its width lies outside the fill. Bounds
/// that ignored it would clip the outer edge of every stroked object — and
/// would make §19's zoom-to-object frame the shape slightly too tightly.
fn shape_bounds(shape: &Shape) -> Rect {
    let mut bounds = shape.path.control_bounds();
    if bounds.is_empty() {
        return Rect::ZERO;
    }
    if let Some(style) = &shape.stroke {
        // A miter join can extend further than half the width, up to the miter
        // limit, so the limit bounds the overhang.
        let half = style.stroke.width.to_pt() / 2.0;
        let reach = half * style.stroke.miter_limit.max(1.0);
        bounds = bounds.inflate(Abs::pt(reach));
    }
    bounds
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod clipped_out_tests {
    use super::*;

    #[test]
    fn a_point_outside_an_ancestors_clip_is_clipped_out() {
        // A window an inch square at (1, 1), and a picture in it four inches
        // wide: the picture's part outside the window is not on screen.
        let mut scene = Scene::new();
        let window = scene.add_group(None);
        scene.set_transform(window, Transform::translate(Abs::inches(1.0), Abs::inches(1.0)));
        scene.set_clip(
            window,
            Path::rect(Rect::from_origin_size(
                Point::ZERO,
                Size::new(Abs::inches(1.0), Abs::inches(1.0)),
            )),
        );
        let picture = scene.add_group(Some(window));
        let at = |x: f64, y: f64| Point::new(Abs::inches(x), Abs::inches(y));
        assert!(!scene.clipped_out(picture, at(1.5, 1.5)), "inside the window");
        assert!(
            scene.clipped_out(picture, at(3.5, 1.5)),
            "past its edge, where the picture still is"
        );
        assert!(!scene.clipped_out(window, at(1.5, 1.5)));
        let free = scene.add_group(None);
        assert!(
            !scene.clipped_out(free, at(30.0, 30.0)),
            "nothing clips a node with no clip above it"
        );
    }
}
