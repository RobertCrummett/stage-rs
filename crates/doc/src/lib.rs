//! The document model: what a slide *is*.
//!
//! A `Content` is a sequence of `Item`s, and an `Item` is a piece of a
//! document — a run of text, a placed block, a box, a figure, an equation. It
//! is the durable artefact of this project and the thing every other subsystem
//! agrees on:
//!
//! ```text
//!     authoring API  ─┐
//!                     ├─►  document model  ─►  layout  ─►  scene  ─►  renderer
//!     (future front   ─┘                                        └─►  PDF export
//!      ends)
//! ```
//!
//! # Why it is its own crate
//!
//! It used to live inside the crate that parsed a markup language, which made
//! it look like a language's internal representation. It is not: it is the
//! interface between *how a deck is written* and *how a slide is drawn*, and
//! §15 requires that the model be designed first and the way of building it
//! second. When decks became Rust programs, everything downstream of this
//! module was unaffected — which is what that separation was insurance
//! against, and the reason it earns a crate of its own.
//!
//! Nothing here knows about parsing, scenes, fonts, or a GPU. It depends on
//! `stage-core` for geometry and colour, and on nothing else.

#![forbid(unsafe_code)]

pub mod blend;
pub mod live;
pub mod plot;
pub mod state;
pub mod video;

pub use blend::{BlendLayer, Mix, mixture};
pub use live::{Format, Live, put_series, put_text};
pub use plot::{Dash, LocateMap, Marker, Plot, Scale, Series, Underlay};
pub use state::{Change, MIN_SCALE, Slide, Step, Target};
pub use video::{Cue, Playback};

use stage_core::{Abs, Color, Extent, Origin};

/// A length that may be part absolute and part relative.
///
/// The decks write `width: 100%` and `width: 16in` in the same position, and
/// `place(dx: -0.3in)` beside `width: 100%`. One type carrying both means the
/// call site does not have to care which was written; resolving needs a
/// containing dimension, which only layout has.
#[derive(Copy, Clone, PartialEq, Debug, Default)]
pub struct Relative {
    /// The absolute part.
    pub abs: Abs,
    /// The fraction of the containing dimension, where 1.0 is 100%.
    pub ratio: f64,
    /// Multiples of the font size in force where the length was written.
    ///
    /// A separate component rather than a ratio, because `em` and `%` measure
    /// against different things and collapsing them is wrong by whole orders
    /// of magnitude. An earlier version mapped `em` onto `ratio`, which turned
    /// the decks' `h(-0.2em)` — a fifth of a 44pt kern, about 9pt — into a
    /// fifth of the *container width*, about an inch and a half.
    pub em: f64,
}

impl Relative {
    /// A purely absolute length.
    pub fn absolute(abs: Abs) -> Self {
        Self { abs, ratio: 0.0, em: 0.0 }
    }

    /// A purely relative length, as a fraction of the container.
    pub fn ratio(ratio: f64) -> Self {
        Self { abs: Abs::ZERO, ratio, em: 0.0 }
    }

    /// A length in multiples of the font size.
    pub fn em(em: f64) -> Self {
        Self { abs: Abs::ZERO, ratio: 0.0, em }
    }

    /// Resolves against a containing dimension and a font size.
    pub fn resolve_with(self, whole: Abs, font_size: Abs) -> Abs {
        self.abs + whole * self.ratio + font_size * self.em
    }

    /// Resolves against a containing dimension, with no font size in scope.
    ///
    /// **The `em` part resolves to nothing**, so this is only for a caller that
    /// truly has no text size to offer -- and such a caller owes a diagnostic
    /// when `self.em` is not zero, because the deck wrote a length and is about
    /// to get none.
    ///
    /// This used to say that an image's width was such a place, "where an `em`
    /// has no meaning to begin with and silently dropping it is honest". It was
    /// neither: a figure is placed in a slide that has a text size, `em(8.0)`
    /// compiles as its width, and what the deck got was a figure of no width
    /// and no word about it. The same call sized boxes and panes and resolved
    /// a placement's offset. Layout resolves every one of them with
    /// [`Self::resolve_with`] now and nothing in it calls this.
    pub fn resolve(self, whole: Abs) -> Abs {
        self.abs + whole * self.ratio
    }

    /// Whether this has no relative part and can be used without a context.
    pub fn is_absolute(self) -> bool {
        self.ratio == 0.0 && self.em == 0.0
    }
}

/// Where a box sits within its container.
///
/// Two independent axes, either of which may be unset. `top+center` sets both;
/// `top` alone sets one and leaves the other to the caller's default. Keeping
/// them independent is what makes `+` on alignments meaningful rather than a
/// lookup table of sixteen named combinations.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Align {
    /// Horizontal placement.
    pub x: Option<HAlign>,
    /// Vertical placement.
    pub y: Option<VAlign>,
}

/// Horizontal alignment.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum HAlign {
    /// Against the left edge.
    Left,
    /// Centred.
    Center,
    /// Against the right edge.
    Right,
}

/// Vertical alignment.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum VAlign {
    /// Against the top edge.
    Top,
    /// Centred vertically.
    Horizon,
    /// Against the bottom edge.
    Bottom,
}

impl Align {
    /// Combines two alignments, as `top + center` does.
    ///
    /// Returns `None` when both set the same axis: `left + right` is a mistake
    /// worth reporting rather than silently taking one.
    pub fn combine(self, other: Self) -> Option<Self> {
        if (self.x.is_some() && other.x.is_some()) || (self.y.is_some() && other.y.is_some()) {
            return None;
        }
        Some(Self { x: self.x.or(other.x), y: self.y.or(other.y) })
    }

    /// How it would be written, for diagnostics.
    pub fn describe(self) -> String {
        let mut parts = Vec::new();
        match self.y {
            Some(VAlign::Top) => parts.push("top"),
            Some(VAlign::Horizon) => parts.push("horizon"),
            Some(VAlign::Bottom) => parts.push("bottom"),
            None => {}
        }
        match self.x {
            Some(HAlign::Left) => parts.push("left"),
            Some(HAlign::Center) => parts.push("center"),
            Some(HAlign::Right) => parts.push("right"),
            None => {}
        }
        if parts.is_empty() { "an alignment".into() } else { parts.join("+") }
    }
}

/// Combining the two halves of an alignment, as `Top + Left`.
///
/// The two axes are separate types, so `Left + Right` — an alignment with no
/// sensible reading — is a compile error rather than a runtime surprise or a
/// silent choice between them. That is the §15 principle applied to the
/// smallest thing in the API: make the wrong statement fail to compile.
///
/// Written either way round:
///
/// ```
/// # use stage_doc::{HAlign::Left, VAlign::Top};
/// assert_eq!(Top + Left, Left + Top);
/// ```
///
/// And not at all on one axis. §35 asks for a compile-fail test wherever the
/// compile error *is* the intended diagnostic, so that a refactor — an `Add`
/// impl added for convenience, say — cannot quietly make this typecheck:
///
/// ```compile_fail
/// # use stage_doc::HAlign::{Left, Right};
/// let _ = Left + Right;
/// ```
impl core::ops::Add<HAlign> for VAlign {
    type Output = Align;

    fn add(self, other: HAlign) -> Align {
        Align { x: Some(other), y: Some(self) }
    }
}

/// See [`VAlign`]'s `Add`; written in either order.
impl core::ops::Add<VAlign> for HAlign {
    type Output = Align;

    fn add(self, other: VAlign) -> Align {
        Align { x: Some(self), y: Some(other) }
    }
}

/// One axis alone is an alignment that leaves the other unconstrained, so
/// `place(Center)` and `place(Top + Center)` both work.
impl From<HAlign> for Align {
    fn from(x: HAlign) -> Self {
        Self { x: Some(x), y: None }
    }
}

/// See [`HAlign`]'s conversion.
impl From<VAlign> for Align {
    fn from(y: VAlign) -> Self {
        Self { x: None, y: Some(y) }
    }
}

/// An absolute length is a relative one that happens not to vary, which is
/// what lets `inches(6.5)` be given wherever a width is wanted without the
/// author converting it.
impl From<Abs> for Relative {
    fn from(abs: Abs) -> Self {
        Self::absolute(abs)
    }
}

/// A piece of a document.
///
/// Deliberately *not* a scene node. Content is what the language produces;
/// turning it into a scene needs fonts, measurements and a page, which is
/// layout's job (§64). Keeping the two apart is what lets a document be
/// evaluated and inspected in a test with no renderer.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Content {
    /// The items, in source order. §12 requires draw order to be deterministic
    /// and to follow the source unless something says otherwise.
    pub items: Vec<Item>,
}

impl Content {
    /// Empty content.
    pub fn new() -> Self {
        Self::default()
    }

    /// Content holding one item.
    pub fn single(item: Item) -> Self {
        Self { items: vec![item] }
    }

    /// Appends another piece.
    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    /// Concatenates, which is what `+` on content means.
    pub fn concat(mut self, other: Self) -> Self {
        self.items.extend(other.items);
        self
    }

    /// Whether it would draw nothing.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The number of items, not counting nested ones.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Every font family this content names, in the order first named.
    ///
    /// # Why the document is asked rather than told
    ///
    /// Font discovery loads a *requested* set of families and builds the
    /// fallback chain out of them. That set used to be a fixed list, which was
    /// right for the family a deck sets as its default -- it says so up front,
    /// in one place -- and wrong for every family named anywhere else.
    ///
    /// `text("Q.E.D.").font("Georgia")` in a deck whose default is Arial named
    /// a family that nothing then looked for. The run was set in Arial, and
    /// **no diagnostic said so**: the chain had no Georgia to miss, so nothing
    /// counted it as missing. §6 asks for explicit discovery and diagnostics
    /// and §34 forbids being quietly wrong; this is how the request learns
    /// what the document actually asks for.
    ///
    /// The match is exhaustive on purpose. A variant added later that can carry
    /// a style will not compile until somebody decides whether its family
    /// counts.
    pub fn families(&self) -> Vec<String> {
        let mut found = Vec::new();
        self.collect_families(&mut found);
        found
    }

    fn collect_families(&self, found: &mut Vec<String>) {
        for item in &self.items {
            match item {
                Item::Text { style, .. } => push_family(style, found),
                Item::Styled { style, body } => {
                    push_family(style, found);
                    body.collect_families(found);
                }
                Item::Placed { body, .. }
                | Item::Box { body, .. }
                | Item::Link { body, .. }
                | Item::Rotate { body, .. }
                | Item::Faded { body, .. }
                | Item::Tagged { body, .. }
                | Item::Pane { body, .. }
                | Item::Group(body) => body.collect_families(found),
                Item::Blend { layers, .. } => {
                    for layer in layers {
                        layer.body.collect_families(found);
                    }
                }
                Item::List { items, .. } => {
                    for entry in items {
                        entry.collect_families(found);
                    }
                }
                Item::Live(live) => live.placeholder.collect_families(found),
                // A plot's labels are content, so a title set in another
                // typeface names a family the same as a heading would.
                Item::Plot(plot) => {
                    for label in plot.labels() {
                        label.collect_families(found);
                    }
                }
                // Nothing below carries a text style: a maths run takes the
                // style in force where it sits, and the rest are geometry,
                // pixels or frames.
                Item::Space
                | Item::Linebreak
                | Item::Parbreak
                | Item::Spacing { .. }
                | Item::Path { .. }
                | Item::Image { .. }
                | Item::Math { .. }
                | Item::Counter { .. }
                | Item::Video { .. }
                | Item::Pagebreak => {}
            }
        }
    }
}

/// Adds a style's family, if it names one and it is not already known.
fn push_family(style: &TextStyle, found: &mut Vec<String>) {
    if let Some(family) = &style.font
        && !found.iter().any(|seen| seen == family)
    {
        found.push(family.clone());
    }
}

/// A bare string is content: a run of text in whatever style is in force.
///
/// This is what lets a helper take `impl Into<Content>` and accept `"Results"`
/// without ceremony at the call site.
///
/// A newline in the string is a line break and a tab is a space; see
/// `stage_deck::text`, which is the same run with a style on it.
impl From<&str> for Content {
    fn from(text: &str) -> Self {
        Self::single(Item::Text { text: text.to_string(), style: TextStyle::default() })
    }
}

/// See [`Content`]'s conversion from `&str`.
impl From<String> for Content {
    fn from(text: String) -> Self {
        Self::single(Item::Text { text, style: TextStyle::default() })
    }
}

/// A single item is content holding it.
impl From<Item> for Content {
    fn from(item: Item) -> Self {
        Self::single(item)
    }
}

/// A sequence of anything convertible, flattened in order.
impl<T: Into<Content>> From<Vec<T>> for Content {
    fn from(items: Vec<T>) -> Self {
        let mut out = Self::new();
        for item in items {
            out.items.extend(item.into().items);
        }
        out
    }
}

/// The same, from anything that iterates.
///
/// §15 says content is a value, and lists "collected from an iterator" among
/// the things that makes free. It was not free: a deck generating rows from a
/// data file could `.map(..).collect::<Vec<_>>()` and convert, or wrap the
/// iterator in `content![]`, but the obvious spelling did not compile.
///
/// Flattens, exactly as the `Vec` conversion does, so a helper returning
/// several items nests no deeper than writing them out would have.
impl<T: Into<Content>> FromIterator<T> for Content {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut out = Self::new();
        for item in items {
            out.items.extend(item.into().items);
        }
        out
    }
}

/// Joining content, which is what a sentence with formatting picked out inside
/// it looks like: `text("The ") + text("anomaly").bold()`.
///
/// Concatenation rather than any kind of arithmetic — the items of the right
/// side follow the items of the left, and §12's source order is preserved.
impl<T: Into<Content>> core::ops::Add<T> for Content {
    type Output = Self;

    fn add(mut self, other: T) -> Self {
        self.items.extend(other.into().items);
        self
    }
}

/// Which way an explicit space runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    /// Along the line.
    Horizontal,
    /// Down the page.
    Vertical,
}

/// A figure's declaration that it depicts a region of a named plane (§19b).
///
/// The *declaration*, as written, which is not the same as the correspondence
/// it produces: [`stage_core::PlaneMap`] is that, and layout builds it once the
/// figure has a size. Keeping the two apart is what lets an unusable extent
/// become a diagnostic pointing at the deck rather than a division by zero.
///
/// The name is an unvalidated `String` for the same reason [`Item::Tagged`]'s
/// is: validating in the builder would mean either sanitising a name the author
/// did not write or panicking in a deck, and the third option — carry it and
/// diagnose in layout, at a source location — is the one §34 asks for.
#[derive(Clone, PartialEq, Debug)]
pub struct Plane {
    /// What the plane is called. Matched against other figures; never
    /// interpreted (see [`stage_core::plane`]).
    pub name: String,
    /// What plane coordinates this figure's corners hold.
    pub extent: Extent,
    /// Which line declared it (§66), for the diagnostic if it cannot be used.
    pub origin: Option<Origin>,
}

/// Where a link goes, as the deck wrote it (§13).
///
/// The *written* form, which layout turns into a [`stage_core::Link`]. The name
/// is an unvalidated `String` for the reason [`Plane`]'s and [`Item::Tagged`]'s
/// are: a name that cannot be used becomes a diagnostic at a source location,
/// not a sanitised name nobody wrote or a panic in a deck.
#[derive(Clone, PartialEq, Debug)]
pub enum Destination {
    /// Out of the deck: a URL the operating system opens.
    Url(String),
    /// Within it: the first slide carrying an object tagged with this name.
    Name(String),
}

/// One piece of content.
///
/// Styling is carried on the item rather than applied to a string, because a
/// `set` rule changes defaults for everything that follows and the item is
/// where those defaults land.
///
/// # A recorded limitation: `Clone` and `Drop` recurse
///
/// Both are the derived ones, and both walk the nesting one stack frame per
/// level. Measured on a 2 MiB stack: building content is iterative and fine at
/// 5000 levels; dropping it survives 10 000 and overflows before 20 000;
/// **cloning it overflows at about 2000**. An overflow is an abort, not a
/// panic, so nothing can report it from inside.
///
/// The engine no longer clones a deck's content -- it lays each slide out from
/// a borrowed slice -- and layout stops descending at 256 levels with a
/// diagnostic, so a deck nested past that is already told. What remains is a
/// deck's *own* `.clone()` of a value nested past two thousand, which takes a
/// loop that wraps content two thousand times and then copies the result.
///
/// Left as it is, deliberately, in September 2026: a hand-written iterative
/// `Clone` over these variants would rot silently when one is added, where the
/// derived one is exhaustive by construction; and a depth check in the builders
/// would walk the tree on every `body()` call, which is quadratic. If it is ever
/// closed, the way is a nesting counter kept on `Content` by `body()` and a
/// refusal in the builder at the same 256 layout uses.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    /// Literal text with the style in force where it was written.
    Text {
        /// The characters.
        text: String,
        /// How to set them.
        style: TextStyle,
    },
    /// Collapsible whitespace.
    Space,
    /// Explicit space along one axis.
    ///
    /// The reference decks use this heavily — 104 occurrences between them —
    /// and use it *negatively* as often as not: `v(-1in)` overlaps two stacked
    /// figures, `h(-0.2em)` tightens a mathematical kern. So the amount is
    /// signed, and layout must not clamp it.
    Spacing {
        /// How far.
        amount: Relative,
        /// Along which axis.
        axis: Axis,
    },
    /// A forced line break.
    Linebreak,
    /// A paragraph break.
    Parbreak,
    /// Content positioned absolutely within its container.
    ///
    /// §4.2 makes this a primary feature rather than an escape hatch.
    Placed {
        /// Which corner or edge to align to.
        align: Align,
        /// Offset from that anchor.
        dx: Relative,
        /// Offset from that anchor.
        dy: Relative,
        /// What is placed.
        body: Content,
        /// Which line of the deck wrote this (§66).
        ///
        /// `None` for content the engine synthesised, and for content built by
        /// hand rather than through the builders.
        origin: Option<Origin>,
    },
    /// A rectangle, possibly with content inside it.
    Box {
        /// Explicit width, or `None` to fit the contents.
        width: Option<Relative>,
        /// Explicit height, or `None` to fit the contents.
        height: Option<Relative>,
        /// Background.
        fill: Option<Color>,
        /// Border colour and thickness.
        stroke: Option<(Color, Abs)>,
        /// Corner radius.
        radius: Abs,
        /// Padding inside the border.
        inset: Abs,
        /// Whether contents are confined to the box (§10).
        ///
        /// Off by default, because a box in the reference decks is a frame
        /// around something rather than a window onto it, and a clip that was
        /// always on would quietly cut a descender off a line of text that
        /// happened to sit on the edge.
        clip: bool,
        /// What is inside.
        body: Content,
    },
    /// A window onto its contents, with a view of its own (§19b).
    ///
    /// The difference from a clipped [`Item::Box`], and the only one that
    /// matters: a pane's contents are drawn through a **view** that the runtime
    /// owns and the presenter moves. Zooming inside a pane changes what that
    /// half of the screen shows and leaves the rest of the slide alone.
    ///
    /// A pane is deliberately not a second camera. It lowers to a clipped group
    /// with a transform under it, which is a shape the scene graph already has
    /// and every consumer already handles — so a pane exports to PDF, records,
    /// and hit-tests without any of them learning a new concept. See
    /// `docs/architecture/panes.md`.
    Pane {
        /// What it is called, so a step, a link and the presenter's pointer can
        /// all address the same window. Unvalidated here, like
        /// [`Item::Tagged`]'s.
        name: String,
        /// How wide the window is. Required: a window without a size is not a
        /// window, and there is nothing sensible to fit to.
        width: Relative,
        /// How tall the window is.
        height: Relative,
        /// What is inside, laid out in the pane's own coordinates.
        body: Content,
        /// Which line declared it (§66).
        origin: Option<Origin>,
    },
    /// Several co-registered layers in one rectangle, with a mix saying which
    /// is showing (§19c).
    ///
    /// Two pictures of the same ground — a digital elevation model and a
    /// gravity anomaly over it — where the question is not "what does each look
    /// like?" but "what is in the same place in both?". A dissolve answers that
    /// in a way two figures side by side cannot: the features do not move, so
    /// the eye compares them directly rather than shuttling between two
    /// pictures and holding one in memory.
    ///
    /// The layers are laid out at **one origin** and drawn bottom-first, so
    /// they register if — and only if — the deck gave them the same size. That
    /// is the author's business, exactly as a shared [`Plane`] is: nothing here
    /// resamples, reprojects or stretches anything, and two figures of
    /// different ground that happen to be the same size will dissolve into each
    /// other and be wrong.
    ///
    /// It lowers to a named group with one group per layer under it, which is a
    /// shape the scene graph already has — so a blend zooms, records, exports
    /// and inspects without any consumer below the runtime learning a new
    /// concept. See `docs/architecture/blend.md`.
    Blend {
        /// What it is called, so a step and the presenter's pointer address the
        /// same stack. Unvalidated here, like [`Item::Tagged`]'s.
        name: String,
        /// Where the mix starts, **as the deck said it**: a layer by name, or
        /// a position on the stack where 0 is the first layer, 1 the second,
        /// and a fraction between them is a dissolve.
        ///
        /// Not a number already worked out. A name can only be turned into one
        /// by somebody holding the layers, and the one place that both holds
        /// them all and can *say* a name matched none of them is layout
        /// ([`Mix::position`]). Resolved any earlier, a misspelt layer is a
        /// blend that opens on its first and a deck with nothing to go on.
        at: Mix,
        /// The layers, bottom first.
        layers: Vec<BlendLayer>,
        /// Which line declared it (§66).
        origin: Option<Origin>,
    },
    /// A shape drawn from straight and curved segments (§10).
    ///
    /// The general geometry primitive. `boxed` already covers rectangles,
    /// rounded rectangles, their borders and their fills, which is most of what
    /// a slide needs; this is the rest — a rule, a bracket, a connector, an
    /// arrow, a triangle, or the columns of a bar chart somebody writes for
    /// their own deck.
    ///
    /// Deliberately *not* tied to plotting. An earlier version reached this
    /// requirement through a `bars` field on a plot series, which was the same
    /// picture arrived at from the wrong direction: a rectangle on a slide is a
    /// drawing capability, and a plot is one thing that happens to want it.
    Path {
        /// Where the pen starts, in the shape's own coordinates.
        start: stage_core::Point,
        /// Where it goes from there.
        segments: Vec<Segment>,
        /// Whether the end joins the start.
        closed: bool,
        /// What the inside is painted, if anything.
        ///
        /// A path with a fill and no stroke is a solid shape; one with a stroke
        /// and no fill is a line. Both is a bordered shape, and neither draws
        /// nothing — which is a diagnostic rather than a silent absence.
        fill: Option<Color>,
        /// The line's colour and thickness.
        stroke: Option<(Color, Abs)>,
    },
    /// A raster or vector image.
    Image {
        /// Where it came from, as written.
        path: String,
        /// Requested width.
        width: Option<Relative>,
        /// Requested height.
        height: Option<Relative>,
        /// What region of what named plane this figure depicts, if the deck
        /// said (§19b).
        ///
        /// Optional, and overwhelmingly absent: a figure is a picture unless
        /// somebody has a reason to say otherwise. Declaring it is what puts
        /// this figure in correspondence with every other figure naming the
        /// same plane, and is the whole of what matched zoom needs.
        plane: Option<Plane>,
    },
    /// Mathematics.
    Math {
        /// The source between the dollars, for the maths engine to parse.
        source: String,
        /// Whether it is displayed on its own line.
        display: bool,
    },
    /// A clickable region.
    Link {
        /// Where it goes.
        to: Destination,
        /// What is clickable.
        body: Content,
    },
    /// Content rotated about its centre.
    Rotate {
        /// Degrees clockwise.
        degrees: f64,
        /// What is rotated.
        body: Content,
    },
    /// A bulleted or numbered list.
    ///
    /// Kept as a list rather than flattened into markers, indents and line
    /// breaks at evaluation. §63: preserve structure. A flattened list cannot
    /// be renumbered, cannot take a different marker, and cannot be asked how
    /// many items it has — and the marker is a layout decision anyway, since it
    /// depends on the text size in force where the list sits.
    List {
        /// Whether items are numbered rather than bulleted.
        numbered: bool,
        /// The items, in order.
        items: Vec<Content>,
    },
    /// A number layout knows and the document does not.
    ///
    /// A slide cannot say what number it is: the document is written before it
    /// is broken into slides, and a helper that prints the number is written
    /// before it is called. So the document leaves a placeholder and layout
    /// fills it in.
    ///
    /// §14 is explicit that `PageNumber` must be an author-level abstraction
    /// rather than something the engine knows about. It is:
    ///
    /// ```text
    /// #let PageNumber() = place(bottom+right, dx: -0.3in, dy: -0.3in)[
    ///   #text(fill: CGEM, size: 32pt)[#counter("page")]
    /// ]
    /// ```
    ///
    /// Named rather than a fixed set, so the same mechanism carries whatever
    /// else layout learns before the author does.
    Counter {
        /// Which counter.
        name: String,
    },
    /// Content carrying a style scope.
    ///
    /// A `text(...)` call stamps the style onto the text it contains, which is
    /// enough for text and nothing else. An equation carries no style of its
    /// own — its colour and size come from what is in force where it sits — so
    /// without a scope in the tree, `text(fill: red)[$alpha$]` set the equation
    /// in the default colour and said nothing.
    ///
    /// The scope is what layout threads down, so anything inside can consult
    /// it: mathematics today, and whatever else grows a style tomorrow.
    Styled {
        /// What this scope changes.
        style: TextStyle,
        /// What it applies to.
        body: Content,
    },
    /// Content drawn at reduced opacity.
    ///
    /// A subtree property, not a colour change: the whole group composites at
    /// this alpha, so a figure, a box and its label fade together and keep
    /// their relations to each other. Rewriting each fill instead — the other
    /// obvious way — makes overlapping shapes show through one another.
    Faded {
        /// How opaque, where 1 is unchanged.
        alpha: f64,
        /// What is faded.
        body: Content,
    },
    /// A named region, for §17's stable identity and §19's camera targeting.
    Tagged {
        /// The authored name.
        name: String,
        /// What it names.
        body: Content,
        /// Which line of the deck named it (§66).
        origin: Option<Origin>,
    },
    /// A region an external program can change while it is on screen
    /// (§23, §24).
    Live(Box<Live>),
    /// A video, playing in a rectangle like anything else (§26).
    ///
    /// Not a full-screen mode the runtime switches into: a video sits in the
    /// layout, under the camera, beside the rest of the slide, and is placed
    /// exactly as a figure is.
    Video {
        /// Where the frames are, as written.
        path: String,
        /// Requested width.
        width: Option<Relative>,
        /// Requested height.
        height: Option<Relative>,
        /// Frames a second.
        fps: f64,
        /// Whether it starts with the slide, and what it does at the end.
        playback: Playback,
    },
    /// A plot: axes, curves and what labels them (§25).
    ///
    /// Data rather than a picture, so it can be zoomed into, animated and fed
    /// new numbers while it is on screen — which is the whole of §25's point.
    Plot(Box<Plot>),
    /// A slide boundary.
    Pagebreak,
    /// A group with no styling of its own.
    Group(Content),
}

/// The page a document is set on.
///
/// §5.1 lists these; a deck is `16in x 9in` with no margin, white with black
/// text unless it says otherwise.
#[derive(Clone, PartialEq, Debug)]
pub struct Page {
    /// Logical width.
    pub width: Abs,
    /// Logical height.
    pub height: Abs,
    /// Background, or `None` to leave it transparent.
    pub fill: Option<Color>,
    /// Space kept clear at every edge.
    pub margin: Abs,
    /// Default text style, from `set text(...)` at the top of the document.
    pub text: TextStyle,
}

impl Default for Page {
    /// The decks' page: sixteen by nine inches, no margin, white, with black
    /// text. Paper's colours, which is what a room expects and what a handout
    /// prints well; a dark deck says so (`Deck::fill`, `Deck::text_fill`). It
    /// was black with white text until 2026-10, and every deck written before
    /// then states the two colours it relies on.
    fn default() -> Self {
        Self {
            width: Abs::inches(16.0),
            height: Abs::inches(9.0),
            fill: Some(Color::WHITE),
            margin: Abs::ZERO,
            text: TextStyle {
                size: Some(Abs::pt(60.0)),
                fill: Some(Color::BLACK),
                ..TextStyle::default()
            },
        }
    }
}

/// How text is set.
///
/// Every field is optional so a `set` rule can change one without restating the
/// rest; layout fills the gaps from the page defaults.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct TextStyle {
    /// Family name.
    pub font: Option<String>,
    /// Size.
    pub size: Option<Abs>,
    /// Colour.
    pub fill: Option<Color>,
    /// Whether bold.
    pub bold: bool,
    /// Whether italic.
    pub italic: bool,
    /// Whether slanted.
    ///
    /// Not the same as italic, which §5.3 lists separately and the reference
    /// bibliography uses. Italic is a *different face*, drawn by a designer,
    /// with different letterforms — a single-storey `a`, a looped `f`. Oblique
    /// is the upright face leaned over, and is what a reader gets when a family
    /// has no italic or when the author wants the emphasis without the change
    /// of voice.
    pub oblique: bool,
    /// Extra space between lines, over the size itself.
    ///
    /// `set par(leading: 2em)` is scoped exactly as a text setting is, so it
    /// travels in the same scopes rather than needing a second mechanism.
    ///
    /// Relative rather than absolute because that is how it is written: every
    /// occurrence in the reference decks is an em, and an em is the right unit
    /// for it — leading that did not follow the size would have to be restated
    /// at every size the deck uses.
    pub leading: Option<Relative>,
    /// Extra space between paragraphs, over a line.
    ///
    /// §5.3 lists this separately from leading, and the decks set them
    /// separately and to different values: `par(spacing: 0.5em, leading: 0.4em)`
    /// tightens the lines of a caption while keeping its two paragraphs apart.
    /// Leading is the gap *inside* a paragraph; this is the gap *between* two,
    /// and it is added to a full line advance rather than replacing it.
    pub spacing: Option<Relative>,
    /// What marks each item of a bulleted list.
    pub list_marker: Option<String>,
    /// How lines sit within their container.
    ///
    /// Carried with the text style because it is set the same way and scoped
    /// the same way — `set align(center)` inside a block applies to that block
    /// and stops at its end, exactly as `set text(size: ...)` does. Keeping it
    /// here means it travels in the same scopes and needs no second mechanism.
    pub align: Option<HAlign>,
    /// How things of different heights sit against each other on one line.
    ///
    /// A colour swatch beside a caption, a small figure beside a sentence: the
    /// question is what they line up *on*. Unset, everything hangs from the top
    /// of the line, which is what a panel or a picture in a paragraph wants.
    /// `Horizon` centres each of them on the line instead, which is what the
    /// reference deck's geologic legends ask for.
    ///
    /// A separate field from [`Self::align`] because the two axes are
    /// independent, exactly as they are for a placement: `align(Left + Horizon)`
    /// sets both, `align(Horizon)` sets one and leaves the other alone.
    pub valign: Option<VAlign>,
    /// Whether underlined.
    pub underline: bool,
}

impl TextStyle {
    /// Overlays `other`'s settings onto this one, with `other` winning.
    ///
    /// This is how a `set` rule and a local `text(...)` combine: the inner one
    /// wins, and anything it does not mention is inherited.
    pub fn merge(&self, other: &Self) -> Self {
        Self {
            font: other.font.clone().or_else(|| self.font.clone()),
            size: other.size.or(self.size),
            fill: other.fill.or(self.fill),
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            oblique: self.oblique || other.oblique,
            align: other.align.or(self.align),
            valign: other.valign.or(self.valign),
            leading: other.leading.or(self.leading),
            spacing: other.spacing.or(self.spacing),
            list_marker: other.list_marker.clone().or_else(|| self.list_marker.clone()),
            underline: self.underline || other.underline,
        }
    }
}

/// One step of a [`Item::Path`], after the start.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Segment {
    /// A straight line to a point.
    To(stage_core::Point),
    /// A cubic curve: two control points, then where it ends.
    ///
    /// Cubic rather than quadratic because that is what fonts, SVG and this
    /// project's own rasteriser already speak, so nothing has to convert.
    Curve(stage_core::Point, stage_core::Point, stage_core::Point),
    /// Lifts the pen and puts it down somewhere else, starting a new subpath.
    ///
    /// What lets one shape be a *figure* rather than a single stroke: the
    /// sixteen half-turns of a coil, the two strokes of a cross, the ticks
    /// along a bar. Without it every stroke was its own placed item, and since
    /// `place` positions a shape by its bounding box, every deck that drew a
    /// figure had to compute each stroke's own minimum corner and subtract it
    /// back out -- nine lines of arithmetic that said nothing about coils.
    Move(stage_core::Point),
    /// Joins the current subpath's end back to its start.
    ///
    /// Only ever between subpaths: a close at the very end of a shape is
    /// [`Item::Path::closed`], which came first and is how a single-stroke
    /// shape says it.
    Close,
}

impl Segment {
    /// Where this segment leaves the pen, or `None` for a close, which does
    /// not move it.
    pub fn end(&self) -> Option<stage_core::Point> {
        match self {
            Self::To(at) | Self::Curve(_, _, at) | Self::Move(at) => Some(*at),
            Self::Close => None,
        }
    }

    /// Every point it mentions, control points included.
    ///
    /// Used for bounds. A curve stays inside the hull of its control points, so
    /// a box around all of them contains the ink — larger than the true bounds
    /// and never smaller, which is the safe direction for a frame.
    pub fn points(&self) -> Vec<stage_core::Point> {
        match self {
            Self::To(at) | Self::Move(at) => vec![*at],
            Self::Curve(a, b, at) => vec![*a, *b, *at],
            Self::Close => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_length_resolves_against_its_container() {
        let half = Relative { abs: Abs::pt(10.0), ratio: 0.5, em: 0.0 };
        assert_eq!(half.resolve(Abs::pt(100.0)), Abs::pt(60.0));
    }

    #[test]
    fn an_em_is_a_font_size_not_a_fraction_of_the_container() {
        // An earlier version mapped `em` onto `ratio`, which turned the decks'
        // `h(-0.2em)` -- a fifth of a 44pt kern -- into a fifth of the
        // container width. Two orders of magnitude, silently.
        let kern = Relative::em(-0.2);
        assert_eq!(kern.resolve_with(Abs::inches(10.0), Abs::pt(44.0)), Abs::pt(-8.8));
        // With no text in scope an `em` resolves to nothing rather than to
        // some fraction of a width it was never measuring.
        assert_eq!(kern.resolve(Abs::inches(10.0)), Abs::ZERO);
    }

    #[test]
    fn the_three_components_are_independent() {
        let mixed = Relative { abs: Abs::pt(10.0), ratio: 0.5, em: 2.0 };
        // 10pt + half of 100pt + two 12pt ems.
        assert_eq!(mixed.resolve_with(Abs::pt(100.0), Abs::pt(12.0)), Abs::pt(84.0));
        assert!(!mixed.is_absolute());
        assert!(Relative::absolute(Abs::pt(3.0)).is_absolute());
        assert!(!Relative::em(1.0).is_absolute(), "an em needs a font size to resolve");
    }

    #[test]
    fn alignments_combine_on_independent_axes() {
        let top = Align { x: None, y: Some(VAlign::Top) };
        let center = Align { x: Some(HAlign::Center), y: None };
        let both = top.combine(center).expect("different axes");
        assert_eq!(both.y, Some(VAlign::Top));
        assert_eq!(both.x, Some(HAlign::Center));
        assert_eq!(both.describe(), "top+center");
    }

    #[test]
    fn combining_two_alignments_on_one_axis_is_refused() {
        // `left + right` is a mistake worth reporting, not one to resolve by
        // silently taking whichever came first.
        let left = Align { x: Some(HAlign::Left), y: None };
        let right = Align { x: Some(HAlign::Right), y: None };
        assert!(left.combine(right).is_none());
    }

    #[test]
    fn text_styles_merge_with_the_inner_one_winning() {
        // How a `set` rule and a local `text(...)` combine.
        let outer = TextStyle {
            font: Some("Arial".into()),
            size: Some(Abs::pt(60.0)),
            bold: false,
            ..TextStyle::default()
        };
        let inner = TextStyle { size: Some(Abs::pt(32.0)), bold: true, ..TextStyle::default() };
        let merged = outer.merge(&inner);
        assert_eq!(merged.size, Some(Abs::pt(32.0)), "the inner size wins");
        assert_eq!(merged.font.as_deref(), Some("Arial"), "and the outer font is inherited");
        assert!(merged.bold, "emphasis accumulates rather than replacing");
    }

    #[test]
    fn content_concatenates_in_source_order() {
        // §12: draw order follows the source unless something says otherwise.
        let a = Content::single(Item::Text { text: "a".into(), style: TextStyle::default() });
        let b = Content::single(Item::Space);
        let joined = a.concat(b);
        assert_eq!(joined.len(), 2);
        assert!(matches!(joined.items[0], Item::Text { .. }));
        assert!(matches!(joined.items[1], Item::Space));
    }
    #[test]
    fn the_two_halves_of_an_alignment_combine_in_either_order() {
        assert_eq!(
            VAlign::Top + HAlign::Left,
            Align { x: Some(HAlign::Left), y: Some(VAlign::Top) }
        );
        assert_eq!(HAlign::Left + VAlign::Top, VAlign::Top + HAlign::Left);
        // `Left + Right` does not typecheck, which is the point: the two axes
        // are separate types precisely so that it cannot be written.
    }

    #[test]
    fn one_axis_alone_leaves_the_other_unconstrained() {
        assert_eq!(Align::from(HAlign::Center), Align { x: Some(HAlign::Center), y: None });
        assert_eq!(Align::from(VAlign::Horizon), Align { x: None, y: Some(VAlign::Horizon) });
    }

    #[test]
    fn an_absolute_length_is_a_relative_one_that_does_not_vary() {
        let r = Relative::from(Abs::inches(6.5));
        assert_eq!(r.abs, Abs::inches(6.5));
        assert_eq!(r.ratio, 0.0);
        assert_eq!(r.em, 0.0);
    }
}
