//! Lowering an equation into scene nodes, and finding parts of it by name.
//!
//! The point of §7's "mathematics is structured, not a bitmap" is that §19 can
//! then say `camera.zoom_to(<residual>)` and frame one term. These tests are
//! about that capability, not about pixels.

use stage_core::{Color, Name, Point};
use stage_layout::{Face, bounds_of, lower, names};
use stage_math::{Class, Content, Context, MathBox, MathNode, Placed, Style};
use stage_scene::Scene;
use stage_text::{Font, MathTable};

/// The committed maths font, which is required: its absence is a broken
/// checkout and a failure, not a machine these tests may stand down on.
fn font_data() -> Option<Vec<u8>> {
    let path = stage_testkit::required("assets/fonts/NewCMMath-Regular.otf");
    Some(std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display())))
}

fn with_context(body: impl FnOnce(&Context<'_>, &Font<'_>)) {
    let Some(data) = font_data() else { return };
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    let ctx = Context::new(&font, &math, 24.0);
    body(&ctx, &font);
}

fn name(s: &str) -> Name {
    Name::new(s).expect("a valid name")
}

#[test]
fn an_equation_lowers_to_drawable_nodes() {
    with_context(|ctx, font| {
        let node = MathNode::fraction(MathNode::text("a+b"), MathNode::text("c"));
        let laid = ctx.layout(&node, Style::DISPLAY);

        let mut scene = Scene::new();
        let (root, stats) = lower(
            &mut scene,
            None,
            &laid,
            Face { font, id: 0 },
            None,
            Point::ZERO,
            Color::WHITE,
            None,
        );

        assert!(stats.glyphs >= 4, "a+b over c is at least four glyphs");
        assert_eq!(stats.rules, 1, "and exactly one fraction bar");
        assert_eq!(stats.outlines_missing, 0, "every glyph should have an outline");
        assert!(scene.get(root).is_some(), "the root group must exist");
    });
}

#[test]
fn a_tagged_subformula_becomes_a_findable_group() {
    with_context(|ctx, font| {
        // The capability §19 is built on: name a term, then find it.
        let node = MathNode::fraction(
            MathNode::tagged("numerator", MathNode::text("a+b")),
            MathNode::tagged("denominator", MathNode::text("c")),
        );
        let laid = ctx.layout(&node, Style::DISPLAY);

        let mut scene = Scene::new();
        lower(&mut scene, None, &laid, Face { font, id: 0 }, None, Point::ZERO, Color::WHITE, None);

        let num = scene.find(&name("numerator")).expect("numerator should be findable");
        let den = scene.find(&name("denominator")).expect("denominator should be findable");
        assert_ne!(num, den);
    });
}

#[test]
fn a_name_does_not_change_the_geometry() {
    with_context(|ctx, _| {
        // Naming is an annotation. An author who found that tagging a term
        // moved it would stop tagging things.
        let plain = MathNode::fraction(MathNode::text("a+b"), MathNode::text("c"));
        let tagged =
            MathNode::fraction(MathNode::tagged("top", MathNode::text("a+b")), MathNode::text("c"));
        let a = ctx.layout(&plain, Style::DISPLAY);
        let b = ctx.layout(&tagged, Style::DISPLAY);
        assert_eq!(a.width, b.width);
        assert_eq!(a.ascent, b.ascent);
        assert_eq!(a.descent, b.descent);
    });
}

#[test]
fn bounds_of_a_name_frame_only_that_term() {
    with_context(|ctx, _| {
        // What the camera actually needs: a rectangle around one term, not the
        // whole equation.
        let node = MathNode::row([
            MathNode::text("E="),
            MathNode::tagged(
                "energy",
                MathNode::row([
                    MathNode::superscript(MathNode::symbol('m'), MathNode::symbol('2')),
                    MathNode::symbol('c'),
                ]),
            ),
        ]);
        let laid = ctx.layout(&node, Style::DISPLAY);

        let term = bounds_of(&laid, &name("energy")).expect("the term should be found");
        assert!(term.width().to_pt() > 0.0 && term.height().to_pt() > 0.0);
        assert!(
            term.width().to_pt() < laid.width,
            "the term must be narrower than the whole equation: {} vs {}",
            term.width().to_pt(),
            laid.width
        );
        // And it sits to the right of `E=`, not at the origin.
        assert!(term.min.x.to_pt() > 0.0, "the term starts after `E=`");
    });
}

#[test]
fn an_unknown_name_is_reported_rather_than_guessed() {
    with_context(|ctx, _| {
        let node = MathNode::tagged("lhs", MathNode::text("x"));
        let laid = ctx.layout(&node, Style::DISPLAY);
        assert!(bounds_of(&laid, &name("lhs")).is_some());
        assert!(bounds_of(&laid, &name("rhs")).is_none(), "a missing name must not match");
    });
}

#[test]
fn every_name_can_be_listed() {
    with_context(|ctx, _| {
        // So a diagnostic can tell an author which names their equation offers
        // when the one they asked for is absent.
        let node = MathNode::row([
            MathNode::tagged("lhs", MathNode::text("y")),
            MathNode::symbol('='),
            MathNode::tagged(
                "rhs",
                MathNode::fraction(
                    MathNode::tagged("top", MathNode::text("a")),
                    MathNode::text("b"),
                ),
            ),
        ]);
        let laid = ctx.layout(&node, Style::DISPLAY);
        let found = names(&laid);
        for want in ["lhs", "rhs", "top"] {
            assert!(found.contains(&name(want)), "missing {want} in {found:?}");
        }
        assert_eq!(found.len(), 3, "and nothing else: {found:?}");
    });
}

#[test]
fn nested_names_nest_as_groups() {
    with_context(|ctx, font| {
        // A name inside a named term must still be findable, and the inner
        // group must be a descendant of the outer one -- otherwise moving the
        // outer term would leave the inner one behind.
        let node = MathNode::tagged(
            "outer",
            MathNode::fraction(MathNode::tagged("inner", MathNode::text("a")), MathNode::text("b")),
        );
        let laid = ctx.layout(&node, Style::DISPLAY);

        let mut scene = Scene::new();
        lower(&mut scene, None, &laid, Face { font, id: 0 }, None, Point::ZERO, Color::WHITE, None);

        let outer = scene.find(&name("outer")).expect("outer");
        let inner = scene.find(&name("inner")).expect("inner");

        // Walk up from the inner group; it must reach the outer one.
        let mut cursor = Some(inner);
        let mut reached = false;
        while let Some(id) = cursor {
            if id == outer {
                reached = true;
                break;
            }
            cursor = scene.get(id).and_then(|n| n.parent);
        }
        assert!(reached, "the inner group should be inside the outer one");
    });
}

#[test]
fn lowering_a_deeply_nested_equation_does_not_overflow_the_stack() {
    with_context(|_ctx, font| {
        // §34: never crash mid-presentation. Lowering is iterative for the same
        // reason layout's own traversal is, and this is what says so.
        //
        // The box is built by hand rather than laid out from a `MathNode`.
        // `Context::layout` now caps its own recursion at 256 and hands back an
        // empty box below that, so a tree this deep would measure the cap
        // rather than the lowering — which is a different claim, tested
        // separately below. A laid-out box is plain data with public fields
        // (§62), so building one costs nothing and keeps this test about the
        // one thing it is for.
        let glyph = font
            .characters()
            .into_iter()
            .find_map(|(ch, glyph)| (ch == 'x').then_some(glyph))
            .expect("the maths font draws an x");
        let leaf = |content: Content| MathBox {
            width: 10.0,
            ascent: 5.0,
            descent: 0.0,
            italic: 0.0,
            class: Class::Ord,
            name: None,
            content,
        };

        let mut laid = leaf(Content::Empty);
        for _ in 0..1500 {
            laid = MathBox {
                content: Content::Row(vec![
                    Placed { dx: 0.0, dy: 0.0, box_: leaf(Content::Rule) },
                    Placed { dx: 0.0, dy: 0.0, box_: leaf(Content::Glyph { glyph, size: 24.0 }) },
                    Placed { dx: 1.0, dy: 1.0, box_: laid },
                ]),
                ..leaf(Content::Empty)
            };
        }

        let mut scene = Scene::new();
        let (_, stats) = lower(
            &mut scene,
            None,
            &laid,
            Face { font, id: 0 },
            None,
            Point::ZERO,
            Color::WHITE,
            None,
        );
        assert_eq!(stats.rules, 1500, "every bar should be emitted");
        assert!(stats.glyphs >= 1500);
    });
}

#[test]
fn an_equation_nested_past_the_layout_cap_says_so() {
    with_context(|ctx, _font| {
        // The other half of the cap, and the half an author sees: part of the
        // equation is simply not there, and a silent gap looks exactly like a
        // notation this version cannot draw (§34).
        let mut node = MathNode::symbol('x');
        for _ in 0..1500 {
            node = MathNode::fraction(node, MathNode::symbol('1'));
        }
        let _ = ctx.layout(&node, Style::DISPLAY);
        assert!(ctx.too_deep(), "nothing said about an equation that was cut short");
    });
}

#[test]
fn lowering_is_deterministic() {
    with_context(|ctx, font| {
        let node =
            MathNode::fraction(MathNode::tagged("n", MathNode::text("a+b")), MathNode::text("c"));
        let laid = ctx.layout(&node, Style::DISPLAY);

        let counts = |()| {
            let mut scene = Scene::new();
            let (_, stats) = lower(
                &mut scene,
                None,
                &laid,
                Face { font, id: 0 },
                None,
                Point::ZERO,
                Color::WHITE,
                None,
            );
            stats
        };
        assert_eq!(counts(()), counts(()));
    });
}

#[test]
fn a_space_inside_an_equation_is_not_a_missing_glyph() {
    // `math("\"n terms\"")` used to warn that a glyph "was left out of the
    // slide". Nothing was: a space has no outline because a space has no ink,
    // and reporting that as a font problem makes every other font diagnostic
    // less believable (§34).
    //
    // Found by writing a deck, not by a test, which is why there is now a deck
    // that exercise the API (`examples/`).
    with_context(|ctx, font| {
        let node = MathNode::text("n terms");
        let laid = ctx.layout(&node, Style::DISPLAY);

        let mut scene = Scene::new();
        let (_, stats) = lower(
            &mut scene,
            None,
            &laid,
            Face { font, id: 0 },
            None,
            Point::ZERO,
            Color::WHITE,
            None,
        );

        assert_eq!(stats.outlines_missing, 0, "a space is not a missing outline");
        assert_eq!(stats.blanks, 1, "it is a blank, and is counted as one");
        assert!(stats.glyphs >= 6, "the six letters still drew");
    });
}

#[test]
fn a_glyph_the_font_cannot_draw_is_still_reported() {
    // The other half, so the fix above cannot have quietly silenced the
    // diagnostic it was narrowing. Glyph id 0xFFFF is past the end of any
    // font here, so it has no outline and is not a space.
    with_context(|_, font| {
        let laid = stage_math::MathBox {
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
            italic: 0.0,
            class: stage_math::Class::Ord,
            name: None,
            content: stage_math::Content::Glyph { glyph: stage_text::GlyphId(0xFFFF), size: 24.0 },
        };
        let mut scene = Scene::new();
        let (_, stats) = lower(
            &mut scene,
            None,
            &laid,
            Face { font, id: 0 },
            None,
            Point::ZERO,
            Color::WHITE,
            None,
        );

        assert_eq!(stats.outlines_missing, 1, "an unreadable glyph must still be reported");
        assert_eq!(stats.blanks, 0);
    });
}
