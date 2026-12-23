//! A deck for poking at the engine rather than for giving a talk.
//!
//!     ./scripts/build-deck.sh examples/playground.rs
//!     examples/playground.exe            # present it
//!
//! Every slide says what to try on it. Nothing here is a good design; it is a
//! set of handles.
//!
//! The figures come from `examples/assets`, which is why `assets()` points
//! there rather than at this file: a deck's assets live wherever it says they
//! do (§28). They are public domain, and `examples/assets/CREDITS.md` says
//! where each came from.

use stage::prelude::*;

const CGEM: Color = Color::rgb(144, 197, 251);
const WARM: Color = Color::rgb(255, 154, 86);
const DIM: Color = Color::rgb(150, 150, 150);

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .title("Playground")
        .font("Arial")
        .text_size(pt(48.0))
        .text_fill(Color::WHITE)
        // `earth.jpg` is nine megapixels — more than a screen holds — which is
        // exactly what the zoom is for. A deck's assets live wherever it says
        // they do (§28), and `deck_root!()` is the directory this file sits in.
        .assets(deck_root!().join("assets"))
        .slide(opening())
        .slide(zooming())
        .slide(tags())
        .slide(nudging())
        .slide(overlay())
        .slide(everything())
        .run()
}

/// A heading, in the corner, out of the way of whatever is being looked at.
#[track_caller]
fn heading(title: &str) -> Content {
    place(Top + Left).at(inches(0.7), inches(0.5)).body(text(title).size(pt(60.0)))
}

/// The instructions for a slide, bottom left, small.
#[track_caller]
fn hint(lines: &[&str]) -> Content {
    let mut body = Content::new();
    for (n, line) in lines.iter().enumerate() {
        if n > 0 {
            body = body + linebreak();
        }
        body = body + text(*line).size(pt(26.0)).fill(DIM).into_content();
    }
    place(Bottom + Left).at(inches(0.7), inches(-0.5)).body(body)
}

fn number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.6), inches(-0.5))
        .body(counter("page").size(pt(28.0)).fill(CGEM))
}

fn opening() -> Content {
    content![
        place(Horizon + Center).dy(inches(-0.8)).body(text("Playground").size(pt(120.0))),
        place(Horizon + Center)
            .dy(inches(0.4))
            .body(text("six slides of handles to pull").size(pt(36.0)).fill(DIM)),
        hint(&[
            "F1   every key there is, read from the bindings themselves.",
            "right / space / l   forward      left / h   back      j / k   whole slides",
            "gg / G   first / last     zz   back to this step's framing     zi / zo   zoom",
            "D   what the presentation is doing      B   where everything placed is",
        ]),
        number(),
    ]
}

/// The one to spend time on: nine megapixels, and the wheel.
fn zooming() -> Content {
    content![
        heading("Zoom into this"),
        // By its height: the photograph is square, and a square eight inches
        // across on a nine-inch page sits on the title and the hints.
        place(Horizon + Center)
            .dy(inches(-0.45))
            .body(tag("board", image("earth.jpg").height(inches(4.2)))),
        hint(&[
            "wheel   zoom toward the pointer      drag   pan       Escape   back to the whole slide",
            "This figure is 3000 pixels wide, drawn four inches across, so there is a lot more",
            "in it than the screen shows at rest. Zoom in and the wheel keeps every pixel sharp.",
            "Press D first and watch the `figures` and camera lines change while you do it.",
        ]),
        number(),
    ]
}

/// Named objects, steps, and what `B` shows.
fn tags() -> Content {
    content![
        heading("Names"),
        place(Top + Left).at(inches(0.9), inches(2.0)).body(tag(
            "ratio",
            image("mars.jpg").height(inches(3.3)),
        )),
        place(Top + Right).at(inches(-0.9), inches(2.0)).body(tag(
            "ternary",
            image("earth.jpg").height(inches(3.3)),
        )),
        place(Top + Center).dy(inches(5.45)).body(tag(
            "caption",
            text("two named figures and a named caption").size(pt(30.0)).fill(WARM),
        )),
        // Four lines, not ten. This slide is two figures and a caption, and a
        // hint that covers them is a hint about a slide nobody can see; `F1`
        // has the full list and cannot go stale.
        hint(&[
            "B   outline what is named.   shift-B   the inch grid it is measured in.",
            "Point at anything placed for its box, offsets, size and the line that wrote it.",
            "middle-drag  move it.   right-drag  measure.   y  copy.   u  put it back.",
            "F1   all of them.   Or from a shell:  playground.exe names",
        ]),
        number(),
    ]
}

/// Blocks to push around, for the loop the overlay is actually for.
///
/// Deliberately *not* aligned. Three blocks at offsets a tenth of an inch off
/// each other, so dragging one immediately snaps to its neighbour and draws the
/// line it lined up with — which is the thing that is hard to describe and
/// obvious the moment you see it.
fn nudging() -> Content {
    // A slab of a stated size, so its edges are resize handles as well.
    //
    // `#[track_caller]` so the overlay reports the line that *called* this
    // rather than the `place` inside it. Without it all four slabs said
    // `playground.rs:136`, which is true and useless: the number to edit is on
    // the call, and there are four calls. `docs/writing-a-deck.md` says to do
    // this to your own helpers; here is one doing it.
    #[track_caller]
    fn slab(name: &str, dx: f64, dy: f64, colour: Color) -> Content {
        place(Top + Left)
            .at(inches(dx), inches(dy))
            .body(tag(
                name,
                boxed()
                    .width(inches(3.4))
                    .height(inches(1.1))
                    .fill(Color::rgb(34, 38, 46))
                    .stroke(colour, pt(2.0))
                    .inset(pt(14.0))
                    .body(text(name).size(pt(30.0)).fill(colour)),
            ))
    }

    content![
        heading("Nudging"),
        // Almost lined up, and almost evenly spaced. Both are what snapping is
        // for and neither is visible until you try to move one.
        slab("first", 1.0, 1.9, CGEM),
        slab("second", 1.1, 3.3, WARM),
        slab("third", 0.9, 4.7, DIM),
        // Something to measure across to, well clear of them. Four lines of
        // hint sit below 6.2 in, so the column stops above that.
        slab("apart", 11.4, 3.25, CGEM),
        hint(&[
            "middle-drag one onto another. It snaps, draws the line it lined up with, and",
            "says the line of Rust it would now be.   y  copies that.   u  puts it back.",
            "Drag a right or bottom edge to choose a size instead -- a ghost, not a resize.",
            "right-drag between two of them to measure.   shift-B   see the inches.",
        ]),
        number(),
    ]
}

/// What `D` reports, laid out beside a description of each line.
fn overlay() -> Content {
    content![
        heading("The overlay"),
        place(Top + Left).at(inches(0.9), inches(2.1)).body(
            boxed().inset(inches(0.3)).stroke(CGEM, pt(2.0)).radius(pt(8.0)).body(
                styled().size(pt(30.0)).body(
                    text("slide 4/5").fill(CGEM)
                        + text("   which slide, and which step of it")
                        + linebreak()
                        + text("camera 1.00x").fill(CGEM)
                        + text("   where it is, in inches on the page")
                        + linebreak()
                        + text("frames 60/s").fill(CGEM)
                        + text("   and the worst frame in two seconds")
                        + linebreak()
                        + text("figures 3 held").fill(CGEM)
                        + text("   how many, how many MB, how many")
                        + linebreak()
                        + text("            ")
                        + text("thumbnailed, and how far past their stored")
                        + linebreak()
                        + text("            ")
                        + text("resolution the sharpest has been taken"),
                ),
            ),
        ),
        hint(&[
            "D   turn it on. It reads and never writes: turning it off leaves the slide identical.",
            "Anything wrong with the deck is listed there too, three at a time.",
        ]),
        number(),
    ]
}

/// A slide with a bit of everything, to fiddle with in the source.
fn everything() -> Content {
    content![
        heading("Everything else"),
        place(Top + Left).at(inches(0.9), inches(1.7)).body(
            styled().size(pt(30.0)).body(
                text("Mathematics is a tree, not a picture:")
                    + linebreak()
                    + display_math("Phi = sum_(i=1)^n (d_i - m_i)^2 / sigma^2 + lambda")
                    + parbreak()
                    + text("Links work: ")
                    + link("https://example.org", text("press this").fill(CGEM))
                    + parbreak()
                    + list(["lists, rotation, transparency"]),
            ),
        ),
        place(Top + Right)
            .at(inches(-1.4), inches(2.2))
            .body(rotate(-15.0, opacity(0.75, boxed().fill(hex("#E8E4DA")).radius(inches(0.12)).inset(inches(0.15)).body(image("tiger.svg").width(inches(3.7)))))),
        hint(&[
            "Change something in examples/playground.rs, then rebuild:",
            "  ./scripts/build-deck.sh examples/playground.rs",
        ]),
        number(),
    ]
}
