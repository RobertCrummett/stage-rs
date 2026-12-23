//! How quickly the video keys take effect on a real film (§26).
//!
//! A measurement rather than an assertion, because what it measures is a
//! machine and a file: point `STAGE_FILM` at an `.mp4` and run
//!
//!     cargo test -p stage --release --test video_keys -- --ignored --nocapture
//!
//! It runs a presenting session the way the frame loop does, on the wall
//! clock at sixty frames a second, presses the keys at set times, and reports
//! how long each press took to change the picture, how long every frame's work
//! took, and how many of the film's pictures reached the texture.

use std::time::{Duration, Instant};

use stage_runtime::{Action, Session};

fn film_deck(path: &std::path::Path) -> stage::Deck {
    use stage_deck::prelude::*;
    let name = path.file_name().and_then(|n| n.to_str()).expect("a file name").to_string();
    stage::Deck::new()
        .assets(path.parent().expect("a folder"))
        .slide(content![place(Top + Left).body(video(name).width(inches(16.0)))])
}

/// The texture the film fills, as an identity that changes with every picture.
fn picture(session: &Session) -> Option<stage_render::TextureId> {
    let slot = session.deck.videos.first()?;
    session.deck.textures.get(slot.resource).map(|texture| texture.uid())
}

#[test]
#[ignore = "a measurement on a real film: set STAGE_FILM and run with --ignored --nocapture"]
fn what_the_video_keys_cost() {
    let Ok(path) = std::env::var("STAGE_FILM") else {
        eprintln!("STAGE_FILM is not set");
        return;
    };
    let mut session =
        Session::for_presenting(film_deck(std::path::Path::new(&path)).compile_lazily());
    assert_eq!(session.videos(), 1, "the deck holds the film");

    let frame = Duration::from_secs_f64(1.0 / 60.0);
    let presses = [
        (1.0, Action::ToggleVideo, "play"),
        (4.0, Action::ToggleVideo, "pause"),
        (5.0, Action::ToggleVideo, "play again"),
        (7.0, Action::RewindVideo, "rewind"),
        (8.0, Action::ToggleVideo, "play from the start"),
        (10.0, Action::SeekVideo { fraction: 0.5 }, "seek half way"),
        (11.0, Action::ToggleVideo, "pause"),
    ];
    let start = Instant::now();
    let mut last = start;
    let mut shown = picture(&session);
    let mut next = 0;
    let mut waiting: Option<(&str, Instant)> = None;
    let mut work: Vec<f64> = Vec::new();
    let mut pictures = 0usize;
    let mut playing_time = 0.0f64;
    // Pictures that still changed after a pause, until the next press.
    let mut after_pause: Option<usize> = None;
    while start.elapsed() < Duration::from_secs(12) {
        let now = Instant::now();
        let delta = now - last;
        last = now;
        if next < presses.len() && now.duration_since(start).as_secs_f64() >= presses[next].0 {
            let (_, action, what) = &presses[next];
            session.act(action);
            if let Some((was, when)) = waiting.take() {
                println!(
                    "  {was}: never changed the picture before the next press ({:.0} ms)",
                    when.elapsed().as_secs_f64() * 1e3
                );
            }
            if let Some(moved) = after_pause.take() {
                println!("  ... and {moved} picture(s) changed after that pause");
            }
            if *what != "pause" {
                waiting = Some((what, now));
            } else {
                println!("  {what} at {:.2} s", now.duration_since(start).as_secs_f64());
                after_pause = Some(0);
            }
            next += 1;
        }
        let playing = session.videos_here().any(|p| p.is_playing());
        let t0 = Instant::now();
        session.tick(delta);
        session.sharpen(1.0);
        work.push(t0.elapsed().as_secs_f64() * 1e3);
        if playing {
            playing_time += delta.as_secs_f64();
        }
        let now_shown = picture(&session);
        if now_shown != shown {
            pictures += 1;
            shown = now_shown;
            if let Some(moved) = after_pause.as_mut() {
                *moved += 1;
            }
            if let Some((what, when)) = waiting.take() {
                println!(
                    "  {what}: picture changed {:.0} ms after the press",
                    when.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        if let Some(rest) = frame.checked_sub(now.elapsed()) {
            std::thread::sleep(rest);
        }
    }
    if let Some(moved) = after_pause {
        println!("  ... and {moved} picture(s) changed after that pause");
    }
    work.sort_by(f64::total_cmp);
    let at = |q: f64| work[((work.len() - 1) as f64 * q) as usize];
    println!(
        "frame work: median {:.1} ms, 90% {:.1} ms, 99% {:.1} ms, worst {:.1} ms over {} frames",
        at(0.5),
        at(0.9),
        at(0.99),
        work[work.len() - 1],
        work.len()
    );
    println!(
        "pictures: {pictures} shown in {playing_time:.1} s of playing ({:.1} a second)",
        pictures as f64 / playing_time.max(1e-9)
    );
}

#[test]
#[ignore = "a measurement: run with --release --ignored --nocapture"]
fn what_taking_in_a_4k_picture_costs() {
    let (w, h) = (3840u32, 2160u32);
    let rgba: Vec<u8> = (0..(w * h) as usize)
        .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, (i % 239) as u8, 255])
        .collect();
    let mut cache = stage_render::TextureCache::new();
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(7).expect("seven"));
    let mut times = Vec::new();
    for _ in 0..20 {
        let t0 = Instant::now();
        cache.insert_rgba8(id, w, h, &rgba).expect("a picture");
        times.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "insert_rgba8 of a 3840 x 2160 opaque picture: median {:.1} ms, worst {:.1} ms",
        times[10], times[19]
    );
}
