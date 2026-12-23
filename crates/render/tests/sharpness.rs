//! What the storage cap costs, measured against the source (ADR-0014).
//!
//! A proxy like "gradient energy" says a picture has more edges in it, which is
//! not the same as saying it is more faithful. So the measurement here is the
//! honest one: draw the figure from its *unreduced* pixels, draw it again from
//! each reduced store, and compare. Less error is less error.

use stage_render::Texture;

/// Draws a texture across `width` device pixels and returns its luminance.
fn drawn(texture: &Texture, width: usize) -> (usize, Vec<f64>) {
    let (source_width, source_height) = texture.source_size();
    let scale = width as f64 / f64::from(source_width);
    let level = texture.level_for_transform(stage_core::Transform::uniform_scale(scale));
    let height = (f64::from(source_height) * scale) as usize;
    let mut out = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let c = texture.sample_color(
                level,
                (x as f64 + 0.5) / width as f64,
                (y as f64 + 0.5) / height as f64,
            );
            out.push(
                255.0 * (0.299 * f64::from(c.r) + 0.587 * f64::from(c.g) + 0.114 * f64::from(c.b)),
            );
        }
    }
    (height, out)
}

/// Mean absolute luminance difference, in levels out of 255.
fn error(truth: &[f64], other: &[f64]) -> f64 {
    truth.iter().zip(other).map(|(a, b)| (a - b).abs()).sum::<f64>() / truth.len() as f64
}

#[test]
fn an_exact_fit_is_more_faithful_than_halving_was() {
    // The figure this was written against was a reference-deck export, 4330
    // pixels wide against a 4096 cap, and it left with those decks (ADR-0017).
    // What the measurement needs is not that picture but its *shape*: a source
    // wider than the cap, where halving until it fits overshoots badly and an
    // exact fit barely reduces at all. `earth.jpg` is 3000 wide, so a 2900 cap
    // reproduces it — an exact fit keeps 97% of the pixels, halving keeps 50%.
    //
    // It reads the figure rather than standing down if it is absent: the file
    // is committed here, so its absence is a rename, and a test that skips on
    // one reports green while measuring nothing. That is exactly how this test
    // spent the eleven commits after the reference decks were removed.
    let path = stage_testkit::required("examples/assets/earth.jpg");
    let bytes = std::fs::read(&path).expect("the figure reads");
    let image = stage_image::decode(&bytes).expect("the figure decodes");
    let make = |cap| {
        Texture::from_rgba8_capped(image.width, image.height, &image.pixels, cap).expect("texture")
    };
    let halved = make(1500);
    let fitted = make(2900);
    let truth = make(image.width.max(image.height));

    // 1920 device pixels is the figure at a 1080p projector's full width, and
    // 3840 is the same at 4K -- so one draw below the stored resolution and one
    // well above it, which is where a reduction shows.
    for width in [1920usize, 3840] {
        let (_, reference) = drawn(&truth, width);
        let before = error(&reference, &drawn(&halved, width).1);
        let after = error(&reference, &drawn(&fitted, width).1);
        println!(
            "{width} px: halved is off by {before:.3} levels, exact fit by {after:.3} \
             ({:.0}% less error)",
            100.0 * (before - after) / before
        );
        assert!(
            after < before * 0.7,
            "an exact fit should be markedly more faithful at {width} px: \
             {before:.3} then {after:.3}"
        );
    }
}
