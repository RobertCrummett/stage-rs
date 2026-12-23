//! 16 — Blends: two pictures of the same ground, dissolved into one another.
//!
//! A **blend** stacks co-registered layers in one rectangle and dissolves
//! between them (AGENTS.md §19c). Here it is a digital elevation model and the
//! residual gravity beneath it: the same six kilometres by three, drawn at the
//! same size, so nothing moves as one becomes the other.
//!
//!     stage run examples/16-blend.rs
//!
//! **Try:**
//!
//! | | |
//! |---|---|
//! | **shift**-wheel over the map | dissolve it by hand — stop anywhere |
//! | wheel, drag | zoom and pan, which the dissolve is independent of |
//! | right arrow | the steps below, which do the same thing reproducibly |
//! | escape | the whole slide, and the map back where the deck put it |
//!
//! The dissolve works zoomed in exactly as it does zoomed out: the mix is the
//! layers' opacity and the camera is a transform above them, so neither knows
//! about the other. Zoom into the north-west peak first, *then* shift-wheel.
//!
//! # What it is for
//!
//! The white peak in the north-west is a granite standing proud, and it is a
//! gravity high — dense rock, at the surface. The strongest anomaly on the map
//! is not there. It is in the middle, under low ground, which is what a buried
//! body looks like.
//!
//! That reading needs the two pictures **in the same place**. Side by side, an
//! audience has to hold one in their head while looking at the other and match
//! features by eye. Dissolved, the hills stay exactly where they were and the
//! colours change underneath them, and the anti-correlation is simply visible.
//!
//! Compare [15-panes](15-panes.rs), which answers the neighbouring question:
//! two figures that are *not* the same size or the same ground, side by side,
//! zooming together. A blend is for figures that are; panes are for figures
//! that are not.
//!
//! # What the deck says, and what it does not
//!
//! Nothing here registers anything. The two layers are drawn from one origin at
//! the width the deck gives them, and giving them the same width is what makes
//! them line up — so the width is written once, below, and used twice. If they
//! come out different sizes the engine says so; whether two figures of the same
//! size cover the same ground is a question about the world, and a presentation
//! system has no way to ask it (§19b, §19c).
//!
//! # The handout
//!
//! `stage run examples/16-blend.rs pdf` exports **both** maps, on their own
//! pages. A blend is the one thing on a slide whose content the presenter
//! changes rather than a step, so a handout showing whichever mix happened to
//! be current would carry half of the slide and quietly drop the rest.

use stage::prelude::*;

const PAPER: Color = hex("#E8E4DA");
const INK: Color = hex("#1B1B1E");
const WARM: Color = hex("#F6906D");
const COOL: Color = hex("#90C5FB");

/// How wide both figures are drawn, and how tall they come out.
///
/// Two constants, used twice each. Two layers register because they are told
/// the same thing, and writing it once is how a deck keeps that true — the same
/// reason `15-panes.rs` states its survey extent once. Both grids are 1280 x
/// 640 over six kilometres by three, so the height is half the width.
const FIGURE: (f64, f64) = (11.5, 5.75);

/// A caption for one of the two maps, drawn over its bottom-left corner.
///
/// Part of the layer rather than beside it, so it fades with the map it belongs
/// to. A layer is content, not a figure: whatever belongs to one picture goes
/// inside it and dissolves with it.
///
/// Positioned from the **top**, at the figure's own height, rather than with
/// `place(Bottom + ..)`. A layer is laid out in the space available from the
/// blend's origin, which runs to the edge of the page — so "bottom" here means
/// the bottom of the slide, not the bottom of the map.
///
/// The two captions sit at opposite ends of the map on purpose. Half way
/// through a dissolve *both* are on screen at half strength, which is right —
/// they belong to their layers and fade with them — and two half-faded labels
/// on top of each other are unreadable rather than informative.
fn caption(dx: f64, title: &str, note: &str, tint: Color) -> Content {
    place(Top + Left).at(inches(dx), inches(FIGURE.1 - 0.85)).body(
        boxed().fill(with_alpha(INK, 0.72)).inset(inches(0.16)).radius(inches(0.08)).body(
            text(title).size(pt(28.0)).fill(tint) + text("   ") + text(note).size(pt(22.0)),
        ),
    )
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Blends")
        .font("Arial")
        .text_size(pt(24.0))
        .assets(deck_root!().join("assets"))
        .slide(
            slide(content![
                place(Top + Left)
                    .at(inches(0.5), inches(0.3))
                    .body(text("The same ground, twice").size(pt(44.0))),
                // The mount is drawn behind the blend, at the same place, so
                // that a layer with any transparency in it has something to sit
                // on rather than the page.
                place(Top + Left).at(inches(2.25), inches(1.5)).body(
                    boxed().width(inches(FIGURE.0)).height(inches(FIGURE.1)).fill(PAPER),
                ),
                place(Top + Left).at(inches(2.25), inches(1.5)).body(
                    blend("field")
                        .layer(
                            "topography",
                            image("terrain.png").width(inches(FIGURE.0))
                                + caption(0.25, "Topography", "hillshaded", PAPER),
                        )
                        .layer(
                            "gravity",
                            image("bouguer.png").width(inches(FIGURE.0))
                                + caption(6.4, "Residual gravity", "red is dense", WARM),
                        ),
                ),
                place(Bottom + Left).at(inches(0.5), inches(-0.35)).body(
                    text("Shift").fill(COOL)
                        + text("-wheel over the map to dissolve it by hand, at any zoom."),
                ),
            ])
            // The same dissolve a hand does, said reproducibly: a step is what
            // makes it repeatable, reversible and part of a recording. Naming
            // the layer rather than numbering it is what makes the line read.
            .step(look_at("field").label("the survey"))
            .step(blend_to("field", "gravity").label("what is underneath"))
            .step(blend_to("field", 0.5).label("half and half"))
            .step(blend_to("field", "topography").label("back to the surface"))
            .step(whole_slide().label("the whole slide")),
        )
        .run()
}
