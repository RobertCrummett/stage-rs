//! Where things on a line end up, and what a length means when it gets there.
//!
//! Every test here is a slide that drew *something* and said nothing, which is
//! the kind a reference image cannot catch until somebody happens to write the
//! deck that shows it. They were found by reading the layout rather than by
//! looking at a slide, and each one pins the reading: a wrapper that moved what
//! it wrapped, a length whose unit was dropped, a run that lost its rule on the
//! way to the next line.

use stage_core::ids::Name;
use stage_core::{Abs, Color, Rect, ResourceId, Size};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_layout::{Assets, Fonts, NoAssets, Rendered, ResolvedImage, render};
use stage_scene::{NodeKind, Scene};
use stage_text::{Cut, Font, FontChain, Role};

/// The page's width and height, in points.
const PAGE: f64 = 400.0;
/// The size text is set at, so an em is a number this file chose.
const EM: f64 = 24.0;

/// The system's Arial, or `None` where there is not one.
fn faces() -> Option<Vec<u8>> {
    stage_testkit::system_font("arial.ttf")
}

/// Says, on the way out, that a test stood down rather than passed.
fn skip() {
    stage_testkit::skip("no Arial on this machine");
}

fn page() -> Page {
    Page {
        width: Abs::pt(PAGE),
        height: Abs::pt(PAGE),
        fill: None,
        margin: Abs::ZERO,
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(EM)),
            ..TextStyle::default()
        },
    }
}

/// Lays a slide out with the given assets, or `None` without a font.
fn laid_out_with(content: Content, assets: &mut dyn Assets) -> Option<Rendered> {
    let bytes = faces()?;
    let font = Font::parse(&bytes).ok()?;
    let mut chain = FontChain::new();
    chain.push_cut(font, Role::Text, Cut::REGULAR);
    let fonts = Fonts { chain: &chain, math: None };
    Some(render(&content, &page(), &fonts, assets))
}

/// Lays a slide out, or `None` without a font.
fn laid_out(content: Content) -> Option<Rendered> {
    laid_out_with(content, &mut NoAssets)
}

/// The first slide of a slide that has one.
fn scene_of(content: Content) -> Option<Scene> {
    laid_out(content)?.slides.into_iter().next()
}

/// Where each word was drawn, in the order the words were set.
fn words(scene: &Scene) -> Vec<(String, Rect)> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| {
            node.text.as_ref().map(|run| (run.text.clone(), scene.world_bounds(node.id)))
        })
        .collect()
}

/// Where one word was drawn. Panics if it was not: every caller wrote it.
fn word(scene: &Scene, wanted: &str) -> Rect {
    words(scene)
        .into_iter()
        .find(|(text, _)| text == wanted)
        .unwrap_or_else(|| panic!("`{wanted}` was not set: {:?}", words(scene)))
        .1
}

/// Every filled rectangle that is not a glyph: boxes' fills, and rules.
fn rules(scene: &Scene) -> Vec<Rect> {
    scene
        .nodes()
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Shape(_)))
        .filter(|node| {
            // A glyph's parent carries the run; a rule's does not.
            node.parent.and_then(|p| scene.get(p)).is_none_or(|parent| parent.text.is_none())
        })
        .map(|node| scene.world_bounds(node.id))
        .collect()
}

/// The node a name was given to.
fn named(scene: &Scene, name: &str) -> stage_core::NodeId {
    scene.find(&Name::new(name).expect("a usable name")).expect("something has that name")
}

fn close(a: Abs, b: Abs, within: f64) -> bool {
    (a - b).abs() <= Abs::pt(within)
}

// --- wrappers on a line ------------------------------------------------------

#[test]
fn a_named_word_in_a_centred_line_follows_the_words_before_it() {
    // A tag in the middle of a sentence is laid out as a block at the pen. Its
    // own line was then aligned again, within the width of the *whole* block --
    // so in a centred line it was pushed half the rest of the sentence further
    // right, and the value a step was about to reveal sat in the margin, clear
    // of the label it belonged to. Naming a thing must not move it (§17).
    let Some(scene) = scene_of(content![
        place(Top + Center).dy(pt(40.0)).body(text("Misfit: ") + tag("value", text("0.31"))),
    ]) else {
        skip();
        return;
    };
    let label = word(&scene, "Misfit:");
    let value = scene.world_bounds(named(&scene, "value"));
    let gap = value.min.x - label.max.x;
    assert!(
        gap > Abs::ZERO && gap < Abs::pt(EM / 2.0),
        "the value is {gap:?} from its label; a space is about a quarter of an em"
    );
    // And the line as a whole is still centred on the page.
    let middle = (label.min.x + value.max.x) / 2.0;
    assert!(close(middle, Abs::pt(PAGE / 2.0), 2.0), "the line is centred on {middle:?}");
}

#[test]
fn a_link_in_a_right_aligned_line_stays_on_the_page() {
    // The same displacement, at its worst: flush right, the wrapped words were
    // pushed the whole width of the rest of the line past the block's own edge.
    // A citation with a link in it, placed against the right margin, put the
    // link off the slide -- clickable, and invisible.
    let Some(scene) =
        scene_of(content![place(Top + Right).at(pt(-20.0), pt(40.0)).body(
            text("see ") + link("https://example.invalid/", text("the paper")) + text(" here"),
        ),])
    else {
        skip();
        return;
    };
    let (see, paper, here) = (word(&scene, "see"), word(&scene, "paper"), word(&scene, "here"));
    assert!(see.max.x < paper.min.x, "the link comes after `see`");
    assert!(paper.max.x < here.min.x, "and before `here`: {paper:?} against {here:?}");
    assert!(here.max.x <= Abs::pt(PAGE - 19.0), "and the line ends at the margin asked for");
}

#[test]
fn a_fade_and_a_live_value_keep_their_place_in_a_centred_line_too() {
    // Every wrapper that holds words goes the same way, so each is pinned: the
    // fix is in the one place they share, and this is what says it stays there.
    for wrapped in [opacity(0.5, text("0.31")), Content::from(live("value", text("0.31")))] {
        let Some(scene) =
            scene_of(content![place(Top + Center).dy(pt(40.0)).body(text("Misfit: ") + wrapped)])
        else {
            skip();
            return;
        };
        let gap = word(&scene, "0.31").min.x - word(&scene, "Misfit:").max.x;
        assert!(gap > Abs::ZERO && gap < Abs::pt(EM / 2.0), "the value is {gap:?} from its label");
    }
}

#[test]
fn a_named_block_alone_still_centres_its_own_lines() {
    // What the rule above must not cost. A tag around a whole centred block is
    // the common case -- a title a step dims -- and its short line has to sit
    // under the middle of its long one, exactly as it does untagged.
    let block = || text("Short") + linebreak() + text("Considerably longer");
    let Some(plain) = scene_of(content![place(Top + Center).dy(pt(40.0)).body(block())]) else {
        skip();
        return;
    };
    let Some(tagged) =
        scene_of(content![place(Top + Center).dy(pt(40.0)).body(tag("title", block()))])
    else {
        skip();
        return;
    };
    for wanted in ["Short", "Considerably", "longer"] {
        let (was, is) = (word(&plain, wanted), word(&tagged, wanted));
        assert!(close(was.min.x, is.min.x, 0.01), "`{wanted}` moved from {was:?} to {is:?}");
    }
}

#[test]
fn centred_words_in_a_window_are_centred_in_the_window() {
    // A pane has a width of its own, and that is the width its lines align
    // within. It was handing its contents the width of whatever *held* it, so a
    // caption centred in a half-page window was centred on the page instead --
    // starting from the window's left edge, which put it against the window's
    // right one or past it.
    let Some(scene) = scene_of(content![
        pane("west").width(pt(200.0)).height(pt(100.0)).body(text("hi").align(Center)),
    ]) else {
        skip();
        return;
    };
    let hi = word(&scene, "hi");
    let middle = (hi.min.x + hi.max.x) / 2.0;
    assert!(close(middle, Abs::pt(100.0), 2.0), "centred on {middle:?} in a window 200pt wide");
}

// --- a placement against the right edge --------------------------------------

#[test]
fn a_block_placed_against_the_right_edge_keeps_its_words_on_one_line() {
    // The block is measured, and then laid out in the room left from where it
    // was put to the far edge -- which for a block against the right edge is
    // its own width, arrived at as `width - (width - w)`. That is not `w`. It
    // is `w` rounded to the page's precision, and about one width in six it
    // comes out a hair *under*, at which point the last word of the widest line
    // no longer fits in the room made for it and drops to a line of its own.
    //
    // Which widths is a matter of their low bits, so a ladder of sizes is the
    // test: before the fix several of these wrapped.
    let mut wrapped = Vec::new();
    for step in 0..60 {
        let size = 14.0 + f64::from(step) * 0.37;
        let Some(scene) =
            scene_of(content![place(Top + Right).body(text("bottom plus right").size(pt(size))),])
        else {
            skip();
            return;
        };
        let (first, last) = (word(&scene, "bottom"), word(&scene, "right"));
        if last.min.y > first.max.y {
            wrapped.push(size);
        }
    }
    assert!(wrapped.is_empty(), "the last word fell to a second line at {wrapped:?}pt");
}

// --- lengths in ems ----------------------------------------------------------

/// An `Assets` with one picture in it, a hundred pixels square.
struct OnePicture;

impl Assets for OnePicture {
    fn image(&mut self, _path: &str) -> Option<ResolvedImage> {
        Some(ResolvedImage {
            resource: ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("not zero")),
            pixels: Size::new(Abs::pt(100.0), Abs::pt(100.0)),
            dpi: None,
        })
    }
}

#[test]
fn a_box_as_wide_as_ten_ems_is_ten_ems_wide() {
    // `em(..)` is accepted wherever a relative length is, and for a box's size
    // it was resolved with nothing to resolve it against: the em part fell out
    // and the width came to nought. A box of no width wraps every word onto a
    // line of its own, and says nothing.
    let Some(scene) = scene_of(content![
        boxed().width(em(10.0)).height(em(2.0)).fill(Color::WHITE).body("one two three"),
    ]) else {
        skip();
        return;
    };
    let fill = rules(&scene)[0];
    assert!(close(fill.width(), Abs::pt(10.0 * EM), 0.01), "{fill:?}");
    assert!(close(fill.height(), Abs::pt(2.0 * EM), 0.01), "{fill:?}");
    let (one, three) = (word(&scene, "one"), word(&scene, "three"));
    assert!(three.min.x > one.max.x, "the words are on one line, since they fit");
}

#[test]
fn an_em_is_the_size_in_force_where_the_box_is_written() {
    // Which is what `em`'s own documentation promises: resolved where it is
    // used, so a helper written once is right at every size.
    let Some(scene) = scene_of(content![
        styled().size(pt(50.0)).body(boxed().width(em(2.0)).fill(Color::WHITE).body("x")),
    ]) else {
        skip();
        return;
    };
    assert!(close(rules(&scene)[0].width(), Abs::pt(100.0), 0.01), "{:?}", rules(&scene)[0]);
}

#[test]
fn a_placement_offset_in_ems_moves_the_block() {
    let Some(scene) = scene_of(content![place(Top + Left).at(em(2.0), em(3.0)).body(text("x"))])
    else {
        skip();
        return;
    };
    let Some(plain) = scene_of(content![place(Top + Left).body(text("x"))]) else {
        skip();
        return;
    };
    let (moved, was) = (word(&scene, "x"), word(&plain, "x"));
    assert!(close(moved.min.x - was.min.x, Abs::pt(2.0 * EM), 0.01), "{moved:?} from {was:?}");
    assert!(close(moved.min.y - was.min.y, Abs::pt(3.0 * EM), 0.01), "{moved:?} from {was:?}");
}

#[test]
fn a_figure_and_a_window_take_their_sizes_in_ems_as_well() {
    let Some(out) = laid_out_with(
        content![
            image("picture.png").width(em(5.0)),
            pane("west").width(em(6.0)).height(em(4.0)).body("x"),
        ],
        &mut OnePicture,
    ) else {
        skip();
        return;
    };
    let scene = &out.slides[0];
    let picture = scene
        .nodes()
        .iter()
        .find(|node| matches!(node.kind, NodeKind::Image(_)))
        .expect("the figure was placed");
    assert!(close(scene.world_bounds(picture.id).width(), Abs::pt(5.0 * EM), 0.01));
    let window = scene.get(named(scene, "west")).and_then(|n| n.pane.clone()).expect("a pane");
    assert!(close(window.size.width, Abs::pt(6.0 * EM), 0.01), "{:?}", window.size);
    assert!(close(window.size.height, Abs::pt(4.0 * EM), 0.01), "{:?}", window.size);
}

// --- underlines --------------------------------------------------------------

#[test]
fn an_underlined_run_that_wraps_is_ruled_on_every_line() {
    // The rule was drawn once, after the run, and only if the run had ended on
    // the line it began on. So a run that wrapped was not underlined at all --
    // not its first line, not its last -- with nothing said.
    let Some(scene) = scene_of(content![
        boxed().width(pt(150.0)).body(text("one two three four five six").underline()),
    ]) else {
        skip();
        return;
    };
    let mut lines: Vec<i64> =
        words(&scene).iter().map(|(_, at)| at.max.y.to_pt().round() as i64).collect();
    lines.sort_unstable();
    lines.dedup_by(|a, b| (*a - *b).abs() <= 8);
    assert!(lines.len() >= 2, "the run should have wrapped in a box this narrow: {lines:?}");

    let drawn = rules(&scene);
    assert_eq!(drawn.len(), lines.len(), "one rule for each of {} lines", lines.len());
    // Each rule spans the words of its own line and no more.
    let said = words(&scene);
    for rule in &drawn {
        let on_it: Vec<&Rect> = said
            .iter()
            .map(|(_, at)| at)
            .filter(|at| {
                at.max.y <= rule.max.y + Abs::pt(1.0) && at.max.y > rule.min.y - Abs::pt(EM)
            })
            .collect();
        let from = on_it.iter().map(|at| at.min.x).fold(Abs::INFINITE, Abs::min);
        let to = on_it.iter().map(|at| at.max.x).fold(Abs::ZERO, Abs::max);
        assert!(
            close(rule.min.x, from, 3.0),
            "a rule starts at {:?}, its words at {from:?}",
            rule.min.x
        );
        assert!(close(rule.max.x, to, 3.0), "a rule ends at {:?}, its words at {to:?}", rule.max.x);
    }
}

#[test]
fn an_underlined_word_that_moves_to_the_next_line_takes_its_rule_with_it() {
    // The sharper half of the same thing: the run never straddled a break at
    // all. It simply did not fit after the words before it, started the next
    // line -- and lost its underline for having moved.
    let Some(scene) = scene_of(content![
        boxed().width(pt(150.0)).body(text("see the ") + text("reference").underline()),
    ]) else {
        skip();
        return;
    };
    let (see, reference) = (word(&scene, "see"), word(&scene, "reference"));
    assert!(reference.min.y > see.max.y, "the word should have wrapped in a box this narrow");
    let drawn = rules(&scene);
    assert_eq!(drawn.len(), 1, "one word, one rule: {drawn:?}");
    assert!(close(drawn[0].min.x, reference.min.x, 3.0), "{:?} under {reference:?}", drawn[0]);
    assert!(drawn[0].min.y > see.max.y, "and it is on the word's own line");
}

// --- line breaks written into the words --------------------------------------

#[test]
fn a_newline_in_the_words_is_a_line_break() {
    // A string that runs over two lines of the deck's source holds a newline,
    // and a newline is whitespace no font draws -- so it advanced by nothing,
    // was exempt from the missing-character report for being whitespace, and
    // the last word of one line was set hard against the first of the next:
    // `linesecond`.
    let Some(scene) = scene_of(content![text("first line\nsecond line")]) else {
        skip();
        return;
    };
    let said: Vec<String> = words(&scene).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said, ["first", "line", "second", "line"]);
    let (first, second) = (word(&scene, "first"), word(&scene, "second"));
    assert!(second.min.y > first.max.y, "`second` starts a line of its own");
    assert!(close(second.min.x, first.min.x, 3.0), "at the left, where `first` did");

    // And it is the break a deck would have written by hand.
    let Some(by_hand) = scene_of(content![text("first line") + linebreak() + text("second line")])
    else {
        skip();
        return;
    };
    assert!(close(word(&by_hand, "second").min.y, second.min.y, 0.01));
}

#[test]
fn the_indentation_of_a_continued_line_is_the_sources_and_not_the_slides() {
    // A string continued on the next line of a deck is indented to wherever the
    // code is, and none of that is something the author asked a slide for --
    // the same reading a space at the start of a line already gets.
    let Some(scene) = scene_of(content![text("first\n        second\r\n\tthird")]) else {
        skip();
        return;
    };
    let first = word(&scene, "first");
    for wanted in ["second", "third"] {
        assert!(close(word(&scene, wanted).min.x, first.min.x, 3.0), "`{wanted}` is indented");
    }
}

#[test]
fn a_tab_between_words_is_a_space() {
    // A tab is whitespace too, and went the way the newline did: `a\tb` was
    // `ab`.
    let (Some(tabbed), Some(spaced)) =
        (scene_of(content![text("one\ttwo")]), scene_of(content![text("one two")]))
    else {
        skip();
        return;
    };
    assert!(close(word(&tabbed, "two").min.x, word(&spaced, "two").min.x, 0.01));
}

#[test]
fn a_newline_at_the_very_end_adds_no_empty_line() {
    // A program that writes its value with `println!` ends it with a newline,
    // and a live region that grew a line for it would push whatever is under
    // it down the slide the first time the solver spoke.
    let boxed_height = |words: &str| {
        scene_of(content![boxed().fill(Color::WHITE).body(text(words))])
            .map(|scene| rules(&scene)[0].height())
    };
    let (Some(bare), Some(ended)) = (boxed_height("0.31"), boxed_height("0.31\n")) else {
        skip();
        return;
    };
    assert!(close(bare, ended, 0.01), "{bare:?} without the newline, {ended:?} with it");
}

// --- rotation ----------------------------------------------------------------

/// A white panel of a stated size, placed at a stated corner.
fn panel_at(x: f64, y: f64) -> Content {
    place(Top + Left)
        .at(pt(x), pt(y))
        .body(boxed().width(pt(80.0)).height(pt(40.0)).fill(Color::WHITE).body(content![]))
}

#[test]
fn a_placed_figure_turns_about_its_own_middle() {
    // `rotate` turns content about its centre, and found that centre as half
    // of how far the content *reached* from the corner it was laid out from. A
    // figure placed two hundred points in reaches a long way from that corner,
    // so it was swung about a point in the empty space before it and landed
    // somewhere else on the slide.
    let Some(scene) = scene_of(content![rotate(90.0, panel_at(200.0, 100.0))]) else {
        skip();
        return;
    };
    let turned = rules(&scene)[0];
    let middle = turned.center();
    assert!(close(middle.x, Abs::pt(240.0), 0.5), "turned about {middle:?}");
    assert!(close(middle.y, Abs::pt(120.0), 0.5), "turned about {middle:?}");
    // A quarter turn of an 80 by 40 panel is a 40 by 80 one.
    assert!(close(turned.width(), Abs::pt(40.0), 0.5), "{turned:?}");
    assert!(close(turned.height(), Abs::pt(80.0), 0.5), "{turned:?}");
}

#[test]
fn a_second_turned_placement_is_where_it_was_placed() {
    // A placement is out of the flow, and turning it does not put it back in:
    // the first one must not advance a pen for the second to start from.
    let Some(scene) = scene_of(content![
        rotate(90.0, panel_at(100.0, 100.0)),
        rotate(90.0, panel_at(100.0, 100.0)),
    ]) else {
        skip();
        return;
    };
    let drawn = rules(&scene);
    assert_eq!(drawn.len(), 2);
    assert!(close(drawn[0].min.x, drawn[1].min.x, 0.01), "{:?} and {:?}", drawn[0], drawn[1]);
    assert!(close(drawn[0].min.y, drawn[1].min.y, 0.01), "{:?} and {:?}", drawn[0], drawn[1]);
}

// --- what a diagnostic says --------------------------------------------------

/// Every diagnostic, as its message and the helps under it.
fn said(content: Content) -> Option<Vec<(String, String)>> {
    Some(
        laid_out(content)?
            .diagnostics
            .items()
            .iter()
            .map(|d| (d.message.clone(), d.helps.join(" ")))
            .collect(),
    )
}

#[test]
fn a_name_that_starts_with_a_digit_is_told_that_is_why() {
    // `2nd-map` is made of exactly the characters the help listed as allowed,
    // so the help described a rule the name already kept. The rule it broke is
    // the other one.
    let Some(said) = said(content![tag("2nd-map", "x")]) else {
        skip();
        return;
    };
    let (_, help) =
        said.iter().find(|(m, _)| m.contains("`2nd-map`")).expect("the name was complained about");
    assert!(help.contains("starts with a letter or underscore"), "{help}");
}

#[test]
fn a_window_with_an_unusable_name_is_called_a_window() {
    // It read "is not a usable namepane ", which is two words run together and
    // a trailing space.
    let Some(said) = said(content![pane("no good").width(pt(100.0)).height(pt(100.0)).body("x")])
    else {
        skip();
        return;
    };
    assert!(said.iter().any(|(m, _)| m == "`no good` is not a usable name for a pane"), "{said:?}");
}

#[test]
fn a_size_that_is_not_a_number_is_not_called_negative() {
    // "cannot be negative ... it came to NaNin" sends an author looking for a
    // minus sign that is not there.
    let Some(said) = said(content![image("nothing.png").width(pt(f64::NAN))]) else {
        skip();
        return;
    };
    assert!(
        said.iter().any(|(m, _)| m == "`nothing.png`'s width must be a finite length"),
        "{said:?}"
    );
    assert!(!said.iter().any(|(m, _)| m.contains("negative")), "{said:?}");
}

#[test]
fn a_video_that_will_not_open_is_told_it_may_be_a_file() {
    // The help predates a compressed file being playable at all, and told
    // somebody whose `.mp4` would not open that a video is a directory.
    let Some(said) = said(content![video("talk.mp4")]) else {
        skip();
        return;
    };
    let (_, help) = said
        .iter()
        .find(|(m, _)| m.contains("`talk.mp4`"))
        .expect("the video was complained about");
    assert!(help.contains("directory") && help.contains("file"), "{help}");
}

// --- one baseline ------------------------------------------------------------

#[test]
fn words_of_different_sizes_share_a_baseline() {
    // They shared a *top*: the small ones hung from the height of the large
    // one's capitals. And both ways round, since the line learns how large its
    // largest is only after the first of them is drawn.
    for sizes in [[20.0, 60.0, 20.0], [60.0, 20.0, 30.0]] {
        let run = |word: &str, n: usize| text(word).size(pt(sizes[n]));
        let Some(scene) =
            scene_of(content![place(Top + Left).at(pt(40.0), pt(40.0)).body(
                run("HA", 0) + text(" ") + run("HB", 1) + text(" ") + tag("t", run("HE", 2))
            ),])
        else {
            skip();
            return;
        };
        let bottom = |w: &str| word(&scene, w).max.y;
        assert!(close(bottom("HA"), bottom("HB"), 0.01), "{sizes:?}");
        assert!(close(bottom("HA"), bottom("HE"), 0.01), "{sizes:?}, and the one with a name");
    }
}

#[test]
fn one_large_word_opens_up_its_own_line_and_no_other() {
    let lines = |first: f64| {
        let body = text("HA").size(pt(first))
            + text(" HB").size(pt(20.0))
            + linebreak()
            + text("HC HD HE HF").size(pt(20.0));
        scene_of(content![place(Top + Left).body(boxed().width(pt(80.0)).body(body))])
    };
    let (Some(plain), Some(large)) = (lines(20.0), lines(40.0)) else {
        skip();
        return;
    };
    let gap = |scene: &Scene| word(scene, "HF").max.y - word(scene, "HC").max.y;
    assert!(gap(&plain) > Abs::pt(5.0), "the second paragraph wraps");
    assert!(close(gap(&plain), gap(&large), 0.01), "{} against {}", gap(&large), gap(&plain));
}

// --- numbers that are not ----------------------------------------------------

#[test]
fn a_number_that_is_not_one_is_reported_and_its_content_is_still_drawn() {
    let bad: Vec<(&str, Content)> = vec![
        ("place", place(Top + Left).at(pt(f64::NAN), pt(0.0)).body(text("HA"))),
        ("place", place(Top + Left).at(pt(0.0), pt(f64::INFINITY)).body(text("HA"))),
        ("rotation", rotate(f64::NAN, text("HA"))),
        ("opacity", opacity(f64::NAN, text("HA"))),
        ("opacity", opacity(f64::NAN, place(Top + Left).body(text("HA")))),
        ("width", boxed().width(pt(f64::NAN)).body(text("HA"))),
    ];
    for (named, content) in bad {
        let Some(out) = laid_out(content) else {
            skip();
            return;
        };
        let said: Vec<_> = out.diagnostics.items().iter().map(|d| d.message.clone()).collect();
        assert_eq!(said.len(), 1, "{named}, said once: {said:?}");
        assert!(said[0].contains(named) && !said[0].contains("negative"), "{said:?}");
        let at = word(&out.slides[0], "HA");
        assert!(at.min.x.is_finite() && at.max.y.is_finite(), "{named}: {at:?}");
    }
}
