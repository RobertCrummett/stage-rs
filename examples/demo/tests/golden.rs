//! The demonstration deck must keep looking the way it looks.
//!
//! §36: a reference presentation is a regression test. Two regressions this
//! project has already had — every deck compiling to a single slide, and a
//! centred sentence drawing its emphasis on top of itself — change these
//! images and nothing else that is checked automatically.

#[test]
fn the_demo_deck_still_looks_right() {
    stage::regression::check(&deck_demo::deck(), "deck_demo", 8);
}
