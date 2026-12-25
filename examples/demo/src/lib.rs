//! The demonstration deck (AGENTS.md §74).
//!
//! §74 asks for a presentation built specifically to exercise the system, and
//! lists fifteen things it must show. This is that deck, and it is also the
//! acceptance test for Version 1: `cargo test -p deck-demo` compares every
//! state of it against a committed image, so none of the fifteen can quietly
//! stop working.
//!
//! | §74 asks for | Where |
//! |---|---|
//! | 1. title slide | [`title`] |
//! | 2. rich typography | [`title`], [`results`] — weight, colour and style mixed in one sentence |
//! | 3. mathematical equation | [`results`] |
//! | 4. SVG scientific figure | [`figures`] |
//! | 5. large raster figure | [`results`], [`states`] |
//! | 6. hyperlink | [`figures`] |
//! | 7. layered annotations | [`figures`] — a translucent panel over a video |
//! | 8. camera zoom | [`states`] — `look_at`, framed from the object's own bounds |
//! | 9. camera pan | the presenter's, by dragging; a deck cannot pan for them |
//! | 10. animated highlight | [`states`] — a dim, eased, while the camera moves |
//! | 11. live-updating plot | [`live_data`] |
//! | 12. external numerical computation | `solver.py`, run by [`deck`] |
//! | 13. video | [`figures`] |
//! | 14. return to overview | [`states`] — the last step frames the whole slide |
//! | 15. PDF export | `cargo run -p deck-demo -- pdf`, one page per state |
//!
//! The one item that is not in the deck is the pan. A pan is something a
//! presenter does with the mouse or the arrow keys; a deck can put the camera
//! somewhere, and does, but it cannot pan on anybody's behalf.
//!
//! It should also read as something a person would willingly write, which is
//! §74's other requirement and the harder one.

use stage::prelude::*;

/// The palette. §14: colours are the deck's, not the engine's — and `const`,
/// because [`hex`] is checked when the deck is compiled.
const CGEM: Color = hex("#90C5FB");
/// Picked out inside a sentence.
const ACCENT: Color = hex("#F6906D");

/// A slide's heading.
///
/// This is what §14 is about. `SlideTitle` is not a feature of the engine; it
/// is four lines in the deck, and the engine has no idea it exists.
fn slide_title(title: &str) -> Content {
    place(Top + Left).at(inches(1.0), inches(0.8)).body(text(title).size(pt(96.0)))
}

/// The number in the corner.
///
/// The deck cannot know what number a slide is — it is written before the
/// document is broken into pages — so it leaves a `counter` for layout to fill
/// in. That is the whole mechanism; there is no page-number feature.
fn page_number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.6), inches(-0.5))
        .body(counter("page").fill(CGEM).size(pt(32.0)))
}

/// The title slide.
fn title() -> Content {
    content![
        slide_title("Ergodic Acquisition"),
        place(Top + Left)
            .at(inches(1.0), inches(2.6))
            .body(text("Optimised survey design for gradient array DCIP.").size(pt(48.0)),),
        place(Top + Left).at(inches(1.0), inches(4.2)).body(tag(
            "author",
            boxed()
                .stroke(CGEM, inches(0.04))
                .inset(inches(0.35))
                .radius(inches(0.12))
                .fill(transparentize(Color::BLACK, 20.0))
                .body(text("R Nate Crummett").fill(CGEM).size(pt(40.0))),
        )),
        page_number(),
    ]
}

/// A figure, an equation, and a sentence with colour picked out inside it.
fn results() -> Content {
    content![
        slide_title("Results"),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(boxed().width(inches(6.5)).body(
            styled().size(pt(44.0)).body(
                text("The ")
                    + text("anomaly").bold()
                    + text(" resolved at ")
                    + text("2.31 ppm").fill(ACCENT)
                    + text(", consistent with the ")
                    + text("thorium").italic()
                    + text(" ratio downhole."),
            )
        ),),
        // Naming a region makes it a camera target (§19). Press tab while
        // presenting to walk the named objects on a slide; escape returns to
        // the whole page. Nothing about the camera is written here — the
        // framing is derived from wherever this figure ends up.
        place(Top + Right)
            .at(inches(-1.0), inches(2.4))
            .body(tag("figure", image("mars.jpg").width(inches(5.4)),)),
        // Lower than it was: `display_math` sets the sum's bounds above the
        // sigma rather than beside it, so the equation is taller than the
        // inline form that used to be here.
        place(Top + Left).at(inches(1.0), inches(5.9)).body(tag(
            "objective",
            styled()
                .size(pt(44.0))
                // `display_math`, not `math`: an equation on its own line wants
                // its bounds above and below the sigma, and the inline form
                // sets them beside it. That is TeX's rule and the right one --
                // a stacked pair inside a paragraph would push its lines apart
                // -- but it does mean the call is the choice.
                .body(display_math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2 + sqrt(lambda)")),
        )),
        place(Bottom + Left)
            .at(inches(1.0), inches(-0.7))
            .body(text("Confidence improves with array density.").fill(CGEM).size(pt(36.0)),),
        page_number(),
    ]
}

/// Vector graphics, a video, a link, and something layered over a figure.
///
/// §74's items 4, 6, 7 and 13. Together on one slide because that is how a real
/// slide is: several kinds of thing, arranged, with one of them annotated.
fn figures() -> Content {
    content![
        slide_title("What the survey saw"),
        // An SVG figure, parsed into this project's own scene representation:
        // paths rather than a picture, so it stays sharp however far the camera
        // goes in (§9). Its artwork is black, so it sits on a light panel.
        place(Top + Left).at(inches(1.0), inches(2.4)).body(tag(
            "composition",
            boxed()
                .fill(hex("#E8E4DA"))
                .radius(inches(0.12))
                .inset(inches(0.15))
                .body(image("tiger.svg").width(inches(4.1)))
        )),
        place(Top + Left)
            .at(inches(1.0), inches(7.1))
            .body(text("composition, by volume").fill(CGEM).size(pt(28.0)),),
        // A video, placed exactly as a figure is (§26) — a rectangle in the
        // layout, not a mode. `v` plays or pauses it, `r` sends it back.
        place(Top + Right)
            .at(inches(-1.0), inches(2.4))
            .body(tag("wavefield", video("frames").width(inches(7.0)).fps(12.0).looping(),)),
        // Layered over it: source order is draw order (§12), so this panel sits
        // on the video and its text sits on the panel.
        place(Top + Right).at(inches(-1.6), inches(5.6)).body(
            boxed()
                .fill(transparentize(Color::BLACK, 25.0))
                .stroke(ACCENT, inches(0.02))
                .inset(inches(0.2))
                .radius(inches(0.08))
                .body(text("modelled wavefield, 12 Hz").fill(ACCENT).size(pt(28.0))),
        ),
        place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
            text("Method: ").size(pt(32.0))
                + link(
                    "https://doi.org/10.1109/TIT.2006.871582",
                    text("Donoho, Compressed Sensing (2006)").fill(CGEM).size(pt(32.0)).underline(),
                ),
        ),
        page_number(),
    ]
}

/// A slide that changes while it is on screen (§20).
///
/// The same content the user would once have written as four near-identical
/// slides, as one slide and three steps. Each step names an object the body
/// tagged; nothing here writes a coordinate or a camera transform.
fn states() -> stage::prelude::Slide {
    slide(content![
        slide_title("Where the anomaly sits"),
        place(Top + Left)
            .at(inches(1.0), inches(2.4))
            .body(tag("grid", image("earth.jpg").width(inches(4.8)),)),
        place(Top + Right).at(inches(-1.2), inches(2.6)).body(tag(
            "reading",
            boxed()
                .stroke(ACCENT, inches(0.03))
                .inset(inches(0.3))
                .radius(inches(0.1))
                .body(text("2.31 ppm").fill(ACCENT).size(pt(56.0))),
        )),
        place(Bottom + Left).at(inches(1.0), inches(-1.0)).body(tag(
            "conclusion",
            text("Sparsity, not the particular signal.").fill(CGEM).size(pt(40.0)),
        )),
        page_number(),
    ])
    // Fly to the survey grid and talk about it (§74's camera zoom).
    .step(look_at("grid").label("the grid"))
    // Reveal the reading, framed, with the grid pushed into the background —
    // the dim eases while the camera moves (§74's animated highlight).
    .step(show("reading").look_at("reading").dim("grid", 0.35).label("the reading"))
    // Pull back out and land the point (§74's return to overview).
    .step(show("conclusion").whole_slide().dim("grid", 1.0).label("the conclusion"))
}

/// A slide an external program writes on while it is up (§23, §24, §52).
///
/// Nothing here says where the numbers come from. The deck fixes the axes, the
/// colour and the wording; `solver.py` supplies the values, and would work the
/// same if it were C, Julia or MATLAB.
fn live_data() -> Content {
    content![
        slide_title("Watching it converge"),
        place(Top + Left).at(inches(1.0), inches(2.2)).body(live(
            "residual",
            plot()
                .size(inches(9.0), inches(5.5))
                .x_label("iteration")
                .y_label("misfit")
                // Stated, not fitted: an axis that rescales with every point
                // makes a converging solver look like it is standing still.
                .x_range(0.0, 60.0)
                .y_range(0.0, 1.0)
                .grid()
                .series(curve("residual", &[]).colour(ACCENT).width(inches(0.04))),
        )),
        place(Top + Right)
            .at(inches(-1.0), inches(2.6))
            .body(text("misfit").fill(CGEM).size(pt(40.0))),
        place(Top + Right)
            .at(inches(-1.0), inches(3.3))
            .body(live("misfit", text("—").size(pt(72.0))).decimals(4)),
        place(Top + Right)
            .at(inches(-1.0), inches(4.6))
            .body(live("verdict", text("running").size(pt(32.0)).fill(CGEM))),
        page_number(),
    ]
}

/// What Python is called here: a Mac has `python3` and no `python`.
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

/// The deck.
pub fn deck() -> Deck {
    Deck::new()
        .fill(Color::BLACK)
        .title("Ergodic Acquisition")
        .font("Arial")
        .text_size(pt(60.0))
        .text_fill(Color::WHITE)
        .assets(deck_root!().join("../assets"))
        .program(
            // Found beside the deck rather than in the working directory, for
            // the reason §28 gives about never assuming where a talk is run
            // from.
            Program::new(PYTHON)
                .arg(deck_root!().join("solver.py").to_string_lossy().into_owned())
                .directory(deck_root!()),
        )
        .slide(title())
        .slide(results())
        .slide(figures())
        .slide(states())
        .slide(live_data())
}
