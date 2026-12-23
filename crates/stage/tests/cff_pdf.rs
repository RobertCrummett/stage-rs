//! A PostScript-flavoured font, embedded and read back by two readers.
//!
//! ADR-0008's reproduction, turned into a test. PDF embeds a CFF font through
//! `CIDFontType0`, and the specification says a *name-keyed* CFF's CIDs are
//! glyph indices. Poppler honours that. Ghostscript does not — it resolved
//! roughly one glyph in twenty-eight to a different, smaller glyph below the
//! baseline, and a handout that renders wrong in one major reader is not a
//! handout.
//!
//! So the font is converted to CID-keyed on the way in, which needs no such
//! interpretation from anyone. The only evidence that works is two independent
//! readers drawing the same page and agreeing, which is what this does.
//!
//! Both readers are test-only, exactly like the Typst oracle: neither appears
//! in the build or in the runtime, and the test skips rather than fails where
//! they are absent.

use std::path::{Path, PathBuf};
use std::process::Command;

use stage::prelude::*;
use stage_core::Color;

/// The only PostScript-flavoured font on this project's own machine.
///
/// Vendored under `assets/fonts` for mathematics (ADR-0006); used here as a
/// *prose* face, because what is under test is the embedding rather than the
/// typesetting.
const CFF_FAMILY: &str = "New Computer Modern Math";

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join("stage-cff-pdf");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A page of prose set in the CFF font.
///
/// `Ok(false)` when the family is not on this machine, which is a stand-down.
/// `Err` when the export itself failed, which is not: that used to come back as
/// `false` too, so an exporter that had stopped writing a file at all reported
/// "the CFF font is not available here" and the suite went green. The font is
/// vendored under `assets/fonts` (ADR-0006), which makes the stand-down rare and
/// the confusion expensive.
fn deck(path: &Path) -> Result<bool, String> {
    let out = Deck::new()
        .title("CFF embedding")
        .font(CFF_FAMILY)
        .text_size(pt(48.0))
        .text_fill(Color::BLACK)
        .fill(Color::WHITE)
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(1.5)).body(text(
                "\u{222B} \u{03B1}\u{03B2}\u{03B3}\u{03B4}\u{03B5} \u{2211} \u{221A} \u{2202} \u{2207} \u{221E}",
            )),
            place(Top + Left).at(inches(1.0), inches(3.0)).body(text(
                "\u{0393}\u{0394}\u{0398}\u{039B}\u{039E}\u{03A0}\u{03A3}\u{03A6}\u{03A8}\u{03A9} \u{2261}\u{2248}\u{2260}\u{2264}\u{2265}",
            )),
            place(Top + Left)
                .at(inches(1.0), inches(4.5))
                .body(text("\u{03C6}\u{03C7}\u{03C8}\u{03C9} \u{2192}\u{21D2}\u{2208}\u{2286}\u{222A}\u{2229} abcdefghij ABCDEFGHIJ 0123456789")),
        ])
        ;
    let compiled = out.compile();
    // Only the regular cut matters: this family has no bold or italic, and a
    // fallback for those is the right answer rather than a problem.
    if compiled.font_problems().any(|report| report.cut == stage_text::Cut::REGULAR) {
        return Ok(false);
    }
    let states = out.state_count();
    let code = stage::driver::export_pdf(compiled, states, path.to_str().expect("utf-8"), 0);
    if code != 0 {
        return Err(format!("exporting the CFF deck failed with exit {code}"));
    }
    Ok(true)
}

/// The deck, or a stand-down, or a panic.
///
/// `false` means the test should return quietly, having printed why.
fn deck_or_skip(path: &Path) -> bool {
    match deck(path) {
        Ok(true) => true,
        Ok(false) => {
            stage_testkit::skip("the CFF font is not available here");
            false
        }
        Err(complaint) => panic!("{complaint}"),
    }
}

/// Renders page one with a named tool, returning greyscale rows.
///
/// `Ok(None)` when the tool is not installed — the machine's business, and a
/// stand-down. `Err` when it ran and refused the file, which is this
/// repository's, and which answering `None` to hid behind the same sentence.
fn render(tool: &str, args: &[String], out: &Path) -> Result<Option<Vec<u8>>, String> {
    let finished = match Command::new(tool).args(args).output() {
        Ok(finished) => finished,
        Err(_) => return Ok(None),
    };
    if !finished.status.success() {
        return Err(format!(
            "{tool} would not read the exported PDF: exit {:?}\n{}",
            finished.status.code(),
            String::from_utf8_lossy(&finished.stderr)
        ));
    }
    let bytes = std::fs::read(out)
        .map_err(|e| format!("{tool} reported success and wrote no {}: {e}", out.display()))?;
    Ok(Some(bytes))
}

#[test]
fn a_cff_font_draws_the_same_in_poppler_and_ghostscript() {
    let dir = scratch();
    let pdf = dir.join("cff.pdf");
    if !deck_or_skip(&pdf) {
        return;
    }

    // Poppler, which was always right about this.
    let poppler_stem = dir.join("poppler");
    let poppler = render(
        "pdftoppm",
        &[
            "-r".into(),
            "100".into(),
            "-f".into(),
            "1".into(),
            "-l".into(),
            "1".into(),
            "-gray".into(),
            "-png".into(),
            pdf.display().to_string(),
            poppler_stem.display().to_string(),
        ],
        &dir.join("poppler-1.png"),
    );

    // Ghostscript, which was not.
    let ghost_out = dir.join("ghost.png");
    let ghost = render(
        "gswin64c",
        &[
            "-dNOPAUSE".into(),
            "-dBATCH".into(),
            "-dQUIET".into(),
            "-sDEVICE=pnggray".into(),
            "-r100".into(),
            "-dFirstPage=1".into(),
            "-dLastPage=1".into(),
            format!("-sOutputFile={}", ghost_out.display()),
            pdf.display().to_string(),
        ],
        &ghost_out,
    );

    // A tool that ran and refused the file fails the test, saying what it said.
    // What is left after that is the "not installed" half, which stands down.
    let poppler = poppler.unwrap_or_else(|complaint| panic!("{complaint}"));
    let ghost = ghost.unwrap_or_else(|complaint| panic!("{complaint}"));
    let (Some(a), Some(b)) = (poppler, ghost) else {
        stage_testkit::skip("both pdftoppm and gswin64c are needed here");
        return;
    };

    let (aw, ah, ap) = decode(&a).expect("poppler wrote a PNG");
    let (bw, bh, bp) = decode(&b).expect("ghostscript wrote a PNG");
    assert_eq!((aw, ah), (bw, bh), "the two readers disagree about the page size");

    // Ink, not pixels. Two rasterisers antialias differently, so comparing them
    // pixel for pixel measures their filters. What a wrong glyph changes is how
    // much ink is on the page and where its rows are — a substituted glyph is a
    // different shape in a different place.
    let rows_a = ink_rows(aw, ah, &ap);
    let rows_b = ink_rows(bw, bh, &bp);
    let total_a: u64 = rows_a.iter().sum();
    let total_b: u64 = rows_b.iter().sum();
    let difference = (total_a as f64 - total_b as f64).abs() / total_a.max(1) as f64;
    println!("ink: poppler {total_a}, ghostscript {total_b} ({:.2}% apart)", difference * 100.0);
    assert!(
        difference < 0.05,
        "the two readers put different amounts of ink on the page: \
         {total_a} against {total_b}"
    );

    // And in roughly the same places. Comparing rows exactly would measure the
    // two rasterisers' filters rather than the font: on this machine they
    // already disagree about one hairline row by a fifth of a line's ink, and
    // they do so identically whether the font is embedded one way or the other.
    // What a *substituted* glyph would do is move many rows at once, because it
    // is a different shape in a different place.
    let loudest = rows_a.iter().copied().max().unwrap_or(1).max(1);
    let quiet = loudest / 100;
    let stray = rows_a.iter().zip(&rows_b).filter(|(a, b)| **a <= quiet && **b > quiet * 4).count();
    assert!(
        stray <= 2,
        "ghostscript drew ink on {stray} rows poppler left blank, which is what a          font read through the wrong glyph mapping looks like"
    );
}

/// How much ink each row of the page carries.
fn ink_rows(width: u32, height: u32, grey: &[u8]) -> Vec<u64> {
    (0..height as usize)
        .map(|y| (0..width as usize).map(|x| u64::from(255 - grey[y * width as usize + x])).sum())
        .collect()
}

/// A minimal greyscale PNG decoder, for what the two tools write.
fn decode(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let image = stage_image::decode(data).ok()?;
    let grey = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8
        })
        .collect();
    Some((image.width, image.height, grey))
}

#[test]
fn a_cff_font_is_embedded_as_a_cid_keyed_table() {
    let dir = scratch();
    let pdf = dir.join("subtype.pdf");
    if !deck_or_skip(&pdf) {
        return;
    }
    let bytes = std::fs::read(&pdf).expect("the PDF was written");
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("/CIDFontType0C"),
        "a PostScript font must go in as a bare CID-keyed CFF table"
    );
    assert!(!text.contains("/Subtype /OpenType"), "and not as a whole SFNT container");
    assert!(text.contains("/CIDFontType0"), "under a CIDFontType0 descendant");
}
