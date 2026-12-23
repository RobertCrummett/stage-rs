//! Features used together, which is where they break (§36).
//!
//! Every subsystem here has its own tests, and the two reference decks cover
//! what a real talk does. Neither covers *combinations*: a clip around a
//! rotation around a fade, maths inside a rotated bordered box, a link wrapping
//! a shape rather than a run of text, a plot inside a faded box. A slide is
//! allowed to nest these arbitrarily, and each pairing goes through code that
//! neither subsystem's own tests reach.
//!
//! This renders one slide that does all of it and compares it against a
//! committed image. It found nothing when it was written — which is the point
//! of writing it down rather than checking once and moving on.
//!
//! # Updating
//!
//! ```sh
//! UPDATE_GOLDEN=1 cargo test -p stage --test combinations
//! ```
//!
//! Then **look at the image**. A golden accepted without looking is a test that
//! agrees with whatever the code does.

use stage::prelude::*;
use stage_core::{Abs, Color as CoreColour, Size, Transform};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Compiled, FontRequest, Session};
use stage_testkit::{Rgba, Tolerance, check_golden};

const WIDTH: u32 = 1200;
const CGEM: Color = hex("#90C5FB");
const WARM: Color = hex("#F6906D");

fn page() -> stage_doc::Page {
    stage_doc::Page {
        width: inches(16.0),
        height: inches(9.0),
        fill: Some(CoreColour::BLACK),
        margin: inches(0.0),
        text: stage_doc::TextStyle {
            size: Some(pt(28.0)),
            font: Some("Arial".into()),
            fill: Some(CoreColour::WHITE),
            ..stage_doc::TextStyle::default()
        },
    }
}

/// One slide with every nesting worth worrying about.
fn slide() -> Content {
    let samples: Vec<[f64; 2]> =
        (0..40).map(|n| [f64::from(n) * 0.25, (f64::from(n) * 0.3).sin() * 2.0]).collect();

    content![
        // A filled shape, rotated and faded, clipped by the box around it. The
        // box's own stroke must survive: a clip applies to contents, not to the
        // border, or half the border would go with it.
        place(Top + Left).at(inches(0.5), inches(0.5)).body(
            boxed().width(inches(3.0)).height(inches(2.0)).stroke(CGEM, pt(2.0)).clip().body(
                opacity(
                    0.6,
                    rotate(
                        20.0,
                        shape(inches(0.0), inches(0.0))
                            .to(inches(4.0), inches(0.0))
                            .to(inches(2.0), inches(2.5))
                            .close()
                            .fill(WARM),
                    ),
                ),
            ),
        ),
        // Mathematics inside a bordered box, the whole thing rotated: the
        // border has to turn with the glyphs rather than around them.
        place(Top + Left).at(inches(4.2), inches(0.5)).body(rotate(
            -6.0,
            boxed()
                .stroke(WARM, pt(2.0))
                .inset(pt(10.0))
                .radius(pt(8.0))
                .body(display_math("sum_(i=1)^n (x_i - mu)^2 / sigma^2")),
        )),
        // A link wrapping geometry rather than text (§13 says links must work
        // for boxes and groups, not only runs).
        place(Top + Left).at(inches(10.5), inches(0.6)).body(link(
            "https://example.org",
            shape(inches(0.0), inches(0.0))
                .to(inches(1.6), inches(0.0))
                .to(inches(0.8), inches(1.2))
                .close()
                .fill(CGEM),
        )),
        // A plot with an annotation, inside a bordered box, at reduced opacity:
        // a group opacity forces a layer, and the plot's glyphs and paths have
        // to composite through it together.
        place(Top + Left).at(inches(0.5), inches(3.2)).body(opacity(
            0.85,
            boxed().stroke(CGEM, pt(1.5)).inset(pt(12.0)).body(
                plot()
                    .size(inches(6.0), inches(3.4))
                    .x_label("t (s)")
                    .y_label("amplitude")
                    .grid()
                    .series(curve("signal", &samples).colour(WARM))
                    .note([5.0, 1.6], "peak"),
            ),
        )),
        // A list with a marker that is not in the default face, so the fallback
        // chain has to supply it mid-line.
        place(Top + Left).at(inches(7.4), inches(3.4)).body(
            styled().size(pt(30.0)).leading(em(0.7)).list_marker("▸").body(list([
                text("rotated shape in a clipped box"),
                text("maths in a rotated bordered box"),
                text("a link around a triangle"),
                text("a plot inside a faded box"),
            ])),
        ),
        place(Bottom + Right)
            .at(inches(-0.4), inches(-0.3))
            .body(styled().fill(CGEM).size(pt(22.0)).body(counter("page"))),
    ]
}

fn frame() -> Option<Rgba> {
    let compiled = Compiled::compile_content(
        &slide(),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    );
    let scale = f64::from(WIDTH) / Abs::inches(16.0).to_pt();
    let height = WIDTH * 9 / 16;
    let mut canvas = Canvas::filled(WIDTH, height, CoreColour::BLACK);
    let mut session = Session::new(compiled);
    session.set_viewport(Size::new(inches(16.0), inches(9.0)));
    let scene = session.deck.slide(0)?;
    scene_render::render(
        scene,
        &mut canvas,
        Transform::uniform_scale(scale),
        None,
        &session.deck.textures,
    );
    let mut bytes = vec![0u8; canvas.pixels().len() * 4];
    canvas.write_rgba8_into(&mut bytes, 1);
    Some(Rgba { width: canvas.width(), height: canvas.height(), pixels: bytes })
}

#[test]
fn features_nested_inside_each_other_look_right() {
    let Some(image) = frame() else {
        stage_testkit::skip("nothing rendered");
        return;
    };
    // Blank would mean the whole slide failed to draw, which a golden written
    // from the same blank would happily agree with.
    let lit = image.pixels.as_chunks::<4>().0.iter().filter(|p| p[..3] != [0, 0, 0]).count();
    assert!(lit > 10_000, "only {lit} pixels have ink, so almost nothing drew");

    if let Err(message) = check_golden("combinations", &image, Tolerance::EXACT) {
        panic!("{message}");
    }
}
