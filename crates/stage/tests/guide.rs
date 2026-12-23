//! Every example in `docs/writing-a-deck.md`, compiled and laid out.
//!
//! A documentation example that does not compile is worse than none: it costs a
//! reader the time to find out, and it says the guide was not run. Writing this
//! found three of them at once — a colour constructor that is not `const`, and
//! two plot methods that do not exist.
//!
//! It is a test rather than an example file so that it cannot rot: `check.sh`
//! runs it, and an API change that breaks the guide breaks the build.
//!
//! # What it took to make that claim true
//!
//! It was not, for a while, and the way it failed is the reason the assertions
//! below look the way they do.
//!
//! - **It named figures that no longer exist.** `demo/Frames/frame-000.png` went
//!   with the reference decks (ADR-0017); the frames are `assets/frames/` now.
//!   Nothing noticed, because the only thing asserted about a missing figure was
//!   that the slide still laid *something* out — which it does, with a hole in
//!   it. Diagnostics are now read, and a missing figure is an error.
//! - **Its per-slide assertion was a tautology.** `compiled.slide(n).is_some()`
//!   for `n` in `0..compiled.len()` asks whether the first `len` slides exist,
//!   which is what `len` means. It is a count of nodes and a count of lit pixels
//!   now: a slide that laid out to an empty scene is the failure this was for.
//! - **It did not cover the guide's panes or its blends**, which are two of its
//!   longest sections and the newest part of the API (§19b, §19c). Its plots
//!   section is covered the same way, listing and all (§19d).

use stage::prelude::*;
use stage_core::Severity;

/// A colour the way a deck declares one. `Color::new` takes floats and is not
/// `const`; `Color::rgb` is.
const ACCENT: Color = Color::rgb(143, 197, 251);
const RED: Color = Color::rgb(220, 53, 69);
const COOL: Color = Color::rgb(144, 197, 251);
const PI: f64 = std::f64::consts::PI;

/// Where the guide's figures resolve from.
///
/// `examples/`, so a path in a snippet reads the way a path in a deck does. The
/// files themselves are under `examples/assets`, which this repository commits —
/// so one that is not there is a rename, not a machine, and must fail (see
/// `docs/architecture/testing.md`, "Skipping is not passing").
fn assets() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
}

/// The guide's figure snippets, on one slide each in the order the guide gives
/// them.
fn guide_deck() -> Deck {
    let misfit: Vec<[f64; 2]> = (0..20).map(|n| [f64::from(n), 1.0 / f64::from(n + 1)]).collect();
    // What the plots section draws.
    let modelled: Vec<[f64; 2]> =
        (0..=60).map(|i| f64::from(i) / 10.0).map(|x| [x, (-x / 2.4_f64).exp()]).collect();
    let observed: Vec<[f64; 2]> = modelled.iter().copied().step_by(10).collect();
    let fit: Vec<[f64; 2]> = (0..=8).map(|n| [f64::from(n), 0.5 + f64::from(n)]).collect();
    let readings: Vec<[f64; 2]> =
        fit.iter().map(|[x, y]| [*x, y + 0.3 * (x * 2.0).sin()]).collect();
    let errors = [0.5, 0.4, 0.6];
    let sigma = [0.4];
    let spectrum: Vec<[f64; 2]> =
        (0..=30).map(|n| 10f64.powf(f64::from(n) / 10.0)).map(|f| [f, 1.0 / f]).collect();

    Deck::new()
        // "Notes in the PDF", with the guide's `include_str!` written out.
        .metadata("Title", "GMRC '26, Radon Pitch")
        .metadata("Author", "R. Crummett")
        .metadata("Reproduction", "# How these results were made\n")
        .fill(Color::BLACK)
        .title("Every example in the guide")
        .font("Arial")
        .text_size(pt(44.0))
        .text_fill(Color::WHITE)
        .assets(assets())
        // "Pointing at something" and "A map with axes": the deck's own pointer and crosshair.
        .pointer(PointerLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..PointerLook::default()
        })
        .crosshair(CrosshairLook {
            core_rgba: [255, 0, 191, 255],
            outline_rgba: [0, 0, 0, 255],
            ..CrosshairLook::default()
        })
        .slide(content![
            // Text, and formatting inside it.
            place(Top + Left).at(inches(0.6), inches(0.6)).body(
                text("The ").size(pt(44.0))
                    + text("anomaly").bold()
                    + text(" resolved at 2.31 ppm").fill(ACCENT),
            ),
            // Figures, raster or vector.
            place(Top + Left)
                .at(inches(0.6), inches(1.6))
                .body(image("assets/frames/frame-000.png").width(inches(2.0))),
            place(Top + Left)
                .at(inches(3.0), inches(1.6))
                .body(image("assets/tiger.svg").width(inches(1.5))),
            // Mathematics.
            place(Top + Left)
                .at(inches(0.6), inches(3.4))
                .body(math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2 + lambda")),
            place(Top + Left)
                .at(inches(0.6), inches(4.4))
                .body(display_math("integral_0^oo e^(-x^2) dif x = sqrt(pi) / 2")),
            // Links, around anything.
            place(Top + Left)
                .at(inches(0.6), inches(5.4))
                .body(link("https://doi.org/10.1190/1.1440465", text("Backus & Gilbert, 1968"),)),
            place(Top + Left).at(inches(6.0), inches(5.4)).body(link(
                "https://example.org/data",
                image("assets/frames/frame-001.png").width(inches(1.5)),
            )),
        ])
        .slide(content![
            // Lists, boxes, rotation and transparency.
            place(Top + Left).at(inches(0.6), inches(0.6)).body(list([
                "Sizes",
                "Densities",
                "Fourier transforms"
            ])),
            place(Top + Left).at(inches(0.6), inches(3.0)).body(enumerate(["First", "Second"])),
            place(Top + Left).at(inches(6.0), inches(0.6)).body(
                boxed()
                    .stroke(RED, pt(4.0))
                    .inset(inches(0.25))
                    .radius(pt(8.0))
                    .body(text("Warning")),
            ),
            place(Top + Left).at(inches(6.0), inches(3.0)).body(rotate(270.0, text("Depth (m)"))),
            place(Top + Left)
                .at(inches(9.0), inches(3.0))
                .body(opacity(0.35, image("assets/frames/frame-002.png").width(inches(2.0)))),
            // A style said after the block it applies to, which is the shape the
            // guide recommends because there is nothing to wrap.
            place(Bottom + Left)
                .at(inches(0.6), inches(-0.6))
                .body(counter("page") + text(" / ") + counter("total"))
                .size(pt(28.0)),
        ])
        .slide(content![
            // Plots.
            place(Top + Left).at(inches(0.6), inches(0.6)).body(
                plot()
                    .size(inches(7.0), inches(4.0))
                    .x_label("iteration")
                    .y_label("misfit")
                    .series(curve("data", &misfit)),
            ),
            // A name, so a step or the camera can address it.
            place(Top + Right)
                .at(inches(-0.6), inches(0.6))
                .body(tag("anomaly", image("assets/frames/frame-003.png").width(inches(3.0)),)),
            // A live region.
            place(Bottom + Left)
                .at(inches(0.6), inches(-0.6))
                .body(live("reading", text("-.-- ppm"))),
        ])
        .slide(content![
            // A video: a directory of numbered images.
            place(Top + Right)
                .at(inches(-1.0), inches(2.4))
                .body(video("assets/frames").width(inches(7.0)).fps(12.0).looping()),
            place(Bottom + Right)
                .at(inches(-0.6), inches(-0.5))
                .body(styled().size(pt(32.0)).body(counter("page"))),
        ])
        // "Two maps that zoom together" (§19b). Two panes, each bigger than the
        // figure in it, whose figures name one plane — which is what makes the
        // wheel over either one move both.
        .slide(
            slide(content![
                place(Top + Left).at(inches(0.5), inches(1.0)).body(
                    pane("west").width(inches(6.9)).height(inches(3.6)).body(
                        image("assets/magnetics.png").width(inches(6.6)).plane(
                            "survey",
                            extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0),
                        ),
                    ),
                ),
                place(Top + Left).at(inches(8.0), inches(1.0)).body(
                    pane("east").width(inches(6.9)).height(inches(3.6)).body(
                        image("assets/gravity.png").width(inches(6.6)).plane(
                            "survey",
                            extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0),
                        ),
                    ),
                ),
            ])
            .step(look_on("survey", (515_100.0, 4_310_800.0), 1_500.0).label("the anomaly"))
            .step(whole_slide().label("both, whole")),
        )
        // "Two maps in one frame, dissolved" (§19c). The layers are given one
        // width, twice, because that is what makes them register.
        .slide(
            slide(content![
                place(Top + Left).at(inches(2.25), inches(1.5)).body(
                    blend("field")
                        .layer("topography", image("assets/terrain.png").width(inches(11.5)))
                        .layer("gravity", image("assets/bouguer.png").width(inches(11.5))),
                ),
            ])
            .step(blend_to("field", "gravity").label("what is underneath"))
            .step(blend_to("field", 0.5).label("half and half"))
            .step(blend_to("field", "topography")),
        )
        // "Plots": the section's opening example, and "Looking into one".
        .slide(
            slide(content![
                place(Top + Left).at(inches(0.6), inches(0.6)).body(
                    plot()
                        .name("decay")
                        .size(inches(9.6), inches(5.2))
                        .x_label("offset (km)")
                        .y_label("amplitude")
                        .x_range(0.0, 6.0)
                        .y_range(0.0, 1.0)
                        .grid()
                        .legend()
                        .series(curve(math("e^(-x/tau)"), &modelled).colour(COOL).width(pt(3.0)))
                        .series(scatter("observed", &observed).colour(ACCENT))
                        .guide(yline(0.37).dashed().label(math("1/e"))),
                )
            ])
            .step(zoom_plot("decay", (1.8, 3.0), (0.25, 0.5)).label("the knee"))
            .step(zoom_plot_y("decay", 0.0, 1.0))
            .step(whole_plot("decay")),
        )
        // "What a series, an axis and a plot can be told": every line of that
        // listing, on plots small enough to share a slide.
        .slide(content![
            place(Top + Left).at(inches(0.4), inches(0.4)).body(
                small()
                    .legend()
                    .series(curve("fit", &fit).colour(COOL).width(pt(2.5)).dashed())
                    .series(
                        scatter("measured", &readings)
                            .marker(Marker::Diamond)
                            .marker_size(pt(9.0))
                            .error(&errors),
                    )
                    .series(curve("mean", &fit).band(&sigma))
                    .series(line(&fit).fill_to(0.0)),
            ),
            place(Top + Left)
                .at(inches(5.6), inches(0.4))
                .body(small().x_log().y_log().minor_grid().series(line(&spectrum))),
            place(Top + Left).at(inches(10.8), inches(0.4)).body(
                small()
                    .x_tick_every(0.5)
                    .minor_ticks(4)
                    .y_decimals(2)
                    .y_unit("%")
                    .series(line(&fit)),
            ),
            place(Top + Left).at(inches(0.4), inches(4.6)).body(
                small()
                    .x_ticks_at([(0.0, math("0")), (PI, math("pi")), (2.0 * PI, math("2 pi"))])
                    .y_range(10.0, 0.0)
                    .series(line(&fit)),
            ),
            place(Top + Left).at(inches(5.6), inches(4.6)).body(
                small()
                    .pad(0.05)
                    .title("Convergence")
                    .framed()
                    .ticks_inward()
                    .text_size(em(0.5))
                    .guide(yline(6.0).dashed().label("design depth"))
                    .guide(xspan(3.0, 6.0))
                    .note_on(Top + Right, [2.4, 0.37], math("x = tau"))
                    .series(line(&fit)),
            ),
            place(Top + Left)
                .at(inches(10.8), inches(4.6))
                .body(small().hide_x_axis().hide_y_axis().fixed().series(line(&fit))),
        ])
}

/// A plot small enough for six to share a slide.
fn small() -> PlotBuilder {
    plot().size(inches(4.6), inches(3.6))
}

#[test]
fn every_example_in_the_guide_compiles_and_lays_out() {
    let deck = guide_deck();
    let compiled = deck.compile();

    // **Diagnostics first.** Every snippet above names a figure this repository
    // commits, so a missing one is a rename rather than a machine — and the
    // whole reason this test was passing while pointing at figures that had been
    // deleted is that nothing ever looked.
    let errors: Vec<&str> = compiled
        .diagnostics
        .items()
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert!(errors.is_empty(), "the guide's examples report:\n  {}", errors.join("\n  "));

    assert_eq!(compiled.len(), 8, "one slide per group of snippets");
    assert_eq!(deck.state_count(), 16, "the pane, blend and plot sections have steps");

    // Not `slide(n).is_some()` for `n` in `0..len`, which asks whether the first
    // `len` slides exist and is what `len` means. A scene with nothing in it is
    // the failure this is for, and only a count can see it.
    for n in 0..compiled.len() {
        let scene = compiled.slide(n).unwrap_or_else(|| panic!("slide {n} did not lay out"));
        assert!(
            scene.nodes().len() > 4,
            "slide {n} laid out {} node(s), which is not a slide",
            scene.nodes().len()
        );
    }
}

/// And the figures, the plot and the maths actually put ink on the page.
///
/// A node count catches an empty scene; it does not catch a scene full of
/// zero-sized things, which is what a figure that resolved to nothing looks
/// like. This draws each slide and counts what is not the background.
///
/// Renders rather than merely compiles, so it is the slower half and kept
/// separate — and it is the half that would have caught the missing frames on
/// its own.
#[test]
fn every_slide_of_the_guide_draws_something() {
    use stage_core::{Color as CoreColour, Transform};
    use stage_render::{Canvas, scene_render};
    use stage_runtime::Session;

    let deck = guide_deck();
    let compiled = deck.compile();
    if compiled.is_empty() {
        // The one legitimate stand-down: no Arial, so nothing laid out at all.
        stage_testkit::skip("the guide's deck produced no slides here: Arial is missing");
        return;
    }

    const WIDTH: u32 = 640;
    let scale = f64::from(WIDTH) / compiled.page.width.to_pt();
    let height = (compiled.page.height.to_pt() * scale).round() as u32;
    let background = compiled.page.fill.unwrap_or(CoreColour::WHITE);
    let slides = compiled.len();
    let session = Session::new(compiled);

    for n in 0..slides {
        let mut canvas = Canvas::filled(WIDTH, height, background);
        let scene = session.deck.slide(n).expect("a slide");
        scene_render::render(
            scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
        let lit = canvas
            .pixels()
            .iter()
            .filter(|pixel| pixel.to_rgba8()[..3] != background.to_rgba8()[..3])
            .count();
        assert!(lit > 1_000, "slide {n} drew {lit} lit pixel(s), so a figure resolved to nothing");
    }
}
