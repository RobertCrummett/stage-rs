//! A command is streamed by every band, so its size is a budget.
//!
//! This exists because the first version of the seam missed it. Commands
//! carried copies of the paint, the stroke and the resolved glyph hint, which
//! made one 160 bytes; a sixteen-band frame then streamed sixteen times a
//! slide's worth of them, and the reference decks measured about 5% slower than
//! the scene walk the seam replaced. Borrowing the scene's own node instead
//! took it to 72 and the difference disappeared into the noise.
//!
//! The cap is deliberately not tight. It is here to make a *large* regression —
//! inlining a `Paint`, a `Stroke`, or worse a mask — fail out loud rather than
//! be discovered by a benchmark somebody happened to run.

use stage_render::{ClipShape, RenderCommand};

/// `Transform` alone is 48 bytes and every command needs one, so this is not
/// far above the floor.
const BUDGET: usize = 80;

#[test]
fn a_command_stays_small_enough_to_stream() {
    let size = size_of::<RenderCommand<'_>>();
    assert!(
        size <= BUDGET,
        "a render command is {size} bytes, over the {BUDGET}-byte budget. Every band of a \
         threaded frame streams the whole list, so this is a frame-time regression rather than \
         a memory one. Borrow from the scene rather than copying out of it."
    );
}

#[test]
fn a_clip_entry_stays_small_too() {
    // Far rarer than commands -- one per clip in the scene, not one per shape --
    // so the budget is the same rather than tighter, and this is a tripwire
    // rather than a constraint.
    let size = size_of::<ClipShape<'_>>();
    assert!(size <= BUDGET, "a clip entry is {size} bytes, over the {BUDGET}-byte budget");
}
