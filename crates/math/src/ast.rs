//! What an equation *is*, before anything decides where it goes.
//!
//! §7 requires that a fraction become a node with a numerator and a
//! denominator rather than a bitmap, and §17 requires that such a node be
//! addressable. This is that representation: a tree the source language
//! produces and the layout engine consumes.
//!
//! Deliberately free of measurements. Nothing here knows a font, a size or a
//! style — those arrive at layout time, which is what lets the same subtree be
//! laid out twice at different sizes when it appears in a superscript.

use crate::Class;
use crate::variant::Variant;
use stage_core::Name;

/// A node of an equation.
#[derive(Clone, PartialEq, Debug)]
pub enum MathNode {
    /// A single symbol.
    ///
    /// `class` overrides the default classification when the author knows
    /// better — a symbol's spacing class is sometimes an authorial choice, so
    /// the language must be able to say so.
    Symbol {
        /// The character.
        ch: char,
        /// An explicit spacing class, or `None` to classify by character.
        class: Option<Class>,
    },
    /// A horizontal sequence, spaced by the class rules.
    Row(Vec<MathNode>),
    /// A numerator over a denominator.
    Fraction {
        /// Above the bar.
        numerator: Box<MathNode>,
        /// Below the bar.
        denominator: Box<MathNode>,
        /// Whether to draw the bar. A binomial coefficient is a fraction
        /// without one.
        bar: bool,
    },
    /// A base with a subscript, a superscript, or both.
    Script {
        /// What the scripts attach to.
        base: Box<MathNode>,
        /// Below and to the right.
        sub: Option<Box<MathNode>>,
        /// Above and to the right.
        sup: Option<Box<MathNode>>,
    },
    /// A square root, or an nth root when `index` is present.
    Radical {
        /// What is under the sign.
        radicand: Box<MathNode>,
        /// The small raised index of an nth root, if any.
        index: Option<Box<MathNode>>,
    },
    /// Content between delimiters that stretch to fit it.
    ///
    /// `None` for either side is an empty delimiter — TeX's `\left.` — which is
    /// how a `cases` construct gets a brace on one side only.
    Delimited {
        /// The opening delimiter.
        left: Option<char>,
        /// What is between them.
        body: Box<MathNode>,
        /// The closing delimiter.
        right: Option<char>,
        /// How tall to make them, as a multiple of the size in force.
        ///
        /// `None` is the usual case: the delimiters stretch to whatever is
        /// between them, which is what makes a fraction's parentheses grow.
        ///
        /// A stated size is for the case the reference deck writes: a brace
        /// that spans material the equation does not contain, standing beside a
        /// block of prose. Stretching to the body cannot express that, because
        /// the body is empty; the author knows the height and says it.
        size: Option<f64>,
    },
    /// A base with material centred above and/or below it, rather than beside.
    ///
    /// Covers two constructs that share all their geometry:
    ///
    /// - **Limits on a large operator.** A displayed sum sets its bounds above
    ///   and below the sigma, not to its right.
    /// - **Over- and underbraces.** `\overbrace{x+y}^n` is a brace above the
    ///   content with a label above that — which is this node applied twice,
    ///   since the label is itself something set above the brace.
    ///
    /// When the material above or below is a single symbol the font can stretch
    /// horizontally, it is stretched to the base's width. That is what makes a
    /// brace span its contents and a wide accent cover what it marks.
    Limits {
        /// What the material attaches to.
        base: Box<MathNode>,
        /// Centred below.
        under: Option<Box<MathNode>>,
        /// Centred above.
        over: Option<Box<MathNode>>,
    },
    /// A named subformula.
    ///
    /// The whole point of the AST being structured (section 7) is that its
    /// parts can be addressed: section 17 wants stable identity and section 19
    /// wants `camera.zoom_to(<residual>)` to frame one term of an equation
    /// rather than the whole line. A tag is how an author says which parts
    /// deserve a name.
    ///
    /// Transparent to spacing and geometry -- naming something must never
    /// change how it is set.
    Tagged {
        /// The authored name.
        name: Name,
        /// What it names.
        node: Box<MathNode>,
    },
    /// A base with an accent above it -- a hat, bar, tilde or arrow.
    ///
    /// Distinct from `Limits` because an accent is positioned by the font's
    /// *attachment points* rather than centred on the advance: a slanted glyph
    /// wants its hat over the visual middle, not the metric one.
    Accent {
        /// What is accented.
        base: Box<MathNode>,
        /// The accent character.
        accent: char,
    },
    /// A grid of cells: a matrix, a vector, a system of equations.
    ///
    /// Rows may be ragged; short rows are treated as ending early rather than
    /// as an error, so a malformed matrix still renders (section 34).
    Matrix {
        /// Cells, row-major.
        rows: Vec<Vec<MathNode>>,
    },
    /// Content that presents a stated spacing class to its neighbours.
    ///
    /// A named operator is the case that needs it. `log` is three letters, and
    /// they must set tight against each other like any word -- but the *word*
    /// is an operator, and takes an operator's space before its argument.
    /// Marking each letter an operator instead spaces the word out as `l o g`,
    /// which is what this exists to prevent.
    ///
    /// Transparent to geometry, like [`Self::Tagged`]: it changes what the
    /// neighbours see and moves nothing.
    Classed {
        /// What the neighbours see.
        class: Class,
        /// What is inside, spaced by its own rules.
        node: Box<MathNode>,
    },
    /// Content set in a particular mathematical alphabet.
    ///
    /// `bb(R)` for the reals, `cal(H)` for an entropy, `sans(T)` for a
    /// transform. A letter in mathematics is not the letter it is written as
    /// (see [`crate::variant`]), and this is how an author says which alphabet
    /// they mean rather than accepting the default.
    ///
    /// Transparent to spacing and geometry, like [`Self::Tagged`]: choosing an
    /// alphabet changes which glyphs are drawn, never where they sit.
    Alphabet {
        /// Which alphabet.
        variant: Variant,
        /// What is set in it.
        node: Box<MathNode>,
    },
    /// Room for something, drawn as nothing: TeX's `\phantom`, and with
    /// `width` false its `\vphantom`.
    ///
    /// A matrix row is as tall as the ink in it, so `m` over `a` beside a
    /// matrix whose rows carry transposes sits lower and closer than those
    /// rows, and its brackets come out shorter. `vphantom(G^T)` in each of its
    /// rows gives them the matrix's heights and nothing else, and the rows of
    /// the two line up.
    Phantom {
        /// What it makes room for.
        node: Box<MathNode>,
        /// Whether it takes the contents' width as well as their height and
        /// depth.
        width: bool,
    },
    /// Explicit space, in math units.
    ///
    /// The reference decks use negative values to pull symbols together, so
    /// this is signed.
    Space(f64),
    /// Prose inside an equation: what an author writes in quotation marks,
    /// `x = 2.31 " ppm"` (§7, "text inside mathematics").
    ///
    /// Set in the font of the text around the equation when layout is given
    /// one (`Context::with_text_font`), as Typst sets it: a word in an equation
    /// is the word in the sentence beside it, and in a sans deck it reads as
    /// sans. Without one it is set upright in the maths font, which is what a
    /// quotation always was here. Either way it is one ordinary atom -- nothing
    /// inside it is an operator, so the hyphen in `"well-posed"` is spaced as a
    /// hyphen and not as a minus sign.
    Text(String),
    /// Content set in display style wherever it is: `display(x)`, as Typst
    /// writes it. A fraction in a matrix cell is otherwise set a level down,
    /// as TeX sets it; a table of equations aligned with `mat` wants its
    /// fractions at the size they have on a line of their own.
    Display(Box<MathNode>),
    /// Nothing. Useful as an empty script or an absent delimiter, and it keeps
    /// callers from needing `Option` everywhere.
    Empty,
}

/// Maps an ASCII character to the mathematical character it stands for.
///
/// An author types `-`, which is U+002D HYPHEN-MINUS: a short dash sized for
/// hyphenating words. Mathematics wants U+2212 MINUS SIGN, which is longer and
/// set at the same height and weight as the plus it pairs with. Typing the
/// right codepoint directly is not reasonable to ask, and the difference is
/// glaring once seen — a hyphen in `-x + y` next to a full-width plus reads as
/// a typo.
///
/// The same applies to the ASCII apostrophe, which mathematics sets as a prime.
///
/// This is a *math-mode* mapping and belongs here rather than in the text
/// layer, where a hyphen really is a hyphen.
pub fn math_char(ch: char) -> char {
    match ch {
        '-' => '\u{2212}',  // MINUS SIGN
        '\'' => '\u{2032}', // PRIME
        '*' => '\u{2217}',  // ASTERISK OPERATOR
        _ => ch,
    }
}

impl MathNode {
    /// A symbol classified by its character.
    ///
    /// ASCII operators are mapped to their mathematical forms; see
    /// [`math_char`].
    pub fn symbol(ch: char) -> Self {
        Self::Symbol { ch: math_char(ch), class: None }
    }

    /// A symbol with an explicit spacing class.
    ///
    /// The character is mapped by [`math_char`] as usual: overriding the
    /// spacing class is a statement about spacing, not about which glyph to
    /// draw. Skipping the mapping here made `classed('-', Ord)` draw a hyphen
    /// where `symbol('-')` drew a minus, which a width comparison caught.
    pub fn classed(ch: char, class: Class) -> Self {
        Self::Symbol { ch: math_char(ch), class: Some(class) }
    }

    /// Content that presents a stated spacing class to its neighbours.
    pub fn classed_node(class: Class, node: MathNode) -> Self {
        Self::Classed { class, node: Box::new(node) }
    }

    /// A named operator: upright letters, set tight, spaced as an operator.
    ///
    /// `log`, `sin`, and whatever an author names with `op("geo")`.
    pub fn operator(name: &str) -> Self {
        Self::classed_node(Class::Op, Self::alphabet(Variant::Upright, Self::literal(name)))
    }

    /// Content set in a mathematical alphabet.
    pub fn alphabet(variant: Variant, node: MathNode) -> Self {
        Self::Alphabet { variant, node: Box::new(node) }
    }

    /// Room for `node`, drawn as nothing; `width` false keeps only its height
    /// and depth.
    pub fn phantom(node: MathNode, width: bool) -> Self {
        Self::Phantom { node: Box::new(node), width }
    }

    /// A row of nodes.
    pub fn row(nodes: impl IntoIterator<Item = MathNode>) -> Self {
        Self::Row(nodes.into_iter().collect())
    }

    /// A row built from a string, one symbol per character.
    ///
    /// A convenience for tests and for the common case of a short formula; the
    /// source language will build rows from parsed structure instead.
    pub fn text(s: &str) -> Self {
        Self::row(s.chars().map(Self::symbol))
    }

    /// A row built from literal text, one symbol per character.
    ///
    /// Unlike [`Self::text`], nothing is mapped: a hyphen in `"well-posed"` is
    /// a hyphen rather than a minus sign, because inside quotation marks the
    /// author is writing prose and means the characters they typed.
    pub fn literal(s: &str) -> Self {
        Self::row(s.chars().map(|ch| Self::Symbol { ch, class: None }))
    }

    /// A fraction with a bar.
    pub fn fraction(numerator: MathNode, denominator: MathNode) -> Self {
        Self::Fraction {
            numerator: Box::new(numerator),
            denominator: Box::new(denominator),
            bar: true,
        }
    }

    /// A base with a superscript.
    pub fn superscript(base: MathNode, sup: MathNode) -> Self {
        Self::Script { base: Box::new(base), sub: None, sup: Some(Box::new(sup)) }
    }

    /// A base with a subscript.
    ///
    /// Named in full rather than `sub`, which would shadow `std::ops::Sub`.
    pub fn subscript(base: MathNode, sub: MathNode) -> Self {
        Self::Script { base: Box::new(base), sub: Some(Box::new(sub)), sup: None }
    }

    /// A square root.
    pub fn sqrt(radicand: MathNode) -> Self {
        Self::Radical { radicand: Box::new(radicand), index: None }
    }

    /// An nth root.
    pub fn root(index: MathNode, radicand: MathNode) -> Self {
        Self::Radical { radicand: Box::new(radicand), index: Some(Box::new(index)) }
    }

    /// A base with material centred above it.
    pub fn over(base: MathNode, over: MathNode) -> Self {
        Self::Limits { base: Box::new(base), under: None, over: Some(Box::new(over)) }
    }

    /// A base with material centred below it.
    pub fn under(base: MathNode, under: MathNode) -> Self {
        Self::Limits { base: Box::new(base), under: Some(Box::new(under)), over: None }
    }

    /// A base with limits above and below — a displayed sum's bounds.
    pub fn limits(base: MathNode, under: MathNode, over: MathNode) -> Self {
        Self::Limits {
            base: Box::new(base),
            under: Some(Box::new(under)),
            over: Some(Box::new(over)),
        }
    }

    /// A brace spanning the content, with an optional label above it.
    ///
    /// Two applications of [`MathNode::over`]: the brace goes above the
    /// content, and the label above the brace. Composing rather than adding a
    /// node type keeps the geometry in one place.
    pub fn overbrace(content: MathNode, label: Option<MathNode>) -> Self {
        let braced = Self::over(content, Self::symbol('\u{23DE}'));
        match label {
            Some(label) => Self::over(braced, label),
            None => braced,
        }
    }

    /// A brace beneath the content, with an optional label below it.
    pub fn underbrace(content: MathNode, label: Option<MathNode>) -> Self {
        let braced = Self::under(content, Self::symbol('\u{23DF}'));
        match label {
            Some(label) => Self::under(braced, label),
            None => braced,
        }
    }

    /// Names a subformula, so a camera or an animation can target it.
    ///
    /// Returns the node unchanged if the name is not a valid identifier --
    /// naming is an annotation, and a bad one must not lose the mathematics.
    pub fn tagged(name: &str, node: MathNode) -> Self {
        match Name::new(name) {
            Some(name) => Self::Tagged { name, node: Box::new(node) },
            None => node,
        }
    }

    /// A base with an accent above it.
    pub fn accent(base: MathNode, accent: char) -> Self {
        Self::Accent { base: Box::new(base), accent }
    }

    /// A grid of cells.
    pub fn matrix(rows: impl IntoIterator<Item = Vec<MathNode>>) -> Self {
        Self::Matrix { rows: rows.into_iter().collect() }
    }

    /// Content between stretchy delimiters.
    pub fn delimited(left: char, body: MathNode, right: char) -> Self {
        Self::Delimited { left: Some(left), body: Box::new(body), right: Some(right), size: None }
    }

    /// Delimiters of a stated height, rather than the height of their contents.
    ///
    /// `size` is a multiple of the size in force: 5.0 is five times as tall as
    /// an ordinary one.
    pub fn delimited_sized(
        left: Option<char>,
        body: MathNode,
        right: Option<char>,
        size: f64,
    ) -> Self {
        Self::Delimited { left, body: Box::new(body), right, size: Some(size) }
    }

    /// A base with both scripts.
    pub fn scripts(base: MathNode, sub: MathNode, sup: MathNode) -> Self {
        Self::Script { base: Box::new(base), sub: Some(Box::new(sub)), sup: Some(Box::new(sup)) }
    }

    /// The spacing class this node presents to its neighbours.
    ///
    /// A composite is `Inner` — TeX's class for a subformula — except that a
    /// scripted atom keeps its base's class, so `\sum_{i}` still spaces as an
    /// operator rather than as a generic blob.
    pub fn class(&self) -> Class {
        match self {
            Self::Symbol { ch, class } => class.unwrap_or_else(|| crate::class_of(*ch)),
            Self::Script { base, .. } => base.class(),
            Self::Fraction { .. } => Class::Inner,
            // A radical is an ordinary atom, not a subformula: `2 sqrt(x)`
            // should close up the way `2x` does. Delimited content is Inner,
            // which is what gives `(x)(y)` its thin space.
            Self::Radical { .. } => Class::Ord,
            // Limits keep the base's class, for the same reason a scripted
            // atom does: a displayed sum with bounds is still an operator.
            Self::Limits { base, .. } => base.class(),
            // Transparent: naming something must not change its spacing.
            Self::Tagged { node, .. } => node.class(),
            // Likewise an alphabet. `bb(R)` spaces as the ordinary atom `R`.
            Self::Alphabet { node, .. } => node.class(),
            // The one node whose whole purpose is to answer this differently.
            Self::Classed { class, .. } => *class,
            // An accent leaves its base's class alone: a hat on a vector
            // does not stop it being an ordinary atom.
            Self::Accent { base, .. } => base.class(),
            Self::Matrix { .. } => Class::Inner,
            Self::Delimited { .. } => Class::Inner,
            Self::Row(nodes) => match nodes.as_slice() {
                // A row of one is that one thing, not a subformula. Without
                // this, wrapping a symbol in a row would change the spacing
                // around it.
                [only] => only.class(),
                // Nor is a number, however many digits: `12 x` closes up as
                // `2 x` does.
                nodes if nodes.iter().all(|node| {
                    matches!(node, Self::Symbol { ch, .. } if ch.is_ascii_digit() || *ch == '.')
                }) && !nodes.is_empty() =>
                {
                    Class::Ord
                }
                _ => Class::Inner,
            },
            // Ordinary whatever it hides, as TeX's phantoms are: there is
            // nothing drawn to space an operator round.
            Self::Phantom { .. } | Self::Space(_) | Self::Empty => Class::Ord,
            // One word, however many letters: an ordinary atom.
            Self::Text(_) => Class::Ord,
            // A style is not a class: it spaces as what it holds.
            Self::Display(node) => node.class(),
        }
    }

    /// Whether the node produces no output at all.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Row(nodes) => nodes.iter().all(Self::is_empty),
            Self::Tagged { node, .. } => node.is_empty(),
            Self::Alphabet { node, .. } => node.is_empty(),
            Self::Classed { node, .. } => node.is_empty(),
            Self::Text(text) => text.is_empty(),
            Self::Display(node) => node.is_empty(),
            _ => false,
        }
    }

    /// The number of nodes in the subtree, including this one.
    ///
    /// For diagnostics and for the scene inspector (§41), which needs to answer
    /// "how big is this equation" without walking it twice.
    pub fn len(&self) -> usize {
        1 + match self {
            Self::Row(nodes) => nodes.iter().map(Self::len).sum(),
            Self::Fraction { numerator, denominator, .. } => numerator.len() + denominator.len(),
            Self::Script { base, sub, sup } => {
                base.len()
                    + sub.as_ref().map_or(0, |n| n.len())
                    + sup.as_ref().map_or(0, |n| n.len())
            }
            Self::Radical { radicand, index } => {
                radicand.len() + index.as_ref().map_or(0, |n| n.len())
            }
            Self::Delimited { body, .. } => body.len(),
            Self::Tagged { node, .. } => node.len(),
            Self::Alphabet { node, .. } => node.len(),
            Self::Classed { node, .. } => node.len(),
            Self::Display(node) => node.len(),
            Self::Accent { base, .. } => base.len(),
            Self::Matrix { rows } => rows.iter().flatten().map(Self::len).sum(),
            Self::Limits { base, under, over } => {
                base.len()
                    + under.as_ref().map_or(0, |n| n.len())
                    + over.as_ref().map_or(0, |n| n.len())
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_classify_themselves_unless_told_otherwise() {
        assert_eq!(MathNode::symbol('+').class(), Class::Bin);
        assert_eq!(MathNode::symbol('x').class(), Class::Ord);
        // An author overriding the default: a plus used as an ordinary symbol.
        assert_eq!(MathNode::classed('+', Class::Ord).class(), Class::Ord);
    }

    #[test]
    fn ascii_operators_become_their_mathematical_forms() {
        // A hyphen next to a full-width plus reads as a typo, and no author
        // should have to type U+2212 by hand.
        let MathNode::Symbol { ch, .. } = MathNode::symbol('-') else { panic!("symbol") };
        assert_eq!(ch, '\u{2212}', "HYPHEN-MINUS must become MINUS SIGN");

        let MathNode::Symbol { ch, .. } = MathNode::symbol('\'') else { panic!("symbol") };
        assert_eq!(ch, '\u{2032}', "an apostrophe is a prime");

        // The mapping applies when the class is overridden too.
        let MathNode::Symbol { ch, .. } = MathNode::classed('-', Class::Ord) else {
            panic!("symbol")
        };
        assert_eq!(ch, '\u{2212}');

        // Letters, digits and characters that are already correct pass through.
        for c in ['x', '2', '\u{03B1}', '+', '='] {
            assert_eq!(math_char(c), c);
        }
    }

    #[test]
    fn the_mapped_minus_still_classifies_as_binary() {
        // The mapping must not lose the class: U+2212 is a binary operator
        // exactly as U+002D was.
        assert_eq!(MathNode::symbol('-').class(), Class::Bin);
    }

    #[test]
    fn a_scripted_atom_keeps_its_bases_class() {
        // `\sum_{i=1}^{n}` must still space as an operator. Treating it as a
        // generic subformula would put the wrong gap before the summand.
        let summation = MathNode::subscript(MathNode::symbol('\u{2211}'), MathNode::text("i"));
        assert_eq!(summation.class(), Class::Op);
    }

    #[test]
    fn a_row_of_one_is_transparent_to_spacing() {
        // Wrapping a symbol in a row is something a parser does incidentally;
        // it must not change the spacing around it.
        assert_eq!(MathNode::row([MathNode::symbol('+')]).class(), Class::Bin);
        // But a real row is a subformula.
        assert_eq!(MathNode::text("xy").class(), Class::Inner);
    }

    #[test]
    fn a_fraction_is_an_inner_atom() {
        let f = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        assert_eq!(f.class(), Class::Inner);
    }

    #[test]
    fn emptiness_is_recursive() {
        assert!(MathNode::Empty.is_empty());
        assert!(MathNode::row([MathNode::Empty, MathNode::Empty]).is_empty());
        assert!(MathNode::row([]).is_empty());
        assert!(!MathNode::row([MathNode::Empty, MathNode::symbol('x')]).is_empty());
    }

    #[test]
    fn len_counts_the_whole_subtree() {
        // 1 fraction + (1 row + 1 symbol) + (1 row + 1 symbol) = 5.
        let f = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        assert_eq!(f.len(), 5);
        assert_eq!(MathNode::symbol('x').len(), 1);
    }

    #[test]
    fn text_builds_one_symbol_per_character() {
        let row = MathNode::text("a+b");
        let MathNode::Row(nodes) = &row else { panic!("expected a row") };
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[1].class(), Class::Bin);
    }
}
