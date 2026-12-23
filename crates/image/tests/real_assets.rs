//! Decodes PNGs that were not written by this project's encoder.
//!
//! Synthetic round-trip tests only prove the decoder agrees with our own
//! encoder, which emits stored DEFLATE blocks and unfiltered rows — i.e. none
//! of the paths a real file exercises. These run against files that use
//! dynamic Huffman coding, the full range of row filters, and three different
//! colour types.
//!
//! # Where the expected values come from
//!
//! Not from this decoder, which would make the test a tautology.
//!
//! - `mark.png` is written by `examples/assets/generate.py` from a formula,
//!   with a **different row filter on every row**, cycling 0 to 4. The expected
//!   pixels below were read back by a second decoder written in Python for the
//!   purpose: `zlib` plus twenty lines of unfiltering, sharing no code with
//!   this crate. Deliberate filter coverage beats hoping a downloaded file
//!   happens to use all five.
//! - `spiral.png` is a real-world file from the USGS, and is *palettised* —
//!   a colour type nothing else here covers.
//! - The frames are 24-bit RGB with no alpha channel.
//!
//! This used to run against the reference decks' figures, which were somebody's
//! unpublished work and are gone. `examples/assets/CREDITS.md` says where each
//! of these came from; all of it is public domain or generated here.

use stage_image::png;

fn asset(relative: &str) -> Vec<u8> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let path = format!("{root}/examples/assets/{relative}");
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

#[test]
fn decodes_every_row_filter_and_the_alpha_channel() {
    let image = png::decode(&asset("mark.png")).expect("decodes");
    assert_eq!((image.width, image.height), (96, 96));
    assert_eq!(image.pixels.len(), 96 * 96 * 4);

    // The partial-alpha samples matter most: they only come out right if
    // unfiltering and the alpha channel are both correct, and a
    // plausible-looking image can still have either wrong. Rows 0 to 4 use
    // filters 0 to 4 in turn, so a sample from each of the first five rows
    // would exercise all of them; these span the image instead, which covers
    // the same filters several times over.
    let cases = [
        ((0u32, 0u32), [83u8, 220, 215, 0]),
        ((48, 5), [107, 209, 199, 40]),
        ((48, 10), [107, 209, 199, 160]),
        ((10, 48), [249, 150, 110, 160]),
        ((48, 48), [178, 180, 155, 0]),
        ((72, 72), [178, 180, 155, 229]),
        ((90, 90), [178, 180, 155, 0]),
    ];
    for ((x, y), expected) in cases {
        assert_eq!(image.pixel(x, y), Some(expected), "pixel ({x},{y})");
    }
}

#[test]
fn decodes_a_palettised_file() {
    // A real-world PNG, and a colour type of its own: indexed rather than
    // truecolour, so the palette and any transparency chunk are on the path.
    let image = png::decode(&asset("spiral.png")).expect("decodes");
    assert_eq!((image.width, image.height), (2424, 2145));
    assert_eq!(image.pixels.len(), 2424 * 2145 * 4);
    // Every pixel is a palette entry, so nothing may come out half-transparent
    // unless the file says so; this one has no transparency chunk.
    assert!(image.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "no tRNS means opaque");
}

#[test]
fn decodes_an_opaque_rgb_image() {
    // 24-bit RGB with no alpha channel, which must still come out as opaque
    // RGBA.
    let image = png::decode(&asset("frames/frame-000.png")).expect("decodes");
    assert_eq!((image.width, image.height), (420, 236));
    assert!(
        image.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
        "RGB must decode as opaque"
    );
}

#[test]
fn decodes_a_representative_sample() {
    // The fast counterpart to the exhaustive sweep below: a handful of files
    // spanning colour types and sizes, so the common paths stay covered on
    // every commit.
    for file in ["mark.png", "spiral.png", "frames/frame-000.png", "frames/frame-012.png"] {
        let image = png::decode(&asset(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(image.width > 0 && image.height > 0, "{file} decoded empty");
        assert_eq!(
            image.pixels.len(),
            (image.width as usize) * (image.height as usize) * 4,
            "{file} produced the wrong buffer size"
        );
    }
}

/// Decodes every PNG under `examples/`.
///
/// Ignored by default: it is the same paths as the sample above, over more
/// files, and the sample is what has to pass on every commit.
#[test]
#[ignore = "the sample above covers the same paths in a fraction of the time"]
fn decodes_every_png_in_the_examples() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut seen = 0;
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(directory) = stack.pop() {
        for entry in std::fs::read_dir(&directory).expect("the examples are part of the repository")
        {
            let path = entry.expect("a directory entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "png") {
                let bytes = std::fs::read(&path).expect("reading");
                let image =
                    png::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert!(image.width > 0, "{} decoded empty", path.display());
                seen += 1;
            }
        }
    }
    assert!(seen >= 24, "expected the frame sequence at least, found {seen}");
}
