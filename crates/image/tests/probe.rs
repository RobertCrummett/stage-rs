//! `probe` must agree with `decode`, on every file that matters.
//!
//! The whole value of reading only a header is that nothing downstream can
//! tell. A probe that disagreed with the decoder by one pixel would place
//! every figure slightly wrong, and would do it silently.

use std::path::{Path, PathBuf};

/// The rasters committed beside the examples, named rather than merely counted.
///
/// This walked `examples/{ergodic,radiometric}/Figures`, which ADR-0017
/// removed, and every test below then printed "skipped" and passed — which is
/// indistinguishable from passing. Naming the files means a rename fails here
/// instead of quietly emptying the corpus again.
const RASTERS: [&str; 6] =
    ["earth.jpg", "gravity.png", "magnetics.png", "mark.png", "mars.jpg", "spiral.png"];

fn figures() -> Vec<PathBuf> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets"));
    let mut out = Vec::new();
    // `frames` holds the video's numbered PNGs, which are as real a corpus as
    // the figures and cost nothing to include.
    for dir in [root.to_path_buf(), root.join("frames")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let raster = path.extension().is_some_and(|e| {
                let e = e.to_string_lossy().to_ascii_lowercase();
                e == "png" || e == "jpg" || e == "jpeg"
            });
            if raster {
                out.push(path);
            }
        }
    }
    out.sort();
    for name in RASTERS {
        let path = root.join(name);
        assert!(path.is_file(), "{} is missing; has the corpus moved again?", path.display());
    }
    out
}

#[test]
fn probing_agrees_with_decoding_on_every_committed_figure() {
    let figures = figures();
    let mut checked = 0;
    for path in &figures {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let Ok(decoded) = stage_image::decode(&bytes) else { continue };
        let probed = stage_image::probe(&bytes)
            .unwrap_or_else(|e| panic!("{} decodes but does not probe: {e}", path.display()));
        assert_eq!(
            (probed.width, probed.height),
            (decoded.width, decoded.height),
            "size disagrees for {}",
            path.display()
        );
        assert_eq!(probed.dpi, decoded.dpi, "dpi disagrees for {}", path.display());
        checked += 1;
    }
    assert!(checked > 20, "only {checked} figures were checked; the corpus is missing");
    println!("{checked} figures agree");
}

#[test]
fn probing_is_far_cheaper_than_decoding() {
    let figures = figures();
    let big = figures
        .iter()
        .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .cloned()
        .expect("the committed figures");
    let bytes = std::fs::read(&big).expect("a listed figure is readable");

    let start = std::time::Instant::now();
    let probed = stage_image::probe(&bytes).expect("probes");
    let probing = start.elapsed();
    let start = std::time::Instant::now();
    let decoded = stage_image::decode(&bytes).expect("decodes");
    let decoding = start.elapsed();

    println!(
        "{}: {} x {}, probe {probing:?}, decode {decoding:?}",
        big.file_name().unwrap_or_default().to_string_lossy(),
        probed.width,
        probed.height
    );
    assert_eq!((probed.width, probed.height), (decoded.width, decoded.height));
    assert!(
        probing.as_secs_f64() * 100.0 < decoding.as_secs_f64(),
        "probing should be orders of magnitude cheaper: {probing:?} against {decoding:?}"
    );
}

#[test]
fn a_file_that_is_not_an_image_does_not_probe() {
    assert!(stage_image::probe(b"certainly not a picture").is_err());
    assert!(stage_image::probe(&[]).is_err());
}
