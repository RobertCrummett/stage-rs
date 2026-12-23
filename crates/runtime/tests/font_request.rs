//! A family a deck names must actually be loaded, and used (§6, §34).
//!
//! Discovery loads a *requested* set of families and builds the fallback chain
//! from them. The request is the deck's stated preference — its default family
//! and what to fall back to — and for a long time it was the whole story, so a
//! family named anywhere else was never looked for. `text(..).font("Georgia")`
//! in a deck defaulting to Arial was set in Arial, and nothing said so: the
//! chain had no Georgia to miss, so nothing counted it missing.

use stage_deck::prelude::*;
use stage_runtime::{Compiled, FontRequest};

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: None,
        margin: inches(0.0),
        text: stage_doc::TextStyle { size: Some(pt(40.0)), ..Default::default() },
    }
}

/// A family named on one run, and nowhere else.
#[test]
fn a_family_named_only_on_a_run_is_loaded() {
    // Georgia ships with Windows and is in no default request.
    let body: Content = place(Top + Left).body(text("hello").font("Georgia"));
    let compiled = Compiled::compile_content(
        &body,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );

    let names: Vec<&str> = compiled.fonts.iter().map(|f| f.requested.as_str()).collect();
    println!("requested families: {names:?}");
    println!("diagnostics: {:?}", compiled.diagnostics);
    assert!(names.contains(&"Georgia"), "the deck named Georgia and nothing looked for it");
    assert!(
        compiled.fonts.iter().any(|f| f.requested == "Georgia" && f.resolved.is_some()),
        "Georgia ships with Windows; if this machine lacks it the next assertion is meaningless",
    );
}

/// And it is the family the run is actually set in.
///
/// Loading a face is not the same as using it, and the bug this guards against
/// would leave the first test passing. Measured rather than inspected: a string
/// occupies a different width in different faces.
///
/// **Courier New, deliberately.** The first version of this compared Georgia
/// against the default and passed by 0.9pt in 402 — Georgia and Arial happen to
/// set this string to almost the same width, which is a coincidence and not
/// something to rest an assertion on. Courier New is monospaced and comes out
/// 18% wider, which no amount of version drift will close. Measured across five
/// families to find that out rather than assumed.
#[test]
fn the_run_is_set_in_the_family_it_named() {
    let width_of = |family: Option<&str>| {
        let run = match family {
            Some(name) => text("Handgloves and quartzites").font(name),
            None => text("Handgloves and quartzites"),
        };
        let body: Content = place(Top + Left).body(run);
        let compiled = Compiled::compile_content(
            &body,
            page(),
            std::path::Path::new("."),
            &FontRequest::default(),
        );
        compiled.slide(0).expect("one slide").bounds().width()
    };

    let named = width_of(Some("Courier New"));
    let default = width_of(None);
    println!("Courier New {named:?}, default {default:?}");
    assert!(
        named > default * 1.1,
        "a monospaced face must set this much wider than the default; {named:?} against {default:?} says the run was set in the default",
    );
}

/// A family that is not on the machine is reported rather than swallowed.
///
/// §34: never be quietly wrong when a diagnostic is possible. The deck still
/// renders — falling back is the right behaviour — but the presenter is told
/// which family could not be found.
#[test]
fn a_family_that_is_not_here_is_reported() {
    let body: Content = place(Top + Left).body(text("hello").font("No Such Family"));
    let compiled = Compiled::compile_content(
        &body,
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );

    let said = format!("{:?}", compiled.diagnostics);
    assert!(said.contains("No Such Family"), "nothing mentioned the missing family: {said}");
}
