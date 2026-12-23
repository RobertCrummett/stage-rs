//! Mathematical layout, rendered.
//!
//! §7 forbids equations as images: a fraction is a node with a numerator and a
//! denominator, and this is what falls out the other end of laying one out.
//! Every measurement — how far the numerator sits above the bar, how thick the
//! bar is, how far a superscript rises — came from the font's `MATH` table, not
//! from a constant in the renderer.
//!
//! The tests assert relationships. Only a render can say whether the result
//! *looks* like mathematics, which is the point of this example.

use stage_core::{Abs, Color, Paint, Path, Point, Rect, Transform};
use stage_math::{Content, Context, MathBox, MathNode, Style, visit};
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::{Scene, Shape};
use stage_text::{Font, MathTable};

/// Draws a laid-out equation with its baseline origin at `(x, y)`.
fn draw(scene: &mut Scene, font: &Font<'_>, laid: &MathBox, x: f64, y: f64, colour: Color) {
    visit(laid, |dx, dy, box_| match &box_.content {
        Content::Glyph { glyph, size } => {
            let Some(path) = font.outline(*glyph) else { return };
            let node = scene.add_shape(None, Shape::filled(path, Paint::solid(colour)));
            scene.set_transform(
                node,
                Transform::translate(Abs::pt(x + dx), Abs::pt(y + dy))
                    .pre_concat(Transform::uniform_scale(font.scale(*size))),
            );
        }
        Content::Rule => {
            // A rule spans its box: the fraction bar.
            let rect = Rect::from_corners(
                Point::new(Abs::pt(x + dx), Abs::pt(y + dy - box_.ascent)),
                Point::new(Abs::pt(x + dx + box_.width), Abs::pt(y + dy + box_.descent)),
            );
            scene.add_shape(None, Shape::filled(Path::rect(rect), Paint::solid(colour)));
        }
        // This example gives its context no text font, so there is no prose.
        Content::Prose { .. } | Content::Empty | Content::Row(_) | Content::Assembly(_) => {}
    });
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "equation.png".into());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let Ok(data) = std::fs::read(path) else {
        eprintln!("maths font unavailable");
        return;
    };
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    let ctx = Context::new(&font, &math, 30.0);

    // Each of these exercises a different rule.
    let equations: Vec<(&str, MathNode)> = vec![
        // Class spacing: binary operators and relations take different gaps,
        // and the leading minus is a sign rather than a subtraction.
        ("spacing", MathNode::text("-x+y=z")),
        // Scripts, including one on a slanted base that has to clear its
        // overhang.
        (
            "scripts",
            MathNode::row([
                MathNode::superscript(MathNode::symbol('x'), MathNode::symbol('2')),
                MathNode::symbol('+'),
                MathNode::scripts(
                    MathNode::symbol('y'),
                    MathNode::symbol('i'),
                    MathNode::symbol('n'),
                ),
            ]),
        ),
        // A fraction: numerator and denominator clear the bar by the font's
        // minimum gap.
        ("fraction", MathNode::fraction(MathNode::text("a+b"), MathNode::text("c"))),
        // A nested fraction, which must shrink.
        (
            "nested",
            MathNode::fraction(
                MathNode::fraction(MathNode::text("1"), MathNode::text("x")),
                MathNode::text("y+1"),
            ),
        ),
        // A square root: the sign stretches to enclose the radicand and the
        // bar is a rule the layout draws, not part of the glyph.
        ("radical", MathNode::sqrt(MathNode::text("x+1"))),
        // A root over a fraction, which is much taller -- the sign must grow.
        ("tall root", MathNode::sqrt(MathNode::fraction(MathNode::text("a"), MathNode::text("b")))),
        // An nth root: the index sits in the sign's crook.
        ("nth root", MathNode::root(MathNode::symbol('3'), MathNode::text("x"))),
        // Stretchy delimiters centred on the maths axis.
        (
            "delimited",
            MathNode::delimited(
                '(',
                MathNode::fraction(MathNode::text("a+b"), MathNode::text("c")),
                ')',
            ),
        ),
        // Braces around something taller still, which forces an assembly.
        (
            "braces",
            MathNode::delimited(
                '{',
                MathNode::fraction(
                    MathNode::fraction(MathNode::text("1"), MathNode::text("x")),
                    MathNode::fraction(MathNode::text("y"), MathNode::text("z")),
                ),
                '}',
            ),
        ),
        // A displayed sum sets its bounds above and below, not beside.
        (
            "sum limits",
            MathNode::row([
                MathNode::limits(
                    MathNode::symbol('\u{2211}'),
                    MathNode::text("i=1"),
                    MathNode::symbol('n'),
                ),
                MathNode::subscript(MathNode::symbol('a'), MathNode::symbol('i')),
            ]),
        ),
        // An underbrace: the brace stretches to span its content, and the
        // label sits below it.
        ("underbrace", MathNode::underbrace(MathNode::text("x+y+z"), Some(MathNode::symbol('n')))),
        // An overbrace over something wider still.
        ("overbrace", MathNode::overbrace(MathNode::text("a+b+c+d"), Some(MathNode::text("k")))),
        // Accents: positioned by the font's attachment points, so a hat on a
        // slanted letter sits over its visual middle.
        (
            "accents",
            MathNode::row([
                MathNode::accent(MathNode::symbol('x'), '\u{0302}'),
                MathNode::symbol('+'),
                MathNode::accent(MathNode::symbol('f'), '\u{0303}'),
                MathNode::symbol('+'),
                MathNode::accent(MathNode::symbol('v'), '\u{20D7}'),
            ]),
        ),
        // A wide accent stretches across what it marks, because its base is an
        // expression rather than a single symbol.
        ("wide accent", MathNode::accent(MathNode::text("x+y+z"), '\u{0303}')),
        // A matrix, centred on the maths axis so it sits level with a relation.
        (
            "matrix",
            MathNode::row([
                MathNode::symbol('A'),
                MathNode::symbol('='),
                MathNode::delimited(
                    '[',
                    MathNode::matrix([
                        vec![MathNode::text("a"), MathNode::text("b")],
                        vec![MathNode::text("c"), MathNode::text("d")],
                    ]),
                    ']',
                ),
            ]),
        ),
        // A column vector of fractions, which forces the cells to shrink.
        (
            "vector",
            MathNode::delimited(
                '(',
                MathNode::matrix([
                    vec![MathNode::fraction(MathNode::text("1"), MathNode::text("2"))],
                    vec![MathNode::text("x")],
                    vec![MathNode::symbol('\u{03BB}')],
                ]),
                ')',
            ),
        ),
        // An integral with limits: the superscript clears the italic overhang
        // and the subscript deliberately does not.
        (
            "integral",
            MathNode::row([
                MathNode::scripts(
                    MathNode::symbol('\u{222B}'),
                    MathNode::symbol('0'),
                    MathNode::symbol('\u{221E}'),
                ),
                MathNode::text("f"),
            ]),
        ),
    ];

    let mut scene = Scene::new();
    let white = Color::WHITE;
    let mut y = 0.0;
    let mut width = 0.0f64;

    // Advance by the previous line's descent plus the next line's ascent, not
    // by height alone. Advancing by height put the overbrace's label into the
    // line above it -- which looked like an overbrace layout bug and was not.
    let mut previous_descent = 0.0f64;
    for (label, node) in &equations {
        let laid = ctx.layout(node, Style::DISPLAY);
        println!(
            "{label:<10} {:>6.1}pt wide, ascent {:>5.1}, descent {:>5.1}, {} nodes",
            laid.width,
            laid.ascent,
            laid.descent,
            node.len()
        );
        y += previous_descent + laid.ascent + 24.0;
        draw(&mut scene, &font, &laid, 40.0, y, white);
        width = width.max(laid.width);
        previous_descent = laid.descent;
    }
    y += previous_descent;

    let mut canvas = Canvas::filled(width as u32 + 120, y as u32 + 24, Color::BLACK);
    let stats =
        scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &TextureCache::new());
    println!("{} shapes drawn", stats.shapes_drawn);

    let bytes: Vec<u8> = canvas.pixels().iter().flat_map(|c| c.to_rgba8()).collect();
    let png = stage_image::png::encode_rgba8(canvas.width(), canvas.height(), &bytes).unwrap();
    std::fs::write(&out, png).unwrap();
    println!("wrote {out}");
}
