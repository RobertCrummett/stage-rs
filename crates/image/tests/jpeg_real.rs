//! Decodes the JPEG actually embedded in the reference SVG.
//!
//! Synthetic tests cover the pieces; this covers the file the project has to
//! open. Expected values come from .NET `System.Drawing`, a decoder entirely
//! independent of this codebase.

use stage_image::jpeg;

fn fixture() -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ternary.jpg");
    std::fs::read(path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

#[test]
fn decodes_the_jpeg_embedded_in_ternary_arrow_svg() {
    let image = jpeg::decode(&fixture()).expect("decodes");
    assert_eq!((image.width, image.height), (504, 503));
    assert_eq!(image.pixels.len(), 504 * 503 * 4);
    assert!(image.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "JPEG has no alpha");
}

#[test]
fn pixels_match_an_independent_decoder() {
    let image = jpeg::decode(&fixture()).expect("decodes");

    // Lossy compression means two correct decoders differ slightly: the IDCT is
    // specified by its output, not bit-exactly, and chroma upsampling is a free
    // choice. A tolerance is required here in a way it is not for PNG.
    const TOLERANCE: i32 = 12;

    let cases = [
        ((0u32, 0u32), [0u8, 0, 0]),
        ((100, 100), [0, 0, 0]),
        ((252, 251), [128, 62, 64]),
        ((400, 300), [100, 1, 154]),
        ((503, 502), [0, 0, 0]),
    ];
    for ((x, y), expected) in cases {
        let got = image.pixel(x, y).expect("in bounds");
        for channel in 0..3 {
            let delta = i32::from(got[channel]) - i32::from(expected[channel]);
            assert!(
                delta.abs() <= TOLERANCE,
                "pixel ({x},{y}) channel {channel}: got {got:?}, expected {expected:?}"
            );
        }
    }
}

#[test]
fn the_image_is_not_uniformly_flat() {
    // A decoder that dropped every AC coefficient would still produce plausible
    // 8x8 tiles and pass a few spot checks. Real content has variance.
    let image = jpeg::decode(&fixture()).expect("decodes");
    let luma: Vec<i32> = image.pixels.as_chunks::<4>().0.iter().map(|p| i32::from(p[0])).collect();
    let mean = luma.iter().sum::<i32>() / luma.len() as i32;
    let variance = luma.iter().map(|&v| (v - mean).pow(2) as u64).sum::<u64>() / luma.len() as u64;
    assert!(variance > 100, "decoded image is suspiciously flat, variance {variance}");
}

#[test]
fn blocks_do_not_show_a_dc_only_staircase() {
    // If AC decoding were broken, every 8x8 block would be a flat tile. Check
    // that pixels vary *within* blocks, not just between them.
    let image = jpeg::decode(&fixture()).expect("decodes");
    let mut varying_blocks = 0;
    for by in 0..(image.height / 8) {
        for bx in 0..(image.width / 8) {
            let first = image.pixel(bx * 8, by * 8).unwrap()[0];
            let differs = (0..8).any(|y| {
                (0..8).any(|x| image.pixel(bx * 8 + x, by * 8 + y).map(|p| p[0]) != Some(first))
            });
            if differs {
                varying_blocks += 1;
            }
        }
    }
    assert!(varying_blocks > 100, "only {varying_blocks} blocks had internal detail");
}

#[test]
fn format_sniffing_routes_to_the_right_decoder() {
    // Extensions are unreliable -- PieChart1.SVG in the reference deck already
    // proves that -- so the format comes from the bytes.
    let jpeg_bytes = fixture();
    let decoded = stage_image::decode(&jpeg_bytes).expect("sniffs JPEG");
    assert_eq!((decoded.width, decoded.height), (504, 503));

    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let png_bytes = std::fs::read(format!("{root}/examples/assets/mark.png")).expect("read");
    let decoded = stage_image::decode(&png_bytes).expect("sniffs PNG");
    assert_eq!((decoded.width, decoded.height), (96, 96));

    assert!(stage_image::decode(b"neither of those").is_err());
}
