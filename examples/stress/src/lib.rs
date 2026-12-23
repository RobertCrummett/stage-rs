//! A deck built to be heavy, and to stay the same size while it is.
//!
//! The engine's benchmarks (`frame_cost`, `glyph_cache`, `overlay_cost`), its
//! GPU agreement census and several behavioural tests all need the same thing:
//! a *realistic* slide, forty times over. A page with a large figure on it,
//! several hundred words, an equation, a plot and a dozen named objects — not
//! three rectangles, which is what a synthetic scene tends to be, and not one
//! slide, which measures nothing about eviction or batching.
//!
//! Two real talks used to supply that. They were somebody's unpublished work
//! and they are gone; this supplies it instead, from public-domain assets and
//! a loop.
//!
//! # Generated is better here, not merely acceptable
//!
//! - The workload is **stated in one place**. [`SLIDES`] and the kinds below
//!   are the whole of it, so "what is being measured?" has an answer that fits
//!   on a screen.
//! - It is the **same on every machine**, and the same next year. A benchmark
//!   against a hand-written deck drifts every time somebody edits a slide.
//! - It can be made bigger **on purpose**. Doubling `SLIDES` doubles the work;
//!   nobody has to write twenty more pages to find out what happens.
//!
//! What it is *not* is a demonstration of good design. Nothing here is
//! arranged to be looked at. `examples/demo` is the deck built to be seen, and
//! `examples/` the ladder built to be read.
//!
//! # What one slide costs
//!
//! Every slide carries a heading, a page number and a paragraph. On top of
//! that the kinds rotate, so the deck as a whole exercises each path a
//! comparable number of times:
//!
//! | kind | what it adds |
//! |---|---|
//! | [`Kind::Raster`] | a nine-megapixel photograph, scaled down — the texture and mip path |
//! | [`Kind::Vector`] | several hundred SVG paths with strokes and joins |
//! | [`Kind::Maths`] | four displayed equations: fractions, radicals, matrices, limits |
//! | [`Kind::Plot`] | two series of six hundred points, with axes, a grid and a legend |
//! | [`Kind::Layered`] | translucent panels over a figure, which is the compositing path |
//! | [`Kind::Blended`] | two co-registered figures held part way between, which is an opacity layer over a texture |
//!
//! Every slide names three objects, so `tab`, the finder and the bounds
//! overlay all have something to walk.

use stage::prelude::*;

/// How many slides the deck has.
///
/// Forty, which is the scale the two talks this replaces were at — 44 and 46 —
/// so the numbers recorded against them stay comparable in kind.
pub const SLIDES: usize = 40;

/// The palette. Nothing here is a design decision; it is contrast.
const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

/// What a slide is made of, beyond the heading and the paragraph.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A large photograph, scaled down.
    Raster,
    /// An SVG of several hundred paths.
    Vector,
    /// Displayed equations.
    Maths,
    /// A plot of two long series.
    Plot,
    /// Translucent panels over a figure.
    Layered,
    /// Two co-registered figures, dissolved part way between (§19c).
    ///
    /// Held at a *fraction* deliberately. An integral mix draws two opaque
    /// images and no layer at all, which the raster kind already covers; a
    /// fraction is a group at partial opacity over an opaque one, which is the
    /// compositing path a blend adds and the one worth putting in front of
    /// every card the census runs on.
    Blended,
}

impl Kind {
    /// The kinds, in the order they rotate.
    const ALL: [Self; 6] =
        [Self::Raster, Self::Vector, Self::Maths, Self::Plot, Self::Layered, Self::Blended];

    /// Which kind slide `n` is.
    #[must_use]
    pub fn of(n: usize) -> Self {
        Self::ALL[n % Self::ALL.len()]
    }
}

/// The deck.
pub fn deck() -> Deck {
    let mut deck = Deck::new()
        .fill(Color::BLACK)
        .title("stress")
        .font("Arial")
        .text_size(pt(30.0))
        .text_fill(Color::WHITE)
        .assets(deck_root!().join("../assets"));
    for n in 0..SLIDES {
        deck = deck.slide(slide_number(n));
    }
    deck
}

/// One slide.
fn slide_number(n: usize) -> Slide {
    let kind = Kind::of(n);
    let body = content![
        place(Top + Left)
            .at(inches(0.8), inches(0.5))
            .body(tag("heading", text(heading(n, kind)).size(pt(54.0)).fill(COOL))),
        place(Top + Left)
            .at(inches(0.8), inches(1.5))
            .body(tag("prose", boxed().width(inches(6.4)).body(paragraph(n).leading(em(0.45))))),
        subject(n, kind),
        place(Bottom + Right)
            .at(inches(-0.5), inches(-0.4))
            .body(counter("page") + text(" / ") + counter("total"))
            .size(pt(24.0))
            .fill(DIM),
    ];

    // A third of the slides have steps, which is roughly what a real talk has
    // and is what makes the state machinery part of what is measured.
    if n.is_multiple_of(3) {
        slide(body)
            .step(look_at("subject").label("the figure"))
            .step(show("aside").whole_slide().dim("subject", 0.35).label("the point"))
    } else {
        slide(body)
    }
}

/// The heading, which differs per slide so no two are the same shaped text.
fn heading(n: usize, kind: Kind) -> String {
    format!("{kind:?} {n:02}")
}

/// A paragraph. Long enough to wrap several times and to differ per slide, so
/// nothing can be cached across slides that should not be.
fn paragraph(n: usize) -> Content {
    text(format!(
        "Slide {n} of the stress deck. This paragraph exists to be laid out: \
         it wraps several times, it carries "
    )) + text("emphasis").bold()
        + text(" and ")
        + text("a colour").fill(ACCENT)
        + text(" inside it, and it ends with ")
        + math("sigma^2 / n")
        + text(" so that the inline mathematics path is walked on every slide.")
}

/// Whatever this slide's kind puts on the right.
fn subject(n: usize, kind: Kind) -> Content {
    let aside = place(Top + Left)
        .at(inches(0.8), inches(6.6))
        .body(tag("aside", text("revealed by the second step").size(pt(26.0)).fill(ACCENT)));
    let main = match kind {
        Kind::Raster => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            image(if n.is_multiple_of(2) { "earth.jpg" } else { "mars.jpg" }).width(inches(7.4)),
        )),
        Kind::Vector => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            boxed()
                .fill(hex("#E8E4DA"))
                .radius(inches(0.12))
                .inset(inches(0.15))
                .body(image("tiger.svg").width(inches(6.1))),
        )),
        // A *different* frame on every slide that has one, so the texture
        // cache holds many distinct figures rather than the same three over
        // and over. That is what makes eviction something a test can watch.
        Kind::Plot if n % 10 == 7 => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            image(format!("frames/frame-{:03}.png", n % 24)).width(inches(7.4)),
        )),
        Kind::Maths => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            boxed().width(inches(7.4)).body(
                styled().size(pt(26.0)).leading(em(0.6)).spacing(em(0.4)).body(
                    display_math("Phi(m) = 1/2 sum_(i=1)^N ((d_i - g_i)/sigma_i)^2")
                        + parbreak()
                        + display_math(
                            "hat(f)(k) = integral_(-oo)^oo f(x) e^(-2 pi i k x) upright(d) x",
                        )
                        + parbreak()
                        + display_math("bold(A) = lr([mat(a_11, a_12; a_21, a_22)])")
                        + parbreak()
                        + display_math(
                            "underbrace(x_1 + dots.c + x_n, \"n terms\") approx bar(x) times n",
                        ),
                ),
            ),
        )),
        Kind::Plot => {
            place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag("subject", curves(n)))
        }
        // The two grids are the same size over the same ground, which is what
        // a blend needs and what nothing in the engine will do for an author.
        Kind::Blended => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            blend("field")
                .layer("topography", image("terrain.png").width(inches(7.4)))
                .layer("gravity", image("bouguer.png").width(inches(7.4)))
                .at(0.4),
        )),
        Kind::Layered => place(Top + Right).at(inches(-0.8), inches(1.5)).body(tag(
            "subject",
            content![
                image("mars.jpg").width(inches(7.4)),
                place(Top + Left).at(inches(0.4), inches(0.4)).body(
                    boxed()
                        .fill(transparentize(Color::BLACK, 30.0))
                        .stroke(ACCENT, inches(0.02))
                        .radius(inches(0.08))
                        .inset(inches(0.2))
                        .body(text("an annotation").fill(ACCENT).size(pt(26.0))),
                ),
                place(Top + Left).at(inches(0.4), inches(2.0)).body(opacity(
                    0.55,
                    boxed().width(inches(3.0)).height(inches(1.4)).fill(COOL).body(text(""))
                )),
            ],
        )),
    };
    main + aside
}

/// Two long series, so a plot slide is a few thousand path segments.
fn curves(n: usize) -> Content {
    let phase = n as f64 * 0.31;
    let decay: Vec<[f64; 2]> = (0..600)
        .map(|i| f64::from(i) / 100.0)
        .map(|x| [x, (-x / 2.4).exp() * (1.0 + 0.2 * (x * 3.0 + phase).sin())])
        .collect();
    let noise: Vec<[f64; 2]> = (0..600)
        .map(|i| f64::from(i) / 100.0)
        .map(|x| [x, 0.5 + 0.35 * ((x * 5.0 + phase).sin() * (x * 1.7).cos())])
        .collect();
    plot()
        .size(inches(7.4), inches(4.6))
        .x_label("offset (km)")
        .y_label("amplitude")
        .x_range(0.0, 6.0)
        .y_range(0.0, 1.0)
        .grid()
        .ink(DIM)
        // Two curves that are told apart by colour alone want a key.
        .legend()
        .series(curve("modelled", &decay).colour(COOL).width(pt(2.0)))
        .series(curve("observed", &noise).colour(ACCENT).width(pt(2.0)))
        .note([2.4, 0.37], "1/e")
        .into()
}
