//! 10 — Links and names.
//!
//! A hyperlink is content, so anything can be one — a word, a figure, a whole
//! group. A **tag** gives an object a name, and a name is what makes it a
//! camera target, a live target, and something a slide's steps can show or
//! dim (AGENTS.md §17). It is also somewhere a link can lead: `link` goes out
//! of the deck, to a URL, and `link_to` goes within it, to the slide carrying
//! a name (§13).
//!
//!     stage run examples/10-links.rs
//!
//! **Try:** press `tab` to walk the named objects on the slide and `escape` to
//! come back; press `B` to outline every one of them; click a link. The one to
//! the references goes to the next slide, and `ctrl-o` comes back.

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

const DOI: &str = "https://doi.org/10.1109/TIT.2006.871582";

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Links and names")
        .font("Arial")
        .text_size(pt(32.0))
        .assets(deck_root!().join("assets"))
        .slide(content![
            place(Top + Left)
                .at(inches(1.0), inches(0.7))
                .body(text("Links and names").size(pt(60.0))),
            place(Top + Left).at(inches(1.0), inches(2.1)).body(
                text("Method: ")
                    + link(DOI, text("Donoho, Compressed Sensing (2006)").fill(COOL).underline()),
            ),
            place(Top + Left).at(inches(1.0), inches(3.0)).body(
                text("A figure can be a link too:").size(pt(26.0)).fill(DIM)
                    + linebreak()
                    + link(DOI, // Black artwork, so on a light panel; see 08-figures.
                    boxed().fill(hex("#E8E4DA")).radius(inches(0.12)).inset(inches(0.15)).body(image("tiger.svg").width(inches(2.1)))),
            ),
            // A tag names an object. Nothing about the camera is written here:
            // the framing is derived from wherever the object ends up.
            place(Top + Right).at(inches(-1.2), inches(2.4)).body(tag(
                "reading",
                boxed()
                    .stroke(ACCENT, inches(0.03))
                    .radius(inches(0.12))
                    .inset(inches(0.3))
                    .body(text("2.31 ppm").fill(ACCENT).size(pt(56.0))),
            )),
            place(Top + Right)
                .at(inches(-1.2), inches(4.2))
                .body(tag("caption", text("tagged \"reading\"").fill(DIM).size(pt(26.0)))),
            // A link within the deck: to the slide that carries the name.
            place(Top + Left).at(inches(1.0), inches(6.2)).body(
                text("Listed with the others in ")
                    + link_to("donoho-2006", text("the references").fill(COOL).underline()),
            ),
            place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
                text("A name that does not resolve is a diagnostic when the deck is compiled, not a key press that quietly does nothing.")
                    .size(pt(26.0))
                    .fill(DIM),
            ),
        ])
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("References").size(pt(60.0))),
            // The entry is what the citation's name lands on; its DOI is the
            // link out of the deck.
            place(Top + Left).at(inches(1.0), inches(2.1)).body(tag(
                "donoho-2006",
                text("Donoho, D. L., 2006, Compressed sensing: IEEE Transactions on Information Theory, 52, 1289-1306.")
                    + linebreak()
                    + link(DOI, text(DOI).fill(COOL).size(pt(26.0))),
            )),
            place(Bottom + Left).at(inches(1.0), inches(-0.7)).body(
                text("ctrl-o goes back to the slide and step a link within the deck was followed from.")
                    .size(pt(26.0))
                    .fill(DIM),
            ),
        ])
        .run()
}
