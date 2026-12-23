//! Where a list's items sit inside the thing holding them.
//!
//! Both of these are about the *second* width a frame carries — the width lines
//! are aligned within, as opposed to the width they wrap against (see `Frame`
//! in `document.rs`). A list moves its items' left edge in by an indent, and
//! both bugs here were the align width not being told.
//!
//! Measured by ink rather than inspected as a document, because "inside the
//! box" and "at the left inset" are claims about where the marks are.

use stage_core::{Abs, Color, Rect};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Fonts, NoAssets, render};
use stage_scene::Scene;
use stage_text::{Cut, Font, FontChain, Role};

fn faces() -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    std::fs::read(format!("{windir}/Fonts/arial.ttf")).ok()
}

fn scene_of(content: Content) -> Option<Scene> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(24.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: None };
    render(&content, &page, &fonts, &mut NoAssets).slides.into_iter().next()
}

/// The bounds of every glyph on the slide, taken together.
fn ink(scene: &Scene) -> Rect {
    let mut out = Rect::nothing();
    for node in scene.nodes() {
        if matches!(node.kind, stage_scene::NodeKind::Shape(_)) {
            out = out.union(scene.world_bounds(node.id));
        }
    }
    out
}

/// Where each glyph on the slide starts, so two layouts can be compared.
fn columns(scene: &Scene) -> Vec<i64> {
    let mut out: Vec<i64> = scene
        .nodes()
        .iter()
        .filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_)))
        .map(|n| scene.world_bounds(n.id).min.x.to_pt().round() as i64)
        .collect();
    out.sort_unstable();
    out
}

/// Items whose own text is centred, which is what puts the alignment *inside*
/// the list rather than around it.
///
/// The distinction matters for both tests here: a scope around the whole list
/// centres the list as a block, which is a different thing and works already.
fn centred_items() -> Content {
    list([
        text("short").align(Center).into_content(),
        text("a considerably longer item").align(Center).into_content(),
    ])
}

#[test]
fn a_centred_list_item_is_centred_in_the_room_it_actually_has() {
    // `Frame::at` carries the align width through unchanged, which is right for
    // a container that keeps its own left edge and wrong for a list, which has
    // just moved its right. A centred item was centred within the *box's* full
    // width while starting an indent into it, so the indent was charged twice:
    // every item sat half an indent right of centre, and a line that filled the
    // room available hung half an indent past the box.
    //
    // The marker is emptied so that every mark on the slide is the item's own
    // text, which is the thing being measured; the indent is then whatever the
    // list leaves after it, and the test does not have to know the number.
    let width = Abs::pt(220.0);
    let left = Abs::inches(1.0);
    let slide = |body: Content| {
        content![place(Top + Left).at(left, inches(1.0)).body(boxed().width(width).body(body))]
    };
    let (Some(centred), Some(flush)) = (
        scene_of(slide(list([text("short").align(Center)]).list_marker(""))),
        scene_of(slide(list(["short"]).list_marker(""))),
    ) else {
        stage_testkit::skip("no Arial here");
        return;
    };

    // Where the body starts, which is the box's edge plus the list's indent.
    let start = ink(&flush).min.x;
    let marks = ink(&centred);
    let centre = (marks.min.x + marks.max.x) / 2.0;
    let want = (start + left + width) / 2.0;
    assert!(
        (centre - want).abs() < Abs::pt(1.0),
        "the item's centre is {centre:?}; halfway between its own left edge {start:?} and the \
         box's right edge is {want:?}"
    );
    assert!(
        marks.max.x <= left + width + Abs::pt(0.5),
        "the item reaches {:?}, past the box's right edge at {:?}",
        marks.max.x,
        left + width
    );
}

#[test]
fn a_bullet_sits_at_the_containers_own_left_edge() {
    // The marker is drawn at the frame's origin and the item body an indent in,
    // so whatever happens to the align width the bullets line up with the box.
    // The companion to the test above: charging the indent twice could also
    // have been "fixed" by moving the whole list left, and this is what says it
    // was not.
    let Some(scene) = scene_of(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(boxed().width(Abs::pt(220.0)).body(centred_items()),),
    ]) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    let marks = ink(&scene);
    // A bullet's own side bearing keeps it a fraction off the exact edge; a
    // tenth of an inch is well inside that and well outside half an indent.
    assert!(
        (marks.min.x - Abs::inches(1.0)).abs() < Abs::inches(0.1),
        "the bullets start at {:?} rather than at the box's left edge",
        marks.min.x
    );
}

/// A one-item list laid out with the mathematics font too, its marker the
/// letter `x`, its item ending in an `x`.
///
/// Two of the same glyph in the same font and size have the same bottom
/// exactly when they share a baseline, so the marker's bottom against the
/// item's last letter's is the whole test, with no font metric to trust.
fn marked(item: Content) -> Option<Scene> {
    let text_bytes = faces()?;
    let math_path =
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NewCMMath-Regular.otf");
    let math_bytes = std::fs::read(math_path).ok()?;
    let text_font = Font::parse(&text_bytes).ok()?;
    let math_font = Font::parse(&math_bytes).ok()?;
    let table = stage_text::MathTable::parse(math_font.directory())?;
    let mut chain = FontChain::new();
    chain.push_cut(text_font, Role::Text, Cut::REGULAR);
    let math = stage_layout::MathFont { font: &math_font, table: &table };
    let page = Page {
        width: Abs::inches(16.0),
        height: Abs::inches(9.0),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(48.0)),
            ..TextStyle::default()
        },
    };
    let fonts = Fonts { chain: &chain, math: Some(&math) };
    let content = content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(list([item]).list_marker("x"))
    ];
    render(&content, &page, &fonts, &mut NoAssets).slides.into_iter().next()
}

/// The bottom of the leftmost mark on the slide (the marker) and of the
/// rightmost (the item's last letter).
fn marker_and_last(scene: &Scene) -> (Abs, Abs) {
    let marks: Vec<Rect> = scene
        .nodes()
        .iter()
        .filter(|n| matches!(n.kind, stage_scene::NodeKind::Shape(_)))
        .map(|n| scene.world_bounds(n.id))
        .collect();
    let left = marks.iter().min_by(|a, b| a.min.x.partial_cmp(&b.min.x).unwrap()).unwrap();
    let right = marks.iter().max_by(|a, b| a.max.x.partial_cmp(&b.max.x).unwrap()).unwrap();
    (left.max.y, right.max.y)
}

#[test]
fn a_marker_shares_its_items_first_baseline_whatever_maths_starts_it() {
    // The marker was drawn a capital's height below the item's top. A line that
    // holds something taller than a capital -- a superscript, an accent, tall
    // bars -- is moved down to make room for it, and the words' baseline with
    // it, so the bullet beside `|x|^2` or a hatted delta sat above its words
    // by as much as the maths rose, each bullet at a height of its own.
    let items = [
        ("plain words", text("words x").into_content()),
        ("a superscript", math("lr(|x|)^2") + text(" words x")),
        ("an accent", math("hat(delta)") + text(" words x")),
    ];
    for (what, item) in items {
        let Some(scene) = marked(item) else {
            stage_testkit::skip("no Arial or no mathematics font here");
            return;
        };
        let (marker, last) = marker_and_last(&scene);
        assert!(
            (marker - last).abs() < Abs::pt(0.25),
            "an item starting with {what}: the marker's baseline is at {marker:?} and its words' at {last:?}"
        );
    }
}

#[test]
fn a_marker_beside_plain_words_has_not_moved() {
    // The fix adds the drop a taller first line takes; a line of words takes
    // none, so a marker beside one is exactly where it was drawn before: a
    // capital's height below the item's top, on the words' own baseline.
    let Some(scene) = marked(text("words x").into_content()) else {
        stage_testkit::skip("no Arial or no mathematics font here");
        return;
    };
    let (marker, last) = marker_and_last(&scene);
    assert_eq!(
        marker, last,
        "the marker and the word beside it no longer share a baseline exactly"
    );
}

#[test]
fn a_centred_list_item_in_a_fitted_box_is_actually_centred() {
    // `aligns` decides whether a box that fits its contents must measure them
    // before laying them out -- and it never looked inside a list. So a box
    // holding nothing but a list with a centred item never measured itself, had
    // no width to centre within, and set the item flush left in silence.
    //
    // Compared against the same list with nothing centred. The widest item
    // cannot move whatever happens, so the claim is that *something* did.
    let plain = list(["short", "a considerably longer item"]);
    let (Some(centred), Some(flush)) = (
        scene_of(content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(boxed().body(centred_items())),
        ]),
        scene_of(content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(boxed().body(plain)),
        ]),
    ) else {
        stage_testkit::skip("no Arial here");
        return;
    };
    assert_ne!(
        columns(&centred),
        columns(&flush),
        "the centred item sits exactly where the flush-left one does, so centring did nothing"
    );
}
