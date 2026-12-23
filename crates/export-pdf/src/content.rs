//! Turning a scene into a page's content stream.
//!
//! §27 and §61: PDF is one consumer of the retained scene, never the source of
//! truth. This walks the same node tree the live renderer draws, in the same
//! order, and writes the graphics operators that mean the same thing.
//!
//! # Text, and the two ways it can be written
//!
//! Layout lowers every glyph to a filled outline, and puts beside it a
//! [`TextRun`] saying what those outlines are: the font, the glyph ids, where
//! each one sits along the baseline, and the characters they came from (§16).
//!
//! So a text node can be written either way, and which one it gets is decided
//! by whether the caller could supply the font:
//!
//! - **As text**, when it could. `BT`/`Tf`/`Tm`/`TJ` against an embedded
//!   composite font, and the outlines beneath the node are skipped. The page
//!   can then be selected, searched and copied out of, which for a scientific
//!   handout is the difference between a document and a picture of one.
//! - **As outlines**, when it could not — a font whose licence forbids
//!   embedding, a collection, or the layered glyphs of a colour emoji, which
//!   are not a letter anybody selects. Exact, since the exporter and the
//!   rasterizer then draw identical geometry, and still what §27 asks for.
//!
//! Positions come from the run rather than from the font's own advances: the
//! `TJ` adjustments are computed against where layout actually put each glyph,
//! so kerning, tracking and justification survive exactly, and a disagreement
//! about a width moves nothing.
//!
//! # Coordinates
//!
//! A scene is y-down from the top-left corner, in points. PDF is y-up from the
//! bottom-left. The page opens with one flip, and every coordinate afterwards
//! is written exactly as the scene holds it — which is what makes an exported
//! page comparable to a rendered one without a second mental model.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use stage_core::{
    Abs, Color, FillRule, LineCap, LineJoin, Link, Paint, Path, ResourceId, Transform, Verb,
};
use stage_scene::{NodeKind, Scene, TextRun};

use crate::font::Font;

use crate::object::number;

/// A content stream and what it needs from the page's resource dictionary.
#[derive(Default)]
pub(crate) struct Page {
    /// The operators.
    pub(crate) stream: Vec<u8>,
    /// Alpha states used, keyed by the pair of fill and stroke alpha in
    /// thousandths so that two nodes at the same opacity share one.
    pub(crate) alphas: BTreeMap<(u16, u16), String>,
    /// Images used, in the order first drawn.
    pub(crate) images: Vec<ResourceId>,
    /// Fonts used, as indices into the layout font chain, in the order first
    /// set. The position in this list is the `/F0`, `/F1` of the stream.
    pub(crate) fonts: Vec<u16>,
    /// Which glyphs of which font were set, and what they stood for. The
    /// document unions these to build one `W` array and one `ToUnicode` map per
    /// font rather than one per page.
    ///
    /// **Every glyph drawn is in here**, and the string is empty for one that
    /// stood for no characters. The two uses want different sets and the wider
    /// one has to be the one recorded: a `ToUnicode` entry is wanted only where
    /// there is text, but a `W` entry is wanted always, and a glyph left out of
    /// `W` silently takes the default width of a full em. Recording only the
    /// glyphs with text put a combining mark — and every non-first glyph of any
    /// cluster — into that case, so a reader advanced an em where the exporter's
    /// own pen advanced nothing, and everything after a decomposed accent sat a
    /// letter to the right of where the slide had it.
    pub(crate) glyphs: BTreeMap<(u16, u16), String>,
    /// Link annotations: a rectangle on the page, in PDF coordinates, and where
    /// it leads. A link within the deck is resolved to a page by the document,
    /// which is the only thing that knows every page.
    pub(crate) links: Vec<(Rect, Link)>,
    /// How many subtrees were declined for being nested deeper than
    /// [`MOST_NESTING`].
    pub(crate) too_deep: usize,
    /// Faded groups, each drawn into a stream of its own. See [`Group`].
    ///
    /// In the order they were *opened*, so a group drawn inside another always
    /// has the larger index -- which is what lets each one's resource
    /// dictionary name only the groups after it and never, by any route,
    /// itself.
    pub(crate) groups: Vec<Group>,
}

/// A subtree that fades as one thing: a transparency group.
///
/// # Why a faded group cannot be drawn leaf by leaf
///
/// Multiplying a group's opacity into each thing under it is right only while
/// those things do not overlap. Where they do, each is blended over the last
/// at the reduced strength and what is underneath shows through the pile: a
/// figure with a black panel over it, dimmed to half by a step, exported as a
/// figure visible *through* the panel. On screen the panel hid it, because both
/// renderers composite such a group as a unit (`stage_render::scene_render`,
/// "Group opacity needs a layer") -- so the handout disagreed with the talk
/// about the one thing the step was for.
///
/// A PDF transparency group is the same idea with the same name: the subtree
/// is painted at full strength into a form XObject marked `/Group`, and the
/// form is then painted once at the group's alpha.
///
/// For a long time this file said leaf-by-leaf was "what the software renderer
/// does today". It had been, once.
#[derive(Default)]
pub(crate) struct Group {
    /// The operators that paint the subtree, at full strength.
    pub(crate) stream: Vec<u8>,
    /// Where it paints, in the coordinates it is invoked in: `[x0 y0 x1 y1]`.
    pub(crate) bbox: [f64; 4],
}

/// How deep a scene may nest before a subtree is declined.
///
/// The walk below is recursive, which is the right shape for a tree and is what
/// the renderer does too — but a stack is finite, and a scene about twelve
/// hundred groups deep overflowed it. A stack overflow is not a diagnostic: the
/// process dies with no message, having written nothing, which is exactly what
/// §34 forbids for anything a message could cover.
///
/// Five hundred and twelve, because nothing a person writes comes near it — the
/// deepest nesting in any deck here is under twenty, and layout adds a handful
/// of levels on top — while leaving the bound far below where the recursion
/// actually runs out. A subtree past it is dropped and *reported*, so a page
/// missing something says why.
const MOST_NESTING: usize = 512;

/// A rectangle in PDF page coordinates: y-up from the bottom-left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    /// Left edge.
    pub x0: f64,
    /// Bottom edge.
    pub y0: f64,
    /// Right edge.
    pub x1: f64,
    /// Top edge.
    pub y1: f64,
}

/// Writes one slide as a content stream.
///
/// `height` is the page height, needed for the flip from the scene's y-down
/// coordinates to the page's y-up ones.
///
/// `embed` is asked, for each figure this page is about to draw, whether it can
/// be embedded. It is asked *here*, in the middle of the walk, rather than
/// before or afterwards, because both of the alternatives are wrong: asking
/// beforehand means decoding figures that every state hides, and asking
/// afterwards means the `Do` operator is already in the stream by the time the
/// answer arrives. A page that names a resource its own resource dictionary
/// omits is malformed, and readers differ on whether they recover from it.
pub(crate) fn draw(
    scene: &Scene,
    height: Abs,
    fonts: &BTreeMap<u16, Font>,
    embed: &mut dyn FnMut(ResourceId) -> bool,
) -> Page {
    let mut page = Page::default();

    // One flip at the top, so that everything below writes scene coordinates
    // unchanged. Doing it per node instead would mean every glyph outline
    // carrying its own sign confusion.
    let flip = Transform::new(1.0, 0.0, 0.0, -1.0, Abs::ZERO, height);
    let _ = writeln!(Ops(&mut page.stream), "{} cm", matrix(flip));

    for &root in scene.roots() {
        draw_node(scene, root, &mut page, height, 1.0, fonts, embed, 0);
    }

    // §13 and §56: links survive export. A PDF annotation is placed in page
    // coordinates and is not affected by the graphics state, so it comes from
    // where the scene says each link is rather than from anything written
    // above.
    //
    // `Scene::links` is the list the runtime tests a click against, and using
    // the same one is the point: a link is on the page where it was on the
    // screen. It used to be worked out here from each node's whole bounds, so a
    // linked figure panned half out of a pane (§19b) exported a rectangle that
    // ran on past the window's edge, and a link over a group covered children a
    // step had not shown yet.
    for (link, bounds) in scene.links() {
        page.links.push((page_rect(bounds, height), link.clone()));
    }
    page
}

/// How many things under a node, itself included, put paint on the page,
/// stopping once the answer is "more than one".
///
/// The renderer's own rule for when a faded group needs compositing as a unit
/// (`stage_render::scene_render::drawable_descendants`), restated rather than
/// shared because that function is the renderer's and this crate does not
/// depend on it: a group draws nothing itself, and a shape, an image and a
/// video each draw something. One painted thing cannot overlap itself, so
/// fading it directly is exact and needs no group.
fn painted_descendants(scene: &Scene, id: stage_core::NodeId) -> usize {
    let mut count = 0;
    let mut stack = vec![id];
    while let Some(next) = stack.pop() {
        let Some(node) = scene.get(next) else { continue };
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

/// Draws one node and its children.
///
/// `depth` is how many ancestors this node has, and is what [`MOST_NESTING`]
/// bounds.
#[allow(clippy::too_many_arguments)]
fn draw_node(
    scene: &Scene,
    id: stage_core::NodeId,
    page: &mut Page,
    height: Abs,
    alpha: f32,
    fonts: &BTreeMap<u16, Font>,
    embed: &mut dyn FnMut(ResourceId) -> bool,
    depth: usize,
) {
    let Some(node) = scene.get(id) else { return };
    if node.is_hidden() {
        return;
    }
    // Before anything is written, so a declined subtree leaves no unbalanced
    // `q` behind it. See [`MOST_NESTING`].
    if depth >= MOST_NESTING {
        page.too_deep += 1;
        return;
    }

    // A faded node with more than one painted thing under it fades as a unit,
    // which is the rule both renderers follow and the reason [`Group`] exists.
    // Anything else multiplies its opacity down to the one leaf it reaches,
    // which is exact because one leaf cannot overlap itself.
    if node.opacity < 1.0 && painted_descendants(scene, id) > 1 {
        // Where the subtree paints, in the coordinates the group is invoked
        // in -- this node's parent's. `local_bounds` already allows for a
        // stroke's overhang; the extra point is for whatever a reader's own
        // antialiasing puts just outside an edge.
        let bounds = scene.local_bounds(id);
        if bounds.is_empty() {
            return;
        }
        let bounds = node.transform.apply_rect(bounds).inflate(Abs::pt(1.0));
        // Opened before the subtree is drawn, so a group inside this one gets
        // a later index. See `Page::groups`.
        let index = page.groups.len();
        page.groups.push(Group::default());

        let outer = std::mem::take(&mut page.stream);
        draw_subtree(scene, node, page, height, 1.0, fonts, embed, depth);
        let inner = std::mem::replace(&mut page.stream, outer);
        page.groups[index] = Group {
            stream: inner,
            bbox: [
                bounds.min.x.to_pt(),
                bounds.min.y.to_pt(),
                bounds.max.x.to_pt(),
                bounds.max.y.to_pt(),
            ],
        };

        // Painted once, at the group's opacity and whatever was inherited from
        // above it. `ca` is the alpha a form XObject is composited with.
        let opacity = (alpha * node.opacity).clamp(0.0, 1.0);
        let state = alpha_state(page, Some(opacity), Some(opacity));
        let _ = writeln!(Ops(&mut page.stream), "q");
        if let Some(name) = state {
            let _ = writeln!(Ops(&mut page.stream), "/{name} gs");
        }
        let _ = writeln!(Ops(&mut page.stream), "/Gx{index} Do\nQ");
        return;
    }

    draw_subtree(scene, node, page, height, alpha * node.opacity, fonts, embed, depth);
}

/// Writes one node and everything under it into the current stream.
///
/// `alpha` already includes the node's own opacity -- or is one, when the node
/// is being painted into a [`Group`] that will apply it.
#[allow(clippy::too_many_arguments)]
fn draw_subtree(
    scene: &Scene,
    node: &stage_scene::Node,
    page: &mut Page,
    height: Abs,
    alpha: f32,
    fonts: &BTreeMap<u16, Font>,
    embed: &mut dyn FnMut(ResourceId) -> bool,
    depth: usize,
) {
    let _ = writeln!(Ops(&mut page.stream), "q");
    if !node.transform.is_identity(1e-12) {
        let _ = writeln!(Ops(&mut page.stream), "{} cm", matrix(node.transform));
    }

    // §10, §56. `W` sets the clip from the path just constructed and `n`
    // consumes it without painting. It comes after the `cm`, because a clip is
    // in the node's own coordinates, and inside the `q` so that the matching
    // `Q` takes it away again — which is how nesting composes.
    //
    // `W*` is the even-odd form, and the distinction is a real one rather than a
    // formality: a clip path holding two same-wound circles is a disc under the
    // non-zero rule and an annulus under even-odd. Hard-coding `W` exported the
    // wrong region for the second, with nothing to say so — the page simply had
    // a hole filled in.
    if let Some(clip) = &node.clip {
        page.stream.extend_from_slice(path_ops(clip).as_bytes());
        let op = match node.clip_rule {
            FillRule::EvenOdd => "W* n",
            FillRule::NonZero => "W n",
        };
        let _ = writeln!(Ops(&mut page.stream), "{op}");
    }

    match &node.kind {
        NodeKind::Group => {}
        NodeKind::Shape(shape) => draw_shape(shape, page, alpha),
        // §27: a dynamic object exports its current state. For a video that
        // is the frame that was showing, which is already in the texture.
        NodeKind::Image(image) | NodeKind::Video(image) => draw_image(image, page, alpha, embed),
    }

    // A text node's children *are* the run, as outlines. Setting it as text and
    // then descending would draw every glyph twice — once in the font and once
    // as a path over it — so this is an either/or rather than an addition.
    let set = node
        .text
        .as_deref()
        .filter(|run| !run.glyphs.is_empty())
        .and_then(|run| fonts.get(&run.font).map(|font| (run, font)));
    if let Some((run, font)) = set {
        draw_text(run, font, page, alpha);
    } else {
        let children = node.children.clone();
        for child in children {
            draw_node(scene, child, page, height, alpha, fonts, embed, depth + 1);
        }
    }

    let _ = writeln!(Ops(&mut page.stream), "Q");
}

/// A scene rectangle as a PDF page rectangle.
///
/// `world_bounds` is already in the scene's root space, so only the flip is
/// left — and flipping swaps which edge is the top.
fn page_rect(bounds: stage_core::Rect, height: Abs) -> Rect {
    Rect {
        x0: bounds.min.x.to_pt(),
        y0: (height - bounds.max.y).to_pt(),
        x1: bounds.max.x.to_pt(),
        y1: (height - bounds.min.y).to_pt(),
    }
}

/// Sets one run as text against an embedded font.
///
/// # The text matrix
///
/// The page was opened with a single flip, so everything here is written in the
/// scene's own y-down coordinates. A glyph in a font is y-up, so the text
/// matrix flips it back: `1 0 0 -1`. The `cm` for this node has already put the
/// origin on the run's baseline, and any synthetic oblique is in that matrix
/// too — a shear about the baseline is linear in y alone, so it composes with
/// the text matrix exactly, and a slanted run is still text.
///
/// # The positions
///
/// `TJ` takes a mixed array of strings and displacements, where a number moves
/// the pen *back* by that many thousandths of the text-space unit. So the run
/// is walked with a pen: after each glyph the pen advances by the font's own
/// width, and wherever layout put the next glyph somewhere else — kerning, a
/// space adjusted for justification, a mathematical gap — the difference is
/// written out. What the reader draws is then what the renderer draws, to the
/// last thousandth, whatever the font's widths happen to say.
fn draw_text(run: &TextRun, font: &Font, page: &mut Page, alpha: f32) {
    let opacity = (run.fill.a * alpha).clamp(0.0, 1.0);
    if opacity <= 0.0 || run.size <= 0.0 {
        return;
    }

    let index = match page.fonts.iter().position(|f| *f == run.font) {
        Some(index) => index,
        None => {
            page.fonts.push(run.font);
            page.fonts.len() - 1
        }
    };

    let state = alpha_state(page, Some(opacity), Some(opacity));
    let mut ops = String::from("BT\n");
    if let Some(name) = state {
        let _ = writeln!(ops, "/{name} gs");
    }
    let c = run.fill;
    let _ = writeln!(
        ops,
        "{} {} {} rg",
        number(f64::from(c.r)),
        number(f64::from(c.g)),
        number(f64::from(c.b))
    );
    let _ = writeln!(ops, "/F{index} {} Tf", number(run.size));

    // The first glyph may not sit at the origin, and starting the text matrix
    // where it does is cheaper and clearer than opening the array with a
    // displacement.
    let start = run.glyphs[0].x;
    let _ = writeln!(ops, "1 0 0 -1 {} 0 Tm", number(start));

    let mut array = String::from("[");
    let mut open = false;
    let mut pen = start;
    for (i, glyph) in run.glyphs.iter().enumerate() {
        // Thousandths of the text-space unit, and negative because `TJ` reads a
        // displacement as a move backwards.
        let shift = (pen - glyph.x) / run.size * 1000.0;
        if shift.abs() > 0.5 {
            if open {
                array.push('>');
                open = false;
            }
            array.push_str(&number(shift));
        }
        if !open {
            array.push('<');
            open = true;
        }
        let _ = write!(array, "{:04x}", glyph.glyph);
        pen = glyph.x + font.advance(glyph.glyph) / 1000.0 * run.size;

        // Recorded for every glyph, whatever it stood for, because this is
        // where the `W` array comes from as well as the `ToUnicode` map. An
        // upgrade rather than an insert: the same glyph may be a mark here and
        // the first of its cluster somewhere else, and the reading that carries
        // text is the useful one whichever page it turned up on.
        let entry = page.glyphs.entry((run.font, glyph.glyph)).or_default();
        if entry.is_empty()
            && let Some(text) = cluster_text(run, i)
        {
            *entry = text;
        }
    }
    if open {
        array.push('>');
    }
    array.push(']');

    let _ = writeln!(ops, "{array} TJ\nET");
    page.stream.extend_from_slice(ops.as_bytes());
}

/// The characters one glyph stood for, or `None` when it stood for none.
///
/// A cluster runs from this glyph's offset to the next *different* one, which
/// is what makes a ligature map back to both its letters. Where several glyphs
/// share a cluster — a base and its mark — only the first carries the text and
/// the rest map to nothing, since otherwise copying the word out would repeat
/// the letter once per mark.
fn cluster_text(run: &TextRun, index: usize) -> Option<String> {
    let glyph = run.glyphs.get(index)?;
    let from = usize::try_from(glyph.cluster).ok()?;
    if index > 0 && run.glyphs[index - 1].cluster == glyph.cluster {
        return None;
    }
    let to = run.glyphs[index + 1..]
        .iter()
        .find(|next| next.cluster != glyph.cluster)
        .and_then(|next| usize::try_from(next.cluster).ok())
        .unwrap_or(run.text.len());
    let text = run.text.get(from..to.max(from))?;
    (!text.is_empty()).then(|| text.to_string())
}

/// Fills and strokes one shape.
fn draw_shape(shape: &stage_scene::Shape, page: &mut Page, alpha: f32) {
    if shape.path.is_empty() {
        return;
    }

    let fill_alpha = shape.fill.map(|paint| effective_alpha(&paint, alpha));
    let stroke_alpha = shape.stroke.as_ref().map(|s| effective_alpha(&s.paint, alpha));
    if fill_alpha.unwrap_or(0.0) <= 0.0 && stroke_alpha.unwrap_or(0.0) <= 0.0 {
        return;
    }

    let state = alpha_state(page, fill_alpha, stroke_alpha);
    let mut ops = String::new();
    if let Some(name) = state {
        let _ = writeln!(ops, "/{name} gs");
    }
    if let Some(paint) = &shape.fill {
        let c = paint.color;
        let _ = writeln!(
            ops,
            "{} {} {} rg",
            number(f64::from(c.r)),
            number(f64::from(c.g)),
            number(f64::from(c.b))
        );
    }
    if let Some(style) = &shape.stroke {
        let c = style.paint.color;
        let _ = writeln!(
            ops,
            "{} {} {} RG\n{} w\n{} J\n{} j\n{} M",
            number(f64::from(c.r)),
            number(f64::from(c.g)),
            number(f64::from(c.b)),
            number(style.stroke.width.to_pt()),
            cap(style.stroke.cap),
            join(style.stroke.join),
            number(style.stroke.miter_limit)
        );
    }
    ops.push_str(&path_ops(&shape.path));
    let _ = writeln!(
        ops,
        "{}",
        paint_op(
            fill_alpha.is_some_and(|a| a > 0.0),
            stroke_alpha.is_some_and(|a| a > 0.0),
            shape.fill.map_or(FillRule::NonZero, |p| p.fill_rule),
        )
    );
    page.stream.extend_from_slice(ops.as_bytes());
}

/// Places an image in the unit square its `cm` establishes.
///
/// PDF draws an image XObject into the unit square, so the size is carried
/// entirely by the transform. The flip is because the scene's y runs down and
/// the image's rows run down with it, while the unit square's y runs up.
///
/// A figure the caller cannot embed leaves *nothing* behind: no operator, no
/// entry in [`Page::images`], and so no name in the page's resource dictionary
/// either. Writing the `Do` anyway left the stream naming a resource that was
/// not there, which is a malformed page rather than a page with a hole in it,
/// and cost the rest of the stream in the readers that stop at it.
fn draw_image(
    image: &stage_scene::Image,
    page: &mut Page,
    alpha: f32,
    embed: &mut dyn FnMut(ResourceId) -> bool,
) {
    let index = match page.images.iter().position(|id| *id == image.resource) {
        Some(index) => index,
        None => {
            if !embed(image.resource) {
                return;
            }
            page.images.push(image.resource);
            page.images.len() - 1
        }
    };
    let width = image.size.width.to_pt();
    let height = image.size.height.to_pt();

    // A figure inherits the opacity of every group above it, exactly as a shape
    // does. Without this a dimmed figure - which is what a state does to push
    // something into the background - exported at full strength, and the page
    // said something the presenter never showed.
    let state = alpha_state(page, Some(alpha), Some(alpha));
    let _ = writeln!(Ops(&mut page.stream), "q");
    if let Some(name) = state {
        let _ = writeln!(Ops(&mut page.stream), "/{name} gs");
    }
    let _ = writeln!(
        Ops(&mut page.stream),
        "{} 0 0 {} 0 {} cm\n/Im{index} Do\nQ",
        number(width),
        number(-height),
        number(height)
    );
}

/// The effective alpha of a paint under an inherited group opacity.
fn effective_alpha(paint: &Paint, inherited: f32) -> f32 {
    (paint.color.a * paint.opacity * inherited).clamp(0.0, 1.0)
}

/// Names an `ExtGState` for a pair of alphas, reusing one that already exists.
///
/// Returns `None` when everything the shape actually paints is opaque, which is
/// the overwhelming majority of nodes and needs no state at all. An absent fill
/// or stroke counts as opaque rather than as zero: a shape that is only stroked
/// would otherwise ask for a fill alpha of nothing, and get a graphics state
/// that changes what the *next* shape looks like.
fn alpha_state(page: &mut Page, fill: Option<f32>, stroke: Option<f32>) -> Option<String> {
    let quantise = |a: Option<f32>| (a.unwrap_or(1.0) * 1000.0).round() as u16;
    let key = (quantise(fill), quantise(stroke));
    if key == (1000, 1000) {
        return None;
    }
    let next = page.alphas.len();
    Some(page.alphas.entry(key).or_insert_with(|| format!("GS{next}")).clone())
}

/// The operator that paints a constructed path.
///
/// Without a newline: the caller writes one. Baking it into the literal is how
/// an automated edit once stripped it from every arm at once, and a content
/// stream whose fill operator ran into the next token is a page that draws
/// nothing at all.
fn paint_op(fill: bool, stroke: bool, rule: FillRule) -> &'static str {
    match (fill, stroke, rule) {
        (true, true, FillRule::EvenOdd) => "B*",
        (true, true, FillRule::NonZero) => "B",
        (true, false, FillRule::EvenOdd) => "f*",
        (true, false, FillRule::NonZero) => "f",
        (false, true, _) => "S",
        // Nothing to paint, but the path was constructed and must be consumed
        // or it leaks into whatever is drawn next.
        (false, false, _) => "n",
    }
}

/// A path as PDF construction operators.
///
/// Quadratics are raised to cubics: PDF has no quadratic operator, and the
/// standard elevation is exact rather than an approximation.
fn path_ops(path: &Path) -> String {
    let mut out = String::new();
    let mut points = path.points().iter().copied();
    let mut cursor = stage_core::Point::ZERO;
    let mut start = stage_core::Point::ZERO;

    for verb in path.verbs() {
        match verb {
            Verb::MoveTo => {
                let Some(p) = points.next() else { break };
                let _ = writeln!(out, "{} {} m", number(p.x.to_pt()), number(p.y.to_pt()));
                cursor = p;
                start = p;
            }
            Verb::LineTo => {
                let Some(p) = points.next() else { break };
                let _ = writeln!(out, "{} {} l", number(p.x.to_pt()), number(p.y.to_pt()));
                cursor = p;
            }
            Verb::QuadTo => {
                let (Some(c), Some(p)) = (points.next(), points.next()) else { break };
                // Exact degree elevation: the cubic controls sit two thirds of
                // the way from each endpoint towards the quadratic's control.
                let c1 = stage_core::Point::new(
                    cursor.x + (c.x - cursor.x) * (2.0 / 3.0),
                    cursor.y + (c.y - cursor.y) * (2.0 / 3.0),
                );
                let c2 = stage_core::Point::new(
                    p.x + (c.x - p.x) * (2.0 / 3.0),
                    p.y + (c.y - p.y) * (2.0 / 3.0),
                );
                let _ = writeln!(
                    out,
                    "{} {} {} {} {} {} c",
                    number(c1.x.to_pt()),
                    number(c1.y.to_pt()),
                    number(c2.x.to_pt()),
                    number(c2.y.to_pt()),
                    number(p.x.to_pt()),
                    number(p.y.to_pt())
                );
                cursor = p;
            }
            Verb::CubicTo => {
                let (Some(c1), Some(c2), Some(p)) = (points.next(), points.next(), points.next())
                else {
                    break;
                };
                let _ = writeln!(
                    out,
                    "{} {} {} {} {} {} c",
                    number(c1.x.to_pt()),
                    number(c1.y.to_pt()),
                    number(c2.x.to_pt()),
                    number(c2.y.to_pt()),
                    number(p.x.to_pt()),
                    number(p.y.to_pt())
                );
                cursor = p;
            }
            Verb::Close => {
                out.push_str("h\n");
                cursor = start;
            }
        }
    }
    out
}

/// A transform as PDF's six-number matrix.
fn matrix(t: Transform) -> String {
    format!(
        "{} {} {} {} {} {}",
        number(t.a),
        number(t.b),
        number(t.c),
        number(t.d),
        number(t.e.to_pt()),
        number(t.f.to_pt())
    )
}

/// PDF's line cap codes.
fn cap(cap: LineCap) -> u8 {
    match cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    }
}

/// PDF's line join codes.
fn join(join: LineJoin) -> u8 {
    match join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    }
}

/// The colour a page is cleared to, as PDF operators filling the whole page.
pub(crate) fn background(colour: Color, width: Abs, height: Abs) -> String {
    format!(
        "{} {} {} rg\n0 0 {} {} re\nf\n",
        number(f64::from(colour.r)),
        number(f64::from(colour.g)),
        number(f64::from(colour.b)),
        number(width.to_pt()),
        number(height.to_pt())
    )
}

/// Lets `write!` target the stream.
struct Ops<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for Ops<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}
