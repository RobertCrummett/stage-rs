//! Parsing the source between dollars into a [`MathNode`].
//!
//! Small on purpose. The tree this produces is the same one §7 requires to be
//! addressable and animatable; the syntax is only how an author writes it down,
//! and §15 says syntax is secondary to the representation.
//!
//! # What it understands
//!
//! Every head the parser knows is in this table. It is meant to stay that way:
//! a name added to `ALPHABETS`, `SPACES`, `ALIASES`, `OPERATORS` or to
//! the `match` in `Parser::call` and not added here is a feature nobody can
//! find, and the omission was real — eleven of the rows below were missing.
//!
//! | written | means |
//! |---|---|
//! | `x`, `2` | a symbol |
//! | `alpha`, `integral`, `arrow.r` | a named symbol from the 5653-name vocabulary |
//! | `sin`, `log`, `max`, `lim` | a known operator name, set upright (`OPERATORS`) |
//! | `x_i`, `x^2`, `x_i^2` | scripts |
//! | `a/b` | a fraction |
//! | `(a + b)/(c + d)` | a fraction, the parentheses having said what is over what and gone |
//! | `((a + b))/(c + d)`, `(a + b)^2/c` | a fraction with parentheses in it |
//! | `sqrt(x)`, `root(3, x)` | radicals |
//! | `frac(a, b)` | an explicit fraction |
//! | `(x + y)` | grouping, with the parentheses kept |
//! | `f(x, y)`, `N(mu, sigma^2)` | anything else applied to something, separators and all |
//! | `lr([ x/y ])` | delimiters that stretch to their contents |
//! | `lr({, size: 500%)` | a delimiter of a stated height |
//! | `hat(x)`, `bar(x)`, `tilde(x)`, `dot(x)` | accents |
//! | `vec(v)`, `arrow(v)` | the vector accent |
//! | `overbrace(x, n)`, `underbrace(x, n)` | a brace over or under, with an optional label |
//! | `limits(sum, i=1, n)` | material set under and over a base |
//! | `mat(a, b; c, d)` | a matrix: `,` divides columns, `;` rows |
//! | `phantom(x)`, `vphantom(x)` | room for `x`, drawn as nothing: all of its box, or its height and depth at no width |
//! | `display(x)` | `x` at display size wherever it is, a `mat` cell included |
//! | `slash`, `\(` | a slash that is not a fraction; any character as only itself |
//! | `thin`, `med`, `thick`, `quad`, `qquad` | named spaces (`SPACES`) |
//! | `dif`, `diff` | the upright differential of `integral f(x) dif x` |
//! | `dot`, `dots` | the multiplication dot and the ellipsis (`ALIASES`) |
//! | `bb(R)`, `cal(H)`, `script(H)`, `frak(g)`, `sans(T)`, `mono(x)` | mathematical alphabets |
//! | `upright(d)`, `bold(v)`, `italic(x)` | the same, for the ordinary faces |
//! | `op("geo")` | a named operator: upright, with operator spacing |
//! | `"ppm"` | literal text inside an equation: the surrounding text's font where layout has one, else upright |
//!
//! # What it reports
//!
//! Every one of these carries an offset into the equation and comes back beside
//! a tree, so a malformed equation still sets what it can (§34):
//!
//! - `unknown symbol`, `unknown function` — a multi-letter run that is none of
//!   the above, with a suggestion.
//! - ``unclosed `(` `` — anchored on the bracket that was opened, wherever the
//!   input ran out.
//! - ``unmatched `)` `` — a closer nothing opened. The rest of the equation is
//!   still parsed; it used to be silently discarded.
//! - ``nothing after `^` ``, `` `_` ``, `` `/` `` — anchored on the marker.
//! - ``nothing before `^` ``, `` `_` ``, `` `/` `` — the other half of the same
//!   mistake. `^x` set a literal caret and said nothing for as long as this
//!   list claimed otherwise.
//! - ``` `lr` needs a delimiter at each end ``` — `lr(a+b)` lifted the `a` and
//!   the `b` as brackets, because the test was "is it a symbol".
//! - `expression nested too deeply`, past [`MAX_NESTING`].
//! - `unterminated text in maths`, and a `size` that is not a measurement —
//!   including one that is not *finite*, since `inf` parses as a number.
//!
//! # Unknown names are reported, not guessed
//!
//! A multi-letter name must be a known symbol or a known operator. Anything
//! else is an error carrying its offset and a suggestion.
//!
//! The alternative was to treat an unrecognised run as separate italic
//! variables, which is what several systems do. It makes `integrl` render as
//! seven letters and say nothing, and a symbol name that quietly comes out
//! wrong is the failure this project's diagnostics exist to prevent. A product
//! of variables is therefore written with a space: `x y`.

use crate::variant::Variant;
use crate::{Class, MathNode};
use stage_text::unicode;

/// Multi-letter names that are set upright as operators.
///
/// Deliberately a fixed list. A multi-letter run is otherwise **an error**,
/// not a product of variables and not an unrecognised word set as-is.
///
/// The alternative was to treat any alphabetic run as either separate italic
/// variables or upright text. Both make `integrl` render as *something*, and a
/// symbol name that quietly comes out as seven italic letters is precisely the
/// failure this project's diagnostics exist to prevent. So a product of
/// variables is written with a space -- `x y` -- and anything else gets a
/// message naming what was not recognised.
/// Named options a function may be given.
///
/// A fixed list, because the alternative is reading `a : b` -- an ordinary
/// ratio -- as an argument named `a`.
const OPTIONS: &[&str] = &["size"];

const OPERATORS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim",
    "exp", "gcd", "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min",
    "sec", "sin", "sinh", "sup", "tan", "tanh",
];

/// The mathematical alphabets an author can name.
///
/// §7 asks for blackboard-bold and calligraphic by name; the rest come with
/// them, because [`Variant`] already maps every alphabet Unicode encodes and
/// leaving four of them unreachable would be an arbitrary limit rather than a
/// decision.
const ALPHABETS: &[(&str, Variant)] = &[
    ("upright", Variant::Upright),
    ("italic", Variant::Italic),
    ("bold", Variant::BoldItalic),
    ("bb", Variant::DoubleStruck),
    ("cal", Variant::Script),
    ("script", Variant::Script),
    ("frak", Variant::Fraktur),
    ("sans", Variant::SansSerif),
    ("mono", Variant::Monospace),
];

/// Names the reference decks use that are not Unicode character names.
///
/// `dif` is the differential in `integral f(x) dif x`, and it is an upright
/// `d` rather than the italic variable `d` -- the distinction matters in an
/// expression that also has a variable called `d`. The vocabulary in
/// `stage-text` is derived from the Unicode Character Database and cannot
/// contain a name like this, so the few that a maths dialect adds live here.
/// Each carries its spacing class, because these are not all the same kind of
/// thing: `dif` is a differential, which stands off what precedes it and binds
/// to what follows it ([`Class::Diff`]), and `dot` used on its own is a binary
/// multiplication sign that wants space on both sides.
const ALIASES: &[(&str, char, Class)] = &[
    ("dif", 'd', Class::Diff),
    ("diff", 'd', Class::Diff),
    // `dot` with an argument is an accent; bare, it is the multiplication dot
    // of `100 dot W_1`. The parser can tell them apart because a call is a
    // name followed immediately by a parenthesis.
    ("dot", '\u{22C5}', Class::Bin),
    ("dots", '\u{2026}', Class::Ord),
    // A slash that is not a fraction: `sqrt(1 slash 6)` sets 1/6 on its side,
    // as Typst writes it. An ordinary atom, so it closes up with its neighbours.
    ("slash", '/', Class::Ord),
];

/// Named spaces, in math units.
///
/// §7 lists spacing among the things mathematics needs, and it is the part
/// authors reach for by name: 18mu is one em, which is what `quad` has meant
/// since TeX. Negative amounts are written with an explicit space instead.
const SPACES: &[(&str, f64)] =
    &[("thin", 3.0), ("med", 4.0), ("thick", 5.0), ("quad", 18.0), ("qquad", 36.0)];

/// Something the parser could not make sense of.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MathError {
    /// What went wrong, phrased for the author.
    pub message: String,
    /// What to do about it, when there is something specific to say.
    pub help: Option<String>,
    /// Byte offset within the mathematics source.
    pub offset: usize,
    /// How many bytes the mistake covers.
    pub len: usize,
}

impl MathError {
    /// The equation with the place this is about pointed out.
    ///
    /// A note for a reader, and the reason [`MathError::offset`] exists at all.
    /// A deck is a Rust program (§15b), so there is no file for a `Span` to
    /// index into and the offsets here are the only position an equation has;
    /// the layer that reports the diagnostic used to quote the *whole*
    /// expression, which for a long one names everything and so says nothing.
    ///
    /// Boundary-safe by construction: a range that is not one falls back to
    /// naming the equation, because §34 forbids a panic on malformed input and
    /// a diagnostic is the last place that should produce one.
    pub fn context(&self, source: &str) -> String {
        let end = self.offset.checked_add(self.len);
        match end.and_then(|end| source.get(self.offset..end)) {
            Some(at) if !at.trim().is_empty() => format!("in `{source}`, at `{at}`"),
            // A zero-length error sits *between* characters -- "nothing after
            // `^`" is about the gap, not about a symbol -- so it is named by
            // what comes before it.
            _ => match source.get(..self.offset) {
                Some("") | None => format!("in `{source}`"),
                Some(before) => format!("in `{source}`, after `{before}`"),
            },
        }
    }
}

/// Parses mathematics, returning the tree and anything wrong with it.
///
/// A tree always comes back. An unparseable fragment becomes nothing rather
/// than poisoning the equation around it — the same rule the document parser
/// follows, and for the same reason.
pub fn parse(source: &str) -> (MathNode, Vec<MathError>) {
    let mut parser = Parser {
        chars: source.char_indices().peekable(),
        source,
        errors: Vec::new(),
        depth: 0,
        reported_nesting: false,
    };
    let mut body = parser.sequence(None);
    // A closer nothing opened. `sequence` stops at one so that whoever opened
    // the bracket can report it; at the top level nobody did, and until this
    // existed the leftover input was simply dropped -- `f(x)) + y` rendered as
    // `f(x)`, with an empty error list. Each turn of the loop consumes exactly
    // one stray closer and then parses on, so the rest of the equation survives
    // and the loop cannot spin.
    while let Some(ch) = parser.peek() {
        let at = parser.offset();
        parser.bump();
        parser.error_with_help(
            at,
            ch.len_utf8(),
            format!("unmatched `{ch}`"),
            "remove it, or open a bracket for it earlier in the equation",
        );
        body.extend(parser.sequence(None));
    }
    let node = match body.len() {
        0 => MathNode::Empty,
        1 => body.into_iter().next().expect("length checked"),
        _ => MathNode::Row(body),
    };
    (node, parser.errors)
}

/// How deeply one expression may nest.
///
/// Parsing is recursive descent, and every construct that contains another —
/// a bracket, a function's arguments, a script written in brackets — is a turn
/// through [`Parser::atom`] and so a frame on the stack. Nothing in the grammar
/// bounds that, so `(((((…` five thousand deep overflows the stack, and a stack
/// overflow is an abort: no diagnostic, no partial equation, nothing for §34 to
/// report. An equation is *authored input* rather than a hostile file, but it
/// is still input a person can get wrong, and this is the one way of getting it
/// wrong that takes the process with it.
///
/// Sixty-four is far past anything a reader could follow. The deepest equation
/// in the examples here is about six — a fraction inside brackets inside a
/// script — and a formula nested sixty-four deep is unreadable long before it
/// is unparseable.
const MAX_NESTING: u32 = 64;

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::CharIndices<'a>>,
    source: &'a str,
    errors: Vec<MathError>,
    /// How many enclosing constructs are open. See [`MAX_NESTING`].
    depth: u32,
    /// Whether the nesting cap has already been reported.
    ///
    /// Once, not once per character: past the cap every remaining bracket is
    /// too deep, and five thousand copies of one message is a worse diagnostic
    /// than none.
    reported_nesting: bool,
}

impl<'a> Parser<'a> {
    fn error_with_help(
        &mut self,
        offset: usize,
        len: usize,
        message: impl Into<String>,
        help: impl Into<String>,
    ) {
        self.errors.push(MathError {
            message: message.into(),
            help: Some(help.into()),
            offset,
            len,
        });
    }

    fn peek(&mut self) -> Option<char> {
        self.chars.peek().map(|&(_, c)| c)
    }

    fn offset(&mut self) -> usize {
        self.chars.peek().map_or(self.source.len(), |&(i, _)| i)
    }

    fn bump(&mut self) -> Option<char> {
        self.chars.next().map(|(_, c)| c)
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }

    /// Parses until `close`, or to the end when it is `None`.
    fn sequence(&mut self, close: Option<char>) -> Vec<MathNode> {
        let mut out: Vec<MathNode> = Vec::new();
        loop {
            self.skip_space();
            let Some(ch) = self.peek() else { break };
            if Some(ch) == close {
                break;
            }
            // A closer we were not looking for ends the sequence, so the
            // caller can report it rather than looping forever. Only a closer:
            // a comma is an ordinary character in an equation -- `i = 1,2,3,4`
            // is four numbers, and stopping at the first one silently dropped
            // three of them.
            if close.is_none() && ch == ')' {
                break;
            }

            let before = self.offset();
            let Some(node) = self.fragment(&mut out) else {
                if self.offset() == before {
                    // Nothing consumed: skip a character so a malformed
                    // equation cannot hang the compiler.
                    self.bump();
                }
                continue;
            };
            // `hat(f)(k)` and `bold(u)(k)` are the function applied, as `f(k)`
            // is: one thing, with no space before the bracket, and all of it
            // over the bar in `hat(f)(k)/2`. Only where the bracket is written
            // against the name; after a space it is a factor.
            let applied = ch == '('
                && self.source[..before].ends_with(')')
                && matches!(out.last(), Some(MathNode::Accent { .. } | MathNode::Alphabet { .. }));
            if applied {
                let head = out.pop().expect("just looked at");
                out.push(MathNode::row([head, MathNode::classed_node(Class::Ord, node)]));
            } else {
                out.push(node);
            }

            // Postfix operators bind to what was just produced.
            self.postfix(&mut out, ch == '(' && !applied);
        }
        out
    }

    /// Reports the nesting cap, once per equation.
    fn too_deeply_nested(&mut self, at: usize) {
        if self.reported_nesting {
            return;
        }
        self.reported_nesting = true;
        self.error_with_help(
            at,
            1,
            "expression nested too deeply",
            "close some of the brackets, or write the inner part as its own equation",
        );
    }

    /// Scripts and fractions, which attach to the preceding fragment.
    ///
    /// `grouped` says the fragment was *written* as `( ... )`, which is what
    /// decides whether a `/` after it takes the parentheses away -- see
    /// [`ungroup`]. Asked of the source rather than of the node because
    /// `lr(( a ))` builds the same node and means the opposite.
    fn postfix(&mut self, out: &mut Vec<MathNode>, mut grouped: bool) {
        // How many times the fragment just parsed may be wrapped.
        //
        // `atom`'s cap counts stack frames, and these do not use any: `x_1_2_3`
        // is one loop that pops the last node and pushes a deeper one, so a
        // long enough chain builds a tree thousands deep from a parser that
        // never recursed. Nothing notices until the tree is *dropped*, which
        // the compiler's derived `Drop` does recursively — a stack overflow
        // after the equation has already been set, which §34 cannot report and
        // no amount of care in this file prevents.
        //
        // Past the cap the markers are still consumed, so what follows is not
        // then read as an equation of its own and one diagnostic does not
        // become a hundred.
        let mut budget = MAX_NESTING;
        loop {
            self.skip_space();
            match self.peek() {
                Some('_') | Some('^') if budget == 0 => {
                    let at = self.offset();
                    self.too_deeply_nested(at);
                    self.bump();
                    let _ = self.operand_atom();
                }
                Some('/') if budget == 0 => {
                    let at = self.offset();
                    self.too_deeply_nested(at);
                    self.bump();
                    let _ = self.operand();
                }
                Some('_') | Some('^') => {
                    self.postfix_scripts(out, &mut budget);
                    // `(a + b)^2/c`: the parentheses now say what is squared.
                    grouped = false;
                    continue;
                }
                Some('/') => {
                    budget -= 1;
                    // The marker's own offset, taken before it is consumed: a
                    // diagnostic about `/` should underline the `/`, and taking
                    // this afterwards pointed at whatever came next -- or, at
                    // the end of the input, past the end of it.
                    let at = self.offset();
                    self.bump();
                    // The denominator takes its own scripts: `a/b^2` is `a`
                    // over `b squared`, not `(a/b) squared`. Taking a bare atom
                    // here left the `^2` to attach to the finished fraction,
                    // which put a stray exponent on the whole quotient.
                    self.skip_space();
                    let denominator_grouped = self.peek() == Some('(');
                    let Some(denominator) = self.operand() else {
                        self.error_with_help(
                            at,
                            1,
                            "nothing after `/`",
                            "write the denominator after it, as in `a/b`",
                        );
                        return;
                    };
                    let numerator = out.pop().unwrap_or(MathNode::Empty);
                    out.push(MathNode::fraction(
                        if grouped { ungroup(numerator) } else { numerator },
                        if denominator_grouped { ungroup(denominator) } else { denominator },
                    ));
                    // What is there now is a fraction, however it began.
                    grouped = false;
                }
                _ => return,
            }
        }
    }

    /// One `_` or `^` and the script it introduces.
    ///
    /// `budget` is the nesting allowance described in [`Self::postfix`], shared
    /// with it so that a chain alternating `^`, `/` and `_` is counted once
    /// rather than once per loop it passes through.
    fn postfix_scripts(&mut self, out: &mut Vec<MathNode>, budget: &mut u32) {
        loop {
            self.skip_space();
            if *budget == 0 {
                return;
            }
            match self.peek() {
                Some('_') | Some('^') => {
                    *budget -= 1;
                    // The marker's own offset, before it is consumed, so that
                    // "nothing after `^`" underlines the caret. Taken
                    // afterwards, `x^` reported a position past the end of the
                    // string and `(x^)` reported the bracket.
                    let at = self.offset();
                    let marker = self.bump().expect("peeked");
                    // Parentheses immediately after `_` or `^` delimit the
                    // script rather than appearing in it: `sum_(i=1)^n` sets
                    // its limit as `i=1`, not as `(i=1)`. Everywhere else they
                    // are literal, which is why `(d_i - m_i)` keeps them.
                    //
                    // Checked against the reference renderer rather than
                    // reasoned about; the two readings are equally defensible
                    // and only one matches what the decks expect to see.
                    if self.peek() == Some('(') {
                        let start = self.offset();
                        self.bump();
                        // Counted here rather than left to `atom`. This is the
                        // one recursion into `sequence` that does *not* happen
                        // inside an `atom` frame: `x^(x^(x^(...` enters `atom`
                        // for the `x`, which returns before the bracket is
                        // read, so the depth it counted has already been given
                        // back by the time this call is made. The stack still
                        // grows by three frames a level, and `x^(` five
                        // thousand times overflowed it while every other
                        // bracketing form was refused.
                        let body = if self.depth >= MAX_NESTING {
                            self.too_deeply_nested(start);
                            Vec::new()
                        } else {
                            self.depth += 1;
                            let body = self.sequence(Some(')'));
                            self.depth -= 1;
                            body
                        };
                        self.expect(')', start);
                        let script = match body.len() {
                            1 => body.into_iter().next().expect("length checked"),
                            _ => MathNode::Row(body),
                        };
                        let base = out.pop().unwrap_or(MathNode::Empty);
                        out.push(attach(marker, base, script));
                        continue;
                    }
                    let Some(script) = self.operand_atom() else {
                        self.error_with_help(
                            at,
                            1,
                            format!("nothing after `{marker}`"),
                            "write the script after it, as in `x_i` or `x^2`",
                        );
                        return;
                    };
                    let base = out.pop().unwrap_or(MathNode::Empty);
                    out.push(attach(marker, base, script));
                }
                _ => return,
            }
        }
    }

    /// An atom together with any scripts attached to it.
    ///
    /// Not fractions: `a/b/c` stays left-associative, which is what a reader
    /// expects from a sequence of slashes.
    fn operand(&mut self) -> Option<MathNode> {
        let mut out = vec![self.operand_atom()?];
        // A budget of its own: this is a *subtree* of whatever chain called it,
        // so its depth adds to that chain's rather than sharing its allowance.
        let mut budget = MAX_NESTING;
        loop {
            self.skip_space();
            if budget == 0 || !matches!(self.peek(), Some('_') | Some('^')) {
                break;
            }
            self.postfix_scripts(&mut out, &mut budget);
        }
        out.pop()
    }

    /// One fragment: a name, a number, a symbol, or a group.
    fn fragment(&mut self, _out: &mut [MathNode]) -> Option<MathNode> {
        self.atom()
    }

    /// The atom a script or a denominator may be, which is not quite any atom.
    ///
    /// A closer or a separator ends whatever is being written; it is never the
    /// thing a `^`, a `_` or a `/` was reaching for. `atom` accepts any
    /// character as a symbol, closers included, and the consequences were both
    /// silent and wrong: `(x^)` made the bracket the exponent and then reported
    /// "unclosed `(`" at offset 0 -- the one bracket that *was* closed -- and
    /// `mat(a_, b)` made the comma a subscript and came out a one-column matrix.
    ///
    /// Refusing here rather than in `atom` is deliberate. A comma is an ordinary
    /// character in a row of numbers (`i = 1,2,3,4`) and a closer at the top
    /// level is now a reported stray; both need `atom` to go on accepting them
    /// where they mean themselves.
    fn operand_atom(&mut self) -> Option<MathNode> {
        self.skip_space();
        if matches!(self.peek(), None | Some(')' | ',' | ';')) {
            return None;
        }
        self.atom()
    }

    /// The smallest complete unit, with the nesting cap applied.
    ///
    /// Every cycle in this parser's call graph runs through here — a bracket
    /// reaches `sequence`, a function's arguments reach `sequence_until_
    /// separator`, a bracketed script reaches `sequence`, and all three come
    /// back to `atom` — so counting turns through this one function counts
    /// nesting, and no other recursion point has to.
    fn atom(&mut self) -> Option<MathNode> {
        self.skip_space();
        let at = self.offset();
        self.peek()?;
        if self.depth >= MAX_NESTING {
            self.too_deeply_nested(at);
            // Consumed, so the caller makes progress. Returning without
            // consuming would leave `sequence` looking at the same bracket, and
            // a parser that cannot get past a character it refuses is the hang
            // this cap exists to prevent.
            self.bump();
            return Some(MathNode::Empty);
        }
        self.depth += 1;
        let node = self.atom_inner();
        self.depth -= 1;
        node
    }

    /// The smallest complete unit.
    fn atom_inner(&mut self) -> Option<MathNode> {
        self.skip_space();
        let start = self.offset();
        let ch = self.peek()?;

        if ch == '(' {
            self.bump();
            let body = self.sequence(Some(')'));
            self.expect(')', start);
            // Parentheses are kept -- they are part of the mathematics, not
            // punctuation the author wants removed -- and they grow to hold
            // what is between them. A fraction inside parentheses that stayed
            // the height of a letter is the classic sign of an equation set by
            // something that is not a typesetter.
            //
            // Function application is not this case: `f(x)` is parsed by
            // `name`, keeps plain parentheses, and closes up the way a reader
            // expects.
            return Some(MathNode::delimited('(', MathNode::Row(body), ')'));
        }
        if ch == '\\' && self.chars.clone().nth(1).is_some_and(|(_, next)| !next.is_whitespace()) {
            // An escaped character is that character and nothing more, as Typst
            // writes it: `\(` is a parenthesis that opens no group -- what
            // `lr(\(, size: 250%)` needs for a bracket standing alone, say a
            // column of brackets in a table of equations.
            self.bump();
            let next = self.bump().expect("looked at");
            return Some(MathNode::symbol(next));
        }
        if ch == '"' {
            // Literal text inside an equation (§7): `x = 2.31 " ppm"`, a
            // `MathNode::Text`. Prose rather than a product of variables: set
            // in the text's font where layout has one and upright otherwise,
            // with the spaces inside it kept -- which is the reason an author
            // reaches for quotation marks rather than writing the letters out.
            self.bump();
            let mut text = String::new();
            loop {
                match self.bump() {
                    None => {
                        self.error_with_help(
                            start,
                            1,
                            "unterminated text in maths".to_string(),
                            "add the closing quotation mark".to_string(),
                        );
                        break;
                    }
                    Some('"') => break,
                    Some(c) => text.push(c),
                }
            }
            return Some(MathNode::Text(text));
        }
        if ch.is_ascii_digit() {
            // Digits group, so `2.31` is one number rather than three atoms.
            let mut text = String::new();
            while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.') {
                text.push(self.bump().expect("peeked"));
            }
            return Some(MathNode::text(&text));
        }
        if ch.is_alphabetic() {
            return Some(self.name(start));
        }

        // A script or fraction marker reaching here is one with nothing in
        // front of it: `postfix` takes every other one, and only does so after
        // something has been pushed. The module doc has always said these are
        // reported, and only the *other* half was -- `x^` said "nothing after
        // `^`" while `^x` set a literal caret and said nothing, which is the
        // same mistake with the same fix and half the diagnostic.
        if matches!(ch, '^' | '_' | '/') {
            self.bump();
            self.error_with_help(
                start,
                1,
                format!("nothing before `{ch}`"),
                match ch {
                    '/' => "write the numerator before it, as in `a/b`",
                    _ => "write the base before it, as in `x_i` or `x^2`",
                },
            );
            // Consumed and empty, so what follows still sets: `^2` comes out as
            // the 2 rather than as nothing, which is §34's rule about setting
            // what can be set.
            return Some(MathNode::Empty);
        }

        // Anything else is a symbol in its own right.
        self.bump();
        Some(MathNode::symbol(ch))
    }

    /// A name: a known symbol, a function, or a variable.
    fn name(&mut self, start: usize) -> MathNode {
        let mut text = String::new();
        loop {
            match self.peek() {
                Some(c) if c.is_alphanumeric() => {}
                // A dot joins the parts of a name -- `integral.double`,
                // `arrow.r` -- and so belongs to one only with more name after
                // it. Taken unconditionally, the full stop that ends a sentence
                // became part of the last variable in it: `a = b.` looked up a
                // symbol called `b.`, did not find one, and set `a =`.
                Some('.') if self.chars.clone().nth(1).is_some_and(|(_, c)| c.is_alphabetic()) => {}
                _ => break,
            }
            text.push(self.bump().expect("peeked"));
        }
        let len = text.len();

        // A function call, if an open parenthesis follows *immediately*.
        //
        // No `skip_space` here. With one, `sum_(i=1)^n (d_i - m_i)` reads `n`
        // followed by a space and a bracket as a call to `n`, swallowing the
        // rest of the numerator into the summation's upper limit. A space
        // between a name and a bracket means juxtaposition, not application.
        if self.peek() == Some('(') {
            // The bracket's own offset, so that "unclosed `(`" points at the
            // bracket the way `expect` does. `arguments` used to anchor on the
            // first character *inside* it, so the same mistake was reported in
            // two different places depending on which path found it.
            let opened = self.offset();
            self.bump();
            let (pieces, options) = self.arguments(opened);
            return self.call(&text, pieces, &options, start, len);
        }

        // A single letter is a variable, whatever else it might spell.
        if text.chars().count() == 1 {
            return MathNode::symbol(text.chars().next().expect("non-empty"));
        }
        // A known symbol name.
        if let Some(ch) = unicode::symbol(&text) {
            return MathNode::symbol(ch);
        }
        // A known operator name: upright, tight, and an operator as a whole.
        if OPERATORS.contains(&text.as_str()) {
            return MathNode::operator(&text);
        }
        // A dialect alias, upright and with the class it was given.
        if let Some((_, ch, class)) = ALIASES.iter().find(|(name, ..)| *name == text) {
            return MathNode::classed(*ch, *class);
        }
        // A named space.
        if let Some((_, mu)) = SPACES.iter().find(|(name, _)| *name == text) {
            return MathNode::Space(*mu);
        }
        let suggestions = unicode::suggest(&text);
        let help = if suggestions.is_empty() {
            "check the spelling, or write the character directly".to_string()
        } else {
            format!("did you mean {}?", suggestions.join(", "))
        };
        self.error_with_help(start, len, format!("unknown symbol `{text}`"), help);
        MathNode::Empty
    }

    /// Everything between a function's brackets, in the order it was written.
    ///
    /// `opened` is where the `(` is, so that running out of input is reported
    /// on the bracket rather than on the first thing inside it.
    ///
    /// The separators are **kept** rather than consumed. Whether a comma
    /// divides or draws depends entirely on the head: `mat(a, b)` divides its
    /// columns by them and `N(mu, sigma^2)` is a name applied to two things
    /// with a comma between, which is what the reader sees on the page. This
    /// used to decide for both -- a comma became an `Empty` marker that was
    /// deleted before the ordinary-call arm ever saw it -- so every separator
    /// inside every function application vanished without a word. `max(a, b)`
    /// set as `max(ab)`.
    fn arguments(&mut self, opened: usize) -> (Vec<Piece>, Vec<(String, String)>) {
        let mut pieces: Vec<Piece> = Vec::new();
        let mut named: Vec<(String, String)> = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => {
                    self.error_with_help(
                        opened,
                        1,
                        "unclosed `(`",
                        "add a `)` to close the function's arguments",
                    );
                    break;
                }
                Some(')') => {
                    self.bump();
                    break;
                }
                Some(separator @ (',' | ';')) => {
                    self.bump();
                    pieces.push(Piece::Separator(separator));
                }
                _ => {
                    if let Some((name, value)) = self.option() {
                        named.push((name, value));
                        continue;
                    }
                    let before = self.offset();
                    let body = self.sequence_until_separator();
                    if self.offset() == before {
                        self.bump();
                        continue;
                    }
                    pieces.push(Piece::Arg(body));
                }
            }
        }
        (pieces, named)
    }

    /// A named option -- `size: 500%` -- consumed if one starts here.
    ///
    /// Options are settings rather than sub-expressions, so the value is taken
    /// as raw text and interpreted by whichever function asked for it. That is
    /// the difference between `mat(a, b)`, where the arguments are mathematics,
    /// and `lr(x, size: 500%)`, where `500%` is a measurement and parsing it as
    /// three symbols would only have to be undone.
    ///
    /// Only names in [`OPTIONS`] are recognised. Without that, `a : b` -- a
    /// perfectly ordinary ratio -- would be read as a named argument called
    /// `a`, and the colon would vanish from the equation.
    fn option(&mut self) -> Option<(String, String)> {
        let at = self.offset();
        let rest = &self.source[at..];
        let name: String = rest.chars().take_while(|c| c.is_alphabetic()).collect();
        if !OPTIONS.contains(&name.as_str()) || !rest[name.len()..].starts_with(':') {
            return None;
        }
        // Past the name and its colon.
        for _ in 0..=name.chars().count() {
            self.bump();
        }
        self.skip_space();

        let mut value = String::new();
        let mut depth = 0usize;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => break,
                ')' => depth -= 1,
                ',' | ';' if depth == 0 => break,
                _ => {}
            }
            value.push(self.bump().expect("peeked"));
        }
        Some((name, value.trim().to_string()))
    }

    /// Parses one argument, stopping at a separator or the closing paren.
    fn sequence_until_separator(&mut self) -> MathNode {
        let mut out: Vec<MathNode> = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None | Some(')') | Some(',') | Some(';') => break,
                _ => {}
            }
            let before = self.offset();
            let grouped = self.peek() == Some('(');
            let Some(node) = self.atom() else { break };
            out.push(node);
            self.postfix(&mut out, grouped);
            if self.offset() == before {
                break;
            }
        }
        match out.len() {
            0 => MathNode::Empty,
            1 => out.into_iter().next().expect("length checked"),
            _ => MathNode::Row(out),
        }
    }

    /// Builds the node a function call means.
    fn call(
        &mut self,
        name: &str,
        pieces: Vec<Piece>,
        options: &[(String, String)],
        start: usize,
        len: usize,
    ) -> MathNode {
        let flat: Vec<MathNode> = arguments_of(&pieces);
        let arg = |i: usize| flat.get(i).cloned().unwrap_or(MathNode::Empty);

        match name {
            // An alphabet applies to everything inside it, however deep.
            _ if alphabet(name).is_some() => {
                MathNode::alphabet(alphabet(name).expect("just matched"), arg(0))
            }
            // A named operator: upright, and spaced as an operator rather than
            // as a product of letters. `op("geo")` is why a reader can tell
            // `geo` from `g e o`.
            "op" => MathNode::classed_node(Class::Op, MathNode::alphabet(Variant::Upright, arg(0))),
            "sqrt" => MathNode::sqrt(arg(0)),
            "root" => MathNode::root(arg(0), arg(1)),
            "frac" => MathNode::fraction(arg(0), arg(1)),
            "lr" => {
                // Stretchy delimiters around whatever is inside. The author
                // writes the delimiters as part of the content, so the first
                // and last symbols are lifted out.
                let stated = option(options, "size");
                let size = stated.as_deref().and_then(multiplier);
                if stated.is_some() && size.is_none() {
                    self.error_with_help(
                        start,
                        len,
                        "`size` must be a multiple of the text size",
                        "write it as `500%` or as `5`",
                    );
                }
                let inner = arg(0);
                match inner {
                    // One delimiter on its own: an opening brace with nothing
                    // to close it, which is what a deck writes when the brace
                    // spans material the equation does not contain.
                    MathNode::Symbol { ch, .. } if is_delimiter(ch) => MathNode::Delimited {
                        left: Some(ch),
                        body: Box::new(MathNode::Empty),
                        right: None,
                        size,
                    },
                    // Parentheses, which the parser has already paired and made
                    // a delimited group of before `lr` sees them. `lr([ x ])`
                    // arrives as a row with a bracket at each end; `lr(( x ))`
                    // arrives as this, and was refused for having no delimiter
                    // at each end -- of all things. It set correctly, since
                    // the group was handed back, and said `error:` twice.
                    MathNode::Delimited { left, body, right, size: inner } => {
                        MathNode::Delimited { left, body, right, size: size.or(inner) }
                    }
                    MathNode::Row(mut items) if items.len() >= 2 => {
                        let left = delimiter_at(items.first());
                        let right = delimiter_at(items.last());
                        if left.is_some() && right.is_some() {
                            items.remove(0);
                            items.pop();
                            return MathNode::Delimited {
                                left,
                                body: Box::new(MathNode::Row(items)),
                                right,
                                size,
                            };
                        }
                        // One end is a delimiter and the other is not. Lifting
                        // the one would stretch a bracket with nothing to
                        // balance it and quietly drop `size` on the floor,
                        // which is the shape of the bug below: something
                        // vanishes and the slide still renders.
                        self.error_with_help(
                            start,
                            len,
                            "`lr` needs a delimiter at each end",
                            "write both, as in `lr([ x/y ])`, or `lr({, size: 500%)` for one alone",
                        );
                        MathNode::Row(items)
                    }
                    // Anything else: `lr(a+b)` used to lift the `a` and the `b`
                    // as though they were brackets, because the test was
                    // "is it a symbol" rather than "is it a delimiter". The
                    // equation then set as a stretched `a`, a plus, and a
                    // stretched `b` -- every character still on the slide and
                    // two of them meaning something else.
                    other => {
                        self.error_with_help(
                            start,
                            len,
                            "`lr` needs a delimiter at each end",
                            "write them as part of the contents, as in `lr([ x/y ])`",
                        );
                        other
                    }
                }
            }
            "hat" => MathNode::accent(arg(0), '\u{0302}'),
            "tilde" => MathNode::accent(arg(0), '\u{0303}'),
            "bar" => MathNode::accent(arg(0), '\u{0304}'),
            "dot" => MathNode::accent(arg(0), '\u{0307}'),
            "vec" | "arrow" => MathNode::accent(arg(0), '\u{20D7}'),
            "overbrace" => MathNode::overbrace(arg(0), flat.get(1).cloned()),
            "underbrace" => MathNode::underbrace(arg(0), flat.get(1).cloned()),
            "limits" => MathNode::limits(arg(0), arg(1), arg(2)),
            "phantom" => MathNode::phantom(arg(0), true),
            "vphantom" => MathNode::phantom(arg(0), false),
            "display" => MathNode::Display(Box::new(arg(0))),
            "mat" => {
                // The head that consumes its separators: `;` starts a row and
                // `,` a column, and neither is set.
                let mut rows = rows_of(&pieces);
                rows.retain(|r| !r.is_empty());
                MathNode::matrix(rows)
            }
            // A name with parentheses that is not a function is a symbol
            // applied to something -- `f(x)`. Keep both.
            other => {
                let head = match unicode::symbol(other) {
                    Some(ch) => MathNode::symbol(ch),
                    None if other.chars().count() == 1 => {
                        MathNode::symbol(other.chars().next().expect("non-empty"))
                    }
                    None if OPERATORS.contains(&other) => MathNode::operator(other),
                    None => {
                        let suggestions = unicode::suggest(other);
                        let help = if suggestions.is_empty() {
                            "check the spelling, or write the character directly".to_string()
                        } else {
                            format!("did you mean {}?", suggestions.join(", "))
                        };
                        self.error_with_help(
                            start,
                            len,
                            format!("unknown function `{other}`"),
                            help,
                        );
                        MathNode::Empty
                    }
                };
                // Written back out as it was read, separators included. They
                // are punctuation here rather than structure: `class_of` gives
                // a comma and a semicolon `Punct`, which is a thin space after
                // and none before -- exactly what `N(mu, sigma^2)` wants.
                let mut row = vec![head, MathNode::symbol('(')];
                for piece in pieces {
                    row.push(match piece {
                        Piece::Arg(node) => node,
                        Piece::Separator(ch) => MathNode::symbol(ch),
                    });
                }
                row.push(MathNode::symbol(')'));
                MathNode::Row(row)
            }
        }
    }

    fn expect(&mut self, want: char, opened: usize) {
        self.skip_space();
        if self.peek() == Some(want) {
            self.bump();
            return;
        }
        self.error_with_help(
            opened,
            1,
            format!("unclosed `{}`", if want == ')' { '(' } else { want }),
            format!("add a `{want}`"),
        );
    }
}

/// One piece of a function's argument list, as written.
///
/// The list is kept in source order, separators and all, because the head
/// decides what a separator *is* and the head is not known until the list has
/// been read. Two readers take it from here: `arguments_of` for a function with
/// a fixed number of arguments, `rows_of` for the one head that divides.
enum Piece {
    /// One argument.
    Arg(MathNode),
    /// A `,` or a `;`, exactly as the author wrote it.
    Separator(char),
}

/// The arguments alone, in order.
fn arguments_of(pieces: &[Piece]) -> Vec<MathNode> {
    pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Arg(node) => Some(node.clone()),
            Piece::Separator(_) => None,
        })
        .collect()
}

/// The pieces as rows of a matrix: `;` starts a row, `,` a column.
///
/// Always at least one row, so a caller can take `rows[0]` without checking; an
/// empty one is dropped by the caller rather than here, since `mat(a;)` having
/// written a second row is a fact about the source and what to do about it is a
/// decision.
fn rows_of(pieces: &[Piece]) -> Vec<Vec<MathNode>> {
    let mut rows: Vec<Vec<MathNode>> = vec![Vec::new()];
    for piece in pieces {
        match piece {
            Piece::Arg(node) => rows.last_mut().expect("always one row").push(node.clone()),
            Piece::Separator(';') => rows.push(Vec::new()),
            Piece::Separator(_) => {}
        }
    }
    rows
}

/// Whether a character may be lifted out of `lr(..)` as a delimiter.
///
/// The spacing classes answer most of it: `Open` and `Close` are exactly the
/// brackets a reader expects to stretch. The bars are the exception, and it is
/// a real one — `lr(|x|)` and `lr(‖v‖)` are delimiters that [`class_of`] calls
/// `Ord` because that is how they *space*, which is a different question from
/// what they enclose.
fn is_delimiter(ch: char) -> bool {
    matches!(crate::class_of(ch), Class::Open | Class::Close)
        || matches!(ch, '|' | '\u{2016}' | '\u{2223}' | '\u{2225}')
}

/// The delimiter at one end of a row, if that end is one.
fn delimiter_at(node: Option<&MathNode>) -> Option<char> {
    match node {
        Some(MathNode::Symbol { ch, .. }) if is_delimiter(*ch) => Some(*ch),
        _ => None,
    }
}

/// Attaches a script to a base.
///
/// Takes away parentheses that were only saying what a fraction is made of.
///
/// In `(a + b)/(c + d)` the parentheses are not mathematics. They are there
/// because a slash binds tighter than a plus, and a written line has no other
/// way to say where the numerator ends; once the bar is drawn it says so
/// itself, and parentheses left in are a second statement of the same thing.
/// So exactly one pair goes, from a numerator or a denominator that is *wholly*
/// a parenthesised group:
///
/// - `((a + b))/c` keeps a pair, because the author wrote two;
/// - `(a + b)^2/c` keeps them, because there they say what is squared -- the
///   node is a script by then and this is never asked;
/// - `f(x)/2` keeps them, being an application and not a group;
/// - `lr((a + b))/c` keeps them, the caller having looked at the source.
///
/// For most of this parser's life they were kept, on the stated ground that
/// parentheses "are part of the mathematics, not punctuation the author wants
/// removed". Around a fraction's operand that is backwards, and it was reported
/// from a proof sheet where `(a + b)/(c + d)` drew both pairs.
fn ungroup(node: MathNode) -> MathNode {
    match node {
        MathNode::Delimited { left: Some('('), body, right: Some(')'), size: None } => {
            match *body {
                MathNode::Row(mut items) if items.len() == 1 => items.remove(0),
                other => other,
            }
        }
        other => other,
    }
}

/// A second script of the other kind joins the first rather than nesting, so
/// `x_i^2` sets both beside the same base instead of scripting the subscript —
/// which is a different formula.
fn attach(marker: char, base: MathNode, script: MathNode) -> MathNode {
    match (marker, base) {
        ('^', MathNode::Script { base, sub: Some(sub), sup: None }) => {
            MathNode::Script { base, sub: Some(sub), sup: Some(Box::new(script)) }
        }
        ('_', MathNode::Script { base, sub: None, sup: Some(sup) }) => {
            MathNode::Script { base, sub: Some(Box::new(script)), sup: Some(sup) }
        }
        ('^', base) => MathNode::superscript(base, script),
        (_, base) => MathNode::subscript(base, script),
    }
}

/// The alphabet a function name selects, if it selects one.
/// The value given for a named option, if it was given.
fn option(options: &[(String, String)], name: &str) -> Option<String> {
    options.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

/// Reads a multiple of the text size: `500%` or `5`.
///
/// `f64::from_str` accepts `inf`, `infinity`, `NaN` and `1e400` — the last
/// silently, as an overflow to infinity. A delimiter of infinite height is a
/// box with no finite coordinates, which is a wrong slide rather than a large
/// one; the same nonsense written as `wide` is already reported, and this makes
/// the two agree.
fn multiplier(value: &str) -> Option<f64> {
    match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f64>().ok().map(|p| p / 100.0),
        None => value.parse::<f64>().ok(),
    }
    .filter(|m| *m > 0.0 && m.is_finite())
}

fn alphabet(name: &str) -> Option<Variant> {
    ALPHABETS.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

/// Re-marks a symbol as an operator, leaving anything else alone.
///
/// What makes `op("geo")` space like `sin` does rather than like three
/// multiplied variables.
#[cfg(test)]
mod tests {
    use super::*;

    fn ok(source: &str) -> MathNode {
        let (node, errors) = parse(source);
        assert!(errors.is_empty(), "unexpected errors in {source:?}: {errors:?}");
        node
    }

    /// Every symbol character in a tree, in order.
    fn symbols(node: &MathNode) -> Vec<char> {
        let mut out = Vec::new();
        collect(node, &mut out);
        out
    }

    fn collect(node: &MathNode, out: &mut Vec<char>) {
        match node {
            MathNode::Symbol { ch, .. } => out.push(*ch),
            MathNode::Text(text) => out.extend(text.chars()),
            MathNode::Row(items) => items.iter().for_each(|n| collect(n, out)),
            MathNode::Fraction { numerator, denominator, .. } => {
                collect(numerator, out);
                collect(denominator, out);
            }
            MathNode::Script { base, sub, sup } => {
                collect(base, out);
                if let Some(s) = sub {
                    collect(s, out);
                }
                if let Some(s) = sup {
                    collect(s, out);
                }
            }
            MathNode::Radical { radicand, index } => {
                if let Some(i) = index {
                    collect(i, out);
                }
                collect(radicand, out);
            }
            MathNode::Classed { node, .. } | MathNode::Alphabet { node, .. } => {
                collect(node, out);
            }
            MathNode::Delimited { left, body, right, .. } => {
                if let Some(l) = left {
                    out.push(*l);
                }
                collect(body, out);
                if let Some(r) = right {
                    out.push(*r);
                }
            }
            MathNode::Limits { base, under, over } => {
                collect(base, out);
                if let Some(u) = under {
                    collect(u, out);
                }
                if let Some(o) = over {
                    collect(o, out);
                }
            }
            MathNode::Accent { base, accent } => {
                collect(base, out);
                out.push(*accent);
            }
            MathNode::Matrix { rows } => {
                rows.iter().flatten().for_each(|n| collect(n, out));
            }
            MathNode::Tagged { node, .. } => collect(node, out),
            _ => {}
        }
    }

    #[test]
    fn a_single_letter_is_a_variable_even_if_it_spells_something() {
        // `a` must be a variable, not the start of a symbol name lookup.
        assert_eq!(symbols(&ok("a")), vec!['a']);
        assert_eq!(symbols(&ok("x y")), vec!['x', 'y']);
    }

    #[test]
    fn a_quotation_is_one_piece_of_prose() {
        // Not a row of symbols each with a class of its own: one `Text`, which
        // layout sets in the text's font and spaces as a single atom.
        let node = ok("\"well-posed\"");
        let text = match &node {
            MathNode::Text(t) => Some(t.as_str()),
            MathNode::Row(items) => match items.as_slice() {
                [MathNode::Text(t)] => Some(t.as_str()),
                _ => None,
            },
            _ => None,
        };
        assert_eq!(text, Some("well-posed"), "{node:?}");
        assert_eq!(node.class(), Class::Ord);
    }

    #[test]
    fn an_escaped_bracket_stands_alone() {
        // `lr(\(, size: 250%)`: one tall parenthesis, opening no group.
        match ok("lr(\\(, size: 250%)") {
            MathNode::Delimited { left, right, size, .. } => {
                assert_eq!(left, Some('('));
                assert_eq!(right, None);
                assert_eq!(size, Some(2.5));
            }
            other => panic!("expected a delimiter, got {other:?}"),
        }
        match ok("lr(\\), size: 250%)") {
            MathNode::Delimited { left, .. } => assert_eq!(left, Some(')')),
            other => panic!("expected a delimiter, got {other:?}"),
        }
        assert_eq!(symbols(&ok("\\(x")), vec!['(', 'x'], "no group is opened");
    }

    #[test]
    fn display_sets_its_content_at_display_size_wherever_it_is() {
        assert!(matches!(ok("display(x/y)"), MathNode::Display(_)));
    }

    #[test]
    fn slash_is_a_slash_and_not_a_fraction() {
        // `sqrt(1 slash 6)`, as Typst writes 1/6 on its side.
        let node = ok("1 slash 6");
        assert_eq!(symbols(&node), vec!['1', '/', '6']);
        assert!(!matches!(node, MathNode::Fraction { .. }));
    }

    #[test]
    fn named_symbols_resolve_from_the_vocabulary() {
        assert_eq!(symbols(&ok("alpha")), vec!['\u{03B1}']);
        assert_eq!(symbols(&ok("integral")), vec!['\u{222B}']);
        assert_eq!(symbols(&ok("sum")), vec!['\u{2211}']);
        assert_eq!(symbols(&ok("arrow.r")), vec!['\u{2192}']);
        assert_eq!(symbols(&ok("infinity")), vec!['\u{221E}']);
    }

    #[test]
    fn a_known_operator_name_is_set_upright() {
        // `sin x` must set `sin` upright, not as three italic variables.
        let node = ok("sin");
        assert_eq!(symbols(&node), vec!['s', 'i', 'n']);
        assert_eq!(node.class(), Class::Op, "the word is an operator");
    }

    #[test]
    fn an_operator_is_one_word_rather_than_three_operators() {
        // The letters set tight against each other like any word; only the
        // word as a whole takes an operator's space. Marking each letter an
        // operator instead spells it out as `l o g`.
        let node = ok("log");
        let MathNode::Classed { node: inner, .. } = &node else { panic!("expected a class") };
        let MathNode::Alphabet { node: letters, .. } = &**inner else { panic!("expected upright") };
        let MathNode::Row(items) = &**letters else { panic!("expected three letters") };
        assert!(items.iter().all(|n| n.class() == Class::Ord), "the letters are ordinary");
    }

    #[test]
    fn lr_takes_parentheses_like_any_other_bracket() {
        // The parser pairs parentheses itself, so `lr` is handed a delimited
        // group rather than a row with a bracket at each end. Found by the
        // proof sheet in `examples/07-maths.rs`: the slide was right and the
        // deck reported an error.
        // `ok` refuses a source that reported anything.
        let wrapped = ok("lr((a/b))");
        assert!(matches!(wrapped, MathNode::Delimited { left: Some('('), right: Some(')'), .. }));
        assert_eq!(wrapped, ok("(a/b)"), "and it is the group it was handed");
        // And a stated size reaches them.
        let sized = ok("lr((a/b), size: 300%)");
        assert!(
            matches!(sized, MathNode::Delimited { size: Some(s), .. } if (s - 3.0).abs() < 1e-9)
        );
    }

    #[test]
    fn parentheses_that_only_say_what_a_fraction_is_made_of_go() {
        let parts = |source: &str| match ok(source) {
            MathNode::Fraction { numerator, denominator, .. } => (*numerator, *denominator),
            other => panic!("{source:?} is a fraction, not {other:?}"),
        };
        let bracketed = |node: &MathNode| matches!(node, MathNode::Delimited { .. });

        // The case it is for: both pairs go, and what is left is what was in
        // them.
        let (top, bottom) = parts("(a + b)/(c + d)");
        assert!(!bracketed(&top) && !bracketed(&bottom));
        assert_eq!(symbols(&top), vec!['a', '+', 'b']);
        assert_eq!(symbols(&bottom), vec!['c', '+', 'd']);
        // One thing in parentheses is that thing, not a row of it.
        assert_eq!(parts("(a)/(b)"), (ok("a"), ok("b")));

        // One pair goes, so two written is one drawn.
        let (top, bottom) = parts("((a + b))/((c + d))");
        assert!(bracketed(&top) && bracketed(&bottom));
        assert_eq!(top, ok("(a + b)"));

        // With an exponent they say what is raised, and stay -- on either side.
        let (top, bottom) = parts("(a + b)^2/(c + d)");
        assert!(matches!(&top, MathNode::Script { base, .. } if bracketed(base)));
        assert!(!bracketed(&bottom));
        let (_, bottom) = parts("a/(c + d)^2");
        assert!(matches!(&bottom, MathNode::Script { base, .. } if bracketed(base)));

        // Asked for by name, they stay; and an application was never a group.
        let (top, _) = parts("lr((a + b))/c");
        assert!(bracketed(&top), "`lr` is how to keep them");
        let (top, _) = parts("f(x)/2");
        assert!(symbols(&top).contains(&'('), "an application keeps its parentheses");

        // Only the operand itself: parentheses further in are untouched, and a
        // second slash has a fraction to its left rather than a group.
        let (top, _) = parts("(a (b + c))/d");
        assert!(symbols(&top).contains(&'('));
        let (top, bottom) = parts("(a)/(b)/(c)");
        assert!(matches!(top, MathNode::Fraction { .. }));
        assert_eq!(bottom, ok("c"));

        // And inside a function's argument, which is parsed by another loop.
        match ok("sqrt((a + b)/(c + d))") {
            MathNode::Radical { radicand, .. } => match *radicand {
                MathNode::Fraction { numerator, .. } => assert!(!bracketed(&numerator)),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_full_stop_after_a_name_is_a_full_stop() {
        // An equation that ends a sentence ends with a dot, and the dot is
        // punctuation: it is drawn, and what came before it is still there.
        for source in ["a = b.", "v = d/t.", "x_i.", "alpha."] {
            let node = ok(source);
            let drawn = symbols(&node);
            assert_eq!(drawn.last(), Some(&'.'), "{source:?} ends with its dot: {drawn:?}");
            assert!(drawn.len() >= 2, "{source:?} kept what the dot followed: {drawn:?}");
        }
        assert!(symbols(&ok("a = b.")).contains(&'b'));
        assert!(symbols(&ok("alpha.")).contains(&'\u{03B1}'));
        // And a dot inside a name still joins it.
        assert_eq!(symbols(&ok("integral.double")), vec!['\u{222C}']);
        assert_eq!(ok("arrow.r"), ok("\u{2192}"));
    }

    #[test]
    fn parentheses_grow_to_hold_what_is_between_them() {
        // A fraction in parentheses the height of a letter is the classic sign
        // of an equation set by something that is not a typesetter.
        assert!(matches!(ok("(a/b)"), MathNode::Delimited { .. }));
        // Function application is not that case and keeps plain parentheses.
        assert!(!matches!(ok("f(x)"), MathNode::Delimited { .. }));
    }

    #[test]
    fn a_comma_is_a_character_rather_than_a_terminator() {
        // `i = 1,2,3,4` is four numbers. Stopping at the first comma dropped
        // three of them and said nothing.
        let chars = symbols(&ok("i=1,2,3,4"));
        assert_eq!(chars.iter().filter(|c| **c == ',').count(), 3, "{chars:?}");
        assert!(chars.contains(&'4'), "{chars:?}");
    }

    #[test]
    fn scripts_attach_to_the_preceding_atom() {
        let sub = ok("x_i");
        assert!(matches!(sub, MathNode::Script { sub: Some(_), sup: None, .. }));
        let sup = ok("x^2");
        assert!(matches!(sup, MathNode::Script { sub: None, sup: Some(_), .. }));
    }

    #[test]
    fn parentheses_group_a_script_and_are_not_set() {
        // `sum_(i=1)^n` sets its lower limit as `i=1`. Checked against the
        // reference renderer: both readings are defensible and only one is
        // what the decks expect to see.
        let node = ok("sum_(i=1)^n");
        assert_eq!(symbols(&node), vec!['\u{2211}', 'i', '=', '1', 'n'], "{node:?}");
    }

    #[test]
    fn parentheses_elsewhere_are_still_set() {
        // The other half of the rule. `(d - m)^2` keeps its parentheses; only
        // a script's own delimiters disappear.
        let set = symbols(&ok("(d - m)^2"));
        assert_eq!(set.first(), Some(&'('), "{set:?}");
        assert!(set.contains(&')'), "{set:?}");
    }

    #[test]
    fn a_grouped_script_may_hold_one_atom_or_many() {
        // `x_(i)` is `x_i`, not a row of one.
        assert_eq!(symbols(&ok("x_(i)")), symbols(&ok("x_i")));
    }

    #[test]
    fn an_unclosed_script_group_is_reported() {
        let (_, errors) = parse("sum_(i=1");
        assert!(!errors.is_empty(), "an unclosed group must be diagnosed");
    }

    #[test]
    fn a_second_script_joins_the_first_rather_than_nesting() {
        // `x_i^2` must put both beside the same base. Nesting would script the
        // subscript, which is a different formula.
        for source in ["x_i^2", "x^2_i"] {
            let node = ok(source);
            let MathNode::Script { base, sub, sup } = node else {
                panic!("{source}: expected a script")
            };
            assert!(sub.is_some() && sup.is_some(), "{source}: both scripts");
            assert!(
                matches!(*base, MathNode::Symbol { ch: 'x', .. }),
                "{source}: the base should still be x"
            );
        }
    }

    #[test]
    fn a_slash_makes_a_fraction() {
        let node = ok("a/b");
        assert!(matches!(node, MathNode::Fraction { .. }));
        assert_eq!(symbols(&node), vec!['a', 'b']);
    }

    #[test]
    fn functions_build_the_constructs_they_name() {
        assert!(matches!(ok("sqrt(x)"), MathNode::Radical { index: None, .. }));
        assert!(matches!(ok("root(3, x)"), MathNode::Radical { index: Some(_), .. }));
        assert!(matches!(ok("frac(a, b)"), MathNode::Fraction { .. }));
        assert!(matches!(ok("hat(x)"), MathNode::Accent { .. }));
        assert!(matches!(ok("vec(v)"), MathNode::Accent { .. }));
        assert!(matches!(ok("mat(a, b; c, d)"), MathNode::Matrix { .. }));
    }

    #[test]
    fn a_matrix_keeps_its_rows_and_columns() {
        let MathNode::Matrix { rows } = ok("mat(a, b; c, d)") else { panic!("expected a matrix") };
        assert_eq!(rows.len(), 2, "two rows");
        assert_eq!(rows[0].len(), 2, "two columns");
        assert_eq!(symbols(&ok("mat(a, b; c, d)")), vec!['a', 'b', 'c', 'd']);
    }

    #[test]
    fn parentheses_are_kept_because_they_are_part_of_the_mathematics() {
        assert_eq!(symbols(&ok("(x)")), vec!['(', 'x', ')']);
    }

    #[test]
    fn digits_group_into_one_number() {
        // `2.31` is one number, not three atoms with a full stop between.
        assert_eq!(symbols(&ok("2.31")), vec!['2', '.', '3', '1']);
    }

    #[test]
    fn an_unknown_name_is_reported_with_a_suggestion() {
        let (_, errors) = parse("integrl");
        let e = errors.first().expect("an error");
        assert!(e.message.contains("unknown symbol `integrl`"), "{}", e.message);
        assert!(
            e.help.as_deref().unwrap_or("").contains("integral"),
            "should suggest: {:?}",
            e.help
        );
    }

    #[test]
    fn a_space_before_a_bracket_is_juxtaposition_not_application() {
        // `f(x)` applies; `f (x)` does not. Without the distinction,
        // `sum_(i=1)^n (a)` reads the `(a)` as arguments to `n` and swallows
        // the summand into the upper limit.
        let applied = ok("f(x)");
        let juxtaposed = ok("f (x)");
        assert_ne!(applied, juxtaposed, "a space must change the reading");

        // And the summation keeps its limit separate from what follows.
        let node = ok("sum_(i=1)^n (a)");
        let MathNode::Row(items) = node else { panic!("expected a row") };
        assert!(items.len() >= 2, "the summand should be its own item: {items:?}");
        assert!(matches!(items[0], MathNode::Script { .. }), "the summation comes first");
    }

    #[test]
    fn a_product_of_variables_is_written_with_a_space() {
        // The rule that makes an unknown symbol name reportable: a multi-letter
        // run is not silently a product.
        assert_eq!(symbols(&ok("x y")), vec!['x', 'y']);
        let (_, errors) = parse("xy");
        assert!(
            errors.iter().any(|e| e.message.contains("unknown symbol `xy`")),
            "a bare run must be reported: {errors:?}"
        );
    }

    #[test]
    fn a_dangling_script_marker_is_reported() {
        let (_, errors) = parse("x^");
        assert!(errors.iter().any(|e| e.message.contains("nothing after `^`")), "{errors:?}");
        let (_, errors) = parse("a/");
        assert!(errors.iter().any(|e| e.message.contains("nothing after `/`")), "{errors:?}");
    }

    #[test]
    fn an_unclosed_parenthesis_is_reported() {
        let (_, errors) = parse("(x");
        assert!(errors.iter().any(|e| e.message.contains("unclosed")), "{errors:?}");
    }

    #[test]
    fn separators_survive_an_ordinary_function_application() {
        // `N(mu, sigma^2)` came out as `N(μσ²)`, silently. The separators were
        // turned into markers for the matrix parser and then deleted, so every
        // comma in every ordinary call went with them.
        let chars = symbols(&ok("N(mu, sigma^2)"));
        assert!(chars.contains(&','), "the comma is part of the notation: {chars:?}");
        assert_eq!(symbols(&ok("max(a, b)")).iter().filter(|c| **c == ',').count(), 1);
        assert!(symbols(&ok("f(x; y)")).contains(&';'), "a semicolon is kept too");
        // Two of them, in the right places, rather than merely present.
        assert_eq!(symbols(&ok("f(a, b, c)")), vec!['f', '(', 'a', ',', 'b', ',', 'c', ')']);
    }

    #[test]
    fn a_separator_in_a_call_is_punctuation() {
        // Which is what puts a thin space after it and none before, the way a
        // reader expects `f(x, y)` to be set.
        let MathNode::Row(items) = ok("max(a, b)") else { panic!("expected a row") };
        let comma = items
            .iter()
            .find(|n| matches!(n, MathNode::Symbol { ch: ',', .. }))
            .expect("the comma survived");
        assert_eq!(comma.class(), Class::Punct);
    }

    #[test]
    fn a_head_that_divides_still_consumes_its_separators() {
        // The other half of the rule: `mat` reads them as structure, so they
        // must not also be set.
        let chars = symbols(&ok("mat(a, b; c, d)"));
        assert_eq!(chars, vec!['a', 'b', 'c', 'd'], "no punctuation is drawn: {chars:?}");
        assert!(!symbols(&ok("frac(a, b)")).contains(&','), "nor by a fraction");
        assert!(!symbols(&ok("root(3, x)")).contains(&','), "nor by a radical");
    }

    #[test]
    fn a_stray_closing_bracket_is_reported_and_the_rest_is_kept() {
        // `f(x)) + y` rendered as `f(x)`: the top-level sequence stopped at the
        // closer and nothing looked at what was left.
        let (node, errors) = parse("f(x)) + y");
        let e = errors.first().expect("an error");
        assert!(e.message.contains("unmatched `)`"), "{errors:?}");
        assert_eq!((e.offset, e.len), (4, 1), "the stray bracket itself");
        let chars = symbols(&node);
        assert!(chars.contains(&'y'), "everything after it still sets: {chars:?}");
        assert_eq!(chars.iter().filter(|c| **c == ')').count(), 1, "and it is not set: {chars:?}");
    }

    #[test]
    fn a_dangling_script_does_not_eat_the_closer() {
        // `(x^)` made `)` the exponent and then reported "unclosed `(`" at
        // offset 0 -- the one bracket that had been closed.
        let (node, errors) = parse("(x^)");
        assert_eq!(errors.len(), 1, "one mistake, one message: {errors:?}");
        assert!(errors[0].message.contains("nothing after `^`"), "{errors:?}");
        assert_eq!((errors[0].offset, errors[0].len), (2, 1), "the caret itself");
        assert_eq!(symbols(&node), vec!['(', 'x', ')'], "the bracket survives");
    }

    #[test]
    fn a_dangling_script_does_not_eat_a_separator() {
        // `mat(a_, b)` made the comma a subscript and came out one column wide.
        let (node, errors) = parse("mat(a_, b)");
        assert!(errors.iter().any(|e| e.message.contains("nothing after `_`")), "{errors:?}");
        assert_eq!(errors[0].offset, 5, "the underscore");
        let MathNode::Matrix { rows } = node else { panic!("expected a matrix") };
        assert_eq!(rows[0].len(), 2, "still two columns: {rows:?}");
    }

    #[test]
    fn a_dangling_script_is_anchored_on_its_marker() {
        // Wherever it is: inside a call, and at the very end of the input,
        // where the offset used to be past the end of the string.
        let (node, errors) = parse("sqrt(x^)");
        assert!(matches!(node, MathNode::Radical { .. }), "the radical is still built");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].offset, 6);

        let (_, errors) = parse("a^");
        assert_eq!((errors[0].offset, errors[0].len), (1, 1), "{errors:?}");

        let (_, errors) = parse("a/");
        assert_eq!((errors[0].offset, errors[0].len), (1, 1), "the slash: {errors:?}");
    }

    #[test]
    fn an_unclosed_bracket_is_anchored_the_same_way_by_both_paths() {
        // A call and a group are parsed by different code and reported the same
        // mistake in two different places: one on the bracket, one on whatever
        // came after it.
        let (_, from_call) = parse("sqrt(x");
        let (_, from_group) = parse("(x");
        assert_eq!(from_call[0].message, "unclosed `(`", "{from_call:?}");
        assert_eq!((from_call[0].offset, from_call[0].len), (4, 1), "the bracket");
        assert_eq!(from_group[0].message, "unclosed `(`", "{from_group:?}");
        assert_eq!((from_group[0].offset, from_group[0].len), (0, 1));
    }

    #[test]
    fn an_error_names_the_symbol_rather_than_the_whole_equation() {
        // What the presenter reads. Quoting the expression alone is no help in
        // a long one: it names everything, and so says nothing.
        let source = "f(x)) + y";
        let (_, errors) = parse(source);
        assert_eq!(errors[0].context(source), "in `f(x)) + y`, at `)`");
        let (_, errors) = parse("x^");
        assert_eq!(errors[0].context("x^"), "in `x^`, at `^`");
    }

    #[test]
    fn a_context_that_cannot_be_taken_is_still_a_sentence() {
        // §34 forbids a panic on malformed input, and a diagnostic is the last
        // place that should produce one. A zero-length range points between
        // characters; an offset inside a multi-byte character is not a range at
        // all.
        let between = MathError { message: "m".into(), help: None, offset: 2, len: 0 };
        assert_eq!(between.context("ab"), "in `ab`, after `ab`");
        let at_start = MathError { message: "m".into(), help: None, offset: 0, len: 0 };
        assert_eq!(at_start.context("ab"), "in `ab`");
        let mid_character = MathError { message: "m".into(), help: None, offset: 1, len: 1 };
        assert_eq!(mid_character.context("α"), "in `α`");
    }

    #[test]
    fn parsing_never_hangs_or_panics() {
        // §34, as a property. Each of these is malformed differently.
        for source in [
            "",
            "(",
            ")",
            "_",
            "^",
            "/",
            "((((",
            "))))",
            "x_",
            "sqrt(",
            "mat(",
            ",,,",
            ";;;",
            "alpha_",
            "1.2.3",
            "sqrt()",
            "unknown_thing",
            // Added with the fixes above, so that a stray closer, a script
            // that reaches a separator and an argument list of nothing but
            // punctuation stay bounded.
            "f(x))",
            "(x^)",
            "mat(a_,",
            "a/)",
            "^)",
            "f(,)",
            "f(;;)",
            ")))x(((",
            "x^)))",
        ] {
            let (node, _) = parse(source);
            let _ = symbols(&node);
        }
    }

    #[test]
    fn parsing_survives_a_generated_sweep() {
        // The list above is a set of cases somebody thought of, which is
        // exactly the wrong shape for a §34 property: the input that hangs the
        // parser is the one nobody thought of. This generates instead, and
        // bounds the clock so that "did not panic" cannot quietly mean "has not
        // finished".
        //
        // Run on a thread of its own with a stack smaller than a test harness
        // gives, so that recursion which merely *fits* on a generous stack
        // still shows up here.
        let worker = std::thread::Builder::new()
            .name("maths-sweep".into())
            .stack_size(2 << 20)
            .spawn(|| {
                let start = std::time::Instant::now();
                let mut cases: Vec<String> = Vec::new();

                // A ladder of nesting depths, in four bracketing styles.
                for depth in [1usize, 2, 4, 8, 16, 32, 63, 64, 65, 128, 1024, 5000] {
                    cases.push("(".repeat(depth));
                    cases.push(format!("{}x{}", "(".repeat(depth), ")".repeat(depth)));
                    cases.push("sqrt(".repeat(depth));
                    cases.push("lr(".repeat(depth));
                    cases.push("x^(".repeat(depth));
                    cases.push("mat(".repeat(depth));
                }

                // Long inputs that are not nested: the other way to be big.
                cases.push("x+".repeat(20_000));
                cases.push("1".repeat(20_000));
                cases.push("alpha ".repeat(5_000));
                cases.push("_".repeat(5_000));
                cases.push("\"".repeat(5_000));
                cases.push(",".repeat(5_000));

                // Every character class this parser branches on, alone, doubled,
                // and against a letter on each side. Control characters and
                // non-ASCII included: `skip_space`, `is_alphabetic` and
                // `char_indices` all behave differently for them, and an offset
                // taken mid-character is how a diagnostic panics (§34).
                let alphabet: Vec<char> = ('\u{0}'..='\u{20}')
                    .chain("()[]{}^_/,;:\"'\\|+-*=<>%#@!?~`$&0189aAzZ".chars())
                    .chain(['\u{7F}', 'α', 'Ω', '∫', '\u{200B}', '\u{FE0F}', '😀', '\u{10FFFF}'])
                    .collect();
                for &ch in &alphabet {
                    cases.push(ch.to_string());
                    cases.push(format!("{ch}{ch}"));
                    cases.push(format!("x{ch}y"));
                    cases.push(format!("sqrt({ch})"));
                    cases.push(format!("lr({ch}x{ch})"));
                    cases.push(format!("x^{ch}_{ch}"));
                }

                // Unterminated text, and the `size:` option grammar, which is
                // the one place a value is read as raw characters rather than
                // as mathematics.
                for tail in ["", "x", "x\"", "\"", "x\" y", "\"\"\"", "x\"y\"z\""] {
                    cases.push(format!("\"{tail}"));
                    cases.push(format!("op(\"{tail}"));
                }
                for value in [
                    "", " ", "500%", "%", "%%", "5", "-5", "0", "inf", "NaN", "1e400", "1e-400",
                    "wide", "(", "(5)", "5,", "5;", ":", "size:", "500%%", "\u{221E}",
                ] {
                    for head in ["lr({", "lr([x]", "sqrt(x", "f(x"] {
                        cases.push(format!("{head}, size: {value})"));
                        cases.push(format!("{head}, size:{value}"));
                    }
                }

                for source in &cases {
                    let (node, errors) = parse(source);
                    let _ = symbols(&node);
                    // Every offset a diagnostic carries must land on a
                    // character boundary, or quoting it panics.
                    for error in &errors {
                        let _ = error.context(source);
                    }
                }
                assert!(
                    start.elapsed().as_secs() < 20,
                    "the sweep took {:?}; something is superlinear",
                    start.elapsed()
                );
            })
            .expect("spawn");
        worker.join().expect("the sweep overflowed a small stack or panicked");
    }

    #[test]
    fn a_delimiter_may_be_given_a_height_of_its_own() {
        // The reference deck writes `lr({, size: 500%)`: a brace that spans a
        // block of prose beside the equation. Stretching to the contents cannot
        // express that, because there are none.
        let node = ok("lr({, size: 500%)");
        match node {
            MathNode::Delimited { left, right, size, .. } => {
                assert_eq!(left, Some('{'));
                assert_eq!(right, None, "one delimiter, not a pair");
                assert_eq!(size, Some(5.0), "500% is five times the size");
            }
            other => panic!("expected a delimiter, got {other:?}"),
        }
    }

    #[test]
    fn a_bare_multiple_says_the_same_as_a_percentage() {
        let (a, b) = (ok("lr({, size: 5)"), ok("lr({, size: 500%)"));
        assert_eq!(a, b);
    }

    #[test]
    fn delimiters_without_a_size_still_stretch_to_their_contents() {
        // The ordinary case, which must not have acquired a height.
        match ok("lr([ (x)/(y) ])") {
            MathNode::Delimited { size, .. } => assert_eq!(size, None),
            other => panic!("expected a delimiter, got {other:?}"),
        }
    }

    #[test]
    fn a_colon_in_an_equation_is_still_a_colon() {
        // Named options are recognised by name, so an ordinary ratio cannot be
        // mistaken for one. `a : b` has to keep its colon.
        assert!(symbols(&ok("f(a : b)")).contains(&':'), "the colon survives");
    }

    #[test]
    fn a_size_that_is_not_a_measurement_is_reported() {
        let (_, errors) = parse("lr({, size: wide)");
        assert!(!errors.is_empty(), "a nonsense size should be diagnosed");
        assert!(
            errors[0].help.as_deref().unwrap_or_default().contains("500%"),
            "the help should show what a size looks like: {errors:?}"
        );
    }

    #[test]
    fn nesting_past_the_cap_is_reported_rather_than_overflowing_the_stack() {
        // Five thousand open brackets is a stack overflow, which aborts: no
        // diagnostic, no partial equation, nothing §34 can report. Run on a
        // thread with a stack small enough that unbounded recursion is certain
        // to hit it.
        let worker = std::thread::Builder::new()
            .name("deep-maths-parse".into())
            .stack_size(2 << 20)
            .spawn(|| {
                // `x^(` is here because it was the one form the first version
                // of the cap missed: it enters `atom` for the `x`, which
                // returns before the bracket is read, so the depth that frame
                // counted has been given back by the time `postfix_scripts`
                // recurses into `sequence`.
                for source in
                    ["(".repeat(5000), "(x".repeat(5000), "f(".repeat(5000), "x^(".repeat(5000)]
                {
                    let start = std::time::Instant::now();
                    let (node, errors) = parse(&source);
                    let _ = symbols(&node);
                    assert!(
                        errors.iter().any(|e| e.message.contains("nested too deeply")),
                        "no depth diagnostic for {:?}: {errors:?}",
                        &source[..20]
                    );
                    assert!(
                        errors.iter().filter(|e| e.message.contains("nested too deeply")).count()
                            == 1,
                        "the cap should be reported once, not once per bracket"
                    );
                    assert!(start.elapsed().as_secs() < 5, "parsing did not terminate promptly");
                }
            })
            .expect("spawn");
        worker.join().expect("parsing overflowed a small stack");
    }

    #[test]
    fn an_equation_may_still_nest_as_deeply_as_anyone_writes_one() {
        // The other side of the cap. Thirty brackets is already far past
        // anything readable, and must still parse without a word.
        let source = format!("{}x{}", "(".repeat(30), ")".repeat(30));
        let node = ok(&source);
        assert!(symbols(&node).contains(&'x'));
    }

    #[test]
    fn a_marker_with_nothing_before_it_is_reported() {
        // The module doc listed these as reported for as long as they were not.
        // `^x` set a literal caret: every character on the slide, and one of
        // them meaning something it does not mean.
        for (source, marker) in [("^2", '^'), ("_i", '_'), ("/2", '/')] {
            let (_, errors) = parse(source);
            assert!(
                errors.iter().any(|e| e.message == format!("nothing before `{marker}`")),
                "{source:?} was not reported: {errors:?}"
            );
            assert_eq!(errors[0].offset, 0, "the diagnostic should point at the marker");
        }
        // And the ordinary uses are untouched.
        for source in ["x^2", "x_i", "a/b", "x_i^2", "sum_(i=1)^n"] {
            let _ = ok(source);
        }
    }

    #[test]
    fn lr_lifts_delimiters_and_nothing_else() {
        // `lr(a+b)` lifted the `a` and the `b` as though they were brackets,
        // because the test was "is it a symbol". A stretched variable is not a
        // rendering fault anybody looks twice at, which is what makes it worth
        // a diagnostic.
        let (node, errors) = parse("lr(a+b)");
        assert!(
            !matches!(node, MathNode::Delimited { .. }),
            "a and b are not delimiters: {node:?}"
        );
        assert!(!errors.is_empty(), "and it should say so");
        assert!(errors[0].message.contains("delimiter at each end"), "{errors:?}");

        // The bars are delimiters even though they space as ordinary symbols.
        for source in ["lr(|x|)", "lr([ x/y ])", "lr({ x })", "lr(\u{2016}v\u{2016})"] {
            match ok(source) {
                MathNode::Delimited { left, right, .. } => {
                    assert!(left.is_some() && right.is_some(), "{source}");
                }
                other => panic!("{source} should be delimited, got {other:?}"),
            }
        }
    }

    #[test]
    fn one_delimiter_of_a_pair_is_reported_rather_than_dropped() {
        // Only one end is a bracket, so there is no pair to stretch. What used
        // to happen: the row came back unchanged, the size was discarded, and
        // the equation rendered a brace of ordinary height with nothing saying
        // the `500%` had been ignored.
        let (node, errors) = parse("lr([ x, size: 500%)");
        assert!(!errors.is_empty(), "silently dropped: {node:?}");
        assert!(errors.iter().any(|e| e.message.contains("delimiter at each end")), "{errors:?}");
    }

    #[test]
    fn a_size_that_is_not_a_finite_number_is_reported() {
        // `f64::from_str` takes `inf` and overflows `1e400` to infinity without
        // complaint. A delimiter of infinite height has no finite coordinates,
        // which is a wrong slide rather than a large one -- and `size: wide` is
        // already reported, so these were the same nonsense with two answers.
        for value in ["inf", "infinity", "1e400", "NaN", "-5", "0"] {
            let (_, errors) = parse(&format!("lr({{, size: {value})"));
            assert!(!errors.is_empty(), "`size: {value}` was accepted");
            assert!(
                errors[0].message.contains("multiple of the text size"),
                "`size: {value}`: {errors:?}"
            );
        }
        // And the finite ones still work.
        assert_eq!(multiplier("500%"), Some(5.0));
        assert_eq!(multiplier("2.5"), Some(2.5));
    }

    #[test]
    fn a_real_equation_from_the_decks_idiom_parses() {
        let node = ok("integral_0^infinity f(x) dif x");
        let chars = symbols(&node);
        assert!(chars.contains(&'\u{222B}'), "the integral: {chars:?}");
        assert!(chars.contains(&'\u{221E}'), "the infinity: {chars:?}");
        assert!(chars.contains(&'0'), "the lower limit");
    }
}
