//! 18 — A cued film: the steps run the video.
//!
//! `17-film` is driven by hand: `v`, `.`, `,` and the rest. That is right for
//! exploring, and wrong for the sentence you have rehearsed — "the source
//! fires … *here* is the reflection" — where the film should stop on the same
//! frame every time you give the talk. So a step can say it:
//!
//! ```text
//! .step(play("film"))                       it runs
//! .step(seek("film", 1.25).pause("film"))   that frame, held
//! .step(seek("film", 0.0).speed("film", 0.25).play("film"))
//! ```
//!
//!     stage run examples/18-cued.rs
//!
//! **Try:** the right arrow, four times. Then the left arrow: a cue is carried
//! out when its state is entered, from either direction, so stepping back onto
//! "that frame, held" holds that frame again.
//!
//! # What a cue is, and is not
//!
//! Every other step says what is *true* in a state — this is visible, that is
//! dimmed, the camera is here. A video has a clock of its own, so a cue is an
//! *instruction* instead: do this on the way in. A step that says nothing about
//! the film leaves it alone, which is why the third step below can reveal a
//! label while the picture stays held — and why the keys still work between
//! steps, on whatever the last cue left.
//!
//! A cue names one video. With two on a slide, `play("left")` runs one of them,
//! which the `v` key — every video on the slide — cannot.
//!
//! `record` and `pdf` follow the cues like everything else a step does:
//!
//!     stage run examples/18-cued.rs pdf cued.pdf

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("A cued film")
        .font("Arial")
        .text_size(pt(28.0))
        .assets(deck_root!().join("assets"))
        .slide(
            slide(content![
                place(Top + Left)
                    .at(inches(1.0), inches(0.7))
                    .body(text("A cued film").size(pt(60.0))),
                place(Top + Left)
                    .at(inches(1.0), inches(2.0))
                    .body(tag("film", video("wavefield.mp4").width(inches(9.0)))),
                // Hidden until a step shows it: source order is draw order, so
                // it sits on the film.
                place(Top + Left).at(inches(5.2), inches(5.4)).body(tag(
                    "label",
                    boxed()
                        .fill(transparentize(Color::BLACK, 25.0))
                        .stroke(ACCENT, inches(0.02))
                        .radius(inches(0.08))
                        .inset(inches(0.2))
                        .body(text("reflected off the interface").fill(ACCENT)),
                )),
                place(Top + Left).at(inches(10.6), inches(2.0)).body(
                    boxed().width(inches(4.6)).body(
                        styled().fill(DIM).leading(em(0.45)).body(text(
                            "press the right arrow: it plays, stops on one frame, is \
                             labelled there, and then runs again from the start at a \
                             quarter of the speed.",
                        )),
                    ),
                ),
            ])
            .step(play("film").label("the source fires"))
            .step(seek("film", 1.25).pause("film").label("the reflection, held"))
            // Says nothing about the film, so the frame stays where it is.
            .step(show("label").label("and named"))
            .step(
                hide("label")
                    .seek("film", 0.0)
                    .speed("film", 0.25)
                    .play("film")
                    .label("again, slowly"),
            ),
        )
        .run()
}
