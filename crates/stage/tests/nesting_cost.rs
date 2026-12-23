//! How the cost of laying out a deck grows with nesting depth.
use stage::prelude::*;
use stage_core::Color;
use std::time::Instant;

#[test]
#[ignore = "a measurement, not an assertion"]
fn nesting_cost() {
    for depth in [4usize, 16, 64, 256] {
        let mut body = text("deep").into_content();
        for _ in 0..depth {
            body = boxed().body(body);
        }
        let started = Instant::now();
        let compiled = Deck::new().font("Arial").text_fill(Color::WHITE).slide(body).compile();
        println!("depth {depth:2}: {:?} ({} slide)", started.elapsed(), compiled.len());
    }
}
