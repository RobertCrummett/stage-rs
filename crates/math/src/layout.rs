//! Turning a [`MathNode`] into positioned boxes.
//!
//! Every measurement comes from the font's `MATH` table. Nothing here contains
//! a magic number for how far a subscript drops or how thick a fraction bar is
//! — those are Computer Modern's measurements when Computer Modern is the font
//! and something else otherwise, which is the entire point of §7 requiring real
//! mathematical typesetting rather than approximate stacking.
//!
//! # Coordinates
//!
//! A box has a **baseline**, and `ascent`/`descent` measure from it. Offsets
//! within a row are y-down, matching the rest of the project: a child at
//! `dy = +3` sits three points *below* its parent's baseline. Everything is in
//! points; font units are converted on the way out of the font and never
//! afterwards (§32).
//!
//! # No GPU, no scene
//!
//! A `MathBox` is pure geometry. It can be measured in a test, exported to PDF
//! or rendered on screen, and §64 requires that it exist without any of them.

use crate::variant::{self, Variant};
use crate::{Class, MathNode, Style, resolve_binary, spacing};
use stage_core::{Name, Transform};
use stage_text::{Font, GlyphId, MathTable};

/// Flattening tolerance for glyph bounds, in font units.
///
/// One unit of a 1000-unit em is far below anything a reader can see, and glyph
/// extents only need to be accurate enough to stack boxes.
const BOUNDS_TOLERANCE: f64 = 1.0;

/// What a laid-out box draws.
#[derive(Clone, PartialEq, Debug)]
pub enum Content {
    /// A single glyph, drawn at its box's baseline origin.
    Glyph {
        /// Which glyph.
        glyph: GlyphId,
        /// The size to draw it at, in points.
        size: f64,
    },
    /// A glyph of the *text's* font rather than the maths font's: one
    /// character of quoted prose (`MathNode::Text`), drawn at its box's
    /// baseline origin.
    Prose {
        /// Which glyph, in the text font.
        glyph: GlyphId,
        /// The size to draw it at, in points.
        size: f64,
        /// The character it draws, so an exported equation can say it.
        ch: char,
    },
    /// A filled rectangle spanning the box: a fraction bar or a radical rule.
    Rule,
    /// Children at offsets from this box's baseline origin.
    Row(Vec<Placed>),
    /// The overlapping pieces of one stretched glyph: a tall bracket, a wide
    /// brace. A row in every way but one, which is that it is drawn as a
    /// single shape -- each piece painted by itself put the soft edge of the
    /// overlap down twice, and a long brace had a bead at every joint.
    Assembly(Vec<Placed>),
    /// Nothing. Spacing boxes and empty nodes.
    Empty,
}

/// A child box and where it sits.
#[derive(Clone, PartialEq, Debug)]
pub struct Placed {
    /// Horizontal offset from the parent's origin, in points.
    pub dx: f64,
    /// Vertical offset from the parent's baseline, in points, positive down.
    pub dy: f64,
    /// The child.
    pub box_: MathBox,
}

/// A laid-out piece of an equation.
#[derive(Clone, PartialEq, Debug)]
pub struct MathBox {
    /// Advance width, in points.
    pub width: f64,
    /// Height above the baseline, in points.
    pub ascent: f64,
    /// Depth below the baseline, in points.
    pub descent: f64,
    /// Italic correction, in points: how far right a following superscript
    /// must move to clear a slanted glyph's overhang.
    pub italic: f64,
    /// The spacing class this box presented to its neighbours.
    pub class: Class,
    /// The authored name of the subformula this box came from, if it had one.
    ///
    /// §17 requires meaningful scene objects to be addressable, and §19 wants
    /// `camera.zoom_to(<equation>)` to work on a *part* of an equation. This is
    /// the thread that survives layout so a lowering step can name the group it
    /// creates.
    pub name: Option<Name>,
    /// What it draws.
    pub content: Content,
}

impl MathBox {
    /// An empty box of a given width — a space.
    pub fn space(width: f64) -> Self {
        Self {
            width,
            ascent: 0.0,
            descent: 0.0,
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content: Content::Empty,
        }
    }

    /// Total vertical extent.
    pub fn height(&self) -> f64 {
        self.ascent + self.descent
    }
}

/// Everything layout needs from the outside: a font, its maths table, a size.
pub struct Context<'a> {
    font: &'a Font<'a>,
    /// The font of the text around the equation, which quoted prose is set in
    /// (`MathNode::Text`). `None` sets it upright in the maths font.
    text: Option<&'a Font<'a>>,
    math: &'a MathTable<'a>,
    base_pt: f64,
    /// Characters the maths font could not draw, in the order first met.
    ///
    /// A `RefCell` because `layout` takes `&self` and should keep taking it:
    /// laying out a box is a question about geometry, and threading `&mut`
    /// through every recursive call to carry a warning list would make the
    /// signature of the whole engine about diagnostics. The caller drains this
    /// afterwards.
    missing: core::cell::RefCell<Vec<char>>,
    /// How many enclosing nodes are being laid out. See [`MAX_DEPTH`].
    depth: core::cell::Cell<u32>,
    /// Whether anything was refused for being nested past that cap.
    too_deep: core::cell::Cell<bool>,
}

/// How deeply a tree may nest before layout refuses it.
///
/// [`Context::layout`] recurses, and so do `MathNode`'s derived `Clone` and
/// `Drop`. The parser will not build a tree deeper than its own cap, but
/// `MathNode`'s constructors are public: a deck can assemble one in a loop, and
/// a thousand nested fractions overflow the stack. That is an abort — no
/// diagnostic, no slide, nothing for §34 to report — so layout bounds what it
/// will walk.
///
/// This is a *cap*, not a fix for the whole problem, and the difference is
/// worth stating. It bounds the recursion in this file. It does not bound the
/// `Drop` that runs when such a tree goes out of scope, which is the compiler's
/// and is recursive whatever layout does; making that iterative means hand-rolling
/// `Drop` for every variant of the node and is not worth the weight for a tree
/// only a deliberate loop can build. `docs/architecture/math.md` records where
/// that leaves things.
///
/// It is deliberately **larger than the parser's** cap rather than equal to it,
/// because the two count different things. `parse::MAX_NESTING` counts brackets;
/// one bracket becomes a `Delimited` *and* a `Row` in the tree, and an alphabet
/// or a class wrapper adds a level of its own — so a tree the parser accepts
/// can be three or four times deeper than the nesting the author wrote. A cap
/// here that matched would refuse equations the parser had just accepted, which
/// is a worse failure than the one it guards against.
const MAX_DEPTH: u32 = 256;

impl<'a> Context<'a> {
    /// Creates a context.
    ///
    /// Takes the `MATH` table rather than looking for one: a font without it
    /// cannot set mathematics at all, and that is a diagnostic for the caller
    /// to surface, not a failure to paper over here with guessed constants.
    pub fn new(font: &'a Font<'a>, math: &'a MathTable<'a>, base_pt: f64) -> Self {
        Self {
            font,
            text: None,
            math,
            base_pt,
            missing: core::cell::RefCell::new(Vec::new()),
            depth: core::cell::Cell::new(0),
            too_deep: core::cell::Cell::new(false),
        }
    }

    /// Sets quoted prose in `font`, the font of the text around the equation,
    /// as Typst does: a word in an equation reads as the word in the sentence
    /// beside it. Operators, numbers and variables stay the maths font's.
    pub fn with_text_font(mut self, font: &'a Font<'a>) -> Self {
        self.text = Some(font);
        self
    }

    /// The characters this context could not set, in the order first met.
    ///
    /// Empty until something has been laid out. §34: an equation with a
    /// character missing from it is *wrong* rather than ugly — a vanished
    /// variable changes what the equation says — so the caller must be able to
    /// tell the presenter which one went.
    pub fn missing(&self) -> Vec<char> {
        self.missing.borrow().clone()
    }

    /// The em size at a style, in points.
    pub fn em(&self, style: Style) -> f64 {
        style.size(self.base_pt, self.math.constants())
    }

    /// Converts font units to points at a style.
    fn units(&self, value: impl Into<f64>, style: Style) -> f64 {
        let upem = f64::from(self.font.units_per_em().max(1));
        value.into() * self.em(style) / upem
    }

    /// Whether anything was refused for nesting past [`MAX_DEPTH`].
    ///
    /// Reported like [`Self::missing`] rather than returned, and for the same
    /// reason: `layout` answers a question about geometry and its signature
    /// should stay about geometry. A caller that sees this should tell the
    /// presenter, because what it means is that part of an equation is not on
    /// the slide.
    pub fn too_deep(&self) -> bool {
        self.too_deep.get()
    }

    /// Lays out a node.
    ///
    /// A subtree nested past [`MAX_DEPTH`] comes back as an empty box and sets
    /// [`Self::too_deep`]. Everything above it still lays out, which is §34's
    /// rule: set what can be set, and report the rest.
    pub fn layout(&self, node: &MathNode, style: Style) -> MathBox {
        let depth = self.depth.get();
        if depth >= MAX_DEPTH {
            self.too_deep.set(true);
            return MathBox::space(0.0);
        }
        self.depth.set(depth + 1);
        let box_ = self.layout_within(node, style);
        self.depth.set(depth);
        box_
    }

    /// Lays out a node, with the depth already accounted for.
    fn layout_within(&self, node: &MathNode, style: Style) -> MathBox {
        match node {
            MathNode::Empty => MathBox::space(0.0),
            MathNode::Space(mu) => MathBox::space(mu / 18.0 * self.em(style)),
            MathNode::Symbol { ch, class } => {
                // A letter with no explicit class is a *variable* and is set
                // in mathematical italic; a letter carrying one came from an
                // operator name like `sin` and stays upright. The parser
                // already draws that line, so nothing here has to guess.
                // Unless the author said otherwise, in which case they did.
                let variant = style.variant.unwrap_or(if class.is_some() {
                    Variant::Upright
                } else {
                    Variant::Italic
                });
                self.symbol(self.variant_char(*ch, variant), node.class(), style)
            }
            MathNode::Text(text) => match self.text {
                Some(font) => self.prose(text, font, style),
                // No text font: upright in the maths font, character by
                // character, as quotations were set before there was one.
                None => self
                    .layout(&MathNode::alphabet(Variant::Upright, MathNode::literal(text)), style),
            },
            MathNode::Display(node) => self.layout(
                node,
                Style { level: crate::style::Level::Display, cramped: false, ..style },
            ),
            MathNode::Row(nodes) => self.row(nodes, style),
            MathNode::Fraction { numerator, denominator, bar } => {
                self.fraction(numerator, denominator, *bar, style)
            }
            MathNode::Script { base, sub, sup } => {
                self.script(base, sub.as_deref(), sup.as_deref(), style)
            }
            MathNode::Radical { radicand, index } => {
                self.radical(radicand, index.as_deref(), style)
            }
            MathNode::Delimited { left, body, right, size } => {
                self.delimited(*left, body, *right, *size, style)
            }
            MathNode::Limits { base, under, over } => {
                self.limits(base, under.as_deref(), over.as_deref(), style)
            }
            MathNode::Accent { base, accent } => self.accent(base, *accent, style),
            MathNode::Matrix { rows } => self.matrix(rows, style),
            MathNode::Alphabet { variant, node } => {
                // Nothing but the style changes: an alphabet must not move
                // anything, for the reason `Tagged` must not.
                self.layout(node, style.in_alphabet(*variant))
            }
            MathNode::Classed { class, node } => {
                // The geometry is the contents'; only what the neighbours see
                // is different, and that is read off the box afterwards.
                let mut box_ = self.layout(node, style);
                box_.class = *class;
                box_
            }
            MathNode::Phantom { node, width } => {
                // The contents' measurements and none of their ink. It presents
                // an ordinary symbol to its neighbours, as TeX's does: a
                // phantom operator would put an operator's spaces round
                // nothing.
                let inner = self.layout(node, style);
                MathBox {
                    width: if *width { inner.width } else { 0.0 },
                    ascent: inner.ascent,
                    descent: inner.descent,
                    italic: 0.0,
                    class: Class::Ord,
                    name: None,
                    content: Content::Empty,
                }
            }
            MathNode::Tagged { name, node } => {
                // Lay out exactly as if the tag were not there, then attach it.
                // A name that changed the geometry would be a trap: an author
                // would find that naming a term moved it.
                let mut box_ = self.layout(node, style);
                box_.name = Some(name.clone());
                box_
            }
        }
    }

    /// Builds a glyph stretched horizontally to at least `target` points.
    ///
    /// The mirror of [`Context::stretch_vertical`], and simpler: a horizontal
    /// glyph's origin is its left edge whether it is a pre-drawn variant or an
    /// assembly part, so there is no origin convention to reconcile.
    ///
    /// Returns `None` when the font does not stretch this glyph sideways, which
    /// is how the caller tells a brace apart from an ordinary limit.
    fn stretch_horizontal(&self, ch: char, target: f64, style: Style) -> Option<MathBox> {
        let glyph = self.font.glyph(ch)?;
        let construction = self.math.horizontal(glyph)?;

        let upem = f64::from(self.font.units_per_em().max(1));
        let em = self.em(style);
        let target_units = (target / em * upem).clamp(0.0, f64::from(u16::MAX)) as u16;

        if let Some(variant) = construction.best_fit(target_units) {
            return Some(self.symbol_glyph(variant.glyph, style));
        }

        let overlap = self.math.min_connector_overlap();
        let Some(parts) = construction.assemble(target_units, overlap) else {
            // Nothing pre-drawn fits and the font offers no recipe, so this
            // glyph simply does not go that wide. The largest variant is the
            // best available answer; falling back to the *natural* size would
            // put a tiny tilde over a long expression, which is how this
            // started -- and it is what TeX does too.
            return construction.largest().map(|v| self.symbol_glyph(v.glyph, style));
        };
        let recipe: Vec<_> = construction.parts().collect();
        let extent = stage_text::math::placed_extent(&parts, &recipe);

        let mut children = Vec::with_capacity(parts.len());
        let mut ascent = 0.0f64;
        let mut descent = 0.0f64;
        for part in &parts {
            let piece = self.symbol_glyph(part.glyph, style);
            ascent = ascent.max(piece.ascent);
            descent = descent.max(piece.descent);
            children.push(Placed {
                dx: self.units(part.offset.min(u32::from(u16::MAX)) as u16, style),
                dy: 0.0,
                box_: piece,
            });
        }

        Some(MathBox {
            width: self.units(extent.min(u32::from(u16::MAX)) as u16, style),
            ascent,
            descent,
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content: Content::Assembly(children),
        })
    }

    /// Picks the glyph a font actually offers as a maths accent.
    ///
    /// An author writes a **combining** mark — U+0302 for a hat, U+20D7 for a
    /// vector arrow — because that is what the character means. But a combining
    /// mark is designed for *text*, where it is drawn back over the preceding
    /// glyph: it has a zero advance and a negative attachment point. Used as a
    /// maths accent it lands roughly half an em to the right of where it
    /// belongs.
    ///
    /// Fonts vary in which combining marks they also supply in maths form.
    /// Measured in New Computer Modern Math:
    ///
    /// | mark | advance | attachment | usable |
    /// |---|---|---|---|
    /// | U+0302 combining circumflex | 500 | +250 | yes |
    /// | U+0303 combining tilde | 500 | +254 | yes |
    /// | U+0304 combining macron | 0 | −263 | no |
    /// | U+20D7 combining arrow | 0 | −264 | no |
    ///
    /// So the choice is *measured, not tabulated*: take the combining mark when
    /// the font gives it a sane advance and a non-negative attachment, and fall
    /// back to the spacing form otherwise. A hard-coded mapping would be wrong
    /// for the next font, and mapping unconditionally would throw away the good
    /// combining forms this one does provide.
    ///
    /// **"No" in that table was wrong for half its life.** A zero advance and a
    /// negative attachment are not bad metrics; they are a mark drawn to the
    /// left of its own origin with its attachment point in the middle of its
    /// ink, and aligning attachment points puts it exactly where it belongs.
    /// What could not use them was this file, which centred an accent by its
    /// *advance*. So the spacing forms stood in -- and a vector took U+2192,
    /// the arrow of `a -> b`, a full em of it over a letter half as wide. Any
    /// mark the font gives an attachment point to is placeable, and is taken.
    fn accent_form(&self, ch: char) -> char {
        let usable = |c: char| {
            self.font.glyph(c).is_some_and(|g| match self.math.top_accent_attachment(g) {
                Some(_) => true,
                None => self.font.advance(g).unwrap_or(0) > 0,
            })
        };
        if usable(ch) {
            return ch;
        }
        // Canonical spacing counterparts, plus the arrow a vector wants.
        let spacing = match ch {
            '\u{0300}' => '\u{0060}', // grave
            '\u{0301}' => '\u{00B4}', // acute
            '\u{0302}' => '\u{005E}', // circumflex
            '\u{0303}' => '\u{007E}', // tilde
            '\u{0304}' => '\u{00AF}', // macron
            '\u{0306}' => '\u{02D8}', // breve
            '\u{0307}' => '\u{02D9}', // dot above
            '\u{0308}' => '\u{00A8}', // diaeresis
            '\u{030C}' => '\u{02C7}', // caron
            // A vector's arrow is a real arrow, and this one also stretches.
            '\u{20D7}' => '\u{2192}',
            other => return other,
        };
        if usable(spacing) { spacing } else { ch }
    }

    /// A base with an accent above it.
    ///
    /// An accent is not a centred limit. The font supplies a **top-accent
    /// attachment point** for both the base and the accent, and the two are
    /// aligned — which is why a hat over a slanted `f` sits over its visual
    /// middle rather than over the middle of its advance width. Falling back to
    /// centring when the font has no opinion is correct, but doing it always
    /// would put every accent on an italic letter noticeably too far left.
    ///
    /// A wide accent — an arrow or a bar over several symbols — stretches to
    /// the base's width if the font offers a horizontal construction.
    fn accent(&self, base: &MathNode, accent: char, style: Style) -> MathBox {
        let c = self.math.constants();
        // Cramped: the accent is directly above, so a superscript inside the
        // base must not grow into it.
        let base_box = self.layout(base, style.radicand());

        let accent = self.accent_form(accent);

        // Stretch only over a compound base. TeX distinguishes `\hat` from
        // `\widehat` and leaves the choice to the author; the structural
        // version of that rule is that a hat on *one letter* is a plain accent
        // and a hat over an expression is a wide one.
        //
        // Stretching unconditionally looked reasonable and was not. This
        // font's circumflex variants run 305, 645, 769, ...; an `x` is 528
        // wide, so fitting the accent to it skips the natural 305 and lands on
        // 645 — more than double the size, for a base 73 units wider than the
        // accent. On the page it reads as a misprint.
        //
        // And what stretches is not always the mark that was written. A macron
        // is a fixed dash: this font offers no wider one, and a bar over `a b`
        // was that dash, alone, over the gap between the letters. The mark
        // that spans is the *overline*, U+0305, which is what TeX's `\overline`
        // is to its `\bar` -- the same structural rule, one letter or several.
        let compound = !matches!(untag(base), MathNode::Symbol { .. });
        let wide = |mark: char| self.stretch_horizontal(mark, base_box.width, style);
        let accent_box = compound
            .then(|| match accent {
                '\u{0304}' | '\u{00AF}' => wide(accent).or_else(|| wide('\u{0305}')),
                _ => wide(accent),
            })
            .flatten()
            .unwrap_or_else(|| self.symbol(accent, Class::Ord, style));

        // Align attachment points, or centres when the font has no opinion.
        //
        // Asked of the glyph that was *drawn*, not of the character that was
        // written. An author's `f` is set as U+1D453, the mathematical italic,
        // whose attachment point is 464 units along where the upright letter's
        // is 264 -- so asking about the character put a hat a fifth of an em
        // left of the stem it belonged to, over the one letter slanted enough
        // for this rule to matter.
        //
        // An accent with no attachment point is centred by its *ink*, not its
        // advance: a combining mark has no advance to halve, and a stretched
        // one need not be drawn from its origin.
        let attachment = |box_: &MathBox| -> Option<f64> {
            sole_glyph(box_)
                .and_then(|g| self.math.top_accent_attachment(g))
                .map(|v| self.units(v, style))
        };
        let span = self.ink_span(&accent_box, style);
        let accent_at = attachment(&accent_box)
            .or(span.map(|(from, to)| (from + to) / 2.0))
            .unwrap_or(accent_box.width / 2.0);
        let dx = attachment(&base_box).unwrap_or(base_box.width / 2.0) - accent_at;

        // Where the accent's ink goes: on the base's ink, or at the font's
        // `accentBaseHeight` when the base is too short to reach it. That
        // constant exists precisely so accents line up across `x`, `a` and `o`
        // instead of following each letter's own height.
        //
        // `descent` is no use here. It is clamped at zero, and an accent glyph
        // is drawn *entirely above* its own baseline -- so a macron reports a
        // descent of nothing, and resting "the accent's bottom on the base's
        // top" put its baseline there instead, leaving the bar floating half an
        // em clear of the `x` it belonged to. Found by looking at a rendered
        // slide; no test could see it, because every test asked the box and the
        // box was self-consistently wrong.
        //
        // And the accent keeps the clearance its designer drew. An accent glyph
        // is drawn where it belongs over a base exactly `accentBaseHeight`
        // tall: this font's macron begins 589 units up against a base height of
        // 450, and those 139 units *are* the gap. Resting the ink on the base
        // threw them away, and a bar over an `x` became a thickening of its top
        // edge that nobody past the front row could see. So a taller base lifts
        // the accent by what it exceeds that height by, which is TeX's rule,
        // and a short one leaves it alone. A glyph that was never an accent --
        // the arrow a vector takes -- has no such clearance to keep, and rests
        // on the base as before.
        let accent_base = self.units(c.accent_base_height, style);
        let base_height = base_box.ascent.max(accent_base);
        let ink = self.ink_bottom(&accent_box, style);
        let clearance = (ink - accent_base).max(0.0);
        let dy = ink - base_height - clearance;

        // An accent adds height and no width: what follows a hatted letter
        // follows the letter. The accent's own advance is a text-setting
        // number, and over a slanted base -- where the attachment point is far
        // along -- letting it count pushed the next thing a fifth of an em away.
        //
        // Except where its ink would otherwise start left of the box: a hat
        // wider than the `i` under it must not be drawn over what came before.
        let left = (dx + span.map_or(0.0, |(from, _)| from)).min(0.0);
        let width = base_box.width - left;
        let children = vec![
            Placed { dx: -left, dy: 0.0, box_: base_box.clone() },
            Placed { dx: dx - left, dy, box_: accent_box.clone() },
        ];

        MathBox {
            width,
            ascent: (accent_box.ascent - dy).max(base_box.ascent),
            descent: base_box.descent,
            italic: base_box.italic,
            class: base_box.class,
            name: None,
            content: Content::Row(children),
        }
    }

    /// How far above its own baseline a box's ink starts.
    ///
    /// Positive for anything drawn clear of the baseline, which every accent
    /// glyph is. [`MathBox::descent`] cannot answer this: it is clamped at
    /// zero, so a glyph with no ink below the baseline and a glyph resting
    /// exactly on it are indistinguishable there.
    ///
    /// Read from the outline rather than from the box because that is the only
    /// place the answer exists. A stretched accent is usually a single wider
    /// glyph, so this is the same measurement; an assembled one is a row, and
    /// the lowest of its parts is where its ink begins.
    fn ink_bottom(&self, box_: &MathBox, style: Style) -> f64 {
        match &box_.content {
            Content::Glyph { glyph, .. } => self
                .font
                .outline(*glyph)
                .map(|path| path.tight_bounds(Transform::IDENTITY, BOUNDS_TOLERANCE))
                .filter(|bounds| !bounds.is_empty())
                .map_or(0.0, |bounds| self.units(-bounds.max.y.to_pt(), style)),
            Content::Row(children) | Content::Assembly(children) if !children.is_empty() => {
                children
                    .iter()
                    .map(|child| self.ink_bottom(&child.box_, style) - child.dy)
                    .fold(f64::INFINITY, f64::min)
            }
            _ => -box_.descent,
        }
    }

    /// Where a box's ink starts and ends, from its own left edge.
    ///
    /// Not `0` and `width`: a combining mark is drawn wholly to the left of
    /// its origin and advances nothing.
    fn ink_span(&self, box_: &MathBox, style: Style) -> Option<(f64, f64)> {
        match &box_.content {
            Content::Glyph { glyph, .. } => self
                .font
                .outline(*glyph)
                .map(|path| path.tight_bounds(Transform::IDENTITY, BOUNDS_TOLERANCE))
                .filter(|bounds| !bounds.is_empty())
                .map(|b| (self.units(b.min.x.to_pt(), style), self.units(b.max.x.to_pt(), style))),
            Content::Row(children) | Content::Assembly(children) => children
                .iter()
                .filter_map(|child| {
                    let (from, to) = self.ink_span(&child.box_, style)?;
                    Some((from + child.dx, to + child.dx))
                })
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))),
            _ => None,
        }
    }

    /// The rightmost ink of a box between two heights above its baseline.
    ///
    /// From the box's own left edge, and `None` where it has no ink in that
    /// band at all. Read from the outline for [`Self::ink_bottom`]'s reason:
    /// a box knows its advance and its extent, and a parenthesis's advance
    /// says nothing about where its tip is.
    fn ink_right_between(&self, box_: &MathBox, low: f64, high: f64, style: Style) -> Option<f64> {
        let further = |a: Option<f64>, b: f64| Some(a.map_or(b, |a| a.max(b)));
        match &box_.content {
            Content::Glyph { glyph, .. } => {
                let path = self.font.outline(*glyph)?;
                let mut right = None;
                for contour in path.flatten(Transform::IDENTITY, BOUNDS_TOLERANCE) {
                    let at = |i: usize| {
                        let [x, y] = contour.points[i % contour.points.len()];
                        // Outlines are y-down; heights here are up.
                        (self.units(x, style), self.units(-y, style))
                    };
                    for i in 0..contour.points.len() {
                        let (a, b) = (at(i), at(i + 1));
                        let (lower, upper) = if a.1 <= b.1 { (a, b) } else { (b, a) };
                        if upper.1 < low || lower.1 > high {
                            continue;
                        }
                        // The part of the edge inside the band: a straight
                        // line's furthest point is one of its ends.
                        let x_at = |height: f64| {
                            let rise = upper.1 - lower.1;
                            if rise <= 0.0 {
                                lower.0.max(upper.0)
                            } else {
                                lower.0 + (upper.0 - lower.0) * (height - lower.1) / rise
                            }
                        };
                        let ends = x_at(lower.1.max(low)).max(x_at(upper.1.min(high)));
                        right = further(right, ends);
                    }
                }
                right
            }
            Content::Row(children) | Content::Assembly(children) => {
                children.iter().fold(None, |right, child| {
                    // A child `dy` below this baseline sees the band `dy` higher.
                    match self.ink_right_between(
                        &child.box_,
                        low + child.dy,
                        high + child.dy,
                        style,
                    ) {
                        Some(x) => further(right, x + child.dx),
                        None => right,
                    }
                })
            }
            _ => None,
        }
    }

    /// How far scripts move in to meet a delimiter that grew, above and below.
    ///
    /// A script starts at its base's advance, and for a letter that is right:
    /// the advance *is* where the letter ends, plus the breath its designer
    /// gave it. A parenthesis is not built that way. Its side bearing grows
    /// with it -- 101 units on the plain glyph of this font, 277 on the
    /// largest drawn one -- and it is a curve, so where a superscript sits, at
    /// the top, the ink has already swung back toward the body by more the
    /// taller it is. The two add, and the exponent on a tall bracketed fraction
    /// stood visibly further from its bracket than the exponent on `(m - m_0)`
    /// beside it on the same line, which is how this was reported.
    ///
    /// So the gap is measured where the script is: from the delimiter's ink in
    /// the band at its top (and at its foot, for a subscript) to its advance,
    /// on the glyph as stretched and on the glyph as plain, and the script
    /// moves in by the difference. A delimiter that did not grow measures the
    /// same twice and moves nothing, so every `(x)^2` is where it was.
    fn delimiter_tuck(&self, base: &MathNode, base_box: &MathBox, style: Style) -> (f64, f64) {
        let MathNode::Delimited { right: Some(ch), .. } = untag(base) else { return (0.0, 0.0) };
        let Content::Row(children) = &base_box.content else { return (0.0, 0.0) };
        let Some(grown) = children.last().map(|placed| &placed.box_) else { return (0.0, 0.0) };
        let plain = self.symbol(*ch, Class::Ord, style);
        if grown.height() <= plain.height() + 1e-9 {
            return (0.0, 0.0);
        }
        // The band a script's near edge falls in: a superscript on a tall base
        // sits this far below its top, by the font's own constant.
        let band = self.units(self.math.constants().superscript_baseline_drop_max, style);
        let gap = |box_: &MathBox, low: f64, high: f64| {
            self.ink_right_between(box_, low, high, style).map(|ink| box_.width - ink)
        };
        let tuck = |grown: Option<f64>, plain: Option<f64>| match (grown, plain) {
            (Some(grown), Some(plain)) => (grown - plain).max(0.0),
            _ => 0.0,
        };
        (
            tuck(
                gap(grown, grown.ascent - band, grown.ascent),
                gap(&plain, plain.ascent - band, plain.ascent),
            ),
            tuck(
                gap(grown, -grown.descent, band - grown.descent),
                gap(&plain, -plain.descent, band - plain.descent),
            ),
        )
    }

    /// A grid of cells.
    ///
    /// Columns are as wide as their widest cell and rows as tall as their
    /// tallest, with every cell centred in its column. The whole grid is then
    /// centred on the **maths axis**, so a matrix beside an equals sign sits
    /// level with it.
    ///
    /// # Where the gaps come from
    ///
    /// Row spacing uses the font's `mathLeading`, which is exactly what it is
    /// for. Column spacing has **no MATH-table constant** — the table describes
    /// symbols, not arrays — so it is half an em, TeX's `\arraycolsep` at its
    /// default. That is the one measurement in this engine not taken from the
    /// font, and it is called out rather than buried.
    fn matrix(&self, rows: &[Vec<MathNode>], style: Style) -> MathBox {
        if rows.is_empty() {
            return MathBox::space(0.0);
        }
        let c = self.math.constants();
        let em = self.em(style);
        let row_gap = self.units(c.math_leading, style);
        let col_gap = em / 2.0;

        // Cells are set one level down, as TeX does: a matrix of fractions at
        // display size would be enormous.
        let inner = Style::new(style.level.fraction_part(), style.cramped);
        let laid: Vec<Vec<MathBox>> =
            rows.iter().map(|r| r.iter().map(|cell| self.layout(cell, inner)).collect()).collect();

        let columns = laid.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return MathBox::space(0.0);
        }
        let mut col_width = vec![0.0f64; columns];
        for row in &laid {
            for (j, cell) in row.iter().enumerate() {
                col_width[j] = col_width[j].max(cell.width);
            }
        }
        let row_ascent: Vec<f64> =
            laid.iter().map(|r| r.iter().map(|c| c.ascent).fold(0.0, f64::max)).collect();
        let row_descent: Vec<f64> =
            laid.iter().map(|r| r.iter().map(|c| c.descent).fold(0.0, f64::max)).collect();

        let width: f64 = col_width.iter().sum::<f64>() + col_gap * (columns as f64 - 1.0);
        let height: f64 = row_ascent.iter().sum::<f64>()
            + row_descent.iter().sum::<f64>()
            + row_gap * (laid.len() as f64 - 1.0);

        // Centre the block on the axis rather than on the baseline.
        let axis = self.units(c.axis_height, style);
        let top = -(height / 2.0 + axis);

        let mut children = Vec::new();
        let mut y = top;
        for (i, row) in laid.iter().enumerate() {
            y += row_ascent[i];
            let mut x = 0.0;
            for (j, cell) in row.iter().enumerate() {
                children.push(Placed {
                    dx: x + (col_width[j] - cell.width) / 2.0,
                    dy: y,
                    box_: cell.clone(),
                });
                x += col_width[j] + col_gap;
            }
            y += row_descent[i] + row_gap;
        }

        MathBox {
            width,
            ascent: -top,
            descent: height + top,
            italic: 0.0,
            class: Class::Inner,
            name: None,
            content: Content::Row(children),
        }
    }

    /// A base with material centred above and/or below it.
    ///
    /// Two constructs share this geometry: a displayed operator's limits, and
    /// an over- or underbrace. They differ in one respect the font itself
    /// decides — whether the material *stretches* to the base's width. A brace
    /// does; a summation's bound does not.
    ///
    /// That difference also selects which constants apply. A stretched glyph
    /// uses the stretch-stack measurements; an ordinary limit uses the limit
    /// measurements. The font carries both for exactly this reason.
    fn limits(
        &self,
        base: &MathNode,
        under: Option<&MathNode>,
        over: Option<&MathNode>,
        style: Style,
    ) -> MathBox {
        let c = self.math.constants();
        let base_box = self.layout(base, style);

        // A limit is set smaller, except a stretchy brace, which is a glyph
        // rather than an expression and keeps the surrounding size.
        let script = style.superscript();

        // Lays out one piece, stretching it if the font says it stretches.
        let build = |node: &MathNode, cramp: bool| -> (MathBox, bool) {
            if let MathNode::Symbol { ch, .. } = node
                && let Some(stretched) = self.stretch_horizontal(*ch, base_box.width, style)
            {
                return (stretched, true);
            }
            let s = if cramp { script.cramp() } else { script };
            (self.layout(node, s), false)
        };

        // Both pieces and both clearances are worked out before either is
        // placed, because when a base carries limits on *both* sides the two
        // are not independent -- see the balancing below.
        let above = over.map(|node| {
            let (piece, stretched) = build(node, true);
            let (gap, rise) = if stretched {
                (self.units(c.stretch_stack_gap_above_min, style), 0.0)
            } else {
                (
                    self.units(c.upper_limit_gap_min, style),
                    self.units(c.upper_limit_baseline_rise_min, style),
                )
            };
            // Its bottom must clear the base's top by the gap, and its baseline
            // must rise by at least the font's minimum. Whichever binds, the
            // *clearance* -- the ink-to-ink space this leaves -- is what the
            // reader sees, so that is what is carried forward.
            //
            // The rise is from the base's *top* to the limit's *baseline*, so
            // what it leaves between the inks is itself less the limit's
            // depth. See the lower limit, where getting this wrong showed.
            let clearance = gap.max(rise - piece.descent);
            (piece, clearance, stretched)
        });

        let below = under.map(|node| {
            let (piece, stretched) = build(node, false);
            let (gap, drop) = if stretched {
                (self.units(c.stretch_stack_gap_below_min, style), 0.0)
            } else {
                (
                    self.units(c.lower_limit_gap_min, style),
                    self.units(c.lower_limit_baseline_drop_min, style),
                )
            };
            // The drop is from the base's *bottom* to the limit's *baseline*:
            // 600 units in this font, most of which the limit's own height
            // takes up. It was read as a distance from the base's baseline to
            // the limit's *top*, which is the same number meaning something
            // else, and is right only by accident for a base as deep as a
            // displayed sigma. Under `lim` and `max`, which stand on the
            // baseline, it put the limit six tenths of an em down with nothing
            // in between -- reported from a proof sheet, where they sat beside
            // a sum whose limit was at the proper distance.
            let clearance = gap.max(drop - piece.ascent);
            (piece, clearance, stretched)
        });

        // A base with limits on both sides is read as one object, and an object
        // whose halves sit at different distances looks broken rather than
        // deliberate. The font's two minimums are not equal -- NewCM asks 200
        // units above and 167 below -- and where the base is short, the
        // baseline floors pull the two further apart still.
        //
        // So when both are present and neither is a stretched brace, the
        // tighter side is opened until it matches the looser. Only ever opened:
        // every font minimum is a *minimum*, and closing a gap to reach
        // symmetry would break the one rule this module has.
        //
        // Not applied to a brace, whose material is a glyph drawn to sit at the
        // distance the font drew it at, and which in any case is almost never
        // paired with a limit on the other side.
        let (above, below) = match (above, below) {
            (Some((a, ca, false)), Some((b, cb, false))) => {
                let both = ca.max(cb);
                (Some((a, both, false)), Some((b, both, false)))
            }
            pair => pair,
        };

        let mut children = vec![Placed { dx: 0.0, dy: 0.0, box_: base_box.clone() }];
        let mut width = base_box.width;
        let mut ascent = base_box.ascent;
        let mut descent = base_box.descent;

        if let Some((piece, clearance, _)) = above {
            let shift = base_box.ascent + clearance + piece.descent;
            ascent = ascent.max(shift + piece.ascent);
            width = width.max(piece.width);
            children.push(Placed { dx: 0.0, dy: -shift, box_: piece });
        }

        if let Some((piece, clearance, _)) = below {
            let shift = base_box.descent + clearance + piece.ascent;
            descent = descent.max(shift + piece.descent);
            width = width.max(piece.width);
            children.push(Placed { dx: 0.0, dy: shift, box_: piece });
        }

        // Centre everything on the widest piece. Doing this afterwards, rather
        // than guessing the width up front, is what lets a stretched brace be
        // wider than its base without the base drifting off-centre.
        for child in &mut children {
            child.dx += (width - child.box_.width) / 2.0;
        }

        MathBox {
            width,
            ascent,
            descent,
            italic: 0.0,
            class: base_box.class,
            name: None,
            content: Content::Row(children),
        }
    }

    /// Builds a glyph stretched vertically to at least `target` points.
    ///
    /// The font decides how. Below its largest pre-drawn variant it hands back
    /// one glyph; above that it hands back a recipe, and the pieces are stacked
    /// with the overlaps the font specifies. Scaling the glyph instead would
    /// thicken its strokes with its height, which is why §7 needs this at all.
    ///
    /// The returned box spans from its baseline *upward*: `ascent` is the whole
    /// extent and `descent` is zero. Callers reposition it — a delimiter centres
    /// on the maths axis, a radical sits on the radicand's bottom.
    fn stretch_vertical(&self, ch: char, target: f64, style: Style) -> MathBox {
        let plain = self.symbol(ch, Class::Ord, style);
        let Some(glyph) = self.font.glyph(ch) else { return plain };
        let Some(construction) = self.math.vertical(glyph) else { return plain };

        // The font speaks in font units.
        let upem = f64::from(self.font.units_per_em().max(1));
        let em = self.em(style);
        let target_units = (target / em * upem).clamp(0.0, f64::from(u16::MAX)) as u16;

        if let Some(variant) = construction.best_fit(target_units) {
            // A pre-drawn variant is an *ordinary glyph*: its origin is the
            // baseline, and a parenthesis descends below it. Assembly parts are
            // not -- their boxes run from -height to 0, so their origin is their
            // foot. Returning both shapes unchanged made a radical's bar float
            // clear of its sign, because the caller cannot tell which it got.
            //
            // So normalise to the assembly's convention: shift the glyph up by
            // its own descent, so this box's baseline is the glyph's foot.
            let glyph = self.symbol_glyph(variant.glyph, style);
            let height = glyph.height();
            let lift = glyph.descent;
            return MathBox {
                width: glyph.width,
                ascent: height,
                descent: 0.0,
                italic: glyph.italic,
                class: Class::Ord,
                name: None,
                content: Content::Row(vec![Placed { dx: 0.0, dy: -lift, box_: glyph }]),
            };
        }

        let overlap = self.math.min_connector_overlap();
        let Some(parts) = construction.assemble(target_units, overlap) else {
            // As above: prefer the largest pre-drawn size over the natural one.
            return match construction.largest() {
                Some(v) => self.symbol_glyph(v.glyph, style),
                None => plain,
            };
        };
        let recipe: Vec<_> = construction.parts().collect();
        let extent = stage_text::math::placed_extent(&parts, &recipe);

        let mut children = Vec::with_capacity(parts.len());
        let mut width = 0.0f64;
        for part in &parts {
            let piece = self.symbol_glyph(part.glyph, style);
            width = width.max(piece.width);
            // Parts run bottom to top and each sits on its own bottom, so an
            // offset of `o` from the assembly's foot is `o` above the baseline.
            children.push(Placed {
                dx: 0.0,
                dy: -self.units(part.offset.min(u32::from(u16::MAX)) as u16, style),
                box_: piece,
            });
        }

        MathBox {
            width,
            ascent: self.units(extent.min(u32::from(u16::MAX)) as u16, style),
            descent: 0.0,
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content: Content::Assembly(children),
        }
    }

    /// A box for a glyph already resolved, skipping the character lookup.
    fn symbol_glyph(&self, glyph: GlyphId, style: Style) -> MathBox {
        let size = self.em(style);
        let advance = self.units(self.font.advance(glyph).unwrap_or(0), style);
        let (ascent, descent) = match self.font.outline(glyph) {
            Some(path) => {
                let b = path.tight_bounds(Transform::IDENTITY, BOUNDS_TOLERANCE);
                if b.is_empty() {
                    (0.0, 0.0)
                } else {
                    (
                        self.units(-b.min.y.to_pt(), style).max(0.0),
                        self.units(b.max.y.to_pt(), style).max(0.0),
                    )
                }
            }
            None => (0.0, 0.0),
        };
        MathBox {
            width: advance,
            ascent,
            descent,
            italic: self.units(self.math.italic_correction(glyph), style),
            class: Class::Ord,
            name: None,
            content: Content::Glyph { glyph, size },
        }
    }

    /// A square root or nth root.
    ///
    /// The radical sign stretches to span the radicand plus the gap above it
    /// and the rule's own thickness; the horizontal bar is a separate rule
    /// running from the sign's right edge across the radicand. Fonts draw only
    /// the hook, never the bar, because the bar's length depends on what is
    /// under it.
    fn radical(&self, radicand: &MathNode, index: Option<&MathNode>, style: Style) -> MathBox {
        let c = self.math.constants();
        // Cramped: the bar is directly above, so a superscript inside must not
        // grow into it.
        let inner = self.layout(radicand, style.radicand());

        let thickness = self.units(c.radical_rule_thickness, style);
        let gap = if style.level.is_display() {
            self.units(c.radical_display_style_vertical_gap, style)
        } else {
            self.units(c.radical_vertical_gap, style)
        };
        let extra = self.units(c.radical_extra_ascender, style);

        // The sign must cover the radicand, the gap and the rule.
        let span = inner.height() + gap + thickness;
        let sign = self.stretch_vertical('\u{221A}', span, style);

        // Sit the sign on the radicand's bottom, so it encloses rather than
        // floats -- and when it is taller than what it has to cover, share the
        // excess between the two ends. A font's radicals come in steps, and
        // the smallest in this one is a full em: over an `x`, which needs six
        // tenths, the whole of the difference used to go above the letter and
        // left the bar more than half an em clear of it. TeX's rule (Appendix
        // G, 11) is to halve it: the bar comes down by half the excess and the
        // sign's foot goes below the radicand's by the other half. A sign that
        // fits exactly, as a stretched one does, has no excess and is where it
        // was.
        let excess = (sign.ascent - span).max(0.0);
        let sign_bottom = inner.descent + excess / 2.0;
        let bar_y = sign_bottom - sign.ascent + thickness / 2.0;

        let mut children = vec![Placed { dx: 0.0, dy: sign_bottom, box_: sign.clone() }];
        let mut x = sign.width;

        // The nth root's index sits in the sign's crook.
        if let Some(index) = index {
            let idx = self.layout(index, style.degree());
            let before = self.units(c.radical_kern_before_degree, style);
            let after = self.units(c.radical_kern_after_degree, style);
            // A percentage of the sign's height, measured from its foot.
            let raise = f64::from(c.radical_degree_bottom_raise_percent.clamp(0, 100)) / 100.0;
            let dy = sign_bottom - sign.ascent * raise;
            children.insert(0, Placed { dx: before.max(0.0), dy, box_: idx.clone() });
            // The index is placed before the sign, so everything after it
            // shifts right. `after` is normally negative, tucking the sign in.
            let shift = (before.max(0.0) + idx.width + after).max(0.0);
            for child in &mut children[1..] {
                child.dx += shift;
            }
            x += shift;
        }

        children.push(Placed { dx: x, dy: 0.0, box_: inner.clone() });
        children.push(Placed {
            dx: x,
            dy: bar_y,
            box_: MathBox {
                width: inner.width,
                ascent: thickness / 2.0,
                descent: thickness / 2.0,
                italic: 0.0,
                class: Class::Ord,
                name: None,
                content: Content::Rule,
            },
        });

        MathBox {
            width: x + inner.width,
            ascent: (sign.ascent - sign_bottom).max(inner.ascent) + extra,
            descent: sign_bottom.max(inner.descent),
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content: Content::Row(children),
        }
    }

    /// Content between delimiters that stretch to fit it.
    ///
    /// Delimiters centre on the **maths axis**, not on the baseline — the axis
    /// is the line a fraction bar and a minus sign sit on, and a parenthesis
    /// that ignored it would look tipped in any formula with a fraction in it.
    fn delimited(
        &self,
        left: Option<char>,
        body: &MathNode,
        right: Option<char>,
        size: Option<f64>,
        style: Style,
    ) -> MathBox {
        let c = self.math.constants();
        let inner = self.layout(body, style);
        let axis = self.units(c.axis_height, style);

        // How far the content reaches from the axis, in the worse direction.
        // Doubling that keeps the delimiter symmetric about the axis, which is
        // what makes a pair look level.
        let reach = (inner.ascent - axis).max(inner.descent + axis);
        let target = match size {
            // A stated height wins outright. It is measured in ems so that it
            // follows the size in force, which is what an author who writes
            // `500%` means by it.
            Some(multiple) => self.em(style) * multiple,
            // `DelimitedSubFormulaMinHeight` is the height at which the font
            // says a delimited expression counts as a *subformula* and its
            // delimiters should grow. Below it they do not: `f(x)` takes plain
            // parentheses, and only something as tall as a fraction gets the
            // large ones. Reading the constant the other way round -- as a
            // floor to stretch up to -- put outsized parentheses around every
            // `(x)` in the reference deck.
            None => {
                let wanted = 2.0 * reach;
                if wanted < self.units(c.delimited_sub_formula_min_height, style) {
                    0.0
                } else {
                    wanted
                }
            }
        };

        let mut children = Vec::with_capacity(3);
        let mut x = 0.0f64;
        let mut ascent = inner.ascent;
        let mut descent = inner.descent;

        let place_delimiter = |ch: Option<char>,
                               x: &mut f64,
                               ascent: &mut f64,
                               descent: &mut f64,
                               children: &mut Vec<Placed>| {
            let Some(ch) = ch else { return };
            let d = self.stretch_vertical(ch, target, style);
            // Centre its extent on the axis: its foot goes below the baseline
            // by half its height minus the axis.
            let foot = d.ascent / 2.0 - axis;
            *ascent = ascent.max(d.ascent - foot);
            *descent = descent.max(foot);
            let width = d.width;
            children.push(Placed { dx: *x, dy: foot, box_: d });
            *x += width;
        };

        place_delimiter(left, &mut x, &mut ascent, &mut descent, &mut children);
        let body_x = x;
        x += inner.width;
        // A closing delimiter clears the overhang of a slanted letter before
        // it, as anything following one in a row does (`row`).
        if right.is_some() && inner.class != Class::Op {
            x += inner.italic;
        }
        children.push(Placed { dx: body_x, dy: 0.0, box_: inner });
        place_delimiter(right, &mut x, &mut ascent, &mut descent, &mut children);

        MathBox {
            width: x,
            ascent,
            descent,
            italic: 0.0,
            class: Class::Inner,
            name: None,
            content: Content::Row(children),
        }
    }

    /// A single glyph.
    /// Maps a character into a mathematical alphabet, if the font has it.
    ///
    /// Falls back to the character as written when the font does not cover the
    /// mapped one. An italic variable is the convention, but a missing glyph is
    /// a *vanished* variable — `symbol` gives an uncovered character no width —
    /// and an upright `x` is a far better failure than no `x` at all.
    fn variant_char(&self, ch: char, variant: Variant) -> char {
        let mapped = variant::map(ch, variant);
        if mapped != ch && self.font.glyph(mapped).is_none() { ch } else { mapped }
    }

    /// The glyph a large operator is drawn with, which in display style is a
    /// bigger one.
    ///
    /// A summation set at the size of the letters beside it is *wrong*, not
    /// merely small: a displayed sigma is supposed to dominate its limits and
    /// stand as tall as the expression it governs, and one that does not makes
    /// a geometric series look like a typing accident next to its own
    /// fraction. Every maths font draws at least two sizes of every large
    /// operator for exactly this reason, and reaching for the second is what
    /// `DisplayOperatorMinHeight` is for -- it is the font saying "in display
    /// style, no smaller than this".
    ///
    /// So the choice is the font's, twice over: the font decides the threshold
    /// and the font decides which of its variants clears it. Nothing here has
    /// a size in it.
    ///
    /// Three things it deliberately does not do:
    ///
    /// - **It does not scale.** Enlarging the outline would thicken every
    ///   stroke with it, which is the same argument [`Context::stretch_vertical`]
    ///   makes and the reason §7 wants real font machinery rather than a
    ///   transform.
    /// - **It does not assemble.** A delimiter grows without limit because it
    ///   has to reach around whatever it is given; an operator has one
    ///   ordinary size and one display size, and a sigma built out of stacked
    ///   pieces is not a thing any font intends. Past the largest pre-drawn
    ///   variant, that variant is the answer.
    /// - **It does not re-centre.** A display variant is drawn on the baseline
    ///   with its ink already balanced about the maths axis -- measured, not
    ///   assumed: NewCM's display sigma runs 19pt up and 9pt down at a 20pt em,
    ///   whose midpoint is the 5pt axis exactly. Shifting it would move it off
    ///   the line its own designer put it on.
    ///
    /// Self-limiting in both directions. A font with no variants, a character
    /// with no vertical construction, an operator already tall enough, or any
    /// style but display: the glyph comes back unchanged.
    fn display_variant(&self, glyph: GlyphId, class: Class, style: Style) -> GlyphId {
        if class != Class::Op || !style.level.is_display() {
            return glyph;
        }
        let Some(construction) = self.math.vertical(glyph) else { return glyph };
        let target = self.math.constants().display_operator_min_height;
        construction
            .best_fit(target)
            .or_else(|| construction.largest())
            .map_or(glyph, |variant| variant.glyph)
    }

    /// Quoted prose in the text's font: its characters side by side at their
    /// advances, one ordinary atom. Not shaped -- no kerning or ligatures --
    /// because an equation's words are a few letters long and a shaper would
    /// be a second text engine inside the first; the outlines and advances are
    /// the font's own.
    fn prose(&self, text: &str, font: &Font<'_>, style: Style) -> MathBox {
        let size = self.em(style);
        let per_unit = size / f64::from(font.units_per_em().max(1));
        let (mut x, mut ascent, mut descent) = (0.0f64, 0.0f64, 0.0f64);
        let mut children = Vec::new();
        for ch in text.chars() {
            let Some(glyph) = font.glyph(ch) else {
                let mut missing = self.missing.borrow_mut();
                if !missing.contains(&ch) {
                    missing.push(ch);
                }
                continue;
            };
            let width = f64::from(font.advance(glyph).unwrap_or(0)) * per_unit;
            let (up, down) = match font.outline(glyph) {
                Some(path) => {
                    let b = path.tight_bounds(Transform::IDENTITY, BOUNDS_TOLERANCE);
                    if b.is_empty() {
                        (0.0, 0.0)
                    } else {
                        (
                            (-b.min.y.to_pt() * per_unit).max(0.0),
                            (b.max.y.to_pt() * per_unit).max(0.0),
                        )
                    }
                }
                None => (0.0, 0.0),
            };
            ascent = ascent.max(up);
            descent = descent.max(down);
            children.push(Placed {
                dx: x,
                dy: 0.0,
                box_: MathBox {
                    width,
                    ascent: up,
                    descent: down,
                    italic: 0.0,
                    class: Class::Ord,
                    name: None,
                    content: Content::Prose { glyph, size, ch },
                },
            });
            x += width;
        }
        MathBox {
            width: x,
            ascent,
            descent,
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content: Content::Row(children),
        }
    }

    fn symbol(&self, ch: char, class: Class, style: Style) -> MathBox {
        let Some(glyph) = self.font.glyph(ch) else {
            // It occupies no space rather than a guessed width, so the gap in
            // the output is honest — and it is recorded, so the gap is not
            // *silent*. This used to say the text layer reported it, which was
            // never true: mathematics is laid out here and never passes through
            // `shape_in`, so an equation could lose a variable with nothing said
            // anywhere (§34).
            let mut missing = self.missing.borrow_mut();
            if !missing.contains(&ch) {
                missing.push(ch);
            }
            return MathBox { class, ..MathBox::space(0.0) };
        };
        // A large operator is drawn from a bigger glyph in display style, which
        // is the only place in this function where the *style* chooses a glyph
        // rather than a size.
        let glyph = self.display_variant(glyph, class, style);
        let size = self.em(style);
        let advance = self.units(self.font.advance(glyph).unwrap_or(0), style);

        // Extents come from the outline, not from the font's global ascent:
        // stacking a fraction needs to know how tall *this* glyph is.
        let (ascent, descent) = match self.font.outline(glyph) {
            Some(path) => {
                let b = path.tight_bounds(Transform::IDENTITY, BOUNDS_TOLERANCE);
                if b.is_empty() {
                    (0.0, 0.0)
                } else {
                    // Outlines are y-down, so above the baseline is negative.
                    (
                        self.units(-b.min.y.to_pt(), style).max(0.0),
                        self.units(b.max.y.to_pt(), style).max(0.0),
                    )
                }
            }
            None => (0.0, 0.0),
        };

        MathBox {
            width: advance,
            ascent,
            descent,
            italic: self.units(self.math.italic_correction(glyph), style),
            class,
            name: None,
            content: Content::Glyph { glyph, size },
        }
    }

    /// A horizontal sequence, spaced by class.
    fn row(&self, nodes: &[MathNode], style: Style) -> MathBox {
        // Classes first, so a leading minus becomes a sign before any space is
        // measured.
        let mut classes: Vec<Class> = nodes.iter().map(MathNode::class).collect();
        resolve_binary(&mut classes);

        let em = self.em(style);
        let mut placed: Vec<Placed> = Vec::with_capacity(nodes.len());
        let mut x = 0.0f64;
        let mut ascent = 0.0f64;
        let mut descent = 0.0f64;
        let mut previous: Option<Class> = None;
        let mut italic = 0.0;
        // The overhang still owed by what came before. A slanted letter leans
        // past its advance, so whatever follows it upright -- a closing
        // bracket, a bar, the next letter -- was set against the lean: the top
        // of `Y` ran into the `)` of `F(Y)` and the `|` of `Y|X`, and `X` sat
        // closer to its `)` than to its `(`. TeX adds the italic correction
        // after every letter that has no subscript (Appendix G, rule 17), and
        // so does this. Scripts are inside the child already: a subscript
        // alone leaves the box with no correction, as it should, and a
        // superscript has cleared the lean itself.
        let mut lean = 0.0;

        for (index, (node, &class)) in nodes.iter().zip(&classes).enumerate() {
            if let Some(prev) = previous {
                let mut space = spacing(prev, class);
                // A unit stands off its number: `100 "nT"`.
                if index > 0 && is_number(&nodes[index - 1]) && is_words(node) {
                    space = crate::Space::Thin;
                }
                x += space.points(style, em);
            }
            x += lean;
            let mut child = self.layout(node, style);
            // The resolved class overrides what the node reported: `-x` needs
            // the minus to space as ordinary even though it is a Bin node.
            child.class = class;
            ascent = ascent.max(child.ascent);
            descent = descent.max(child.descent);
            italic = child.italic;
            // A large operator states its correction the other way round (its
            // advance already reaches the top of the sign: `scripts`), so it
            // owes nothing to what follows.
            lean = if class == Class::Op { 0.0 } else { child.italic };
            x += child.width;
            let width = child.width;
            placed.push(Placed { dx: x - width, dy: 0.0, box_: child });
            previous = Some(class);
        }

        MathBox {
            width: x,
            ascent,
            descent,
            // A row's italic correction is its last child's: that is the edge a
            // following superscript has to clear.
            italic,
            class: if nodes.len() == 1 { classes[0] } else { Class::Inner },
            name: None,
            content: Content::Row(placed),
        }
    }

    /// A fraction.
    ///
    /// The constraint solved here is that the numerator's bottom must clear the
    /// bar by at least the font's minimum gap, and likewise the denominator's
    /// top. The font's nominal shifts are a starting point; where a tall
    /// numerator would collide, the shift grows.
    fn fraction(
        &self,
        numerator: &MathNode,
        denominator: &MathNode,
        bar: bool,
        style: Style,
    ) -> MathBox {
        let c = self.math.constants();
        let display = style.level.is_display();

        let num = self.layout(numerator, style.numerator());
        let den = self.layout(denominator, style.denominator());

        let axis = self.units(c.axis_height, style);
        let thickness = if bar { self.units(c.fraction_rule_thickness, style) } else { 0.0 };
        let half = thickness / 2.0;

        let (mut shift_up, mut shift_down, gap_num, gap_den) = if display {
            (
                self.units(c.fraction_numerator_display_style_shift_up, style),
                self.units(c.fraction_denominator_display_style_shift_down, style),
                self.units(c.fraction_num_display_style_gap_min, style),
                self.units(c.fraction_denom_display_style_gap_min, style),
            )
        } else {
            (
                self.units(c.fraction_numerator_shift_up, style),
                self.units(c.fraction_denominator_shift_down, style),
                self.units(c.fraction_numerator_gap_min, style),
                self.units(c.fraction_denominator_gap_min, style),
            )
        };

        // The numerator's baseline sits `shift_up` above ours, so its bottom is
        // at `shift_up - num.descent` above the baseline. That must clear the
        // top of the bar, which is `axis + half` above it.
        shift_up = shift_up.max(gap_num + num.descent + axis + half);
        // Mirror image below.
        shift_down = shift_down.max(gap_den + den.ascent - axis + half);

        let width = num.width.max(den.width);
        let content = Content::Row(vec![
            Placed { dx: (width - num.width) / 2.0, dy: -shift_up, box_: num.clone() },
            Placed { dx: (width - den.width) / 2.0, dy: shift_down, box_: den.clone() },
        ]);
        let mut children = match content {
            Content::Row(v) => v,
            _ => unreachable!("just constructed a row"),
        };
        if bar {
            children.push(Placed {
                dx: 0.0,
                dy: -axis,
                box_: MathBox {
                    width,
                    ascent: half,
                    descent: half,
                    italic: 0.0,
                    class: Class::Ord,
                    name: None,
                    content: Content::Rule,
                },
            });
        }

        MathBox {
            width,
            ascent: shift_up + num.ascent,
            descent: shift_down + den.descent,
            italic: 0.0,
            class: Class::Inner,
            name: None,
            content: Content::Row(children),
        }
    }

    /// A base with scripts.
    ///
    /// Both scripts start at the font's nominal shift and are pushed further
    /// out by three separate constraints: clearing the base, clearing the
    /// baseline by the font's minimum, and — when both are present — clearing
    /// each other.
    fn script(
        &self,
        base: &MathNode,
        sub: Option<&MathNode>,
        sup: Option<&MathNode>,
        style: Style,
    ) -> MathBox {
        // A large operator sets its scripts as *limits* in display style: a
        // displayed sum puts its bounds above and below the sigma, not beside
        // it. Integrals are the standing exception — their limits stay beside
        // even in display, because an integral sign is tall and slanted and
        // stacked limits read badly on it. TeX draws the same distinction and
        // defaults the same way.
        if style.level.is_display() && takes_limits(base) {
            return self.limits(base, sub, sup, style);
        }
        let c = self.math.constants();
        let base_box = self.layout(base, style);
        let mut children = vec![Placed { dx: 0.0, dy: 0.0, box_: base_box.clone() }];

        // How tall and deep the base is, *for the purpose of placing scripts*:
        // the base without whatever is drawn over it. An exponent is raised to
        // clear a tall base, and a hat made `f` taller, so the 2 of
        // `hat(f)^2` stood a quarter of an em above the 2 of `f^2` on the same
        // line -- the same letter, squared, at two heights. The accent says
        // something about the letter; the exponent says something about the
        // quantity, and where it goes is the letter's business.
        let (reach_up, reach_down) = {
            let mut bare = untag(base);
            let mut accented = false;
            while let MathNode::Accent { base: inner, .. } = bare {
                bare = untag(inner);
                accented = true;
            }
            if is_one_character(bare) && bare.class() != Class::Op {
                // Rule 18a of TeX's Appendix G: scripts on a letter or a
                // number go where the font says, whatever its shape, so the
                // indices of `x_i` and `p_i` are level and so are the squares
                // of `a^2 + b^2`. Only something built has to be cleared.
                (0.0, 0.0)
            } else if accented {
                let bare_box = self.layout(bare, style);
                (bare_box.ascent, bare_box.descent)
            } else {
                (base_box.ascent, base_box.descent)
            }
        };

        let sup_box = sup.map(|n| self.layout(n, style.superscript()));
        let sub_box = sub.map(|n| self.layout(n, style.subscript()));

        // Nominal shifts, then constraints.
        let mut sup_shift = if style.cramped {
            self.units(c.superscript_shift_up_cramped, style)
        } else {
            self.units(c.superscript_shift_up, style)
        };
        let mut sub_shift = self.units(c.subscript_shift_down, style);

        if let Some(s) = &sup_box {
            // Must clear the base's top, and must not dip below the font's
            // minimum height above the baseline.
            sup_shift = sup_shift
                .max(reach_up - self.units(c.superscript_baseline_drop_max, style))
                .max(self.units(c.superscript_bottom_min, style) + s.descent);
        }
        if let Some(s) = &sub_box {
            sub_shift = sub_shift
                .max(reach_down + self.units(c.subscript_baseline_drop_min, style))
                .max(s.ascent - self.units(c.subscript_top_max, style));
        }

        // With both present they must also clear each other, and the
        // superscript must not sit too high once a subscript is pulling the
        // pair down.
        if let (Some(sup_b), Some(sub_b)) = (&sup_box, &sub_box) {
            let gap_min = self.units(c.sub_superscript_gap_min, style);
            let gap = (sub_shift - sub_b.ascent) - (sup_b.descent - sup_shift);
            if gap < gap_min {
                // Push the subscript down by the shortfall, then raise the
                // superscript only if that alone leaves it too low. Moving the
                // subscript first keeps the superscript near the base, which is
                // what makes `x_i^2` read as attached rather than floating.
                sub_shift += gap_min - gap;
                let bottom_max = self.units(c.superscript_bottom_max_with_subscript, style);
                let top_of_sup = sup_shift - sup_b.descent;
                if top_of_sup < bottom_max {
                    sup_shift += bottom_max - top_of_sup;
                }
            }
        }

        // Scripts sit after the base. A superscript additionally clears the
        // base's italic overhang; a subscript deliberately does not, which is
        // why `\int_a^b` has its limits offset from each other.
        //
        // An operator's glyph states the same offset the other way round. A
        // letter's advance stops short of its overhang, so the correction is
        // added for the superscript. An integral's advance already *includes*
        // the top of the sign -- this font's displayed one is 999 wide with ink
        // to 943 -- and its correction, 459, is how far the bottom leans back
        // from there. Adding it to the superscript as well counted the lean
        // twice: the upper limit stood half an em clear of the sign and the
        // lower one was left under it, nowhere near the foot it belongs to. So
        // the superscript sits at the advance and the subscript tucks in by the
        // correction, and both are the same distance from the ink.
        let operator =
            base_box.class == Class::Op && matches!(untag(base), MathNode::Symbol { .. });
        let (sup_dx, sub_dx) = if operator {
            (base_box.width, (base_box.width - base_box.italic).max(0.0))
        } else {
            // And a delimiter that grew keeps the gap it had before it did.
            let (above, below) = self.delimiter_tuck(base, &base_box, style);
            (base_box.width + base_box.italic - above, base_box.width - below)
        };
        let mut width = base_box.width;
        let mut ascent = base_box.ascent;
        let mut descent = base_box.descent;

        // Where a script ends, for what follows it. TeX sets a script as a list
        // of its own (Appendix G): its last letter is a nucleus with no scripts,
        // so it carries its italic correction (rule 17), and every script is then
        // widened by \scriptspace (rule 18), which OpenType MATH states as
        // SpaceAfterScript. Without either, a slanted script letter leant into
        // whatever came next: the `Y` of `rho_Y` ran into the `]` of
        // `[rho_Y]`, the `X` of `rho_X` into a following `*`, and the `t` of
        // `Y_t` crowded its `)`. The base's own correction is still owed only to
        // a superscript, as above.
        let after = self.units(c.space_after_script, style);
        let reach = |s: &MathBox| {
            s.width + if s.class == Class::Op { 0.0 } else { s.italic.max(0.0) } + after
        };

        if let Some(s) = sup_box {
            let dx = sup_dx;
            ascent = ascent.max(sup_shift + s.ascent);
            width = width.max(dx + reach(&s));
            children.push(Placed { dx, dy: -sup_shift, box_: s });
        }
        if let Some(s) = sub_box {
            let dx = sub_dx;
            descent = descent.max(sub_shift + s.descent);
            width = width.max(dx + reach(&s));
            children.push(Placed { dx, dy: sub_shift, box_: s });
        }

        MathBox {
            width,
            ascent,
            descent,
            italic: 0.0,
            class: base_box.class,
            name: None,
            content: Content::Row(children),
        }
    }
}

/// Whether a base sets its scripts above and below in display style.
///
/// True for a large operator, false for an integral. U+222B to U+2233 is every
/// integral sign Unicode defines, which is why the test is a range rather than
/// a list.
fn takes_limits(base: &MathNode) -> bool {
    let node = untag(base);
    if node.class() != Class::Op {
        return false;
    }
    match node {
        MathNode::Symbol { ch, .. } => !('\u{222B}'..='\u{2233}').contains(ch),
        // A composite operator — a row of letters like `lim` — takes limits.
        _ => true,
    }
}

/// The glyph a box is, if it is exactly one.
///
/// Through any wrapping that only places it: a tagged symbol is a row of one.
fn sole_glyph(box_: &MathBox) -> Option<GlyphId> {
    match &box_.content {
        Content::Glyph { glyph, .. } => Some(*glyph),
        Content::Row(children) if children.len() == 1 => sole_glyph(&children[0].box_),
        _ => None,
    }
}

/// Looks through any number of `Tagged` wrappers.
///
/// A name is an annotation, so every structural decision must see the node it
/// wraps rather than the wrapper. Without this, tagging a symbol would make it
/// count as compound and change how an accent over it is set -- exactly the
/// "naming changes the geometry" trap the lowering tests guard against.
fn untag(node: &MathNode) -> &MathNode {
    let mut cursor = node;
    while let MathNode::Tagged { node, .. } = cursor {
        cursor = node;
    }
    cursor
}

/// Whether a node is a number: one or more digits, and a decimal point among
/// them.
fn is_number(node: &MathNode) -> bool {
    let digit = |node: &MathNode| matches!(node, MathNode::Symbol { ch, .. } if ch.is_ascii_digit() || *ch == '.');
    match untag(node) {
        MathNode::Row(nodes) => !nodes.is_empty() && nodes.iter().all(digit),
        node => digit(node),
    }
}

/// Whether a node is words: quoted text that does not begin with a space of
/// its own.
fn is_words(node: &MathNode) -> bool {
    match untag(node) {
        MathNode::Text(text) => text.chars().next().is_some_and(|ch| !ch.is_whitespace()),
        MathNode::Alphabet { node, .. } => is_words(node),
        _ => false,
    }
}

/// Whether a node is a letter, in whatever alphabet, or a number.
fn is_one_character(node: &MathNode) -> bool {
    match untag(node) {
        MathNode::Symbol { .. } => true,
        MathNode::Alphabet { node, .. } => is_one_character(node),
        node => is_number(node),
    }
}

/// Walks a laid-out box, calling `visit` with each drawable and its absolute
/// offset from the root's baseline origin.
///
/// Iterative rather than recursive: a deeply nested formula must not overflow
/// the stack mid-presentation, the same reason the scene graph's traversals are
/// iterative.
pub fn visit(root: &MathBox, mut visit: impl FnMut(f64, f64, &MathBox)) {
    let mut stack = vec![(0.0f64, 0.0f64, root)];
    while let Some((x, y, box_)) = stack.pop() {
        match &box_.content {
            Content::Row(children) | Content::Assembly(children) => {
                // Reversed, so popping yields source order — which is draw
                // order, and §12 requires it be deterministic.
                for child in children.iter().rev() {
                    stack.push((x + child.dx, y + child.dy, &child.box_));
                }
            }
            _ => visit(x, y, box_),
        }
    }
}
