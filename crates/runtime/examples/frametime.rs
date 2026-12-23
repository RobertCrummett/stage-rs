//! How long a frame takes, at the resolutions a talk is given at.

use stage_core::{Abs, Color, Transform};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_render::{Canvas, scene_render};
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Camera, Session};
use std::path::Path;

/// A slide with the things a real one has: large type, prose, a big figure.
fn slides() -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(0.8)).body(text("Results").size(pt(96.0))),
        place(Top + Left)
            .at(inches(1.0), inches(2.6))
            .body(text("Confidence improves with array density.").size(pt(44.0))),
        place(Top + Right)
            .at(inches(-1.0), inches(2.4))
            .body(image("mars.jpg").width(inches(6.5)),),
    ]
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    let page = Page {
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            ..TextStyle::default()
        },
        ..Page::default()
    };

    let start = std::time::Instant::now();
    let deck = Compiled::compile_content(&slides(), page, &root, &request);
    let compile = start.elapsed();
    if deck.is_empty() {
        eprintln!("no slides");
        return;
    }
    println!("compile: {:.0} ms for {} slide(s)\n", compile.as_secs_f64() * 1000.0, deck.len());

    let page_width = deck.page.width.to_pt();
    let viewport = stage_core::Size::new(deck.page.width, deck.page.height);
    let session = Session::new(deck);

    println!("{:<12} {:>6} {:>10} {:>8}", "resolution", "zoom", "frame (ms)", "fps");
    for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3840, 2160)] {
        for zoom in [1.0, 4.0] {
            let scale = f64::from(w) / page_width;
            let mut camera = Camera::framing(viewport);
            camera.zoom *= zoom;
            let view = Transform::uniform_scale(scale).pre_concat(camera.view(viewport));

            let mut canvas = Canvas::filled(w, h, Color::BLACK);
            // One warm frame first: the glyph atlas fills on the first draw.
            let scene = session.deck.slide(0).expect("a slide");
            scene_render::render(scene, &mut canvas, view, None, &session.deck.textures);

            let runs = 5;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                canvas.clear(Color::BLACK);
                scene_render::render(scene, &mut canvas, view, None, &session.deck.textures);
            }
            let each = start.elapsed().as_secs_f64() / f64::from(runs);
            println!(
                "{:<12} {:>6.1} {:>10.1} {:>8.0}",
                format!("{w}x{h}"),
                zoom,
                each * 1000.0,
                1.0 / each
            );
        }
    }
}
