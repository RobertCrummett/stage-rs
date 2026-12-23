//! Does the glyph cache pay for itself, and on which workload? §68 wants
//! measurements, not intuition.
//!
//! Two workloads, because a cache that helps one can hurt the other and only
//! measuring both says which design is right:
//!
//! - **A static slide.** Every glyph lands on the same device transform every
//!   frame, so keys repeat and a cache should win outright.
//! - **A camera pan.** Every glyph lands on a *fresh* fractional offset every
//!   frame, so keys never repeat across frames and a cache has nothing to
//!   reuse. This is the workload that decides the design: if caching costs
//!   anything here, it costs it while the picture is moving, which is when an
//!   audience can see it.
//!
//! Three draw strategies are compared on each:
//!
//! - `direct` — fill every outline every frame, which is what the renderer did
//!   before any cache existed.
//! - `eager` — a cache with no admission policy: rasterize a mask the first
//!   time a key is seen, keep it, blit it. What the obvious implementation does.
//! - `admitted` — the policy this project settled on: rasterize only on a key's
//!   *second* sighting, and fall through to a direct fill until then.
//!
//! Placements are computed outside the timed regions, so what is timed is
//! drawing and nothing else. An earlier version of this file built its
//! placement list inside the loop and charged every strategy for the
//! allocation, which moved the direct baseline by seven milliseconds.

use std::collections::HashMap;
use std::time::Instant;

use stage_core::{Abs, Color, Paint, Transform};
use stage_render::glyph_atlas::TOLERANCE;
use stage_render::{Canvas, GlyphAtlas, GlyphKey, GlyphMask};
use stage_text::{Font, FontChain, GlyphId, Role, shape};

const BODY: &str = "The radiometric survey resolved a potassium anomaly at 2.31 ppm \
across the eastern block, consistent with the thorium ratio measured downhole.";

const FRAMES: usize = 20;
const LINES: usize = 12;
const SIZE: f64 = 28.0;

/// One glyph to draw: which glyph of which font, and where.
#[derive(Copy, Clone)]
struct Placed {
    font: usize,
    glyph: GlyphId,
    device: Transform,
}

fn main() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let Ok(data) = std::fs::read(format!("{windir}/Fonts/arial.ttf")) else {
        eprintln!("Arial unavailable");
        return;
    };
    let font = Font::parse(&data).expect("arial");
    let mut chain = FontChain::new();
    chain.push(font, Role::Text);

    let run = shape(&chain, BODY, SIZE, Role::Text);
    println!("{} glyphs per line, {LINES} lines, {SIZE}pt", run.glyphs.len());

    // A frame of placements. `drift` shifts every glyph by a fraction of a
    // pixel, which is what a camera pan does and what makes every key new.
    let frame_of = |drift: f64| -> Vec<Placed> {
        let mut out = Vec::with_capacity(LINES * run.glyphs.len());
        for line in 0..LINES {
            // A line height with a fraction in it, so no two lines sit at the
            // same sub-pixel offset. Integer line spacing let all twelve lines
            // share keys and made a pan look three times cheaper than it is;
            // an arbitrary camera zoom does not give integer line spacing.
            let y = 60.0 + (line as f64) * 42.37 + drift;
            for g in &run.glyphs {
                let f = chain.font(g.font).expect("shaped from this chain");
                out.push(Placed {
                    font: g.font,
                    glyph: g.glyph,
                    device: Transform::translate(Abs::pt(40.0 + g.x + drift), Abs::pt(y))
                        .pre_concat(Transform::uniform_scale(f.scale(SIZE))),
                });
            }
        }
        out
    };

    let still: Vec<Vec<Placed>> = (0..FRAMES).map(|_| frame_of(0.0)).collect();
    // An irrational-ish step, so no two frames share a fractional offset.
    let panning: Vec<Vec<Placed>> =
        (0..FRAMES).map(|i| frame_of((i as f64) * 0.37 + 0.11)).collect();

    println!("{} glyphs a frame\n", still[0].len());

    report("a static slide", &chain, &still);
    report("a camera pan", &chain, &panning);
}

/// Times all three strategies over the same frames and prints the comparison.
fn report(what: &str, chain: &FontChain, frames: &[Vec<Placed>]) {
    let direct = time_direct(chain, frames);
    let (eager, eager_built, eager_bytes) = time_eager(chain, frames);
    let (admitted, admitted_stats) = time_admitted(chain, frames);

    let per = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / (frames.len() as f64);
    println!("{what}, {} frames:", frames.len());
    println!("  direct     : {:>8.2} ms/frame", per(direct));
    println!(
        "  eager      : {:>8.2} ms/frame  ({:.2}x direct)  {eager_built} masks, {} KB",
        per(eager),
        eager.as_secs_f64() / direct.as_secs_f64(),
        eager_bytes / 1024
    );
    println!(
        "  admitted   : {:>8.2} ms/frame  ({:.2}x direct)  {} masks, {} KB, {:.1}% hits",
        per(admitted),
        admitted.as_secs_f64() / direct.as_secs_f64(),
        admitted_stats.rasterized,
        admitted_stats.bytes / 1024,
        admitted_stats.hit_rate().unwrap_or(0.0) * 100.0
    );
    println!();
}

/// Fills the outline afresh every time, which is the no-cache baseline.
fn fill(canvas: &mut Canvas, chain: &FontChain, p: Placed) {
    let f = chain.font(p.font).expect("placed from this chain");
    if let Some(path) = f.outline(p.glyph) {
        canvas.fill_path(&path, p.device, &Paint::solid(Color::WHITE), None);
    }
}

/// Rasterizes the mask for a placement, within the atlas's byte budget.
fn mask_for(chain: &FontChain, p: Placed, budget: usize) -> Option<GlyphMask> {
    let f = chain.font(p.font).expect("placed from this chain");
    match f.outline(p.glyph) {
        Some(path) => GlyphMask::rasterize_within(&path, p.device, TOLERANCE, budget),
        None => Some(GlyphMask::blank()),
    }
}

fn canvas() -> Canvas {
    Canvas::filled(1920, 1080, Color::BLACK)
}

fn time_direct(chain: &FontChain, frames: &[Vec<Placed>]) -> std::time::Duration {
    let mut canvas = canvas();
    let start = Instant::now();
    for frame in frames {
        canvas.clear(Color::BLACK);
        for &p in frame {
            fill(&mut canvas, chain, p);
        }
    }
    start.elapsed()
}

/// A cache with no admission policy: build a mask the first time a key is
/// wanted, keep it forever, blit it.
///
/// The straightforward implementation, and the one to beat. On a static slide
/// it is excellent. On a pan it rasterizes a mask for every glyph of every
/// frame, uses each exactly once, and never frees any of them.
fn time_eager(chain: &FontChain, frames: &[Vec<Placed>]) -> (std::time::Duration, usize, usize) {
    let mut canvas = canvas();
    let mut cache: HashMap<GlyphKey, GlyphMask> = HashMap::new();
    let start = Instant::now();
    for frame in frames {
        canvas.clear(Color::BLACK);
        for &p in frame {
            let key = GlyphKey::new(p.font as u64, p.glyph.0, p.device);
            let mask = cache
                .entry(key)
                .or_insert_with(|| mask_for(chain, p, usize::MAX).unwrap_or_else(GlyphMask::blank));
            canvas.blit_mask(mask, Color::WHITE, None);
        }
    }
    let elapsed = start.elapsed();
    let bytes = cache.values().map(GlyphMask::bytes).sum();
    (elapsed, cache.len(), bytes)
}

/// The policy this project uses: sight first, rasterize on the second sighting,
/// draw directly until then, and drop whatever this frame did not want.
fn time_admitted(
    chain: &FontChain,
    frames: &[Vec<Placed>],
) -> (std::time::Duration, stage_render::AtlasStats) {
    let mut canvas = canvas();
    let mut atlas = GlyphAtlas::new();
    let (mut hits, mut misses) = (0u64, 0u64);
    let start = Instant::now();
    for frame in frames {
        canvas.clear(Color::BLACK);
        atlas.begin_frame();
        for &p in frame {
            let key = GlyphKey::new(p.font as u64, p.glyph.0, p.device);
            atlas.note(key, |budget| mask_for(chain, p, budget));
        }
        for &p in frame {
            let key = GlyphKey::new(p.font as u64, p.glyph.0, p.device);
            match atlas.peek(&key) {
                Some(mask) => {
                    canvas.blit_mask(mask, Color::WHITE, None);
                    hits += 1;
                }
                None => {
                    fill(&mut canvas, chain, p);
                    misses += 1;
                }
            }
        }
        atlas.end_frame();
    }
    let elapsed = start.elapsed();
    atlas.record(hits, misses);
    (elapsed, atlas.stats())
}
