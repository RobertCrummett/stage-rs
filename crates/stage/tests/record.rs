//! Recording a deck frame by frame (§59).
//!
//! The property that matters is determinism. `Session::tick` takes the elapsed
//! time as an argument rather than reading a clock, which was done so that the
//! same sequence of steps always produces the same frames — and a recording is
//! the first thing that actually depends on it. If two runs of the same deck
//! differed, a recording would be a thing you could not check, re-make, or
//! trust.

use std::path::PathBuf;

use stage::prelude::*;
use stage_core::Color;

fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stage-record-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

/// A deck with a camera move in it, so there is a transition to record.
fn deck() -> Deck {
    Deck::new()
        .title("A recording")
        .font("Arial")
        .text_size(pt(60.0))
        .text_fill(Color::WHITE)
        .fill(Color::BLACK)
        .slide(
            slide(content![
                place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("here", text("Here"))),
                place(Bottom + Right)
                    .at(inches(-1.0), inches(-1.0))
                    .body(tag("there", text("There"))),
            ])
            .step(look_at("there"))
            .step(whole_slide()),
        )
}

/// Every frame written under a prefix, in order.
fn frames(dir: &std::path::Path) -> Vec<Vec<u8>> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("the directory")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "png"))
        .collect();
    names.sort();
    names.iter().map(|path| std::fs::read(path).expect("a frame")).collect()
}

/// Whether a deck that compiled to nothing is this machine's doing.
///
/// `true` when a face it named is not here, which is a machine that cannot
/// answer the question (§36) and the one reason to stand down. **Panics for
/// anything else.** Every test in this file used to take *any* empty
/// compilation as "(fonts?)" and skip, so a deck that lays out to nothing on a
/// machine with every font it asked for -- a regression of the loudest kind --
/// was reported as a machine without Arial, and the byte-identical-recording
/// property went unchecked with nothing saying so. `stage::regression` had the
/// same hole and closed it the same way.
fn stood_down(compiled: &stage_runtime::Compiled) -> bool {
    if !compiled.is_empty() {
        return false;
    }
    let fonts_missing = compiled.font_problems().any(|report| report.resolved.is_none());
    match why_empty(fonts_missing) {
        Ok(()) => {
            stage_testkit::skip("the deck did not compile here: a font it names is missing");
            true
        }
        Err(complaint) => panic!("{complaint}"),
    }
}

/// What an empty compilation means: a stand-down, or a broken deck.
///
/// Apart from [`stood_down`] so the rule can be tested, since no machine has
/// both Arial and no Arial.
fn why_empty(fonts_missing: bool) -> Result<(), String> {
    if fonts_missing {
        return Ok(());
    }
    Err("the deck produced no slides, and every face it asked for resolved on this machine -- \
         so this is the deck rather than the fonts"
        .to_string())
}

#[test]
fn a_deck_that_lays_out_to_nothing_is_a_failure_unless_a_font_is_missing() {
    assert_eq!(why_empty(true), Ok(()), "a machine without the face cannot answer");
    let complaint = why_empty(false).expect_err("an empty deck with its fonts is broken");
    assert!(complaint.contains("the deck rather than the fonts"), "{complaint}");
}

/// Records [`deck`] into a directory, or `None` where this machine cannot.
fn record_into(dir: &std::path::Path, fps: u32, hold: f64) -> Option<usize> {
    let deck = deck();
    let compiled = deck.compile();
    if stood_down(&compiled) {
        return None;
    }
    let prefix = dir.join("f");
    let code = stage::driver::record(
        compiled,
        deck.state_count(),
        prefix.to_str().expect("a utf-8 path"),
        fps,
        hold,
        320,
        0,
    );
    assert_eq!(code, 0, "recording reported a failure");
    Some(frames(dir).len())
}

#[test]
fn the_same_deck_records_the_same_frames_twice() {
    let first = workspace("determinism-a");
    let second = workspace("determinism-b");
    if record_into(&first, 10, 0.5).is_none() {
        return;
    }
    record_into(&second, 10, 0.5);

    let (a, b) = (frames(&first), frames(&second));
    assert!(!a.is_empty(), "a recording with no frames in it");
    assert_eq!(a.len(), b.len(), "two runs produced different numbers of frames");
    for (n, (one, two)) in a.iter().zip(&b).enumerate() {
        assert!(one == two, "frame {} differs between two runs of the same deck", n + 1);
    }
}

#[test]
fn a_camera_move_is_drawn_rather_than_skipped_over() {
    // The first version advanced the clock to the end of the transition and
    // *then* drew, so it counted the moving frames and recorded none of them:
    // every frame of a state was the state already arrived at.
    let dir = workspace("moves");
    if record_into(&dir, 10, 0.5).is_none() {
        return;
    }
    let all = frames(&dir);

    // A hold is 5 frames at these settings, so a state with a camera move has
    // more than 5. And within the recording, consecutive frames must differ
    // somewhere: a move drawn is a move that changes the picture.
    let distinct: std::collections::HashSet<&Vec<u8>> = all.iter().collect();
    assert!(
        distinct.len() > 3,
        "only {} distinct frames in {}: the camera move was not drawn",
        distinct.len(),
        all.len()
    );
}

#[test]
fn a_recording_holds_on_every_state() {
    let dir = workspace("holds");
    let Some(count) = record_into(&dir, 8, 1.0) else { return };
    // Three states, eight frames of hold each, plus whatever the two moves
    // took. Never fewer than the holds.
    assert!(count >= 24, "{count} frames is fewer than three states can hold for");
}

/// Every frame that was drawn reaches the disk.
///
/// Frames are compressed a batch at a time, one thread each, because
/// compression is most of what recording costs. The hazard that introduces is a
/// final partial batch that is drawn, queued and never written -- and it passes
/// every other test here, because both runs of the determinism check lose the
/// same tail and still agree with each other.
///
/// So this counts against an expectation that does *not* move with the bug: a
/// deck with no camera moves has no transition frames, so it records exactly
/// `states x holding` of them and nothing else. A first version compared the
/// file count against the highest file *number*, which shrinks along with it
/// and therefore passed with the flush deliberately removed.
#[test]
fn no_frame_is_drawn_and_then_dropped() {
    let still = Deck::new()
        .title("No camera moves")
        .font("Arial")
        .text_size(pt(60.0))
        .text_fill(Color::WHITE)
        .fill(Color::BLACK)
        .slides((1..=5).map(|n| {
            content![place(Top + Left).at(inches(1.0), inches(1.0)).body(text(format!("{n}")))]
        }));
    let compiled = still.compile();
    if stood_down(&compiled) {
        return;
    }
    let states = still.state_count();

    // Seven frames a second held for three sevenths of a second is three frames
    // a state: fifteen in all, which is not a round multiple of any plausible
    // core count and so leaves a final batch partly full.
    let (fps, hold) = (7u32, 3.0 / 7.0);
    let holding = (f64::from(fps) * hold).round().max(1.0) as usize;

    let dir = workspace("no-dropped-tail");
    let prefix = dir.join("f");
    let code = stage::driver::record(
        compiled,
        states,
        prefix.to_str().expect("a utf-8 path"),
        fps,
        hold,
        320,
        0,
    );
    assert_eq!(code, 0, "recording reported a failure");

    assert_eq!(
        frames(&dir).len(),
        states * holding,
        "a deck with no camera moves records exactly its states times its hold;          fewer means a batch was drawn and dropped"
    );
}
