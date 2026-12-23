//! Progressive JPEG, against an independent decoder.
//!
//! The fixtures under `fixtures/progressive/` were written by Pillow (libjpeg
//! underneath) from one synthetic picture -- gradients, noise, a disc, a box
//! and a diagonal line, at an odd size so that every plane has a partial block
//! along two edges -- in the sampling and scan structures real files use:
//!
//! | fixture | what it exercises |
//! |---|---|
//! | `p444` | 4:4:4, the structure of the two photographs that motivated this |
//! | `p420` | 2x2 luma sampling, so the DC scans interleave unequal components |
//! | `p422` | 2x1 sampling |
//! | `p420rst` | 2x2 sampling with a restart interval of three MCUs |
//! | `pgray` | one component |
//! | `b420rst` | **baseline** with restarts, as a control on the comparison |
//!
//! Beside each is `<name>.expected.png`: what libjpeg made of the same bytes,
//! saved losslessly. The two decoders differ where a correct decoder is allowed
//! to -- the IDCT is specified by its output, not bit-exactly, and libjpeg
//! upsamples chroma with a triangle filter where this decoder takes the nearest
//! sample -- so the comparison is a mean and a maximum rather than equality,
//! with the bounds set from what was measured and room above.
//!
//! The photographs themselves are not in the repository. Set
//! `STAGE_JPEG_SAMPLES` to a directory of `.jpg` files to decode every one of
//! them as well, comparing against a `<stem>.expected.png` beside each where
//! there is one.

use stage_image::{Image, jpeg};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/progressive/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

/// Mean and maximum absolute difference over every colour channel.
fn difference(got: &Image, expected: &Image) -> (f64, i32) {
    assert_eq!((got.width, got.height), (expected.width, expected.height));
    let mut total = 0u64;
    let mut worst = 0i32;
    let mut count = 0u64;
    for (a, b) in
        got.pixels.as_chunks::<4>().0.iter().zip(expected.pixels.as_chunks::<4>().0.iter())
    {
        for channel in 0..3 {
            let delta = (i32::from(a[channel]) - i32::from(b[channel])).abs();
            total += delta as u64;
            worst = worst.max(delta);
            count += 1;
        }
    }
    (total as f64 / count as f64, worst)
}

/// Decodes a fixture and compares it with libjpeg's reading of it.
fn compare(name: &str, mean_within: f64, worst_within: i32) {
    let got =
        jpeg::decode(&fixture(&format!("{name}.jpg"))).unwrap_or_else(|e| panic!("{name}: {e}"));
    let expected = stage_image::decode(&fixture(&format!("{name}.expected.png")))
        .unwrap_or_else(|e| panic!("{name}.expected.png: {e}"));
    let (mean, worst) = difference(&got, &expected);
    assert!(
        mean <= mean_within && worst <= worst_within,
        "{name}: mean difference {mean:.2} (allowed {mean_within}), worst {worst} (allowed {worst_within})"
    );
    assert!(got.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "{name}: JPEG has no alpha");
}

#[test]
fn full_resolution_chroma_matches_libjpeg_closely() {
    // No upsampling anywhere, so the only differences are the IDCT's rounding
    // and the colour conversion's.
    compare("p444", 1.5, 12);
}

#[test]
fn a_single_component_matches_libjpeg_closely() {
    compare("pgray", 1.5, 12);
}

#[test]
fn subsampled_chroma_matches_libjpeg_within_the_upsampling_difference() {
    // Nearest-sample chroma against libjpeg's triangle filter. On this picture
    // -- noise everywhere and a red disc on a blue box, the hardest chroma
    // edges there are -- the baseline control below measures a mean of 6.4
    // and a worst pixel of 152, all of it on those edges. A scrambled block
    // grid or a lost restart measures a mean in the thirties, so the bound
    // still catches what it is for.
    compare("p420", 8.0, 200);
    compare("p422", 8.0, 200);
}

#[test]
fn restart_intervals_are_honoured_in_every_kind_of_scan() {
    // Ten scans -- DC first and refined, AC bands first and refined, on all
    // three components -- each with a restart every three MCUs. A restart that
    // failed to reset the DC predictor or the end-of-band run would corrupt
    // everything after it, and the mean would be nowhere near this.
    compare("p420rst", 8.0, 200);
}

#[test]
fn the_baseline_control_agrees_the_same_way() {
    // The same picture, baseline with restarts, through the path that has
    // always existed. If this drifts, the comparison itself has changed, not
    // the progressive decoder. Measured at a mean of 6.35 and a worst of 152.
    compare("b420rst", 8.0, 200);
}

#[test]
fn a_progressive_picture_is_not_a_dc_only_staircase() {
    // A decoder that read the DC scans and dropped every AC band would still
    // produce a plausible blurred picture that passes a loose comparison on a
    // smooth image. The line and the disc edge make sure the bands landed:
    // within-block variance is what AC coefficients are. The disc and the box
    // are flat on purpose, so a fifth of the blocks are flat in the original.
    let image = jpeg::decode(&fixture("p444.jpg")).expect("decodes");
    let mut varying = 0;
    let mut blocks = 0;
    for by in 0..(image.height / 8) {
        for bx in 0..(image.width / 8) {
            blocks += 1;
            let first = image.pixel(bx * 8, by * 8).unwrap()[0];
            let differs = (0..8)
                .any(|y| (0..8).any(|x| image.pixel(bx * 8 + x, by * 8 + y).unwrap()[0] != first));
            if differs {
                varying += 1;
            }
        }
    }
    assert!(varying * 2 > blocks, "only {varying} of {blocks} blocks vary within themselves");
}

#[test]
fn hostile_progressive_files_are_reported_rather_than_panicking() {
    // §34, for the new code paths: every truncation of a real progressive
    // file, and every single-byte corruption of a small one. The refinement
    // procedures shift and add on values a file chooses, and the dev profile
    // has overflow checks on, so an unchecked operation would surface here.
    let good = fixture("p420rst.jpg");
    for cut in 0..good.len() {
        let _ = jpeg::decode(&good[..cut]);
    }
    let small = fixture("pgray.jpg");
    for at in 0..small.len() {
        for byte in [0x00u8, 0x0F, 0x7F, 0xFF] {
            let mut broken = small.clone();
            broken[at] = byte;
            let _ = jpeg::decode(&broken);
        }
    }
}

#[test]
fn probe_reports_a_progressive_frame_without_decoding_it() {
    let info = jpeg::probe(&fixture("p420.jpg")).expect("a frame header");
    assert_eq!((info.width, info.height), (97, 61));
}

#[test]
fn photographs_from_the_machine_decode() {
    let Ok(dir) = std::env::var("STAGE_JPEG_SAMPLES") else {
        eprintln!("SKIP: STAGE_JPEG_SAMPLES is not set");
        return;
    };
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{dir}: {e}")) {
        let path = entry.expect("an entry").path();
        if path.extension().and_then(|e| e.to_str()).is_none_or(|e| !e.eq_ignore_ascii_case("jpg"))
        {
            continue;
        }
        let bytes = std::fs::read(&path).expect("a readable file");
        let got = jpeg::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let expected = path.with_extension("expected.png");
        if let Ok(png) = std::fs::read(&expected) {
            let expected = stage_image::decode(&png).expect("a PNG");
            let (mean, worst) = difference(&got, &expected);
            eprintln!("{}: mean {mean:.2}, worst {worst}", path.display());
            assert!(mean <= 4.0, "{}: mean difference {mean:.2}", path.display());
        }
        seen += 1;
    }
    assert!(seen > 0, "no .jpg files in {dir}");
}
