//! Renders one frame of the demonstration deck with the overlay on, to look at.
use stage_core::{Abs, Color, Transform};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Action, Session, debug};

/// The backend the overlay names. These tests are about the overlay rather
/// than about which renderer drew, so it is fixed.
const SOFTWARE: stage_runtime::debug::Backend = stage_runtime::debug::Backend {
    name: "software",
    device: None,
    declined: 0,
    failed_bands: 0,
    uploaded: None,
};

fn main() {
    let root =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/demo"));
    let deck = deck_demo::deck().assets(root);
    let mut session = Session::new(deck.compile());
    for _ in 0..3 {
        session.act(&Action::NextSlide);
    }
    session.act(&Action::ToggleDebug);
    session.act(&Action::ToggleBounds);

    for _ in 0..120 {
        if !session.tick(std::time::Duration::from_millis(8)) {
            break;
        }
    }
    let width = 1280u32;
    let scale = f64::from(width) / Abs::inches(16.0).to_pt();
    session.sharpen(scale);
    let mut canvas = Canvas::filled(width, width * 9 / 16, Color::BLACK);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(scene, &mut canvas, session.view(scale), None, &session.deck.textures);
    }
    if let Some(scene) = session.outlines() {
        scene_render::render(
            &scene,
            &mut canvas,
            session.view(scale),
            None,
            &session.deck.textures,
        );
    }
    let lines = debug::report(&session, Some(59.4), Some(0.0212), SOFTWARE);
    if let Some(scene) = session.overlay_of(&lines) {
        scene_render::render(
            &scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    for line in &lines {
        println!("{line}");
    }
    let rgba: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let bytes = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &rgba)
        .expect("encoding the frame");
    std::fs::write("overlay.png", bytes).expect("write");
    println!("wrote overlay.png");
}
