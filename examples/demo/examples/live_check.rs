//! Drives the demonstration deck's solver without opening a window.
//!
//! What `cargo run -p deck-demo` does on the live slide, minus the window: it
//! starts `solver.py`, applies what arrives, and reports. Useful for checking
//! the whole path — deck, protocol, process, plot — on a machine with no
//! display, and for watching what a solver actually says.

use std::time::{Duration, Instant};

fn main() {
    let deck = deck_demo::deck();
    let compiled = deck.compile();
    if compiled.is_empty() {
        eprintln!("the deck produced no slides; is a font missing?");
        return;
    }

    let mut session = stage_runtime::Session::new(compiled);
    for program in deck.programs() {
        session.attach(program.clone());
    }
    // The live slide is the last one.
    session.act(&stage_runtime::Action::LastSlide);

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut updates = 0;
    while Instant::now() < deadline {
        if session.poll_programs() {
            updates += 1;
        }
        for note in session.take_notes() {
            println!("note: {note}");
        }
        if updates >= 40 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    println!("{updates} update(s) applied");
    session.detach(Duration::from_millis(500));
}
