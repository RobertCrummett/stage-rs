//! Where the time goes when a deck opens (ADR-0014, §68).
use stage_render::Texture;
use std::time::Instant;

#[test]
#[ignore = "a measurement, not an assertion"]
fn where_opening_a_deck_spends_its_time() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/frames");
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let (mut read, mut decode, mut build) = (0.0, 0.0, 0.0);
    let mut pixels = 0u64;
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            continue;
        }
        let t = Instant::now();
        let Ok(bytes) = std::fs::read(&path) else { continue };
        read += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let Ok(image) = stage_image::decode(&bytes) else { continue };
        decode += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let _ = Texture::from_rgba8(image.width, image.height, &image.pixels);
        build += t.elapsed().as_secs_f64();
        pixels += u64::from(image.width) * u64::from(image.height);
        count += 1;
    }
    println!(
        "{count} figures, {:.0} MP: read {read:.2}s, decode {decode:.2}s, texture {build:.2}s",
        pixels as f64 / 1e6
    );
}
