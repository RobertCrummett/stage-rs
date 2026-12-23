//! Atom classes and the spacing between them.
//!
//! `a+b` is not `a b` with a plus in the middle. In `x + y` the plus is a
//! *binary operator* and takes a medium space either side; in `-x` the same
//! character is a sign and takes none. In `f(x)` there is no space before the
//! parenthesis, but in `x = (y)` there is one after the relation. Getting this
//! wrong is the single most visible way for mathematics to look amateur, and it
//! is invisible in a character-by-character rendering that only tracks
//! advances.
//!
//! The mechanism is TeX's, and it has survived unchanged for forty years
//! because it is right: every atom has a *class*, and the space between two
//! adjacent atoms is looked up from their classes.
//!
//! # Units
//!
//! Spaces are in *mu*, math units, where 18 mu is one em of the current style's
//! font. Expressing them relative to the em is what makes a formula scale
//! correctly into a superscript.

use crate::Style;

/// What kind of thing an atom is, for spacing purposes.
///
/// This is the same partition TeX uses. It is about *typography*, not about
/// meaning: `\cup` is a binary operator and `\subset` a relation because of how
/// they are set, not because of set theory.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub enum Class {
    /// An ordinary symbol: a variable, a digit, a Greek letter.
    #[default]
    Ord,
    /// A large operator: sum, product, integral.
    Op,
    /// A binary operator: plus, minus, times.
    Bin,
    /// A relation: equals, less-than, subset, arrow.
    Rel,
    /// An opening delimiter.
    Open,
    /// A closing delimiter.
    Close,
    /// Punctuation: comma, semicolon.
    Punct,
    /// A composite subformula — a fraction, or anything in delimiters.
    Inner,
    /// The differential `d` of `integral f(x) dif x`: an operator on its left,
    /// so it stands a thin space off what it follows, and ordinary on its
    /// right, so it closes up to its variable. `dif x` is one thing; spaced as
    /// an operator on both sides it read "d x". TeX writes it
    /// `\mathop{}\!\mathrm{d}x` for the same reason.
    Diff,
}

/// A spacing amount, in math units.
///
/// Named rather than numeric because the names are what the rules are written
/// in, and because three of the four are conditional on style.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Space {
    /// No space.
    None,
    /// Thin space: 3 mu. Applied at every style.
    Thin,
    /// Medium space: 4 mu. Suppressed in script styles.
    Medium,
    /// Thick space: 5 mu. Suppressed in script styles.
    Thick,
}

impl Space {
    /// The width in math units, given the style.
    ///
    /// Medium and thick spaces vanish in script styles. A superscript is
    /// already small and tight; keeping full spacing there makes it look
    /// detached from its base.
    pub fn mu(self, style: Style) -> f64 {
        let script = matches!(style.level, crate::Level::Script | crate::Level::ScriptScript);
        match self {
            Self::None => 0.0,
            Self::Thin => 3.0,
            Self::Medium if !script => 4.0,
            Self::Thick if !script => 5.0,
            _ => 0.0,
        }
    }

    /// The width in points, given the style and the em size it applies to.
    pub fn points(self, style: Style, em_pt: f64) -> f64 {
        self.mu(style) / 18.0 * em_pt
    }
}

/// The space between two adjacent atoms.
///
/// TeX's table, transcribed. The asymmetries are deliberate and are what makes
/// mathematics read correctly:
///
/// - `Bin` takes a medium space on both sides, but **only when it really is
///   binary**. Deciding that is [`resolve_binary`]'s job, not this table's.
/// - `Open` takes nothing after it and `Close` nothing before it, so `(x)`
///   closes up while `x + (y)` still spaces around the plus.
/// - `Punct` takes a thin space *after* and none before, which is why `f(x, y)`
///   sets correctly.
/// - `Op` takes a thin space after it, so `\sin x` is not `sinx`.
/// - `Diff`, the differential, is an `Op` to whatever is on its left and an
///   `Ord` to whatever is on its right: `f(x) dif x` has its thin space before
///   the `d` and none after it.
pub fn spacing(left: Class, right: Class) -> Space {
    use Class::*;
    use Space::*;
    let left = if left == Diff { Ord } else { left };
    let right = if right == Diff { Op } else { right };
    match (left, right) {
        // An ordinary atom against the world.
        (Ord, Op) | (Op, Ord) | (Op, Op) => Thin,
        (Ord, Bin) | (Bin, Ord) | (Op, Bin) | (Bin, Op) => Medium,
        (Ord, Rel) | (Rel, Ord) | (Op, Rel) | (Rel, Op) => Thick,
        (Ord, Inner) | (Inner, Ord) => Thin,

        // Openings close up to what follows; closings to what precedes.
        (Open, _) => None,
        (_, Close) => None,
        (Close, Op) => Thin,
        (Close, Bin) | (Bin, Open) => Medium,
        (Close, Rel) | (Rel, Open) => Thick,
        (Close, Inner) => Thin,

        // Binary operators against delimiters and subformulae.
        (Bin, Inner) | (Inner, Bin) => Medium,
        (Rel, Inner) | (Inner, Rel) => Thick,
        (Op, Inner) => Thin,
        (Inner, Op) => Thin,
        (Inner, Open) => Thin,
        (Inner, Inner) => Thin,

        // Punctuation: a thin space after, nothing before.
        (Punct, _) => Thin,
        (_, Punct) => None,

        // A binary operator cannot follow a relation or another binary; that
        // is what `resolve_binary` prevents, and if it happens anyway the safe
        // answer is no extra space rather than a double gap.
        (Rel, Bin) | (Bin, Rel) | (Bin, Bin) | (Rel, Rel) => None,

        // Everything else -- ordinary against ordinary, delimiters against
        // ordinary -- closes up.
        _ => None,
    }
}

/// Reclassifies `Bin` atoms that are not actually binary.
///
/// The minus in `-x` is a sign, not a subtraction, and must not take a medium
/// space on its left. TeX's rule: a `Bin` becomes `Ord` when it is first in the
/// row, or when the atom before it is an `Op`, `Bin`, `Rel`, `Open` or `Punct`
/// — that is, whenever there is nothing on the left for it to operate on.
///
/// Additionally a `Rel`, `Close` or `Punct` immediately after a `Bin` demotes
/// that `Bin`, since `x +) ` has nothing on the right either.
///
/// This is a rewrite of the class sequence rather than a spacing decision,
/// which is why it happens before [`spacing`] is consulted.
///
/// The rewrite is **sequential and in place**, so a demotion changes what the
/// next atom sees. In `+ + y` the first plus is demoted for having nothing on
/// its left, and the second therefore follows an *ordinary* atom and stays
/// binary. That is TeX's behaviour, and it looks like a bug until worked
/// through, so it has a test of its own.
pub fn resolve_binary(classes: &mut [Class]) {
    use Class::*;
    for i in 0..classes.len() {
        if classes[i] != Bin {
            continue;
        }
        let demote_left = match i.checked_sub(1).map(|p| classes[p]) {
            None => true, // nothing on the left at all
            Some(Op | Bin | Rel | Open | Punct) => true,
            Some(_) => false,
        };
        let demote_right = matches!(classes.get(i + 1), None | Some(Rel | Close | Punct));
        if demote_left || demote_right {
            classes[i] = Ord;
        }
    }
}

/// The class of a character, by Unicode range and by known membership.
///
/// A default rather than an authority: the source language should be able to
/// override it, because a symbol's class is sometimes an authorial choice. What
/// this must get right is the common case, so an author never has to think
/// about spacing for ordinary mathematics.
pub fn class_of(ch: char) -> Class {
    use Class::*;
    match ch {
        // Relations.
        '=' | '<' | '>' | '\u{2260}' | '\u{2264}' | '\u{2265}' | '\u{2261}' | '\u{2248}'
        | '\u{221D}' | '\u{2245}' | '\u{223C}' | '\u{2208}' | '\u{2209}' | '\u{2282}'
        | '\u{2283}' | '\u{2286}' | '\u{2287}' | '\u{22A2}' | '\u{22A8}' | '\u{226A}'
        | '\u{226B}' | '\u{2250}' => Rel,

        // Binary operators.
        '+' | '\u{2212}' | '\u{00B1}' | '\u{2213}' | '\u{00D7}' | '\u{00F7}' | '\u{22C5}'
        | '\u{2218}' | '\u{2229}' | '\u{222A}' | '\u{2227}' | '\u{2228}' | '\u{2295}'
        | '\u{2296}' | '\u{2297}' | '\u{2298}' | '\u{2299}' | '\u{2216}' | '\u{22C6}' => Bin,

        // ASTERISK OPERATOR, which an author's `*` becomes (`math_char`): a
        // convolution `f * g`, set with a medium space either side as `+` is.
        // Alone in a script, `X^*`, it is first in its row and so ordinary.
        '\u{2217}' => Bin,

        // '-' is written as HYPHEN-MINUS in source but means MINUS SIGN here.
        '-' => Bin,

        // Large operators.
        '\u{2211}' | '\u{220F}' | '\u{2210}' | '\u{222B}' | '\u{222C}' | '\u{222D}'
        | '\u{222E}' | '\u{22C2}' | '\u{22C3}' | '\u{2A00}' | '\u{2A01}' | '\u{2A02}' => Op,

        // Delimiters.
        '(' | '[' | '{' | '\u{27E8}' | '\u{2308}' | '\u{230A}' | '\u{2223}' => Open,
        ')' | ']' | '}' | '\u{27E9}' | '\u{2309}' | '\u{230B}' => Close,

        // Punctuation. A full stop is ordinary: it ends a sentence containing
        // mathematics far more often than it separates arguments.
        ',' | ';' => Punct,

        // Arrows are relations.
        c if ('\u{2190}'..='\u{21FF}').contains(&c) => Rel,
        // Supplemental arrows, likewise.
        c if ('\u{27F0}'..='\u{27FF}').contains(&c) => Rel,
        c if ('\u{2900}'..='\u{297F}').contains(&c) => Rel,

        _ => Ord,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Level;

    #[test]
    fn a_differential_stands_off_what_it_follows_and_closes_up_to_its_variable() {
        // `f(x) dif x`: a thin space between the parenthesis and the d, none
        // between the d and the x.
        assert_eq!(spacing(Class::Close, Class::Diff), Space::Thin);
        assert_eq!(spacing(Class::Ord, Class::Diff), Space::Thin);
        assert_eq!(spacing(Class::Diff, Class::Ord), Space::None);
        // and against a binary operator it is an ordinary operand either way
        assert_eq!(spacing(Class::Diff, Class::Bin), Space::Medium);
        assert_eq!(spacing(Class::Bin, Class::Diff), Space::Medium);
    }

    #[test]
    fn a_leading_minus_is_a_sign_not_a_subtraction() {
        // The single most visible spacing rule. `-x` must close up.
        let mut classes = vec![Class::Bin, Class::Ord];
        resolve_binary(&mut classes);
        assert_eq!(classes[0], Class::Ord, "a leading minus is a sign");
    }

    #[test]
    fn a_minus_between_operands_stays_binary() {
        let mut classes = vec![Class::Ord, Class::Bin, Class::Ord];
        resolve_binary(&mut classes);
        assert_eq!(classes[1], Class::Bin);
        assert_eq!(spacing(Class::Ord, Class::Bin), Space::Medium);
    }

    #[test]
    fn a_sign_after_a_relation_or_an_opening_is_demoted() {
        // `x = -y` and `(-y)`: in both, the minus has nothing on its left.
        for before in [Class::Rel, Class::Open, Class::Op, Class::Punct] {
            let mut classes = vec![before, Class::Bin, Class::Ord];
            resolve_binary(&mut classes);
            assert_eq!(classes[1], Class::Ord, "after {before:?}");
        }
        // But after an ordinary atom or a closing it is genuinely binary.
        for before in [Class::Ord, Class::Close, Class::Inner] {
            let mut classes = vec![before, Class::Bin, Class::Ord];
            resolve_binary(&mut classes);
            assert_eq!(classes[1], Class::Bin, "after {before:?}");
        }
    }

    #[test]
    fn the_rewrite_is_sequential_so_a_demotion_changes_what_follows() {
        // `x + + y`: the second plus follows a genuine binary and is demoted.
        let mut classes = vec![Class::Ord, Class::Bin, Class::Bin, Class::Ord];
        resolve_binary(&mut classes);
        assert_eq!(classes[1], Class::Bin, "the first plus is binary");
        assert_eq!(classes[2], Class::Ord, "the second is a sign on y");

        // `+ + y`: the *first* plus is demoted for having nothing on its left,
        // so the second now follows an ordinary atom and is genuinely binary.
        // This is TeX's behaviour and it falls out of rewriting in place --
        // worth a test because it looks like a bug until you work it through.
        let mut classes = vec![Class::Bin, Class::Bin, Class::Ord];
        resolve_binary(&mut classes);
        assert_eq!(classes[0], Class::Ord);
        assert_eq!(classes[1], Class::Bin);
    }

    #[test]
    fn a_trailing_binary_is_demoted_too() {
        // `x +` has nothing on the right to operate on.
        let mut classes = vec![Class::Ord, Class::Bin];
        resolve_binary(&mut classes);
        assert_eq!(classes[1], Class::Ord);
    }

    #[test]
    fn delimiters_close_up_to_their_contents() {
        // `f(x)` must not have gaps inside the parentheses.
        assert_eq!(spacing(Class::Open, Class::Ord), Space::None);
        assert_eq!(spacing(Class::Ord, Class::Close), Space::None);
        assert_eq!(spacing(Class::Ord, Class::Open), Space::None);
    }

    #[test]
    fn punctuation_spaces_after_and_not_before() {
        // `f(x, y)`, never `f(x , y)`.
        assert_eq!(spacing(Class::Ord, Class::Punct), Space::None);
        assert_eq!(spacing(Class::Punct, Class::Ord), Space::Thin);
    }

    #[test]
    fn relations_get_the_widest_space() {
        assert_eq!(spacing(Class::Ord, Class::Rel), Space::Thick);
        assert_eq!(spacing(Class::Rel, Class::Ord), Space::Thick);
        // Wider than a binary operator, which is wider than an operator.
        assert!(Space::Thick.mu(Style::DISPLAY) > Space::Medium.mu(Style::DISPLAY));
        assert!(Space::Medium.mu(Style::DISPLAY) > Space::Thin.mu(Style::DISPLAY));
    }

    #[test]
    fn medium_and_thick_spaces_vanish_in_scripts_but_thin_does_not() {
        let script = Style::new(Level::Script, false);
        assert_eq!(Space::Medium.mu(script), 0.0);
        assert_eq!(Space::Thick.mu(script), 0.0);
        assert_eq!(Space::Thin.mu(script), 3.0, "thin survives at every style");
    }

    #[test]
    fn mu_is_eighteenths_of_an_em() {
        // The definition, and the reason spacing scales correctly into a
        // superscript rather than staying at its outer size.
        assert!((Space::Thin.points(Style::DISPLAY, 18.0) - 3.0).abs() < 1e-12);
        assert!((Space::Thick.points(Style::DISPLAY, 36.0) - 10.0).abs() < 1e-12);
    }

    #[test]
    fn common_characters_get_the_class_a_reader_expects() {
        assert_eq!(class_of('x'), Class::Ord);
        assert_eq!(class_of('3'), Class::Ord);
        assert_eq!(class_of('\u{03B1}'), Class::Ord, "Greek letters are ordinary");
        assert_eq!(class_of('+'), Class::Bin);
        assert_eq!(class_of('-'), Class::Bin);
        assert_eq!(class_of('='), Class::Rel);
        assert_eq!(class_of('\u{2264}'), Class::Rel);
        assert_eq!(class_of('\u{2211}'), Class::Op);
        assert_eq!(class_of('\u{222B}'), Class::Op);
        assert_eq!(class_of('('), Class::Open);
        assert_eq!(class_of(')'), Class::Close);
        assert_eq!(class_of(','), Class::Punct);
        assert_eq!(class_of('\u{2192}'), Class::Rel, "arrows are relations");
        assert_eq!(class_of('\u{21D2}'), Class::Rel);
        assert_eq!(class_of('.'), Class::Ord, "a full stop ends a sentence");
    }

    #[test]
    fn the_table_is_total_and_never_panics() {
        // Every pair must resolve. A missing arm would be a panic in the middle
        // of a talk (§34).
        let all = [
            Class::Ord,
            Class::Op,
            Class::Bin,
            Class::Rel,
            Class::Open,
            Class::Close,
            Class::Punct,
            Class::Inner,
        ];
        for &a in &all {
            for &b in &all {
                let s = spacing(a, b);
                assert!(s.mu(Style::DISPLAY) >= 0.0, "{a:?} {b:?}");
            }
        }
    }
}
