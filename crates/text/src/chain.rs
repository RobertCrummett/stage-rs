//! Per-codepoint font fallback, ordered by what the text *is* rather than by a
//! single global priority list.
//!
//! §6 requires a fallback chain: no font covers everything the reference decks
//! contain. Arial has Latin and Greek, New Computer Modern Math has the
//! mathematical operators, Segoe UI Emoji has the emoji.
//!
//! The obvious implementation — one ordered list, first font that covers the
//! character wins — is wrong, and it fails quietly. Arial covers U+222B
//! INTEGRAL, U+2211 N-ARY SUMMATION, U+221A SQUARE ROOT, U+221E INFINITY and
//! U+2260 NOT EQUAL TO. With Arial first, an equation draws its operators from
//! Arial and reaches the maths font only for the few characters Arial happens
//! to lack, such as U+210B SCRIPT CAPITAL H. The result is one equation set in
//! two typefaces, with no error and no diagnostic — a defect that only shows
//! up visually, which is how it was found.
//!
//! So resolution takes the *role* of the run. A run of mathematics prefers
//! fonts registered for [`Role::Math`]; a run of prose prefers [`Role::Text`].
//! Every font in the chain stays reachable afterwards, so preference changes
//! which font wins a contested character without ever narrowing coverage.

use crate::name;
use crate::{Font, GlyphId, Variation};

/// What a font is registered to serve.
///
/// A role is a preference, not a restriction: a font registered for `Math` is
/// still consulted for prose once the text fonts have been tried.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Role {
    /// Prose: the body typeface of the presentation.
    Text,
    /// Mathematics: operators, symbols and mathematical alphabets.
    Math,
    /// Emoji and pictographs.
    Emoji,
    /// No particular affinity. Consulted after the preferred role, in order.
    Fallback,
}

/// Which cut of a typeface a run wants.
///
/// Separate from [`Role`] because the two are independent: a run is *both*
/// prose and bold, and asking for one must not lose the other. Keeping them
/// apart is also what lets a chain with no bold cut fall back to the regular
/// one rather than to a different typeface entirely.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Cut {
    /// Heavier than regular.
    pub bold: bool,
    /// Sloped.
    pub italic: bool,
}

impl Cut {
    /// The plain cut.
    pub const REGULAR: Self = Self { bold: false, italic: false };
    /// Bold.
    pub const BOLD: Self = Self { bold: true, italic: false };
    /// Italic.
    pub const ITALIC: Self = Self { bold: false, italic: true };
    /// Bold italic.
    pub const BOLD_ITALIC: Self = Self { bold: true, italic: true };

    /// Creates a variant.
    pub fn new(bold: bool, italic: bool) -> Self {
        Self { bold, italic }
    }

    /// How far this cut is from the one asked for.
    ///
    /// Lower is better. A mismatch in weight and slope costs the same, so a
    /// chain holding regular and bold-italic answers a request for italic with
    /// whichever is nearer rather than always the first.
    fn distance(self, want: Self) -> u8 {
        u8::from(self.bold != want.bold) + u8::from(self.italic != want.italic)
    }

    /// How it would be written, for diagnostics.
    pub fn describe(self) -> &'static str {
        match (self.bold, self.italic) {
            (false, false) => "regular",
            (true, false) => "bold",
            (false, true) => "italic",
            (true, true) => "bold italic",
        }
    }
}

/// Where a character came from.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Resolved {
    /// Index into the chain, for [`FontChain::font`].
    pub font: usize,
    /// The glyph within that font.
    pub glyph: GlyphId,
}

/// An ordered set of fonts with roles.
///
/// Fonts are borrowed, so the caller owns the file bytes and the chain stays
/// cheap to build, clone and reorder.
#[derive(Clone, Default)]
pub struct FontChain<'a> {
    entries: Vec<Entry<'a>>,
}

/// One font in a chain, with everything known about why it is there.
#[derive(Clone)]
struct Entry<'a> {
    font: Font<'a>,
    role: Role,
    cut: Cut,
    /// The family name the font was asked for under, when it was asked for by
    /// name.
    ///
    /// The *requested* name rather than the one in the font's own `name` table.
    /// A deck says `font("Times New Roman")` and must be answered by whatever
    /// the machine produced for that request, including a substitute; matching
    /// on the file's own idea of its family would make a deck's font selection
    /// depend on which of a family's several naming records the system chose.
    family: Option<String>,
}

impl<'a> FontChain<'a> {
    /// An empty chain.
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// Appends a font in the regular cut.
    pub fn push(&mut self, font: Font<'a>, role: Role) -> &mut Self {
        self.push_cut(font, role, Cut::REGULAR)
    }

    /// Appends a font in a particular cut.
    ///
    /// Order within a role and cut is preserved and meaningful.
    pub fn push_cut(&mut self, font: Font<'a>, role: Role, variant: Cut) -> &mut Self {
        self.entries.push(Entry { font, role, cut: variant, family: None });
        self
    }

    /// Appends a font, remembering the family name it answers to.
    ///
    /// §5.3 lists the font family as a property of a run of text, so a deck can
    /// set one on a paragraph and expect it. Without a name here the chain can
    /// only order fonts by role and cut, and `font("Times New Roman")` on one
    /// box is silently the body face.
    pub fn push_named(
        &mut self,
        font: Font<'a>,
        role: Role,
        variant: Cut,
        family: impl Into<String>,
    ) -> &mut Self {
        self.entries.push(Entry { font, role, cut: variant, family: Some(family.into()) });
        self
    }

    /// The family name a font answers to, if it was registered with one.
    pub fn family(&self, index: usize) -> Option<&str> {
        self.entries.get(index).and_then(|e| e.family.as_deref())
    }

    /// The number of fonts in the chain.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the chain has no fonts.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The font at a chain index, as reported by [`Resolved::font`].
    pub fn font(&self, index: usize) -> Option<&Font<'a>> {
        self.entries.get(index).map(|e| &e.font)
    }

    /// The role a font was registered under.
    pub fn role(&self, index: usize) -> Option<Role> {
        self.entries.get(index).map(|e| e.role)
    }

    /// The cut a font was registered as.
    pub fn cut(&self, index: usize) -> Option<Cut> {
        self.entries.get(index).map(|e| e.cut)
    }

    /// The order the chain is consulted in for a run of the given role.
    ///
    /// Preferred role first, then `Fallback`, then everything else, each in
    /// registration order. Every font appears exactly once, so preference can
    /// never cost coverage — it only decides who wins a contested character.
    pub fn order(&self, want: Role) -> Vec<usize> {
        self.order_for(want, Cut::REGULAR)
    }

    /// The order the chain is consulted in for a run of the given role and cut.
    ///
    /// Role decides first and cut only breaks ties within it. A bold run must
    /// not be answered by a bold *emoji* font before the regular text one:
    /// getting the typeface right matters more than getting the weight right,
    /// and a chain that reversed this would substitute wildly on any document
    /// whose bold cut is missing.
    pub fn order_for(&self, want: Role, cut: Cut) -> Vec<usize> {
        self.order_in(want, cut, None)
    }

    /// The order the chain is consulted in for a run that also names a family.
    ///
    /// The named family leads, in its nearest cut; everything else follows in
    /// the usual role order. Naming a family is therefore a *preference* like
    /// every other in this module, and coverage is unchanged: a paragraph set
    /// in Times still reaches the emoji font for an emoji, which is what an
    /// author means and not what a strict family filter would do.
    pub fn order_in(&self, want: Role, cut: Cut, family: Option<&str>) -> Vec<usize> {
        let mut order: Vec<usize> = Vec::with_capacity(self.entries.len());
        let push = |group: &mut Vec<usize>, order: &mut Vec<usize>| {
            // Within a pass, the nearest cut leads. `sort_by_key` is stable, so
            // fonts at the same distance keep their registration order.
            group.sort_by_key(|&i: &usize| self.entries[i].cut.distance(cut));
            order.append(group);
        };

        if let Some(family) = family {
            let mut group: Vec<usize> = (0..self.entries.len())
                .filter(|&i| {
                    self.entries[i].family.as_deref().is_some_and(|f| name::same_family(f, family))
                })
                .collect();
            push(&mut group, &mut order);
        }

        // Three passes: the wanted role, then explicit fallbacks, then whoever
        // is left. The final pass has no role test, so nothing is dropped.
        for pass in [Some(want), Some(Role::Fallback), None] {
            let mut group: Vec<usize> = Vec::new();
            for (i, entry) in self.entries.iter().enumerate() {
                let wanted = pass.is_none_or(|p| entry.role == p);
                if wanted && !order.contains(&i) && !group.contains(&i) {
                    group.push(i);
                }
            }
            push(&mut group, &mut order);
        }
        order
    }

    /// Finds the font that should draw a character in a run of the given role.
    ///
    /// `None` means no font in the chain covers it. That is worth surfacing as
    /// a diagnostic — it is how a missing subscript became a silent gap on a
    /// slide — but it is not an error here.
    pub fn resolve(&self, ch: char, want: Role) -> Option<Resolved> {
        self.resolve_cut(ch, want, Cut::REGULAR)
    }

    /// Finds the font that should draw a character in a run of the given role
    /// and cut.
    pub fn resolve_cut(&self, ch: char, want: Role, cut: Cut) -> Option<Resolved> {
        self.resolve_in(ch, want, cut, None)
    }

    /// Finds the font that should draw a character in a run that names a
    /// family. See [`Self::order_in`].
    pub fn resolve_in(
        &self,
        ch: char,
        want: Role,
        cut: Cut,
        family: Option<&str>,
    ) -> Option<Resolved> {
        self.resolve_along(&self.order_in(want, cut, family), ch)
    }

    /// Finds the font that should draw a character, given an order already
    /// computed by [`Self::order_in`].
    ///
    /// The order depends only on the *run* — its role, its cut, the family it
    /// names — and not on the character, but `shape_in` asked for it once per
    /// character, and building it allocates a `Vec` and does a linear
    /// membership test per font. Hoisting it out of the loop is the whole
    /// reason this is separate from [`Self::resolve_in`]; the answer is
    /// identical by construction, since that is now written in terms of this.
    ///
    /// An index the chain does not have is skipped rather than panicking: this
    /// is public, so the order is an argument like any other.
    pub fn resolve_along(&self, order: &[usize], ch: char) -> Option<Resolved> {
        order.iter().find_map(|&i| {
            self.entries.get(i)?.font.glyph(ch).map(|glyph| Resolved { font: i, glyph })
        })
    }

    /// Finds the font and glyph a *variation sequence* asks for.
    ///
    /// A selector is a request, not a character: `Variation::Glyph` names the
    /// glyph the font wants for the sequence, and `UseDefault` says the plain
    /// mapping is already right. A font that does not describe the sequence is
    /// asked no further, and the base falls back to the ordinary resolution —
    /// so an unknown selector costs the wrong *presentation*, never a missing
    /// character.
    pub fn resolve_variation(
        &self,
        base: char,
        selector: char,
        want: Role,
        cut: Cut,
        family: Option<&str>,
    ) -> Option<Resolved> {
        self.resolve_variation_along(&self.order_in(want, cut, family), base, selector)
    }

    /// Resolves a variation sequence along an order already computed by
    /// [`Self::order_in`]. See [`Self::resolve_along`] for why this exists.
    pub fn resolve_variation_along(
        &self,
        order: &[usize],
        base: char,
        selector: char,
    ) -> Option<Resolved> {
        for &i in order {
            let Some(entry) = self.entries.get(i) else { continue };
            let font = &entry.font;
            match font.variation(base, selector) {
                Variation::Glyph(glyph) => return Some(Resolved { font: i, glyph }),
                Variation::UseDefault => {
                    if let Some(glyph) = font.glyph(base) {
                        return Some(Resolved { font: i, glyph });
                    }
                }
                Variation::Unsupported => {}
            }
        }
        self.resolve_along(order, base)
    }

    /// Every character in `text` that no font in the chain covers.
    ///
    /// Deduplicated and in first-seen order, so a diagnostic can name the
    /// characters rather than report a count.
    pub fn uncovered(&self, text: &str, want: Role) -> Vec<char> {
        let mut missing: Vec<char> = Vec::new();
        for ch in text.chars() {
            // A variation selector is consumed by shaping along with the
            // character it qualifies, so it is never drawn and never missing.
            // Reporting it sent an author to delete the one thing asking for
            // the colour form of an emoji.
            // Whitespace and control characters are not drawn, so they cannot
            // be missing. `shape_in` applies the same test -- the two must
            // agree, because one names the characters in a diagnostic and the
            // other decides whether there is one.
            if ch.is_whitespace()
                || ch.is_control()
                || missing.contains(&ch)
                || crate::shape::is_selector(ch)
            {
                continue;
            }
            if self.resolve(ch, want).is_none() {
                missing.push(ch);
            }
        }
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loads whatever fonts the machine actually has, so these tests degrade to
    /// no-ops rather than failing on a machine without the Windows font set.
    fn available() -> Vec<(Role, Vec<u8>)> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let math: String =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();
        // A Mac's Arial is Monotype's 5.01 rather than Windows' 7.x, and kerns
        // the same pairs by the same amounts.
        let arial = if cfg!(target_os = "macos") {
            "/System/Library/Fonts/Supplemental/Arial.ttf".to_string()
        } else {
            format!("{windir}/Fonts/arial.ttf")
        };
        [
            (Role::Text, arial),
            (Role::Math, math),
            (Role::Emoji, format!("{windir}/Fonts/seguiemj.ttf")),
        ]
        .into_iter()
        .filter_map(|(role, path)| std::fs::read(path).ok().map(|d| (role, d)))
        .collect()
    }

    fn build<'a>(data: &'a [(Role, Vec<u8>)]) -> FontChain<'a> {
        let mut chain = FontChain::new();
        for (role, bytes) in data {
            if let Ok(font) = Font::parse(bytes) {
                chain.push(font, *role);
            }
        }
        chain
    }

    #[test]
    fn a_named_family_leads_the_chain_without_narrowing_it() {
        // The reference deck sets one box in Times inside a deck whose body is
        // Arial. Naming the family has to actually change which font draws the
        // letters -- and must not cost coverage, because the same deck reaches
        // the emoji font from a run of prose.
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let Ok(arial) = std::fs::read(format!("{windir}/Fonts/arial.ttf")) else { return };
        let Ok(times) = std::fs::read(format!("{windir}/Fonts/times.ttf")) else { return };
        let (Ok(arial), Ok(times)) = (Font::parse(&arial), Font::parse(&times)) else { return };

        let mut chain = FontChain::new();
        chain.push_named(arial, Role::Text, Cut::REGULAR, "Arial");
        chain.push_named(times, Role::Text, Cut::REGULAR, "Times New Roman");

        // Unasked, the body face wins: it was registered first.
        assert_eq!(chain.resolve('A', Role::Text).map(|r| r.font), Some(0));
        // Asked for by name, the other one does -- and by the name the *deck*
        // used, whatever the file calls itself.
        let found = chain.resolve_in('A', Role::Text, Cut::REGULAR, Some("Times New Roman"));
        assert_eq!(found.map(|r| r.font), Some(1), "a named family must be preferred");
        // Spelling and spacing are not the author's problem.
        let loose = chain.resolve_in('A', Role::Text, Cut::REGULAR, Some("timesnewroman"));
        assert_eq!(loose.map(|r| r.font), Some(1));
        // A family nobody registered is a preference that cannot be honoured,
        // not an error: the text is still set.
        let absent = chain.resolve_in('A', Role::Text, Cut::REGULAR, Some("Nonesuch"));
        assert_eq!(absent.map(|r| r.font), Some(0));
        // Every font stays reachable, which is what keeps coverage intact.
        let order = chain.order_in(Role::Text, Cut::REGULAR, Some("Times New Roman"));
        assert_eq!(order.len(), 2);
        assert_eq!(order[0], 1);
    }

    #[test]
    fn order_visits_every_font_exactly_once() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        for want in [Role::Text, Role::Math, Role::Emoji, Role::Fallback] {
            let order = chain.order(want);
            assert_eq!(order.len(), chain.len(), "{want:?} must visit every font");
            let mut sorted = order.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), order.len(), "{want:?} repeated a font");
        }
    }

    #[test]
    fn the_preferred_role_leads_the_order() {
        let data = available();
        let chain = build(&data);
        if chain.len() < 2 {
            return;
        }
        for want in [Role::Text, Role::Math, Role::Emoji] {
            let order = chain.order(want);
            if let Some(&first) = order.first()
                && (0..chain.len()).any(|i| chain.role(i) == Some(want))
            {
                assert_eq!(chain.role(first), Some(want), "{want:?} should lead");
            }
        }
    }

    #[test]
    fn a_maths_run_prefers_the_maths_font_for_a_contested_operator() {
        let data = available();
        let chain = build(&data);
        if chain.len() < 2 {
            return;
        }
        // U+2211 N-ARY SUMMATION is covered by Arial *and* by the maths font.
        // Which one wins is the entire point of the role.
        let Some(text_run) = chain.resolve('\u{2211}', Role::Text) else { return };
        let Some(math_run) = chain.resolve('\u{2211}', Role::Math) else { return };
        assert_eq!(chain.role(text_run.font), Some(Role::Text));
        assert_eq!(chain.role(math_run.font), Some(Role::Math));
        assert_ne!(
            text_run.font, math_run.font,
            "if these ever agree the contest is gone and this test proves nothing"
        );
    }

    #[test]
    fn preference_never_narrows_coverage() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        // Whatever the run's role, a character *any* font covers must resolve.
        for ch in ['A', '\u{03BE}', '\u{2211}', '\u{210B}', '\u{1F30A}'] {
            let covered = (0..chain.len()).any(|i| chain.font(i).unwrap().covers(ch));
            for want in [Role::Text, Role::Math, Role::Emoji] {
                assert_eq!(chain.resolve(ch, want).is_some(), covered, "{ch:?} in a {want:?} run");
            }
        }
    }

    /// Loads Arial's four cuts, when the machine has them.
    fn cuts() -> Vec<(Cut, Vec<u8>)> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        [
            (Cut::REGULAR, "arial.ttf"),
            (Cut::BOLD, "arialbd.ttf"),
            (Cut::ITALIC, "ariali.ttf"),
            (Cut::BOLD_ITALIC, "arialbi.ttf"),
        ]
        .into_iter()
        .filter_map(|(cut, name)| {
            std::fs::read(format!("{windir}/Fonts/{name}")).ok().map(|d| (cut, d))
        })
        .collect()
    }

    #[test]
    fn the_requested_cut_leads_within_its_role() {
        let data = cuts();
        let mut chain = FontChain::new();
        for (cut, bytes) in &data {
            if let Ok(font) = Font::parse(bytes) {
                chain.push_cut(font, Role::Text, *cut);
            }
        }
        if chain.len() < 4 {
            return;
        }
        for want in [Cut::REGULAR, Cut::BOLD, Cut::ITALIC, Cut::BOLD_ITALIC] {
            let first = chain.order_for(Role::Text, want)[0];
            assert_eq!(chain.cut(first), Some(want), "{} should lead", want.describe());
        }
    }

    #[test]
    fn role_outranks_cut() {
        // A bold run must not be answered by a bold *emoji* font before the
        // regular text one. Getting the typeface right matters more than
        // getting the weight right, and reversing this would substitute wildly
        // on any document whose bold cut is missing.
        let data = available();
        let mut chain = FontChain::new();
        for (role, bytes) in &data {
            if let Ok(font) = Font::parse(bytes) {
                // Register everything as bold *except* the text font.
                let cut = if *role == Role::Text { Cut::REGULAR } else { Cut::BOLD };
                chain.push_cut(font, *role, cut);
            }
        }
        if chain.is_empty() {
            return;
        }
        let first = chain.order_for(Role::Text, Cut::BOLD)[0];
        assert_eq!(chain.role(first), Some(Role::Text), "the role must win");
    }

    #[test]
    fn a_missing_cut_falls_back_to_the_nearest_one() {
        // A chain with only regular must still answer a bold request, with the
        // regular cut rather than with nothing.
        let data = cuts();
        if data.is_empty() {
            return;
        }
        let mut chain = FontChain::new();
        if let Ok(font) = Font::parse(&data[0].1) {
            chain.push_cut(font, Role::Text, Cut::REGULAR);
        }
        assert!(chain.resolve_cut('A', Role::Text, Cut::BOLD).is_some());
        assert_eq!(chain.cut(chain.order_for(Role::Text, Cut::BOLD)[0]), Some(Cut::REGULAR));
    }

    #[test]
    fn cut_distance_counts_each_axis_once() {
        assert_eq!(Cut::REGULAR.distance(Cut::REGULAR), 0);
        assert_eq!(Cut::BOLD.distance(Cut::REGULAR), 1);
        assert_eq!(Cut::ITALIC.distance(Cut::REGULAR), 1);
        assert_eq!(Cut::BOLD_ITALIC.distance(Cut::REGULAR), 2);
        // So italic is a nearer answer to bold-italic than regular is.
        assert!(Cut::ITALIC.distance(Cut::BOLD_ITALIC) < Cut::REGULAR.distance(Cut::BOLD_ITALIC));
    }

    #[test]
    fn every_cut_describes_itself() {
        assert_eq!(Cut::REGULAR.describe(), "regular");
        assert_eq!(Cut::BOLD.describe(), "bold");
        assert_eq!(Cut::ITALIC.describe(), "italic");
        assert_eq!(Cut::BOLD_ITALIC.describe(), "bold italic");
    }

    #[test]
    fn uncovered_reports_characters_not_counts() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        // U+2081 SUBSCRIPT ONE is in none of these three fonts. Maths layout
        // will scale a regular digit instead; until then it must be reported
        // rather than silently dropped.
        let missing = chain.uncovered("W\u{2081} and W\u{2081} again", Role::Math);
        assert_eq!(missing, vec!['\u{2081}'], "should be deduplicated and named");
        assert!(chain.uncovered("plain latin", Role::Text).is_empty());

        // A variation selector is a request about the character before it, not
        // a character. Reporting it sent an author to delete the one thing
        // asking for the colour form of an emoji.
        assert!(chain.uncovered("\u{26F0}\u{FE0F}", Role::Text).iter().all(|&c| c != '\u{FE0F}'));
    }
}
