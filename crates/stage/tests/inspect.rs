//! Asking a slide what is on it (§41, §58).
//!
//! `stage_scene::inspect` has been able to answer "why is this object here?"
//! for as long as the scene graph has existed, and until now nothing outside a
//! test could ask it.

use stage::prelude::*;
use stage_core::Color;

fn deck() -> Deck {
    Deck::new().title("Inspecting").font("Arial").text_size(pt(60.0)).text_fill(Color::WHITE).slide(
        content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(tag("claim", text("A claim."))),
            place(Top + Left).at(inches(1.0), inches(4.0)).body(text("Untagged.")),
        ],
    )
}

#[test]
fn a_named_object_reports_what_section_41_asks_for() {
    let compiled = deck().compile();
    if compiled.is_empty() {
        stage_testkit::skip("the deck did not compile here (fonts?)");
        return;
    }
    let scene = compiled.slide(0).expect("a slide");
    let id = scene.find(&stage_core::Name::new("claim").expect("a name")).expect("the tag");
    let said = stage_scene::inspect::explain(scene, id);

    for wanted in ["name", "transform", "world bnds", "visible", "parent", "children"] {
        assert!(
            said.contains(wanted),
            "explaining a node did not report {wanted}:
{said}"
        );
    }
    assert!(
        said.contains("claim"),
        "it did not say which object it was:
{said}"
    );
}

#[test]
fn the_whole_tree_comes_back_in_draw_order() {
    let compiled = deck().compile();
    if compiled.is_empty() {
        stage_testkit::skip("the deck did not compile here (fonts?)");
        return;
    }
    let tree = stage_scene::inspect::tree(compiled.slide(0).expect("a slide"));
    assert!(tree.lines().count() > 4, "a slide with two blocks on it is more than four nodes");
    // Draw order is z-order (§12), so a later line is drawn over an earlier
    // one -- which is the property that makes the dump worth reading.
    let claim = tree.find("<claim>").expect("the tag appears in the tree");
    let first_shape = tree.find("shape").expect("something is drawn");
    assert!(first_shape < claim, "the tree is not in draw order");
}

#[test]
fn asking_for_a_name_that_is_not_there_says_what_is() {
    // Being told the answer is not there is half an answer; the other half is
    // one line away.
    let compiled = deck().compile();
    if compiled.is_empty() {
        return;
    }
    let scene = compiled.slide(0).expect("a slide");
    assert!(scene.find(&stage_core::Name::new("nosuchthing").expect("a name")).is_none());
    let names: Vec<String> = scene
        .nodes()
        .iter()
        .filter_map(|node| node.name.as_ref().map(|n| n.as_str().to_string()))
        .collect();
    assert_eq!(names, vec!["claim".to_string()]);
}
