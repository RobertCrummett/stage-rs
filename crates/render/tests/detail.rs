//! Zooming past the stored resolution (ADR-0014).
//!
//! A mip chain only goes coarser. Once the camera magnifies past level zero
//! there is nothing left to show, and the image becomes the "screenshot,
//! scaled" that AGENTS.md §18 forbids — for raster figures only, since text and
//! vectors already re-rasterize. A detail window is how a figure stops being
//! the exception.

use stage_core::{Abs, Point, Rect, Transform};
use stage_render::{Loader, Texture};

/// A figure with fine structure: 2-pixel stripes, which no reduction can fake.
fn striped(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let on = ((x / 2) % 2 == 0) ^ ((y / 2) % 2 == 0);
            let v = if on { 255u8 } else { 0 };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    pixels
}

/// Mean absolute luminance error against the source, over one region.
fn error_over(texture: &Texture, source: &[u8], width: u32, region: Rect, across: usize) -> f64 {
    let (source_width, source_height) = texture.source_size();
    let (sw, sh) = (f64::from(source_width), f64::from(source_height));
    let level = texture
        .level_for_transform(Transform::uniform_scale(across as f64 / region.width().to_pt()));
    let mut sum = 0.0;
    let mut n = 0.0;
    for j in 0..across {
        for i in 0..across {
            let x =
                region.min.x.to_pt() + region.width().to_pt() * (i as f64 + 0.5) / across as f64;
            let y =
                region.min.y.to_pt() + region.height().to_pt() * (j as f64 + 0.5) / across as f64;
            let c = texture.sample_color(level, x / sw, y / sh);
            let index = ((y as usize).min(source_height as usize - 1) * width as usize
                + (x as usize).min(width as usize - 1))
                * 4;
            sum += (255.0 * f64::from(c.r) - f64::from(source[index])).abs();
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn a_detail_window_recovers_what_the_cap_threw_away() {
    let (width, height) = (2048u32, 2048u32);
    let source = striped(width, height);
    // Stored at an eighth of the file, as a big figure under a cap is.
    let mut texture = Texture::from_rgba8_capped(width, height, &source, 256).expect("texture");
    assert_eq!(texture.size(), (256, 256));

    // The camera zooms into a sixteenth of the figure, filling 512 device
    // pixels with what is stored as 32.
    let region = Rect::from_corners(
        Point::new(Abs::pt(512.0), Abs::pt(512.0)),
        Point::new(Abs::pt(1024.0), Abs::pt(1024.0)),
    );
    let before = error_over(&texture, &source, width, region, 512);

    // The window covers exactly that region, at the resolution it is drawn at.
    let mut window = Vec::with_capacity(512 * 512 * 4);
    for y in 512..1024 {
        let start = ((y as usize) * (width as usize) + 512) * 4;
        window.extend_from_slice(&source[start..start + 512 * 4]);
    }
    assert!(texture.set_detail(region, 512, 512, &window), "the window is well formed");
    let after = error_over(&texture, &source, width, region, 512);

    println!("zoomed in: {before:.1} levels of error, then {after:.1}");
    assert!(
        after < before * 0.2,
        "a detail window should recover nearly all of it: {before:.1} then {after:.1}"
    );
    assert!((texture.detail_factor() - 8.0).abs() < 0.01, "{}", texture.detail_factor());
}

#[test]
fn the_rest_of_the_figure_is_untouched_by_a_window() {
    let (width, height) = (512u32, 512u32);
    let source = striped(width, height);
    let mut texture = Texture::from_rgba8_capped(width, height, &source, 128).expect("texture");

    let elsewhere = |t: &Texture| t.sample_color(0, 0.1, 0.1);
    let before = elsewhere(&texture);
    let region = Rect::from_corners(
        Point::new(Abs::pt(256.0), Abs::pt(256.0)),
        Point::new(Abs::pt(512.0), Abs::pt(512.0)),
    );
    let mut window = Vec::with_capacity(256 * 256 * 4);
    for y in 256..512 {
        let start = ((y as usize) * (width as usize) + 256) * 4;
        window.extend_from_slice(&source[start..start + 256 * 4]);
    }
    assert!(texture.set_detail(region, 256, 256, &window));
    assert_eq!(elsewhere(&texture), before, "a window must not change the rest of the figure");

    texture.clear_detail();
    assert!(texture.detail_region().is_none());
    assert!((texture.detail_factor() - 1.0).abs() < f64::EPSILON);
}

#[test]
fn a_window_no_finer_than_the_level_under_it_is_never_preferred() {
    let (width, height) = (256u32, 256u32);
    let source = striped(width, height);
    let mut texture = Texture::from_rgba8(width, height, &source).expect("texture");
    let region = Rect::from_corners(Point::ZERO, Point::new(Abs::pt(256.0), Abs::pt(256.0)));
    // A window of the whole image at a quarter of its resolution: strictly
    // worse than level zero, and so must be ignored rather than trusted.
    let coarse = Texture::from_rgba8_capped(width, height, &source, 64).expect("texture");
    let (w, h, rgba) = coarse.base_rgba8();
    let before: Vec<_> = (0..9).map(|i| texture.sample_color(0, 0.1 * f64::from(i), 0.4)).collect();
    assert!(texture.set_detail(region, w, h, &rgba));
    let after: Vec<_> = (0..9).map(|i| texture.sample_color(0, 0.1 * f64::from(i), 0.4)).collect();
    assert_eq!(before, after, "a coarser window must not be preferred over the stored level");
}

#[test]
fn a_malformed_window_is_refused_rather_than_stored() {
    let source = striped(64, 64);
    let mut texture = Texture::from_rgba8(64, 64, &source).expect("texture");
    let region = Rect::from_corners(Point::ZERO, Point::new(Abs::pt(32.0), Abs::pt(32.0)));
    assert!(!texture.set_detail(region, 32, 32, &[0; 16]), "wrong buffer length");
    assert!(!texture.set_detail(region, 0, 32, &[]), "zero width");
    let outside = Rect::from_corners(
        Point::new(Abs::pt(32.0), Abs::pt(32.0)),
        Point::new(Abs::pt(96.0), Abs::pt(96.0)),
    );
    assert!(!texture.set_detail(outside, 8, 8, &[0; 8 * 8 * 4]), "region leaves the image");
    assert!(texture.detail_region().is_none());
}

#[test]
fn the_loader_can_decode_one_region_of_a_real_figure() {
    // A committed asset, so this asserts rather than skips. It named a figure
    // from a reference deck that has since been removed (ADR-0017), and had
    // therefore been returning early on every run.
    let path = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/assets/spiral.png"
    ));
    assert!(path.is_file(), "{} is missing; has an asset been renamed?", path.display());
    let loader = Loader::new(2);
    let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("non-zero"));
    // A quarter of a 2424 x 2145 figure, at 1024 across.
    let region = Rect::from_corners(
        Point::new(Abs::pt(400.0), Abs::pt(300.0)),
        Point::new(Abs::pt(1612.0), Abs::pt(1372.0)),
    );
    loader.request_detail(id, path, region, 1024, None);
    let loaded = loader.wait();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].region, Some(region));
    assert!(
        loaded[0].source.is_some(),
        "the decoded file comes back with the window, so the next one is a crop"
    );
    let window = loaded[0].result.as_ref().expect("the region decodes");
    assert_eq!(window.size().0, 1024, "the window is at the resolution asked for");
    // The window holds a thousand texels across twelve hundred source pixels of
    // a figure that, whole, is five megapixels. Its cost is the viewport, not
    // the file.
    assert!(window.memory_usage() < 8 * 1024 * 1024, "{} bytes", window.memory_usage());
}
