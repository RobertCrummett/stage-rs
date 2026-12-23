//! Turning evaluated content into scenes.
//!
//! This is the last step between a source file and something on screen:
//!
//! ```text
//! source -> parse -> evaluate -> Content -> [here] -> Scene -> renderer
//! ```
//!
//! # One scene per slide
//!
//! A `pagebreak` ends a scene and starts the next. §16 wants a retained scene
//! per slide, and §20 wants a slide's *states* to be modifications of one
//! scene rather than separate ones — so the split happens here, at the only
//! place that knows where the breaks are.
//!
//! # Absolute placement is the primary path
//!
//! §4.2 is explicit that `place` is a feature rather than an escape hatch, and
//! the decks bear that out: almost every element is placed against a corner
//! with an offset. Flow layout exists for the text *inside* those placements.
//!
//! # Assets are the caller's problem
//!
//! An `image` needs a decoded file with known dimensions, and §31 wants one
//! resource system rather than ad-hoc loading scattered about. So this takes a
//! resolver and calls it; nothing here opens a file.

use stage_core::{
    Abs, Color, Diagnostic, Diagnostics, Name, Paint, Path, PlaneMap, Point, Rect, ResourceId,
    Size, Span, Transform,
};
use stage_doc::{Content, Destination, HAlign, Item, Relative, TextStyle, VAlign};
use stage_scene::{Image, Scene, Shape};
use stage_text::{Cut, Font, FontChain, MathTable, Role, shape_in};

pub use stage_doc::Page;

/// What an image resolved to.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct ResolvedImage {
    /// The renderer's handle for the decoded file.
    pub resource: ResourceId,
    /// Its intrinsic size in pixels, so an aspect ratio can be preserved.
    pub pixels: Size,
    /// Pixels per inch, where the file said.
    ///
    /// This is what a figure written with no width is sized by. The decks
    /// write `image("Figures/PotassiumHistogram.png")` bare, and mean the five
    /// inches the file was exported at rather than the forty-three that reading
    /// its pixels as points would give.
    pub dpi: Option<f64>,
}

/// Resolves an authored path to a loaded asset.
///
/// Returning `None` produces a diagnostic naming the path; the slide still
/// renders without it, because a missing figure should not cost the talk.
pub trait Assets {
    /// Looks up a raster image.
    fn image(&mut self, path: &str) -> Option<ResolvedImage>;

    /// Opens a video and registers a texture for its frames.
    ///
    /// Separate from [`Assets::image`] because a video's texture starts empty
    /// and is filled by a decoder, while an image's is filled from the file
    /// that named it. The size reported is the frame size, which is what the
    /// aspect ratio comes from.
    fn video(&mut self, _path: &str) -> Option<ResolvedImage> {
        None
    }

    /// Looks up a *vector* figure.
    ///
    /// Separate from [`Assets::image`] because the two produce different
    /// things: a raster becomes one node holding a texture handle, while a
    /// figure becomes paths, groups and transforms in the scene — which is
    /// what §9 requires and what makes a diagram stay sharp when the camera
    /// moves into it (§18).
    ///
    /// Which one a file is should be decided by *reading* it rather than by its
    /// extension: the reference decks write `Figures/PieChart1.svg` for a file
    /// named `PieChart1.SVG`, and an extension is a claim rather than a fact.
    ///
    /// Defaulted so that an `Assets` with no figures — a test, a text-only
    /// measurement — need not mention them.
    fn figure(&mut self, _path: &str) -> Option<std::rc::Rc<stage_svg::Document>> {
        None
    }

    /// Registers bytes embedded inside a figure, returning a handle for them.
    ///
    /// An SVG `<image>` carries its own PNG, so there is no path to load it
    /// from. `key` identifies it stably — the figure's path and its position
    /// within it — so the same figure on several slides decodes once.
    fn embedded(&mut self, _key: &str, _data: &[u8]) -> Option<ResourceId> {
        None
    }
}

/// An `Assets` that finds nothing, for tests and for measuring text alone.
pub struct NoAssets;

impl Assets for NoAssets {
    fn image(&mut self, _path: &str) -> Option<ResolvedImage> {
        None
    }
}

/// The fonts a document is set in.
pub struct Fonts<'a> {
    /// The chain text and mathematics are drawn from.
    pub chain: &'a FontChain<'a>,
    /// The maths font and its `MATH` table.
    ///
    /// Separate from the chain because mathematics needs the *tables*, not just
    /// the outlines: every measurement in an equation comes from them, and a
    /// document without one cannot set mathematics at all.
    pub math: Option<&'a MathFont<'a>>,
}

/// A maths font together with the table that makes it one.
pub struct MathFont<'a> {
    /// The font.
    pub font: &'a Font<'a>,
    /// Its `MATH` table.
    pub table: &'a MathTable<'a>,
}

/// The scenes a document produced.
pub struct Rendered {
    /// One per slide, in order.
    pub slides: Vec<Scene>,
    /// The videos the deck placed, and what it takes to play them (§26).
    pub videos: Vec<VideoSlot>,
    /// The live regions the deck declared, and how to set them again (§24).
    pub live: Vec<Slot>,
    /// The page numbers the deck asked for, and how to set them again.
    ///
    /// Layout can only count *slides*: it is given one document and splits it
    /// on page breaks, and a slide's steps are resolved afterwards against the
    /// scene it produced. But a page number has to count what a reader counts,
    /// and a stepped slide is several pages of a handout. So the number is
    /// recorded the way a live region is, and the runtime sets it on each
    /// state -- which is §20's "a state may modify text", used for the one
    /// piece of text every slide has.
    pub counters: Vec<Slot>,
    /// The plots the deck drew, and how to draw each again over another range
    /// (§25).
    pub plots: Vec<PlotSlot>,
    /// Anything that went wrong.
    pub diagnostics: Diagnostics,
}

/// A video the deck placed.
///
/// The runtime opens the decoder and drives the clock; layout only says where
/// the frames go and which texture they go into. That split is what keeps a
/// codec out of the layout engine and a font out of the player.
#[derive(Clone, PartialEq, Debug)]
pub struct VideoSlot {
    /// Where the frames are, as the deck wrote it.
    pub path: String,
    /// Which slide it is on, so a video off screen need not be decoded.
    pub slide: usize,
    /// The node that draws it.
    pub node: stage_core::NodeId,
    /// The texture its frames are written into.
    pub resource: ResourceId,
    /// Frames a second.
    pub fps: f64,
    /// What it does on its own.
    pub playback: stage_doc::Playback,
}

/// A live region, and everything needed to lay it out again.
///
/// The point of recording this is §24's distinction. An update that changes a
/// *measurement* — what a label says, and so how wide it is — has to go back
/// through the shaper, and the shaper needs to know the style and the space.
/// Keeping that here, per region, is what lets an update rebuild one subtree
/// rather than the slide around it.
#[derive(Clone, PartialEq, Debug)]
pub struct Slot {
    /// What a program calls it.
    pub name: String,
    /// Which slide it is on.
    pub slide: usize,
    /// The group whose children are replaced.
    pub node: stage_core::NodeId,
    /// The space it was laid out in.
    pub frame: Frame,
    /// The style in force where it was written.
    pub style: TextStyle,
    /// How a bare number is written.
    pub format: stage_doc::Format,
    /// What the deck put there, used as a template.
    ///
    /// An update replaces the value *inside* it rather than replacing it, so
    /// the typeface, colour, axes and legend the deck chose all survive.
    pub template: Content,
}

/// A plot the deck drew, and everything needed to draw it again.
///
/// The point of recording this is that a plot is a window onto data (§25):
/// looking at a different part of it means lowering the same model over
/// different ranges, and that needs what the first lowering had — the model,
/// the space, and the style its labels are set in. Keeping it here, per plot,
/// is what lets a wheel notch redraw one plot rather than the slide around it,
/// which is the same bargain a live region makes (§24).
#[derive(Clone, PartialEq, Debug)]
pub struct PlotSlot {
    /// Which slide it is on.
    pub slide: usize,
    /// The group everything it draws is under.
    pub node: stage_core::NodeId,
    /// The space it was laid out in.
    pub frame: Frame,
    /// The style in force where it was written.
    pub style: TextStyle,
    /// What the deck asked for.
    pub plot: stage_doc::Plot,
    /// The resource of each of its figures, in [`stage_doc::Plot::images`]'s
    /// order, or `None` for one that could not be loaded.
    ///
    /// Resolved once, when the deck is laid out, and kept: a resource is a
    /// handle into the deck's own registry, and a plot drawn again over new
    /// ranges is drawn by a layout that has a registry of its own.
    pub images: Vec<Option<stage_core::ResourceId>>,
}

/// What laying a region out again produced.
pub struct Relaid {
    /// Whatever went wrong, which for a live update is usually nothing — the
    /// content is a run of text this module just built.
    pub diagnostics: Diagnostics,
    /// The plots under the region, which are new nodes now.
    ///
    /// A live region's children are replaced when it is set, so a plot inside
    /// one is a different node afterwards and whoever was holding the old
    /// [`PlotSlot`] is holding a handle to nothing. Each comes back with
    /// `slide` at zero: only the caller knows which slide the region is on.
    pub plots: Vec<PlotSlot>,
}

/// Sets a live region's contents again, in the place it already occupies.
///
/// §24's other half. The slot remembers the style and the space, so this is a
/// layout of one subtree rather than of a slide: nothing around it moves, no
/// unrelated text is reshaped, and the region keeps the identity a camera or a
/// state addresses it by.
pub fn relay_out(
    scene: &mut Scene,
    slot: &Slot,
    content: &Content,
    page: &Page,
    fonts: &Fonts<'_>,
    assets: &mut dyn Assets,
) -> Relaid {
    let mut renderer = Renderer::new(page, fonts, assets);
    scene.clear_children(slot.node);
    renderer.lay_out(scene, Some(slot.node), content, slot.frame, &slot.style);
    Relaid { diagnostics: renderer.diagnostics, plots: renderer.plots }
}

/// Draws a plot again over another part of its data, in the place it already
/// occupies.
///
/// What zooming a plot is (§25): everything under its node is replaced by the
/// same model lowered over `view`'s ranges, so the ticks are chosen again for
/// what is now showing and nothing is magnified. [`stage_doc::plot::View::WHOLE`]
/// puts it back as the deck gave it.
///
/// Says nothing about what it could not draw. A view with no data in it is
/// where somebody looked, not a mistake in the deck, and whatever *was* wrong
/// with the plot was reported when the deck was compiled.
pub fn replot(
    scene: &mut Scene,
    slot: &PlotSlot,
    view: &stage_doc::plot::View,
    page: &Page,
    fonts: &Fonts<'_>,
    assets: &mut dyn Assets,
) -> crate::plot::PlotStats {
    let mut renderer = Renderer::new(page, fonts, assets);
    scene.clear_children(slot.node);
    renderer.plot_into(scene, slot.node, &slot.plot, &slot.images, view, slot.frame, &slot.style)
}

/// Lays out a document and builds its scenes.
pub fn render(
    content: &Content,
    page: &Page,
    fonts: &Fonts<'_>,
    assets: &mut dyn Assets,
) -> Rendered {
    let mut renderer = Renderer::new(page, fonts, assets);
    renderer.run(content);
    Rendered {
        slides: renderer.slides,
        live: renderer.live,
        counters: renderer.counters,
        plots: renderer.plots,
        videos: renderer.videos,
        diagnostics: renderer.diagnostics,
    }
}

struct Renderer<'a> {
    page: Page,
    /// How many slides the document will produce.
    ///
    /// Counted before any are laid out, so `counter("total")` can be answered
    /// on the first slide as well as the last. Page breaks are already in
    /// hand; the alternative — laying every slide out twice — would cost the
    /// whole document to learn one number.
    total_slides: usize,
    fonts: &'a Fonts<'a>,
    assets: &'a mut dyn Assets,
    diagnostics: Diagnostics,
    slides: Vec<Scene>,
    /// The live regions found so far, in the order they were laid out.
    live: Vec<Slot>,
    counters: Vec<Slot>,
    /// The plots found so far, in the order they were laid out.
    plots: Vec<PlotSlot>,
    /// The videos found so far.
    videos: Vec<VideoSlot>,
    /// Which character each maths glyph draws, and where the maths font sits.
    ///
    /// Built at most once per document and only when an equation is actually
    /// laid out, because inverting a `cmap` costs the size of the table and
    /// most decks have no mathematics in them at all.
    speech: Option<(u16, std::collections::HashMap<u16, char>)>,
    /// Whether this pass is measuring rather than drawing.
    ///
    /// Measuring lays content out into a throwaway scene to find out how big it
    /// is, and a placed block does it before laying itself out for real. So a
    /// live region inside one was recorded four times, and the handle recorded
    /// pointed into a scene that had already been dropped.
    measuring: bool,
    /// How many containers deep this pass currently is. See [`MAX_DEPTH`].
    depth: u32,
    /// Whether the depth cap has already been reported for this document.
    said_too_deep: bool,
    /// Whether a text size that cannot be set has already been reported.
    said_bad_size: bool,
    /// Counter names complained about, so each is said once.
    said_counters: Vec<String>,
    /// Sizes already measured, so a container is not laid out twice per level.
    ///
    /// # Why this is here at all
    ///
    /// Measuring means laying out — there is deliberately no second
    /// implementation to drift (see `measure_content`) — so anything that is
    /// measured *and* drawn is laid out twice, and a thing that holds a thing
    /// pays that twice over. Only `Item::Box` escaped it, by being drawn first
    /// and reporting the size it took; everything else doubled at every level.
    /// Measured, before this existed: 22 nested `tag(..)` took 13.9 s and eight
    /// nested lists around a 400-shape leaf took 43.3 s, both rising by a
    /// factor of four per level.
    ///
    /// A cache turns that into one measuring pass per level rather than one per
    /// level per level, and — unlike drawing first — it cannot change a single
    /// number, because a hit returns exactly what the miss computed.
    ///
    /// # Why keying on an address is sound here
    ///
    /// The document is borrowed for the whole of a render and never mutated, so
    /// an `Item` keeps its address throughout. The one thing that could have
    /// broken that was `run` copying each slide's items into a fresh `Content`
    /// — a freed copy's address could come back as a different item's — and it
    /// no longer copies. The cache is cleared per slide anyway, both for that
    /// and because `counter("page")` reads a different number on each.
    ///
    /// **A plot's words are the exception**, and are laid out with the cache
    /// off (`fresh_measures`). A plot is drawn from a copy when it has a series
    /// nobody coloured (`plot::lower`), so its title and axis labels live on
    /// the stack, or in a vector freed when the plot is done -- and the next
    /// plot's copy is made at the same address. Its title was then taken to
    /// be the last one's width, and centred by it.
    measured: std::collections::HashMap<MeasureKey, (TextStyle, Size)>,
    /// Whether `measured` is in use: not while laying out what is not the
    /// document's own (see there).
    fresh_measures: bool,
    /// How far the first line of the block laid out last was moved down.
    ///
    /// Left here by `lay_out_items` when it finishes a block, for the caller
    /// that has just laid one out to read: a block nested inside finishes
    /// first, so what remains is the outermost block's. A list reads it to
    /// put its marker on the item's first baseline (see `Line::first_down`).
    first_down: Abs,
    /// How far below its top the block just laid out has its first baseline,
    /// if anything on its first line has one (see `Line::first_base`).
    first_base: Option<Abs>,
}

/// Where a number that is not one comes from.
const NOT_A_NUMBER: &str = "a value computed from data is a NaN when something was divided by \
                            nothing, and infinite when it was too large";

/// How deep layout will descend into content before it stops and says so.
///
/// Generous: the deepest thing any real deck nests is a figure inside a box
/// inside a placement inside a tag, which is four. A thousand is a helper that
/// wraps its own result, and reaching it used to abort the process — a stack
/// overflow is not a panic, cannot be caught, and leaves no diagnostic and no
/// window. Measured before the cap: a chain of plain boxes overflowed a 2 MiB
/// stack somewhere between 500 and 1000.
const MAX_DEPTH: u32 = 256;

/// What a cached measurement was of.
///
/// The address alone is not enough: an `Item` and the `Content` inside some
/// *other* item are separate allocations and could share one, so which of the
/// two it is has to be part of the key.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum Measured {
    /// One item, measured on its own by `measure_item`.
    Item(usize),
    /// A run of content, measured by `measure_content`.
    Content(usize),
}

/// What a measurement depended on, so a second one can reuse it.
///
/// The space is part of the key because content measured in a narrow frame
/// wraps differently, and the alignment is because `measure_content` keeps the
/// frame's alignment (it drops only the origin and the align width). The style
/// is not in the key but is stored beside the answer and compared: a miss on it
/// simply recomputes, which is correct rather than merely cheap.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
struct MeasureKey {
    what: Measured,
    width: u64,
    height: u64,
    align: u8,
}

impl MeasureKey {
    fn new(what: Measured, available: Size, align: HAlign) -> Self {
        Self {
            what,
            width: available.width.to_pt().to_bits(),
            height: available.height.to_pt().to_bits(),
            align: match align {
                HAlign::Left => 0,
                HAlign::Center => 1,
                HAlign::Right => 2,
            },
        }
    }
}

/// The box content is being laid out inside.
///
/// Public because a live region records the one it was laid out in, so that
/// setting its text again puts it in the same place and wraps it the same way
/// (§24). Its fields stay private: nothing outside constructs one.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Frame {
    /// Where the box sits in the scene's coordinates.
    origin: Point,
    /// How big it is, for resolving relative lengths and alignments.
    size: Size,
    /// How lines of text sit within it.
    ///
    /// Threaded rather than carried on each item, because it is a property of
    /// the *container*: `place(top+center)` centres the block it places and
    /// centres the lines inside it, which is what the reference decks' title
    /// slide relies on and what a reader sees first.
    align: HAlign,
    /// The width lines are aligned within, when that is known.
    ///
    /// Deliberately *not* `size.width`. Those are two different widths and
    /// conflating them breaks one or the other:
    ///
    /// - Text **wraps** against `size.width`, which for a placed block is
    ///   whatever space is left from its origin to the page edge. Using the
    ///   measured width instead would let the act of measuring change where
    ///   text wraps.
    /// - Text **aligns** within the width of the thing containing it. For a
    ///   placed block there is no such width, and aligning against the space
    ///   left to the page edge pushed the decks' bottom-right page number clean
    ///   off the page — the slack it measured was the distance to an edge
    ///   rather than the width of anything.
    ///
    /// Laying a shrink-to-fit box's body out in its own measured width would
    /// make both agree, and was tried: the re-wrap is unstable, because a line
    /// measured as exactly the widest can end a hair over it and lose its last
    /// word to the next line.
    ///
    /// So a box wraps in the space available and aligns within the width it
    /// turned out to be, and `None` means the container does not know.
    align_width: Option<Abs>,
}

impl Frame {
    /// Where the box sits in the scene's coordinates.
    ///
    /// Public because a `Slot` carries the frame it was laid out in, and a test
    /// asking "did layout put this in the same place on every page" needs to
    /// ask the frame rather than the glyphs — a glyph's bounds carry its own
    /// shape, and a `3` overshoots a `1`.
    pub fn origin(&self) -> Point {
        self.origin
    }

    fn page(page: &Page) -> Self {
        Self {
            origin: Point::new(page.margin, page.margin),
            size: Size::new(page.width - page.margin * 2.0, page.height - page.margin * 2.0),
            align: HAlign::Left,
            align_width: Some(page.width - page.margin * 2.0),
        }
    }

    /// The same frame at a new origin and size, keeping how it aligns.
    fn at(&self, origin: Point, size: Size) -> Self {
        Self { origin, size, align: self.align, align_width: self.align_width }
    }
}

impl<'a> Renderer<'a> {
    /// A renderer with nothing laid out yet.
    fn new(page: &Page, fonts: &'a Fonts<'a>, assets: &'a mut dyn Assets) -> Self {
        Self {
            page: page.clone(),
            total_slides: 1,
            fonts,
            assets,
            diagnostics: Diagnostics::new(),
            slides: Vec::new(),
            live: Vec::new(),
            counters: Vec::new(),
            plots: Vec::new(),
            videos: Vec::new(),
            speech: None,
            measuring: false,
            depth: 0,
            said_too_deep: false,
            said_bad_size: false,
            said_counters: Vec::new(),
            measured: std::collections::HashMap::new(),
            fresh_measures: false,
            first_down: Abs::ZERO,
            first_base: None,
        }
    }
}

impl Renderer<'_> {
    fn run(&mut self, content: &Content) {
        let breaks = content.items.iter().filter(|i| matches!(i, Item::Pagebreak)).count();
        self.total_slides = breaks + 1;
        self.check_page();

        // Split on page breaks first, so each slide is laid out independently.
        //
        // By *slice*, not by copy. This used to clone every item of every slide
        // into a fresh `Content` before laying it out, which is a deep copy of
        // the whole document — and `Item`'s derived `Clone` recurses, so a deck
        // nested a couple of thousand deep overflowed the stack here, before
        // layout had seen a thing. Slices cost nothing and cannot recurse.
        let mut start = 0usize;
        for (index, item) in content.items.iter().enumerate() {
            if matches!(item, Item::Pagebreak) {
                self.emit(&content.items[start..index]);
                start = index + 1;
            }
        }
        // The trailing slide, and an empty document still gets one page.
        if start < content.items.len() || self.slides.is_empty() {
            self.emit(&content.items[start..]);
        }
    }

    /// A resolved dimension, made usable (§34).
    ///
    /// One check for every rectangle whose size comes out of an author's
    /// arithmetic: a figure, a video, a pane. A relative width is a fraction of
    /// a frame the deck never sees, so `percent(-10.0)` and a width computed
    /// from a data file are both numbers nobody looked at — and a negative or
    /// non-finite one draws a rectangle with its right edge left of its left,
    /// which every consumer declines in silence. `Item::Box` has said this for
    /// its own three measurements for a while; this is the same sentence for
    /// everything else, in the one place they all resolve.
    ///
    /// Clamped to nothing rather than dropped, so whatever else is on the slide
    /// still appears and keeps its place.
    fn usable(&mut self, value: Abs, what: &str, whose: &str) -> Abs {
        if value.to_pt().is_finite() && value >= Abs::ZERO {
            return value;
        }
        if !self.measuring {
            // Two different mistakes, and they are told apart. A NaN or an
            // infinity used to be reported as "cannot be negative ... it came
            // to NaNin", which sends an author looking for a minus sign in
            // arithmetic that divided by nothing.
            let diagnostic = if value.to_pt().is_finite() {
                Diagnostic::error(Span::DETACHED, format!("{whose} {what} cannot be negative"))
                    .with_note(format!(
                        "it came to {:.3}in; nothing was used instead",
                        value.to_inches()
                    ))
                    .with_help("give it zero or more, or leave it out")
            } else {
                Diagnostic::error(Span::DETACHED, format!("{whose} {what} must be a finite length"))
                    .with_note(format!(
                        "it came to {}; nothing was used instead",
                        value.to_pt()
                    ))
                    .with_help(
                        "a length computed from data is a NaN when something was divided by                          nothing -- give it a number, or leave it out",
                    )
            };
            self.diagnostics.push(diagnostic);
        }
        Abs::ZERO
    }

    /// How far a placement is moved, or nowhere if that is not a number.
    ///
    /// `usable` without its other half: an offset may be negative. One that
    /// was a NaN put the whole placement nowhere, and `check` called the slide
    /// clean (§34).
    fn somewhere(&mut self, value: Abs, which: &str, wrote: &Option<stage_core::Origin>) -> Abs {
        if value.is_finite() {
            return value;
        }
        if !self.measuring {
            let where_ = wrote.as_ref().map_or_else(String::new, |o| format!(" at {o}"));
            self.diagnostics.push(
                Diagnostic::error(
                    Span::DETACHED,
                    format!("the distance {which} given to `place`{where_} is not a number"),
                )
                .with_note(format!("it came to {}; it was not moved {which}", value.to_pt()))
                .with_help(NOT_A_NUMBER),
            );
        }
        Abs::ZERO
    }

    /// The same for a number with no unit, with what to use instead.
    fn a_number(&mut self, value: f64, what: &str, instead: f64) -> f64 {
        if value.is_finite() {
            return value;
        }
        if !self.measuring {
            self.diagnostics.push(
                Diagnostic::error(Span::DETACHED, format!("{what} must be a number"))
                    .with_note(format!("it came to {value}"))
                    .with_help(NOT_A_NUMBER),
            );
        }
        instead
    }

    /// The size an em is, where this style is in force.
    ///
    /// One place, because every length a deck writes may be in ems and every
    /// site that resolves one has to agree on what that is. Several of them
    /// used to resolve with no size at all (`Relative::resolve`), which drops
    /// the em part in silence: a box `em(20.0)` wide was a box of no width.
    fn em(&self, style: &TextStyle) -> Abs {
        size_of(&self.page.text.merge(style))
    }

    /// The same for an optional dimension, which is the shape a figure states.
    fn usable_opt(
        &mut self,
        value: Option<Relative>,
        along: Abs,
        em: Abs,
        what: &str,
        whose: &str,
    ) -> Option<Abs> {
        value.map(|value| self.usable(value.resolve_with(along, em), what, whose))
    }

    /// Says what is unusable about the page itself (§34, §5.1).
    ///
    /// A page with no width is not a small page: everything downstream divides
    /// by it — the driver's `scale = width / page_width` most visibly — and a
    /// zero or a NaN there produces an infinity or a blank window with nothing
    /// said. The same for a margin wider than half the page, which leaves a
    /// content box with its right edge left of its left one.
    ///
    /// Reported here rather than at `Deck::size`, for the reason
    /// `Item::Box`'s own check is: this is the layer that turns the numbers
    /// into a frame, and it is the only one that sees them all together.
    fn check_page(&mut self) {
        let default = Page::default();
        for (what, value, fallback) in [
            ("width", &mut self.page.width, default.width),
            ("height", &mut self.page.height, default.height),
        ] {
            if value.to_pt().is_finite() && *value > Abs::ZERO {
                continue;
            }
            self.diagnostics.push(
                Diagnostic::error(
                    Span::DETACHED,
                    format!("a page's {what} must be a positive length"),
                )
                .with_note(format!(
                    "it was {:.3}in; the deck was set on a {:.0} x {:.0} in page instead",
                    value.to_inches(),
                    default.width.to_inches(),
                    default.height.to_inches(),
                ))
                .with_help("`Deck::size(inches(16.0), inches(9.0))` is the usual page"),
            );
            *value = fallback;
        }

        // Half the *smaller* side, so that a margin can never eat a page in
        // either direction. At exactly half there is no room left, which is
        // honest: the deck asked for none.
        let limit = self.page.width.min(self.page.height) / 2.0;
        let margin = self.page.margin;
        if !margin.to_pt().is_finite() || margin < Abs::ZERO || margin > limit {
            self.diagnostics.push(
                Diagnostic::error(
                    Span::DETACHED,
                    "a page's margin must be between nothing and half the page".to_string(),
                )
                .with_note(format!(
                    "it was {:.3}in on a {:.2} x {:.2} in page; {:.3}in was used instead",
                    margin.to_inches(),
                    self.page.width.to_inches(),
                    self.page.height.to_inches(),
                    limit.to_inches(),
                ))
                .with_help("a margin is kept clear at every edge, so it is counted twice"),
            );
            self.page.margin =
                if margin.to_pt().is_finite() && margin > Abs::ZERO { limit } else { Abs::ZERO };
        }
    }

    fn emit(&mut self, content: &[Item]) {
        // Measurements are keyed by where an item *is* (see `MeasureKey`), so
        // they cannot outlive the pass that took them: the numbers depend on
        // the slide being counted, and nothing guarantees two slides do not
        // reuse an address.
        self.measured.clear();
        let mut scene = Scene::new();
        if let Some(fill) = self.page.fill {
            let rect =
                Rect::from_origin_size(Point::ZERO, Size::new(self.page.width, self.page.height));
            scene.add_shape(None, Shape::filled(Path::rect(rect), Paint::solid(fill)));
        }
        let frame = Frame::page(&self.page);
        let style = self.page.text.clone();
        self.lay_out_items(&mut scene, None, content, frame, &style);
        self.locate_plots(&mut scene);
        self.slides.push(scene);
    }

    /// Boxes, on every plot of the slide just laid out that locates another
    /// (`Plot::locates`), what that plot is showing as the deck gave it.
    ///
    /// Once the slide is finished rather than as each plot is drawn, because
    /// the whole survey is as likely to come before its close-up as after it,
    /// and the box is a fact about the close-up. Read from what the close-up
    /// *drew* -- its ranges as they are on its node -- rather than worked out
    /// again from its model, so the box is exactly the ground the close-up
    /// shows, padding and all, and the runtime's later boxes (which can only
    /// read what was drawn) are the same arithmetic.
    fn locate_plots(&mut self, scene: &mut Scene) {
        let slide = self.slides.len();
        let here: Vec<usize> =
            (0..self.plots.len()).filter(|&index| self.plots[index].slide == slide).collect();
        for &index in &here {
            let Some(name) = self.plots[index].plot.locates.clone() else { continue };
            let target = here.iter().copied().find(|&other| {
                other != index && self.plots[other].plot.name.as_deref() == Some(name.as_str())
            });
            let Some(target) = target else {
                // The box is the whole of what the plot was asked to do beyond
                // being a plot, and without this its absence says nothing.
                self.diagnostics.push(
                    Diagnostic::warning(
                        Span::DETACHED,
                        format!("a plot locates `{name}`, and no plot on its slide is called that"),
                    )
                    .with_note("it was drawn without a box")
                    .with_help(
                        "name the close-up with `.name(..)`, on the same slide as the plot that \
                         boxes it",
                    ),
                );
                continue;
            };
            // A map that cannot be undone could draw a box but never steer
            // one: a drag could not be taken back into the close-up's units.
            if let Some(map) = self.plots[index].plot.locates_map
                && !map.is_invertible()
            {
                self.diagnostics.push(
                    Diagnostic::error(
                        Span::DETACHED,
                        format!(
                            "a plot locates `{name}` through the matrix {:?}, which cannot be \
                             undone (determinant {})",
                            map.matrix,
                            map.determinant()
                        ),
                    )
                    .with_note("it was drawn without a box")
                    .with_help(
                        "`locates_mapped` needs a matrix with a non-zero determinant and finite \
                         numbers: a rotation, a scaling, or both",
                    ),
                );
                continue;
            }
            let shown = scene
                .get(self.plots[target].node)
                .and_then(|node| node.plot.as_deref())
                .filter(|drawn| drawn.is_drawn())
                .map(|drawn| [drawn.x.0, drawn.x.1, drawn.y.0, drawn.y.1]);
            // A close-up that drew nothing has said why already; a box around
            // nothing would only add a second rectangle to puzzle over.
            let Some(shown) = shown else { continue };
            self.plots[index].plot.located = Some(shown);
            let slot = self.plots[index].clone();
            scene.clear_children(slot.node);
            // Not reported again: whatever this plot could not draw was said
            // when it was drawn without its box, a moment ago.
            let whole = stage_doc::plot::View::WHOLE;
            self.plot_into(
                scene,
                slot.node,
                &slot.plot,
                &slot.images,
                &whole,
                slot.frame,
                &slot.style,
            );
        }
    }

    /// Lays out content inside a frame, appending to `parent`.
    /// Returns how wide the content turned out to be, by the pen.
    fn lay_out(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        content: &Content,
        frame: Frame,
        style: &TextStyle,
    ) -> Size {
        self.lay_out_items(scene, parent, &content.items, frame, style)
    }

    /// The same, over a slice of items.
    ///
    /// Split out so that a slide can be laid out from a *range* of the
    /// document's own items rather than from a copy of them; see `run`.
    fn lay_out_items(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        content: &[Item],
        frame: Frame,
        style: &TextStyle,
    ) -> Size {
        // One pen for the whole container, shared by everything that flows.
        //
        // Text runs are gathered so a run of words becomes lines rather than a
        // node per word, but the pen outlives each run: a box, an image or an
        // equation sitting between two runs sits *on the line*, and the words
        // after it continue past it. Giving each run its own pen was why
        // `box[A] #h(0.3in) $x$` drew the equation on top of the box.
        //
        // `place` is the exception, and the only one: §4.2 makes absolute
        // positioning first-class, so a placed item ignores the pen entirely
        // and does not move it.
        let mut pen = Point::ZERO;
        let mut line_height = Abs::ZERO;
        let mut line = Line::new(scene, parent, Abs::ZERO);
        let align = self.page.text.merge(style).align.unwrap_or(frame.align);
        self.flowing(scene, parent, content, frame, style, &mut pen, &mut line_height, &mut line);
        line.finish(scene, frame, align, pen.x);
        self.first_down = line.first_down.unwrap_or(Abs::ZERO);
        self.first_base = line.first_base;
        // The space the flow *claimed*, which is not the same as the space its
        // ink happens to occupy. See `measure_content`.
        Size::new(line.widest, pen.y + line_height)
    }

    /// Lays content out into an existing line, sharing the caller's pen.
    ///
    /// Split from `lay_out` so that a *transparent* item — one that changes how
    /// its contents are drawn but occupies no space of its own — can recurse
    /// into the same line rather than becoming a box on it.
    ///
    /// That distinction is not cosmetic. A style scope routed through the
    /// inline path is measured as a unit and placed at the pen, and its own
    /// lines are then aligned against a frame anchored at that pen. A centred
    /// sentence with a coloured phrase in it drew the phrase on top of its own
    /// prose.
    ///
    /// # The one place nesting is counted
    ///
    /// Every way of descending into content arrives here: a box, a placement, a
    /// list, a tag, a fade and a scope all reach their contents through
    /// `positioned` and `lay_out`, and both of those end in this. So this is
    /// where [`MAX_DEPTH`] is spent, and spending it anywhere else would be
    /// spending it twice.
    #[allow(clippy::too_many_arguments)]
    fn flowing(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        content: &[Item],
        frame: Frame,
        style: &TextStyle,
        pen: &mut Point,
        line_height: &mut Abs,
        line: &mut Line,
    ) {
        if self.depth >= MAX_DEPTH {
            self.report_too_deep();
            return;
        }
        self.depth += 1;
        self.flowing_inner(scene, parent, content, frame, style, pen, line_height, line);
        self.depth -= 1;
    }

    /// Says once that content was nested past what layout will descend into.
    ///
    /// A warning rather than an error, and the slide still draws down to the
    /// cap: §34 wants a diagnostic, and the alternative here is not a wrong
    /// slide but an aborted process — a stack overflow is not a panic and
    /// cannot be caught, so there would be no diagnostic at all and no talk
    /// either.
    fn report_too_deep(&mut self) {
        if self.measuring || self.said_too_deep {
            return;
        }
        self.said_too_deep = true;
        self.diagnostics.push(
            Diagnostic::warning(
                Span::DETACHED,
                format!("content is nested more than {MAX_DEPTH} levels deep"),
            )
            .with_note("everything below that level was left off the slide")
            .with_help(
                "this is almost always a helper that wraps its own result -- a slide does not \
                 nest this far by hand",
            ),
        );
    }

    /// What [`Self::flowing`] does once the nesting has been accounted for.
    #[allow(clippy::too_many_arguments)]
    fn flowing_inner(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        content: &[Item],
        frame: Frame,
        style: &TextStyle,
        pen: &mut Point,
        line_height: &mut Abs,
        line: &mut Line,
    ) {
        let mut flow: Vec<&Item> = Vec::new();

        for item in content {
            match item {
                Item::Text { .. }
                | Item::Space
                | Item::Spacing { .. }
                | Item::Counter { .. }
                | Item::Linebreak
                | Item::Parbreak => {
                    flow.push(item);
                }
                Item::Placed { .. } => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    self.positioned(scene, parent, item, frame, style);
                }
                // Transparent: they change how their contents are drawn and
                // occupy no space themselves, so their contents join this line.
                Item::Styled { style: own, body } => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    let merged = style.merge(own);
                    self.flowing(
                        scene,
                        parent,
                        &body.items,
                        frame,
                        &merged,
                        pen,
                        line_height,
                        line,
                    );
                }
                // A wrapper around content that occupies no space in flow is
                // itself out of flow, and goes where `Item::Placed` goes -- to
                // the frame, not to the pen.
                //
                // Without this a tag was measured and drawn as an inline block,
                // so `tag(name, place(...))` positioned the placement relative
                // to the pen rather than to its anchor, and a *second* tagged
                // placement landed the height of the first below it, off the
                // bottom of the page. A step that swapped one figure for
                // another then showed nothing, with no diagnostic, because
                // nothing about it was invalid. Naming a thing must not move
                // it (§16, §17).
                Item::Tagged { name, body, origin } if out_of_flow(&body.items) => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    let group = self.named_group(scene, parent, name, "", *origin);
                    self.lay_out(scene, Some(group), body, frame, style);
                }
                Item::Faded { alpha, body } if out_of_flow(&body.items) => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    let group = scene.add_group(parent);
                    let alpha = self.a_number(*alpha, "an opacity", 1.0);
                    scene.set_opacity(group, alpha as f32);
                    self.lay_out(scene, Some(group), body, frame, style);
                }
                // A link is a wrapper like the two above, and was left out of
                // this for no reason but that nobody had written two linked
                // placements. Two of them displaced each other: the second was
                // measured as an inline block and started at the pen, which the
                // first had already advanced by its own width -- so with
                // `Bottom + Right` anchors it landed off the page, clickable
                // and invisible. Naming a thing must not move it (§16), and
                // neither must making it clickable (§13).
                Item::Link { to, body } if out_of_flow(&body.items) => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    let group = scene.add_group(parent);
                    self.lead(scene, group, to);
                    self.lay_out(scene, Some(group), body, frame, style);
                }
                // And a turn. A rotated placement is still a placement: taken
                // as an inline block it was measured and drawn at the pen, so
                // its anchor was the pen rather than the frame, and a second
                // one started the width of the first further along.
                Item::Rotate { body, .. } if out_of_flow(&body.items) => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    self.positioned(scene, parent, item, frame, style);
                }
                Item::Group(inner) => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    self.flowing(scene, parent, &inner.items, frame, style, pen, line_height, line);
                }
                inline => {
                    if !flow.is_empty() {
                        self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
                        flow.clear();
                    }
                    self.inline(scene, parent, inline, frame, style, pen, line_height, line);
                }
            }
        }
        if !flow.is_empty() {
            self.flow(scene, parent, &flow, frame, style, pen, line_height, line);
        }
    }

    /// Lays out one non-text item at the pen, and advances it.
    ///
    /// Measured first, because where it goes depends on whether it fits on the
    /// line. Measuring costs a scratch layout; `place` already pays that, and
    /// the alternative is not knowing how far to advance.
    ///
    /// Items sit with their tops on the line rather than their baselines. A
    /// shared baseline is what `align(horizon)` is for and is the better
    /// eventual answer; top alignment is what the decks' inline boxes want,
    /// since those are panels and figures rather than letters.
    #[allow(clippy::too_many_arguments)]
    fn inline(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        item: &Item,
        frame: Frame,
        style: &TextStyle,
        pen: &mut Point,
        line_height: &mut Abs,
        line: &mut Line,
    ) {
        // Drawn first, at the line's own origin, and *then* measured from what
        // it drew. Measuring first means laying the item out twice -- once into
        // a scratch scene to find its size and once for real -- and since
        // measuring an item that contains items means laying those out twice
        // too, the work doubled at every level of nesting. Ten nested boxes
        // took forty-four seconds.
        //
        // Nothing about the result changes: an inline item is laid out in a
        // frame of the *full* width wherever the pen happens to be, so where it
        // is drawn does not affect how it wraps inside itself. Only the group's
        // transform depends on the pen, and a transform can be set afterwards.
        // A box is drawn first and reports the size it took; everything else is
        // measured first and drawn after.
        //
        // The asymmetry is the point. Measuring means laying out, so an item
        // that is measured *and* drawn is laid out twice -- and a box holding a
        // box pays that twice over, which is what made nested boxes cost
        // exponentially. Only a box has the problem, because only a box holds
        // arbitrary content whose size it must discover; a figure, an equation
        // or a plot is measured by asking it.
        let drawn_first = matches!(item, Item::Box { .. });
        let mut held = None;
        let mut first_base = None;
        let size = if drawn_first {
            let group = scene.add_group(Some(line.group));
            self.first_base = None;
            let size = self
                .positioned(scene, Some(group), item, frame.at(frame.origin, frame.size), style)
                .unwrap_or_default();
            first_base = self.first_base.take();
            held = Some(group);
            size
        } else {
            self.measure_item(item, frame.size, style)
        };

        // Wrap before drawing, so a figure that does not fit starts its own
        // line instead of running off the edge.
        let merged = self.page.text.merge(style);
        let align = merged.align.unwrap_or(frame.align);
        line.claim(align);
        line.claim_valign(merged.valign);
        if pen.x > Abs::ZERO && pen.x + size.width > frame.size.width {
            let rise = line.wrap(scene, parent, frame, align, pen.x);
            *pen = Point::new(Abs::ZERO, pen.y + rise + *line_height + self.leading(style));
            *line_height = Abs::ZERO;
            // An item drawn before the wrap was decided is under the line it
            // was begun on, and belongs on the one just started. This is not
            // what made the reference images move -- that was the size a box
            // measures as -- but it is wrong on its own terms: the item would
            // keep the old line's alignment and sit on the wrong row.
            if let Some(group) = held {
                scene.reparent(group, line.group);
            }
        }

        // An item with a baseline of its own is hung from the text's baseline
        // rather than from the top of the line. Inline mathematics is the case
        // that needs it: a gamma is barely taller than an x, and hanging it
        // from the top of the line floats it above the sentence it belongs to.
        //
        // The shift goes *negative* when the expression is taller than a
        // capital -- `sigma^2` is, because the superscript rises above the cap
        // -- and that used to be clamped away, on the reasoning that a line
        // cannot grow upwards once the line above it has been placed. True,
        // and the wrong conclusion: clamping puts the expression's *top* on
        // the line and drops its baseline below the sentence, which is exactly
        // what a reader sees as a sigma hanging under the words.
        //
        // A line grows upward by moving its own baseline *down*, which is what
        // every typesetter does and what `Line::rises` records. The relative
        // positions inside the line are untouched; the whole line sits lower.
        let cap = self.cap_height(&merged);
        let ascent = self.item_baseline(item, style);
        let shift = ascent.map_or(Abs::ZERO, |ascent| cap - ascent);
        // Its own group, so that a line which centres its contents can move
        // this one without moving the words beside it.
        let held = match held {
            // Already drawn, at the line's own origin; moved into place.
            Some(group) => {
                scene.set_transform(group, Transform::translate(pen.x, pen.y + shift));
                group
            }
            None => {
                // The item's own lines align within the item's own width, not
                // within the block the item is a part of.
                //
                // A tag, a link, a fade and a live value are all laid out here
                // as a block at the pen, and each closes a line of its own
                // inside itself. Handed the *holder's* align width, that line
                // was aligned a second time against the whole block: in a
                // centred sentence the wrapped words were pushed half the rest
                // of the sentence further right, and flush right they went the
                // whole of it, off the edge. The line they sit *on* is aligned
                // once, by whoever closes it, and that is the only alignment a
                // word in the middle of a sentence is owed.
                //
                // Its own width rather than none, so that a wrapper holding
                // several lines -- a tagged title -- still centres its short
                // line under its long one. Where the wrapper is all there is in
                // the block the two widths are the same number, and nothing
                // that was right has moved.
                //
                // Not a list: its items are frames of the list's own making,
                // and a centred item is centred within the room the list was
                // given rather than within the list (see `Item::List`).
                let within = match item {
                    Item::List { .. } => frame.align_width,
                    _ => Some(size.width),
                };
                let at = Frame {
                    align_width: within,
                    ..frame.at(
                        Point::new(frame.origin.x + pen.x, frame.origin.y + pen.y + shift),
                        frame.size,
                    )
                };
                let group = scene.add_group(Some(line.group));
                self.first_base = None;
                self.positioned(scene, Some(group), item, at, style);
                first_base = self.first_base.take();
                group
            }
        };
        line.hold(held, size.height + shift);
        // What it has been hung by, so that the line can hang it lower if
        // something larger turns out to share it. An equation by its own
        // baseline; words that were only named, linked or faded by the first
        // of theirs, since naming a thing must not move it (§16). A figure, a
        // box and a list have none, and stay with their tops on the line.
        match (ascent, first_base) {
            (Some(ascent), _) => line.based(held, cap, ascent, size.height - ascent),
            (None, Some(base)) if is_only_named(item) => {
                line.based(held, base, base, size.height - base);
            }
            _ => {}
        }

        *pen = Point::new(pen.x + size.width, pen.y);
        *line_height = (*line_height).max(size.height + shift).max(line.depth());
    }

    /// How far below the top of its own box an item's baseline sits.
    ///
    /// `None` for the things that have no baseline -- a figure, a box, a plot.
    /// Those sit with their tops on the line, which is what a panel or a
    /// picture in a sentence wants.
    fn item_baseline(&mut self, item: &Item, style: &TextStyle) -> Option<Abs> {
        match item {
            Item::Math { source, display: false } => {
                let math = self.fonts.math?;
                let size = size_of(&self.page.text.merge(style));
                // Errors are the drawing pass's to report; this one only needs
                // the geometry, and reporting them here would double every
                // message an equation produces.
                let (node, _) = stage_math::parse(source);
                let ctx = stage_math::Context::new(math.font, math.table, size.to_pt());
                Some(Abs::pt(ctx.layout(&node, stage_math::Style::TEXT).ascent))
            }
            _ => None,
        }
    }

    /// Lays out a run of text into lines.
    ///
    /// Deliberately simple, per §33: words advance until they would pass the
    /// frame's right edge, then a new line starts. Explicit breaks always
    /// break. That covers the decks, where text sits inside placed boxes and
    /// the author decides where lines end.
    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        items: &[&Item],
        frame: Frame,
        style: &TextStyle,
        shared_pen: &mut Point,
        shared_line_height: &mut Abs,
        line: &mut Line,
    ) {
        let mut pen = *shared_pen;
        let mut line_height = *shared_line_height;
        // A `set align` in scope wins over the container's own alignment.
        let effective_align = self.page.text.merge(style).align.unwrap_or(frame.align);

        let effective_valign = self.page.text.merge(style).valign;

        for item in items {
            // Whatever is in scope *here* is what this line is aligned by, and
            // it has to be recorded now: by the time the line is closed the
            // style is gone. See `Line::align`.
            line.claim(effective_align);
            line.claim_valign(effective_valign);
            match item {
                Item::Linebreak | Item::Parbreak => {
                    let merged = self.page.text.merge(style);
                    self.break_line(
                        scene,
                        parent,
                        line,
                        frame,
                        &merged,
                        effective_align,
                        &mut pen,
                        &mut line_height,
                        matches!(item, Item::Parbreak),
                    );
                }
                Item::Space => {
                    // A space at the very start of a line is the source's own
                    // indentation rather than something the author asked for.
                    // Without this, every hard break inside an indented block
                    // shifts the following line right by a space.
                    if pen.x > Abs::ZERO {
                        let merged = self.page.text.merge(style);
                        pen = Point::new(pen.x + self.space_width(&merged), pen.y);
                    }
                }
                Item::Spacing { amount, axis } => {
                    let merged = self.page.text.merge(style);
                    let size = size_of(&merged);
                    match axis {
                        // Horizontal space moves along the line, and may be
                        // negative: the decks tighten kerns with it.
                        stage_doc::Axis::Horizontal => {
                            let along = frame.size.width;
                            pen = Point::new(pen.x + amount.resolve_with(along, size), pen.y);
                        }
                        // Vertical space ends the line first, then adds the
                        // amount. The line advance is what makes the amount
                        // mean *extra* space rather than the whole gap, and it
                        // is what makes a negative one work the way the decks
                        // use it: `v(-1in)` pulls the next block an inch above
                        // where it would otherwise have gone, which overlaps
                        // two stacked figures. Without the advance, a negative
                        // space puts the next line *above* the previous one,
                        // out by a full line height.
                        //
                        // Only advance if something is on this line: a leading
                        // `v(1in)` at the top of a block is plain space, not a
                        // blank line plus space.
                        stage_doc::Axis::Vertical => {
                            let along = frame.size.height;
                            let rise = line.wrap(scene, parent, frame, effective_align, pen.x);
                            // What would already have separated the two blocks,
                            // plus what was asked for. A vertical space between
                            // two things is a *correction* to the gap rather
                            // than the whole of it, which is why the decks can
                            // write `v(-1in)` and mean "an inch tighter than
                            // usual" -- and why, when the usual gap happens to
                            // be an inch, the two figures end up flush.
                            let merged = self.page.text.merge(style);
                            let separation = if line_height > Abs::ZERO {
                                rise + line_height + self.paragraph_spacing(&merged, line_height)
                            } else {
                                Abs::ZERO
                            };
                            pen = Point::new(
                                Abs::ZERO,
                                pen.y + separation + amount.resolve_with(along, size),
                            );
                            line_height = Abs::ZERO;
                        }
                    }
                }
                // Resolved here rather than at evaluation, because this is
                // the first point at which the answer exists.
                Item::Counter { name } => {
                    let merged = self.page.text.merge(style);
                    let text = self.counter_value(name);
                    let cap = self.cap_height(&merged);
                    line_height = line_height.max(cap);
                    let width = self.measure(&text, &merged);
                    if pen.x > Abs::ZERO && pen.x + width > frame.size.width {
                        // Moving the pen is not wrapping. `Line::wrap` is what
                        // closes the line that was being built -- aligning what
                        // is on it and starting a fresh group -- and skipping
                        // it left the counter parented to the *previous*
                        // line's group: it took that line's alignment, and a
                        // right-aligned page number that had wrapped was
                        // positioned against a row it was not on. This is the
                        // same three lines `words` uses, for the same reason,
                        // including claiming the alignment on the empty line
                        // the wrap just started.
                        let rise = line.wrap(scene, parent, frame, effective_align, pen.x);
                        line.claim(effective_align);
                        pen = Point::new(
                            Abs::ZERO,
                            pen.y + rise + line_height + self.leading(&merged),
                        );
                        line_height = cap;
                    }
                    // Its own group, so the runtime can set it again without
                    // disturbing anything else on the line.
                    let group = scene.add_group(Some(line.group));
                    let at = Point::new(frame.origin.x + pen.x, frame.origin.y + pen.y + cap);
                    self.draw_text(scene, Some(group), &text, &merged, at);
                    line.hold_text(cap);
                    line.based(group, cap, cap, Abs::ZERO);
                    line_height = line_height.max(line.depth());
                    if !self.measuring {
                        let here = Frame {
                            origin: Point::new(frame.origin.x + pen.x, frame.origin.y + pen.y),
                            size: frame.size,
                            align: effective_align,
                            // The width it was measured at, so that a value of
                            // a *different* width is aligned within it rather
                            // than drawn from the same left edge.
                            //
                            // This is not a nicety. The block holding a page
                            // number was positioned using the width of the
                            // value layout knew about, and that position is
                            // fixed by the time the runtime sets a new one. A
                            // right-aligned number that grew a digit therefore
                            // ran past the margin the deck asked for -- which
                            // is exactly what happens the moment a run of
                            // slides becomes one slide with steps (§50), since
                            // the slide index stops equalling the page number.
                            //
                            // With the measured width recorded, `align_line`
                            // does the right thing for every alignment: a
                            // right-aligned number grows leftwards from a
                            // fixed right edge, a centred one grows both ways,
                            // and a left-aligned one does not move at all.
                            align_width: Some(width),
                        };
                        self.counters.push(Slot {
                            name: name.clone(),
                            slide: self.slides.len(),
                            node: group,
                            frame: here,
                            style: merged.clone(),
                            format: stage_doc::Format::default(),
                            template: Content::new(),
                        });
                    }
                    pen = Point::new(pen.x + width, pen.y);
                }
                Item::Text { text, style: own } => {
                    let merged = self.page.text.merge(style).merge(own);
                    // A newline written into the words is a line break. See
                    // `lines_of` for what that used to be instead.
                    for (index, words) in lines_of(text).enumerate() {
                        if index > 0 {
                            self.break_line(
                                scene,
                                parent,
                                line,
                                frame,
                                &merged,
                                effective_align,
                                &mut pen,
                                &mut line_height,
                                false,
                            );
                            // The line just begun is empty and has claimed no
                            // alignment; the rest of this run is what goes on
                            // it, exactly as when `words` wraps.
                            line.claim(effective_align);
                        }
                        self.words(
                            scene,
                            line,
                            parent,
                            words,
                            &merged,
                            frame,
                            effective_align,
                            &mut pen,
                            &mut line_height,
                            merged.underline,
                        );
                    }
                }
                _ => {}
            }
        }

        *shared_pen = pen;
        *shared_line_height = line_height;
    }

    /// Ends the line being built and starts the next one below it.
    ///
    /// What a `linebreak()` and a `parbreak()` do, and what a newline written
    /// into a run of words does -- one implementation, so the three cannot
    /// come to mean different distances.
    #[allow(clippy::too_many_arguments)]
    fn break_line(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        line: &mut Line,
        frame: Frame,
        merged: &TextStyle,
        align: HAlign,
        pen: &mut Point,
        line_height: &mut Abs,
        paragraph: bool,
    ) {
        // An empty line is still a line: a break after nothing advances by the
        // height the text in force would have had.
        let box_ = if *line_height > Abs::ZERO { *line_height } else { self.cap_height(merged) };
        // The two gaps are different settings and answer to different names
        // (§5.3). Within a paragraph the next line follows by the leading;
        // between two, by the spacing.
        let extra =
            if paragraph { self.paragraph_spacing(merged, box_) } else { self.leading(merged) };
        let rise = line.wrap(scene, parent, frame, align, pen.x);
        *pen = Point::new(Abs::ZERO, pen.y + rise + box_ + extra);
        *line_height = Abs::ZERO;
    }

    /// Places a vector figure, lowering it into scene geometry.
    #[allow(clippy::too_many_arguments)]
    fn figure(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        path: &str,
        figure: &stage_svg::Document,
        width: Option<Abs>,
        height: Option<Abs>,
        frame: Frame,
        plane: &Option<stage_doc::Plane>,
    ) {
        // A vector figure's own size is already a length, so there is no
        // resolution to reconcile. The width and the height arrive resolved and
        // already checked; see the `Item::Image` arm.
        let size = fit(figure.size, None, width, height);
        // One key for one picture, however many times the figure uses it.
        let mut seen: Vec<std::sync::Arc<[u8]>> = Vec::new();
        let assets = &mut *self.assets;
        let mut register = |data: &std::sync::Arc<[u8]>| {
            let known = seen.iter().position(|other| std::sync::Arc::ptr_eq(other, data));
            let index = known.unwrap_or_else(|| {
                seen.push(std::sync::Arc::clone(data));
                seen.len() - 1
            });
            assets.embedded(&format!("{path}#{index}"), data)
        };
        let (root, stats) =
            crate::svg::lower(scene, parent, figure, frame.origin, size, &mut register);
        self.declare_plane(scene, root, plane.as_ref(), size, path);

        if stats.images_skipped > 0 {
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!(
                        "{} image(s) inside `{path}` could not be decoded",
                        stats.images_skipped
                    ),
                )
                .with_help("the rest of the figure was drawn"),
            );
        }
        if stats.shapes == 0 && stats.images == 0 {
            self.diagnostics.push(
                Diagnostic::warning(Span::DETACHED, format!("`{path}` drew nothing"))
                    .with_help("the file parsed but contained no shapes this version understands"),
            );
        }
    }

    /// Records the plane a figure declared, or says why it could not be (§19b).
    ///
    /// The one place a declaration becomes a correspondence. Everything a deck
    /// wrote is untrusted here — the name has not been validated and the extent
    /// may be degenerate — and both failures are diagnostics naming the line
    /// that wrote them rather than a silently absent map, because a figure that
    /// quietly fails to join a plane looks exactly like one whose neighbour
    /// forgot to declare it.
    ///
    /// Note what is *not* checked: whether another figure already claims this
    /// name. Sharing a plane is the entire point, so many figures naming one
    /// plane is the expected case and not a collision — the opposite of a tag.
    fn declare_plane(
        &mut self,
        scene: &mut Scene,
        node: stage_core::NodeId,
        plane: Option<&stage_doc::Plane>,
        size: Size,
        path: &str,
    ) {
        let Some(plane) = plane else { return };
        let where_ = match plane.origin {
            Some(origin) => format!(" at {origin}"),
            None => String::new(),
        };
        let Some(name) = Name::new(plane.name.clone()) else {
            self.diagnostics.push(
                Diagnostic::error(
                    Span::DETACHED,
                    format!("`{}` is not a usable plane name{where_}", plane.name),
                )
                .with_note(format!("`{path}` was drawn without joining a plane"))
                .with_help(NAME_RULE),
            );
            return;
        };
        match PlaneMap::new(name, plane.extent, size) {
            Some(map) => scene.set_plane(node, map),
            None => {
                self.diagnostics.push(
                    Diagnostic::error(
                        Span::DETACHED,
                        format!("the extent given for `{path}`{where_} defines no map"),
                    )
                    .with_note(format!(
                        "it spans {} across and {} down",
                        plane.extent.width(),
                        plane.extent.height()
                    ))
                    .with_help(
                        "both spans must be finite and non-zero, and the figure must have a size",
                    ),
                );
            }
        }
    }

    /// Lays a run of words along the line, wrapping where needed.
    ///
    /// And rules it, where the run is underlined: **one rule for each line the
    /// run is on**, drawn as that line is left. It used to be drawn once, by
    /// the caller, after the whole run -- and only if the run had ended on the
    /// line it began on, since one rectangle cannot follow words round a break.
    /// So a run that wrapped was not underlined at all, and neither was a run
    /// that never straddled a break but simply did not fit after the words
    /// before it and started the next line whole. A rule rather than a mark per
    /// glyph, so it is continuous across the spaces inside the run.
    #[allow(clippy::too_many_arguments)]
    fn words(
        &mut self,
        scene: &mut Scene,
        line: &mut Line,
        parent: Option<stage_core::NodeId>,
        text: &str,
        merged: &TextStyle,
        frame: Frame,
        align: HAlign,
        pen: &mut Point,
        line_height: &mut Abs,
        underline: bool,
    ) {
        // The *box*, not the advance: leading is added when the line is left,
        // so that a paragraph break can add its own spacing instead.
        let cap = self.cap_height(merged);
        *line_height = (*line_height).max(cap);
        line.hold_text(cap);
        let leading = self.leading(merged);
        // Where the rule under this line starts, and how far the words on it
        // have reached. The second is not the pen: by the time a wrap is
        // decided the pen has already crossed the space before the word that
        // did not fit, and a rule is not drawn under a space nobody sees.
        let mut rule_from = pen.x;
        let mut inked_to: Option<Abs> = None;
        // What this run puts on the line it is on, so that it can be moved to
        // the baseline of something larger beside it.
        let mut before = children_of(scene, line.group);
        // Wrap at word boundaries, which is where a reader expects a break and
        // the only place breaking is free.
        //
        // A tab is a boundary too, and is set as a space. It is whitespace no
        // font draws, so inside a word it advanced by nothing and said nothing:
        // `a\tb` was `ab`.
        for (i, word) in text.split([' ', '\t']).enumerate() {
            if i > 0 {
                *pen = Point::new(pen.x + self.space_width(merged), pen.y);
            }
            if word.is_empty() {
                continue;
            }
            // Shaped once. It used to be shaped twice -- once by `measure` to
            // find the width and once by `draw_text` to get the glyphs -- for
            // an answer that cannot differ between them, since both ask for the
            // same string in the same cut at the same size. Two passes over the
            // `cmap`, two ligature lookups and two allocations per word of
            // every slide.
            let run = self.shape(word, merged);
            let width = Abs::pt(run.width);
            if pen.x > Abs::ZERO && pen.x + width > frame.size.width {
                if underline
                    && let Some(to) = inked_to
                    && to > rule_from
                {
                    self.draw_underline(scene, line.group, merged, frame, rule_from, to, pen.y);
                }
                line.based_from(scene, before, cap);
                // The word that did not fit starts the next line, and is inked
                // just below, so only where the rule starts needs resetting.
                rule_from = Abs::ZERO;
                let rise = line.wrap(scene, parent, frame, align, pen.x);
                // The line `wrap` just started is empty, and an empty line has
                // claimed no alignment. Claim it here, because the first thing
                // on it is the rest of *this* run and this run's alignment is
                // in hand -- otherwise the line falls back to the container's,
                // and the last line of a left-aligned paragraph inside a
                // right-placed box flies off to the right on its own.
                line.claim(align);
                *pen = Point::new(Abs::ZERO, pen.y + rise + *line_height + leading);
                // The new line is as tall as what is on it. It kept the height
                // of the one before, so one large word opened up every line
                // after it to the end of the paragraph.
                *line_height = cap;
                line.hold_text(cap);
                before = children_of(scene, line.group);
            }
            // The baseline sits a cap-height below the top of the line, not
            // a full size: the line's box is the visible band of the type, and
            // the room a font leaves for accents is not part of it. Measuring
            // it by the size instead pushes every block a sixth of its size
            // down the page, which is a fifth of an inch at the sizes a slide
            // is set in.
            let at = Point::new(frame.origin.x + pen.x, frame.origin.y + pen.y + cap);
            self.draw_shaped(scene, Some(line.group), word, &run, merged, at);
            *pen = Point::new(pen.x + width, pen.y);
            inked_to = Some(pen.x);
        }
        // The line the run ends on, to the pen: a run that ends in a space has
        // always been ruled under it, and one line of it still is.
        if underline && pen.x > rule_from {
            self.draw_underline(scene, line.group, merged, frame, rule_from, pen.x, pen.y);
        }
        line.based_from(scene, before, cap);
        *line_height = (*line_height).max(line.depth());
    }

    /// Draws the rule under an underlined run.
    ///
    /// Its position and thickness come from the font's own `post` table rather
    /// than from a fraction of the size: a rule at a guessed depth strikes
    /// through the descenders of `g` and `y`, which is what a wrong underline
    /// looks like.
    #[allow(clippy::too_many_arguments)]
    fn draw_underline(
        &mut self,
        scene: &mut Scene,
        parent: stage_core::NodeId,
        style: &TextStyle,
        frame: Frame,
        from: Abs,
        to: Abs,
        y: Abs,
    ) {
        let size = size_of(style);
        let Some(font) = self.font_of(style) else { return };
        let metrics = font.metrics();
        let upem = f64::from(metrics.units_per_em).max(1.0);
        // `underline_position` is below the baseline and therefore negative;
        // the scene's y runs down, so it is subtracted.
        let offset = size * (-f64::from(metrics.underline_position) / upem);
        let thickness = size * (f64::from(metrics.underline_thickness) / upem);

        let baseline = frame.origin.y + y + self.cap_height(style);
        let rect = Rect::from_origin_size(
            Point::new(frame.origin.x + from, baseline + offset),
            Size::new(to - from, thickness.max(Abs::pt(0.4))),
        );
        let colour = style.fill.unwrap_or(Color::BLACK);
        scene.add_shape(Some(parent), Shape::filled(Path::rect(rect), Paint::solid(colour)));
    }

    /// Draws one word as glyph shapes.
    fn draw_text(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        text: &str,
        style: &TextStyle,
        at: Point,
    ) {
        let run = self.shape(text, style);
        self.draw_shaped(scene, parent, text, &run, style, at);
    }

    /// Shapes one word, saying once if the size it asks for cannot be set.
    ///
    /// Split from [`Self::draw_text`] so that a caller which already needs the
    /// width — which is every caller inside a line — can shape once and draw
    /// what it measured. See `words`.
    fn shape(&mut self, text: &str, style: &TextStyle) -> stage_text::ShapedRun {
        let size = size_of(style).to_pt();
        // Said once for the whole document, and only from the drawing pass: a
        // block is measured before it is drawn, and a deck that sets one bad
        // size sets it on a whole slide's worth of runs.
        if !self.measuring && !self.said_bad_size && !size_is_usable(style) {
            self.said_bad_size = true;
            let asked = style.size.unwrap_or(Abs::ZERO);
            self.diagnostics.push(
                Diagnostic::error(
                    Span::DETACHED,
                    "a text size must be a positive length".to_string(),
                )
                .with_note(format!(
                    "it came to {:.3}pt; the text was set at {:.0}pt instead",
                    asked.to_pt(),
                    MIN_TEXT_SIZE.to_pt()
                ))
                .with_help(
                    "a size of nothing collapses the line and a negative one draws the words \
                     backwards off the page",
                ),
            );
        }
        shape_in(self.fonts.chain, text, size, Role::Text, cut_of(style), family_of(style))
    }

    /// Draws a run that has already been shaped.
    fn draw_shaped(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        text: &str,
        run: &stage_text::ShapedRun,
        style: &TextStyle,
        at: Point,
    ) {
        let colour = style.fill.unwrap_or(Color::BLACK);
        for missing in &run.missing {
            // The text engine names the character; repeating that here would
            // duplicate work it already does well.
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!(
                        "no available font contains {}",
                        stage_text::unicode::describe(missing.ch)
                    ),
                )
                .with_help("the character was left out of the slide"),
            );
        }

        draw_run(scene, parent, text, run, at, self.fonts, colour, style.oblique);
    }

    /// Draws a plot into a group, over the part of its data `view` names.
    ///
    /// The one way a plot reaches the scene, whether the deck is being laid
    /// out or a presenter has just turned the wheel over it — so the two cannot
    /// come to draw it differently.
    #[allow(clippy::too_many_arguments)]
    fn plot_into(
        &mut self,
        scene: &mut Scene,
        group: stage_core::NodeId,
        plot: &stage_doc::Plot,
        images: &[Option<stage_core::ResourceId>],
        view: &stage_doc::plot::View,
        frame: Frame,
        style: &TextStyle,
    ) -> crate::plot::PlotStats {
        let em = size_of(style);
        let size = Size::new(
            plot.width.resolve_with(frame.size.width, em),
            plot.height.resolve_with(frame.size.height, em),
        );
        // Tick labels are set well down from the prose around them. A plot
        // labelled at slide size is unreadable *as a plot*: the numbers
        // dominate the data they are there to explain.
        let label_size = match plot.text_size {
            Some(stated) => stated.resolve_with(em, em),
            None => em * 0.4,
        };
        let label_style = TextStyle { size: Some(label_size), ..style.clone() };
        let ink = plot.ink.unwrap_or_else(|| style.fill.unwrap_or(Color::BLACK));
        let mut pen = PlotPen { renderer: self, style: label_style };
        crate::plot::lower(scene, group, plot, images, view, frame.origin, size, ink, &mut pen)
    }

    /// The resource of each figure a plot draws under its data, loading what
    /// has not been, and saying which could not be.
    fn plot_images(&mut self, plot: &stage_doc::Plot) -> Vec<Option<stage_core::ResourceId>> {
        plot.images
            .iter()
            .map(|underlay| {
                let resolved = self.assets.image(&underlay.path);
                // Said by the pass that draws, once, and not by every pass that
                // only measures what the plot will cost.
                if resolved.is_none() && !self.measuring {
                    self.diagnostics.push(
                        Diagnostic::error(
                            Span::DETACHED,
                            format!("cannot load `{}`", underlay.path),
                        )
                        .with_note("the plot was drawn without it")
                        .with_help(
                            "check the path, and that the file is beside the source; a plot \
                                 draws a PNG or a JPEG under its data",
                        ),
                    );
                }
                resolved.map(|resolved| resolved.resource)
            })
            .collect()
    }

    /// Says what a plot could not draw (§34).
    fn report_plot(&mut self, stats: &crate::plot::PlotStats) {
        if stats.skipped > 0 {
            // A solver that diverges sends infinities, and dropping them
            // silently leaves a gap nobody can account for.
            self.diagnostics.push(Diagnostic::warning(
                Span::DETACHED,
                format!("{} point(s) in a plot were not finite and were left out", stats.skipped),
            ));
        }
        if stats.unplaceable > 0 {
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!(
                        "{} point(s) in a plot were nought or less on a logarithmic axis and \
                         were left out",
                        stats.unplaceable
                    ),
                )
                .with_help(
                    "a logarithmic axis has no place for them; leave them out of the series, \
                     or draw that axis evenly",
                ),
            );
        }
        if let Some(axis) = stats.bad_range {
            // Nothing was drawn, so without this the slide shows an empty
            // rectangle and the author has nothing to go on.
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!(
                        "the {} axis range of a plot is not finite, so nothing was drawn",
                        axis.axis()
                    ),
                )
                .with_help(
                    "a range from a larger value to a smaller one is fine and draws the axis \
                     reversed; a NaN or an infinity is not, and neither is nought or less on a \
                     logarithmic axis",
                ),
            );
        }
        if let Some(blank) = stats.blank {
            // The other two ways a plot draws nothing at all. Both left a gap
            // on the slide with nothing said, which is the outcome §34 exists
            // to prevent.
            self.diagnostics.push(
                Diagnostic::warning(Span::DETACHED, blank.message().to_string())
                    .with_help(blank.help()),
            );
        }
    }

    /// What a counter reads on the slide being laid out.
    ///
    /// Nothing checks the name before this. A deck is a Rust program (§15b), so
    /// there is no evaluation step between writing `counter("pgae")` and laying
    /// it out — the string goes straight through, and this is the first and
    /// only place that could notice. That comment used to say the name "was
    /// checked when the document was evaluated", which described a front end
    /// that no longer exists; what actually happened was a bare `?` on the
    /// slide with nothing said, which is §34's exact failure.
    ///
    /// It still reads as `?` — a slide with a mark on it is better than one
    /// with a hole — and now says which name and what is available.
    fn counter_value(&mut self, name: &str) -> String {
        if !matches!(name, "page" | "slide" | "total" | "slides")
            && !self.measuring
            && !self.said_counters.iter().any(|seen| seen == name)
        {
            self.said_counters.push(name.to_string());
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!("`{name}` is not a counter this engine keeps"),
                )
                .with_note("it was drawn as `?`")
                .with_help("the counters are `page`, `slide`, `total` and `slides`"),
            );
        }
        match name {
            // One-based: a presenter counts from one.
            //
            // `page` is what layout can see, which is the slide. Where a slide
            // has steps the runtime sets it again per state, because a page is
            // what a reader turns and a stepped slide is several of them. A
            // deck that wants the Beamer reading -- one number for a slide and
            // its reveals -- asks for `slide` instead.
            "page" | "slide" => (self.slides.len() + 1).to_string(),
            "total" | "slides" => self.total_slides.to_string(),
            _ => "?".to_string(),
        }
    }

    /// The font a run of this style is actually set in.
    ///
    /// The *first* font the shaper would reach for, which is the one whose
    /// metrics describe what the reader sees. It used to be `chain.font(0)` —
    /// the font that happened to be registered first, which is the deck's
    /// default family in its regular cut. That is right for most runs and wrong
    /// for every run that says otherwise, and wrong in a way nothing looks at:
    /// a `.font("Courier New")` paragraph in an Arial-first deck took Arial's
    /// space width, which is half of Courier's, and Arial's cap height, which
    /// is a quarter taller — so its words ran together and its lines were set
    /// a quarter too far apart, with no diagnostic and nothing obviously
    /// broken. The shaper already resolves the family and the cut per run
    /// (`shape_in`); the metrics have to come from the same answer.
    ///
    /// `None` only when the chain is empty, which is a deck with no fonts at
    /// all — the callers each have a fallback for it.
    fn font_of(&self, style: &TextStyle) -> Option<&Font<'_>> {
        self.face_of(style, cut_of(style))
    }

    /// The font a *line box* is measured from: the run's family, upright.
    ///
    /// The family, but deliberately not the cut, and the reason is measured
    /// rather than argued. The cross-family error this fixes is large — Arial's
    /// cap height at 60pt is 42.98pt and Courier New's is 34.28pt, so a Courier
    /// paragraph in an Arial-first deck was set a quarter too loose. The
    /// cross-*cut* difference within one family is not: Arial Bold's is 42.95pt,
    /// three hundredths of a point under Arial Regular's, which is a difference
    /// no reader can see and which nothing about a line ought to depend on. A
    /// line's height following which of its words happen to be bold is a worse
    /// rule than one line height per family, and taking the cut here moves a
    /// committed reference image (`deck_demo2`, 434 pixels of anti-aliasing) to
    /// buy nothing.
    ///
    /// The *space width* and the *underline* do take the cut, because there the
    /// cut is the whole point: a bold rule is thicker by design, and a family
    /// whose bold space differs should set it.
    fn face_of(&self, style: &TextStyle, cut: Cut) -> Option<&Font<'_>> {
        let order = self.fonts.chain.order_in(Role::Text, cut, family_of(style));
        self.fonts.chain.font(*order.first()?)
    }

    /// How wide a word is, without drawing it.
    fn measure(&self, text: &str, style: &TextStyle) -> Abs {
        let size = size_of(style).to_pt();
        // Measured in the same cut it will be drawn in: a bold word is wider,
        // and measuring the regular one would wrap a line early.
        Abs::pt(
            shape_in(self.fonts.chain, text, size, Role::Text, cut_of(style), family_of(style))
                .width,
        )
    }

    fn space_width(&self, style: &TextStyle) -> Abs {
        let size = size_of(style).to_pt();
        self.font_of(style)
            .and_then(|f: &Font<'_>| f.char_advance(' ', size))
            .map(Abs::pt)
            // A quarter em is the usual fallback when the font has no space.
            .unwrap_or_else(|| Abs::pt(size * 0.25))
    }

    /// The extra gap a paragraph break adds, over a full line advance.
    fn paragraph_spacing(&self, style: &TextStyle, line: Abs) -> Abs {
        let size = size_of(style);
        match style.spacing {
            Some(spacing) => spacing.resolve_with(size, size),
            // A line and a fifth when nothing says otherwise: enough that a
            // reader sees two paragraphs rather than one with a wide line in
            // it, and what both reference decks are set against.
            None => {
                let _ = line;
                size * 1.2
            }
        }
    }

    /// The height of one line's visible band, without any leading.
    ///
    /// The baseline to the capitals, taken from the font. That is what a reader
    /// sees of a line of Latin copy, and measuring it any other way makes
    /// leading mean something a reader cannot point at: measured by the *size*
    /// it includes the room a font leaves below the baseline whether or not the
    /// line has a descender in it, and measured by the *ascender* it also
    /// includes the room reserved for accents on lines that have none.
    fn cap_height(&self, style: &TextStyle) -> Abs {
        let size = size_of(style);
        match self.face_of(style, Cut::REGULAR) {
            Some(font) => Abs::pt(font.cap_height(size.to_pt())),
            None => size * 0.7,
        }
    }

    /// The gap between this line's baseline and the next line's capitals.
    ///
    /// Resolved against the size alone: an em is a multiple of it, and a
    /// percentage of the *container* would make leading depend on how wide the
    /// box it sits in happens to be.
    fn leading(&self, style: &TextStyle) -> Abs {
        let size = size_of(style);
        style.leading.unwrap_or(DEFAULT_LEADING).resolve_with(size, size)
    }

    /// How far one line advances to the next within a paragraph.
    fn line_height(&self, style: &TextStyle) -> Abs {
        self.cap_height(style) + self.leading(style)
    }

    /// Where the mathematics font sits in the chain.
    ///
    /// The id a cached rasterization is keyed on, and the same index `Speech`
    /// reports, so a glyph means the same font to both. `u64::MAX` stands in
    /// when there is no mathematics font at all -- there are then no maths
    /// glyphs to confuse it with.
    fn math_font_index(&self) -> Option<u64> {
        (0..self.fonts.chain.len())
            .find(|n| self.fonts.chain.role(*n) == Some(stage_text::Role::Math))
            .map(|n| n as u64)
    }

    /// What a lowered maths glyph needs to say what it is.
    ///
    /// `None` where the maths font is not in the chain, which is the case a
    /// deck reaches by asking for a maths font that could not be loaded -- the
    /// equation still draws, as outlines, and the diagnostic for the font was
    /// already emitted.
    fn speech(&mut self) -> Option<crate::Speech<'_>> {
        // Never while measuring. A text run's box is its *line*, so
        // `measure_content` deliberately ignores the ink under one — and a
        // maths glyph is placed by the equation rather than by a line, so
        // hiding its ink from the measuring pass makes a placed equation
        // measure as nothing and land somewhere else entirely.
        //
        // The measuring scene is thrown away, so it loses nothing by carrying
        // no claim about what its glyphs say.
        if self.measuring {
            return None;
        }
        if self.speech.is_none() {
            let index = (0..self.fonts.chain.len())
                .find(|n| self.fonts.chain.role(*n) == Some(stage_text::Role::Math))?;
            let font = self.fonts.chain.font(index)?;
            // Turned round: a font maps characters to glyphs, and what a
            // `ToUnicode` table needs is the other direction. The first
            // character wins, since a font may draw two with one shape and
            // either is a truthful answer.
            //
            // Read once. `characters()` walks and allocates the whole `cmap`,
            // and it was called twice -- once here and once for the variants
            // below -- for a table that cannot have changed in between.
            let characters = font.characters();
            let mut says = std::collections::HashMap::new();
            for (ch, glyph) in &characters {
                says.entry(glyph.0).or_insert(*ch);
            }
            // And the glyphs no `cmap` can reach.
            //
            // A maths font draws several sizes of the same character, and only
            // the ordinary one is in the character map: the display summation,
            // the tall parentheses around a fraction and the grown radical sign
            // are all reachable only through `MATH`, so a lookup by character
            // never finds them and they exported as outlines with nothing to
            // say. An equation with a big bracket in it came back out of a PDF
            // missing its brackets.
            //
            // Only the **pre-drawn variants**, which are whole glyphs standing
            // for the whole character. Assembly parts are deliberately left
            // out: a brace built from a hook, an extender and a cusp is one
            // character drawn in pieces, and giving each piece the character
            // would put three of it in the extracted text. Silence is the
            // honest answer for a fragment.
            if let Some(math) = self.fonts.math {
                for (ch, glyph) in &characters {
                    let vertical = math.table.vertical(*glyph).into_iter();
                    for construction in vertical.chain(math.table.horizontal(*glyph)) {
                        for variant in construction.variants() {
                            says.entry(variant.glyph.0).or_insert(*ch);
                        }
                    }
                }
            }
            self.speech = Some((u16::try_from(index).ok()?, says));
        }
        let (font, says) = self.speech.as_ref()?;
        Some(crate::Speech { font: *font, says })
    }

    /// Whether laying this content out could depend on the width it is given.
    ///
    /// Only alignment does: a line is placed at the left of its frame and then
    /// shifted by `align_line` according to how much room was left over. If
    /// nothing in the content asks to be centred or right-aligned, the width
    /// makes no difference and a box can be laid out before it is measured
    /// rather than after -- which is the difference between linear and
    /// exponential cost for nested boxes.
    ///
    /// Conservative: an unknown case answers "yes" and pays for a measurement.
    fn aligns(&self, content: &Content, style: &TextStyle, fallback: HAlign) -> bool {
        // Exactly how `lay_out` resolves it: the style if it says, the
        // container's own alignment otherwise. A `place(top + center)` supplies
        // the second without touching the first, and reading only the style
        // missed it -- which is a box whose short line stopped being centred
        // under its long one.
        let effective = self.page.text.merge(style).align.unwrap_or(fallback);
        if effective != HAlign::Left {
            return true;
        }
        fn any(items: &[Item]) -> bool {
            items.iter().any(|item| match item {
                Item::Styled { style, body } => {
                    !matches!(style.align, None | Some(HAlign::Left)) || any(&body.items)
                }
                Item::Group(inner) => any(&inner.items),
                Item::Tagged { body, .. } | Item::Faded { body, .. } | Item::Link { body, .. } => {
                    any(&body.items)
                }
                // A list's items are laid out in frames of the list's own
                // making, and a centred one aligns within the width the list
                // was given -- so a centred item does make the enclosing box's
                // width matter. Left out, and the symptom was quiet: a centred
                // bullet inside a box that fits its contents came out flush
                // left, because the box never measured itself and so had no
                // width to centre within.
                Item::List { items, .. } => items.iter().any(|item| any(&item.items)),
                // A box or a placement inside establishes its own alignment
                // against its own width, so it does not make the *outer* box's
                // width matter.
                _ => false,
            })
        }
        any(&content.items)
    }

    /// Says what is wrong with a blend that still draws (§34).
    ///
    /// Two things a deck can get wrong that nothing else will catch:
    ///
    /// - **Two layers with one name.** A step naming it would reach the first
    ///   and the second would be unreachable, in silence.
    /// - **Layers that came out different sizes.** They are drawn from one
    ///   origin and nothing registers them (§19c), so a dissolve between them
    ///   slides the ground about. This is the only check the engine *can* make:
    ///   whether two figures of the same size cover the same ground is a
    ///   question about the world, and a presentation system has no way to ask
    ///   it.
    ///
    /// A warning rather than an error either way. The slide still draws, and a
    /// deliberately mismatched pair — a map and an inset over part of it — is a
    /// thing somebody may mean.
    fn check_blend(&mut self, name: &str, layers: &[stage_doc::BlendLayer], sizes: &[Size]) {
        for (index, layer) in layers.iter().enumerate() {
            if layers[..index].iter().any(|earlier| earlier.name == layer.name) {
                self.diagnostics.push(
                    Diagnostic::warning(
                        Span::DETACHED,
                        format!(
                            "the blend `{name}` has two layers called `{}`, so a step can only reach the first",
                            layer.name
                        ),
                    )
                    .with_help("layer names are local to their blend, and must differ within one"),
                );
            }
        }

        // A twentieth of an inch: below that two figures are the same picture
        // as far as an audience is concerned, and above it the mismatch is
        // visible as the ground stepping sideways mid-dissolve.
        let slack = Abs::inches(0.05);
        let Some((first, rest)) = sizes.split_first() else { return };
        for (offset, size) in rest.iter().enumerate() {
            if (size.width - first.width).abs() <= slack
                && (size.height - first.height).abs() <= slack
            {
                continue;
            }
            self.diagnostics.push(
                Diagnostic::warning(
                    Span::DETACHED,
                    format!(
                        "the blend `{name}` draws `{}` at {:.2} x {:.2} in and `{}` at {:.2} x {:.2} in, so they will not line up",
                        layers[0].name,
                        first.width.to_inches(),
                        first.height.to_inches(),
                        layers[offset + 1].name,
                        size.width.to_inches(),
                        size.height.to_inches(),
                    ),
                )
                .with_help(
                    "give every layer the same width, or the same height -- a blend draws its layers from one origin and does not resample them to fit each other",
                ),
            );
        }
    }

    /// A group carrying an author's name for whatever is laid out into it.
    ///
    /// `what` describes the kind of thing for the diagnostic -- `" for a pane"`,
    /// leading space included, since it is appended to a sentence -- or is empty
    /// for a plain tag. A name that cannot be used is a warning rather than a
    /// failure: the object still draws, it simply cannot be addressed (§34).
    fn named_group(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        name: &str,
        what: &str,
        origin: Option<stage_core::Origin>,
    ) -> stage_core::NodeId {
        let group = scene.add_group(parent);
        if let Some(origin) = origin {
            scene.set_origin(group, origin);
        }
        match Name::new(name.to_string()) {
            Some(usable) => {
                // A name addresses one thing, so naming a second unnames the
                // first (`Scene::set_name` returns it). That used to happen in
                // silence, and the symptom was baffling: a step reveals
                // nothing, or the camera frames the wrong figure, because an
                // object the deck still refers to no longer answers to its
                // name. Now that a tag knows which line wrote it (§66), the
                // diagnostic can name both lines, which is what makes it
                // actionable rather than merely true.
                if let Some(lost) = scene.set_name(group, usable) {
                    let elsewhere = scene.get(lost).and_then(|node| node.origin);
                    let mut warning = Diagnostic::warning(
                        Span::DETACHED,
                        match (origin, elsewhere) {
                            (Some(here), Some(there)) => {
                                format!(
                                    "`{name}` at {here} is already the name of something at {there}"
                                )
                            }
                            (Some(here), None) => {
                                format!("`{name}` at {here} is already the name of something else")
                            }
                            _ => format!("`{name}` names two things"),
                        },
                    );
                    warning = warning.with_help(
                        "a name addresses one object, so the earlier one can no longer be framed, hidden or updated -- give them different names",
                    );
                    self.diagnostics.push(warning);
                }
            }
            None => self.diagnostics.push(
                Diagnostic::warning(Span::DETACHED, format!("`{name}` is not a usable name{what}"))
                    .with_help(NAME_RULE),
            ),
        }
        group
    }

    /// Makes a group lead where a link says (§13), or says why it cannot.
    ///
    /// A link within the deck is checked here only for being a name at all.
    /// Whether anything carries it is a question about the whole deck, and a
    /// slide being laid out is one slide: `check` asks it of every slide at
    /// once (the runtime's `audit`).
    fn lead(&mut self, scene: &mut Scene, group: stage_core::NodeId, to: &Destination) {
        match to {
            Destination::Url(url) => scene.set_link(group, url.as_str()),
            Destination::Name(name) => match Name::new(name.as_str()) {
                Some(usable) => scene.set_link(group, usable),
                None => self.diagnostics.push(
                    Diagnostic::warning(
                        Span::DETACHED,
                        format!("`{name}` is not a usable name for a link to lead to"),
                    )
                    .with_help(NAME_RULE),
                ),
            },
        }
    }

    /// Lays out everything that is not part of a text flow.
    fn positioned(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        item: &Item,
        frame: Frame,
        style: &TextStyle,
    ) -> Option<Size> {
        match item {
            // `wrote` rather than `origin`: this arm already computes an
            // origin, and that one is a point on the page.
            Item::Placed { align, dx, dy, body, origin: wrote } => {
                // Measure first, so an anchor other than top-left knows what it
                // is aligning.
                let size = self.measure_content(body, frame, style);
                let x = match align.x {
                    None | Some(HAlign::Left) => Abs::ZERO,
                    Some(HAlign::Center) => (frame.size.width - size.width) / 2.0,
                    Some(HAlign::Right) => frame.size.width - size.width,
                };
                let y = match align.y {
                    None | Some(VAlign::Top) => Abs::ZERO,
                    Some(VAlign::Horizon) => (frame.size.height - size.height) / 2.0,
                    Some(VAlign::Bottom) => frame.size.height - size.height,
                };
                let anchor = Point::new(frame.origin.x + x, frame.origin.y + y);
                // An em is the size in force where the placement was written,
                // which is what `em`'s own documentation says of it. It used to
                // be dropped here -- `at(em(2.0), em(1.0))` moved nothing.
                let em = self.em(style);
                let offset = (
                    self.somewhere(dx.resolve_with(frame.size.width, em), "across", wrote),
                    self.somewhere(dy.resolve_with(frame.size.height, em), "down", wrote),
                );
                let origin = Point::new(anchor.x + offset.0, anchor.y + offset.1);
                // Lay out in the space that is actually *available* from that
                // origin, not in the measured size. Using the measurement would
                // make the act of measuring change the result: text that fitted
                // on one line during the measuring pass would be given exactly
                // its own width and then wrap on the real one.
                //
                // Except where the two are the same number arrived at twice. A
                // block against the right edge has exactly its own width left,
                // and here that is `width - (width - w)` -- which is `w` rounded
                // to the precision of the *page*, and often comes out a hair
                // under it. The widest line then no longer fits in the room made
                // for it, and its last word drops to a line of its own.
                // Measured: three words placed `Top + Right` with no offset, at
                // two hundred sizes, wrapped at 56 of them on a sixteen-inch
                // page. So room that falls short of the measurement by less
                // than anything could mean is the measurement.
                let room = (frame.origin.x + frame.size.width - origin.x).max(Abs::ZERO);
                let room = if room < size.width && size.width - room < ROUNDING {
                    size.width
                } else {
                    room
                };
                let available =
                    Size::new(room, (frame.origin.y + frame.size.height - origin.y).max(Abs::ZERO));
                // The placement's own alignment becomes the alignment inside
                // it, so `place(top+center)[...]` centres its lines as well as
                // the block.
                let inner = Frame {
                    origin,
                    size: available,
                    align: align.x.unwrap_or(frame.align),
                    // Lines align within what the block turned out to be, not
                    // within the space left to the page edge -- a placement is
                    // a shrink-to-fit box, and this is the width it fitted to.
                    // It is what makes `place(top+left)` holding two centred
                    // lines centre the short one under the long one, which is
                    // the only reading of `align(center)` that means anything
                    // when the block has no width of its own.
                    align_width: Some(size.width),
                };
                // A group of its own, carrying the arithmetic that put it here.
                // Layout knows the anchor and the offset and has always thrown
                // both away, keeping only their sum -- but the sum is not what
                // the author wrote, and §66 asks that source-level meaning
                // survive into the scene. A developer tool can now draw the
                // offset rather than only the result of it.
                //
                // Skipped while measuring: a measuring pass must add nothing to
                // the scene it is measuring in.
                let placed = if self.measuring {
                    parent
                } else {
                    let group = scene.add_group(parent);
                    let sides = (
                        match align.x {
                            None | Some(HAlign::Left) => stage_scene::Side::Start,
                            Some(HAlign::Center) => stage_scene::Side::Middle,
                            Some(HAlign::Right) => stage_scene::Side::End,
                        },
                        match align.y {
                            None | Some(VAlign::Top) => stage_scene::Side::Start,
                            Some(VAlign::Horizon) => stage_scene::Side::Middle,
                            Some(VAlign::Bottom) => stage_scene::Side::End,
                        },
                    );
                    scene.set_placement(
                        group,
                        stage_scene::Placement { anchor, offset, from: sides },
                    );
                    if let Some(wrote) = wrote {
                        scene.set_origin(group, *wrote);
                    }
                    Some(group)
                };
                self.lay_out(scene, placed, body, inner, style);
            }
            Item::Pane { name, width, height, body, origin } => {
                // Two nodes (see `stage_scene::Pane`): the window, which holds
                // the clip and never moves, and the view under it, whose
                // transform the runtime drives as the presenter zooms.
                let whose = format!("the pane `{name}`'s");
                let em = self.em(style);
                let size = Size::new(
                    self.usable(width.resolve_with(frame.size.width, em), "width", &whose),
                    self.usable(height.resolve_with(frame.size.height, em), "height", &whose),
                );
                let window = self.named_group(scene, parent, name, " for a pane", *origin);
                scene.set_transform(window, Transform::translate(frame.origin.x, frame.origin.y));
                scene.set_clip(window, Path::rect(Rect::from_origin_size(Point::ZERO, size)));
                scene.set_pane(window, stage_scene::Pane { size });
                scene.set_sizing(
                    window,
                    stage_scene::Sizing { width: Some(size.width), height: Some(size.height) },
                );

                // The body is laid out in the pane's *own* coordinates, from
                // its top-left corner, so the view below can be expressed about
                // the pane's middle rather than about wherever on the page the
                // pane happens to sit.
                //
                // And its lines align within the pane's own width. `Frame::at`
                // carries the *holder's* align width through, which is right
                // for a container that takes its width from its holder and
                // wrong for the one container that states its own: a caption
                // centred in a half-page window was centred within the page,
                // measured from the window's left edge.
                let view = scene.add_group(Some(window));
                let inner = Frame { align_width: Some(size.width), ..frame.at(Point::ZERO, size) };
                self.lay_out(scene, Some(view), body, inner, style);
                return Some(size);
            }
            Item::Blend { name, at, layers, origin } => {
                // A named group with one group per layer under it, all laid out
                // from the same origin so the pictures register. That is the
                // whole lowering: everything a blend *does* is the layers'
                // visibility and opacity, which every consumer below the
                // runtime already reads (§62, §19c).
                let group = self.named_group(scene, parent, name, " for a blend", *origin);

                if layers.is_empty() && !self.measuring {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!("the blend `{name}` has no layers, so it draws nothing"),
                        )
                        .with_help("give it layers with `.layer(name, content)`"),
                    );
                }

                let mut sizes: Vec<Size> = Vec::with_capacity(layers.len());
                for layer in layers {
                    let node = scene.add_group(Some(group));
                    let flowed = self.lay_out(scene, Some(node), &layer.body, frame, style);
                    // The same reading `Item::Box` takes of its contents: the
                    // greater of what the flow claimed and where the ink
                    // stopped. It is what the registration check below compares,
                    // so it has to be the size a person would measure with a
                    // ruler rather than the pen's idea of one.
                    let ink = bounds_under(scene, node);
                    sizes.push(Size::new(
                        (ink.max.x - frame.origin.x).max(flowed.width).max(Abs::ZERO),
                        (ink.max.y - frame.origin.y).max(flowed.height).max(Abs::ZERO),
                    ));
                }

                if !self.measuring {
                    self.check_blend(name, layers, &sizes);
                }

                scene.set_blend(
                    group,
                    stage_scene::Blend {
                        layers: layers.iter().map(|layer| layer.name.clone()).collect(),
                    },
                );

                // The mix the deck opened on. Skipped while measuring, so that
                // a blend is measured by the union of its layers rather than by
                // whichever one happens to be showing -- a hidden node
                // contributes no bounds, and a blend that opened on a small
                // layer would otherwise claim a small box and be placed as one.
                if !self.measuring {
                    // A layer the deck named, found among the layers it gave.
                    // Here and not in the builder, because here is where there
                    // is somewhere to say that it was not found: a misspelt
                    // layer used to open the blend on its first and leave an
                    // author looking at the wrong map with nothing to go on.
                    let at = at.position(layers).unwrap_or_else(|| {
                        let stage_doc::Mix::Layer(wanted) = at else { return 0.0 };
                        if !layers.is_empty() {
                            let where_ = match origin {
                                Some(origin) => format!(" at {origin}"),
                                None => String::new(),
                            };
                            let have: Vec<String> =
                                layers.iter().map(|layer| format!("`{}`", layer.name)).collect();
                            self.diagnostics.push(
                                Diagnostic::warning(
                                    Span::DETACHED,
                                    format!(
                                        "the blend `{name}`{where_} opens on `{wanted}`, which is not one of its layers"
                                    ),
                                )
                                .with_note("it opens on its first layer instead")
                                .with_help(format!("its layers are {}", have.join(", "))),
                            );
                        }
                        0.0
                    });
                    let children =
                        scene.get(group).map(|node| node.children.clone()).unwrap_or_default();
                    for (node, (drawn, opacity)) in
                        children.into_iter().zip(stage_doc::mixture(layers.len(), at))
                    {
                        scene.set_visible(node, drawn);
                        scene.set_opacity(node, opacity);
                    }
                }

                let width = sizes.iter().map(|size| size.width).fold(Abs::ZERO, Abs::max);
                let height = sizes.iter().map(|size| size.height).fold(Abs::ZERO, Abs::max);
                return Some(Size::new(width, height));
            }
            Item::Box { width, height, fill, stroke, radius, inset, clip, body } => {
                // An explicit width *constrains* the contents; without one the
                // box fits them.
                //
                // An em is the size in force where the box is written. It was
                // resolved with no size at all, so the em part fell out and
                // `width(em(20.0))` was a box of no width -- which wraps every
                // word onto a line of its own and says nothing.
                let em = self.em(style);
                let mut stated_width = width.map(|w| w.resolve_with(frame.size.width, em));
                let mut stated_height = height.map(|h| h.resolve_with(frame.size.height, em));
                let mut inset = *inset;
                // A negative size has no reading. The rectangle it describes has
                // its right edge left of its left one, the renderer draws
                // nothing, and the inset subtracted twice from the available
                // space quietly makes the *contents* wider than the box. §34
                // says diagnose and carry on, so each is reported once and
                // clamped to zero: the box keeps its place and its contents
                // still appear.
                //
                // Reported here rather than at the builder because the value is
                // not known until it is resolved: `width(percent(-10.0))` is a
                // fraction of a frame the deck never sees. What is missing is
                // the line that wrote it -- `Item::Box` carries no `Origin` the
                // way a placement and a plane do -- so the message names the
                // measurement instead, which is at least searchable.
                for (what, value) in [
                    ("width", stated_width.as_mut()),
                    ("height", stated_height.as_mut()),
                    ("inset", Some(&mut inset)),
                ] {
                    let Some(value) = value else { continue };
                    if *value >= Abs::ZERO && value.is_finite() {
                        continue;
                    }
                    // Said once. Measuring lays the same box out again, and a
                    // box inside an aligned one is measured before it is drawn,
                    // so reporting from both passes says everything twice.
                    if !self.measuring {
                        self.diagnostics.push(
                            Diagnostic::error(
                                Span::DETACHED,
                                if value.is_finite() {
                                    format!("a box's {what} cannot be negative")
                                } else {
                                    format!("a box's {what} must be a finite length")
                                },
                            )
                            .with_note(format!(
                                "it came to {}; the box was drawn with none",
                                if value.is_finite() {
                                    format!("{:.3}in", value.to_inches())
                                } else {
                                    value.to_pt().to_string()
                                }
                            ))
                            .with_help("give it zero or more, or leave it out to fit the contents"),
                        );
                    }
                    *value = Abs::ZERO;
                }

                // An inset is counted at both edges, so one wider than half the
                // box leaves the contents a frame with its right edge left of
                // its left one. Nothing downstream refuses that: text wraps
                // against a negative width, which means every word starts its
                // own line, and the body is drawn from an origin *past* the
                // far edge of the box that is meant to contain it -- so a
                // clipped box shows nothing and an unclipped one spills. Half
                // the smaller side is the most that can be honoured, and it is
                // what a deck that wrote a large inset by mistake gets.
                let limit = stated_width
                    .unwrap_or(frame.size.width)
                    .min(stated_height.unwrap_or(frame.size.height))
                    / 2.0;
                if inset > limit {
                    if !self.measuring {
                        self.diagnostics.push(
                            Diagnostic::warning(
                                Span::DETACHED,
                                "a box's inset is wider than half the box".to_string(),
                            )
                            .with_note(format!(
                                "it came to {:.3}in, and {:.3}in was used instead",
                                inset.to_inches(),
                                limit.to_inches()
                            ))
                            .with_help(
                                "an inset is kept clear at every edge, so it is counted twice",
                            ),
                        );
                    }
                    inset = limit;
                }

                // The border goes in **before** the body, because draw order is
                // source order (§12) and a border belongs underneath what it
                // surrounds. It has no geometry yet: a box that fits its
                // contents does not know how big it is until they are laid out.
                //
                // Laying the body out twice -- once to measure, once to draw --
                // is the other way to do this, and is what layout used to do.
                // Measuring means laying out, so the work multiplied about
                // fourfold at every level of nesting: 0.26 s for six nested
                // boxes, 2.8 s for eight, 44 s for ten. `Scene::set_shape` is
                // what makes one pass enough.
                let empty = || Path::builder().finish();
                let fill_node = fill.map(|paint| {
                    scene.add_shape(parent, Shape::filled(empty(), Paint::solid(paint)))
                });
                let stroke_node = stroke.map(|(colour, thickness)| {
                    scene.add_shape(
                        parent,
                        Shape::stroked(
                            empty(),
                            stage_core::Stroke { width: thickness, ..Default::default() },
                            Paint::solid(colour),
                        ),
                    )
                });

                let available = Size::new(
                    stated_width.unwrap_or(frame.size.width) - inset * 2.0,
                    stated_height.unwrap_or(frame.size.height) - inset * 2.0,
                );
                let inner =
                    frame.at(Point::new(frame.origin.x + inset, frame.origin.y + inset), available);
                // A box that fits its contents fits the *longest* line, and a
                // shorter line has to centre within that width -- which is not
                // known until the body has been laid out. So where the contents
                // are aligned and the width is not stated, the body is measured
                // first after all.
                //
                // That is the two-pass path, and it is the expensive one; it is
                // taken only when the answer can differ. A box whose contents
                // are left-aligned -- which is most of them, and all of the ones
                // anybody nests -- lays out once, because aligning a line within
                // its own width does not move it.
                let fitted_width = match stated_width {
                    Some(width) => Some(width - inset * 2.0),
                    None if self.aligns(body, style, inner.align) => {
                        Some(self.measure_content(body, inner, style).width)
                    }
                    None => None,
                };
                let body_frame = Frame { align_width: fitted_width, ..inner };

                let group = scene.add_group(parent);
                // What the *deck asked for*, which is not what the box ends up
                // being: a stated width is a number an author can change, and a
                // box that fits its contents has no width in the source at all.
                if width.is_some() || height.is_some() {
                    scene.set_sizing(
                        group,
                        stage_scene::Sizing { width: stated_width, height: stated_height },
                    );
                }
                let flowed = self.lay_out(scene, Some(group), body, body_frame, style);

                // What the body turned out to occupy: the greater of what the
                // flow claimed and where the ink stopped, exactly as
                // `measure_content` decides it.
                let ink = bounds_under(scene, group);
                let content = Size::new(
                    (ink.max.x - inner.origin.x).max(flowed.width).max(Abs::ZERO),
                    (ink.max.y - inner.origin.y).max(flowed.height).max(Abs::ZERO),
                );
                let size = Size::new(
                    stated_width.unwrap_or(content.width + inset * 2.0),
                    stated_height.unwrap_or(content.height + inset * 2.0),
                );

                let rect = Rect::from_origin_size(frame.origin, size);
                let shape_path = if *radius > Abs::ZERO {
                    Path::rounded_rect(rect, stage_core::Corners::splat(*radius))
                } else {
                    Path::rect(rect)
                };
                if let Some(node) = fill_node
                    && let Some(paint) = fill
                {
                    scene.set_shape(node, Shape::filled(shape_path.clone(), Paint::solid(*paint)));
                }
                if let Some(node) = stroke_node
                    && let Some((colour, thickness)) = stroke
                {
                    scene.set_shape(
                        node,
                        Shape::stroked(
                            shape_path.clone(),
                            stage_core::Stroke { width: *thickness, ..Default::default() },
                            Paint::solid(*colour),
                        ),
                    );
                }
                if *clip {
                    // §10. The clip is the box's own shape, rounded corners
                    // included, so a figure inside a rounded box is rounded too
                    // rather than cut to the bounding rectangle. It goes on the
                    // group holding the contents, because the box's own fill and
                    // border must not be clipped by it -- a stroke straddles the
                    // edge, and half of it would disappear.
                    scene.set_clip(group, shape_path);
                }
                // A box's size is its *layout* size, which is not its ink: a
                // box with no fill and no border draws only its contents, and
                // the inset around them is space it occupies without marking.
                return Some(size);
            }
            Item::Image { path, width, height, plane } => {
                // Before the file is looked for, not after. A width the deck
                // computed wrongly is wrong whether or not the figure is where
                // it said, and a missing file is the louder of the two -- so
                // checking after meant that fixing the path was the only way to
                // find out about the width.
                let what = format!("`{path}`'s");
                let em = self.em(style);
                let w = self.usable_opt(*width, frame.size.width, em, "width", &what);
                let h = self.usable_opt(*height, frame.size.height, em, "height", &what);

                // A vector figure first: it becomes geometry rather than a
                // texture, so it stays sharp however far the camera goes in.
                if let Some(figure) = self.assets.figure(path) {
                    self.figure(scene, parent, path, &figure, w, h, frame, plane);
                    return None;
                }
                let Some(resolved) = self.assets.image(path) else {
                    self.diagnostics.push(
                        Diagnostic::error(Span::DETACHED, format!("cannot load `{path}`"))
                            .with_note("the slide was rendered without it")
                            .with_help("check the path, and that the file is beside the source"),
                    );
                    return None;
                };
                let size = fit(resolved.pixels, resolved.dpi, w, h);
                let node = scene
                    .add_image(parent, Image { resource: resolved.resource, size, crop: None });
                scene.set_transform(node, Transform::translate(frame.origin.x, frame.origin.y));
                self.declare_plane(scene, node, plane.as_ref(), size, path);
                // The width a deck asked for. A figure is almost always given
                // one axis and left to work the other out from its aspect
                // ratio, so the stated one is the number to show back.
                if width.is_some() || height.is_some() {
                    scene.set_sizing(node, stage_scene::Sizing { width: w, height: h });
                }
            }
            Item::Link { to, body } => {
                // The clickable region is the group's own bounds, which is what
                // the runtime hit-tests and what PDF export writes as an
                // annotation (§13).
                let group = scene.add_group(parent);
                self.lead(scene, group, to);
                self.lay_out(scene, Some(group), body, frame, style);
            }
            Item::Rotate { degrees, body } => {
                let group = scene.add_group(parent);
                let degrees = &self.a_number(*degrees, "a rotation", 0.0);
                // About the content's own centre, not the container's. They are
                // the same only when the content fills the container, and a
                // placed figure never does: a placement's frame runs from
                // wherever it starts to the edge of the page, so rotating about
                // *that* centre swings the figure across the slide by however
                // far it happened to sit from the margin. The reference deck's
                // thirteen scattered triangles are one figure placed thirteen
                // times, and under the old rule the ones nearest the left edge
                // were flung off the right of the page.
                //
                // And where the content is itself *placed*, about the middle of
                // where it was put. Measuring gives how far content reaches
                // from the corner it is laid out from, and half of that is its
                // middle only if it starts at that corner. A placement does
                // not: `rotate(90.0, place(..).at(5in, 3in).body(figure))`
                // reaches five inches and a figure's width across, so it was
                // turned about a point in the empty space before it -- the same
                // swing as the paragraph above describes, by the other route.
                // So that content is laid out first and asked where it is.
                if out_of_flow(&body.items) {
                    self.lay_out(scene, Some(group), body, frame, style);
                    let drawn = into_parent_space(scene, group, scene.world_bounds(group));
                    if !drawn.is_empty() {
                        scene.set_transform(
                            group,
                            stage_core::path::rotate_about(
                                stage_core::Angle::deg(*degrees),
                                drawn.center(),
                            ),
                        );
                    }
                    return None;
                }
                let size = self.measure_content(body, frame, style);
                let centre = Point::new(
                    frame.origin.x + size.width / 2.0,
                    frame.origin.y + size.height / 2.0,
                );
                scene.set_transform(
                    group,
                    stage_core::path::rotate_about(stage_core::Angle::deg(*degrees), centre),
                );
                self.lay_out(scene, Some(group), body, frame, style);
            }
            Item::List { numbered, items } => {
                let merged = self.page.text.merge(style);
                let size = size_of(&merged);
                let cap = self.cap_height(&merged);
                let step = self.line_height(&merged);
                let markers: Vec<String> = (0..items.len())
                    .map(|index| {
                        if *numbered {
                            format!("{}.", index + 1)
                        } else {
                            merged.list_marker.clone().unwrap_or_else(|| "\u{2022}".to_string())
                        }
                    })
                    .collect();
                // The body starts half an em after the widest marker, so every
                // item lines up whatever marks it -- `10.` is wider than `1.`,
                // and a tick is wider than a bullet. An indent fixed as a
                // multiple of the size instead left a bullet marooned an inch
                // from its own sentence.
                let indent = markers
                    .iter()
                    .map(|marker| self.measure(marker, &merged))
                    .fold(Abs::ZERO, Abs::max)
                    + size * 0.5;

                // What separates one item from the next. A wrapped item's own
                // lines are a leading apart; without this its last line and
                // the next item's first were *touching*, so the items read as
                // less separated than the lines inside them -- which is the
                // wrong way round, and is what a three-line bullet made
                // obvious. A stated paragraph spacing wins, because a list
                // item is a block and that is what saying so means.
                let gap = match merged.spacing {
                    Some(_) => self.paragraph_spacing(&merged, step),
                    None => self.leading(&merged),
                };

                let group = scene.add_group(parent);
                let mut y = Abs::ZERO;
                for (index, item) in items.iter().enumerate() {
                    // The item's own frame starts after the marker and is
                    // narrower by the same amount, so a wrapped line lines up
                    // under the first rather than under the marker.
                    //
                    // Narrower by the same amount *in both widths* (see
                    // `Frame`). `Frame::at` carries the align width through
                    // unchanged, which is right for a container that keeps its
                    // own left edge and wrong for one that has just moved its
                    // right: a centred item inside a 300pt box was centred
                    // within 300pt starting an indent in, so the whole list
                    // leant right and its longest line hung an indent past the
                    // box. The indent is charged once, not twice.
                    let at = frame.at(
                        Point::new(frame.origin.x + indent, frame.origin.y + y),
                        Size::new(frame.size.width - indent, frame.size.height - y),
                    );
                    let body = Frame {
                        align_width: at.align_width.map(|within| (within - indent).max(Abs::ZERO)),
                        ..at
                    };
                    let height = self.measure_content(item, body, style);
                    self.lay_out(scene, Some(group), item, body, style);

                    // The marker shares the item's first baseline, which is a
                    // capital's height below the item's top *plus* however far
                    // that line was moved down to make room for something
                    // taller than a capital. Drawn a capital's height down and
                    // no further, a bullet beside `|x|^2` or a hatted letter sat
                    // above the words it marks, by as much as the superscript
                    // or the accent rose -- each bullet at its own height, which
                    // is what a column of them makes plain. So the item is laid
                    // out first and the marker drawn after, at the drop its
                    // first line actually took; a line of plain words takes
                    // none, and its marker is where it always was.
                    let marker = &markers[index];
                    let base = self.first_base.unwrap_or(cap + self.first_down);
                    let at = Point::new(frame.origin.x, frame.origin.y + y + base);
                    self.draw_text(scene, Some(group), marker, &merged, at);
                    y += height.height.max(step);
                    if index + 1 < items.len() {
                        y += gap;
                    }
                }
            }
            Item::Styled { style: own, body } => {
                // The inner scope wins over the outer one, which is what makes
                // a nested `text(...)` mean anything at all.
                let merged = style.merge(own);
                let group = scene.add_group(parent);
                self.lay_out(scene, Some(group), body, frame, &merged);
            }
            Item::Faded { alpha, body } => {
                let group = scene.add_group(parent);
                let alpha = self.a_number(*alpha, "an opacity", 1.0);
                scene.set_opacity(group, alpha as f32);
                self.lay_out(scene, Some(group), body, frame, style);
            }
            Item::Tagged { name, body, origin } => {
                let group = self.named_group(scene, parent, name, "", *origin);
                self.lay_out(scene, Some(group), body, frame, style);
            }
            Item::Live(live) => {
                // A live region is a tagged group whose children can be
                // replaced. Tagged, because the identity a program addresses it
                // by is the same one the camera frames it by and a state hides
                // it by (§17) — three features, one name.
                let group = scene.add_group(parent);
                match Name::new(live.name.clone()) {
                    Some(name) => {
                        scene.set_name(group, name);
                    }
                    None => self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!("`{}` is not a usable name for a live region", live.name),
                        )
                        .with_help(NAME_RULE),
                    ),
                }
                if !self.measuring {
                    self.live.push(Slot {
                        name: live.name.clone(),
                        slide: self.slides.len(),
                        node: group,
                        frame,
                        style: style.clone(),
                        format: live.format.clone(),
                        template: live.placeholder.clone(),
                    });
                }
                self.lay_out(scene, Some(group), &live.placeholder, frame, style);
            }
            Item::Path { start, segments, closed, fill, stroke } => {
                // The shape's frame is the box its own coordinates describe, so
                // `place(..).at(1, 1)` on a path from (0,0) to (2,1) draws from
                // an inch in to three inches in. Coordinates may be negative;
                // the frame starts at the smallest of them rather than at zero,
                // and nothing is silently moved.
                let mut points = vec![*start];
                for segment in segments {
                    points.extend(segment.points());
                }
                // One coordinate that is not a number has no extent and makes a
                // path no renderer will draw, so it is said and nothing is.
                if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
                    self.a_number(f64::NAN, "a point of a path", 0.0);
                    return None;
                }
                let (min_x, max_x) = extent(points.iter().map(|p| p.x));
                let (min_y, max_y) = extent(points.iter().map(|p| p.y));
                let size = Size::new(max_x - min_x, max_y - min_y);

                if fill.is_none() && stroke.is_none() {
                    // Neither painted is a shape nobody can see, which is
                    // almost always a forgotten `.stroke(..)` rather than an
                    // intention (§34).
                    self.diagnostics.push(Diagnostic::warning(
                        Span::DETACHED,
                        "a path has neither a fill nor a stroke, so it draws nothing".to_string(),
                    ));
                }

                let shift = |at: Point| {
                    Point::new(frame.origin.x + (at.x - min_x), frame.origin.y + (at.y - min_y))
                };
                let mut builder = stage_core::Path::builder();
                builder.move_to(shift(*start));
                for segment in segments {
                    match segment {
                        stage_doc::Segment::To(at) => {
                            builder.line_to(shift(*at));
                        }
                        stage_doc::Segment::Curve(a, b, at) => {
                            builder.cubic_to(shift(*a), shift(*b), shift(*at));
                        }
                        stage_doc::Segment::Move(at) => {
                            builder.move_to(shift(*at));
                        }
                        stage_doc::Segment::Close => {
                            builder.close();
                        }
                    }
                }
                if *closed {
                    builder.close();
                }
                let path = builder.finish();

                // Fill first, then stroke over it, so a border sits on top of
                // its own interior the way `boxed` draws one.
                if let Some(colour) = fill {
                    scene.add_shape(
                        parent,
                        stage_scene::Shape::filled(
                            path.clone(),
                            stage_core::paint::Paint::solid(*colour),
                        ),
                    );
                }
                if let Some((colour, width)) = stroke {
                    scene.add_shape(
                        parent,
                        stage_scene::Shape::stroked(
                            path,
                            stage_core::stroke::Stroke::new(*width),
                            stage_core::paint::Paint::solid(*colour),
                        ),
                    );
                }
                // Reported the way every other block reports its size. Nothing
                // *reads* it today -- `place` measures its body's ink, which
                // includes a shape's -- but a `let _ = size` here read as the
                // size being discarded, and was reported as the reason a
                // centred shape would land wrong. It does not; a test now says
                // so, and this says what the arm always meant.
                return Some(size);
            }
            Item::Plot(plot) => {
                // A named plot is a named object like any other (§17): a step
                // can frame it, hide it, or say what part of it to show.
                let group = match &plot.name {
                    Some(name) => self.named_group(scene, parent, name, " for a plot", None),
                    None => scene.add_group(parent),
                };
                let images = self.plot_images(plot);
                if !self.measuring {
                    self.plots.push(PlotSlot {
                        slide: self.slides.len(),
                        node: group,
                        frame,
                        style: style.clone(),
                        plot: (**plot).clone(),
                        images: images.clone(),
                    });
                }
                let whole = stage_doc::plot::View::WHOLE;
                let stats = self.plot_into(scene, group, plot, &images, &whole, frame, style);
                self.report_plot(&stats);
            }
            Item::Video { path, width, height, fps, playback } => {
                // A video is placed exactly as a figure is (§26): it is not a
                // mode, it is a rectangle. What the runtime adds is a decoder
                // filling the texture behind it.
                let Some(resource) = self.assets.video(path) else {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!("`{path}` could not be opened as a video"),
                        )
                        .with_help(
                            "a video is a directory of numbered PNG or JPEG frames, or a file \
                             this machine can decode -- H.264 in an `.mp4` is the one every \
                             Windows has",
                        ),
                    );
                    return None;
                };
                // A speed the type system cannot refuse (§35): nought, a
                // negative, not a number. Said, and the video runs as itself.
                let mut playback = *playback;
                if !(playback.speed.is_finite() && playback.speed > 0.0) {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!(
                                "`{path}` cannot run at a speed of {}; it runs at its own",
                                playback.speed
                            ),
                        )
                        .with_help(
                            "a speed is a positive number: 1 is the video's own and 0.5 is \
                             half of it. A video that should not move is one nobody plays",
                        ),
                    );
                    playback.speed = 1.0;
                }
                let what = format!("`{path}`'s");
                let em = self.em(style);
                let w = self.usable_opt(*width, frame.size.width, em, "width", &what);
                let h = self.usable_opt(*height, frame.size.height, em, "height", &what);
                let size = fit(resource.pixels, resource.dpi, w, h);
                let node = scene
                    .add_video(parent, Image { resource: resource.resource, size, crop: None });
                scene.set_transform(node, Transform::translate(frame.origin.x, frame.origin.y));
                if !self.measuring {
                    self.videos.push(VideoSlot {
                        path: path.clone(),
                        slide: self.slides.len(),
                        node,
                        resource: resource.resource,
                        fps: *fps,
                        playback,
                    });
                }
            }
            Item::Group(inner) => {
                let _ = self.lay_out(scene, parent, inner, frame, style);
            }
            Item::Math { source, display } => {
                let Some(math) = self.fonts.math else {
                    self.diagnostics.push(
                        Diagnostic::error(Span::DETACHED, "no maths font is loaded")
                            .with_note(format!("the expression was `{source}`"))
                            .with_help(
                                "mathematics needs a font with a MATH table, such as New Computer Modern Math",
                            ),
                    );
                    return None;
                };

                let (node, errors) = stage_math::parse(source);
                for error in errors {
                    // The position the parser reported, not merely the equation
                    // it was in. A deck is a Rust program (§15b) so there is no
                    // file for a `Span` to index and the note is where a
                    // position can be said at all; quoting the whole expression
                    // pointed at everything, which in a long equation is the
                    // same as pointing at nothing.
                    let note = error.context(source);
                    let mut d = Diagnostic::error(Span::DETACHED, error.message).with_note(note);
                    if let Some(help) = error.help {
                        d = d.with_help(help);
                    }
                    self.diagnostics.push(d);
                }

                let size = size_of(&self.page.text.merge(style));
                // The font of the text around the equation, for its quoted
                // prose: the first the shaper would reach for in this style
                // (`face_of`), taken from the chain rather than through `self`
                // so the context does not hold `self` borrowed.
                let merged = self.page.text.merge(style);
                let chain = self.fonts.chain;
                let prose = chain
                    .order_in(Role::Text, cut_of(&merged), family_of(&merged))
                    .first()
                    .and_then(|index| chain.font(*index).map(|font| (*index, font)));
                let mut ctx = stage_math::Context::new(math.font, math.table, size.to_pt());
                if let Some((_, font)) = prose {
                    ctx = ctx.with_text_font(font);
                }
                let laid = ctx.layout(
                    &node,
                    if *display { stage_math::Style::DISPLAY } else { stage_math::Style::TEXT },
                );

                // A subtree nested past the maths engine's own layout cap comes
                // back as an empty box, so the equation still sets and part of
                // it is simply not there. Silence would make that look like a
                // notation this version does not draw, which is a different
                // problem with a different fix.
                if ctx.too_deep() {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            "part of an equation is nested too deeply to lay out".to_string(),
                        )
                        .with_note(format!("in `{source}`"))
                        .with_help("that part was left off the slide; the rest of it was set"),
                    );
                }

                for ch in ctx.missing() {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!(
                                "the mathematics font contains no {}",
                                stage_text::unicode::describe(ch)
                            ),
                        )
                        .with_note(format!("in `{source}`"))
                        .with_help("it was left out of the equation"),
                    );
                }

                // The origin is the equation's baseline, so it sits on the same
                // line as the text around it rather than at the frame's top.
                let origin = Point::new(frame.origin.x, frame.origin.y + Abs::pt(laid.ascent));
                let colour = self.page.text.merge(style).fill.unwrap_or(Color::BLACK);
                // Before `speech`, which borrows `self` for as long as the
                // returned `Speech` lives.
                let font =
                    crate::Face { font: math.font, id: self.math_font_index().unwrap_or(u64::MAX) };
                let speech = self.speech();
                let prose = prose.map(|(index, font)| crate::Face { font, id: index as u64 });
                let (_, stats) =
                    crate::lower(scene, parent, &laid, font, prose, origin, colour, speech);
                if stats.outlines_missing > 0 {
                    self.diagnostics.push(
                        Diagnostic::warning(
                            Span::DETACHED,
                            format!(
                                "{} glyph(s) in `{source}` have no outline",
                                stats.outlines_missing
                            ),
                        )
                        .with_help("they were left out of the slide"),
                    );
                }
            }
            Item::Pagebreak
            | Item::Text { .. }
            | Item::Space
            | Item::Spacing { .. }
            | Item::Counter { .. }
            | Item::Linebreak
            | Item::Parbreak => {}
        }
        None
    }

    /// How large one item is, drawn on its own.
    ///
    /// Goes straight to `positioned` rather than through `lay_out`. Routing it
    /// through `lay_out` sends the item back to `inline`, which measures it
    /// again: the first version of this recursed until the stack ran out.
    fn measure_item(&mut self, item: &Item, available: Size, style: &TextStyle) -> Size {
        let key = MeasureKey::new(
            Measured::Item(std::ptr::from_ref(item) as usize),
            available,
            HAlign::Left,
        );
        if !self.fresh_measures
            && let Some((seen, size)) = self.measured.get(&key)
            && seen == style
        {
            return *size;
        }
        let mut scratch = Scene::new();
        let at_origin =
            Frame { origin: Point::ZERO, size: available, align: HAlign::Left, align_width: None };
        // Measuring must not report the same problem twice, and must not record
        // a live region: this scene is about to be thrown away.
        let saved = std::mem::replace(&mut self.diagnostics, Diagnostics::new());
        let was_measuring = std::mem::replace(&mut self.measuring, true);
        self.positioned(&mut scratch, None, item, at_origin, style);
        self.measuring = was_measuring;
        self.diagnostics = saved;

        let bounds = scratch.bounds();
        let size = if bounds.is_empty() {
            Size::new(Abs::ZERO, Abs::ZERO)
        } else {
            Size::new(bounds.max.x, bounds.max.y)
        };
        if !self.fresh_measures {
            self.measured.insert(key, (style.clone(), size));
        }
        size
    }

    /// Measures what content would occupy, without drawing it.
    ///
    /// Done by laying it out into a scratch scene and taking the extent. Slower
    /// than a dedicated measuring pass, and correct by construction: there is
    /// no second implementation to drift out of step with the first.
    fn measure_content(&mut self, content: &Content, frame: Frame, style: &TextStyle) -> Size {
        let key = MeasureKey::new(
            Measured::Content(std::ptr::from_ref(content) as usize),
            frame.size,
            frame.align,
        );
        if !self.fresh_measures
            && let Some((seen, size)) = self.measured.get(&key)
            && seen == style
        {
            return *size;
        }
        let mut scratch = Scene::new();
        // Measured *unaligned*. Alignment shifts finished lines within their
        // container, so measuring with it in force asks how wide the content is
        // once it has been pushed across the container — which is the container
        // width, whatever the content. A centred box then measured as wide as
        // the page and was placed as though it were.
        let at_origin = Frame { origin: Point::ZERO, align_width: None, ..frame };
        // Measuring must not report the same problem twice, and must not record
        // a live region: this scene is about to be thrown away.
        let saved = std::mem::replace(&mut self.diagnostics, Diagnostics::new());
        let was_measuring = std::mem::replace(&mut self.measuring, true);
        let flowed = self.lay_out(&mut scratch, None, content, at_origin, style);
        self.measuring = was_measuring;
        self.diagnostics = saved;

        let bounds = bounds_of_boxes(&scratch);
        let size = if bounds.is_empty() {
            // Nothing was drawn outside a line, but the flow still claimed
            // space -- which for a block of text is all of it.
            flowed
        } else {
            // The greater of what the flow claimed and where the ink stopped.
            // They differ in both directions: a glyph's ink stops short of its
            // advance, and a `place` inside draws beyond the pen without moving
            // it.
            Size::new(bounds.max.x.max(flowed.width), bounds.max.y.max(flowed.height))
        };
        if !self.fresh_measures {
            self.measured.insert(key, (style.clone(), size));
        }
        size
    }

    /// Runs `f` with the measuring cache off, for content that is not the
    /// document's own and so has no address to be known by (`measured`).
    fn with_fresh_measures<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let was = std::mem::replace(&mut self.fresh_measures, true);
        let done = f(self);
        self.fresh_measures = was;
        done
    }
}

/// [`bounds_of_boxes`], under one node rather than over the whole scene.
///
/// What a box needs in order to find out how large its contents turned out to
/// be, having laid them out rather than measured them first.
fn bounds_under(scene: &Scene, root: stage_core::NodeId) -> Rect {
    let mut out = None;
    walk_boxes(scene, root, &mut out);
    let world = out.unwrap_or_else(|| Rect::from_corners(Point::ZERO, Point::ZERO));
    into_parent_space(scene, root, world)
}

/// A rectangle in the scene's coordinates, in those `root` is laid out in.
///
/// Split from [`bounds_under`] because a rotation asks the same question of a
/// different rectangle: where, in the frame it was given, did its contents
/// actually land.
fn into_parent_space(scene: &Scene, root: stage_core::NodeId, world: Rect) -> Rect {
    // Back into the space the caller is laying out in, which is `root`'s
    // parent's — the same space its `Frame::origin` is expressed in.
    //
    // For every container in this engine but one those are the same thing,
    // because nothing carried a transform and everything was laid out in page
    // coordinates. A pane (§19b) is the first that does: its window translates
    // to where it sits so that what is inside can have coordinates of its own.
    // Without this, a box inside a pane measured its contents as reaching from
    // the *page's* origin, so it came out as wide and as tall as the pane
    // however small the figure in it was.
    let Some(parent) = scene.get(root).and_then(|node| node.parent) else { return world };
    let Some(inverse) = scene.world_transform(parent).invert() else { return world };
    if inverse.is_identity(1e-12) {
        return world;
    }
    let corners = [
        world.min,
        Point::new(world.max.x, world.min.y),
        world.max,
        Point::new(world.min.x, world.max.y),
    ];
    let mut local = Rect::nothing();
    for corner in corners {
        let at = inverse.apply(corner);
        local = local.union(Rect::from_corners(at, at));
    }
    local
}

/// The bounds of everything drawn, counting a text run as its line box.
///
/// # Why glyph outlines are excluded
///
/// A glyph's ink is not its layout box. A `3` has a round top and bottom that
/// overshoot the capitals and the baseline by a fraction of a point; a `1` is
/// flat at both. Measuring a block by its ink therefore makes its *height*
/// depend on which characters happen to be in it — and a `place(Bottom + ..)`
/// anchored to that height moves.
///
/// That was not a theory. A page number set from a counter sat 0.4 pt higher on
/// the pages numbered 3, 5, 6, 8 and 9 than on the pages numbered 1, 2, 4 and 7,
/// in every deck, because those digits have round bottoms. Nobody would ever
/// have seen it; the exact-match golden harness saw it the first time a slide
/// sequence was merged into states and the numbers were renumbered (§50).
///
/// So a text run contributes the line it sits on, which the flow already
/// tracks, and everything else — an image, a rule, a nested `place`, a rotated
/// figure — contributes its ink, because for those the ink *is* the box.
fn bounds_of_boxes(scene: &Scene) -> Rect {
    let mut out = None;
    for root in scene.roots() {
        walk_boxes(scene, *root, &mut out);
    }
    out.unwrap_or_else(|| Rect::from_corners(Point::ZERO, Point::ZERO))
}

/// One node and its subtree, for [`bounds_of_boxes`] and [`bounds_under`].
fn walk_boxes(scene: &Scene, id: stage_core::NodeId, out: &mut Option<Rect>) {
    let Some(node) = scene.get(id) else { return };
    if node.is_hidden() {
        return;
    }
    // A run's glyph outlines hang below it; the run's own extent is the line,
    // and the line is the pen's business rather than the ink's.
    if node.text.is_some() {
        return;
    }
    if matches!(node.kind, stage_scene::NodeKind::Shape(_) | stage_scene::NodeKind::Image(_)) {
        let bounds = scene.world_bounds(id);
        *out = Some(out.map_or(bounds, |held: Rect| held.union(bounds)));
    }
    for child in &node.children {
        walk_boxes(scene, *child, out);
    }
}

/// The line currently being built.
///
/// A line is one scene group whatever it holds — words, a box, an image, an
/// equation. It has to be, because alignment shifts the finished line once its
/// width is known, and anything drawn outside the group stays where it was.
/// Text moved and the coloured runs beside it did not, so a centred sentence
/// drew its emphasis on top of its own prose.
struct Line {
    group: stage_core::NodeId,
    /// Where on the line it started, so its width can be measured.
    start: Abs,
    /// The alignment the first content on this line asked for.
    ///
    /// A line is aligned once, when it is closed, and by then the style that
    /// asked for the alignment is long out of scope -- the caller that closes
    /// it is the *container*, which knows only its own default. Recording it
    /// here is what lets `place(bottom + right)` hold a centred block: without
    /// it, every line but the last was centred and the last was flush right,
    /// because the last one is finished by the container rather than by a
    /// break.
    ///
    /// First content wins, not last. An alignment is a property of the line,
    /// and a coloured phrase in the middle of a sentence must not be able to
    /// re-align the sentence around it.
    align: Option<HAlign>,
    /// The widest any line of this block has been.
    ///
    /// Carried across breaks, because it describes the *block* rather than the
    /// line. It is how wide the content turned out to be, measured the way
    /// alignment measures a line -- by the pen -- rather than by where the ink
    /// happened to stop. Those differ by a glyph's side bearing, which is
    /// invisible until something is aligned against it: a right-aligned page
    /// number measured by its ink lands a bearing's width left of where it
    /// belongs.
    widest: Abs,
    /// How things of different heights sit against each other on this line.
    ///
    /// Claimed the same way and for the same reason as the horizontal one.
    valign: Option<VAlign>,
    /// Each thing on the line that can be moved on its own, and how tall it is.
    ///
    /// Text is not in this list: it is drawn straight into the line's group, so
    /// it moves when the line does. Everything else gets a group of its own,
    /// which is what makes a swatch shiftable relative to the words beside it.
    items: Vec<(stage_core::NodeId, Abs)>,
    /// The tallest text box on the line, which is what the items align against.
    text: Abs,
    /// How tall the line turned out to be, recorded as it is built.
    height: Abs,
    /// Everything on the line that has a baseline, and how far below the
    /// line's top it was drawn with it.
    ///
    /// A run is drawn as if it were alone, a capital's height down. Beside
    /// something larger that is too high -- small words hung from the top of
    /// the large one, like washing -- and how large the largest is cannot be
    /// known until the line is closed. `sit` puts them all on `base` then.
    based: Vec<(stage_core::NodeId, Abs)>,
    /// How far below the line's top its baseline is: the most of those.
    base: Abs,
    /// The highest anything reaches above its own baseline.
    ///
    /// Only inline mathematics taller than a capital reaches past `base`, and
    /// the answer is not to let it overlap the line above: the whole line is
    /// moved down by the difference when it is placed, so the tall thing ends
    /// up exactly at the top and the baseline it shares moves with it.
    ascent: Abs,
    /// The lowest anything with a baseline reaches below it.
    descent: Abs,
    /// Where the block's first line had its baseline, if it had one. Carried
    /// across breaks like `first_down`.
    first_base: Option<Abs>,
    /// How far the block's *first* line was moved down when it was closed.
    ///
    /// Carried across breaks like `widest`, because it describes the block: it
    /// is where the block's first baseline ended up, a capital's height plus
    /// this below its top. A list marker is drawn against it (see
    /// `Item::List`), so a bullet sits on the baseline of the words beside it
    /// whatever inline mathematics made that line taller.
    first_down: Option<Abs>,
}

impl Line {
    fn new(scene: &mut Scene, parent: Option<stage_core::NodeId>, start: Abs) -> Self {
        Self {
            group: scene.add_group(parent),
            start,
            align: None,
            widest: Abs::ZERO,
            valign: None,
            items: Vec::new(),
            text: Abs::ZERO,
            height: Abs::ZERO,
            based: Vec::new(),
            base: Abs::ZERO,
            ascent: Abs::ZERO,
            descent: Abs::ZERO,
            first_base: None,
            first_down: None,
        }
    }

    /// Records something drawn with its baseline `base` below the line's top,
    /// reaching `ascent` above that baseline and `descent` below it.
    fn based(&mut self, node: stage_core::NodeId, base: Abs, ascent: Abs, descent: Abs) {
        self.based.push((node, base));
        self.base = self.base.max(base);
        self.ascent = self.ascent.max(ascent);
        self.descent = self.descent.max(descent);
    }

    /// The same for a run of words, which is whatever the line's group has
    /// gained since it held `before` children.
    fn based_from(&mut self, scene: &Scene, before: usize, cap: Abs) {
        let Some(group) = scene.get(self.group) else { return };
        for &node in group.children.iter().skip(before) {
            self.based(node, cap, cap, Abs::ZERO);
        }
    }

    /// How far below the line's top the lowest thing on its baseline reaches.
    fn depth(&self) -> Abs {
        self.base + self.descent
    }

    /// How far above the line's nominal top anything on it reaches.
    fn rise(&self) -> Abs {
        (self.ascent - self.base).max(Abs::ZERO)
    }

    /// Records the alignment in force, if this line has none yet.
    fn claim(&mut self, align: HAlign) {
        self.align.get_or_insert(align);
    }

    /// The same, for the vertical axis.
    fn claim_valign(&mut self, valign: Option<VAlign>) {
        if self.valign.is_none() {
            self.valign = valign;
        }
    }

    /// Records something on the line that can be moved on its own.
    fn hold(&mut self, node: stage_core::NodeId, height: Abs) {
        self.items.push((node, height));
        self.height = self.height.max(height);
    }

    /// Records a run of text, which moves with the line rather than alone.
    fn hold_text(&mut self, cap: Abs) {
        self.text = self.text.max(cap);
        self.height = self.height.max(cap);
    }

    /// Sits everything on the line against everything else, once the line's
    /// height is known.
    ///
    /// Nothing to do in the default case, where things hang from the top of the
    /// line: that is where they were drawn. `Horizon` centres each of them and
    /// `Bottom` drops them, and the *text* moves too — the line's own group
    /// carries it, so each item moves by the difference between its offset and
    /// the text's.
    fn sit(&self, scene: &mut Scene) -> Abs {
        let lower = |scene: &mut Scene, node, by: Abs| {
            if by != Abs::ZERO {
                let was = scene.get(node).map_or(Transform::IDENTITY, |n| n.transform);
                scene.set_transform(node, Transform::translate(Abs::ZERO, by).pre_concat(was));
            }
        };
        for (node, base) in &self.based {
            // An item is placed against the line below when the deck says how.
            if self.valign.is_none() || !self.items.iter().any(|(item, _)| item == node) {
                lower(scene, *node, self.base - *base);
            }
        }
        let Some(valign) = self.valign else { return Abs::ZERO };
        let offset = |height: Abs| match valign {
            VAlign::Top => Abs::ZERO,
            VAlign::Horizon => (self.height - height) / 2.0,
            VAlign::Bottom => self.height - height,
        };
        let text = offset(self.text);
        for (node, height) in &self.items {
            let shift = offset(*height) - text;
            if shift != Abs::ZERO {
                let was = scene.get(*node).map_or(Transform::IDENTITY, |n| n.transform);
                scene.set_transform(*node, Transform::translate(Abs::ZERO, shift).pre_concat(was));
            }
        }
        text
    }

    /// Aligns this line and begins the next.
    ///
    /// `fallback` is the container's own alignment, used when nothing claimed
    /// the line -- an empty line, or one holding only space.
    /// Returns how far the closed line had to be pushed down, which the caller
    /// adds to the next line's start: the line grew, so the one after it
    /// begins lower.
    #[must_use]
    fn wrap(
        &mut self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        frame: Frame,
        fallback: HAlign,
        end: Abs,
    ) -> Abs {
        let down = self.sit(scene) + self.rise();
        let base = (self.base > Abs::ZERO).then_some(down + self.base);
        align_line(scene, self.group, frame, self.align.unwrap_or(fallback), self.start, end, down);
        let (widest, rise) = (self.widest.max(end - self.start), self.rise());
        // Of the first line, whatever that has: a figure's has no baseline, and
        // the second line's is not the block's.
        let first_base = if self.first_down.is_some() { self.first_base } else { base };
        let first_down = self.first_down.unwrap_or(down);
        *self = Self::new(scene, parent, Abs::ZERO);
        self.first_base = first_base;
        self.widest = widest;
        self.first_down = Some(first_down);
        rise
    }

    /// Aligns this line without starting another.
    fn finish(&mut self, scene: &mut Scene, frame: Frame, fallback: HAlign, end: Abs) {
        self.widest = self.widest.max(end - self.start);
        let down = self.sit(scene) + self.rise();
        let base = (self.base > Abs::ZERO).then_some(down + self.base);
        align_line(scene, self.group, frame, self.align.unwrap_or(fallback), self.start, end, down);
        if self.first_down.is_none() {
            self.first_down = Some(down);
            self.first_base = base;
        }
    }
}

/// Whether an item is words that were only given a name, a link, a style or an
/// opacity: something that sits on a line as those words would.
fn is_only_named(item: &Item) -> bool {
    matches!(
        item,
        Item::Tagged { .. }
            | Item::Link { .. }
            | Item::Faded { .. }
            | Item::Styled { .. }
            | Item::Live(_)
    )
}

/// How many children a node has.
fn children_of(scene: &Scene, node: stage_core::NodeId) -> usize {
    scene.get(node).map_or(0, |node| node.children.len())
}

/// Shifts a finished line to its container's alignment.
///
/// Applied to the line's group once its width is known, because where a centred
/// line *starts* depends on where it ends. A left-aligned line moves by nothing,
/// which is the common case and costs an identity transform.
fn align_line(
    scene: &mut Scene,
    line: stage_core::NodeId,
    frame: Frame,
    align: HAlign,
    from: Abs,
    to: Abs,
    down: Abs,
) {
    let across = match frame.align_width {
        Some(within) => {
            let slack = within - (to - from);
            match align {
                HAlign::Left => Abs::ZERO,
                HAlign::Center => slack / 2.0,
                HAlign::Right => slack,
            }
        }
        None => Abs::ZERO,
    };
    if across != Abs::ZERO || down != Abs::ZERO {
        scene.set_transform(line, Transform::translate(across, down));
    }
}

/// A run of words, one piece for each line it was written on.
///
/// A string that runs over two lines of a deck's source holds a newline, and so
/// does a value a program wrote with `println!`. A newline is whitespace no
/// font draws: the shaper gave it no advance, and rightly exempts whitespace
/// from the missing-character report, so the last word of one line was set
/// hard against the first of the next -- `linesecond` -- with nothing said.
///
/// Three readings, each the one a person means:
///
/// - **A newline between words is a line break**, the same one `linebreak()`
///   writes.
/// - **The whitespace that starts a continued line is dropped.** It is the
///   indentation of the source, which is wherever the code happens to be; a
///   space at the start of a line is already read that way (`Item::Space`).
/// - **A newline at the very end is nothing.** A value that ends with one is a
///   program's habit, and a live region that grew an empty line for it would
///   move whatever is under it the first time the program spoke.
///
/// A carriage return before a newline goes with it, for a value that arrives
/// from a program on this platform.
fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    fn bare(piece: &str) -> &str {
        piece.strip_suffix('\r').unwrap_or(piece)
    }
    let text = text.strip_suffix('\n').map_or(text, bare);
    text.split('\n').enumerate().map(|(index, piece)| {
        let piece = bare(piece);
        if index > 0 { piece.trim_start_matches([' ', '\t']) } else { piece }
    })
}

/// The family a style asks for, if it asks for one.
///
/// A free function because the shaper takes a borrow and the style may not
/// outlive the call site otherwise.
fn family_of(style: &TextStyle) -> Option<&str> {
    style.font.as_deref()
}

/// Sets a plot's words, lending the plotter this renderer's shaper.
///
/// The plotter owns where things go and knows nothing about fonts; this owns
/// the fonts and knows nothing about axes, which is the line §29 wants between
/// them. A label is content, so it is laid out the way content on a slide is —
/// and a title can be bold, a curve can be keyed by its equation, a tick can
/// read a fraction of pi — without the plotter having a text engine of its own.
struct PlotPen<'r, 'a> {
    renderer: &'r mut Renderer<'a>,
    /// The style a plot's lettering is set in: the one in force where the plot
    /// was written, at the plot's own size.
    style: TextStyle,
}

/// The words of a label that is nothing but words.
///
/// What every generated tick label is and what most authored ones are. Those
/// are shaped and drawn as one run, which is what a plot's lettering has always
/// been; anything with a style of its own, an equation or a break in it goes
/// the long way round, through layout.
fn only_words(label: &Content) -> Option<&str> {
    match label.items.as_slice() {
        [Item::Text { text, style }] if *style == TextStyle::default() && !text.contains('\n') => {
            Some(text)
        }
        _ => None,
    }
}

impl PlotPen<'_, '_> {
    fn shape(&self, text: &str) -> stage_text::ShapedRun {
        shape_in(
            self.renderer.fonts.chain,
            text,
            size_of(&self.style).to_pt(),
            Role::Text,
            cut_of(&self.style),
            self.style.font.as_deref(),
        )
    }

    /// The room a label is laid out in: as much as it wants, so it never wraps.
    ///
    /// A label is a line. One that needs two says so with a break.
    fn room(origin: Point) -> Frame {
        Frame {
            origin,
            size: Size::new(Abs::inches(1000.0), Abs::inches(1000.0)),
            align: HAlign::Left,
            align_width: None,
        }
    }
}

impl crate::plot::Pen for PlotPen<'_, '_> {
    fn measure(&mut self, label: &Content) -> Size {
        match only_words(label) {
            Some(text) => {
                Size::new(Abs::pt(self.shape(text).width), self.renderer.line_height(&self.style))
            }
            // Laid out afresh: a label may be a copy's (`Renderer::measured`).
            None => {
                let style = &self.style;
                self.renderer.with_fresh_measures(|renderer| {
                    renderer.measure_content(label, Self::room(Point::ZERO), style)
                })
            }
        }
    }

    fn line(&mut self) -> Abs {
        self.renderer.line_height(&self.style)
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        parent: stage_core::NodeId,
        label: &Content,
        at: Point,
        anchor: crate::plot::TextAnchor,
        colour: Color,
    ) -> Size {
        let point_size = size_of(&self.style);
        let Some(text) = only_words(label) else {
            // Laid out as content, then put where the anchor says by its box.
            // A line of text measures from the top of its capitals to its
            // baseline, so centring that box on a point puts the middle of a
            // digit on it, which is where the short way round puts it too.
            let size = self.measure(label);
            let cap = self.renderer.cap_height(&self.style);
            let x = match anchor.x {
                HAlign::Left => at.x,
                HAlign::Center => at.x - size.width / 2.0,
                HAlign::Right => at.x - size.width,
            };
            let y = match anchor.y {
                VAlign::Horizon => at.y - size.height / 2.0,
                VAlign::Top => at.y + point_size - cap,
                VAlign::Bottom => at.y - point_size * 0.28 - size.height,
            };
            let style = TextStyle { fill: Some(colour), ..self.style.clone() };
            let group = scene.add_group(Some(parent));
            self.renderer.with_fresh_measures(|renderer| {
                renderer.lay_out(scene, Some(group), label, Self::room(Point::new(x, y)), &style)
            });
            return size;
        };

        let run = self.shape(text);
        let width = Abs::pt(run.width);
        // The anchor says where the *text* sits and the pen draws from a
        // baseline, so a label centred on a tick moves left by half its width
        // and one beside the y-axis by all of it. The vertical nudge for a
        // label level with its point is about a third of the size, which puts
        // the middle of a digit on the line rather than its baseline.
        let x = match anchor.x {
            HAlign::Left => at.x,
            HAlign::Center => at.x - width / 2.0,
            HAlign::Right => at.x - width,
        };
        let y = match anchor.y {
            VAlign::Horizon => at.y + point_size * 0.36,
            VAlign::Top => at.y + point_size,
            VAlign::Bottom => at.y - point_size * 0.28,
        };
        draw_run(
            scene,
            Some(parent),
            text,
            &run,
            Point::new(x, y),
            self.renderer.fonts,
            colour,
            self.style.oblique,
        );
        Size::new(width, self.renderer.line_height(&self.style))
    }
}

/// Turns a shaped run into glyph nodes at a baseline.
///
/// A free function because two callers need it and only one of them is text
/// flow: a plot's tick labels are set by the same shaper, through a closure
/// that knows nothing about fonts (§29).
#[allow(clippy::too_many_arguments)]
fn draw_run(
    scene: &mut Scene,
    parent: Option<stage_core::NodeId>,
    source: &str,
    run: &stage_text::ShapedRun,
    at: Point,
    fonts: &Fonts<'_>,
    colour: Color,
    slanted: bool,
) {
    // A synthetic oblique is a shear about the baseline. Twelve degrees is the
    // conventional amount and close to what a designed italic leans by; the
    // scene's y runs down, so the coefficient is negative to push the *tops* of
    // the letters right.
    //
    // The advance is unchanged, which is correct: a slanted run occupies the
    // same width and leans over whatever follows it, exactly as a typewriter
    // would have done it.
    //
    // It sits on the *group* rather than on each glyph, which is exactly
    // equivalent: a shear about the baseline is linear in y alone, and a
    // translation along x commutes with it. That equivalence is what lets a
    // slanted run still be written as text rather than as outlines, since a
    // reader's text matrix can carry the same shear.
    let shear = if slanted {
        Transform::new(1.0, 0.0, -OBLIQUE_SLANT, 1.0, Abs::ZERO, Abs::ZERO)
    } else {
        Transform::IDENTITY
    };

    for (start, end) in spans(run) {
        let glyphs = &run.glyphs[start..end];
        let Some(first) = glyphs.first() else { continue };

        let group = scene.add_group(parent);
        scene.set_transform(group, Transform::translate(at.x, at.y).pre_concat(shear));

        for glyph in glyphs {
            let Some(font) = fonts.chain.font(glyph.font) else { continue };
            let Some(path) = font.outline(glyph.glyph) else { continue };
            let node = scene.add_shape(
                Some(group),
                Shape::filled(path, Paint::solid(glyph.color.unwrap_or(colour)))
                    .from_glyph(glyph.font as u64, glyph.glyph.0),
            );
            scene.set_transform(
                node,
                Transform::translate(Abs::pt(glyph.x), Abs::ZERO)
                    .pre_concat(Transform::uniform_scale(font.scale(glyph.size))),
            );
        }

        // What the outlines say, for a consumer that wants the text (§16's
        // semantic metadata, ADR-0008's searchable handout). Layers of a colour
        // glyph are excluded by `spans`: one glyph drawn several times in
        // several colours is not a letter a reader can select.
        if first.color.is_some() {
            continue;
        }
        let from = first.cluster.min(source.len());
        let to = run.glyphs.get(end).map_or(source.len(), |next| next.cluster.min(source.len()));
        let text = source.get(from..to).unwrap_or_default().to_string();
        scene.set_text(
            group,
            stage_scene::TextRun {
                text,
                font: u16::try_from(first.font).unwrap_or(u16::MAX),
                size: first.size,
                fill: colour,
                glyphs: glyphs
                    .iter()
                    .map(|glyph| stage_scene::PlacedGlyph {
                        glyph: glyph.glyph.0,
                        x: glyph.x,
                        cluster: u32::try_from(glyph.cluster.saturating_sub(from)).unwrap_or(0),
                    })
                    .collect(),
            },
        );
    }
}

/// Splits a shaped run into stretches that could be written as one piece of
/// text: same font, same size, and none of them a layer of a colour glyph.
///
/// Returned as index ranges rather than slices so the caller can look at the
/// glyph *after* a stretch, which is where the stretch's text ends.
fn spans(run: &stage_text::ShapedRun) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (index, glyph) in run.glyphs.iter().enumerate() {
        let same = out.last().is_some_and(|&(start, end)| {
            end == index && {
                let first = &run.glyphs[start];
                first.font == glyph.font
                    && first.size == glyph.size
                    && first.color.is_none()
                    && glyph.color.is_none()
            }
        });
        match (same, out.last_mut()) {
            (true, Some(last)) => last.1 = index + 1,
            _ => out.push((index, index + 1)),
        }
    }
    out
}

/// The gap between one line's baseline and the next line's capitals, when
/// nothing says otherwise.
///
/// Two thirds of an em clears a descender -- about a fifth of an em in the
/// faces the decks use -- with enough room left that the lines read as separate
/// without drifting apart. It is also what both reference presentations were
/// designed against, which matters: their `par(leading:)` settings are stated
/// relative to whatever the default is.
const DEFAULT_LEADING: Relative = Relative { abs: Abs::ZERO, ratio: 0.0, em: 0.65 };

/// What a name has to be, said the same way wherever one is refused.
///
/// Both halves, because a name can break either: the help used to list only
/// the characters, so `2nd-map` -- made of nothing else -- was told a rule it
/// already kept. `stage_core::Name::new` is where the rule lives.
const NAME_RULE: &str =
    "a name starts with a letter or underscore and holds only letters, digits, `-` and `_`";

/// A difference between two lengths that is arithmetic rather than layout.
///
/// A millionth of a point: seven orders of magnitude above what subtracting
/// two page-sized lengths loses, and four below a device pixel at any zoom a
/// camera reaches.
const ROUNDING: Abs = Abs::pt(1e-6);

/// How far a synthetic oblique leans, as a tangent.
///
/// Twelve degrees, which is the conventional slant and close to what a designed
/// italic leans by.
const OBLIQUE_SLANT: f64 = 0.212_556_6;

/// The cut a style asks for.
fn cut_of(style: &TextStyle) -> Cut {
    Cut::new(style.bold, style.italic)
}

/// The smallest size text is set at, whatever was asked for.
///
/// A point is below anything a slide would use and above anything that
/// produces an infinity when a metric is divided by it.
const MIN_TEXT_SIZE: Abs = Abs::pt(1.0);

/// The size a style asks for, made usable (§34).
///
/// A twelfth of an inch when nothing says otherwise, which is where the number
/// has always come from. What is new is the floor: a negative, zero or
/// non-finite size has no reading, and every consumer of one fails differently
/// and quietly. A negative size mirrors every glyph about its own origin and
/// draws the line backwards off the left of the page; a zero one collapses the
/// line box, so a whole block sits on one row with nothing legible in it; a NaN
/// makes every coordinate downstream a NaN, and a shape with a NaN corner is
/// simply not rasterized — a blank slide with nothing said.
///
/// Clamped rather than refused, because §34 asks for a slide plus a diagnostic
/// rather than neither. The diagnostic is `draw_text`'s, which is the one place
/// with somewhere to put it.
fn size_of(style: &TextStyle) -> Abs {
    match style.size {
        Some(size) if size.to_pt().is_finite() && size >= MIN_TEXT_SIZE => size,
        Some(_) => MIN_TEXT_SIZE,
        None => Abs::pt(12.0),
    }
}

/// Whether a style's size is one that could be set at all.
fn size_is_usable(style: &TextStyle) -> bool {
    style.size.is_none_or(|size| size.to_pt().is_finite() && size >= MIN_TEXT_SIZE)
}

/// Sizes an image from its authored width or height and its aspect ratio.
///
/// Giving one dimension preserves the ratio, which is what an author means by
/// `width: 16in`. Giving both is taken literally.
///
/// Takes the dimensions already resolved, so that the one check they all need —
/// [`Renderer::usable`] — happens once at the call site rather than being
/// repeated, or forgotten, in each of the three places a rectangle is sized.
fn fit(pixels: Size, dpi: Option<f64>, w: Option<Abs>, h: Option<Abs>) -> Size {
    let ratio =
        if pixels.width.to_pt() > 0.0 { pixels.height.to_pt() / pixels.width.to_pt() } else { 1.0 };
    match (w, h) {
        (Some(w), Some(h)) => Size::new(w, h),
        (Some(w), None) => Size::new(w, w * ratio),
        (None, Some(h)) => Size::new(if ratio > 0.0 { h / ratio } else { h }, h),
        // Nothing stated: the figure's own size. A file that says what
        // resolution it was made at is asking to be drawn at it; one that does
        // not gets a point to the pixel, which is the only other reading
        // available and is what a screenshot means.
        (None, None) => {
            let scale = 72.0 / dpi.filter(|d| *d > 0.0).unwrap_or(72.0);
            Size::new(pixels.width * scale, pixels.height * scale)
        }
    }
}

/// Whether content takes up no room on the line it appears in.
///
/// An absolutely placed item is out of flow by definition (§4.2), and so is
/// anything whose only contents are. The distinction matters because a wrapper
/// -- a tag, a fade -- is otherwise measured and drawn at the pen, which puts
/// the placement inside it wherever the pen happened to be rather than at its
/// own anchor.
///
/// Conservative: anything this does not recognise counts as taking up room, so
/// a new kind of item is laid out the way it was before rather than silently
/// escaping the line.
fn out_of_flow(items: &[Item]) -> bool {
    !items.is_empty()
        && items.iter().all(|item| match item {
            Item::Placed { .. } | Item::Space => true,
            Item::Group(inner) => out_of_flow(&inner.items),
            Item::Tagged { body, .. }
            | Item::Faded { body, .. }
            | Item::Styled { body, .. }
            | Item::Rotate { body, .. }
            | Item::Link { body, .. } => out_of_flow(&body.items),
            _ => false,
        })
}

/// The smallest and largest of a run of lengths.
///
/// `Rect` will not do: it is built from two corners and a path's points arrive
/// one at a time, in no order, possibly negative.
fn extent(values: impl Iterator<Item = Abs>) -> (Abs, Abs) {
    let mut lo = Abs::ZERO;
    let mut hi = Abs::ZERO;
    let mut seen = false;
    for value in values {
        if !seen {
            (lo, hi, seen) = (value, value, true);
        } else {
            lo = lo.min(value);
            hi = hi.max(value);
        }
    }
    (lo, hi)
}
