//! The builders a deck is written with.
//!
//! Every one produces [`Content`], which is a value: it can be held in a
//! variable, returned from a function, collected from an iterator. That is what
//! makes an author's own abstractions free, and §14 requires it — the engine
//! must not know the names `SlideTitle` or `PageNumber`, because they are
//! functions in the deck.
//!
//! # Why builders
//!
//! Rust has no named arguments. `boxed().width(w).inset(i).fill(c)` is how to
//! get them: it reads at the call site, the options can be given in any order,
//! and adding one later does not break a single existing caller. The
//! alternative — a positional constructor with eight parameters, or a struct
//! literal with `..Default::default()` on every use — is worse at both.
//!
//! Each builder implements `Into<Content>`, so it can be used wherever content
//! is expected without a trailing `.build()` that adds nothing.

use stage_core::{Abs, Color, Extent, Point};
use stage_doc::{
    Align, Axis, BlendLayer, Content, Destination, Format, Item, Live, Mix, Plane, Playback,
    Relative, Segment, TextStyle,
};

/// Everything that can be turned into content.
///
/// A re-export of the standard conversion rather than a trait of this crate's
/// own. `Into<Content>` is implemented for content itself, for every builder
/// here, for `&str` and `String`, and for `Vec` of any of them — so a helper
/// written as `fn slide(body: impl IntoContent)` accepts whatever the caller
/// finds natural.
///
/// It was a bespoke trait once. Making it the standard one meant `+` could
/// join a run to a builder without an impl for every pair, because
/// [`Content`]'s `Add` is generic over `Into<Content>`.
pub trait IntoContent: Into<Content> {
    /// Converts into content. `into()` does the same thing.
    fn into_content(self) -> Content {
        self.into()
    }
}

impl<T: Into<Content>> IntoContent for T {}

/// Gives a builder `From<Builder> for Content`, `From<Builder> for Slide`, and
/// the `+` that joins it to anything else. Written once because the
/// alternative is three identical impls per builder.
macro_rules! composes {
    ($($builder:ty),* $(,)?) => {$(
        impl From<$builder> for Content {
            fn from(builder: $builder) -> Self {
                builder.build()
            }
        }

        impl<T: Into<Content>> core::ops::Add<T> for $builder {
            type Output = Content;

            fn add(self, other: T) -> Content {
                Content::from(self) + other
            }
        }

        /// A slide with one state, so `Deck::slide` takes a builder directly.
        impl From<$builder> for stage_doc::Slide {
            fn from(builder: $builder) -> Self {
                Self::new(Content::from(builder))
            }
        }
    )*};
}

composes!(Text, Styled, Placed, Boxed, Figure, ShapeBuilder, BlendBuilder);

/// Joins content in order.
///
/// A slide is a sequence, and `vec!`-shaped syntax is what a Rust programmer
/// expects for one. Deliberately a small macro over a sequence rather than a
/// procedural macro with a grammar of its own: a `deck! { ... }` that reinvents
/// markup inside Rust would give back every problem that choosing Rust avoids
/// — a second syntax, worse errors, opaque expansion — while looking clever.
#[macro_export]
macro_rules! content {
    () => { $crate::Content::new() };
    ($($item:expr),+ $(,)?) => {{
        let mut out = $crate::Content::new();
        $( out.items.extend($crate::Content::from($item).items); )+
        out
    }};
}

/// A list of slides, converting each one.
///
/// The companion to [`content!`], and it exists for the same reason: a deck
/// that builds a section as a function returns `Vec<Slide>`, and every element
/// of a hand-written `vec![]` then needs `.into()` — because `slide(..)` and a
/// bare `content![..]` and a `Step`-carrying builder are three different types
/// that all become a slide.
///
/// Thirty-five of those conversions were in the two reference decks, carrying
/// no meaning whatever. `slides![a, b, c]` is `vec![a.into(), b.into(),
/// c.into()]`, which is all any of them ever said.
#[macro_export]
macro_rules! slides {
    () => { ::std::vec::Vec::<$crate::Slide>::new() };
    ($($slide:expr),+ $(,)?) => {
        ::std::vec![$($crate::Slide::from($slide)),+]
    };
}

// --- text --------------------------------------------------------------------

/// A run of text.
///
/// With no options it inherits everything: the page's font, size and colour,
/// and whatever scope encloses it.
///
/// # Line breaks and tabs in the string
///
/// **A newline is a line break**, the same one [`linebreak`] writes, so a
/// paragraph may be one string:
///
/// ```
/// # use stage_deck::prelude::*;
/// text("Gravity and magnetics,\nover the same ground");
/// // And a string that simply continues on the next line of the source is the
/// // same two lines: the indentation is the code's, and is not set.
/// text(
///     "Gravity and magnetics,
///      over the same ground",
/// );
/// ```
///
/// A newline at the very end adds nothing, so a value a program wrote with a
/// trailing one does not grow an empty line. **A tab is a space.** Both used
/// to be swallowed -- whitespace no font draws, advancing by nothing and exempt
/// from the missing-character report -- which set the last word of one line
/// hard against the first of the next and said nothing. A string that should
/// stay on one line of the *slide* and wrap where it will uses Rust's own `\`
/// at the end of the source line, which holds no newline at all.
pub fn text(body: impl Into<String>) -> Text {
    Text { body: body.into(), style: TextStyle::default() }
}

/// A run of text and how it is set.
#[derive(Clone, Debug)]
pub struct Text {
    body: String,
    style: TextStyle,
}

impl Text {
    /// Sets the typeface by family name.
    #[must_use]
    pub fn font(mut self, family: impl Into<String>) -> Self {
        self.style.font = Some(family.into());
        self
    }

    /// Sets the size.
    ///
    /// Absolute, and typed so: a text size has nothing to be a percentage of,
    /// and an em would be a percentage of itself.
    ///
    /// A size of nothing or less, or a NaN, is taken here and **diagnosed by
    /// layout**, which sets the run at a point instead. Not refused here,
    /// because a builder has nowhere to put a diagnostic and §34 rules out the
    /// alternatives: a panic loses the talk, and taking the number silently
    /// loses the slide — a zero size collapses the line box, a negative one
    /// mirrors every glyph about its own origin, and a NaN spreads into every
    /// coordinate downstream, where a shape with a NaN corner is simply not
    /// rasterized.
    #[must_use]
    pub fn size(mut self, size: Abs) -> Self {
        self.style.size = Some(size);
        self
    }

    /// Sets the colour.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.style.fill = Some(colour);
        self
    }

    /// Sets it bold.
    #[must_use]
    pub fn bold(mut self) -> Self {
        self.style.bold = true;
        self
    }

    /// Sets it italic.
    #[must_use]
    pub fn italic(mut self) -> Self {
        self.style.italic = true;
        self
    }

    /// Slants it.
    ///
    /// Not italic: this leans the upright face over rather than reaching for a
    /// different one. What a family with no italic gives you, and what the
    /// reference bibliography asks for by name.
    #[must_use]
    pub fn oblique(mut self) -> Self {
        self.style.oblique = true;
        self
    }

    /// Underlines it.
    #[must_use]
    pub fn underline(mut self) -> Self {
        self.style.underline = true;
        self
    }
}

impl Text {
    /// The content this describes.
    fn build(self) -> Content {
        // The run carries its own style and is wrapped in a scope, so that
        // anything inside it that has no style of its own — an equation, most
        // notably — inherits the same settings.
        let item = Item::Text { text: self.body, style: self.style.clone() };
        Content::single(Item::Styled { style: self.style, body: Content::single(item) })
    }
}

/// Applies a style to whatever it contains, including things that carry no
/// style of their own.
///
/// `styled().fill(RED).body(math("alpha"))` colours the equation;
/// `text("...").fill(RED)` colours a run.
pub fn styled() -> Styled {
    Styled { style: TextStyle::default(), body: Content::new() }
}

/// A style scope.
#[derive(Clone, Debug)]
pub struct Styled {
    style: TextStyle,
    body: Content,
}

impl Styled {
    /// Sets the typeface.
    #[must_use]
    pub fn font(mut self, family: impl Into<String>) -> Self {
        self.style.font = Some(family.into());
        self
    }

    /// Sets the size.
    #[must_use]
    pub fn size(mut self, size: Abs) -> Self {
        self.style.size = Some(size);
        self
    }

    /// Sets the colour.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.style.fill = Some(colour);
        self
    }

    /// Sets it bold.
    #[must_use]
    pub fn bold(mut self) -> Self {
        self.style.bold = true;
        self
    }

    /// Sets it italic.
    #[must_use]
    pub fn italic(mut self) -> Self {
        self.style.italic = true;
        self
    }

    /// Slants it. See [`Text::oblique`].
    #[must_use]
    pub fn oblique(mut self) -> Self {
        self.style.oblique = true;
        self
    }

    /// Underlines it.
    ///
    /// The eleventh setting, and it was missing: a run could be underlined and
    /// a block could not, for no reason other than nobody having asked. Found
    /// by writing [`Styling`], which offers the same settings on both sides and
    /// so had to say what "the same" was.
    #[must_use]
    pub fn underline(mut self) -> Self {
        self.style.underline = true;
        self
    }

    /// Aligns what is inside it.
    ///
    /// Two independent axes, as for a placement. `align(Center)` centres the
    /// lines; `align(Horizon)` centres the things *on* a line against each
    /// other, so a colour swatch sits level with the words beside it;
    /// `align(Left + Horizon)` says both.
    #[must_use]
    pub fn align(mut self, align: impl Into<Align>) -> Self {
        let align = align.into();
        if let Some(x) = align.x {
            self.style.align = Some(x);
        }
        if let Some(y) = align.y {
            self.style.valign = Some(y);
        }
        self
    }

    /// Sets the space between lines, over the size itself.
    ///
    /// Usually an em, which is what the reference decks write: `leading(em(0.4))`
    /// is four tenths of the size in force wherever the text ends up, so it
    /// follows the text rather than having to be restated at every size.
    #[must_use]
    pub fn leading(mut self, leading: impl Into<Relative>) -> Self {
        self.style.leading = Some(leading.into());
        self
    }

    /// Sets the space between paragraphs, over a line.
    ///
    /// Not the same as [`Self::leading`], which is the gap between the lines
    /// *within* a paragraph. A block can want tight lines and loose paragraphs,
    /// and the decks routinely ask for exactly that.
    #[must_use]
    pub fn spacing(mut self, spacing: impl Into<Relative>) -> Self {
        self.style.spacing = Some(spacing.into());
        self
    }

    /// Sets what marks each item of a bulleted list inside it.
    #[must_use]
    pub fn list_marker(mut self, marker: impl Into<String>) -> Self {
        self.style.list_marker = Some(marker.into());
        self
    }

    /// What the style applies to.
    #[must_use]
    pub fn body(mut self, body: impl IntoContent) -> Content {
        self.body = body.into_content();
        self.into()
    }
}

impl Styled {
    /// The content this describes.
    fn build(self) -> Content {
        Content::single(Item::Styled { style: self.style, body: self.body })
    }
}

// --- styling what is already built -------------------------------------------

/// Sets a style on content that has already been built.
///
/// [`styled`] states a style *before* its body, which costs a wrapper and a
/// second `body(..)` around whatever is being styled:
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Bottom + Right)
///     .body(styled().size(pt(28.0)).body(counter("page") + text(" / ") + counter("total")));
/// ```
///
/// The same thing, said afterwards:
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Bottom + Right)
///     .body(counter("page") + text(" / ") + counter("total"))
///     .size(pt(28.0));
/// ```
///
/// Both build the same document, and the second is what an author reaches for
/// when the style is an afterthought about a block that already reads well —
/// which is most of the time. `styled()` remains the way to say it first, and
/// the way to name a style and reuse it.
///
/// # The rule
///
/// **These set the style of the text inside.** They are the same eleven
/// settings [`Styled`] carries, and they mean the same thing there. A box's own
/// fill, a figure's width and a shape's stroke are properties of *that* object
/// and are set on its builder, before its body:
///
/// ```
/// # use stage_deck::prelude::*;
/// boxed().fill(Color::BLACK).body(text("warning").fill(Color::WHITE));  // black box, white words
/// boxed().body("warning").fill(Color::WHITE);                           // white words, no box
/// ```
///
/// That second line is the one thing here worth knowing before writing it:
/// `body(..)` finishes the box, so what follows is about the text.
///
/// # Repeating a setting
///
/// Later wins, as everywhere else in the API. The calls collapse into one
/// scope rather than nesting one inside another, so
/// `x.size(pt(20.0)).size(pt(30.0))` is 30pt and not a 20pt scope containing a
/// 30pt one.
///
/// # What a style said afterwards will not reach
///
/// **A run's own style.** `text(..).fill(RED)` states the colour on the run,
/// and a `fill` said around that block does not replace it — it becomes a scope
/// the run sits inside, and the run still wins:
///
/// ```
/// # use stage_deck::prelude::*;
/// const RED: Color = rgb(255, 0, 0);
/// fn caption(words: &str) -> Content {
///     text(words).size(pt(20.0)).fill(RED).into_content()
/// }
/// // Still red. The size the caption did not state is what `fill` cannot
/// // reach: only what the helper actually said about its own run is kept.
/// let c = content![caption("a")].fill(Color::WHITE);
/// ```
///
/// That rule is what makes a helper a helper. It used to hold only when the
/// content had more than one item in it: a single `caption("a")` is one style
/// scope, and a `fill` after it wrote straight into that scope and erased the
/// helper's colour, while `content![caption("a"), caption("b")]` kept both. The
/// same call meaning two different things depending on how many captions were
/// beside it is not a rule anybody can hold in their head.
///
/// The cost of fixing it is small and worth stating: two *block* settings
/// chained onto a bare run — `text("x").leading(em(0.5)).align(Left)` — now nest
/// rather than collapsing, so a setting repeated in that one shape is won by
/// the earlier call rather than the later one. Everything else, including every
/// container, still collapses.
pub trait Styling: Sized {
    /// Applies a change to the style scope around this content.
    ///
    /// The primitive the rest are written in terms of. A deck rarely calls it,
    /// but it is what makes a style a deck holds in a variable applicable —
    /// see [`Styling::with_style`].
    #[must_use]
    fn restyle(self, change: impl FnOnce(&mut TextStyle)) -> Content;

    /// Overlays a whole style, for a deck that keeps its own.
    ///
    /// Every setting the style states wins; everything it leaves unset is
    /// inherited as before. The companion to a deck's own `text_style`, one
    /// layer down, and the way to write `caption()` once and use it everywhere.
    #[must_use]
    fn with_style(self, style: TextStyle) -> Content {
        self.restyle(|scope| *scope = scope.merge(&style))
    }

    /// Sets the typeface.
    #[must_use]
    fn font(self, family: impl Into<String>) -> Content {
        self.restyle(|scope| scope.font = Some(family.into()))
    }

    /// Sets the size.
    #[must_use]
    fn size(self, size: Abs) -> Content {
        self.restyle(|scope| scope.size = Some(size))
    }

    /// Sets the colour of the text.
    #[must_use]
    fn fill(self, colour: Color) -> Content {
        self.restyle(|scope| scope.fill = Some(colour))
    }

    /// Sets it bold.
    #[must_use]
    fn bold(self) -> Content {
        self.restyle(|scope| scope.bold = true)
    }

    /// Sets it italic.
    #[must_use]
    fn italic(self) -> Content {
        self.restyle(|scope| scope.italic = true)
    }

    /// Slants it. See [`Text::oblique`].
    #[must_use]
    fn oblique(self) -> Content {
        self.restyle(|scope| scope.oblique = true)
    }

    /// Underlines it.
    #[must_use]
    fn underline(self) -> Content {
        self.restyle(|scope| scope.underline = true)
    }

    /// Aligns what is inside it. See [`Styled::align`].
    #[must_use]
    fn align(self, align: impl Into<Align>) -> Content {
        let align = align.into();
        self.restyle(|scope| {
            if let Some(x) = align.x {
                scope.align = Some(x);
            }
            if let Some(y) = align.y {
                scope.valign = Some(y);
            }
        })
    }

    /// Sets the space between lines. See [`Styled::leading`].
    #[must_use]
    fn leading(self, leading: impl Into<Relative>) -> Content {
        self.restyle(|scope| scope.leading = Some(leading.into()))
    }

    /// Sets the space between paragraphs. See [`Styled::spacing`].
    #[must_use]
    fn spacing(self, spacing: impl Into<Relative>) -> Content {
        self.restyle(|scope| scope.spacing = Some(spacing.into()))
    }

    /// Sets what marks each item of a bulleted list inside it.
    #[must_use]
    fn list_marker(self, marker: impl Into<String>) -> Content {
        self.restyle(|scope| scope.list_marker = Some(marker.into()))
    }
}

/// A run can be styled with the settings a run does not carry itself.
///
/// [`Text`]'s own `size`, `fill`, `bold` and the rest win, being inherent, so
/// nothing about `text(..).size(..)` changes. What this adds is the four
/// settings that belong to a *block* rather than to a run — `align`, `leading`,
/// `spacing`, `list_marker` — for the common case where the block is one run:
/// `text("a long paragraph").leading(em(0.5))` rather than a scope around it.
///
/// The container builders are deliberately left out. `boxed()`, `place(..)`,
/// `image(..)` and `pane(..)` all have a body still to come, and a style
/// applied to one before its body would have nothing to reach; leaving them
/// out makes that a compile error naming the method rather than a slide that
/// silently ignored it:
///
/// ```compile_fail
/// # use stage_deck::prelude::*;
/// // `align` is a `Styling` method, and `Boxed` does not implement `Styling`.
/// boxed().align(Left).body("x");
/// ```
///
/// Said after the body, where there is something for it to reach, it compiles
/// and means the text inside:
///
/// ```
/// # use stage_deck::prelude::*;
/// boxed().body("x").align(Left);
/// ```
///
/// §35 asks for a compile-fail test wherever the compile error *is* the
/// diagnostic, so that a later `impl Styling for Boxed` cannot be added without
/// somebody deciding what it would mean.
impl Styling for Text {
    /// Applied to the run's own style, because the run is still in hand.
    ///
    /// It used to build the content first and restyle *that*, which reached the
    /// same document by a longer road — and stopped doing so once a built run's
    /// scope became something a style said afterwards no longer writes into.
    /// A run this chain is still holding is not somebody else's helper's
    /// result; it is the thing being written.
    fn restyle(mut self, change: impl FnOnce(&mut TextStyle)) -> Content {
        change(&mut self.style);
        self.into_content()
    }
}

impl Styling for Content {
    fn restyle(mut self, change: impl FnOnce(&mut TextStyle)) -> Content {
        // Merge into the scope that is already there rather than wrapping a
        // second one around it, so that `x.size(a).size(b)` means `b`. A nested
        // scope would mean `a`: the inner one wins, so the *earlier* call would
        // have.
        //
        // With one exception, and it is the whole of the rule this trait
        // promises. A scope whose body is one run whose own style *is* the
        // scope's is the shape `Text::build` makes and nothing else does — it
        // is a run's own style, stated by whoever wrote the run. Writing into
        // it means `content![caption("a")].fill(WHITE)` erasing the red that
        // `caption` chose, while `content![caption("a"), caption("b")]
        // .fill(WHITE)` — two items, so no single scope to write into — keeps
        // it. One helper and it loses its colour; two and it does not.
        //
        // So that shape is wrapped instead, and the run keeps what it said.
        // This used to be the *opposite* rule: the pair was singled out in
        // order to write the scope's new style into the run as well, on the
        // grounds that layout merges a run's own copy last. It does, which is
        // exactly why nothing outside may write there.
        if let [Item::Styled { style, body }] = self.items.as_mut_slice()
            && !matches!(
                body.items.as_slice(),
                [Item::Text { style: run, .. }] if run == style
            )
        {
            change(style);
            return self;
        }
        let mut style = TextStyle::default();
        change(&mut style);
        Content::single(Item::Styled { style, body: self })
    }
}

// --- placement ---------------------------------------------------------------

/// Positions content absolutely within its container.
///
/// §4.2 makes this a primary feature rather than an escape hatch, and it is how
/// most of a scientific slide is built.
///
/// `#[track_caller]` so that the placement remembers which line of the deck
/// wrote it (§15b, §66). A deck is a Rust program, so there is nothing to parse
/// and no span to record; the caller's location is the only source location
/// there is, and it is what turns "this figure is in the wrong place" into a
/// line number rather than a search.
#[track_caller]
pub fn place(align: impl Into<Align>) -> Placed {
    Placed {
        align: align.into(),
        dx: Relative::default(),
        dy: Relative::default(),
        body: Content::new(),
        origin: Some(stage_core::Origin::caller()),
    }
}

/// An absolute placement.
#[derive(Clone, Debug)]
pub struct Placed {
    align: Align,
    dx: Relative,
    dy: Relative,
    body: Content,
    origin: Option<stage_core::Origin>,
}

impl Placed {
    /// Offsets from the anchor, horizontally and vertically.
    #[must_use]
    pub fn at(mut self, dx: impl Into<Relative>, dy: impl Into<Relative>) -> Self {
        self.dx = dx.into();
        self.dy = dy.into();
        self
    }

    /// Offsets horizontally only.
    #[must_use]
    pub fn dx(mut self, dx: impl Into<Relative>) -> Self {
        self.dx = dx.into();
        self
    }

    /// Offsets vertically only.
    #[must_use]
    pub fn dy(mut self, dy: impl Into<Relative>) -> Self {
        self.dy = dy.into();
        self
    }

    /// What is placed.
    #[must_use]
    pub fn body(mut self, body: impl IntoContent) -> Content {
        self.body = body.into_content();
        self.into()
    }
}

impl Placed {
    /// The content this describes.
    fn build(self) -> Content {
        Content::single(Item::Placed {
            align: self.align,
            dx: self.dx,
            dy: self.dy,
            body: self.body,
            origin: self.origin,
        })
    }
}

// --- boxes -------------------------------------------------------------------

/// A rectangle, with or without content inside it.
///
/// Named `boxed` because `box` is a reserved word — one of the few places where
/// Rust's vocabulary shows through into the API.
pub fn boxed() -> Boxed {
    Boxed {
        width: None,
        height: None,
        fill: None,
        stroke: None,
        radius: Abs::ZERO,
        inset: Abs::ZERO,
        clip: false,
        body: Content::new(),
    }
}

/// A rectangle and its contents.
#[derive(Clone, Debug)]
pub struct Boxed {
    width: Option<Relative>,
    height: Option<Relative>,
    fill: Option<Color>,
    stroke: Option<(Color, Abs)>,
    radius: Abs,
    inset: Abs,
    clip: bool,
    body: Content,
}

impl Boxed {
    /// Sets an explicit width, which *constrains* the contents rather than
    /// merely painting a rectangle behind them.
    #[must_use]
    pub fn width(mut self, width: impl Into<Relative>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// Sets an explicit height.
    #[must_use]
    pub fn height(mut self, height: impl Into<Relative>) -> Self {
        self.height = Some(height.into());
        self
    }

    /// Fills the rectangle.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.fill = Some(colour);
        self
    }

    /// Outlines the rectangle.
    #[must_use]
    pub fn stroke(mut self, colour: Color, thickness: Abs) -> Self {
        self.stroke = Some((colour, thickness));
        self
    }

    /// Rounds the corners.
    #[must_use]
    pub fn radius(mut self, radius: Abs) -> Self {
        self.radius = radius;
        self
    }

    /// Pads inside the border.
    #[must_use]
    pub fn inset(mut self, inset: Abs) -> Self {
        self.inset = inset;
        self
    }

    /// Confines the contents to the box (§10).
    ///
    /// The box's own shape, rounded corners included — so a figure in a rounded
    /// box comes out rounded rather than cut to a rectangle. The border is not
    /// clipped by it: a stroke straddles the edge, and half of it would go.
    ///
    /// Off unless asked for. A box in the reference decks is a frame around
    /// something rather than a window onto it, and clipping by default would
    /// quietly cut the descender off a line that sat on the edge.
    #[must_use]
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// What is inside.
    #[must_use]
    pub fn body(mut self, body: impl IntoContent) -> Content {
        self.body = body.into_content();
        self.into()
    }
}

impl Boxed {
    /// The content this describes.
    fn build(self) -> Content {
        Content::single(Item::Box {
            width: self.width,
            height: self.height,
            fill: self.fill,
            stroke: self.stroke,
            radius: self.radius,
            inset: self.inset,
            clip: self.clip,
            body: self.body,
        })
    }
}

// --- shapes ------------------------------------------------------------------

/// A shape drawn from straight and curved segments (§10).
///
/// Called `shape` and not `path`, which is what it builds: `path` is a built-in
/// attribute in Rust, and a glob-imported function of that name loses to it —
/// `path(..)` in a deck fails with "expected function, found built-in
/// attribute". Found by writing a deck with it rather than by compiling the
/// crate, where the name resolves locally and the collision never appears.
///
/// The general geometry primitive, and the companion to [`boxed`]: a box
/// already covers rectangles, rounded rectangles, their borders and their
/// fills, which is most of what a slide needs. This is the rest — a rule under
/// a heading, a bracket, a connector between two figures, an arrow, a triangle,
/// or the columns of a bar chart written for one particular deck.
///
/// Coordinates are the shape's own, and the argument is where the pen starts:
///
/// ```
/// # use stage_deck::prelude::*;
/// // A downward rule, two inches long.
/// shape(inches(0.0), inches(0.0))
///     .to(inches(0.0), inches(2.0))
///     .stroke(Color::WHITE, pt(2.0));
///
/// // A filled triangle.
/// shape(inches(0.0), inches(1.0))
///     .to(inches(1.0), inches(1.0))
///     .to(inches(0.5), inches(0.0))
///     .close()
///     .fill(Color::WHITE);
///
/// // A cross: two strokes in one shape, placed as one thing.
/// shape(inches(0.0), inches(0.0))
///     .to(inches(1.0), inches(1.0))
///     .move_to(inches(1.0), inches(0.0))
///     .to(inches(0.0), inches(1.0))
///     .stroke(Color::WHITE, pt(2.0));
/// ```
///
/// The shape's frame is the box its own coordinates describe, so `place` puts
/// that box somewhere the way it does any other content. Negative coordinates
/// are fine: the frame starts at the smallest of them rather than at zero, and
/// nothing is quietly moved.
///
/// A figure made of several strokes is **one** shape with the pen lifted
/// between them (`move_to`), not several placed shapes: since each shape is
/// placed by its own box, separately placed strokes would all land at the same
/// corner and lose their relationship to each other.
pub fn shape(x: Abs, y: Abs) -> ShapeBuilder {
    ShapeBuilder {
        start: Point::new(x, y),
        segments: Vec::new(),
        closed: false,
        fill: None,
        stroke: None,
    }
}

/// A shape under construction.
#[derive(Clone, Debug)]
pub struct ShapeBuilder {
    start: Point,
    segments: Vec<Segment>,
    closed: bool,
    fill: Option<Color>,
    stroke: Option<(Color, Abs)>,
}

impl ShapeBuilder {
    /// A straight line to a point.
    #[must_use]
    pub fn to(mut self, x: Abs, y: Abs) -> Self {
        self.settle_close();
        self.segments.push(Segment::To(Point::new(x, y)));
        self
    }

    /// A cubic curve: two control points, then where it ends.
    #[must_use]
    pub fn curve(mut self, c1: (Abs, Abs), c2: (Abs, Abs), to: (Abs, Abs)) -> Self {
        self.settle_close();
        self.segments.push(Segment::Curve(
            Point::new(c1.0, c1.1),
            Point::new(c2.0, c2.1),
            Point::new(to.0, to.1),
        ));
        self
    }

    /// Lifts the pen and puts it down somewhere else.
    ///
    /// What follows is a new stroke in the same shape, so a figure of many
    /// strokes -- a coil, a cross, a row of ticks -- is one placed item whose
    /// strokes keep their positions relative to each other. A `close()` said
    /// before this closes the stroke being left, not the whole shape.
    #[must_use]
    pub fn move_to(mut self, x: Abs, y: Abs) -> Self {
        self.settle_close();
        self.segments.push(Segment::Move(Point::new(x, y)));
        self
    }

    /// Joins the end back to the start.
    ///
    /// Needed for a stroked shape to have a corner there rather than two loose
    /// ends. A fill closes itself either way, but says so explicitly here.
    ///
    /// Closes the stroke the pen is on: at the end of the shape, the whole of
    /// it; before a `move_to`, the stroke being left.
    #[must_use]
    pub fn close(mut self) -> Self {
        self.closed = true;
        self
    }

    /// Turns a `close()` said before more drawing into a close of the stroke it
    /// was said on, so that `closed` only ever means the last one.
    fn settle_close(&mut self) {
        if self.closed {
            self.segments.push(Segment::Close);
            self.closed = false;
        }
    }

    /// Paints the inside.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.fill = Some(colour);
        self
    }

    /// Draws the line itself.
    #[must_use]
    pub fn stroke(mut self, colour: Color, width: Abs) -> Self {
        self.stroke = Some((colour, width));
        self
    }

    /// The content this describes.
    fn build(self) -> Content {
        Content::from(vec![Item::Path {
            start: self.start,
            segments: self.segments,
            closed: self.closed,
            fill: self.fill,
            stroke: self.stroke,
        }])
    }
}

// --- figures -----------------------------------------------------------------

/// A figure: a raster image or a vector one, decided by reading the file.
pub fn image(path: impl Into<String>) -> Figure {
    Figure { path: path.into(), width: None, height: None, plane: None }
}

/// A placed figure.
#[derive(Clone, Debug)]
pub struct Figure {
    path: String,
    width: Option<Relative>,
    height: Option<Relative>,
    plane: Option<Plane>,
}

impl Figure {
    /// Sets the width. Giving one dimension preserves the aspect ratio.
    #[must_use]
    pub fn width(mut self, width: impl Into<Relative>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// Sets the height.
    #[must_use]
    pub fn height(mut self, height: impl Into<Relative>) -> Self {
        self.height = Some(height.into());
        self
    }

    /// Declares what region of what named plane this figure depicts (§19b).
    ///
    /// Two figures naming the same plane are in correspondence, whatever their
    /// sizes on the page and whatever regions they cover — they need only
    /// overlap, and not even that. That correspondence is what matched zoom
    /// uses, and declaring it is the whole of the author's part in it.
    ///
    /// ```
    /// # use stage_deck::prelude::*;
    /// // What `gdalinfo` prints, in the order it prints it.
    /// image("magnetics.png")
    ///     .width(inches(6.0))
    ///     .plane("survey", extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0));
    /// ```
    ///
    /// The extent **calibrates and does not bound**: it says what the corners
    /// hold, and the map that follows is valid everywhere, including outside
    /// the picture. Zooming past the edge of a figure keeps working and keeps
    /// tracking.
    ///
    /// `#[track_caller]`, like [`tag`]: an extent that cannot define a map is a
    /// diagnostic, and it should name the line that wrote it.
    #[must_use]
    #[track_caller]
    pub fn plane(mut self, name: impl Into<String>, extent: Extent) -> Self {
        self.plane =
            Some(Plane { name: name.into(), extent, origin: Some(stage_core::Origin::caller()) });
        self
    }
}

impl Figure {
    /// The content this describes.
    fn build(self) -> Content {
        Content::single(Item::Image {
            path: self.path,
            width: self.width,
            height: self.height,
            plane: self.plane,
        })
    }
}

// --- the rest ----------------------------------------------------------------

/// A video, placed like a figure (§26).
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Top + Left).body(video("Frames/wavefield").width(inches(8.0)).fps(24.0).looping());
/// ```
///
/// The path names a **directory of numbered frames** — PNG or JPEG, ordered by
/// the number at the end of each name. That is what a simulation writes, and it
/// needs no codec. Or it names a **file**, `video("talk.mp4")`, which the
/// operating system decodes (ADR-0009): H.264 in an `.mp4` is the one every
/// Windows has, a film this machine cannot play leaves a diagnostic and a slide
/// that still opens, and there is no sound.
///
/// A video does not start itself unless asked. One that begins the moment a
/// slide appears takes the room's attention before the presenter has said
/// anything about it.
pub fn video(path: impl Into<String>) -> Video {
    Video { path: path.into(), width: None, height: None, fps: 24.0, playback: Playback::default() }
}

/// A placed video.
#[derive(Clone, Debug)]
pub struct Video {
    path: String,
    width: Option<Relative>,
    height: Option<Relative>,
    fps: f64,
    playback: Playback,
}

impl Video {
    /// Sets the width. Giving one dimension preserves the aspect ratio.
    #[must_use]
    pub fn width(mut self, width: impl Into<Relative>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// Sets the height.
    #[must_use]
    pub fn height(mut self, height: impl Into<Relative>) -> Self {
        self.height = Some(height.into());
        self
    }

    /// How many frames a second a directory of frames runs at.
    ///
    /// A file keeps its own time, and this is ignored for one.
    #[must_use]
    pub fn fps(mut self, fps: f64) -> Self {
        self.fps = fps;
        self
    }

    /// Starts it as soon as the slide appears.
    #[must_use]
    pub fn autoplay(mut self) -> Self {
        self.playback.autoplay = true;
        self
    }

    /// Starts it with the slide and runs it until the slide changes.
    #[must_use]
    pub fn looping(mut self) -> Self {
        self.playback.autoplay = true;
        self.playback.looping = true;
        self
    }

    /// How fast it runs: `0.5` is half the video's own speed, `2.0` twice it.
    ///
    /// Where it starts. During the talk `-` and `+` halve and double it, and
    /// `r` comes back to this.
    #[must_use]
    pub fn speed(mut self, speed: f64) -> Self {
        self.playback.speed = speed;
        self
    }
}

impl From<Video> for Content {
    fn from(video: Video) -> Self {
        Self::single(Item::Video {
            path: video.path,
            width: video.width,
            height: video.height,
            fps: video.fps,
            playback: video.playback,
        })
    }
}

impl<T: Into<Content>> core::ops::Add<T> for Video {
    type Output = Content;

    fn add(self, other: T) -> Content {
        Content::from(self) + other
    }
}

/// A video is a slide with one state, like anything else.
impl From<Video> for stage_doc::Slide {
    fn from(video: Video) -> Self {
        Self::new(Content::from(video))
    }
}

/// Mathematics, in the compact notation a scientist already writes.
///
/// A string rather than a builder, and §15 argues why: mathematical notation is
/// a genuine domain language with a century of convention behind it, and a
/// builder for it would be unreadable. The test for any future notation is
/// whether it describes a domain with its own established written form, or is a
/// document syntax by another name.
pub fn math(source: impl Into<String>) -> Content {
    Content::single(Item::Math { source: source.into(), display: false })
}

/// Mathematics in display style: a sum's bounds above and below its sigma,
/// fractions at full size.
///
/// The *style* is all it chooses. It sits where it is written, at the pen with
/// its top on the line, exactly as a figure in a sentence does -- it does not
/// start a line of its own, and unlike [`math`] it is not hung from the
/// baseline of the words beside it. An equation that should stand alone has a
/// [`linebreak`] either side of it, or is placed:
///
/// ```
/// # use stage_deck::prelude::*;
/// text("The misfit is") + linebreak() + display_math("sum_(i=1)^n r_i^2") + linebreak();
/// place(Horizon + Center).body(display_math("sum_(i=1)^n r_i^2"));
/// ```
///
/// This said "set on its own line" for a long time, which layout has never
/// done; a row of a label and a displayed equation is something decks write on
/// purpose, and breaking the line under them would have moved every one.
pub fn display_math(source: impl Into<String>) -> Content {
    Content::single(Item::Math { source: source.into(), display: true })
}

/// A clickable region that leads out of the deck, to a URL (§13).
///
/// A paper's DOI, a data repository, an address to write to. The operating
/// system opens it, and only `http`, `https` and `mailto` are followed
/// (ADR-0011); `check` says so of any other. [`link_to`] is the one that leads
/// within the deck.
pub fn link(url: impl Into<String>, body: impl IntoContent) -> Content {
    Content::single(Item::Link { to: Destination::Url(url.into()), body: body.into_content() })
}

/// A clickable region that leads within the deck, to the first slide carrying
/// an object [`tag`]ged `name` (§13, §17).
///
/// A citation to its entry in the references, a mention to the figure it
/// means. Following one is a jump to that slide's first step, and `ctrl-o`
/// comes back to the slide and step it was followed from. An exported PDF
/// carries it as a jump to that page, so a handout works the same way. A name
/// that nothing in the deck carries is reported by `check`, and one that
/// cannot be a name at all is a diagnostic when the deck is built.
///
/// ```
/// # use stage_deck::prelude::*;
/// let citation = link_to("weihermann-2021", text("Weihermann et al. 2021"));
/// let entry = tag("weihermann-2021", text("Weihermann, J. D., et al., 2021"));
/// # let _ = (citation, entry);
/// ```
pub fn link_to(name: impl Into<String>, body: impl IntoContent) -> Content {
    Content::single(Item::Link { to: Destination::Name(name.into()), body: body.into_content() })
}

/// A region an external program owns (§23, §24).
///
/// The deck says what it looks like and what it is called; a program elsewhere
/// says what it *is*, as often as it likes, while the slide is on screen.
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Bottom + Left).body(
///     live("misfit", text("—").size(pt(60.0))).decimals(2).suffix(" ppm"),
/// );
/// ```
///
/// The placeholder fixes the style as well as filling the space: an update
/// replaces the value, never the typeface, so a client need not know a typeface
/// exists. It is also what the slide is laid out with before anything connects,
/// which is what a printed handout shows.
pub fn live(name: impl Into<String>, placeholder: impl IntoContent) -> LiveBuilder {
    LiveBuilder {
        live: Live {
            name: name.into(),
            placeholder: placeholder.into_content(),
            format: Format::default(),
        },
    }
}

/// A live region under construction.
#[derive(Clone, Debug)]
pub struct LiveBuilder {
    live: Live,
}

impl LiveBuilder {
    /// How many digits after the point a bare number is written with.
    ///
    /// Only for numbers. A client that wants full control over the wording
    /// sends text instead.
    #[must_use]
    pub fn decimals(mut self, places: usize) -> Self {
        self.live.format.decimals = Some(places);
        self
    }

    /// Written before a number.
    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.live.format.prefix = prefix.into();
        self
    }

    /// Written after a number: a unit, usually.
    #[must_use]
    pub fn suffix(mut self, suffix: impl Into<String>) -> Self {
        self.live.format.suffix = suffix.into();
        self
    }
}

impl From<LiveBuilder> for Content {
    fn from(builder: LiveBuilder) -> Self {
        Self::single(Item::Live(Box::new(builder.live)))
    }
}

impl<T: Into<Content>> core::ops::Add<T> for LiveBuilder {
    type Output = Content;

    fn add(self, other: T) -> Content {
        Content::from(self) + other
    }
}

/// A window onto its contents, with a view of its own (§19b).
///
/// Everything inside is clipped to the window and drawn through a view the
/// presenter can move — so zooming inside a pane changes that part of the
/// screen and leaves the rest of the slide where it was. Two panes side by side
/// are two views onto two things, moved independently.
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Top + Left).at(inches(0.5), inches(1.5)).body(
///     pane("west").width(inches(7.0)).height(inches(6.0)).body(
///         image("magnetics.png")
///             .width(inches(7.0))
///             .plane("survey", extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0)),
///     ),
/// );
/// ```
///
/// Give two panes figures on the same plane and their views track each other:
/// see [`Figure::plane`] and `docs/architecture/panes.md`.
///
/// `#[track_caller]`, like [`tag`]: a pane is addressed by name, so "which line
/// made this one?" is worth being able to answer.
#[track_caller]
pub fn pane(name: impl Into<String>) -> PaneBuilder {
    PaneBuilder {
        name: name.into(),
        width: None,
        height: None,
        origin: Some(stage_core::Origin::caller()),
    }
}

/// A window onto its contents. See [`pane`].
#[derive(Clone, Debug)]
pub struct PaneBuilder {
    name: String,
    width: Option<Relative>,
    height: Option<Relative>,
    origin: Option<stage_core::Origin>,
}

impl PaneBuilder {
    /// How wide the window is.
    #[must_use]
    pub fn width(mut self, width: impl Into<Relative>) -> Self {
        self.width = Some(width.into());
        self
    }

    /// How tall the window is.
    #[must_use]
    pub fn height(mut self, height: impl Into<Relative>) -> Self {
        self.height = Some(height.into());
        self
    }

    /// What is inside, laid out in the pane's own coordinates.
    ///
    /// A window with no size stated fills the space it is given, which is the
    /// only sensible reading: unlike a box, a pane cannot fit its contents —
    /// being smaller than them is the entire point of one.
    pub fn body(self, body: impl IntoContent) -> Content {
        Content::single(Item::Pane {
            name: self.name,
            width: self.width.unwrap_or_else(|| Relative::ratio(1.0)),
            height: self.height.unwrap_or_else(|| Relative::ratio(1.0)),
            body: body.into_content(),
            origin: self.origin,
        })
    }
}

/// A stack of co-registered layers, dissolved between (§19c).
///
/// Two pictures of the same ground in one rectangle — a digital elevation model
/// and the gravity anomaly over it — where the question is what is in the *same
/// place* in both. A dissolve answers that in a way two figures side by side
/// cannot: nothing moves, so the eye compares the two directly.
///
/// ```
/// # use stage_deck::prelude::*;
/// place(Horizon + Center).body(
///     blend("field")
///         .layer("topography", image("terrain.png").width(inches(11.0)))
///         .layer("gravity", image("gravity.png").width(inches(11.0))),
/// );
/// ```
///
/// There is no trailing `.body(..)`: a blend's contents are its layers, so it
/// becomes content the moment the last one is given, like a figure.
///
/// A **step** dissolves it — `blend_to("field", "gravity")` — and so does the
/// presenter's hand: shift-wheel over it scrubs the mix, so a talk can hold it
/// half and half while saying why. A layer may be any content, not only a
/// figure, so a caption or a colour bar fades with the map it belongs to.
///
/// The layers are drawn bottom-first at **one origin**. Registering them is the
/// deck's business: give them the same size and they line up, and nothing here
/// resamples or stretches anything to make them (§19c). Layout says so when two
/// layers come out different sizes.
///
/// `#[track_caller]`, like [`place`] and [`tag`]: a blend is addressed by name
/// from a step, so "which line declared this?" is worth being able to answer.
#[track_caller]
pub fn blend(name: impl Into<String>) -> BlendBuilder {
    BlendBuilder {
        name: name.into(),
        at: Mix::At(0.0),
        layers: Vec::new(),
        origin: Some(stage_core::Origin::caller()),
    }
}

/// A stack of co-registered layers. See [`blend`].
#[derive(Clone, Debug)]
pub struct BlendBuilder {
    name: String,
    at: Mix,
    layers: Vec<BlendLayer>,
    origin: Option<stage_core::Origin>,
}

impl BlendBuilder {
    /// Adds a layer on top of the ones before it.
    ///
    /// The name is what a step says — `blend_to("field", "gravity")` — and is
    /// local to this blend, so two blends on one slide may each hold a
    /// `gravity`.
    #[must_use]
    pub fn layer(mut self, name: impl Into<String>, body: impl IntoContent) -> Self {
        self.layers.push(BlendLayer { name: name.into(), body: body.into_content() });
        self
    }

    /// Adds many layers, from anything that iterates.
    ///
    /// A blend over a directory of exported grids is a loop, not a feature.
    #[must_use]
    pub fn layers<I, N, C>(mut self, layers: I) -> Self
    where
        I: IntoIterator<Item = (N, C)>,
        N: Into<String>,
        C: IntoContent,
    {
        for (name, body) in layers {
            self.layers.push(BlendLayer { name: name.into(), body: body.into_content() });
        }
        self
    }

    /// Which layer is showing when the slide opens.
    ///
    /// The first, unless this says otherwise. Takes the same [`Mix`] a step
    /// does, so a slide can open half way between two.
    ///
    /// May be said before the layers or after them, like every other option on
    /// every other builder. It used to look the name up *as it was called*,
    /// among whatever layers had been given so far -- so
    /// `blend("field").at("gravity").layer(..).layer("gravity", ..)` found
    /// nothing, opened on the first layer and said so to nobody. What is kept
    /// is what was said; the name is found once the layers are all there, and
    /// one that matches none of them is a diagnostic when the slide is laid
    /// out rather than a blend that quietly shows the wrong map.
    #[must_use]
    pub fn at(mut self, at: impl Into<Mix>) -> Self {
        self.at = at.into();
        self
    }

    /// A blend needs no terminal call: its contents are its layers, which have
    /// already been given, so there is nothing a `body(..)` would take. It
    /// becomes content wherever content is wanted, like a figure.
    fn build(self) -> Content {
        Content::single(Item::Blend {
            name: self.name,
            at: self.at,
            layers: self.layers,
            origin: self.origin,
        })
    }
}

/// Names a region, so the camera can frame it and live data can update it
/// (§17, §19).
///
/// `#[track_caller]`, like [`place`]: a name is how a step, the camera and a
/// developer tool address a thing, so "which line named this?" is a question
/// worth being able to answer.
#[track_caller]
pub fn tag(name: impl Into<String>, body: impl IntoContent) -> Content {
    Content::single(Item::Tagged {
        name: name.into(),
        body: body.into_content(),
        origin: Some(stage_core::Origin::caller()),
    })
}

/// Draws content at reduced opacity.
///
/// Outside `0.0..=1.0` is clamped, and a NaN becomes nothing. `f64::clamp` does
/// not do the second — it hands a NaN straight back — and a NaN alpha reaches
/// the renderer as a compositing factor that is neither opaque nor transparent,
/// so what the group looks like is whatever the blend happens to produce.
/// `stage_doc::mixture` documents the same trap; this is the same ordering.
pub fn opacity(alpha: f64, body: impl IntoContent) -> Content {
    let alpha = if alpha > 0.0 { alpha.min(1.0) } else { 0.0 };
    Content::single(Item::Faded { alpha, body: body.into_content() })
}

/// Rotates content about its centre.
pub fn rotate(degrees: f64, body: impl IntoContent) -> Content {
    Content::single(Item::Rotate { degrees, body: body.into_content() })
}

/// Horizontal space. Negative is meaningful: it tightens.
pub fn h(amount: impl Into<Relative>) -> Content {
    Content::single(Item::Spacing { amount: amount.into(), axis: Axis::Horizontal })
}

/// Vertical space. Negative is meaningful: it overlaps.
pub fn v(amount: impl Into<Relative>) -> Content {
    Content::single(Item::Spacing { amount: amount.into(), axis: Axis::Vertical })
}

/// A hard line break.
pub fn linebreak() -> Content {
    Content::single(Item::Linebreak)
}

/// A paragraph break.
pub fn parbreak() -> Content {
    Content::single(Item::Parbreak)
}

/// A single space, for joining runs that would otherwise touch.
pub fn space() -> Content {
    Content::single(Item::Space)
}

/// A bulleted list.
pub fn list<I, C>(items: I) -> Content
where
    I: IntoIterator<Item = C>,
    C: IntoContent,
{
    Content::single(Item::List {
        numbered: false,
        items: items.into_iter().map(IntoContent::into_content).collect(),
    })
}

/// A numbered list.
pub fn enumerate<I, C>(items: I) -> Content
where
    I: IntoIterator<Item = C>,
    C: IntoContent,
{
    Content::single(Item::List {
        numbered: true,
        items: items.into_iter().map(IntoContent::into_content).collect(),
    })
}

/// A number the deck cannot know and layout can: `counter("page")` or
/// `counter("total")`.
pub fn counter(name: impl Into<String>) -> Content {
    Content::single(Item::Counter { name: name.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::*;
    use stage_doc::HAlign::{Center, Left, Right};
    use stage_doc::VAlign::{Bottom, Top};

    /// A colour a helper picks, so a test can say whether it survived.
    const RED: Color = crate::units::rgb(255, 0, 0);

    /// Every item in a tree, flattened, for asserting structure.
    fn flatten(content: &Content) -> Vec<Item> {
        let mut out = Vec::new();
        let mut stack: Vec<Item> = content.items.iter().rev().cloned().collect();
        while let Some(item) = stack.pop() {
            match &item {
                Item::Group(inner) | Item::Styled { body: inner, .. } => {
                    out.push(item.clone());
                    stack.extend(inner.items.iter().rev().cloned());
                }
                Item::Placed { body, .. }
                | Item::Box { body, .. }
                | Item::Link { body, .. }
                | Item::Rotate { body, .. }
                | Item::Faded { body, .. }
                | Item::Tagged { body, .. } => {
                    out.push(item.clone());
                    stack.extend(body.items.iter().rev().cloned());
                }
                Item::List { items, .. } => {
                    let nested: Vec<Item> =
                        items.iter().flat_map(|c| c.items.iter().cloned()).collect();
                    out.push(item.clone());
                    stack.extend(nested.into_iter().rev());
                }
                _ => out.push(item),
            }
        }
        out
    }

    fn texts(content: &Content) -> Vec<String> {
        flatten(content)
            .into_iter()
            .filter_map(|i| match i {
                Item::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_string_is_content() {
        // So a helper taking `impl IntoContent` accepts what the caller finds
        // natural, without ceremony at every call site.
        assert_eq!(texts(&"Ergodic".into_content()), ["Ergodic"]);
        assert_eq!(texts(&String::from("Ergodic").into_content()), ["Ergodic"]);
    }

    #[test]
    fn content_composes_in_order() {
        let c = content!["one", "two", "three"];
        assert_eq!(texts(&c), ["one", "two", "three"]);
    }

    #[test]
    fn an_empty_sequence_is_allowed() {
        let c: Content = content![];
        assert!(c.items.is_empty());
    }

    #[test]
    fn builder_options_may_be_given_in_any_order() {
        let a = boxed().width(inches(6.0)).fill(Color::BLACK).inset(pt(4.0));
        let b = boxed().inset(pt(4.0)).fill(Color::BLACK).width(inches(6.0));
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }

    #[test]
    fn a_box_does_not_clip_unless_asked() {
        // A box in the reference decks is a frame around something rather than
        // a window onto it. Clipping by default would quietly cut the descender
        // off a line that happened to sit on the edge.
        let Item::Box { clip, .. } = boxed().width(inches(1.0)).into_content().items.remove(0)
        else {
            panic!("expected a box")
        };
        assert!(!clip);
    }

    #[test]
    fn a_box_can_confine_its_contents() {
        let Item::Box { clip, .. } = boxed().clip().into_content().items.remove(0) else {
            panic!("expected a box")
        };
        assert!(clip);
    }

    #[test]
    fn a_later_call_overrides_an_earlier_one() {
        let Item::Box { width, .. } =
            boxed().width(inches(1.0)).width(inches(2.0)).into_content().items.remove(0)
        else {
            panic!("expected a box")
        };
        assert_eq!(width.map(|w| w.abs), Some(Abs::inches(2.0)));
    }

    #[test]
    fn a_text_run_carries_its_style_and_a_scope_around_it() {
        // The scope is what lets an equation inside a styled run inherit the
        // same colour: mathematics carries no style of its own.
        let c = text("x").fill(Color::WHITE).size(pt(40.0)).into_content();
        let Item::Styled { style, .. } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.fill, Some(Color::WHITE));
        assert_eq!(style.size, Some(Abs::pt(40.0)));
    }

    #[test]
    fn a_style_scope_reaches_mathematics() {
        let c = styled().fill(Color::WHITE).body(math("alpha"));
        let Item::Styled { style, body } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.fill, Some(Color::WHITE));
        assert!(matches!(body.items[0], Item::Math { .. }));
    }

    #[test]
    fn a_placement_carries_its_anchor_and_offsets() {
        let c = place(Top + Left).at(inches(1.0), inches(2.0)).body("x");
        let Item::Placed { align, dx, dy, .. } = &c.items[0] else {
            panic!("expected a placement")
        };
        assert_eq!(*align, Top + Left);
        assert_eq!(dx.abs, Abs::inches(1.0));
        assert_eq!(dy.abs, Abs::inches(2.0));
    }

    #[test]
    fn spacing_is_signed_and_carries_its_axis() {
        let Item::Spacing { amount, axis } = v(inches(-1.0)).items.remove(0) else {
            panic!("expected spacing")
        };
        assert_eq!(axis, Axis::Vertical);
        assert!(amount.abs < Abs::ZERO, "negative spacing must survive: it overlaps");
    }

    #[test]
    fn a_list_takes_anything_that_iterates() {
        // Which is what makes a slide generated from data possible without the
        // engine growing a feature for it.
        let from_slice = list(["one", "two"]);
        let from_iter = list((1..=2).map(|n| format!("item {n}")));
        assert_eq!(texts(&from_slice).len(), 2);
        assert_eq!(texts(&from_iter), ["item 1", "item 2"]);
    }

    #[test]
    fn opacity_is_clamped_rather_than_refused() {
        // A value outside the range is a mistake with an obvious intent, and
        // refusing it would cost the slide its content as well.
        let Item::Faded { alpha, .. } = opacity(1.5, "x").items.remove(0) else {
            panic!("expected a fade")
        };
        assert_eq!(alpha, 1.0);
    }

    #[test]
    fn an_opacity_of_nan_hides_rather_than_compositing_by_nothing() {
        // `f64::clamp` hands a NaN straight back, so this used to reach the
        // renderer as a compositing factor that is neither opaque nor
        // transparent -- and what the group looked like was whatever the blend
        // happened to produce. `stage_doc::mixture` documents the same trap.
        for bad in [f64::NAN, -1.0] {
            let Item::Faded { alpha, .. } = opacity(bad, "x").items.remove(0) else {
                panic!("expected a fade")
            };
            assert_eq!(alpha, 0.0, "{bad} became {alpha}");
        }
    }

    #[test]
    fn an_author_helper_is_indistinguishable_from_a_builtin() {
        // §14: the engine must not know the name `slide_title`.
        fn slide_title(title: &str) -> Content {
            place(Top + Center).dy(inches(0.5)).body(text(title).size(pt(76.0)))
        }
        let c = content![slide_title("Results"), "body text"];
        assert_eq!(texts(&c), ["Results", "body text"]);
    }

    // --- styling what is already built ---------------------------------------

    #[test]
    fn styling_afterwards_builds_what_styling_first_builds() {
        // The claim the whole trait rests on: two spellings, one document. If
        // this holds, nothing downstream can tell them apart, so nothing
        // downstream has to be taught about the second one.
        let body = || counter("page") + text(" / ") + counter("total");
        let first = styled().size(pt(28.0)).fill(Color::WHITE).body(body());
        let after = body().size(pt(28.0)).fill(Color::WHITE);
        assert_eq!(format!("{first:?}"), format!("{after:?}"));
    }

    #[test]
    fn styling_a_placement_afterwards_matches_styling_its_body() {
        // `place(..).body(..)` is content, so a style said after it wraps the
        // placement rather than what is inside. A placement's own offsets are
        // absolute or a fraction of the page -- never an em -- so there is
        // nothing in it for the enclosing text size to change, and the two
        // spellings put the same ink on the page.
        let inner = place(Top + Left).body(styled().size(pt(28.0)).body("x"));
        let outer = place(Top + Left).body("x").size(pt(28.0));
        assert_eq!(texts(&inner), texts(&outer));
        let Item::Styled { style, .. } = &outer.items[0] else { panic!("expected a scope") };
        assert_eq!(style.size, Some(Abs::pt(28.0)));
    }

    #[test]
    fn repeated_settings_collapse_into_one_scope_and_the_last_wins() {
        // A nested scope would mean the *earlier* call won, because the inner
        // one is the one that wins at layout. That is the trap this avoids.
        let c = place(Top + Left).body("x").size(pt(20.0)).size(pt(30.0)).fill(Color::WHITE);
        assert_eq!(c.items.len(), 1);
        let Item::Styled { style, body } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.size, Some(Abs::pt(30.0)));
        assert_eq!(style.fill, Some(Color::WHITE));
        assert!(matches!(body.items[0], Item::Placed { .. }), "one scope, not two");
    }

    /// A helper of the kind §14 is about: the engine knows no name for it.
    fn caption(words: &str) -> Content {
        text(words).size(pt(24.0)).fill(RED).into_content()
    }

    #[test]
    fn a_helpers_run_keeps_what_it_said_however_it_is_wrapped() {
        // The three shapes a caller writes, which used to mean two different
        // things. `caption("a")` is one style scope, so a setting said after it
        // wrote straight into that scope and erased the red; two captions are
        // two items with no single scope to write into, so they kept it. One
        // helper and it loses its colour, two and it does not -- the same call
        // meaning different things depending on how many of them were beside
        // each other.
        //
        // It writes into the scope no longer, and the red survives all three.
        let shapes = [
            caption("a").fill(Color::WHITE),
            content![caption("a")].fill(Color::WHITE),
            content![caption("a"), caption("b")].fill(Color::WHITE),
        ];
        for (index, c) in shapes.iter().enumerate() {
            assert_eq!(fills(c), vec![RED; index / 2 + 1], "shape {index} lost the helper's red");
        }
    }

    /// Every colour a run in this content states for itself, outermost first.
    fn fills(content: &Content) -> Vec<Color> {
        flatten(content)
            .iter()
            .filter_map(|item| match item {
                Item::Text { style, .. } => style.fill,
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_run_styled_separately_from_its_scope_is_left_alone() {
        // The other side of the rule. Only the exact shape `text(..)` builds --
        // one run whose own style *is* the scope's -- is carried along; a scope
        // somebody put around a differently-styled run keeps the run's setting,
        // because that is what "a style stated inside still wins" means.
        let inner = styled().size(pt(30.0)).body(text("x").size(pt(24.0)));
        let c = inner.size(pt(40.0));
        let Item::Styled { style, body } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.size, Some(Abs::pt(40.0)));
        let Item::Styled { body: run, .. } = &body.items[0] else { panic!("expected a run") };
        let Item::Text { style: run, .. } = &run.items[0] else { panic!("expected a run") };
        assert_eq!(run.size, Some(Abs::pt(24.0)), "the run said 24 for itself");
    }

    #[test]
    fn a_style_stated_inside_still_wins() {
        // Otherwise `text(..).fill(RED)` inside a styled block would mean
        // nothing. The scope is around the run; the run keeps its own.
        let c = (text("x").fill(Color::WHITE) + text("y")).fill(Color::BLACK);
        let Item::Styled { style, body } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.fill, Some(Color::BLACK));
        let Item::Styled { style: inner, .. } = &body.items[0] else { panic!("expected a run") };
        assert_eq!(inner.fill, Some(Color::WHITE));
    }

    #[test]
    fn a_style_reaches_everything_a_slide_holds() {
        // The case that makes this worth having: one setting for a whole
        // slide, with no wrapper and no second body.
        let title = place(Top + Left).body("title");
        let number = place(Bottom + Right).body(counter("page"));
        let c = content![title, number].font("Times New Roman");
        assert_eq!(c.items.len(), 1);
        let Item::Styled { style, body } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.font.as_deref(), Some("Times New Roman"));
        assert_eq!(body.items.len(), 2);
    }

    #[test]
    fn a_whole_style_can_be_overlaid() {
        // What lets a deck name a style once and reuse it, which is §14's rule
        // applied to styling: the engine knows no name for `caption`.
        fn caption() -> TextStyle {
            TextStyle { size: Some(Abs::pt(24.0)), fill: Some(Color::WHITE), ..Default::default() }
        }
        let c = text("x").into_content().with_style(caption());
        let Item::Styled { style, .. } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.size, Some(Abs::pt(24.0)));
        assert_eq!(style.fill, Some(Color::WHITE));
    }

    #[test]
    fn a_block_can_be_underlined_as_a_run_can() {
        // The setting `styled()` was missing, found by making the two sides
        // offer the same eleven.
        let scoped = styled().underline().body("x");
        let Item::Styled { style, .. } = &scoped.items[0] else { panic!("expected a scope") };
        assert!(style.underline);
        let after = Content::from("x").underline();
        let Item::Styled { style, .. } = &after.items[0] else { panic!("expected a scope") };
        assert!(style.underline);
    }

    #[test]
    fn a_run_can_take_the_settings_a_run_does_not_carry() {
        // `align`, `leading`, `spacing` and `list_marker` belong to a block,
        // and a run is often the whole block. The inherent settings still win,
        // so `text(..).size(..)` is unchanged and still a `Text`.
        let c = text("a long paragraph").leading(em(0.5));
        let Item::Styled { style, .. } = &c.items[0] else { panic!("expected a scope") };
        assert_eq!(style.leading.map(|l| l.em), Some(0.5));
        assert_eq!(texts(&c), ["a long paragraph"]);

        // A *second* block setting on the same run nests rather than collapsing
        // into the first. The first left a run whose own style is its scope's,
        // and nothing outside the chain that wrote the run writes into one of
        // those -- that is the rule that stops a caller erasing a helper's
        // colour (see `Styling`), and this is what it costs. Both settings are
        // still in force where the words are, which is what was asked for.
        let two = text("a long paragraph").leading(em(0.5)).align(Left);
        let Item::Styled { style, body } = &two.items[0] else { panic!("expected a scope") };
        assert_eq!(style.align, Some(Left));
        let Item::Styled { style: inner, .. } = &body.items[0] else { panic!("expected a scope") };
        assert_eq!(inner.leading.map(|l| l.em), Some(0.5));
    }

    #[test]
    fn a_blend_carries_its_layers_in_the_order_they_were_written() {
        let Item::Blend { name, at, layers, .. } =
            &blend("field").layer("topography", "a").layer("gravity", "b").build().items[0]
        else {
            panic!("expected a blend")
        };
        assert_eq!(name, "field");
        assert_eq!(*at, Mix::At(0.0), "a blend opens on its first layer");
        assert_eq!(
            layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["topography", "gravity"]
        );
    }

    #[test]
    fn a_blend_can_open_on_a_named_layer_or_a_number() {
        let mix = |c: Content| match &c.items[0] {
            Item::Blend { at, layers, .. } => at.position(layers),
            _ => panic!("expected a blend"),
        };
        let two = || blend("field").layer("a", "x").layer("b", "y");
        assert_eq!(mix(two().at("b").build()), Some(1.0));
        assert_eq!(mix(two().at(0.5).build()), Some(0.5));
        assert_eq!(mix(two().at(1).build()), Some(1.0));
        // A name no layer answers to is kept as it was written, so that layout
        // can say so. It used to become the first layer here, in silence.
        assert_eq!(mix(two().at("nothing").build()), None);
    }

    #[test]
    fn where_a_blend_opens_may_be_said_before_its_layers() {
        // Every other option on every other builder may come in any order.
        // This one was looked up the moment it was called, among the layers
        // given *so far* -- none -- and so opened on the first.
        let early = blend("field").at("b").layer("a", "x").layer("b", "y").build();
        let late = blend("field").layer("a", "x").layer("b", "y").at("b").build();
        let opens = |c: &Content| match &c.items[0] {
            Item::Blend { at, layers, .. } => at.position(layers),
            _ => panic!("expected a blend"),
        };
        assert_eq!(opens(&early), Some(1.0));
        assert_eq!(opens(&early), opens(&late));
    }

    #[test]
    fn layers_can_be_generated() {
        // A blend over a directory of exported grids is a loop, not a feature.
        let Item::Blend { layers, .. } =
            &blend("field").layers((1..=3).map(|n| (format!("t{n}"), "x"))).build().items[0]
        else {
            panic!("expected a blend")
        };
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[2].name, "t3");
    }

    #[test]
    fn a_blend_needs_no_terminal_call() {
        // Its contents are its layers, which have already been given, so there
        // is nothing a `body(..)` would take -- it becomes content wherever
        // content is wanted, like a figure.
        let placed = place(Top + Left).body(blend("field").layer("a", "x"));
        let Item::Placed { body, .. } = &placed.items[0] else { panic!("expected a placement") };
        assert!(matches!(body.items[0], Item::Blend { .. }));
    }

    #[test]
    fn a_builders_own_settings_are_still_its_own() {
        // The one thing worth knowing before writing this: a box's fill is set
        // on the box, and a fill after `body(..)` is the text's.
        let boxes = boxed().fill(Color::BLACK).body("warning");
        let Item::Box { fill, .. } = &boxes.items[0] else { panic!("expected a box") };
        assert_eq!(*fill, Some(Color::BLACK));

        let words = boxed().body("warning").fill(Color::WHITE);
        let Item::Styled { style, body } = &words.items[0] else { panic!("expected a scope") };
        assert_eq!(style.fill, Some(Color::WHITE));
        let Item::Box { fill, .. } = &body.items[0] else { panic!("expected a box") };
        assert_eq!(*fill, None, "the box is untouched; the words are what changed");
    }
}
