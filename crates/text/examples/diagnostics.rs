//! Shows the diagnostics an author actually sees when a symbol will not draw.
//!
//! Printed rather than asserted, because the test for a diagnostic can only
//! check that the pieces are present -- whether it *reads* well is a judgement
//! that has to be made by looking at it.

use stage_core::{SourceId, Span};
use stage_text::{Font, FontChain, MissingChar, Role, missing_char, unknown_symbol};

fn main() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let math_path: String =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf").into();
    let sources: Vec<(Role, Vec<u8>)> = [
        (Role::Text, format!("{windir}/Fonts/arial.ttf")),
        (Role::Math, math_path),
        (Role::Emoji, format!("{windir}/Fonts/seguiemj.ttf")),
    ]
    .into_iter()
    .filter_map(|(role, p)| std::fs::read(p).ok().map(|d| (role, d)))
    .collect();

    let mut chain = FontChain::new();
    for (role, bytes) in &sources {
        if let Ok(font) = Font::parse(bytes) {
            chain.push(font, *role);
        }
    }

    let source = "#slide[\n  Let the field be $W\u{2081}$ over \u{03B1}\u{03B2}\u{03B3},\n  with \u{1D538} the ambient space.\n]\n";

    println!("=== source under test ===");
    for (i, line) in source.lines().enumerate() {
        println!("{:>3} | {line}", i + 1);
    }

    for target in ['\u{2081}', '\u{1D538}'] {
        let Some(at) = source.find(target) else { continue };
        let span = Span::new(SourceId(0), at as u32, (at + target.len_utf8()) as u32);
        let missing = MissingChar { ch: target, cluster: at };
        println!(
            "\n{}",
            missing_char(&missing, span, &chain, Role::Math).render("talk.stage", source)
        );
    }

    println!("\n=== unknown symbol names ===");
    for name in ["integrl", "alpah", "arrow.rihgt", "qqzzxx"] {
        println!("\n{}", unknown_symbol(name, Span::DETACHED));
    }
}
