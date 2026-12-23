//! 17 — A film: the same video, from one file.
//!
//! `14-video` plays a directory of numbered frames. This plays an `.mp4`, and
//! the only thing that changes in the deck is the name: a *directory* is frames
//! this project decodes itself, a *file* is a compressed video the operating
//! system decodes (ADR-0009). Everything else — where it goes, what is on top
//! of it, the camera, `v` and `r` — is the same node.
//!
//!     stage run examples/17-film.rs
//!
//! **Try:** `v` plays or pauses both, `r` sends both back to the start. They
//! are the same twenty-four pictures, so they should move together: one is
//! read from twenty-four PNGs and the other is H.264 through Media Foundation,
//! and they share no code below the player.
//!
//! Then take hold of it, which is what a film in a talk is for:
//!
//! | key | |
//! |---|---|
//! | `.` `,` | one frame on, one frame back — and it stops there. Hold to walk |
//! | `>` `<` | a second on, a second back |
//! | `+` `-` | twice as fast, half as fast; `r` puts the speed back as well |
//! | `1` to `9` | jump to that many tenths of the way through |
//!
//! `D` says which frame each one is on. Step both to the same frame and they
//! are the same picture, from two decoders: a file is stepped *backwards* by
//! going to the key frame before and reading forward, and nothing above the
//! decoder can tell.
//!
//! # Which to use
//!
//! Frames when you have frames — a simulation writes them, they need no codec,
//! and they are exact. A file when a file is what you have, or when the frames
//! would be a gigabyte: the film this was built for is 841 frames of 1920 x
//! 1080, which is 976 MB as PNGs and 30 MB as an `.mp4`.
//!
//! A file carries its own times, so `.fps` is for directories; a file has no
//! sound here (§26 says "eventually"); and what a machine can decode is that
//! machine's business — H.264 in an `.mp4` is the one every Windows has. A deck
//! that names a film this machine cannot play still opens, with the reason
//! where `check` prints it.

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn caption(words: &str) -> Content {
    boxed()
        .fill(transparentize(Color::BLACK, 25.0))
        .stroke(ACCENT, inches(0.02))
        .radius(inches(0.08))
        .inset(inches(0.2))
        .body(text(words).fill(ACCENT))
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("A film")
        .font("Arial")
        .text_size(pt(28.0))
        .assets(deck_root!().join("assets"))
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(0.7)).body(text("A film").size(pt(60.0))),
            // A file: the name is the whole difference.
            place(Top + Left)
                .at(inches(1.0), inches(2.2))
                .body(tag("film", video("wavefield.mp4").width(inches(6.6)).looping())),
            place(Top + Left).at(inches(1.3), inches(2.5)).body(caption("one file, 57 kB")),
            // A directory: the frames that file was encoded from.
            place(Top + Left)
                .at(inches(8.4), inches(2.2))
                .body(tag("frames", video("frames").width(inches(6.6)).fps(12.0).looping())),
            place(Top + Left).at(inches(8.7), inches(2.5)).body(caption("24 frames, 1.3 MB")),
            place(Top + Left).at(inches(1.0), inches(6.6)).body(
                boxed().width(inches(14.0)).body(
                    styled().fill(DIM).leading(em(0.45)).body(text(
                        "the same pictures twice: on the left the operating system decodes H.264, on the right this project reads PNGs. Nothing above the decoder knows which is which.",
                    )),
                ),
            ),
            // The keys, on the slide, because a film is for taking hold of.
            place(Bottom + Left).at(inches(1.0), inches(-0.5)).body(
                text("v  play or pause      ,  .  a frame back or on      -  +  slower or faster      1 to 9  jump      r  the start")
                    .size(pt(20.0))
                    .fill(ACCENT),
            ),
        ])
        .run()
}
