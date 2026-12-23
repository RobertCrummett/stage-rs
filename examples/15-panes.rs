//! 15 — Panes: two windows over the same ground, zooming together.
//!
//! A pane is a window with a view of its own, so zooming inside one changes
//! that part of the screen and leaves the rest of the slide alone. Give two
//! panes figures that declare the same **coordinate plane** and their views
//! track each other: the same place, at the same scale, in both (§19b).
//!
//!     stage run examples/15-panes.rs
//!
//! **Try:**
//!
//! | | |
//! |---|---|
//! | wheel over either map | both zoom, to the same ground |
//! | drag inside one | the other follows |
//! | **ctrl**-wheel | the whole slide, wherever the pointer is |
//! | right arrow | the steps below, which drive both windows at once |
//! | escape | over a window, that window; away from both, everything |
//!
//! Zoom into the low left of centre: it is *blue* in the magnetics and
//! *yellow* in the gravity — dense and reversely magnetised. That comparison is
//! the reason to build any of this, and an audience can only make it while both
//! pictures are on the same ground at the same magnification.
//!
//! # The window is not the figure
//!
//! Each pane is a whole half of the screen and each figure is smaller than the
//! one it sits in. That is deliberate and is what makes this behave like a
//! split view rather than like two picture frames: zooming fills the half with
//! data rather than stopping at the edge of an image.
//!
//! # What the deck says, and what it does not
//!
//! `extent(..)` gives the four numbers `gdalinfo` prints, in that order. It
//! **calibrates** the figure and does not fence it: the map it defines is valid
//! outside the survey too, so zooming past a corner keeps working and keeps
//! tracking rather than stopping at the edge.
//!
//! The two figures are deliberately **different sizes** — 640 x 320 and 480 x
//! 240 pixels, drawn 6.6 and 5.2 inches wide. Nothing requires them to match.
//! What has to match is the ground they cover, and they say what that is.
//!
//! Nothing here knows what a projection is. A plane is a name and an affine
//! map; if two figures claim the same plane and were exported differently, they
//! will zoom together and be wrong, and no part of this can tell. That is an
//! authoring error like a mislabelled axis — and it is the price of a
//! presentation system not becoming a geospatial one.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const WARM: Color = hex("#F6906D");
const PAPER: Color = hex("#E8E4DA");

/// The ground both surveys cover: six kilometres east by three north.
///
/// One constant, used twice. Two figures agree about a plane because they are
/// told the same thing, and writing it once is how a deck keeps that true.
fn survey() -> Extent {
    extent(512_000.0, 4_310_000.0, 518_000.0, 4_313_000.0)
}

/// The dense, reversely magnetised body: a low in one map and a high in the
/// other. Written once so the caption and the step cannot disagree.
const ANOMALY: (f64, f64) = (515_100.0, 4_310_800.0);

/// One half of the screen: a caption, a mount, and a window onto a figure.
///
/// The window is 7.5 by 5.6 inches and the figure inside it is at most 6.6
/// wide — so the pane has room around the data, and zooming fills the half
/// rather than running out of picture.
///
/// The paper is drawn **behind** the pane rather than inside it, at the same
/// size, so it is the window's own background and stays put. Inside, it is
/// content: it zooms with the figure, and a magnified view shows its edge
/// sliding about, which is not what a mount is for.
fn half(name: &str, caption: &str, figure: &str, width: Abs, tint: Color) -> Content {
    content![
        place(Top + Left).at(inches(0.0), inches(0.0)).body(text(caption).size(pt(30.0)).fill(tint)),
        place(Top + Left)
            .at(inches(0.0), inches(0.55))
            .body(boxed().width(inches(7.5)).height(inches(5.6)).fill(PAPER)),
        place(Top + Left).at(inches(0.0), inches(0.55)).body(
            pane(name).width(inches(7.5)).height(inches(5.6)).body(
                place(Horizon + Center).body(image(figure).width(width).plane("survey", survey())),
            ),
        ),
    ]
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Panes")
        .font("Arial")
        .text_size(pt(24.0))
        .assets(deck_root!().join("assets"))
        .slide(
            slide(content![
                place(Top + Left)
                    .at(inches(0.5), inches(0.35))
                    .body(text("Two surveys, one piece of ground").size(pt(44.0))),
                place(Top + Left)
                    .at(inches(0.4), inches(1.4))
                    .body(half("magnetics", "Magnetics", "magnetics.png", inches(6.6), WARM)),
                place(Top + Left)
                    .at(inches(8.1), inches(1.4))
                    .body(half("gravity", "Gravity", "gravity.png", inches(5.2), COOL)),
                place(Bottom + Left).at(inches(0.5), inches(-0.45)).body(
                    text("Wheel or drag over either map — both follow. ")
                        + text("Ctrl").fill(WARM)
                        + text("-wheel zooms the slide."),
                ),
            ])
            // A step frames a *place*, not an object: both windows go there,
            // showing the stated amount of ground, whatever size either figure
            // happens to be drawn at.
            .step(look_on("survey", ANOMALY, 2_200.0).label("the anomaly"))
            .step(look_on("survey", ANOMALY, 900.0).label("closer"))
            .step(
                look_on("survey", (513_400.0, 4_311_900.0), 1_600.0)
                    .label("the magnetic high to the north-west"),
            )
            .step(whole_slide().label("back")),
        )
        .run()
}
