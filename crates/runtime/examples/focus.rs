//! Semantic camera targeting, animated: §19 and §21 together.
//!
//! Frames a named object, holds, then returns to the whole slide, writing a
//! frame every few steps. Nothing here names a coordinate: the framing is
//! derived from wherever the tagged object ended up.

use std::path::Path;
use std::time::Duration;

use stage_core::{Color, Name};
use stage_deck::prelude::*;
use stage_doc::Item;
use stage_render::{Canvas, scene_render};
use stage_runtime::Session;
use stage_runtime::action::Action;
use stage_runtime::deck::{Compiled, FontRequest};

/// Two slides, the second holding a named figure to fly to.
fn slides() -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Ergodic").size(pt(96.0))),
        Item::Pagebreak,
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Results").size(pt(96.0))),
        place(Top + Right)
            .at(inches(-1.0), inches(2.4))
            .body(tag("figure", image("mars.jpg").width(inches(6.5)),)),
    ]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let tag = args.next().unwrap_or_else(|| "figure".into());
    let prefix = args.next().unwrap_or_else(|| "focus".into());

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let request = FontRequest::default();
    let page = stage_doc::Page {
        text: stage_doc::TextStyle {
            fill: Some(Color::WHITE),
            size: Some(stage_core::Abs::pt(60.0)),
            ..stage_doc::TextStyle::default()
        },
        ..stage_doc::Page::default()
    };
    let deck = Compiled::compile_content(&slides(), page, &root, &request);
    for d in deck.diagnostics.items() {
        println!("{d}");
    }
    if deck.is_empty() {
        eprintln!("no slides");
        return;
    }

    let scale = 1280.0 / deck.page.width.to_pt();
    let mut session = Session::new(deck);
    // The figure is on the second slide.
    session.act(&Action::Advance);

    let Some(name) = Name::new(tag.as_str()) else {
        eprintln!("`{tag}` is not a usable name");
        return;
    };
    println!("named on this slide:");
    if let Some(scene) = session.deck.slide(session.slide()) {
        for (name, _) in scene.named() {
            println!("  {name}");
        }
    }

    session.act(&Action::FocusOn(name));
    if let Some(unresolved) = session.take_unresolved() {
        eprintln!("nothing named `{tag}` on slide {}: {unresolved:?}", session.slide() + 1);
        return;
    }

    let mut frame = 0;
    let shot = |session: &Session, frame: usize| {
        let mut canvas = Canvas::filled(1280, 720, Color::BLACK);
        if let Some(scene) = session.deck.slide(session.slide()) {
            scene_render::render(
                scene,
                &mut canvas,
                session.view(scale),
                None,
                &session.deck.textures,
            );
        }
        let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        let png = stage_image::png::encode_rgba8(1280, 720, &bytes).unwrap();
        let name = format!("{prefix}{frame}.png");
        std::fs::write(&name, png).unwrap();
        println!("  zoom {:>6.2}  -> {name}", session.camera().zoom);
    };

    println!("\nframing `{tag}`:");
    shot(&session, frame);
    while session.tick(Duration::from_millis(50)) {
        frame += 1;
        if frame % 3 == 0 {
            shot(&session, frame);
        }
    }
    frame += 1;
    shot(&session, frame);
}
