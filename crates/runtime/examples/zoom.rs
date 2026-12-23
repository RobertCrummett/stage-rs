//! Camera zoom, and the proof that it is not a scaled screenshot.
//!
//! §18 forbids implementing zoom by rendering once and scaling the result. The
//! difference is invisible in a description and unmistakable on screen: a
//! scaled bitmap goes soft, while a re-rasterised scene stays sharp at any
//! magnification.
//!
//! This renders the same slide four times at increasing zoom, each a genuine
//! rasterisation through the camera transform, and measures the width of the
//! antialiased fringe at glyph edges. Beside it, the same view produced the
//! forbidden way -- one rasterisation, magnified -- measured identically. The
//! first stays near a pixel; the second grows with the magnification.

use stage_core::{Abs, Color, Point, Rect, Size, Transform};
use stage_deck::prelude::*;
use stage_layout::{Fonts, MathFont, NoAssets, Page, render};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_runtime::Camera;
use stage_text::{Cut, Font, FontChain, MathTable, Role};

/// The slide, written the way a deck is.
fn slide() -> Content {
    content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(text("Ergodic").size(pt(96.0))),
        place(Top + Left)
            .at(inches(1.0), inches(3.0))
            .body(text("Resolution is a property of the renderer, not the image.").size(pt(40.0)),),
    ]
}

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/{name}")).ok()
}

/// The average width, in pixels, of the transition at an edge.
///
/// Scans each row for runs of *intermediate* values — neither background nor
/// foreground — bounded on both sides by settled ones. That run is the
/// antialiased fringe of a glyph edge.
///
/// A re-rasterised edge keeps a fringe of about a pixel however far the camera
/// zooms in, because the outline is scan-converted afresh at the new size. A
/// scaled bitmap stretches the fringe it already had, so the number grows in
/// proportion to the magnification.
///
/// An earlier version of this measured the mean gradient over inked pixels and
/// reported sharpness *falling* with zoom on a perfectly crisp render: thicker
/// strokes have more flat interior, which dilutes the mean. The metric was
/// wrong, not the renderer. Measuring the fringe directly cannot be fooled that
/// way.
fn fringe_width(canvas: &Canvas) -> f64 {
    let (w, h) = (canvas.width(), canvas.height());
    let mut total = 0usize;
    let mut runs = 0usize;
    for y in 0..h {
        let mut run = 0usize;
        let mut had_settled = false;
        for x in 0..w {
            let v = canvas.pixel(x, y).to_rgba8()[0];
            if v <= 8 || v >= 247 {
                if run > 0 && had_settled {
                    total += run;
                    runs += 1;
                }
                run = 0;
                had_settled = true;
            } else {
                run += 1;
            }
        }
    }
    if runs == 0 { 0.0 } else { total as f64 / runs as f64 }
}

/// Magnifies a canvas about a point, by nearest neighbour.
///
/// The comparison case §18 forbids: rasterise once, then enlarge the pixels.
fn scaled_up(source: &Canvas, factor: f64, centre: (f64, f64)) -> Canvas {
    let (w, h) = (source.width(), source.height());
    let mut out = Canvas::filled(w, h, Color::BLACK);
    for y in 0..h {
        for x in 0..w {
            let sx = centre.0 + (f64::from(x) - f64::from(w) / 2.0) / factor;
            let sy = centre.1 + (f64::from(y) - f64::from(h) / 2.0) / factor;
            if sx < 0.0 || sy < 0.0 {
                continue;
            }
            let pixel = source.pixel(sx as u32, sy as u32);
            let index = (y as usize) * (w as usize) + x as usize;
            if let Some(slot) = out.pixels_mut().get_mut(index) {
                *slot = pixel;
            }
        }
    }
    out
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_else(|| "zoom".into());

    let math_path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let sources: Vec<(Role, Cut, Vec<u8>)> = [
        (Role::Text, Cut::REGULAR, system_font("arial.ttf")),
        (Role::Text, Cut::BOLD, system_font("arialbd.ttf")),
        (Role::Math, Cut::REGULAR, std::fs::read(math_path).ok()),
    ]
    .into_iter()
    .filter_map(|(r, c, d)| d.map(|d| (r, c, d)))
    .collect();
    let mut chain = FontChain::new();
    for (role, cut, bytes) in &sources {
        if let Ok(font) = Font::parse(bytes) {
            chain.push_cut(font, *role, *cut);
        }
    }
    if chain.is_empty() {
        eprintln!("no fonts available");
        return;
    }
    let math_bytes = std::fs::read(math_path).ok();
    let math_font = math_bytes.as_ref().and_then(|b| Font::parse(b).ok());
    let math_table = math_font.as_ref().and_then(|f| MathTable::parse(f.directory()));
    let math = match (math_font.as_ref(), math_table.as_ref()) {
        (Some(font), Some(table)) => Some(MathFont { font, table }),
        _ => None,
    };

    let page = Page {
        text: stage_doc::TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            ..stage_doc::TextStyle::default()
        },
        ..Page::default()
    };
    let fonts = Fonts { chain: &chain, math: math.as_ref() };
    let out = render(&slide(), &page, &fonts, &mut NoAssets);
    let Some(scene) = out.slides.first() else {
        eprintln!("nothing to render");
        return;
    };

    // The viewport, in the page's own units. 1920 across a 16in page.
    let viewport = Size::new(page.width, page.height);
    let device = 1920.0 / page.width.to_pt();

    // Frame the word "Ergodic": roughly where the title sits.
    let title = Rect::from_corners(
        Point::new(Abs::inches(1.0), Abs::inches(0.9)),
        Point::new(Abs::inches(5.2), Abs::inches(2.0)),
    );

    let whole = Camera::framing(viewport);
    let close = Camera::focus(title, viewport, Abs::inches(0.2));

    // The baseline: one full-page rasterisation, to magnify for comparison.
    let mut base = Canvas::filled(1920, 1080, Color::BLACK);
    scene_render::render(
        scene,
        &mut base,
        Transform::uniform_scale(device).pre_concat(whole.view(viewport)),
        None,
        &TextureCache::new(),
    );

    println!("{:<10} {:>6} {:>16} {:>16}", "framing", "zoom", "re-rasterised", "scaled bitmap");

    for (i, t) in [0.0, 0.34, 0.67, 1.0].into_iter().enumerate() {
        // Interpolating the *camera*, not the image. Each frame is a genuine
        // rasterisation of the scene through the resulting transform.
        let camera = whole.lerp(&close, t);
        let mut canvas = Canvas::filled(1920, 1080, Color::BLACK);
        scene_render::render(
            scene,
            &mut canvas,
            Transform::uniform_scale(device).pre_concat(camera.view(viewport)),
            None,
            &TextureCache::new(),
        );
        // The same view obtained the way §18 forbids: magnify the baseline.
        let anchor = whole.view(viewport).apply(camera.centre);
        let scaled = scaled_up(
            &base,
            camera.zoom / whole.zoom,
            (anchor.x.to_pt() * device, anchor.y.to_pt() * device),
        );

        let name = format!("{prefix}{}.png", i + 1);
        let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
        let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
        std::fs::write(&name, png).unwrap();

        println!(
            "{:<10} {:>6.2} {:>16.2} {:>16.2}   -> {name}",
            format!("t={t}"),
            camera.zoom,
            fringe_width(&canvas),
            fringe_width(&scaled),
        );
    }

    println!(
        "\nThe left column is the fringe width of a re-rasterised edge: it stays\n\
         near a pixel however far the camera goes in, because the outline is\n\
         scan-converted afresh at the new size. The right column is the same\n\
         view obtained by magnifying one rasterisation, and it grows with the\n\
         zoom. That gap is what §18 is about."
    );
}
