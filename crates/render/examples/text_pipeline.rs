//! End-to-end: a real font file rendered to pixels through every layer.
//!
//! This composes sfnt -> metrics -> cmap -> glyf -> core::Path -> scene ->
//! rasterizer -> PNG. Every one of those has unit tests; this checks they
//! actually fit together, which unit tests by construction cannot.
//!
//! Run with:
//!   cargo run --release -p stage-render --example text_pipeline -- out.png

use stage_core::{Abs, Angle, Color, Paint, Path, Point, Rect, Size, Transform};
use stage_render::{Canvas, Clip, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Cmap, Directory, HorizontalMetrics, Metrics, Outlines};

/// Everything needed to lay out a run of text from one font.
struct Font<'a> {
    metrics: Metrics,
    hmtx: HorizontalMetrics<'a>,
    cmap: Cmap<'a>,
    outlines: Outlines<'a>,
}

impl<'a> Font<'a> {
    fn load(data: &'a [u8]) -> Option<Self> {
        let directory = Directory::parse(data).ok()?;
        let metrics = Metrics::parse(&directory).ok()?;
        let hmtx = HorizontalMetrics::parse(&directory, &metrics).ok()?;
        let cmap = Cmap::parse(&directory).ok()?;
        let outlines = Outlines::parse(&directory, &metrics).ok()??;
        Some(Self { metrics, hmtx, cmap, outlines })
    }

    /// Adds a run of text to a scene, returning the advance width in points.
    ///
    /// Glyph outlines arrive in font units with the baseline at the origin and
    /// y already pointing down, so placing one is a translate and a uniform
    /// scale — no flip, no per-glyph special casing.
    fn draw(
        &self,
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        text: &str,
        origin: Point,
        size_pt: f64,
        colour: Color,
    ) -> f64 {
        let scale = self.metrics.scale(size_pt);
        let mut pen = 0.0f64;

        for ch in text.chars() {
            let Some(glyph) = self.cmap.glyph(ch) else {
                // A missing glyph advances by a space rather than collapsing,
                // so a fallback gap is visible rather than silently closed up.
                pen += f64::from(self.hmtx.advance(stage_text::GlyphId(3)).unwrap_or(0));
                continue;
            };
            let advance = f64::from(self.hmtx.advance(glyph).unwrap_or(0));

            if let Some(path) = self.outlines.outline(glyph) {
                let placement = Transform::translate(origin.x + Abs::pt(pen * scale), origin.y)
                    .pre_concat(Transform::uniform_scale(scale));
                let node = scene.add_shape(parent, Shape::filled(path, Paint::solid(colour)));
                scene.set_transform(node, placement);
            }
            pen += advance;
        }
        pen * scale
    }
}

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    std::fs::read(format!("{windir}\\Fonts\\{name}")).ok()
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "text_pipeline.png".into());

    let arial = system_font("arial.ttf").expect("arial.ttf");
    let arial_bold = system_font("arialbd.ttf").expect("arialbd.ttf");
    let times = system_font("times.ttf").expect("times.ttf");

    let regular = Font::load(&arial).expect("arial parses");
    let bold = Font::load(&arial_bold).expect("arial bold parses");
    let serif = Font::load(&times).expect("times parses");

    let cgem = Color::from_hex("#90C5FB").unwrap();
    let gray = Color::from_hex("#797979").unwrap();

    let (w, h) = (900u32, 620u32);
    let mut scene = Scene::new();

    // 1. Plain text at several sizes: checks scaling and advance accumulation.
    regular.draw(
        &mut scene,
        None,
        "Ergodic Sampling",
        Point::new(Abs::pt(20.0), Abs::pt(52.0)),
        40.0,
        Color::WHITE,
    );
    regular.draw(
        &mut scene,
        None,
        "Ergodic Sampling",
        Point::new(Abs::pt(20.0), Abs::pt(88.0)),
        24.0,
        Color::WHITE,
    );
    regular.draw(
        &mut scene,
        None,
        "Ergodic Sampling",
        Point::new(Abs::pt(20.0), Abs::pt(112.0)),
        14.0,
        gray,
    );

    // 2. Weights and a serif face side by side.
    bold.draw(&mut scene, None, "Bold", Point::new(Abs::pt(20.0), Abs::pt(160.0)), 34.0, cgem);
    serif.draw(
        &mut scene,
        None,
        "Times Roman",
        Point::new(Abs::pt(130.0), Abs::pt(160.0)),
        34.0,
        Color::WHITE,
    );

    // 3. The Greek the reference decks write their objective function in.
    regular.draw(
        &mut scene,
        None,
        "α β γ μ ξ Λ Ψ",
        Point::new(Abs::pt(20.0), Abs::pt(212.0)),
        34.0,
        cgem,
    );

    // 4. Punctuation and digits, where bearings and zero-width cases hide.
    regular.draw(
        &mut scene,
        None,
        "0123456789 %/~-+=(){}[]",
        Point::new(Abs::pt(20.0), Abs::pt(256.0)),
        26.0,
        Color::WHITE,
    );

    // 5. Glyphs with counters and diacritics -- 'o', 'e', 'B' exercise multiple
    //    contours; the accented letters exercise composite glyphs.
    serif.draw(
        &mut scene,
        None,
        "oeB8@ ÀÉîõü Ç",
        Point::new(Abs::pt(20.0), Abs::pt(304.0)),
        40.0,
        Color::WHITE,
    );

    // 6. Inside a transformed group: text must compose with the scene graph
    //    like any other geometry.
    let group = scene.add_group(None);
    scene.set_transform(
        group,
        Transform::translate(Abs::pt(520.0), Abs::pt(380.0))
            .pre_concat(Transform::rotate(Angle::deg(-20.0))),
    );
    regular.draw(&mut scene, Some(group), "rotated", Point::ZERO, 30.0, cgem);

    // 7. Inside a half-opacity group with a backing shape, so group layering
    //    applies to text as it does to shapes.
    let faded = scene.add_group(None);
    scene.set_transform(faded, Transform::translate(Abs::pt(20.0), Abs::pt(360.0)));
    scene.set_opacity(faded, 0.5);
    let backing = scene.add_shape(
        Some(faded),
        Shape::filled(
            Path::rect(Rect::from_origin_size(
                Point::new(Abs::pt(-6.0), Abs::pt(-26.0)),
                Size::new(Abs::pt(250.0), Abs::pt(36.0)),
            )),
            Paint::solid(cgem),
        ),
    );
    let _ = backing;
    regular.draw(&mut scene, Some(faded), "half opacity group", Point::ZERO, 26.0, Color::WHITE);

    // 8. Very small and very large, to check the extremes of scaling.
    regular.draw(
        &mut scene,
        None,
        "tiny six point text",
        Point::new(Abs::pt(20.0), Abs::pt(410.0)),
        6.0,
        Color::WHITE,
    );
    regular.draw(&mut scene, None, "Wg", Point::new(Abs::pt(20.0), Abs::pt(560.0)), 120.0, gray);

    println!("scene: {} nodes", scene.len());
    println!("scene bounds: {:?}", scene.bounds());

    let mut canvas = Canvas::filled(w, h, Color::BLACK);
    let textures = stage_render::TextureCache::new();
    scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &textures);

    // 9. Clipped text, proving glyphs are ordinary geometry to the clipper.
    //    It lives in its own scene: rendering the main scene again through a
    //    clip would double-draw everything, and the first unclipped pass would
    //    already have drawn the text in full -- which is exactly the mistake an
    //    earlier version of this example made, and it made the check vacuous.
    let mut clipped_scene = Scene::new();
    regular.draw(
        &mut clipped_scene,
        None,
        "clipped to a band",
        Point::new(Abs::pt(300.0), Abs::pt(462.0)),
        30.0,
        Color::from_hex("#F6906D").unwrap(),
    );
    let clip = Clip::rect(Rect::from_origin_size(
        Point::new(Abs::pt(300.0), Abs::pt(440.0)),
        Size::new(Abs::pt(190.0), Abs::pt(30.0)),
    ));
    scene_render::render(&clipped_scene, &mut canvas, Transform::IDENTITY, Some(&clip), &textures);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(w, h, &bytes).expect("encode");
    std::fs::write(&out, png).expect("write");
    println!("wrote {out}");
}
