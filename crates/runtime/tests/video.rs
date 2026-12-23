//! A video playing in a slide.
//!
//! §26's requirement is that a video be an ordinary object — a rectangle in the
//! layout, under the camera, beside everything else — rather than a mode the
//! runtime switches into. So these check it where that shows: that it is placed
//! and scaled like a figure, that the pixels on screen change as time passes,
//! and that time passing is the *presentation's* time rather than a clock.

use std::path::{Path, PathBuf};
use std::time::Duration;

use stage_core::{Abs, Color, Transform};
use stage_deck::Video;
use stage_deck::prelude::*;
use stage_doc::{Page, TextStyle};
use stage_render::{Canvas, scene_render};
use stage_runtime::Session;
use stage_runtime::deck::{Compiled, FontRequest};

/// Writes a sequence of solid-colour frames and returns the directory it made,
/// relative to the root the deck resolves against.
fn frames(name: &str, colours: &[[u8; 4]]) -> (PathBuf, String) {
    let root = std::env::temp_dir().join(format!("stage-video-{name}"));
    let directory = root.join("clip");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&directory).expect("a directory");

    for (index, colour) in colours.iter().enumerate() {
        // Sixteen pixels square: big enough to survive being drawn small.
        let pixels: Vec<u8> = colour.repeat(16 * 16);
        let png = stage_image::png::encode_rgba8(16, 16, &pixels).expect("encode");
        std::fs::write(directory.join(format!("frame-{index:03}.png")), png).expect("write");
    }
    (root, "clip".into())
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

fn compile(content: impl IntoContent, root: &Path) -> Compiled {
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    Compiled::compile_content(&content.into_content(), page(), root, &request)
}

/// The colour in the middle of where the video was placed.
fn sample(session: &Session, at: (u32, u32)) -> [u8; 4] {
    let scale = 640.0 / session.deck.page.width.to_pt();
    let mut canvas = Canvas::filled(640, 360, Color::BLACK);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render(
            scene,
            &mut canvas,
            Transform::uniform_scale(scale),
            None,
            &session.deck.textures,
        );
    }
    canvas.pixel(at.0, at.1).to_rgba8()
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A deck with one video, placed two inches in and four inches wide.
fn deck(name: &str, playback: impl Fn(Video) -> Video) -> Option<(Session, (u32, u32))> {
    let (root, path) = frames(name, &[RED, GREEN, BLUE]);
    let clip = playback(video(path).width(inches(4.0)).fps(10.0));
    let compiled =
        compile(content![place(Top + Left).at(inches(2.0), inches(2.0)).body(clip)], &root);
    if compiled.is_empty() {
        return None;
    }
    // Two inches in and four wide on a sixteen-inch page drawn 640 across: the
    // middle of the video is at four inches, which is a sixth of the way over.
    let middle = (160, 120);
    Some((Session::new(compiled), middle))
}

#[test]
fn a_video_is_placed_and_scaled_like_a_figure() {
    // §26: not a full-screen mode. The first frame is showing before anything
    // is played, because a texture with nothing in it draws nothing and an
    // empty rectangle is not what a deck asked for.
    let Some((session, middle)) = deck("placed", |v| v) else {
        stage_testkit::skip("could not compile");
        return;
    };
    assert_eq!(session.videos(), 1);
    assert_eq!(sample(&session, middle), RED, "the first frame is showing");
    // And nothing outside it.
    assert_eq!(sample(&session, (600, 300)), [0, 0, 0, 255], "the rest of the slide is untouched");
}

#[test]
fn a_video_waits_to_be_started() {
    // A video that begins the moment a slide appears takes the room's attention
    // before the presenter has said anything about it.
    let Some((mut session, middle)) = deck("waits", |v| v) else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_millis(500));
    assert_eq!(sample(&session, middle), RED, "still on the first frame");
}

#[test]
fn an_autoplaying_video_advances_with_the_presentations_clock() {
    // Time arrives as an argument. That is what lets a recording step the clock
    // and get the same frames every time (§59), and it is why this test needs
    // no sleeping.
    let Some((mut session, middle)) = deck("autoplay", Video::autoplay) else {
        stage_testkit::skip("could not compile");
        return;
    };
    assert_eq!(sample(&session, middle), RED);

    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN, "a tenth of a second later");

    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), BLUE);
}

#[test]
fn a_video_that_has_finished_stops_on_its_last_frame() {
    let Some((mut session, middle)) = deck("finishes", Video::autoplay) else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_secs(5));
    assert_eq!(sample(&session, middle), BLUE, "the last frame stays up");
    assert!(!session.is_animating(), "and it stops asking to be redrawn");
}

#[test]
fn a_looping_video_comes_back_round() {
    let Some((mut session, middle)) = deck("loops", Video::looping) else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_millis(250));
    assert_eq!(sample(&session, middle), BLUE, "the third frame");
    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), RED, "and round again");
    assert!(session.is_animating(), "a looping video keeps the loop drawing");
}

#[test]
fn a_video_can_be_paused_and_started_again() {
    // §26's play and pause, which is what a key binding will drive.
    let Some((mut session, middle)) = deck("pause", Video::autoplay) else {
        stage_testkit::skip("could not compile");
        return;
    };
    for player in session.videos_on_this_slide() {
        player.pause();
    }
    session.tick(Duration::from_millis(500));
    assert_eq!(sample(&session, middle), RED, "paused before it moved");

    for player in session.videos_on_this_slide() {
        player.play();
    }
    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN);
}

#[test]
fn a_video_can_be_seeked() {
    let Some((mut session, middle)) = deck("seek", |v| v) else {
        stage_testkit::skip("could not compile");
        return;
    };
    for player in session.videos_on_this_slide() {
        player.seek(Duration::from_millis(250));
    }
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), BLUE, "the third frame, without playing");
}

/// A playing clip, a link on its slide to the next one, and the next one.
fn playing_and_then(name: &str) -> Option<(Session, (u32, u32))> {
    let (root, path) = frames(name, &[RED, GREEN, BLUE]);
    let compiled = compile(
        content![
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(video(path).width(inches(4.0)).fps(10.0).autoplay()),
            place(Top + Left).at(inches(2.0), inches(7.0)).body(link_to("elsewhere", "onwards")),
            stage_doc::Item::Pagebreak,
            place(Top + Left).body(tag("elsewhere", "another slide")),
        ],
        &root,
    );
    if compiled.is_empty() {
        return None;
    }
    Some((Session::new(compiled), (160, 120)))
}

#[test]
fn a_film_left_playing_is_found_playing_where_it_was() {
    // The author, on 2026-10-22: video position and play state should be the
    // same when switching back to a slide as when switching off it. It used to
    // be rewound, so a film stopped part way to look at another slide had to
    // be found again in front of the room.
    let Some((mut session, middle)) = playing_and_then("resume-playing") else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN);

    session.act(&Action::NextSlide);
    // Away long enough to have finished it, had it been running.
    session.tick(Duration::from_secs(2));
    session.act(&Action::PreviousSlide);
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), GREEN, "where it was left, not at the start");
    assert!(session.videos_here().all(stage_video::Player::is_playing), "and still running");

    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), BLUE, "on from there");
}

#[test]
fn a_film_left_stopped_is_found_stopped_on_its_frame() {
    // Stepped to the third frame and held, then off to the next slide and back
    // to the *top* of this one: landing on an earlier step than the one left
    // undoes nothing, so the film is still held on the third frame.
    let Some((mut session, middle)) = stepped_and_then("resume-held", the_rehearsed_sentence())
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    assert_eq!(sample(&session, middle), BLUE);
    session.act(&Action::NextSlide);
    session.act(&Action::PreviousSlide);
    assert_eq!((session.slide(), session.state()), (0, 0));
    assert_eq!(sample(&session, middle), BLUE, "the frame it was held on");
    assert!(!session.is_animating(), "and still held");
}

#[test]
fn back_from_a_link_finds_the_film_as_it_was_left() {
    // Ctrl-O lands through a jump, and a jump used to rewind: the film a
    // citation was followed from must not be.
    let Some((mut session, middle)) = playing_and_then("resume-link") else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN);

    session.act(&Action::Activate(stage_core::Point::new(Abs::inches(2.2), Abs::inches(7.2))));
    assert_eq!(session.slide(), 1, "the link was followed");
    session.act(&Action::JumpBack);
    assert_eq!(session.slide(), 0);
    assert_eq!(sample(&session, middle), GREEN, "where it was when the link was followed");
}

#[test]
fn a_slide_not_visited_before_opens_its_film_as_the_deck_placed_it() {
    // Only a film that has been *left* is remembered: the first arrival on a
    // slide is the deck's, and an autoplaying film starts from its beginning.
    let (root, path) = frames("first-visit", &[RED, GREEN, BLUE]);
    let compiled = compile(
        content![
            place(Top + Left).body("before"),
            stage_doc::Item::Pagebreak,
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(video(path).width(inches(4.0)).fps(10.0).autoplay()),
        ],
        &root,
    );
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    session.tick(Duration::from_millis(500));
    session.act(&Action::NextSlide);
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, (160, 120)), RED, "from the start, though time had passed");
}

#[test]
fn a_video_that_cannot_be_opened_leaves_a_diagnostic_and_a_slide() {
    // §34. A missing clip must not stop a presentation from opening.
    let root = std::env::temp_dir().join("stage-video-missing");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("a directory");

    let compiled = compile(
        content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body("a slide that still works"),
            place(Top + Left)
                .at(inches(2.0), inches(3.0))
                .body(video("nowhere").width(inches(4.0))),
        ],
        &root,
    );
    let said: String = compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(said.contains("nowhere"), "{said}");
    assert!(!compiled.is_empty(), "the slide is still there");
}

// --- what a broken frame does (§34, §58) -------------------------------------

#[test]
fn a_frame_that_cannot_be_decoded_is_reported_once() {
    // One corrupt file in a five-hundred-frame sequence used to be a video that
    // stuttered in silence: `Player::advance` answers `None` for "nothing new"
    // far more often than it does for "something is wrong", so the decoder keeps
    // the failure and somebody has to ask. Nothing did.
    let (root, path) = frames("broken", &[RED, GREEN, BLUE]);
    // Not a PNG, and not the size of one. The sequence still opens, because
    // opening reads only the first frame.
    std::fs::write(root.join("clip").join("frame-001.png"), b"not a picture at all")
        .expect("write");
    let compiled = compile(
        content![
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(video(path).width(inches(4.0)).fps(10.0).autoplay()),
        ],
        &root,
    );
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    // Past the broken frame, and then well past it.
    for _ in 0..60 {
        session.tick(Duration::from_millis(16));
    }
    let notes = session.take_notes();
    let about: Vec<&String> = notes.iter().filter(|n| n.contains("frame-001")).collect();
    assert_eq!(about.len(), 1, "said once, and said: {notes:?}");

    // And not again on every frame afterwards: the decoder's failure is sticky,
    // so a session that re-reported it would fill the notes sixty times a
    // second for the rest of the talk.
    for _ in 0..60 {
        session.tick(Duration::from_millis(16));
    }
    let again = session.take_notes();
    assert!(
        !again.iter().any(|n| n.contains("frame-001")),
        "the same failure was reported twice: {again:?}"
    );
}

#[test]
fn only_a_presenting_session_drops_a_late_frame() {
    // §59's recording is byte-identical because the same sequence of ticks
    // produces the same frames. Holding the previous picture when a read-ahead
    // worker is behind breaks that -- what comes out then depends on whether a
    // thread had finished -- so it is on for the window and off everywhere else.
    let (root, path) = frames("presenting", &[RED, GREEN, BLUE]);
    let compiled =
        compile(content![place(Top + Left).body(video(path).width(inches(4.0)).fps(10.0))], &root);
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    assert!(!Session::new(compiled).drops_late_video_frames(), "the default is reproducible");

    let (root, path) = frames("presenting-2", &[RED, GREEN, BLUE]);
    let compiled =
        compile(content![place(Top + Left).body(video(path).width(inches(4.0)).fps(10.0))], &root);
    assert!(Session::for_presenting(compiled).drops_late_video_frames());
}

// ---------------------------------------------------------------------------
// A compressed file
// ---------------------------------------------------------------------------
//
// ADR-0009's promise was that nothing above `stage-video` changes when a
// platform decoder arrives. The fixture that holds it to that is
// `examples/assets/wavefield.mp4`: the twenty-four frames of
// `examples/assets/frames`, encoded once (`CREDITS.md` says how). So two
// decoders that share no code are asked for the same film, and must agree to
// within what a lossy codec does to a picture.

fn example_assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets")
}

/// The example film from its file, or `None` on a machine that cannot decode
/// one — which is said, in the format the workspace counts.
///
/// Only *that* stands a test down. A fixture that is not there, or that this
/// machine's decoder refuses, is a failure: the whole real-deck GPU comparison
/// once went quiet for months because a helper answered `None` for everything.
fn film() -> Option<stage_video::Stream> {
    let file = example_assets().join("wavefield.mp4");
    assert!(file.is_file(), "`{}` is committed, and these tests are about it", file.display());
    match stage_runtime::movie::open(&file) {
        Ok(stream) => Some(stream),
        Err(error) if error.to_string().contains("this machine has no") => {
            stage_testkit::skip(format!("no platform video decoder: {error}"));
            None
        }
        Err(error) => panic!("the example film did not open: {error}"),
    }
}

/// How far apart two pictures are: the mean absolute difference of their
/// colour channels, in eighths of a bit — 0 is identical, 255 is black
/// against white.
fn apart(a: &stage_video::Frame, b: &stage_video::Frame) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut sum = 0u64;
    for (p, q) in a.rgba.as_chunks::<4>().0.iter().zip(b.rgba.as_chunks::<4>().0.iter()) {
        for channel in 0..3 {
            sum += u64::from(p[channel].abs_diff(q[channel]));
        }
    }
    sum as f64 / (a.rgba.len() / 4 * 3) as f64
}

#[test]
fn a_file_says_what_its_frames_say_about_themselves() {
    use stage_video::Decoder;
    let Some(file) = film() else { return };
    let frames = stage_video::Frames::open(&example_assets().join("frames"), 12.0).expect("frames");
    assert_eq!(file.size(), frames.size());
    // Twenty-four frames at twelve a second. A container's idea of its own
    // length is good to a frame, not to a nanosecond.
    let difference = file.duration().abs_diff(frames.duration());
    assert!(
        difference < Duration::from_millis(84),
        "{:?} against {:?}",
        file.duration(),
        frames.duration()
    );
}

#[test]
fn every_picture_of_a_file_is_the_frame_it_was_encoded_from() {
    use stage_video::Decoder;
    let Some(mut file) = film() else { return };
    let mut frames =
        stage_video::Frames::open(&example_assets().join("frames"), 12.0).expect("frames");
    let twelfth = Duration::from_secs(1) / 12;

    let mut original = Vec::new();
    for index in 0..24u32 {
        frames.invalidate();
        original.push(frames.frame_at(twelfth * index + twelfth / 2).expect("a frame"));
    }
    let mut worst = 0.0f64;
    for index in 0..24usize {
        // The middle of each frame's twelfth of a second, so that a film whose
        // times were a frame out would show its neighbour.
        file.invalidate();
        let decoded = file
            .frame_at(twelfth * index as u32 + twelfth / 2)
            .unwrap_or_else(|| panic!("no picture for frame {index}: {:?}", file.failure()));
        let here = apart(&decoded, &original[index]);
        worst = worst.max(here);
        // The right picture *at the right time*: nearer its own frame than
        // either neighbour, which is what catches a clock that starts a frame
        // late — the two files this was written against both do.
        for neighbour in [index.wrapping_sub(1), index + 1] {
            if let Some(other) = original.get(neighbour) {
                assert!(
                    here < apart(&decoded, other),
                    "the picture at frame {index} is nearer frame {neighbour}"
                );
            }
        }
    }
    // H.264 at high quality, and a colour conversion each way: measured at
    // 2.8 levels on the machine this was written on, with the system's
    // software decoder. Six leaves room for another machine's decoder, and is
    // still far inside what a wrong picture gives — the check above is the
    // one that says *which* picture it is.
    assert!(worst < 6.0, "the worst frame is {worst:.2} levels from its original");
    assert!(file.failure().is_none(), "{:?}", file.failure());
}

#[test]
fn a_file_plays_in_a_slide_exactly_as_its_frames_do() {
    // The same deck twice, naming the film once as a file and once as a
    // directory. Nothing else differs — which is the point: `video("x.mp4")`
    // is not another kind of thing on a slide.
    if film().is_none() {
        return;
    }
    let root = example_assets();
    let middle = (160, 100);
    let mut sessions = ["wavefield.mp4", "frames"].map(|name| {
        let clip = video(name).width(inches(4.0)).fps(12.0).autoplay();
        let compiled =
            compile(content![place(Top + Left).at(inches(2.0), inches(2.0)).body(clip)], &root);
        assert!(!compiled.is_empty(), "`{name}` compiles");
        Session::new(compiled)
    });
    for session in &sessions {
        assert_eq!(session.videos(), 1);
    }
    let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 12);

    let first = sessions.each_ref().map(|session| sample(session, middle));
    assert!(close(first[0], first[1]), "the first frame: {first:?}");
    assert_ne!(first[0], [0, 0, 0, 255], "and it is a picture, not an empty rectangle");

    // Three quarters of a second on: both have moved, to the same place.
    for session in &mut sessions {
        session.tick(Duration::from_millis(750));
    }
    let later = sessions.each_ref().map(|session| sample(session, middle));
    assert!(close(later[0], later[1]), "after 0.75 s: {later:?}");
    for session in &mut sessions {
        let said = session.take_notes();
        assert!(said.is_empty(), "nothing was wrong, and something was said: {said:?}");
    }
}

#[test]
fn a_file_that_is_not_a_video_leaves_a_diagnostic_and_a_slide() {
    // §34, for the new kind of thing a deck can name. A PNG is certainly a
    // file and certainly not a film.
    let (root, _) = frames("not-a-film", &[RED]);
    std::fs::copy(root.join("clip").join("frame-000.png"), root.join("clip.mp4")).expect("copy");
    let compiled = compile(
        content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(text("still here")),
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(video("clip.mp4").width(inches(4.0))),
        ],
        &root,
    );
    // Said when the deck is compiled, so that `check` says it too — and said
    // with the reason. Layout's own `cannot load` is true and gives nothing to
    // act on; this was a silence until a test asked.
    let said: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    let why: Vec<&String> = said.iter().filter(|m| m.contains("was not shown")).collect();
    assert_eq!(why.len(), 1, "one reason, once: {said:?}");
    assert!(why[0].contains("clip.mp4"), "it names the file: {}", why[0]);
    assert!(why[0].contains("cannot be decoded here"), "and says what is wrong: {}", why[0]);
    assert!(!compiled.is_empty(), "the slide is still there");
    assert_eq!(Session::new(compiled).videos(), 0, "and there is nothing to play");
}

#[test]
fn a_directory_with_no_frames_in_it_says_so() {
    // The same silence, for the kind of video there already was: a directory
    // that exists and holds no pictures reached the author as `cannot load`.
    let root = std::env::temp_dir().join("stage-video-empty");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("clip")).expect("a directory");
    let compiled = compile(
        content![
            place(Top + Left).at(inches(2.0), inches(2.0)).body(video("clip").width(inches(4.0)))
        ],
        &root,
    );
    let said: String = compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(said.contains("`clip` was not shown"), "{said}");
    assert!(said.contains("holds no frames"), "{said}");
}

// ---------------------------------------------------------------------------
// A hand on it: a frame at a time, faster and slower, and somewhere else
// ---------------------------------------------------------------------------
//
// Driven through `Session::act`, which is where a key press arrives, and looked
// at as pixels: what these are for is that a presenter pressing `.` sees the
// next frame.

use stage_runtime::Action;

#[test]
fn a_video_is_stepped_a_frame_at_a_time_in_both_directions() {
    let Some((mut session, middle)) = deck("step", Video::autoplay) else {
        stage_testkit::skip("could not compile");
        return;
    };
    assert_eq!(sample(&session, middle), RED);
    session.act(&Action::StepVideo { frames: 1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), GREEN);
    // Stepping stopped it: a second going by changes nothing.
    session.tick(Duration::from_secs(1));
    assert_eq!(sample(&session, middle), GREEN, "stepping is looking");
    assert!(!session.is_animating(), "and a stopped video asks for no frames");

    session.act(&Action::StepVideo { frames: 1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), BLUE);
    // The frame after the last is not the first.
    session.act(&Action::StepVideo { frames: 1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), BLUE);

    session.act(&Action::StepVideo { frames: -1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), GREEN, "and back");
    session.act(&Action::StepVideo { frames: -1 });
    session.act(&Action::StepVideo { frames: -1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), RED);

    // `v` carries on from the frame that was stepped to.
    session.act(&Action::StepVideo { frames: 1 });
    session.act(&Action::ToggleVideo);
    session.tick(Duration::from_millis(60));
    assert_eq!(sample(&session, middle), BLUE, "half a frame in, and sixty more");
}

#[test]
fn a_video_runs_faster_and_slower_and_says_which() {
    let Some((mut session, middle)) = deck("speed", Video::autoplay) else {
        stage_testkit::skip("could not compile");
        return;
    };
    let _ = session.take_notes();
    session.act(&Action::ScaleVideoSpeed { factor: 2.0 });
    assert_eq!(session.announcement(), Some("video at 2x"));
    // Sixty milliseconds is inside the first frame, and at twice the speed is
    // inside the second.
    session.tick(Duration::from_millis(60));
    assert_eq!(sample(&session, middle), GREEN);

    session.act(&Action::ScaleVideoSpeed { factor: 0.5 });
    session.act(&Action::ScaleVideoSpeed { factor: 0.5 });
    assert_eq!(session.announcement(), Some("video at 1/2x"));
    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), GREEN, "120 ms in and fifty more: still the second");

    // A rewind is back to how it began, speed included.
    session.act(&Action::RewindVideo);
    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN, "at its own speed again");
}

#[test]
fn a_speed_on_a_slide_with_no_video_says_nothing() {
    let root = std::env::temp_dir();
    let compiled = compile(content![place(Top + Left).body("no film here")], &root);
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    session.act(&Action::ScaleVideoSpeed { factor: 2.0 });
    session.act(&Action::StepVideo { frames: 1 });
    session.act(&Action::SeekVideo { fraction: 0.5 });
    assert_eq!(session.announcement(), None, "a key that did nothing does not report");
}

#[test]
fn a_video_is_jumped_to_a_place_in_the_whole_and_by_an_amount_of_time() {
    let Some((mut session, middle)) = deck("jump", |v| v) else {
        stage_testkit::skip("could not compile");
        return;
    };
    // Three frames: seven tenths of the way is in the third.
    session.act(&Action::SeekVideo { fraction: 0.7 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), BLUE);
    session.act(&Action::SeekVideo { fraction: 0.4 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), GREEN);
    // A tenth of a second is a frame of this one.
    session.act(&Action::SkipVideo { seconds: -0.1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), RED);
    session.act(&Action::SkipVideo { seconds: -5.0 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), RED, "clamped at the start");
    // And none of it started the video.
    session.tick(Duration::from_secs(1));
    assert_eq!(sample(&session, middle), RED);
}

#[test]
fn a_deck_gives_a_video_its_speed() {
    let Some((mut session, middle)) = deck("deck-speed", |v| v.autoplay().speed(0.5)) else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.tick(Duration::from_millis(150));
    assert_eq!(sample(&session, middle), RED, "150 ms at half speed is 75 of the video's");
    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), GREEN);
}

#[test]
fn a_speed_that_is_not_one_is_said_and_the_video_runs_as_itself() {
    // §35: misuse the type system cannot catch is a diagnostic, not a wrong
    // slide. Nought is the one somebody will actually write, meaning "paused".
    let (root, path) = frames("bad-speed", &[RED, GREEN, BLUE]);
    for speed in [0.0, -1.0, f64::NAN] {
        let clip = video(path.clone()).width(inches(4.0)).fps(10.0).autoplay().speed(speed);
        let compiled =
            compile(content![place(Top + Left).at(inches(2.0), inches(2.0)).body(clip)], &root);
        if compiled.is_empty() {
            stage_testkit::skip("could not compile");
            return;
        }
        let said: Vec<String> =
            compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
        assert!(
            said.iter().any(|line| line.contains("cannot run at a speed of")),
            "{speed}: {said:?}"
        );
        let mut session = Session::new(compiled);
        session.tick(Duration::from_millis(120));
        assert_eq!(sample(&session, (160, 120)), GREEN, "{speed}: it runs at its own");
    }
}

#[test]
fn a_file_is_stepped_through_exactly_as_its_frames_are() {
    // The same twenty-four pictures from two decoders that share no code, one
    // of which can open any frame it likes and one of which can only be read
    // forwards and sought. A frame at a time, to the end and back again: the
    // same picture each time, which is what a presenter stepping is owed.
    use stage_video::{Playback, Player};
    let Some(file) = film() else { return };
    let frames = stage_video::Frames::open(&example_assets().join("frames"), 12.0).expect("frames");
    let mut file = Player::new(Box::new(file), Playback::default());
    let mut frames = Player::new(Box::new(frames), Playback::default());
    assert_eq!(file.frame(), frames.frame(), "both count twenty-four");
    // The file says its rate, to the hundred nanoseconds a container counts in.
    let difference = file.frame_interval().abs_diff(frames.frame_interval());
    assert!(difference < Duration::from_micros(1), "{:?}", file.frame_interval());

    let mut worst = 0.0f64;
    let mut walk = |file: &mut Player, frames: &mut Player, by: i64| {
        file.step(by);
        frames.step(by);
        assert_eq!(file.frame(), frames.frame());
        let (a, b) = (file.current().expect("a picture"), frames.current().expect("a frame"));
        worst = worst.max(apart(&a, &b));
    };
    for _ in 0..23 {
        walk(&mut file, &mut frames, 1);
    }
    assert_eq!(file.frame(), (24, 24));
    for _ in 0..23 {
        walk(&mut file, &mut frames, -1);
    }
    assert_eq!(file.frame(), (1, 24));
    // A jump, then a step back across it: sought, not read up to.
    file.seek_fraction(0.9);
    frames.seek_fraction(0.9);
    walk(&mut file, &mut frames, -1);
    walk(&mut file, &mut frames, 3);
    // The bound `every_picture_of_a_file_is_the_frame_it_was_encoded_from`
    // holds a file to; a neighbouring frame is several times further off.
    assert!(worst < 6.0, "a stepped-to picture is {worst:.2} levels from its frame");
    assert!(file.failure().is_none(), "{:?}", file.failure());
}

/// Ticks a presenting session until a pixel is something, or fails rather
/// than hang: in a room a late picture is not waited for, so "it arrives" is
/// a statement about a few frames from now.
fn until(session: &mut Session, at: (u32, u32), wanted: impl Fn([u8; 4]) -> bool) -> [u8; 4] {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        session.tick(Duration::ZERO);
        let seen = sample(session, at);
        if wanted(seen) {
            return seen;
        }
        assert!(std::time::Instant::now() < deadline, "still {seen:?} after ten seconds");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn in_a_room_a_file_that_is_not_playing_still_gets_its_picture() {
    // The one path that does not wait for the decoder (`for_presenting`), and
    // a video nobody has started: nothing is moving, so nothing but the frame
    // loop's own tick will ever ask again. The first picture must still
    // arrive, and so must the one a step asks for -- a paused film that stays
    // an empty rectangle until `v` is pressed is the failure this is about.
    if film().is_none() {
        return;
    }
    let root = example_assets();
    // A corner of the picture, where the film is not black: its middle is.
    let corner = (165, 85);
    let clip = video("wavefield.mp4").width(inches(4.0));
    let compiled =
        compile(content![place(Top + Left).at(inches(2.0), inches(2.0)).body(clip)], &root);
    assert!(!compiled.is_empty());
    let mut session = Session::for_presenting(compiled);
    assert!(session.drops_late_video_frames());
    let first = until(&mut session, corner, |seen| seen != [0, 0, 0, 255]);

    // The same deck, waited for: what the picture should be.
    let clip = video("wavefield.mp4").width(inches(4.0));
    let compiled =
        compile(content![place(Top + Left).at(inches(2.0), inches(2.0)).body(clip)], &root);
    let mut patient = Session::new(compiled);
    assert_eq!(first, sample(&patient, corner), "the first picture, when it came");

    for _ in 0..12 {
        session.act(&Action::StepVideo { frames: 1 });
        patient.act(&Action::StepVideo { frames: 1 });
    }
    patient.tick(Duration::ZERO);
    let wanted = sample(&patient, corner);
    until(&mut session, corner, |seen| seen == wanted);
    let said = session.take_notes();
    assert!(said.is_empty(), "nothing was wrong, and something was said: {said:?}");
}

// ---------------------------------------------------------------------------
// A step's hand on it (§20, §26)
// ---------------------------------------------------------------------------
//
// What the keys do by hand, said by the deck: `play`, `pause`, `seek` and
// `speed` as steps, about one named video. Looked at as pixels after each
// press of the key, which is what a step is.

/// Slides, compiled as a deck's are.
fn compile_slides(slides: &[stage_doc::Slide], root: &Path) -> Compiled {
    let request = FontRequest {
        directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
        ..FontRequest::default()
    };
    Compiled::compile_slides(slides, page(), root, &request)
}

/// The three-frame clip, tagged `clip`, on a slide with the given steps.
fn stepped(name: &str, steps: Vec<stage_doc::Step>) -> Option<(Session, (u32, u32))> {
    let (root, path) = frames(name, &[RED, GREEN, BLUE]);
    let mut built = slide(content![
        place(Top + Left)
            .at(inches(2.0), inches(2.0))
            .body(tag("clip", video(path).width(inches(4.0)).fps(10.0))),
        place(Top + Left).at(inches(2.0), inches(7.0)).body(tag("note", "a label")),
    ]);
    for step in steps {
        built = built.step(step);
    }
    let compiled = compile_slides(&[built], &root);
    if compiled.is_empty() {
        return None;
    }
    let said: Vec<String> =
        compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
    assert!(said.is_empty(), "the fixture is a deck with nothing wrong with it: {said:?}");
    Some((Session::new(compiled), (160, 120)))
}

#[test]
fn a_step_plays_a_video_stops_it_and_sends_it_somewhere() {
    let Some((mut session, middle)) = stepped(
        "cue",
        vec![
            play("clip").label("it runs"),
            seek("clip", 0.25).pause("clip").label("the third frame, held"),
            show("note"),
            seek("clip", 0.0),
        ],
    ) else {
        stage_testkit::skip("could not compile");
        return;
    };
    // As the deck placed it: its first frame, and waiting.
    session.tick(Duration::from_millis(500));
    assert_eq!(sample(&session, middle), RED);
    assert!(!session.is_animating());

    session.act(&Action::Advance);
    assert!(session.is_animating(), "the step started it");
    session.tick(Duration::from_millis(120));
    assert_eq!(sample(&session, middle), GREEN);

    // Go there and stop -- and the picture is there before any time passes,
    // which is what a page of a PDF is made from.
    session.act(&Action::Advance);
    assert_eq!(sample(&session, middle), BLUE, "sought, with no tick in between");
    session.tick(Duration::from_secs(1));
    assert_eq!(sample(&session, middle), BLUE, "and stopped");

    // A step about something else leaves the video alone.
    session.act(&Action::Advance);
    session.tick(Duration::from_millis(100));
    assert_eq!(sample(&session, middle), BLUE);

    // Sought, and not started: playing or stopped, it stays as it was.
    session.act(&Action::Advance);
    session.tick(Duration::from_secs(1));
    assert_eq!(sample(&session, middle), RED);

    // Back over the step that says nothing, onto the one that says "0.25 and
    // stop": a cue is carried out on the way in, from either direction.
    session.act(&Action::Retreat);
    assert_eq!(sample(&session, middle), RED, "`show` still says nothing about it");
    session.act(&Action::Retreat);
    assert_eq!(sample(&session, middle), BLUE);
    // And back onto "play": it runs, from where it is.
    session.act(&Action::Retreat);
    assert!(session.is_animating());
    let said = session.take_notes();
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn a_step_about_something_else_leaves_a_hand_stepped_video_where_it_is() {
    // The film is stopped on the frame the presenter stepped to, and the next
    // press reveals a label. The label must not cost them the frame.
    let Some((mut session, middle)) = stepped("hand", vec![show("note"), hold()]) else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.act(&Action::StepVideo { frames: 1 });
    session.tick(Duration::ZERO);
    assert_eq!(sample(&session, middle), GREEN);
    session.act(&Action::Advance);
    session.act(&Action::Advance);
    session.act(&Action::Retreat);
    session.tick(Duration::from_millis(500));
    assert_eq!(sample(&session, middle), GREEN);
}

#[test]
fn a_step_sets_a_videos_speed() {
    let Some((mut session, middle)) =
        stepped("cue-speed", vec![play("clip").speed("clip", 0.5), hold().speed("clip", 2.0)])
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.act(&Action::Advance);
    session.tick(Duration::from_millis(150));
    assert_eq!(sample(&session, middle), RED, "150 ms at half speed is 75 of the video's");
    session.act(&Action::Advance);
    session.tick(Duration::from_millis(20));
    assert_eq!(sample(&session, middle), GREEN, "and twenty more at twice is 115");
}

#[test]
fn a_step_names_one_video_where_a_key_means_all_of_them() {
    // Two clips, and two *files*: the same path placed twice is one video
    // shown in two places -- it has one texture -- which is a different thing
    // from two videos and is not what this is about.
    let (root, path) = frames("one-of-two", &[RED, GREEN, BLUE]);
    let other = root.join("other");
    std::fs::create_dir_all(&other).expect("a second directory");
    for entry in std::fs::read_dir(root.join(&path)).expect("the first clip").flatten() {
        std::fs::copy(entry.path(), other.join(entry.file_name())).expect("a copy");
    }
    let clip = |name: &str, from: &str, x: f64| {
        place(Top + Left)
            .at(inches(x), inches(2.0))
            // The tag is round a box with the video inside it, which is where
            // an author's tag often is.
            .body(tag(name, boxed().body(video(from).width(inches(4.0)).fps(10.0))))
    };
    let built = slide(content![clip("left", &path, 2.0), clip("right", "other", 9.0)])
        .step(seek("right", 0.25))
        .step(play("left"));
    let compiled = compile_slides(&[built], &root);
    if compiled.is_empty() {
        stage_testkit::skip("could not compile");
        return;
    }
    let mut session = Session::new(compiled);
    assert_eq!(session.videos(), 2);
    // Four inches wide from two and from nine, on a page drawn 640 across.
    let (left, right) = ((160, 120), (440, 120));
    assert_eq!((sample(&session, left), sample(&session, right)), (RED, RED));

    session.act(&Action::Advance);
    assert_eq!((sample(&session, left), sample(&session, right)), (RED, BLUE));

    session.act(&Action::Advance);
    session.tick(Duration::from_millis(120));
    assert_eq!((sample(&session, left), sample(&session, right)), (GREEN, BLUE));
}

#[test]
fn a_cue_for_something_that_is_not_a_video_or_not_a_time_is_said() {
    // §34, §35: none of these can be refused by a type.
    let (root, path) = frames("bad-cue", &[RED, GREEN, BLUE]);
    let body = || {
        content![
            place(Top + Left)
                .at(inches(2.0), inches(2.0))
                .body(tag("clip", video(path.clone()).width(inches(4.0)).fps(10.0))),
            place(Top + Left).at(inches(2.0), inches(7.0)).body(tag("note", "a label")),
        ]
    };
    for (step, about) in [
        (play("note"), "is not a video"),
        (seek("clip", -1.0), "not a time in a video"),
        (seek("clip", f64::NAN), "not a time in a video"),
        (hold().speed("clip", 0.0), "not a speed"),
        (play("nowhere"), "not on this slide"),
    ] {
        let compiled = compile_slides(&[slide(body()).step(step.clone().play("clip"))], &root);
        if compiled.is_empty() {
            stage_testkit::skip("could not compile");
            return;
        }
        let said: Vec<String> =
            compiled.diagnostics.items().iter().map(|d| d.message.clone()).collect();
        assert_eq!(said.len(), 1, "{about}: {said:?}");
        assert!(said[0].contains(about), "{said:?}");
        // And the part of the step that was right still happens.
        let mut session = Session::new(compiled);
        session.act(&Action::Advance);
        session.tick(Duration::from_millis(120));
        assert_eq!(sample(&session, (160, 120)), GREEN, "{about}: the video still plays");
    }
}

#[test]
fn a_file_is_sent_to_the_time_a_step_names() {
    // The same step over the two decoders: what `seek` lands on is a matter of
    // time and the film, and not of what is decoding it.
    if film().is_none() {
        return;
    }
    let root = example_assets();
    // A row of points across the picture: the wave has reached some of them
    // by 1.4 s, and a single point may be one it has not.
    let across = |session: &Session| -> Vec<[u8; 4]> {
        (0..8).map(|n| sample(session, (90 + n * 20, 110))).collect()
    };
    let seen: Vec<Vec<[u8; 4]>> = ["wavefield.mp4", "frames"]
        .iter()
        .map(|name| {
            let built = slide(content![
                place(Top + Left)
                    .at(inches(2.0), inches(2.0))
                    .body(tag("film", video(*name).width(inches(4.0)).fps(12.0))),
            ])
            .step(seek("film", 1.4).pause("film"));
            let mut session = Session::new(compile_slides(&[built], &root));
            let before = across(&session);
            session.act(&Action::Advance);
            let after = across(&session);
            let moved = before
                .iter()
                .zip(&after)
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 40))
                .count();
            assert!(moved >= 2, "`{name}` did not move: {before:?} then {after:?}");
            after
        })
        .collect();
    for (file, frame) in seen[0].iter().zip(&seen[1]) {
        let close = file.iter().zip(frame).all(|(a, b)| a.abs_diff(*b) <= 24);
        assert!(close, "the file and its frames at 1.4 s: {seen:?}");
    }
}

// --- arriving on a step other than by stepping onto it -----------------------
//
// A cue is an instruction carried on the step that gave it, so a film is
// wherever the cues *so far* have left it. Stepping forward carries each out in
// turn. Every other way of landing on a step -- back from the next slide, a
// `resume:` line, a key that jumps -- used to carry out the landing step's and
// none before it.

/// The stepped clip, with a slide after it to come back from.
fn stepped_and_then(name: &str, steps: Vec<stage_doc::Step>) -> Option<(Session, (u32, u32))> {
    let (root, path) = frames(name, &[RED, GREEN, BLUE]);
    let mut built = slide(content![
        place(Top + Left)
            .at(inches(2.0), inches(2.0))
            .body(tag("clip", video(path).width(inches(4.0)).fps(10.0))),
        place(Top + Left).at(inches(2.0), inches(7.0)).body(tag("note", "a label")),
    ]);
    for step in steps {
        built = built.step(step);
    }
    let after = slide(content![place(Top + Left).at(inches(2.0), inches(2.0)).body("Next")]);
    let compiled = compile_slides(&[built, after], &root);
    if compiled.is_empty() {
        return None;
    }
    Some((Session::new(compiled), (160, 120)))
}

/// Play; go to the third frame and stop; show a label on it.
fn the_rehearsed_sentence() -> Vec<stage_doc::Step> {
    vec![play("clip"), seek("clip", 0.25).pause("clip"), show("note")]
}

#[test]
fn coming_back_from_the_next_slide_finds_the_film_where_the_steps_left_it() {
    // The label is about the frame the film was stopped on. Back from the next
    // slide it was over frame nought: the step landed on says nothing about
    // the film, and the two that do were never carried out.
    let Some((mut session, middle)) = stepped_and_then("arrive-back", the_rehearsed_sentence())
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    assert_eq!(sample(&session, middle), BLUE, "forward: the third frame, held");
    session.act(&Action::Advance);
    assert_eq!(session.slide(), 1);

    session.act(&Action::Retreat);
    assert_eq!((session.slide(), session.state()), (0, 3), "onto the label");
    assert_eq!(sample(&session, middle), BLUE, "and the frame it is a label for");
    session.tick(Duration::from_secs(1));
    assert_eq!(sample(&session, middle), BLUE, "stopped there, as it was");
}

#[test]
fn a_deck_reopened_on_a_step_finds_the_film_where_the_steps_left_it() {
    // What `--at 1.4` does, which under `stage watch` is every save: the
    // author adjusting the label was shown it over the wrong frame each time.
    let Some((mut session, middle)) = stepped_and_then("arrive-at", the_rehearsed_sentence())
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.open_at(0, 3);
    assert_eq!(sample(&session, middle), BLUE);
    assert!(!session.is_animating(), "and not running");

    // Reopened on the step that sets it going, it is going -- from the start,
    // since no time is known to have passed.
    session.open_at(0, 1);
    assert!(session.videos_here().all(stage_video::Player::is_playing));
    assert!(session.videos_here().all(|film| film.at() == Duration::ZERO));
    assert_eq!(sample(&session, middle), RED);
}

#[test]
fn a_film_an_earlier_step_set_running_is_running_on_arrival() {
    // The other half: not only where it is, but whether it runs. No time
    // passes between the cues, because none can be known.
    let Some((mut session, middle)) =
        stepped_and_then("arrive-running", vec![seek("clip", 0.15).play("clip"), show("note")])
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    session.act(&Action::NextSlide);
    session.act(&Action::Retreat);
    assert_eq!((session.slide(), session.state()), (0, 2));
    assert!(session.is_animating(), "the first step started it");
    assert_eq!(sample(&session, middle), GREEN, "from where that step sent it");
}

#[test]
fn jumping_to_the_top_of_a_slide_puts_its_film_back_as_the_deck_placed_it() {
    // Arriving on the first state is arriving with no cues carried out: the
    // film as the slide opens on it, not wherever the steps had taken it.
    let Some((mut session, middle)) = stepped_and_then("arrive-top", the_rehearsed_sentence())
    else {
        stage_testkit::skip("could not compile");
        return;
    };
    for _ in 0..3 {
        session.act(&Action::Advance);
    }
    assert_eq!(sample(&session, middle), BLUE);
    session.act(&Action::FirstSlide);
    assert_eq!((session.slide(), session.state()), (0, 0));
    assert_eq!(sample(&session, middle), RED);
    assert!(!session.is_animating());
}
