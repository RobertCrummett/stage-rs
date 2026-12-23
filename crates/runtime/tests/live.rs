//! Live regions: an external value replacing part of a slide.
//!
//! §24's requirement is specific and easy to satisfy in the wrong way: an
//! update must change *its own object* and nothing else. A design that re-laid
//! out the slide would pass every test that only checked the new value was
//! visible, so the tests here check what did **not** move as carefully as what
//! did.

use std::path::{Path, PathBuf};

use stage_core::{Abs, Color, Transform};
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_live::Value;
use stage_render::{Canvas, scene_render};
use stage_runtime::deck::{Compiled, FontRequest};
use stage_runtime::{Program, Session};

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets")
}

fn request() -> FontRequest {
    FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    }
}

fn page() -> Page {
    Page {
        fill: Some(Color::BLACK),
        text: TextStyle {
            fill: Some(Color::WHITE),
            size: Some(Abs::pt(60.0)),
            ..TextStyle::default()
        },
        ..Page::default()
    }
}

fn compile(content: impl IntoContent) -> Compiled {
    Compiled::compile_content(&content.into_content(), page(), &assets(), &request())
}

/// A slide with a fixed label beside a live readout.
fn deck() -> Compiled {
    compile(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body("Misfit"),
        place(Top + Left)
            .at(inches(1.0), inches(3.0))
            .body(live("misfit", text("—")).decimals(2).suffix(" ppm")),
        place(Top + Left).at(inches(1.0), inches(5.0)).body("Iterations"),
    ])
}

fn render(compiled: &Compiled) -> Canvas {
    let scale = 640.0 / compiled.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = compiled.slide(0) {
        scene_render::render(
            scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &compiled.textures,
        );
    }
    canvas
}

/// The inked pixels in a band of rows, so one part of a slide can be compared
/// while another changes.
fn band(canvas: &Canvas, from: u32, to: u32) -> Vec<(u32, u32)> {
    (from..to.min(canvas.height()))
        .flat_map(|y| (0..canvas.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| canvas.pixel(x, y).to_rgba8()[0] > 40)
        .collect()
}

#[test]
fn a_deck_offers_the_names_it_declared() {
    // §23's inventory. A client is told what it may update, so a typo is a
    // diagnostic rather than values sent into nothing for a whole talk.
    let compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    assert_eq!(compiled.live_targets(), ["misfit"]);
    assert_eq!(compiled.live_slide("misfit"), Some(0));
    assert_eq!(compiled.live_slide("nothing"), None);
}

#[test]
fn a_number_is_written_the_way_the_deck_asked_for() {
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let before = render(&compiled);
    assert!(compiled.set_live("misfit", &Value::Scalar(2.3149)).expect("a live region"));
    let after = render(&compiled);
    assert_ne!(band(&before, 100, 200), band(&after, 100, 200), "the readout changed");
}

#[test]
fn an_update_leaves_the_rest_of_the_slide_exactly_where_it_was() {
    // §24, stated as a picture: the label above the readout and the one below
    // it must not move by a pixel. A design that re-laid out the slide would
    // pass a test that only checked the new value was visible.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let before = render(&compiled);
    compiled
        .set_live("misfit", &Value::Text("something much longer than a dash".into()))
        .expect("ok");
    let after = render(&compiled);

    // The readout sits at 3 inches down a 9-inch page rendered 360 tall: rows
    // 120 to 160. Everything outside that band belongs to the fixed labels.
    assert_eq!(band(&before, 0, 110), band(&after, 0, 110), "the label above moved");
    assert_eq!(band(&before, 175, 360), band(&after, 175, 360), "the label below moved");
    assert_ne!(band(&before, 110, 175), band(&after, 110, 175), "the readout did not change");
}

#[test]
fn a_region_keeps_its_identity_across_updates() {
    // The name is what a camera frames and a state hides, so it has to survive
    // the region's contents being replaced — which is not free, since the old
    // contents are removed from the scene outright.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let name = stage_core::Name::new("misfit").expect("a valid name");
    let before = compiled.slide(0).and_then(|s| s.find(&name));
    assert!(before.is_some());

    for n in 0..20 {
        compiled.set_live("misfit", &Value::Scalar(f64::from(n))).expect("ok");
    }
    assert_eq!(compiled.slide(0).and_then(|s| s.find(&name)), before, "the region is the same one");
}

#[test]
fn many_updates_do_not_grow_the_scene() {
    // A talk that updates a readout ten times a second for an hour is
    // thirty-six thousand replacements. The nodes have to come back.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    compiled.set_live("misfit", &Value::Scalar(0.0)).expect("ok");
    let settled = compiled.slide(0).map(|s| s.nodes().len()).unwrap_or_default();

    for n in 0..200 {
        compiled.set_live("misfit", &Value::Scalar(f64::from(n) * 1.5)).expect("ok");
    }
    let after = compiled.slide(0).map(|s| s.nodes().len()).unwrap_or_default();
    assert!(
        after <= settled + 8,
        "the scene grew from {settled} to {after} nodes over two hundred updates"
    );
}

#[test]
fn a_name_the_deck_does_not_have_is_reported() {
    // §17 and §34. A region renamed in the deck and not in the solver is the
    // failure stable identity exists to catch.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let error = compiled.set_live("mifsit", &Value::Scalar(1.0)).expect_err("a diagnosis");
    assert!(error.contains("mifsit"), "{error}");
    assert!(error.contains("misfit"), "and it should say what the deck does offer: {error}");
}

#[test]
fn a_value_a_region_cannot_hold_is_reported_rather_than_ignored() {
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let error = compiled
        .set_live("misfit", &Value::Image { width: 1, height: 1, rgba: vec![0; 4] })
        .expect_err("a diagnosis");
    assert!(error.contains("no figure"), "{error}");
}

#[test]
fn a_figures_pixels_can_be_replaced_without_laying_anything_out() {
    // §24's cheap path taken to its limit: the node already knows how large it
    // is drawn, so nothing is measured and nothing else is touched.
    let mut compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(live("model", image("mars.jpg").width(inches(6.0)),)),
    ]);
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let before = render(&compiled);

    // A solid red frame, which nothing in the deck looks like.
    let pixels: Vec<u8> = std::iter::repeat_n([255u8, 0, 0, 255], 64 * 64).flatten().collect();
    assert!(
        compiled
            .set_live("model", &Value::Image { width: 64, height: 64, rgba: pixels })
            .expect("a live region")
    );

    let after = render(&compiled);
    let red = |c: &Canvas| {
        c.pixels()
            .iter()
            .filter(|p| {
                let [r, g, b, _] = p.to_rgba8();
                r > 200 && g < 60 && b < 60
            })
            .count()
    };
    assert!(red(&after) > red(&before) + 1000, "the figure should now be red");
}

#[test]
fn an_update_is_fast_enough_to_do_between_frames() {
    // §52 asks for update latency to be benchmarked. Measured rather than
    // asserted tightly: the numbers are printed under `--nocapture`, and the
    // bounds are loose enough to survive a busy machine while still catching
    // the kind of regression that matters — rebuilding a whole slide, or
    // re-reading a font from disk on every value.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }

    // Warm: the first update parses the fonts, and every one after it does too,
    // which is the cost being measured.
    compiled.set_live("misfit", &Value::Scalar(0.0)).expect("ok");

    let runs = 200;
    let start = std::time::Instant::now();
    for n in 0..runs {
        compiled.set_live("misfit", &Value::Scalar(f64::from(n))).expect("ok");
    }
    let each = start.elapsed() / runs;
    println!("a scalar update takes {:?}", each);
    assert!(
        each < std::time::Duration::from_millis(4),
        "a text update took {each:?}, which is most of a frame at 60 Hz"
    );

    // The other path: pixels straight into a texture, nothing measured.
    let mut figure = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(live("model", image("mars.jpg").width(inches(6.0)),)),
    ]);
    let pixels: Vec<u8> = std::iter::repeat_n([9u8, 9, 9, 255], 256 * 256).flatten().collect();
    figure
        .set_live("model", &Value::Image { width: 256, height: 256, rgba: pixels.clone() })
        .expect("ok");

    let runs = 50;
    let start = std::time::Instant::now();
    for _ in 0..runs {
        figure
            .set_live("model", &Value::Image { width: 256, height: 256, rgba: pixels.clone() })
            .expect("ok");
    }
    let each = start.elapsed() / runs;
    println!("a 256x256 image update takes {:?}", each);
    assert!(
        each < std::time::Duration::from_millis(16),
        "an image update took {each:?}, which is a whole frame at 60 Hz"
    );
}

// --- through a real process (§23, §53) ---------------------------------------

/// A Python interpreter, or `None` if there is not one.
fn python() -> Option<&'static str> {
    for candidate in ["python", "python3", "py"] {
        let ok = std::process::Command::new(candidate)
            .arg("-c")
            .arg("pass")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

/// Writes a solver that imports the shipped client module, and returns a
/// program that runs it.
fn solver(python: &str, name: &str, lines: &[&str]) -> Program {
    let client = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/live");
    let mut source = String::from("import sys\n");
    source.push_str(&format!("sys.path.insert(0, {:?})\n", client.display().to_string()));
    source.push_str("import stage_live as live\n");
    for line in lines {
        source.push_str(line);
        source.push('\n');
    }

    let path = std::env::temp_dir().join(format!("stage-session-{name}.py"));
    std::fs::write(&path, source).expect("a temporary script");
    Program::new(python)
        .arg(path.to_string_lossy().into_owned())
        .restart(stage_runtime::Restart::NEVER)
}

/// Runs a session until a live update lands, or gives up.
fn until_updated(session: &mut Session) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        if session.poll_programs() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

fn draw(session: &Session) -> Canvas {
    let scale = 640.0 / session.deck.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = session.deck.slide(0) {
        scene_render::render(
            scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    canvas
}

#[test]
fn an_external_program_changes_what_is_on_screen() {
    // The whole of §23, end to end: a program in another language, in another
    // process, changing a slide while it is up — and the rest of the slide not
    // moving while it does.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }

    let mut session = Session::new(deck());
    let before = draw(&session);

    session.attach(solver(
        python,
        "live",
        &[
            "targets = live.wait_for_hello()",
            "assert targets == ['misfit'], targets",
            "live.log('solving')",
            "live.scalar('misfit', 2.3149)",
        ],
    ));
    assert_eq!(session.programs(), 1);

    assert!(until_updated(&mut session), "nothing arrived: {:?}", session.take_notes());

    let notes = session.take_notes();
    assert!(notes.iter().any(|n| n == "solving"), "the log should reach the presenter: {notes:?}");

    let after = draw(&session);
    assert_ne!(band(&before, 110, 175), band(&after, 110, 175), "the readout should have changed");
    assert_eq!(band(&before, 0, 110), band(&after, 0, 110), "and nothing else should have");

    session.detach(std::time::Duration::from_millis(500));
    assert_eq!(session.programs(), 0);
}

#[test]
fn a_solver_that_names_a_region_the_deck_lacks_is_reported() {
    // §17 and §34, over the wire this time. A renamed region is the failure
    // stable identity exists to catch, and it has to reach the presenter.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }

    let mut session = Session::new(deck());
    session.attach(solver(
        python,
        "wrong-name",
        &["live.wait_for_hello()", "live.scalar('mifsit', 1.0)"],
    ));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut notes: Vec<String> = Vec::new();
    while std::time::Instant::now() < deadline
        && !notes.iter().any(|n: &String| n.contains("mifsit"))
    {
        session.poll_programs();
        notes.extend(session.take_notes());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        notes.iter().any(|n| n.contains("mifsit") && n.contains("misfit")),
        "the mistake and the alternative should both be named: {notes:?}"
    );
}

// --- a live curve (§52, §54) -------------------------------------------------

/// A slide holding a plot whose axes are fixed and whose data is not.
fn plotted() -> Compiled {
    compile(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body("Convergence"),
        place(Top + Left).at(inches(1.0), inches(2.5)).body(live(
            "residual",
            plot()
                .size(inches(8.0), inches(4.0))
                .x_label("iteration")
                .y_label("misfit")
                .x_range(0.0, 20.0)
                .y_range(0.0, 1.0)
                .grid()
                .legend()
                .series(curve("residual", &[]).colour(Color::RED)),
        )),
    ])
}

/// How much red there is, which is the curve.
fn curve_ink(compiled: &Compiled) -> usize {
    let canvas = render(compiled);
    canvas
        .pixels()
        .iter()
        .filter(|c| {
            let [r, g, b, _] = c.to_rgba8();
            r > 120 && g < 90 && b < 90
        })
        .count()
}

#[test]
fn a_curve_grows_as_points_arrive() {
    // §52's live curve. The axes are the deck's and the data is the solver's,
    // which is the division the whole design rests on.
    let mut compiled = plotted();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    // Not zero: this plot asks for a key, and its sample is drawn from the
    // moment the deck declares the series, which is deliberate — a key that
    // appeared only once data arrived would pop in mid-talk. What is not drawn
    // is any curve.
    let empty = curve_ink(&compiled);
    assert!(empty > 0, "the key's sample is there before the data is");
    assert!(empty < 60, "only the key's sample: {empty} pixels");

    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut previous = empty;
    for n in 0..6 {
        points.push([f64::from(n), 1.0 / (1.0 + f64::from(n))]);
        assert!(compiled.set_live("residual", &Value::Series(points.clone())).expect("ok"));
        let now = curve_ink(&compiled);
        if n == 0 {
            // One point is not a line. A series with no marker draws nothing
            // until it has two, which is what a line means; a deck that wants
            // the first reading visible asks for a marker.
            assert_eq!(now, previous, "one point is not a line");
        } else {
            assert!(now > previous, "the curve should have grown: {previous} then {now}");
        }
        previous = now;
    }
}

#[test]
fn a_stated_range_keeps_the_axes_still_while_the_curve_grows() {
    // The difference between watching a solver converge and watching a plot
    // rescale. With the range left to the data, every new point moves the axis
    // and the curve appears not to move at all.
    let mut compiled = plotted();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    compiled.set_live("residual", &Value::Series(vec![[0.0, 1.0], [1.0, 0.5]])).expect("ok");
    let axes_before = render(&compiled);

    compiled
        .set_live(
            "residual",
            &Value::Series((0..20).map(|n| [f64::from(n), 1.0 / (1.0 + f64::from(n))]).collect()),
        )
        .expect("ok");
    let axes_after = render(&compiled);

    // The axis furniture lives in the left and bottom margins; the curve does
    // not reach there. If the ticks had been relabelled, this band would move.
    assert_eq!(
        band(&axes_before, 330, 360),
        band(&axes_after, 330, 360),
        "the x axis and its labels should not have moved"
    );
}

#[test]
fn the_deck_keeps_the_colour_and_the_legend_across_an_update() {
    // The placeholder is a template: the solver sends numbers, not a plot. A
    // design that rebuilt the plot from the value would lose the colour, the
    // name and the axes with it.
    let mut compiled = plotted();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    compiled.set_live("residual", &Value::Series(vec![[0.0, 1.0], [10.0, 0.2]])).expect("ok");
    assert!(curve_ink(&compiled) > 50, "the curve should be red, as the deck asked");
}

#[test]
fn a_series_sent_to_a_region_holding_text_is_reported() {
    // §34. The mistake is easy to make from a solver, and the region silently
    // not changing is the worst possible answer.
    let mut compiled = deck();
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let error =
        compiled.set_live("misfit", &Value::Series(vec![[0.0, 0.0]])).expect_err("a diagnosis");
    assert!(error.contains("plot"), "{error}");
}

// --- a step that names something inside a live region (§17, §24) --------------

/// A slide whose live region contains a tagged label the steps address.
///
/// The combination is ordinary: a readout the deck wants to reveal, or dim, or
/// frame the camera on, is a tag inside the thing an external program writes.
fn tagged_inside_live() -> Compiled {
    Compiled::compile_slides(
        &[slide(content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body("Misfit"),
            place(Top + Left)
                .at(inches(1.0), inches(3.0))
                .body(live("misfit", tag("label", text("—")))),
        ])
        .step(show("label"))],
        page(),
        &assets(),
        &request(),
    )
}

#[test]
fn a_step_inside_a_live_region_still_works_after_an_update() {
    // Laying a live region out again replaces every node under it, and a
    // `NodeId` is a handle into one scene: the ids a state was resolved to are
    // freed, and every property the state writes afterwards is discarded in
    // silence. So the first value a solver sent broke the slide's steps, and
    // nothing anywhere said so -- the step simply stopped doing anything.
    let mut compiled = tagged_inside_live();
    if compiled.is_empty() || compiled.live_targets().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let label = stage_core::Name::new("label").expect("a name");

    // The value arrives first, which is the order that used to break it.
    assert!(compiled.set_live("misfit", &Value::Text("2.31 ppm".into())).expect("a live region"));

    let mut session = Session::new(compiled);
    assert_eq!(session.states(), 2, "the slide has one step");
    let hidden = session
        .deck
        .slide(0)
        .and_then(|scene| scene.find(&label))
        .and_then(|id| session.deck.slide(0).and_then(|scene| scene.get(id)))
        .map(|node| node.visible);
    assert_eq!(hidden, Some(false), "a step that shows it means it starts hidden");

    session.act(&stage_runtime::Action::Advance);
    for _ in 0..200 {
        if !session.tick(std::time::Duration::from_millis(16)) {
            break;
        }
    }
    let scene = session.deck.slide(0).expect("a slide");
    let id = scene.find(&label).expect("the label is still on the slide");
    let node = scene.get(id).expect("the label node");
    assert!(node.visible, "the step could not reach the label after the update");
    assert!(node.opacity > 0.9, "and it is drawn: {}", node.opacity);
}

/// Whether the tagged label is drawn, and how strongly.
fn label_in(session: &Session) -> (bool, f32) {
    let label = stage_core::Name::new("label").expect("a name");
    let scene = session.deck.slide(0).expect("a slide");
    let node = scene.find(&label).and_then(|id| scene.get(id)).expect("the label");
    (node.visible, node.opacity)
}

#[test]
fn an_update_does_not_reveal_what_the_state_showing_is_hiding() {
    // The other order, and the one a talk is actually in: the slide is up, the
    // label is waiting for its step, and *then* the solver sends a value. A
    // relayout builds new nodes and new nodes are as layout makes them --
    // shown -- so the first value revealed the label, and it stayed revealed.
    // The reveal a presenter had rehearsed was spent by the solver.
    let compiled = tagged_inside_live();
    if compiled.is_empty() || compiled.live_targets().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    assert!(!label_in(&session).0, "hidden until its step");

    assert!(session.update_live("misfit", &Value::Text("2.31 ppm".into())).expect("a region"));
    assert!(!label_in(&session).0, "and still hidden with a value in it");

    // A value that went to the deck directly is caught up with on the next
    // tick, before anything is drawn from it.
    assert!(session.deck.set_live("misfit", &Value::Text("2.28 ppm".into())).expect("a region"));
    session.tick(std::time::Duration::from_millis(16));
    assert!(!label_in(&session).0, "however the value arrived");

    // Shown by its step, it stays shown through the values after it -- and
    // arrives without fading up again on each one.
    session.act(&stage_runtime::Action::Advance);
    for _ in 0..200 {
        if !session.tick(std::time::Duration::from_millis(16)) {
            break;
        }
    }
    assert!(session.update_live("misfit", &Value::Text("2.11 ppm".into())).expect("a region"));
    assert_eq!(label_in(&session), (true, 1.0), "the state showing is the one that holds");
}

#[test]
fn a_dim_inside_a_live_region_survives_the_values_sent_to_it() {
    // Hidden is one property a state holds; this is another. The readout
    // dimmed by a step came back at full strength with every value.
    let mut compiled = Compiled::compile_slides(
        &[slide(content![
            place(Top + Left)
                .at(inches(1.0), inches(3.0))
                .body(live("misfit", tag("label", text("—")))),
        ])
        .step(dim("label", 0.25))],
        page(),
        &assets(),
        &request(),
    );
    if compiled.is_empty() || compiled.live_targets().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    compiled.finish_loading();
    let mut session = Session::new(compiled);
    session.act(&stage_runtime::Action::Advance);
    for _ in 0..200 {
        if !session.tick(std::time::Duration::from_millis(16)) {
            break;
        }
    }
    assert_eq!(label_in(&session), (true, 0.25));
    assert!(session.update_live("misfit", &Value::Text("2.31 ppm".into())).expect("a region"));
    assert_eq!(label_in(&session), (true, 0.25), "still dimmed, with the new value in it");
}

#[test]
fn repeating_the_same_complaint_does_not_grow_the_diagnostics() {
    // `set_live` runs on every value an external program sends -- thousands of
    // times in a talk -- and each one lays its region out again and can complain
    // about the same thing every time. Accumulating those is a leak with a
    // diagnostic attached: the list grows without bound, and so does the `D`
    // overlay that shows it.
    //
    // The complaint here is a tag inside the live template whose name no deck
    // could have given it, which layout reports on every pass. Any repeating
    // warning would do; this one needs no missing font and no corrupt figure, so
    // the test says the same thing on every machine.
    let mut compiled = compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(3.0))
            .body(live("misfit", tag("not a usable name", text("-")))),
    ]);
    if compiled.is_empty() || compiled.live_targets().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let said = |deck: &Compiled| {
        deck.diagnostics.items().iter().filter(|d| d.message.contains("usable name")).count()
    };
    assert_eq!(said(&compiled), 1, "the warning this test is about was not raised");

    let before = compiled.diagnostics.len();
    for n in 0..500 {
        compiled.set_live("misfit", &Value::Scalar(f64::from(n))).expect("ok");
    }
    assert_eq!(said(&compiled), 1, "the same complaint was kept five hundred times");
    let after = compiled.diagnostics.len();
    assert!(
        after <= before + 2,
        "five hundred updates added {} diagnostics",
        after.saturating_sub(before)
    );
}

#[test]
fn what_a_program_says_reaches_the_developer_overlay() {
    // §58 promises the diagnostics themselves rather than a count of them, and
    // for a live program it was a count: the overlay showed a status, a number
    // of messages and a time, while what the program actually *said* went to
    // standard output -- which during a talk is behind the window. A solver that
    // has been reporting the same failure for two minutes looked exactly like
    // one that is thinking.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }

    let mut session = Session::new(deck());
    session.attach(solver(
        python,
        "says-so",
        &["live.wait_for_hello()", "live.failed('the matrix is singular')"],
    ));

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline
        && !session.said_by(0).iter().any(|said| said.contains("singular"))
    {
        session.poll_programs();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        session.said_by(0).iter().any(|said| said.contains("singular")),
        "the failure never reached the overlay: {:?}",
        session.said_by(0)
    );

    // And on the slide, which is the other half: a program saying it has failed
    // is the one thing here a presenter has to know now.
    assert!(
        session.announcement().is_some_and(|said| said.contains("singular")),
        "it should be said on the slide too: {:?}",
        session.announcement()
    );

    // In the report the `D` overlay draws, under that program's own line.
    let lines = stage_runtime::debug::report(
        &session,
        Some(60.0),
        Some(0.016),
        stage_runtime::debug::Backend {
            name: "software",
            device: None,
            declined: 0,
            failed_bands: 0,
            uploaded: None,
        },
    );
    assert!(
        lines.iter().any(|line| line.contains("singular")),
        "the overlay does not show it: {lines:#?}"
    );

    session.detach(std::time::Duration::from_millis(500));
}

/// A map on a plane, inside a live region: the shape of a program that answers
/// a question about where the presenter is pointing by repainting the map.
fn pointing_deck() -> Compiled {
    compile(content![place(Top + Left).at(inches(1.0), inches(1.0)).body(live(
        "map",
        image("terrain.png").width(inches(6.0)).plane("ground", extent(100.0, 200.0, 106.0, 203.0)),
    )),])
}

/// A program that says every pointer message it is sent.
fn reporter(python: &str, name: &str, follows: bool) -> Program {
    let program = solver(
        python,
        name,
        &[
            "live.wait_for_hello()",
            "live.log('ready')",
            "while True:",
            "    message = live.read_message()",
            "    if message is None or message[0] == 'shutdown':",
            "        break",
            "    if message[0] == 'pointer':",
            "        _, plane, at, held = message",
            "        if at is not None:",
            "            live.image('map', 2, 2, bytes([200, 30, 30, 255] * 4))",
            "        live.log('off' if at is None else f'{plane} {at[0]:.2f} {at[1]:.2f}' + (' held' if held else ''))",
            "    if message[0] == 'wheel':",
            "        _, plane, at, notches = message",
            "        live.log(f'wheel {plane} {at[0]:.2f} {at[1]:.2f} {notches:+.1f}')",
        ],
    );
    if follows { program.follows_pointer() } else { program }
}

/// Polls until the last thing the program said is `line`, or a few seconds pass;
/// what it said.
fn until_said(session: &mut Session, line: &str) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline && session.said_by(0).last() != Some(&line) {
        session.poll_programs();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    session.said_by(0).into_iter().map(String::from).collect()
}

fn pointer_at(x: f64, y: f64) -> stage_runtime::Action {
    stage_runtime::Action::Pointer(stage_core::Point::new(Abs::inches(x), Abs::inches(y)))
}

#[test]
fn a_program_that_follows_the_pointer_is_told_where_it_is_on_the_plane() {
    // The figure is 6 x 3 inches at (1, 1) for ground 100..106 by 200..203, so
    // an inch is a unit and the north edge is the top: (4, 2) on the page is
    // (103, 202) on the plane. Then off the figure, which is said once. (Before
    // the pointer has been anywhere it is off every plane, and the program is
    // told that first.)
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if pointing_deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(pointing_deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "pointer", true));
    until_said(&mut session, "ready");
    let before = draw(&session);

    session.act(&pointer_at(4.0, 2.0));
    let said = until_said(&mut session, "ground 103.00 202.00");
    assert_eq!(said.last().map(String::as_str), Some("ground 103.00 202.00"), "{said:?}");
    // and its answer, sent before it said so -- a new picture for the map it was
    // asked about -- is on the slide
    assert_ne!(
        band(&before, 0, 360),
        band(&draw(&session), 0, 360),
        "the repainted map never arrived"
    );

    session.act(&pointer_at(12.0, 6.0));
    let said = until_said(&mut session, "off");
    assert_eq!(said.last().map(String::as_str), Some("off"), "{said:?}");

    // Told when the answer changes, not once a frame: polling again with the
    // pointer still says nothing new.
    let before = session.said_by(0).len();
    for _ in 0..20 {
        session.poll_programs();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(session.said_by(0).len(), before, "{:?}", session.said_by(0));
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_program_that_did_not_ask_is_not_told_where_the_pointer_is() {
    // Opt-in: a version-1 client blocked on its input for a shutdown must not be
    // woken by the mouse.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if pointing_deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(pointing_deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "no-pointer", false));
    until_said(&mut session, "ready");
    session.act(&pointer_at(4.0, 2.0));
    let said = until_said(&mut session, "ground 103.00 202.00");
    assert!(
        !said.iter().any(|s| s.starts_with("ground")),
        "a program that did not ask was told: {said:?}"
    );
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_figure_a_step_has_not_revealed_is_not_under_the_pointer() {
    // Two maps in one place, each on a plane of its own, the second revealed by a step: before the
    // step the program is told about the first, after it about the second.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    let stacked = || {
        Compiled::compile_slides(
            &[slide(content![
                place(Top + Left).at(inches(1.0), inches(1.0)).body(
                    image("terrain.png")
                        .width(inches(6.0))
                        .plane("first", extent(100.0, 200.0, 106.0, 203.0)),
                ),
                place(Top + Left).at(inches(1.0), inches(1.0)).body(tag(
                    "later",
                    image("terrain.png")
                        .width(inches(6.0))
                        .plane("second", extent(100.0, 200.0, 106.0, 203.0)),
                )),
            ])
            .step(show("later"))],
            page(),
            &assets(),
            &request(),
        )
    };
    if stacked().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(stacked());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "stacked", true));
    until_said(&mut session, "ready");
    session.act(&pointer_at(4.0, 2.0));
    let said = until_said(&mut session, "first 103.00 202.00");
    assert_eq!(said.last().map(String::as_str), Some("first 103.00 202.00"), "{said:?}");
    session.act(&stage_runtime::Action::Advance);
    for _ in 0..60 {
        session.tick(std::time::Duration::from_millis(16));
    }
    let said = until_said(&mut session, "second 103.00 202.00");
    assert_eq!(said.last().map(String::as_str), Some("second 103.00 202.00"), "{said:?}");
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_drag_on_a_claimed_plane_is_the_programs_and_the_slide_stays_still() {
    // Pressing on the map and dragging right half an inch: the program is told the hand's place,
    // held, and the camera has not moved. Then the button comes up (the next plain movement) and it
    // is told the place without the hold.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if pointing_deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(pointing_deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "grab", true).grabs("ground"));
    until_said(&mut session, "ready");
    session.act(&pointer_at(4.0, 2.0));
    until_said(&mut session, "ground 103.00 202.00");
    let camera = format!("{:?}", session.camera());
    session.act(&stage_runtime::Action::PanBy {
        dx: Abs::inches(-0.5),
        dy: Abs::ZERO,
        at: Some(stage_core::Point::new(Abs::inches(4.5), Abs::inches(2.0))),
    });
    let said = until_said(&mut session, "ground 103.50 202.00 held");
    assert_eq!(said.last().map(String::as_str), Some("ground 103.50 202.00 held"), "{said:?}");
    assert_eq!(format!("{:?}", session.camera()), camera, "the slide moved under a claimed drag");
    session.act(&pointer_at(4.5, 2.0));
    let said = until_said(&mut session, "ground 103.50 202.00");
    assert_eq!(said.last().map(String::as_str), Some("ground 103.50 202.00"), "{said:?}");
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_click_on_a_claimed_plane_is_told_as_a_press_and_a_release() {
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if pointing_deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(pointing_deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "click", true).grabs("ground"));
    until_said(&mut session, "ready");
    session.act(&pointer_at(4.0, 2.0));
    until_said(&mut session, "ground 103.00 202.00");
    session.act(&stage_runtime::Action::Activate(stage_core::Point::new(
        Abs::inches(4.0),
        Abs::inches(2.0),
    )));
    // the press, then the release on the next poll
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let pressed = |s: &Session| s.said_by(0).contains(&"ground 103.00 202.00 held");
    while std::time::Instant::now() < deadline
        && !(pressed(&session) && session.said_by(0).last() == Some(&"ground 103.00 202.00"))
    {
        session.poll_programs();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let said: Vec<String> = session.said_by(0).into_iter().map(String::from).collect();
    let n = said.len();
    assert!(
        n >= 2
            && said[n - 2] == "ground 103.00 202.00 held"
            && said[n - 1] == "ground 103.00 202.00",
        "{said:?}"
    );
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn shift_wheel_over_a_plane_a_program_claimed_is_told_to_it() {
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    if pointing_deck().is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(pointing_deck());
    session.set_viewport(stage_core::Size::new(Abs::inches(16.0), Abs::inches(9.0)));
    session.attach(reporter(python, "wheel", true).wheels("ground"));
    until_said(&mut session, "ready");
    let at = stage_core::Point::new(Abs::inches(4.0), Abs::inches(2.0));
    session.act(&stage_runtime::Action::BlendBy { notches: -2.0, at });
    let said = until_said(&mut session, "wheel ground 103.00 202.00 -2.0");
    assert_eq!(
        said.last().map(String::as_str),
        Some("wheel ground 103.00 202.00 -2.0"),
        "{said:?}"
    );
    // off the figure, nothing: there is no plane there to tell
    session.act(&stage_runtime::Action::BlendBy {
        notches: 1.0,
        at: stage_core::Point::new(Abs::inches(12.0), Abs::inches(8.0)),
    });
    for _ in 0..40 {
        session.poll_programs();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!session.said_by(0).iter().any(|l| l.contains("+1.0")), "{:?}", session.said_by(0));
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_plot_laid_out_again_by_a_live_series_keeps_its_pictures() {
    // A live series lays its region out again. The plot's picture must come
    // back as the deck's handle for that file -- not as whichever figure the
    // deck registered first, which is what a registry of its own made of it.
    let mut compiled = compile(content![
        place(Top + Left).at(inches(0.5), inches(0.5)).body(image("mars.jpg").width(inches(2.0))),
        place(Top + Left).at(inches(4.0), inches(1.0)).body(live(
            "map",
            plot()
                .size(inches(6.0), inches(4.0))
                .x_range(0.0, 10.0)
                .y_range(0.0, 10.0)
                .series(line(&[[1.0, 1.0], [2.0, 2.0]]))
                .image("terrain.png", extent(0.0, 0.0, 10.0, 10.0)),
        )),
    ]);
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let pictures = |c: &Compiled| {
        let mut ids: Vec<u32> = c
            .slide(0)
            .expect("a slide")
            .nodes()
            .iter()
            .filter_map(|n| match &n.kind {
                stage_scene::NodeKind::Image(image) => Some(image.resource.get()),
                _ => None,
            })
            .collect();
        ids.sort_unstable();
        ids
    };
    let before = pictures(&compiled);
    assert_eq!(before.len(), 2, "the photograph and the plot's picture: {before:?}");
    assert_ne!(before[0], before[1]);
    assert!(
        compiled
            .set_live("map", &Value::Series(vec![[3.0, 3.0], [4.0, 5.0]]))
            .expect("a live plot")
    );
    assert_eq!(pictures(&compiled), before, "the same two pictures, by the same handles");
    let again = render(&compiled);
    assert!(!again.pixels().is_empty());
}

#[test]
fn a_region_laid_out_again_does_not_read_its_figures_again() {
    // The size a figure was laid out at is remembered by the deck: a live
    // series over a map must not reopen the map's file on every update. Proved
    // by taking the file away after compiling -- the update still lays the
    // picture out, at the size it had.
    let dir = std::env::temp_dir().join(format!("stage-live-sizes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    std::fs::copy(assets().join("terrain.png"), dir.join("map.png")).expect("a copy");
    let mut compiled = Compiled::compile_slides(
        &[Slide::new(content![
            place(Top + Left).at(inches(4.0), inches(1.0)).body(live(
                "map",
                plot()
                    .size(inches(6.0), inches(4.0))
                    .x_range(0.0, 10.0)
                    .y_range(0.0, 10.0)
                    .series(line(&[[1.0, 1.0]]))
                    .image("map.png", extent(0.0, 0.0, 10.0, 10.0)),
            ))
        ])],
        page(),
        &dir,
        &request(),
    );
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let images = |c: &Compiled| {
        c.slide(0)
            .expect("a slide")
            .nodes()
            .iter()
            .filter(|n| matches!(n.kind, stage_scene::NodeKind::Image(_)))
            .count()
    };
    assert_eq!(images(&compiled), 1);
    std::fs::remove_file(dir.join("map.png")).expect("the file taken away");
    assert!(
        compiled
            .set_live("map", &Value::Series(vec![[2.0, 2.0], [3.0, 4.0]]))
            .expect("a live plot")
    );
    assert_eq!(
        images(&compiled),
        1,
        "the picture is still laid out, from what the deck remembered"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// --- pictures too large to make ready between two frames ---------------------

/// How much of the picture is red, which nothing in these decks is.
fn red(canvas: &Canvas) -> usize {
    let is_red = |[r, g, b, _]: [u8; 4]| r > 200 && g < 60 && b < 60;
    canvas.pixels().iter().filter(|p| is_red(p.to_rgba8())).count()
}

fn model_deck() -> Compiled {
    compile(content![
        place(Top + Left)
            .at(inches(1.0), inches(1.0))
            .body(live("model", image("mars.jpg").width(inches(6.0)))),
    ])
}

fn picture(side: u32, rgba: [u8; 4]) -> Value {
    Value::Image { width: side, height: side, rgba: rgba.repeat((side * side) as usize) }
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn a_large_picture_is_shown_later_and_never_over_a_newer_one() {
    let mut deck = model_deck();
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    assert!(!deck.send_live("model", picture(700, RED)).expect("a region"), "not yet");
    deck.finish_loading();
    assert!(red(&render(&deck)) > 1000, "it never landed");

    // Overtaken by one put there directly while it is still being made.
    deck.send_live("model", picture(1500, RED)).expect("a region");
    assert!(
        deck.send_live("model", picture(32, BLUE)).expect("a region"),
        "a small one is at once"
    );
    deck.finish_loading();
    assert_eq!(red(&render(&deck)), 0, "the older picture landed on the newer");

    // A name the deck has not got, and a picture that is not one, are still
    // said here rather than by a thread nobody is listening to.
    assert!(deck.send_live("nodel", picture(700, RED)).is_err());
    let torn = Value::Image { width: 700, height: 700, rgba: vec![0; 4] };
    assert!(deck.send_live("model", torn).is_err());
}

#[test]
fn a_programs_picture_is_not_replaced_by_the_file_it_stands_in() {
    // The file is a placeholder. It was read again, and shown, in three cases:
    // arriving after the program's first picture, coming back to a slide whose
    // figures memory had been taken back from, and looking closely.
    let deck = |large: bool| {
        let mut deck = model_deck();
        if large {
            deck.send_live("model", picture(900, RED)).expect("a region");
        } else {
            deck.set_live("model", &picture(200, RED)).expect("a region");
        }
        deck
    };
    for large in [false, true] {
        let mut deck = deck(large);
        if deck.is_empty() {
            stage_testkit::skip("could not compile");
            return;
        }
        // Asked for as arriving at the slide asks, and then allowed to land.
        deck.want(0);
        deck.finish_loading();
        let shown = red(&render(&deck));
        assert!(shown > 1000, "the file arrived late and was shown");

        deck.set_texture_budget(1);
        deck.evict(&[]);
        deck.want(0);
        deck.finish_loading();
        assert_eq!(red(&render(&deck)), shown, "the file was read back in its place");

        let mut session = Session::new(deck);
        for _ in 0..24 {
            session.act(&stage_runtime::Action::ZoomBy {
                factor: 1.2,
                at: stage_core::Point::new(Abs::inches(3.0), Abs::inches(3.0)),
            });
        }
        session.tick(std::time::Duration::from_millis(600));
        let _ = session.sharpen(3840.0 / (16.0 * 72.0));
        assert!(!session.sharpening(), "it is being cut from the file");
    }
}

#[test]
fn a_program_sending_large_pictures_does_not_hold_a_frame() {
    // Sixteen megapixels: 64 MiB down a pipe, premultiplied, and eleven smaller
    // levels made of it. All of that was on the thread that draws, for as much
    // as a second. A frame now takes it when it is ready.
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    let deck = model_deck();
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    session.attach(solver(
        python,
        "large-pictures",
        &[
            "live.wait_for_hello()",
            "live.image('model', 4000, 4000, bytes([255, 0, 0, 255]) * 16000000)",
            "live.log('sent')",
            "live.read_message()",
        ],
    ));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut worst = std::time::Duration::ZERO;
    while red(&draw(&session)) < 1000 && std::time::Instant::now() < deadline {
        let began = std::time::Instant::now();
        session.poll_programs();
        session.sharpen(1.0);
        worst = worst.max(began.elapsed());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(red(&draw(&session)) > 1000, "it never landed");
    println!("the longest a frame spent on it: {worst:?}");
    // Loose, for a busy machine: it is a few milliseconds, and was hundreds.
    assert!(worst < std::time::Duration::from_millis(100), "a frame spent {worst:?} on it");
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn stopping_several_programs_takes_as_long_as_stopping_one() {
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    let deck = deck();
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    for n in 0..5 {
        // Not one of them listens, so every one runs its grace out.
        session.attach(solver(python, &format!("deaf-{n}"), &["import time", "time.sleep(60)"]));
    }
    let began = std::time::Instant::now();
    session.detach(std::time::Duration::from_millis(600));
    let took = began.elapsed();
    println!("five programs that would not stop took {took:?}");
    // One after another is three seconds of grace alone.
    assert!(took < std::time::Duration::from_millis(2500), "took {took:?}");
}

#[test]
fn a_program_is_told_once_that_its_pictures_are_a_slow_size() {
    let Some(python) = python() else {
        stage_testkit::skip("no Python available");
        return;
    };
    let deck = model_deck();
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(deck);
    session.attach(solver(
        python,
        "slow-size",
        &[
            "import time",
            "live.wait_for_hello()",
            "for side in (1600, 1601, 1601, 1603):",
            "    live.image('model', side, side, bytes(side * side * 4))",
            "    time.sleep(0.2)",
            "live.log('sent')",
            "live.read_message()",
        ],
    ));
    let said = until_said(&mut session, "sent");
    let advice: Vec<_> = said.iter().filter(|line| line.contains("1608 x 1608")).collect();
    assert_eq!(advice.len(), 1, "{said:?}");
    assert!(advice[0].contains("\"model\" is 1601 x 1601"), "{said:?}");
    session.detach(std::time::Duration::from_millis(500));
}

#[test]
fn a_figure_of_a_slow_size_is_named_until_a_program_draws_it() {
    // 2424 x 2145: one side halves and the other does not.
    let mut deck = compile(content![
        place(Top + Left).body(live("model", image("spiral.png").width(inches(6.0)))),
        place(Bottom + Left).body(image("terrain.png").width(inches(3.0))),
    ]);
    if deck.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    deck.finish_loading();
    let slow = deck.slow_figures(None);
    assert_eq!(slow.len(), 1, "{slow:?}");
    assert!(slow[0].starts_with("spiral.png is 2424 x 2145"), "{slow:?}");
    assert!(slow[0].contains("2424 x 2152"), "{slow:?}");
    assert_eq!(deck.slow_figures(Some(0)), slow);
    assert!(deck.slow_figures(Some(9)).is_empty());

    deck.set_live("model", &picture(32, RED)).expect("a region");
    assert!(deck.slow_figures(None).is_empty(), "the file is not what it shows");
}
