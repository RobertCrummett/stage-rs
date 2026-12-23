//! Saying precisely what went wrong when a character cannot be drawn.
//!
//! A presentation runtime that silently drops a symbol is worse than one that
//! refuses it: the author finds out on stage. §34 requires diagnostics carrying
//! a source location, and the goal for this runtime is stronger than that — an
//! author who reaches for a symbol we cannot draw should be told what the
//! symbol is, what was searched, and what to write instead.
//!
//! So the report answers four questions:
//!
//! 1. **What character?** Named, not just a codepoint — `U+2081 SUBSCRIPT ONE`.
//! 2. **Where?** The source line, with the character underlined.
//! 3. **What did we try?** Every font in the chain, with its role and size, so
//!    "add a font" is an informed decision rather than a guess.
//! 4. **What now?** Advice specific to the character, because the right answer
//!    for a Unicode subscript is not the right answer for a rare arrow.
//!
//! The advice is the part that makes this worth a module. Most missing
//! characters in a scientific deck are not really missing: they are a request
//! the source language expresses differently, and saying so turns a dead end
//! into a one-line fix.

use crate::{Font, FontChain, Role, unicode};
use stage_core::{Diagnostic, Span};

/// A character no font in the chain could supply.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MissingChar {
    /// The character itself.
    pub ch: char,
    /// Byte offset within the run's source text.
    pub cluster: usize,
}

/// Describes the fonts that were searched, for the diagnostic's note.
fn searched(chain: &FontChain<'_>, role: Role) -> String {
    if chain.is_empty() {
        return "no fonts are loaded".to_string();
    }
    let listed: Vec<String> = chain
        .order(role)
        .into_iter()
        .filter_map(|i| {
            let font = chain.font(i)?;
            let name = font.family().unwrap_or_else(|| "<unnamed>".to_string());
            let role = chain.role(i)?;
            Some(format!("{name} ({})", role_word(role)))
        })
        .collect();
    format!("searched {} font(s), in order: {}", listed.len(), listed.join(", "))
}

fn role_word(role: Role) -> &'static str {
    match role {
        Role::Text => "text",
        Role::Math => "math",
        Role::Emoji => "emoji",
        Role::Fallback => "fallback",
    }
}

/// Advice specific to the character, or `None` when nothing better than the
/// generic "add a font" can be said.
///
/// Every arm here exists because the character is reachable another way. Vague
/// encouragement would be worse than silence, so a character with no real
/// alternative gets none.
fn advice(ch: char) -> Option<String> {
    let cp = ch as u32;
    match cp {
        // Superscripts and Subscripts. Maths fonts deliberately omit these:
        // layout positions a scaled ordinary digit, which nests and lines up
        // with the surrounding formula in a way the standalone codepoint cannot.
        0x2070..=0x209F => {
            let plain = subscript_plain(ch);
            let (marker, kind) = if (0x2080..=0x209C).contains(&cp) {
                ("_", "subscript")
            } else {
                ("^", "superscript")
            };
            Some(match plain {
                Some(c) => format!(
                    "write the {kind} as `{marker}{c}` instead; mathematical layout scales an \
                     ordinary character, which nests and aligns with the formula around it"
                ),
                None => {
                    format!("write {kind}s with `{marker}` instead of the Unicode {kind} character")
                }
            })
        }
        // Mathematical Alphanumeric Symbols: reachable as a style applied to an
        // ordinary letter, which is also how they should be authored.
        0x1D400..=0x1D7FF => Some(
            "apply a mathematical style to an ordinary letter -- `bb(R)`, `cal(H)`, `frak(g)` -- \
             rather than writing the styled codepoint directly"
                .to_string(),
        ),
        // Variation selectors carry no glyph of their own.
        0xFE00..=0xFE0F => Some(
            "this is a variation selector, which selects a presentation of the preceding \
             character rather than drawing anything itself; it can usually be deleted"
                .to_string(),
        ),
        // Anything else: point at the symbol vocabulary if it has a name.
        _ => unicode::char_name(ch).map(|_| {
            "if this symbol is essential, add a font that covers it; the symbol vocabulary can \
             also be searched by name"
                .to_string()
        }),
    }
}

/// The ordinary character a sub/superscript codepoint stands for.
fn subscript_plain(ch: char) -> Option<char> {
    // Derived from the Unicode name rather than a hand-written table, so this
    // cannot drift out of step with the character it describes.
    let name = unicode::char_name(ch)?;
    // The marker is not always a prefix: U+2081 is "SUBSCRIPT ONE" but U+2099
    // is "LATIN SUBSCRIPT SMALL LETTER N". Search for it anywhere and take what
    // follows.
    let word = ["SUPERSCRIPT ", "SUBSCRIPT "]
        .iter()
        .find_map(|marker| name.find(marker).map(|i| &name[i + marker.len()..]))?;
    Some(match word {
        "ZERO" => '0',
        "ONE" => '1',
        "TWO" => '2',
        "THREE" => '3',
        "FOUR" => '4',
        "FIVE" => '5',
        "SIX" => '6',
        "SEVEN" => '7',
        "EIGHT" => '8',
        "NINE" => '9',
        "PLUS SIGN" => '+',
        "MINUS" => '-',
        "EQUALS SIGN" => '=',
        "LEFT PARENTHESIS" => '(',
        "RIGHT PARENTHESIS" => ')',
        other => {
            // Single-letter names such as "LATIN SMALL LETTER N" -- take the
            // last word if it is one character.
            let last = other.rsplit(' ').next()?;
            let mut chars = last.chars();
            let only = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            only.to_ascii_lowercase()
        }
    })
}

/// Builds the diagnostic for one character no font could supply.
///
/// `span` should cover the character in the source. A detached span still
/// produces a useful message, just without the quoted line.
pub fn missing_char(
    missing: &MissingChar,
    span: Span,
    chain: &FontChain<'_>,
    role: Role,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        span,
        format!("no available font contains {}", unicode::describe(missing.ch)),
    )
    .with_note(searched(chain, role));

    if let Some(name) = unicode::char_name(missing.ch) {
        // Naming the symbol is what lets an author search for it, and tells
        // them the runtime understood what they asked for.
        let systematic = name.to_lowercase().replace(' ', "-");
        if unicode::symbol(&systematic).is_some() {
            diagnostic = diagnostic.with_note(format!("this symbol is written `{systematic}`"));
        }
    }

    match advice(missing.ch) {
        Some(help) => diagnostic.with_help(help),
        None => diagnostic,
    }
}

/// Builds the diagnostic for a symbol name that does not resolve.
///
/// The suggestion list is the whole point: an unknown name with no suggestions
/// is a dead end, and a misspelling is by far the likeliest cause.
pub fn unknown_symbol(name: &str, span: Span) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(span, format!("unknown symbol name `{name}`"));
    let suggestions = unicode::suggest(name);
    if suggestions.is_empty() {
        // Nothing is close enough to be a misspelling. If the name looks like a
        // member of a family we do know, show that family: the mistake is then
        // usually about which member rather than about the family, and a list
        // of real members is far more use than a bare refusal.
        let family = unicode::family(name);
        if !family.is_empty() {
            let listed: Vec<String> = family
                .iter()
                .map(|s| match unicode::symbol(s) {
                    Some(ch) => format!("`{s}` ({ch})"),
                    None => format!("`{s}`"),
                })
                .collect();
            return diagnostic
                .with_note(format!("no symbol is spelled `{name}`"))
                .with_help(format!("the closest family is: {}", listed.join(", ")));
        }
        diagnostic = diagnostic.with_note(format!(
            "{} symbol names are available; none is close to this one",
            unicode::symbol_count()
        ));
        diagnostic.with_help(
            "every character in the mathematical, Greek, arrow and symbol blocks has a \
             systematic name derived from its Unicode name, such as `n-ary-summation`"
                .to_string(),
        )
    } else {
        let listed: Vec<String> = suggestions
            .iter()
            .map(|s| match unicode::symbol(s) {
                Some(ch) => format!("`{s}` ({ch})"),
                None => format!("`{s}`"),
            })
            .collect();
        diagnostic.with_help(format!("did you mean {}?", listed.join(", ")))
    }
}

/// A one-line summary of what a font offers, for a diagnostic or the inspector.
pub fn describe_font(font: &Font<'_>, role: Role) -> String {
    format!("{} [{}]", font.describe(), role_word(role))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::SourceId;

    fn available() -> Vec<(Role, Vec<u8>)> {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
        let math: String =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();
        [(Role::Text, format!("{windir}/Fonts/arial.ttf")), (Role::Math, math)]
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
    fn a_missing_subscript_says_what_to_write_instead() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let source = "$W_1$ but written as W\u{2081} here";
        let start = source.find('\u{2081}').expect("present") as u32;
        let span = Span::new(SourceId(0), start, start + '\u{2081}'.len_utf8() as u32);
        let missing = MissingChar { ch: '\u{2081}', cluster: start as usize };
        let rendered =
            missing_char(&missing, span, &chain, Role::Math).render("talk.stage", source);

        assert!(rendered.contains("SUBSCRIPT ONE"), "must name the character:\n{rendered}");
        assert!(rendered.contains("talk.stage:1:"), "must locate it:\n{rendered}");
        assert!(rendered.contains('^'), "must underline it:\n{rendered}");
        assert!(rendered.contains("searched"), "must say what was tried:\n{rendered}");
        assert!(rendered.contains("`_1`"), "must say what to write instead:\n{rendered}");
    }

    #[test]
    fn the_caret_lands_under_the_character_despite_earlier_non_ascii() {
        // The bug this guards: counting bytes instead of characters puts the
        // caret in the wrong column exactly when the source has Greek in it,
        // which is most of a scientific deck.
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        let source = "\u{03B1}\u{03B2}\u{03B3} W\u{2081}";
        let start = source.find('\u{2081}').expect("present") as u32;
        let span = Span::new(SourceId(0), start, start + '\u{2081}'.len_utf8() as u32);
        let missing = MissingChar { ch: '\u{2081}', cluster: start as usize };
        let rendered = missing_char(&missing, span, &chain, Role::Math).render("t", source);

        let caret_line = rendered.lines().find(|l| l.contains('^')).expect("a caret line");
        let source_line =
            rendered.lines().find(|l| l.contains('\u{2081}')).expect("the quoted source line");
        // Both lines share the "N | " prefix, so the caret column must match
        // the character's column within the quoted line.
        let caret_col = caret_line.find('^').expect("caret");
        let char_col = source_line.char_indices().position(|(_, c)| c == '\u{2081}').expect("char");
        assert_eq!(caret_col, char_col, "caret misaligned:\n{rendered}");
    }

    #[test]
    fn mathematical_alphanumerics_are_pointed_at_the_style_functions() {
        let data = available();
        let chain = build(&data);
        if chain.is_empty() {
            return;
        }
        // U+1D538 MATHEMATICAL DOUBLE-STRUCK CAPITAL A.
        let missing = MissingChar { ch: '\u{1D538}', cluster: 0 };
        let d = missing_char(&missing, Span::DETACHED, &chain, Role::Math);
        assert!(d.helps.iter().any(|h| h.contains("bb(")), "{:?}", d.helps);
    }

    #[test]
    fn a_variation_selector_is_explained_rather_than_blamed() {
        let data = available();
        let chain = build(&data);
        let missing = MissingChar { ch: '\u{FE0F}', cluster: 0 };
        let d = missing_char(&missing, Span::DETACHED, &chain, Role::Text);
        assert!(d.helps.iter().any(|h| h.contains("variation selector")), "{:?}", d.helps);
    }

    #[test]
    fn a_misspelled_symbol_name_suggests_the_right_one() {
        let d = unknown_symbol("integrl", Span::DETACHED);
        let text = d.to_string();
        assert!(text.contains("did you mean"), "{text}");
        assert!(text.contains("`integral`"), "{text}");
        // And it shows the character, so the author can confirm at a glance.
        assert!(text.contains('\u{222B}'), "{text}");
    }

    #[test]
    fn an_unrecognisable_name_still_says_something_useful() {
        let d = unknown_symbol("qqqqzzzzxxxx", Span::DETACHED);
        let text = d.to_string();
        assert!(text.contains("symbol names are available"), "{text}");
        assert!(text.contains("systematic name"), "{text}");
    }

    #[test]
    fn the_note_names_every_font_that_was_searched_in_order() {
        let data = available();
        let chain = build(&data);
        if chain.len() < 2 {
            return;
        }
        let missing = MissingChar { ch: '\u{2081}', cluster: 0 };
        let d = missing_char(&missing, Span::DETACHED, &chain, Role::Math);
        let note = d.notes.first().expect("a note");
        assert!(note.contains("math"), "roles should be named: {note}");
        // Role::Math leads, so the maths font must be listed first.
        let math_at = note.find("(math)").expect("maths font listed");
        let text_at = note.find("(text)").expect("text font listed");
        assert!(math_at < text_at, "search order should be reported, not registration order");
    }

    #[test]
    fn subscript_plain_derives_from_the_unicode_name() {
        assert_eq!(subscript_plain('\u{2081}'), Some('1'));
        assert_eq!(subscript_plain('\u{2080}'), Some('0'));
        assert_eq!(subscript_plain('\u{208A}'), Some('+'));
        assert_eq!(subscript_plain('\u{2099}'), Some('n'), "LATIN SUBSCRIPT SMALL LETTER N");
        assert_eq!(subscript_plain('A'), None, "not a subscript at all");
    }
}
