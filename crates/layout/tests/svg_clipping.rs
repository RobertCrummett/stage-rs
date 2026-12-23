//! Clip paths in a figure, applied.
//!
//! ADR-0007 identified `TernaryArrow.svg` as the asset that decides this: it
//! nests `clipPath` five levels deep, and until now the lowering counted its
//! clips and drew the figure without them. A figure that needs a clip and does
//! not get one draws *too much*, which is worse than drawing too little,
//! because it looks deliberate.
//!
//! # Why most of this is synthetic
//!
//! The arrow's clips are nearly the shape of what they clip — the embedded
//! raster is confined to the triangle that is drawn over it anyway — so
//! applying them changes nineteen pixels out of sixteen thousand. That is a
//! real check that the asset still lowers and still draws, and a poor check of
//! whether clipping *works*.
//!
//! So the assertions that matter run on figures written here, where the clip
//! decides half the picture and getting it wrong cannot pass by a rounding.

use stage_core::{Abs, Color, Point, Size, Transform};
use stage_layout::svg::lower;
use stage_render::{Canvas, TextureCache, scene_render};
use stage_scene::Scene;
use stage_svg::tree::{Document, Group};

const SIZE: u32 = 100;

/// Lowers a figure and draws it at [`SIZE`] square.
fn draw(document: &Document) -> (Canvas, usize) {
    let mut scene = Scene::new();
    let mut textures = TextureCache::new();
    let mut next = 1u32;
    let mut register = |bytes: &std::sync::Arc<[u8]>| {
        let id = stage_core::ResourceId::from_raw(std::num::NonZeroU32::new(next)?);
        next += 1;
        textures.insert(id, bytes).ok()?;
        Some(id)
    };
    let size = Size::new(Abs::pt(f64::from(SIZE)), Abs::pt(f64::from(SIZE)));
    let (_, stats) = lower(&mut scene, None, document, Point::ZERO, size, &mut register);

    let mut canvas = Canvas::filled(SIZE, SIZE, Color::BLACK);
    scene_render::render(&scene, &mut canvas, Transform::IDENTITY, None, &textures);
    (canvas, stats.clips)
}

/// Parses SVG source and draws it.
fn draw_source(source: &str) -> (Canvas, usize) {
    let parsed = stage_svg::parse(source).expect("the source parses");
    draw(&parsed.document)
}

/// Whether a pixel has any ink on it.
fn inked(canvas: &Canvas, x: u32, y: u32) -> bool {
    canvas.pixel(x, y).to_rgba8()[..3] != [0, 0, 0]
}

/// How many pixels have any ink on them.
fn ink(canvas: &Canvas) -> usize {
    canvas.pixels().iter().filter(|c| c.to_rgba8()[..3] != [0, 0, 0]).count()
}

#[test]
fn a_clip_path_confines_what_it_contains() {
    // A square that fills the figure, clipped to its left half.
    let (canvas, clips) = draw_source(
        r##"<svg width="100" height="100">
              <defs><clipPath id="left"><rect width="50" height="100"/></clipPath></defs>
              <g clip-path="url(#left)"><rect width="100" height="100" fill="#FF0000"/></g>
            </svg>"##,
    );
    assert_eq!(clips, 1);
    assert!(inked(&canvas, 25, 50), "the left half is drawn");
    assert!(!inked(&canvas, 75, 50), "the right half is clipped away");
}

#[test]
fn nested_clip_paths_intersect_rather_than_replace() {
    // ADR-0007's reason for caring: the arrow nests five deep. An inner clip
    // that replaced the outer one would let the figure spill back out, which is
    // the failure that looks deliberate.
    let (canvas, clips) = draw_source(
        r##"<svg width="100" height="100">
              <defs>
                <clipPath id="left"><rect width="50" height="100"/></clipPath>
                <clipPath id="top"><rect width="100" height="50"/></clipPath>
              </defs>
              <g clip-path="url(#left)">
                <g clip-path="url(#top)">
                  <rect width="100" height="100" fill="#FF0000"/>
                </g>
              </g>
            </svg>"##,
    );
    assert_eq!(clips, 2);
    assert!(inked(&canvas, 25, 25), "the top-left quadrant survives both");
    assert!(!inked(&canvas, 75, 25), "outside the first");
    assert!(!inked(&canvas, 25, 75), "outside the second");
    assert!(!inked(&canvas, 75, 75), "outside both");
}

#[test]
fn a_clip_moves_with_the_group_it_is_on() {
    // The clip is resolved in the group's own user space, which is what SVG
    // says. A clip taken in device space would stay behind and cut the wrong
    // half when the group is translated.
    let (canvas, _) = draw_source(
        r##"<svg width="100" height="100">
              <defs><clipPath id="left"><rect width="50" height="100"/></clipPath></defs>
              <g transform="translate(50,0)" clip-path="url(#left)">
                <rect x="-50" width="100" height="100" fill="#FF0000"/>
              </g>
            </svg>"##,
    );
    assert!(!inked(&canvas, 25, 50), "left of where the group moved to");
    assert!(inked(&canvas, 75, 50), "inside the moved clip");
}

#[test]
fn a_clip_naming_nothing_is_reported_and_does_not_hide_the_figure() {
    // §34. Dropping the whole group would be the worst outcome: a figure that
    // vanishes because of a typo in an id somebody else wrote.
    let parsed = stage_svg::parse(
        r##"<svg width="100" height="100">
              <g clip-path="url(#nope)"><rect width="100" height="100" fill="#FF0000"/></g>
            </svg>"##,
    )
    .expect("parses");
    assert!(
        parsed.diagnostics.iter().any(|d| d.message.contains("nope")),
        "the missing id should be named: {:?}",
        parsed.diagnostics
    );
    let (canvas, clips) = draw(&parsed.document);
    assert_eq!(clips, 0, "there is no clip to apply");
    assert!(inked(&canvas, 50, 50), "the figure is still drawn");
}

// --- a figure with clips all the way down -----------------------------------

/// The nested-clip fixture: five clipPaths deep, with ink under all of them.
fn nested() -> Document {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/nested-clips.svg");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    stage_svg::parse(&source).expect("the fixture parses").document
}

/// The same figure with every clip removed.
fn unclipped(document: &Document) -> Document {
    fn strip(group: &Group) -> Group {
        let mut out = group.clone();
        out.clip = None;
        out.children = group
            .children
            .iter()
            .map(|node| match node {
                stage_svg::tree::Node::Group(inner) => stage_svg::tree::Node::Group(strip(inner)),
                other => other.clone(),
            })
            .collect();
        out
    }
    Document { root: strip(&document.root), ..document.clone() }
}

#[test]
fn a_deeply_clipped_figure_applies_its_clips_and_still_draws() {
    let document = nested();
    let (clipped, clips) = draw(&document);
    assert!(clips > 0, "the figure should have clips to apply");

    let (loose, stripped) = draw(&unclipped(&document));
    assert_eq!(stripped, 0, "the stripped copy should have none");
    assert!(
        ink(&clipped) < ink(&loose),
        "a clip confines: {} pixels clipped against {} loose",
        ink(&clipped),
        ink(&loose)
    );

    // The other way this goes wrong: a clip resolved in the wrong space cuts
    // everything away, and a figure that vanishes is as much a regression as
    // one that spills.
    let total = (SIZE * SIZE) as usize;
    assert!(
        ink(&clipped) > total / 5,
        "the arrow covers only {} of {total} pixels, which is nothing",
        ink(&clipped)
    );
}

#[test]
fn an_even_odd_clip_path_of_two_circles_leaves_a_ring() {
    // Nothing read `clip-rule` and the renderer hard-coded non-zero, so a
    // `clipPath` holding two same-wound circles clipped to a disc where the
    // file asked for a ring — the wrong region, drawn confidently, with no
    // diagnostic.
    let ring = r##"<svg width="100" height="100">
              <defs>
                <clipPath id="annulus" clip-rule="evenodd">
                  <circle cx="50" cy="50" r="40"/>
                  <circle cx="50" cy="50" r="20"/>
                </clipPath>
              </defs>
              <g clip-path="url(#annulus)"><rect width="100" height="100" fill="#FF0000"/></g>
            </svg>"##;
    let (canvas, clips) = draw_source(ring);
    assert_eq!(clips, 1);
    assert!(inked(&canvas, 50, 20), "the ring itself is drawn");
    assert!(!inked(&canvas, 50, 50), "the hole is not");
    assert!(!inked(&canvas, 50, 2), "outside the outer circle is not");

    // The same file under the default rule is a disc, which is what makes the
    // rule load-bearing rather than decorative.
    let (disc, _) = draw_source(&ring.replace(r#" clip-rule="evenodd""#, ""));
    assert!(inked(&disc, 50, 20), "the disc covers the ring's band");
    assert!(inked(&disc, 50, 50), "and its middle");

    // And it may be written as an inline style, which is how Inkscape writes
    // every other property in the same file.
    let (styled, _) =
        draw_source(&ring.replace(r#" clip-rule="evenodd""#, r#" style="clip-rule:evenodd""#));
    assert!(!inked(&styled, 50, 50), "an inline `clip-rule` was ignored");
}

#[test]
fn a_clip_rule_on_the_shapes_inside_a_clip_path_is_read() {
    // `clip-rule` is an inherited property on the *contents* of a `clipPath`
    // rather than on the element referring to it, and an exporter may put it on
    // either.
    let (canvas, _) = draw_source(
        r##"<svg width="100" height="100">
              <defs>
                <clipPath id="annulus">
                  <circle cx="50" cy="50" r="40" clip-rule="evenodd"/>
                  <circle cx="50" cy="50" r="20"/>
                </clipPath>
              </defs>
              <g clip-path="url(#annulus)"><rect width="100" height="100" fill="#FF0000"/></g>
            </svg>"##,
    );
    assert!(inked(&canvas, 50, 20));
    assert!(!inked(&canvas, 50, 50), "a `clip-rule` on a child of the clipPath was ignored");
}
