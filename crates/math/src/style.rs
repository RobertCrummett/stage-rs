//! Style levels: how large things are, and how tight.
//!
//! Mathematics is set at four sizes. A displayed equation is at `Display`; the
//! same formula inline is `Text`; a superscript on it drops to `Script`, and a
//! superscript on *that* to `ScriptScript`, which is as small as it goes. The
//! font supplies the two scale factors — 70% and 50% for New Computer Modern —
//! and hard-coding them would be wrong in any other font.
//!
//! `Display` and `Text` are the same *size*; they differ in how much vertical
//! room constructions take. A display fraction is airier than an inline one,
//! which is why `MathConstants` carries a display-style variant of almost every
//! fraction and stack measurement.
//!
//! # Cramped
//!
//! Orthogonal to the level. A cramped style sits where there is no room to grow
//! upward — under a radical, in a fraction denominator — and lowers
//! superscripts so they do not collide with what is above. TeX calls this the
//! prime variant; it is a flag rather than a fifth level because it modifies
//! each of the four.

use crate::variant::Variant;
use stage_text::MathConstants;

/// How large and how tight mathematics is set.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Level {
    /// A displayed equation on its own line.
    #[default]
    Display,
    /// Mathematics inline in a paragraph. Same size as display, less airy.
    Text,
    /// A superscript or subscript.
    Script,
    /// A script on a script. The smallest size; it does not shrink further.
    ScriptScript,
}

impl Level {
    /// The level a superscript or subscript of this level is set at.
    ///
    /// `ScriptScript` is a fixed point: TeX stops shrinking there and so does
    /// every other typesetter, because a fourth reduction is illegible.
    pub fn script(self) -> Self {
        match self {
            Self::Display | Self::Text => Self::Script,
            Self::Script | Self::ScriptScript => Self::ScriptScript,
        }
    }

    /// The level a fraction numerator or denominator is set at.
    ///
    /// A displayed fraction keeps its parts at text size rather than shrinking
    /// them; only nested fractions get smaller.
    pub fn fraction_part(self) -> Self {
        match self {
            Self::Display => Self::Text,
            other => other.script(),
        }
    }

    /// Whether constructions should use their display-style measurements.
    pub fn is_display(self) -> bool {
        self == Self::Display
    }
}

/// A level plus the cramped flag.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Style {
    /// How large.
    pub level: Level,
    /// Whether superscripts must stay low.
    pub cramped: bool,
    /// The alphabet an author has imposed, or `None` for the default rule —
    /// letters italic, operator names upright.
    ///
    /// Here rather than threaded as a separate argument because it is exactly
    /// what "the style in force at this point" means, and because it must
    /// descend into every subformula: `bb(R^n)` sets the exponent in
    /// blackboard bold too, which is what the author asked for.
    pub variant: Option<Variant>,
}

impl Style {
    /// Display style, uncramped: a standalone equation.
    pub const DISPLAY: Self = Self { level: Level::Display, cramped: false, variant: None };
    /// Text style, uncramped: mathematics inline in a paragraph.
    pub const TEXT: Self = Self { level: Level::Text, cramped: false, variant: None };

    /// Creates a style.
    pub fn new(level: Level, cramped: bool) -> Self {
        Self { level, cramped, variant: None }
    }

    /// The same style with an alphabet imposed.
    pub fn in_alphabet(self, variant: Variant) -> Self {
        Self { variant: Some(variant), ..self }
    }

    /// The style for a superscript: one level down, cramping inherited.
    pub fn superscript(self) -> Self {
        Self { level: self.level.script(), ..self }
    }

    /// The style for a subscript: one level down, always cramped.
    ///
    /// A subscript has the base above it, so it can never grow upward.
    pub fn subscript(self) -> Self {
        Self { level: self.level.script(), cramped: true, ..self }
    }

    /// The style for a fraction numerator.
    pub fn numerator(self) -> Self {
        Self { level: self.level.fraction_part(), ..self }
    }

    /// The style for a fraction denominator: always cramped, since the bar is
    /// immediately above it.
    pub fn denominator(self) -> Self {
        Self { level: self.level.fraction_part(), cramped: true, ..self }
    }

    /// The style under a radical: same size, cramped by the overbar.
    pub fn radicand(self) -> Self {
        Self { cramped: true, ..self }
    }

    /// The style for a radical's degree index — the small `3` in a cube root.
    ///
    /// Always the smallest size, whatever the surrounding level.
    pub fn degree(self) -> Self {
        Self { level: Level::ScriptScript, ..self }
    }

    /// The cramped form of this style.
    pub fn cramp(self) -> Self {
        Self { cramped: true, ..self }
    }

    /// The font size for this style, in points, given the base size.
    ///
    /// Percentages come from the font; `MathConstants` is the only authority on
    /// how far a script shrinks.
    pub fn size(self, base_pt: f64, constants: &MathConstants) -> f64 {
        let percent = match self.level {
            Level::Display | Level::Text => 100,
            Level::Script => constants.script_percent_scale_down,
            Level::ScriptScript => constants.script_script_percent_scale_down,
        };
        // A font that declares a nonsensical percentage should degrade to full
        // size rather than to invisible or inverted text.
        let percent = if (1..=200).contains(&percent) { f64::from(percent) } else { 100.0 };
        base_pt * percent / 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constants() -> MathConstants {
        MathConstants {
            script_percent_scale_down: 70,
            script_script_percent_scale_down: 50,
            ..MathConstants::default()
        }
    }

    #[test]
    fn scripts_shrink_twice_and_then_stop() {
        assert_eq!(Level::Display.script(), Level::Script);
        assert_eq!(Level::Text.script(), Level::Script);
        assert_eq!(Level::Script.script(), Level::ScriptScript);
        // The fixed point. A fourth reduction would be illegible, and every
        // typesetter stops here.
        assert_eq!(Level::ScriptScript.script(), Level::ScriptScript);
    }

    #[test]
    fn sizes_come_from_the_font_not_from_constants_in_the_code() {
        let c = constants();
        assert_eq!(Style::DISPLAY.size(20.0, &c), 20.0);
        assert_eq!(Style::TEXT.size(20.0, &c), 20.0, "display and text are the same size");
        assert_eq!(Style::DISPLAY.superscript().size(20.0, &c), 14.0);
        assert_eq!(Style::DISPLAY.superscript().superscript().size(20.0, &c), 10.0);
        // And a third script does not shrink further.
        assert_eq!(Style::DISPLAY.superscript().superscript().superscript().size(20.0, &c), 10.0);
    }

    #[test]
    fn a_nonsense_percentage_degrades_to_full_size() {
        // §34: a malformed font must not produce invisible or inverted text.
        for bad in [0i16, -50, 5000] {
            let c = MathConstants { script_percent_scale_down: bad, ..constants() };
            assert_eq!(Style::DISPLAY.superscript().size(20.0, &c), 20.0, "percent {bad}");
        }
    }

    #[test]
    fn subscripts_are_always_cramped_but_superscripts_inherit() {
        // A subscript has the base above it and can never grow upward; a
        // superscript can, unless something above already forbids it.
        assert!(Style::DISPLAY.subscript().cramped);
        assert!(!Style::DISPLAY.superscript().cramped);
        assert!(Style::DISPLAY.cramp().superscript().cramped, "cramping is inherited");
    }

    #[test]
    fn a_display_fraction_keeps_its_parts_at_text_size() {
        // Only nesting shrinks them. A displayed fraction with tiny halves
        // would be a misreading of the rule.
        assert_eq!(Style::DISPLAY.numerator().level, Level::Text);
        assert_eq!(Style::TEXT.numerator().level, Level::Script);
        assert_eq!(Style::new(Level::Script, false).numerator().level, Level::ScriptScript);
    }

    #[test]
    fn a_denominator_is_cramped_and_a_numerator_is_not() {
        // The bar sits immediately above the denominator.
        assert!(Style::DISPLAY.denominator().cramped);
        assert!(!Style::DISPLAY.numerator().cramped);
    }

    #[test]
    fn a_radicand_keeps_its_size_but_is_cramped() {
        // The overbar is directly above it, so a superscript inside must stay
        // low -- but the radicand itself is not a script and does not shrink.
        let r = Style::DISPLAY.radicand();
        assert_eq!(r.level, Level::Display);
        assert!(r.cramped);
    }

    #[test]
    fn a_radical_degree_is_always_smallest() {
        assert_eq!(Style::DISPLAY.degree().level, Level::ScriptScript);
        assert_eq!(Style::TEXT.degree().level, Level::ScriptScript);
    }

    #[test]
    fn only_display_style_uses_display_measurements() {
        assert!(Style::DISPLAY.level.is_display());
        assert!(!Style::TEXT.level.is_display());
        assert!(!Style::DISPLAY.superscript().level.is_display());
    }
}
