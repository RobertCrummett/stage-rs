//! The anchor and offset a placement was written with survive into the scene.
//!
//! §66 asks that source-level meaning be preserved. Layout knows an anchor and
//! an offset and used to keep only their sum, so a tool could say *where* an
//! object is but never *why*. These check the arithmetic that comes back — and
//! check it against the numbers the deck was written with rather than against
//! whatever the last run produced.

use stage_core::Abs;
use stage_doc::{Align, Content, HAlign, Item, Page, Relative, TextStyle, VAlign};
use stage_runtime::{Compiled, FontRequest, Session, outline};

fn page() -> Page {
    Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            size: Some(Abs::pt(60.0)),
            font: Some("Arial".into()),
            ..TextStyle::default()
        },
    }
}

/// `place(align).at(dx, dy).body(tag(name, "word"))`.
fn placed(name: &str, align: Align, dx: f64, dy: f64) -> Item {
    Item::Placed {
        align,
        dx: Relative::from(Abs::inches(dx)),
        dy: Relative::from(Abs::inches(dy)),
        body: Content::from(vec![Item::Tagged {
            name: name.to_string(),
            body: Content::from("word".to_string()),
            origin: None,
        }]),
        // Built by hand rather than through `place`, so there is no line of a
        // deck to point at. `crates/stage/tests/origins.rs` checks the builders.
        origin: None,
    }
}

fn session(items: Vec<Item>) -> Session {
    Session::new(Compiled::compile_content(
        &Content::from(items),
        page(),
        std::path::Path::new("."),
        &FontRequest::default(),
    ))
}

fn found(session: &Session, name: &str) -> outline::Outlined {
    let slide = session.deck.slide(session.slide()).expect("a slide");
    outline::survey(slide).into_iter().find(|o| o.name == name).unwrap_or_else(|| {
        let names: Vec<_> = outline::survey(slide).into_iter().map(|o| o.name).collect();
        panic!("no object named {name}: {names:?}")
    })
}

/// How close "anchor plus offset lands on the object" can be asked to be.
///
/// Not zero, and not because of rounding. An anchor is computed from the
/// *advance* width of the content, which is what the next thing along the line
/// would start after; the box is drawn around its **ink**, which is where the
/// glyphs actually put pixels. For a centred or right anchor the two differ by
/// the side bearings, a couple of points at 60pt. That is a real fact about
/// type rather than a defect, and it is why the arrow tip and the box corner
/// are allowed not to coincide exactly.
const NEAR: f64 = 5.0;

fn inches(value: Abs) -> f64 {
    (value.to_inches() * 1000.0).round() / 1000.0
}

/// The plainest case: a top-left anchor is the page corner, and the offset is
/// exactly what was written.
#[test]
fn a_top_left_placement_anchors_at_the_corner() {
    let session = session(vec![placed(
        "caption",
        Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
        0.9,
        2.0,
    )]);
    let placement = found(&session, "caption").placement.expect("the placement");
    assert_eq!((inches(placement.anchor.x), inches(placement.anchor.y)), (0.0, 0.0));
    assert_eq!((inches(placement.offset.0), inches(placement.offset.1)), (0.9, 2.0));
}

/// A right anchor is *not* the page corner, and the negative offset is measured
/// inward from it. This is the one people get wrong, and the reason the anchor
/// is drawn rather than described.
#[test]
fn a_right_anchor_sits_where_the_content_would_start() {
    let session = session(vec![placed(
        "figure",
        Align { x: Some(HAlign::Right), y: Some(VAlign::Top) },
        -0.9,
        2.0,
    )]);
    let object = found(&session, "figure");
    let placement = object.placement.expect("the placement");
    assert_eq!(inches(placement.offset.0), -0.9, "the offset is what was written");
    // The anchor is the page width less the width of the content, so that the
    // content's right edge lands on the page's.
    let width = object.bounds.width();
    assert!(
        (placement.anchor.x - (Abs::inches(16.0) - width)).to_pt().abs() < 0.5,
        "anchor {:?}, content {:?} wide",
        inches(placement.anchor.x),
        inches(width)
    );
    // And the two together put the box where the box actually is.
    assert!((placement.anchor.x + placement.offset.0 - object.bounds.min.x).to_pt().abs() < NEAR);
}

/// Bottom + centre, which is how both reference decks place a caption.
#[test]
fn a_bottom_centre_anchor_measures_up_from_the_page_foot() {
    let session = session(vec![placed(
        "caption",
        Align { x: Some(HAlign::Center), y: Some(VAlign::Bottom) },
        0.0,
        -1.9,
    )]);
    let object = found(&session, "caption");
    let placement = object.placement.expect("the placement");
    assert_eq!(inches(placement.offset.1), -1.9);
    assert!((placement.anchor.y + placement.offset.1 - object.bounds.min.y).to_pt().abs() < NEAR);
    // Only the vertical offset was written, so only one arrow is drawn.
    let legs = outline::legs(&placement, &[]);
    assert_eq!(legs.len(), 1, "{legs:?}");
    assert!(legs[0].2.starts_with("dy -1.90"), "{:?}", legs[0].2);
}

/// The anchor and offset add up to where the object is, for every anchor.
#[test]
fn the_arithmetic_always_lands_on_the_object() {
    for x in [HAlign::Left, HAlign::Center, HAlign::Right] {
        for y in [VAlign::Top, VAlign::Horizon, VAlign::Bottom] {
            let session =
                session(vec![placed("thing", Align { x: Some(x), y: Some(y) }, 1.25, -0.75)]);
            let object = found(&session, "thing");
            let placement = object.placement.expect("the placement");
            let landed =
                (placement.anchor.x + placement.offset.0, placement.anchor.y + placement.offset.1);
            assert!(
                (landed.0 - object.bounds.min.x).to_pt().abs() < NEAR
                    && (landed.1 - object.bounds.min.y).to_pt().abs() < NEAR,
                "{x:?} + {y:?}: anchor+offset is {:?}, object is at {:?}",
                (inches(landed.0), inches(landed.1)),
                (inches(object.bounds.min.x), inches(object.bounds.min.y)),
            );
        }
    }
}

/// Every named object gets its own colour, and keeps it.
#[test]
fn named_objects_are_colour_coded() {
    let align = Align { x: Some(HAlign::Left), y: Some(VAlign::Top) };
    let session = session(vec![
        placed("first", align, 1.0, 1.0),
        placed("second", align, 1.0, 3.0),
        placed("third", align, 1.0, 5.0),
    ]);
    let slide = session.deck.slide(session.slide()).expect("a slide");
    let survey = outline::survey(slide);
    assert_eq!(survey.len(), 3);
    // Distinct, and the same on the next call.
    for object in &survey {
        assert_eq!(object.colour, outline::colour_of(&object.name, object.hidden));
    }
    let one = &survey[0].colour;
    assert!(
        survey.iter().any(|o| o.colour.r != one.r || o.colour.g != one.g || o.colour.b != one.b),
        "three names should not all be one colour"
    );
}

/// A tag around content that no single placement positioned gets no arrow.
///
/// A guess would be worse than nothing: an arrow says an author wrote a number,
/// and drawing the first of several would say they wrote one they did not.
#[test]
fn a_tag_over_several_placements_claims_none_of_them() {
    let align = Align { x: Some(HAlign::Left), y: Some(VAlign::Top) };
    let session = session(vec![Item::Tagged {
        name: "both".to_string(),
        origin: None,
        body: Content::from(vec![
            Item::Placed {
                align,
                dx: Relative::from(Abs::inches(1.0)),
                dy: Relative::from(Abs::inches(1.0)),
                body: Content::from("one".to_string()),
                origin: None,
            },
            Item::Placed {
                align,
                dx: Relative::from(Abs::inches(5.0)),
                dy: Relative::from(Abs::inches(4.0)),
                body: Content::from("two".to_string()),
                origin: None,
            },
        ]),
    }]);
    let object = found(&session, "both");
    assert!(object.placement.is_none(), "{:?}", object.placement);
    // The box is still drawn: where it is remains a true and useful thing.
    assert!(object.bounds.width() > Abs::ZERO);
}

/// The overlay still lays out, now that it draws arrows as well as boxes.
#[test]
fn the_outline_scene_holds_boxes_labels_and_arrows() {
    let session = session(vec![placed(
        "figure",
        Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
        2.0,
        3.0,
    )]);
    let plain = session.deck.slide(session.slide()).map(|s| s.nodes().len()).expect("a slide");
    let scene = session.outlines().expect("one named object is outlined");
    assert!(scene.len() > 1, "{plain} nodes on the slide, {} in the outline", scene.len());
    // A box, two arrow legs and an anchor mark is four shapes at least.
    let shapes =
        scene.nodes().iter().filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_))).count();
    assert!(shapes >= 4, "{shapes} shapes");
}

/// The anchor is drawn where there is nothing to draw.
///
/// The point of the mark: an anchor has no ink, no bounds and nothing to point
/// at, so `place(bottom + right)` anchoring at the page corner is invisible
/// until something puts a cross there. This renders the slide with and without
/// the overlay and checks that the cross is the difference.
#[test]
fn the_anchor_is_marked_where_the_slide_is_empty() {
    use stage_core::Transform;
    use stage_render::{Canvas, scene_render};

    // Bottom right, so the anchor is a page corner far from the content.
    let session = session(vec![placed(
        "thing",
        Align { x: Some(HAlign::Right), y: Some(VAlign::Bottom) },
        -4.0,
        -3.0,
    )]);
    let object = found(&session, "thing");
    let anchor = object.placement.expect("the placement").anchor;

    let width = 1600u32;
    let scale = f64::from(width) / Abs::inches(16.0).to_pt();
    let ink_at = |with_overlay: bool| {
        let mut canvas = Canvas::filled(width, width * 9 / 16, stage_core::Color::BLACK);
        if let Some(scene) = session.deck.slide(session.slide()) {
            scene_render::render(
                scene,
                &mut canvas,
                session.view(scale),
                None,
                &session.deck.textures,
            );
        }
        if with_overlay && let Some(scene) = session.outlines() {
            scene_render::render(
                &scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
            );
        }
        // How much ink is within a few pixels of the anchor.
        let cx = (anchor.x.to_pt() * scale).round() as i64;
        let cy = (anchor.y.to_pt() * scale).round() as i64;
        let mut sum = 0u64;
        for y in (cy - 6)..=(cy + 6) {
            for x in (cx - 6)..=(cx + 6) {
                if x < 0
                    || y < 0
                    || x >= i64::from(canvas.width())
                    || y >= i64::from(canvas.height())
                {
                    continue;
                }
                let pixel = canvas.pixels()[y as usize * canvas.width() as usize + x as usize];
                sum += u64::from(pixel.to_rgba8()[0]);
            }
        }
        sum
    };

    assert_eq!(ink_at(false), 0, "the slide itself puts nothing at the anchor");
    assert!(ink_at(true) > 0, "the overlay marks it");
}
