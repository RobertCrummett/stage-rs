//! An exported PDF must look like the presentation it came from.
//!
//! §56 asks for exported PDFs to be compared visually against the live
//! renderer. A PDF has to be rasterised to be compared, and rasterising it with
//! this project's own code would only prove that it agrees with itself — so the
//! comparison goes through an **independent** reader, `pdftoppm` from poppler.
//!
//! That is a test-only dependency, exactly parallel to the Typst oracle: it
//! never appears in the build or in the runtime, and the test skips rather than
//! fails on a machine without it.
//!
//! # What the tolerance means
//!
//! Two different rasterisers will not agree pixel for pixel: they antialias
//! differently, and glyph edges are where a slide spends most of its contrast.
//! So the comparison is on **mean absolute difference** over the whole frame
//! rather than on any single pixel. A missing figure, a wrong colour, a flipped
//! page or a lost state all move that number by far more than antialiasing
//! does; a hinting difference does not move it at all.

use std::path::{Path, PathBuf};
use std::process::Command;

use stage::prelude::*;
use stage_core::{Color, Transform};
use stage_render::{Canvas, scene_render};
use stage_runtime::{Action, Session};
use stage_testkit::Rgba;

/// Pixels across, which at [`DPI`] is exactly a 16-inch page.
///
/// Deliberately not small. At 30 dpi the frame is mostly glyph edge, and two
/// rasterisers disagreeing about edges swamped everything else: the difference
/// was 5 counts where a genuine fault would have shown 10. At 100 dpi the same
/// pages differ by 1.5 to 2.6, which leaves the measurement room to mean
/// something.
const WIDTH: u32 = 1600;
/// The resolution `pdftoppm` is asked for, chosen to match.
const DPI: u32 = 100;

/// Mean absolute channel difference between two images, 0 to 255.
///
/// A whole-frame average rather than a worst pixel: the worst pixel between two
/// rasterisers is always 255, on the edge of some glyph, and says nothing.
fn mean_difference(a: &Rgba, b: &Rgba) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height), "sizes must match to compare");
    let total: u64 = a
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.as_chunks::<4>().0.iter())
        .flat_map(|(p, q)| (0..3).map(move |i| u64::from(p[i].abs_diff(q[i]))))
        .sum();
    total as f64 / (a.pixels.len() as f64 / 4.0 * 3.0)
}

/// Where one test may write. Cleared on each run so a stale page cannot pass.
///
/// Named per test: two tests sharing a directory delete each other's files,
/// because the harness runs them at the same time. That is how this was found.
fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("stage-pdf-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

/// Rasterises a PDF with poppler, returning one image per page.
///
/// **Three outcomes, not two.** This used to answer `Option`, and the `None`
/// meant both "poppler is not installed" and "poppler refused the file" — so an
/// exported PDF that no independent reader would open stood the test down with
/// the same sentence a machine without poppler gets, and the suite reported
/// green. Those are opposite results: the first is the machine's business and
/// the second is the only thing this test exists to find.
///
/// `Ok(None)` is the tool being absent; `Err` is the tool having an opinion.
fn rasterise(pdf: &Path, dir: &Path) -> Result<Option<Vec<Rgba>>, String> {
    let prefix = dir.join("page");
    let output = match Command::new("pdftoppm")
        .args(["-png", "-r", &DPI.to_string()])
        .arg(pdf)
        .arg(&prefix)
        .output()
    {
        Ok(output) => output,
        Err(_) => return Ok(None),
    };
    if !output.status.success() {
        return Err(format!(
            "pdftoppm would not rasterise {}: exit {:?}\n{}",
            pdf.display(),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "png"))
        .collect();
    pages.sort();

    Ok(Some(
        pages
            .iter()
            .map(|path| {
                let bytes = std::fs::read(path).expect("a page poppler just wrote");
                stage_image::png::decode(&bytes).expect("a PNG poppler just wrote").into()
            })
            .collect(),
    ))
}

/// The pages, or a stand-down, or a panic — the three outcomes of [`rasterise`]
/// as a test wants them.
///
/// `None` means the test should return quietly, having printed why.
fn pages_or_skip(pdf: &Path, dir: &Path) -> Option<Vec<Rgba>> {
    match rasterise(pdf, dir) {
        Ok(Some(pages)) => Some(pages),
        Ok(None) => {
            stage_testkit::skip("pdftoppm is not available here");
            None
        }
        Err(complaint) => panic!("{complaint}"),
    }
}

/// Renders every state of a deck the way the presentation does.
fn render_states(deck: &Deck) -> Vec<Rgba> {
    let compiled = deck.compile();
    let scale = f64::from(WIDTH) / compiled.page.width.to_pt();
    let height = (compiled.page.height.to_pt() * scale).round().max(1.0) as u32;
    let background = compiled.page.fill.unwrap_or(Color::BLACK);
    let states = deck.state_count();

    let mut out = Vec::with_capacity(states);
    let mut session = Session::new(compiled);
    for index in 0..states {
        while session.tick(std::time::Duration::from_millis(16)) {}
        let mut canvas = Canvas::filled(WIDTH, height, background);
        if let Some(scene) = session.deck.slide(session.slide()) {
            // The *page* transform, not the session's: a PDF page is the whole
            // slide, so a state that framed something closely is compared at
            // the framing the page has rather than the one the presenter saw.
            scene_render::render(
                scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
            );
        }
        let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        out.push(Rgba::new(canvas.width(), canvas.height(), bytes).expect("dimensions match"));
        if index + 1 < states {
            session.act(&Action::Advance);
        }
    }
    out
}

#[test]
fn the_exported_pdf_looks_like_the_presentation() {
    let deck = deck_demo::deck();
    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip("the demo deck did not compile here (fonts?)");
        return;
    }

    let dir = workspace("looks-right");
    let pdf = dir.join("deck.pdf");
    let code = stage::driver::export_pdf(
        compiled,
        deck.state_count(),
        pdf.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "the export reported a failure");

    let Some(pages) = pages_or_skip(&pdf, &dir) else { return };
    let expected = render_states(&deck);
    assert_eq!(pages.len(), expected.len(), "one page per state");

    for (index, (page, want)) in pages.iter().zip(&expected).enumerate() {
        let difference = mean_difference(page, want);
        // `DUMP=1` writes both images side by side, which is the only useful
        // thing to have when this fails.
        if std::env::var("DUMP").is_ok() {
            println!("page {} difference {difference:.2}", index + 1);
            let out = &dir;
            let write = |name: &str, img: &Rgba| {
                let png = stage_image::png::encode_rgba8(img.width, img.height, &img.pixels)
                    .expect("encode");
                std::fs::write(out.join(name), png).expect("write");
            };
            write(&format!("cmp-{}-pdf.png", index + 1), page);
            write(&format!("cmp-{}-render.png", index + 1), want);
        }
        // Four counts out of 255, averaged over every channel of every pixel.
        // Two rasterisers disagreeing about glyph edges land between one and
        // three; a missing figure, a wrong colour or a lost state lands in the
        // tens. Checked by breaking each of those on purpose.
        assert!(
            difference < 4.0,
            "page {} differs from what the presentation draws by {difference:.2} \
             counts per channel",
            index + 1
        );
    }
}

#[test]
fn every_state_becomes_a_page() {
    // §50: a static deck and a live presentation are two representations of the
    // same scene. The demo deck's third slide has three steps, so the file has
    // more pages than the deck has slides — which is the claim, made concrete.
    let deck = deck_demo::deck();
    assert!(deck.state_count() > deck.len(), "the deck has a slide with steps");
    let states = deck.state_count();

    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip("the demo deck did not compile here (fonts?)");
        return;
    }
    let dir = workspace("page-count");
    let pdf = dir.join("deck.pdf");
    stage::driver::export_pdf(compiled, deck.state_count(), pdf.to_str().expect("utf-8"), 0);

    let bytes = std::fs::read(&pdf).expect("the file that was just written");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains(&format!("/Count {states}")), "one page per state");
}

/// Extracts a PDF's text with poppler.
///
/// `Ok(None)` when poppler is not installed, which is a skip rather than a
/// failure: it belongs to the machine, not to this repository. `Err` when
/// poppler ran and refused the file, which is this repository's business — see
/// [`rasterise`] for why those two must not be the same answer.
fn extract(pdf: &Path, dir: &Path) -> Result<Option<String>, String> {
    let out = dir.join("text.txt");
    // UTF-8 explicitly: pdftotext's default output encoding is Latin-1, which
    // turns every mathematical symbol into a question mark and would make a
    // test for them fail for a reason that has nothing to do with the PDF.
    let output =
        match Command::new("pdftotext").arg("-enc").arg("UTF-8").arg(pdf).arg(&out).output() {
            Ok(output) => output,
            Err(_) => return Ok(None),
        };
    if !output.status.success() {
        return Err(format!(
            "pdftotext would not read {}: exit {:?}\n{}",
            pdf.display(),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    // Lossily, and deliberately. Poppler writes a character outside the basic
    // plane as a *surrogate pair* in three-byte form -- CESU-8 rather than
    // UTF-8 -- and the mathematical italics an equation is set in are all
    // outside it. Rust rejects that as invalid, so a strict read discarded the
    // whole page and every test using it skipped silently while appearing to
    // pass. What is asserted against this is therefore the symbols inside the
    // basic plane, which poppler encodes properly.
    let bytes = std::fs::read(&out).map_err(|e| format!("cannot read {}: {e}", out.display()))?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The text, or a stand-down, or a panic. See [`pages_or_skip`].
fn text_or_skip(pdf: &Path, dir: &Path) -> Option<String> {
    match extract(pdf, dir) {
        Ok(Some(text)) => Some(text),
        Ok(None) => {
            stage_testkit::skip("pdftotext is not available here");
            None
        }
        Err(complaint) => panic!("{complaint}"),
    }
}

/// The point of embedding fonts at all (§27, ADR-0008).
///
/// Structural tests can check that a `Type0` dictionary was written and that the
/// stream says `BT`. Neither would notice a `ToUnicode` map that mapped every
/// glyph to the wrong letter, or an `Identity-H` string written little-endian.
/// This asks an independent reader what the page says, and compares it to what
/// the deck says — which is the only check that means what the feature claims.
#[test]
fn the_exported_pdf_can_be_read_as_text() {
    let deck = deck_demo::deck();
    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip("the demo deck did not compile here (fonts?)");
        return;
    }

    let dir = workspace("reads-as-text");
    let pdf = dir.join("deck.pdf");
    let code = stage::driver::export_pdf(
        compiled,
        deck.state_count(),
        pdf.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "the export reported a failure");

    let Some(text) = text_or_skip(&pdf, &dir) else { return };
    // Whitespace collapsed on both sides. A reader wraps a paragraph where the
    // column ends, so "resolved at 2.31 ppm" arrives with a newline in the
    // middle of it; what is being asserted is that the sentence is *there* as
    // text, not where the lines happen to break.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");

    // Sentences the deck sets, in three faces and three sizes, including one
    // whose numbers a live object put there.
    for want in [
        "Ergodic Acquisition",
        "Optimised survey design for gradient array DCIP.",
        "The anomaly resolved at 2.31 ppm",
        "Where the anomaly sits",
    ] {
        assert!(
            text.contains(want),
            "the page does not read {want:?}:
{text}"
        );
    }

    // Reading order, not merely presence: a run written with its glyphs
    // reversed or its pages out of order would still contain every word.
    let title = text.find("Ergodic Acquisition").expect("the title");
    let results = text.find("Results").expect("a later slide");
    assert!(title < results, "the pages come out in order");
}

/// Mathematics must come back as text too, not as a picture of itself.
///
/// The last item of ADR-0008. An equation is set in a PostScript-flavoured
/// font, which needed a CFF writer to embed as text (`stage_text::to_cid_keyed`),
/// and its glyphs are placed one at a time by the maths layout rather than
/// gathered into runs — so each one carries what it says on its own.
#[test]
fn an_exported_equation_can_be_read_as_text() {
    let deck = deck_demo::deck();
    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip("the demo deck did not compile here (fonts?)");
        return;
    }

    let dir = workspace("maths-as-text");
    let pdf = dir.join("deck.pdf");
    let code = stage::driver::export_pdf(
        compiled,
        deck.state_count(),
        pdf.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "the export reported a failure");

    let Some(text) = text_or_skip(&pdf, &dir) else { return };

    // The symbols of the deck's misfit equation, each of which is a glyph the
    // maths layout placed individually.
    // Symbols inside the basic plane, which is what poppler encodes properly:
    // the mathematical italics an equation also uses come back as surrogate
    // pairs, which says more about poppler than about the PDF.
    for (want, what) in [
        ('\u{03A6}', "the capital phi the equation is named for"),
        ('\u{2211}', "the summation sign"),
        ('\u{221A}', "the radical"),
    ] {
        assert!(
            text.contains(want),
            "{what} (U+{:04X}) did not come back from the PDF; \
             mathematics is exporting as outlines again",
            want as u32
        );
    }
}

/// The geometry primitive exports too.
///
/// `shape` was added to satisfy §10's line and path, and the comparison above
/// draws the demonstration deck, which has none in it — so the primitive went
/// in without anything checking that it survives the trip through PDF. It is
/// exactly the sort of gap a new capability leaves: the renderer had a test,
/// the authoring API had a test, and the exporter was assumed.
///
/// Straight and curved, filled and stroked, and once inside a clip and a
/// rotation and a fade at the same time, because those three compose into the
/// exporter's layer and clip paths rather than its shape path.
///
/// Measured when written: the renderer lays down 135,928 lit pixels and the
/// PDF 132,645, differing by **0.85** counts per channel against a threshold of
/// four. So the check has room — a primitive the exporter did not know about
/// would drop the PDF's ink to the box border alone, a few thousand pixels, and
/// push the difference into the tens.
#[test]
fn shapes_survive_the_trip_through_pdf() {
    let deck =
        Deck::new().title("shapes").font("Arial").fill(Color::BLACK).text_fill(Color::WHITE).slide(
            content![
                // A stroked run of straight segments.
                place(Top + Left).at(inches(0.8), inches(0.8)).body(
                    shape(inches(0.0), inches(0.0))
                        .to(inches(4.0), inches(0.0))
                        .to(inches(4.0), inches(2.0))
                        .stroke(Color::rgb(140, 197, 251), pt(6.0)),
                ),
                // A filled closed shape.
                place(Top + Left).at(inches(6.0), inches(0.8)).body(
                    shape(inches(0.0), inches(2.0))
                        .to(inches(3.0), inches(2.0))
                        .to(inches(1.5), inches(0.0))
                        .close()
                        .fill(Color::rgb(246, 144, 109)),
                ),
                // A curve, stroked.
                place(Top + Left).at(inches(10.0), inches(0.8)).body(
                    shape(inches(0.0), inches(2.0))
                        .curve(
                            (inches(1.5), inches(-0.8)),
                            (inches(3.0), inches(3.2)),
                            (inches(4.5), inches(0.4)),
                        )
                        .stroke(Color::WHITE, pt(5.0)),
                ),
                // And all three complications at once.
                place(Top + Left).at(inches(1.0), inches(4.0)).body(
                    boxed()
                        .width(inches(5.0))
                        .height(inches(3.0))
                        .stroke(Color::WHITE, pt(3.0))
                        .clip()
                        .body(opacity(
                            0.5,
                            rotate(
                                25.0,
                                shape(inches(0.0), inches(0.0))
                                    .to(inches(7.0), inches(0.0))
                                    .to(inches(3.5), inches(4.0))
                                    .close()
                                    .fill(Color::rgb(140, 197, 251)),
                            ),
                        )),
                ),
            ],
        );

    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip("the deck did not compile here (fonts?)");
        return;
    }
    let dir = workspace("shapes");
    let pdf = dir.join("shapes.pdf");
    let code = stage::driver::export_pdf(
        compiled,
        deck.state_count(),
        pdf.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "the export reported a failure");

    let Some(pages) = pages_or_skip(&pdf, &dir) else { return };
    let expected = render_states(&deck);
    assert_eq!(pages.len(), 1);

    // Ink on both sides before comparing them. Two blank pages agree perfectly,
    // which is the failure this test is most for: a primitive the exporter does
    // not know about draws nothing and says nothing.
    let ink = |image: &Rgba| {
        image.pixels.as_chunks::<4>().0.iter().filter(|p| p[..3] != [0, 0, 0]).count()
    };
    assert!(ink(&expected[0]) > 20_000, "the renderer drew almost nothing");
    assert!(ink(&pages[0]) > 20_000, "the PDF has almost no ink: shapes did not export");

    let difference = mean_difference(&pages[0], &expected[0]);
    assert!(
        difference < 4.0,
        "the exported shapes differ from what the presentation draws by \
         {difference:.2} counts per channel"
    );
}

/// A ligature is one glyph and still two letters to a reader.
///
/// Shaping now applies GSUB `liga`, so "fi" in a face that has one becomes a
/// single glyph. §56 promises a handout that can be selected, searched and
/// copied out of — and a search for "efficient" has to find it whether the
/// typesetter drew three glyphs there or one.
///
/// The existing extraction test sets the demonstration deck in Arial, which
/// ships no Latin ligatures at all, so it could never have caught this. Calibri
/// and Constantia do; the test skips where neither is installed.
#[test]
fn a_ligature_is_still_searchable_text() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    let Some(face) = ["calibri.ttf", "constan.ttf"]
        .into_iter()
        .find(|name| std::path::Path::new(&format!("{windir}/Fonts/{name}")).is_file())
    else {
        stage_testkit::skip("no font with Latin ligatures on this machine");
        return;
    };
    let family = if face == "calibri.ttf" { "Calibri" } else { "Constantia" };

    // The premise, checked rather than assumed: this face really does ligate
    // `fi`. Without it the test would pass on any font at all, proving only
    // that text which was never ligatured comes back unligatured -- the same
    // shape as a golden written from a blank page.
    let bytes = std::fs::read(format!("{windir}/Fonts/{face}")).expect("the face");
    let font = stage_text::Font::parse(&bytes).expect("it parses");
    let (Some(f), Some(i)) = (font.glyph('f'), font.glyph('i')) else {
        stage_testkit::skip(format!("{face} has no f or i"));
        return;
    };
    assert!(
        font.ligature(&[f, i]).is_some(),
        "{face} does not ligate fi, so this test would prove nothing"
    );

    // Every word here contains a ligature in both faces: fi, ffi, fl, ff.
    let sentence = "efficient waffle figures affirm fluffy findings";
    let deck = Deck::new()
        .title("ligatures")
        .font(family)
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(text(sentence).size(pt(60.0))),
        ]);

    let compiled = deck.compile();
    if compiled.is_empty() {
        stage_testkit::skip(format!("{family} did not resolve here"));
        return;
    }
    let dir = workspace("ligature-text");
    let pdf = dir.join("ligatures.pdf");
    let code = stage::driver::export_pdf(
        compiled,
        deck.state_count(),
        pdf.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "the export reported a failure");

    let Some(text) = text_or_skip(&pdf, &dir) else { return };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        text.contains(sentence),
        "the ligatured sentence does not come back out of the PDF as text.\n\
         wanted: {sentence}\n\
         got:    {text}"
    );
}
