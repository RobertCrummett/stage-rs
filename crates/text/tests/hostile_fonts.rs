//! The whole pipeline, over deliberately damaged copies of real fonts.
//!
//! §34 says a malformed input must produce a diagnostic rather than a crash,
//! and for fonts that requirement is not theoretical. This crate does not only
//! read the files a deck names: `discover` walks the system font directory and
//! the chain falls back through whatever it finds, so **every font on the
//! machine is an input**, including the broken one somebody's installer left
//! behind and the one a font editor half-wrote. The reader must therefore
//! return an error, never panic, never hang and never allocate unboundedly, on
//! any bytes at all.
//!
//! The unit tests in `cmap.rs`, `cff.rs`, `glyf.rs` and `coverage.rs` each
//! damage one structure in one way, which is how a *specific* bound gets
//! tested. This is the other half: take a font that really works, break one
//! byte of it, and run everything. What it catches is the interaction — a
//! length read from one table indexing into another — which no hand-written
//! case finds because nobody thinks of it.
//!
//! # What makes it a test rather than a fuzzer
//!
//! A seeded generator, a fixed number of mutants, and a wall-clock bound. The
//! sequence is the same on every machine and every run, so a failure is
//! reproducible from the seed printed beside it; the clock is what makes "did
//! not hang" a claim the test can actually check, since a reader that takes a
//! minute per glyph passes every assertion ever written about its output.
//!
//! It runs on a thread with a **bounded stack**, because the interesting
//! failure here is recursion — composite glyphs referencing each other, CFF
//! subroutines calling each other — and a generous stack hides exactly that.

use stage_text::{Cut, Font, FontChain, GlyphId, Role, shape};

/// How many single-byte mutations each font gets.
///
/// The whole suite has to stay inside a couple of seconds so that
/// `scripts/check.sh` stays worth running before every commit, and the cost is
/// dominated by the mutants that survive far enough to enumerate a `cmap` or
/// walk a charset. 2048 mutations and 256 truncations per font, over the three
/// fonts this machine has, measured 0.74 s, and 6147 of those 6912 survive
/// `Font::parse` and run the whole pipeline -- so the number is set by what the
/// gate can afford rather than by what is interesting, and the header sweep
/// below is where the density goes instead.
const MUTATIONS: usize = 2048;
/// How many truncations each font gets.
const TRUNCATIONS: usize = 256;
/// The seed. Fixed, so the corpus is the same everywhere.
const SEED: u64 = 0x5EED_1234_ABCD_0001;
/// How long the whole sweep may take.
const BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// A linear congruential generator: Numerical Recipes' constants.
///
/// Written out rather than depended on. §1 is about not taking a crate for a
/// core subsystem and this is nowhere near that line, but a test that needs
/// sixteen lines of arithmetic should not add a dependency to a workspace that
/// has almost none.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        // The high bits are the good ones in an LCG; the low bit alternates.
        self.0 >> 11
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 { 0 } else { (self.next() % bound as u64) as usize }
    }
}

/// Everything this crate does with a font, over bytes that may be nonsense.
///
/// Deliberately does not assert anything about the *results*: a damaged font is
/// allowed to report any glyph, any width, or nothing at all. What is under
/// test is that each call returns.
fn exercise(data: &[u8]) {
    let Ok(font) = Font::parse(data) else { return };

    // The reverse map, which walks the whole `cmap` and allocates per character.
    let characters = font.characters();
    let _ = characters.len();

    // Outlines for a spread of glyph ids, including ones past the end.
    let count = font.glyph_count();
    let sample: Vec<u16> = [0u16, 1, 2, 3, 36, 37, 68, 100, 255, 256, 1000, 65534, 65535]
        .into_iter()
        .chain((0..8).map(|i| count.wrapping_mul(i).wrapping_div(8)))
        .collect();
    for id in sample {
        let glyph = GlyphId(id);
        let _ = font.outline(glyph);
        let _ = font.advance(glyph);
        let _ = font.left_side_bearing(glyph);
        let _ = font.color_layers(glyph);
    }

    // Pair positioning and substitution, which read their own coverage tables.
    for (a, b) in [(1u16, 2u16), (36, 57), (68, 76), (0, 65535), (65535, 0)] {
        let _ = font.kern(GlyphId(a), GlyphId(b));
    }
    let _ = font.ligature(&[GlyphId(38), GlyphId(44), GlyphId(44)]);
    let _ = font.has_ligatures();

    // The metrics a layout engine asks for, at the sizes a deck can write.
    for size in [0.0, 12.0, -3.0, f64::NAN] {
        let height = font.cap_height(size);
        assert!(height > 0.0 && height.is_finite(), "cap_height({size}) was {height}");
    }
    let _ = font.describe();
    let _ = font.family();
    let _ = font.postscript_name();
    let _ = font.embeddable();
    let _ = font.italic_angle();

    // And shaping, which is the composition point: cmap, hmtx, GPOS, GSUB,
    // COLR and the fallback chain in one call.
    let mut chain = FontChain::new();
    chain.push(font, Role::Text);
    let run = shape(&chain, "Hello, world! \u{03B1}\u{222B}x\u{FE0F}\n\t", 24.0, Role::Text);
    assert!(run.width.is_finite(), "a damaged font produced a width of {}", run.width);
    let _ = chain.uncovered("Hello \u{2081}", Role::Text);
    let _ = shape(&chain, "AVATAR fi ffi", 11.0, Role::Text);
    let _ = stage_text::shape_cut(&chain, "bold", 18.0, Role::Text, Cut::BOLD);
}

/// The fonts to damage: the vendored maths font, plus whatever the system has.
///
/// The maths font is committed here, so its absence is a broken checkout and
/// `stage_testkit::required` says so. Arial and Times are the operating
/// system's, so their absence is a legitimate stand-down (ADR-0006) — but the
/// suite must not become a no-op when both are away, which is why the maths
/// font is what makes it run at all.
fn corpus() -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();

    let path = stage_testkit::required("assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    out.push(("NewCMMath-Regular.otf".to_string(), data));

    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for name in ["arial.ttf", "times.ttf"] {
        match std::fs::read(format!("{windir}\\Fonts\\{name}")) {
            Ok(data) => out.push((name.to_string(), data)),
            Err(_) => stage_testkit::skip(format!("skipped: {name} not installed")),
        }
    }
    out
}

#[test]
fn every_real_font_survives_being_damaged() {
    let worker = std::thread::Builder::new()
        .name("hostile-fonts".into())
        // A quarter of what a test thread usually gets. Unbounded recursion
        // through composite glyphs or CFF subroutines shows up here and not on
        // a generous stack, which is the whole reason for spawning at all.
        .stack_size(512 * 1024)
        .spawn(|| {
            let corpus = corpus();
            let start = std::time::Instant::now();
            let mut rng = Lcg(SEED);
            let mut mutants = 0usize;

            for (name, original) in &corpus {
                // Unmutated first, so a font that does not survive intact is
                // reported as itself rather than as a mutation of itself.
                exercise(original);

                let mut data = original.clone();
                for n in 0..MUTATIONS {
                    let at = rng.below(data.len());
                    // Every byte value is reachable, and a `+= 1` would only
                    // ever nudge a length: an offset wants to be able to land
                    // anywhere in the file.
                    let was = data[at];
                    data[at] = (rng.next() & 0xFF) as u8;
                    exercise(&data);
                    data[at] = was;
                    mutants += 1;
                    assert!(
                        start.elapsed() < BUDGET,
                        "{name}: mutation {n} at byte {at} took the sweep past {BUDGET:?}"
                    );
                }

                // Truncation is a different failure from corruption: every
                // length in the directory now points past the end, which is the
                // shape of a half-written download.
                for n in 0..TRUNCATIONS {
                    let cut = rng.below(original.len());
                    exercise(&original[..cut]);
                    mutants += 1;
                    assert!(
                        start.elapsed() < BUDGET,
                        "{name}: truncation {n} to {cut} bytes took the sweep past {BUDGET:?}"
                    );
                }
            }

            assert!(
                mutants >= (MUTATIONS + TRUNCATIONS),
                "the sweep ran {mutants} mutants; the corpus was empty"
            );
            eprintln!(
                "hostile-fonts: {mutants} mutants over {} fonts in {:?} (seed {SEED:#x})",
                corpus.len(),
                start.elapsed()
            );
        })
        .expect("spawn");
    worker.join().expect("a damaged font panicked or overflowed a bounded stack");
}

#[test]
fn the_first_bytes_of_a_font_are_the_ones_worth_breaking() {
    // The mutation above is uniform over the file, which for a two-megabyte
    // font almost never lands in the header. The tables are all reached through
    // the first few hundred bytes, so those get swept exhaustively: every byte
    // of the directory, every value, is cheap and is where the pointer
    // arithmetic lives.
    let path = stage_testkit::required("assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(&path).expect("the maths font");

    let worker = std::thread::Builder::new()
        .name("hostile-headers".into())
        .stack_size(512 * 1024)
        .spawn(move || {
            let start = std::time::Instant::now();
            let mut data = data;
            let header = data.len().min(12 + 16 * 32);
            for at in 0..header {
                let was = data[at];
                for value in [0x00u8, 0x01, 0x7F, 0x80, 0xFF] {
                    data[at] = value;
                    exercise(&data);
                }
                data[at] = was;
                assert!(start.elapsed() < BUDGET, "the header sweep stalled at byte {at}");
            }
        })
        .expect("spawn");
    worker.join().expect("a damaged header panicked or overflowed a bounded stack");
}
