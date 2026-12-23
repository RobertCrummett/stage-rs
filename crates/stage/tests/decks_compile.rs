//! Every standalone deck in `examples/` still type-checks (§58, §35).
//!
//! A deck is a Rust program built with `rustc` against the `stage` rlib, not a
//! cargo example, which is what makes it a deck rather than a special kind of
//! test. It is also what lets one rot: nothing in the workspace compiles
//! `examples/01-hello.rs` or `examples/playground.rs`, so an API change that
//! breaks them breaks them quietly, and the next person to find out is somebody
//! following the README.
//!
//! That is not hypothetical. A tutorial deck written for this project's first
//! user chained `text("a").size(..).text("b")`, which the API has never had —
//! runs compose with `+` — and the file was handed over without ever being put
//! through a compiler. It failed on the first line the reader would have run.
//!
//! # Type-checking, not building
//!
//! `--emit=metadata` stops after analysis: no codegen, no linking, one small
//! `.rmeta` thrown away. It catches everything this is a guard against — a
//! renamed builder, a changed signature, a moved item — in about a fifth of a
//! second per deck, so the gate does not get slower in exchange.
//!
//! # And then what it looks like
//!
//! `check` catches a figure that is not there, a symbol the notation does not
//! know and a block placed off the page. It does not catch a glyph moving two
//! pixels, a paragraph breaking one word later or a box drawn a shade darker --
//! which is what an engine change usually does to a deck, and what §36 asks to
//! be caught. The demonstration deck has always been compared against committed
//! images, through `stage::regression`, which needs a deck it can *link*. These
//! are single files with a `main`, so they could not be, and for most of the
//! project's life the ladder a newcomer learns from was the least-watched thing
//! in the repository.
//!
//! So each built deck is also asked to `render`, and every state it writes is
//! compared with `tests/golden/reference/examples/<deck>-<n>.png`. The images
//! come from the deck's own executable through its own command line, which is
//! the thing a reader of the examples runs -- there is no second path that
//! could agree with itself.
//!
//! Accepting a change is the same as everywhere else, and so is the warning:
//!
//! ```text
//! UPDATE_GOLDEN=1 cargo test -p stage --test decks_compile
//! ```
//!
//! and then **look at** what was written.
//!
//! # It is a guard, not a fix
//!
//! Both decks compile today. The point is that they cannot stop compiling
//! without somebody being told.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where cargo put the rlibs this test was linked against.
///
/// Derived from the test binary's own location rather than from a profile name:
/// this file has no way to know whether it is being run under `debug`,
/// `release`, or a custom profile, and guessing wrong would make the test pass
/// by finding nothing.
fn deps() -> PathBuf {
    let exe = std::env::current_exe().expect("a test binary knows where it is");
    exe.parent().expect("and it is in a directory").to_path_buf()
}

/// The `stage` rlib to build the decks against.
///
/// Newest wins. A `deps` directory accumulates rlibs from previous builds with
/// different metadata hashes, and `--extern stage` with no path refuses to
/// choose between them — the same ambiguity a person hits running the command
/// from the README after a dependency changes.
fn stage_rlib(deps: &Path) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(deps).ok()? {
        let path = entry.ok()?.path();
        let name = path.file_name()?.to_string_lossy().into_owned();
        if !(name.starts_with("libstage-") && name.ends_with(".rlib")) {
            continue;
        }
        let when = path.metadata().ok()?.modified().ok()?;
        if best.as_ref().is_none_or(|(seen, _)| when > *seen) {
            best = Some((when, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Every `.rs` file directly inside `examples/`.
///
/// Read from the directory rather than listed here, so a deck added tomorrow is
/// covered without anybody remembering to add it — which is the failure this
/// test exists to prevent, one level up.
fn decks() -> Vec<PathBuf> {
    let examples = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut found: Vec<PathBuf> = std::fs::read_dir(examples)
        .expect("the examples directory is part of the repository")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension()? == "rs").then_some(path)
        })
        .collect();
    found.sort();
    found
}

#[test]
fn every_example_deck_still_type_checks() {
    let deps = deps();
    let Some(rlib) = stage_rlib(&deps) else {
        panic!("no libstage-*.rlib in {}, so this asserted nothing", deps.display());
    };
    let out = std::env::temp_dir().join("stage-deck-compile-check");
    std::fs::create_dir_all(&out).expect("a temporary directory to throw metadata into");

    let decks = decks();
    assert!(!decks.is_empty(), "no example decks were found, so this asserted nothing");

    for deck in &decks {
        let started = std::time::Instant::now();
        let output = Command::new("rustc")
            .args(["--edition", "2024", "--emit", "metadata"])
            .arg("-L")
            .arg(format!("dependency={}", deps.display()))
            .arg("--extern")
            .arg(format!("stage={}", rlib.display()))
            .arg("--out-dir")
            .arg(&out)
            .arg(deck)
            .output()
            .expect("rustc built this test, so rustc is on the path");

        assert!(
            output.status.success(),
            "{} no longer compiles against the current API:\n{}",
            deck.display(),
            String::from_utf8_lossy(&output.stderr),
        );
        println!("{}: ok in {:?}", deck.display(), started.elapsed());
    }
}

/// Where the examples are, which is where their assets resolve from (§28).
fn examples() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
}

/// Where a deck built *by this test* goes: cargo's temporary directory.
///
/// It used to be beside the source, because that is where a deck built by
/// hand goes and where `deck_root!()` then finds its assets. But beside the
/// source is also where somebody's own build is. `stage run
/// examples/07-maths.rs` -- the command the README gives -- leaves
/// `examples/07-maths.exe`, and this test wrote over it and then swept it up,
/// so the gate deleted the reader's deck on every run; and a deck open under
/// `stage watch` holds its executable, so the gate failed to link (`LNK1104`)
/// for as long as somebody was looking at an example.
///
/// The assets still resolve, by the rule `deck_root!()` already has: an
/// executable inside a Cargo `target` directory is a deck under development,
/// and its root is the directory it was *written* in. [`built_here`] says
/// which that is.
fn out_of_the_way() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("example-decks")
}

/// A `rustc` that builds one example into [`out_of_the_way`], as a deck whose
/// own directory is `examples/`.
///
/// `deck_root!()` reads `CARGO_MANIFEST_DIR` when the deck is compiled, and
/// falls back to it for an executable in a `target` directory. Under `cargo
/// test` that variable is inherited and names *this* crate, so it is set here
/// to what a single-file deck's directory actually is.
fn built_here(deps: &Path, rlib: &Path, deck: &Path) -> Command {
    let mut rustc = Command::new("rustc");
    rustc
        .env("CARGO_MANIFEST_DIR", examples())
        // Unoptimised: this builds every deck in `examples/` and runs each,
        // and a deck's own code is structure-building rather than arithmetic.
        .args(["--edition", "2024", "-Copt-level=0"])
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("stage={}", rlib.display()))
        .arg("--out-dir")
        .arg(out_of_the_way())
        .arg(deck);
    rustc
}

#[test]
fn every_example_deck_runs_and_reports_nothing_wrong() {
    // Type-checking is not enough for an *example*. A deck that names a figure
    // which is not there, an equation with a symbol the notation does not
    // know, or a block placed off the page compiles perfectly and then fails
    // in front of the person following it. `check` is the command that answers
    // all three, so this runs it.
    //
    // Twenty seconds for the whole set, against a fifth of a second each for
    // the type-check above. Both are kept: the fast one runs anywhere, and
    // this one needs the fonts.
    let deps = deps();
    let Some(rlib) = stage_rlib(&deps) else {
        panic!("no libstage-*.rlib in {}, so this asserted nothing", deps.display());
    };
    let out = out_of_the_way();
    std::fs::create_dir_all(&out).expect("a directory under cargo's own to build into");

    for deck in &decks() {
        let stem = deck.file_stem().expect("a deck has a name").to_string_lossy().into_owned();
        let built = built_here(&deps, &rlib, deck)
            .output()
            .expect("rustc built this test, so rustc is on the path");
        assert!(
            built.status.success(),
            "{} does not compile:\n{}",
            deck.display(),
            String::from_utf8_lossy(&built.stderr),
        );

        let exe = [out.join(format!("{stem}.exe")), out.join(&stem)]
            .into_iter()
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("rustc wrote no executable for {}", deck.display()));

        // Bounded, because `output()` is not. A deck that wedges -- in a display
        // driver, in a decoder, waiting on a pipe -- would otherwise stop the
        // gate for the life of the machine with nothing said (§30 records that
        // happening for real).
        //
        // From `examples/`, so a deck that names no assets directory at all
        // -- and so resolves against the working directory when it is run out
        // of a `target` -- sees what it would have seen built beside its source.
        let ran =
            output_within(Command::new(&exe).current_dir(examples()).arg("check"), DECK_WITHIN)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
        let said = String::from_utf8_lossy(&ran.stdout).into_owned();

        // And every state, as a picture, while the executable is still here.
        // Looked at further down, once it is known that this machine can say
        // anything about them.
        let pictures = pictures_of(&exe, &stem, PICTURE_WIDTH);
        let full = AT_FULL_SIZE.contains(&stem.as_str()).then(|| pictures_of(&exe, &stem, 1920));

        // Swept up, though it is in nobody's way where it is now: twenty
        // executables with the engine linked into each is a few hundred
        // megabytes that `cargo clean` would otherwise be the only way to
        // get back. `stage build` leaves its executable on purpose -- that is
        // the deliverable -- but a test's is nobody's.
        let _ = std::fs::remove_file(&exe);
        let _ = std::fs::remove_file(out.join(format!("{stem}.pdb")));

        // **Before the font gate**, because neither of these depends on the
        // fonts. `check` fails on errors and on assets that would not travel,
        // and a substituted face is a warning that does not touch either -- so
        // gating them behind "every requested face resolved exactly" meant a
        // machine without Arial ran every deck, looked at nothing, and reported
        // seventeen passes. A deck that panics on startup is the case that
        // matters: it says nothing about fonts at all, so it took the skip.
        assert!(ran.status.success(), "{stem}: check exited {:?}\n{said}", ran.status.code());
        assert!(!said.contains("  missing: "), "{stem}: an asset would not travel\n{said}");

        // A film this machine has no decoder for is a fact about the machine —
        // a Windows N edition without the Media Feature Pack — and the deck
        // says so and opens, which is exactly what it should do and is not
        // "nothing wrong". Only those words stand a deck down: a film that
        // will not play for any other reason is a failure below.
        if said.contains("this machine has no") {
            stage_testkit::skip(format!("{stem} names a film, and this machine has no decoder"));
            continue;
        }

        // The rest does depend on them. "nothing wrong" counts a substituted
        // face as a diagnostic, and "nothing odd" is an audit of what is on the
        // page — which moves when the metrics do.
        if !said.contains("fonts: every requested face resolved exactly") {
            stage_testkit::skip(format!("{stem} has no exact fonts here"));
            continue;
        }
        assert!(
            said.contains("nothing wrong:"),
            "{stem}: a figure, font or equation did not resolve\n{said}",
        );
        assert!(
            said.contains("nothing odd:"),
            "{stem}: something is off the page, or a name has nothing under it\n{said}",
        );
        // What it looks like (§36). After the gates above, because a
        // substituted face moves every glyph and a film with no decoder is an
        // empty rectangle: neither is a picture this machine can vouch for.
        let states = match pictures {
            Ok(pictures) => still_looks_as_it_did(&stem, deck, &pictures),
            Err(why) => panic!("{stem}: `render` failed: {why}"),
        };
        match full {
            Some(Ok(pictures)) => {
                still_looks_as_it_did(&format!("full/{stem}"), deck, &pictures);
            }
            Some(Err(why)) => panic!("{stem}: `render` at full size failed: {why}"),
            None => {}
        }
        println!("{stem}: ok, {states} state(s) as committed");
    }
}

/// How wide a state is rendered for comparison.
///
/// `stage::regression::REFERENCE_WIDTH`, for its reasons: wide enough that a
/// wrong line break or a moved figure is unmistakable, small enough that
/// seventy of them are worth committing.
const PICTURE_WIDTH: u32 = stage::regression::REFERENCE_WIDTH;

/// The decks held at the size they are shown as well.
///
/// At [`PICTURE_WIDTH`] a letter is a few pixels across, and an accent beside
/// its letter, or a bead on a brace, is not in the picture to be compared.
const AT_FULL_SIZE: [&str; 3] = ["02-text", "07-maths", "19-plot-styles"];

/// Every state of a built deck, as its own `render` writes them.
///
/// Into cargo's temporary directory for this test, which is inside `target`
/// and so never beside anything a person reads. Cleared first: a deck that
/// used to have five states and now has four must not be found to have five.
fn pictures_of(exe: &Path, stem: &str, width: u32) -> Result<Vec<stage_testkit::Rgba>, String> {
    let into = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("example-pictures")
        .join(format!("{stem}-{width}"));
    let _ = std::fs::remove_dir_all(&into);
    std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
    let prefix = into.join("state");

    let ran = output_within(
        Command::new(exe).current_dir(examples()).arg("render").arg(&prefix).arg(width.to_string()),
        DECK_WITHIN,
    )?;
    if !ran.status.success() {
        return Err(format!(
            "it exited {:?}\n{}{}",
            ran.status.code(),
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        ));
    }

    // `state1.png`, `state2.png`, ... until one is not there.
    let mut pictures = Vec::new();
    loop {
        let path = into.join(format!("state{}.png", pictures.len() + 1));
        let Ok(bytes) = std::fs::read(&path) else { break };
        let image = stage_image::png::decode(&bytes)
            .map_err(|e| format!("{} is not a PNG this can read: {e}", path.display()))?;
        pictures.push(image.into());
    }
    if pictures.is_empty() {
        return Err("it reported success and wrote no pictures".to_string());
    }
    Ok(pictures)
}

/// Compares a deck's states with the committed ones, and says how many.
///
/// Exactly, except where the picture is not this project's to reproduce: a
/// compressed film is decoded by the operating system, and two machines'
/// decoders agree to a few levels rather than to the bit (`runtime/tests/
/// video.rs` measures it). A deck that names one is held to a channel
/// tolerance over any area -- which still fails on a glyph, since text is the
/// highest-contrast thing on a slide and a moved one differs by far more.
fn still_looks_as_it_did(stem: &str, deck: &Path, pictures: &[stage_testkit::Rgba]) -> usize {
    use stage_testkit::Tolerance;

    let source = std::fs::read_to_string(deck).unwrap_or_default();
    let tolerance =
        if source.contains(".mp4\"") { Tolerance::new(24, 1.0) } else { Tolerance::EXACT };

    let mut wrong = Vec::new();
    for (index, picture) in pictures.iter().enumerate() {
        let name = format!("examples/{stem}-{}", index + 1);
        // Before the comparison, and therefore before `UPDATE_GOLDEN` would
        // write it: see [`drew_nothing`].
        if drew_nothing(picture) {
            wrong.push(format!(
                "{name}: nothing was drawn -- every pixel is one colour. A reference written \
                 from this would record the fault rather than catch it."
            ));
            continue;
        }
        if let Err(why) = stage_testkit::check_golden(&name, picture, tolerance) {
            wrong.push(why);
        }
    }
    assert!(wrong.is_empty(), "{stem} does not look as it did:\n\n{}", wrong.join("\n\n"));

    // A state that went away is a difference too, and comparing the states
    // there are cannot see it. Not when accepting: the stale image is then
    // somebody's to delete, having looked.
    let beyond = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/reference/examples")
        .join(format!("{stem}-{}.png", pictures.len() + 1));
    assert!(
        stage_testkit::update_mode() || !beyond.is_file(),
        "{stem} has {} state(s) and a reference for one more ({}): a state has gone",
        pictures.len(),
        beyond.display()
    );
    pictures.len()
}

/// Whether a state came out as one flat colour: a page with nothing on it.
///
/// `stage::regression::check_slides` has had this guard since a golden written
/// from a blank page passed for as long as it took somebody to open the file,
/// and this path -- the same comparison, for the decks a newcomer reads -- did
/// not. Under `UPDATE_GOLDEN` nothing compares anything, so a deck that drew
/// nothing would have been *accepted* as what it is meant to look like.
///
/// One colour rather than "the page's background", because all this has is the
/// picture; no slide in `examples/` is a blank page on purpose.
fn drew_nothing(picture: &stage_testkit::Rgba) -> bool {
    let mut pixels = picture.pixels.as_chunks::<4>().0.iter();
    let Some(first) = pixels.next() else { return true };
    pixels.all(|pixel| pixel == first)
}

#[test]
fn a_blank_page_is_not_accepted_as_a_reference() {
    let flat = |colour: [u8; 4]| {
        let pixels = colour.iter().copied().cycle().take(8 * 6 * 4).collect();
        stage_testkit::Rgba::new(8, 6, pixels).expect("an 8 x 6 picture")
    };
    // Black, white, or any page fill at all: nothing was drawn on it.
    assert!(drew_nothing(&flat([0, 0, 0, 255])));
    assert!(drew_nothing(&flat([255, 255, 255, 255])));
    assert!(drew_nothing(&stage_testkit::Rgba::new(0, 0, Vec::new()).expect("no picture")));

    // One pixel of ink is a picture, and is the comparison's to judge.
    let mut drawn = flat([0, 0, 0, 255]);
    drawn.pixels[4 * 17] = 200;
    assert!(!drew_nothing(&drawn));
}

/// How long a built deck gets to answer `check`.
///
/// Two minutes, which is many times the slowest deck here (the stress deck's
/// hundred-odd megabytes of figures) and short enough that a wedged one is a
/// failed test rather than a gate that never returns.
const DECK_WITHIN: std::time::Duration = std::time::Duration::from_secs(120);

/// `Command::output()` with a deadline, which the standard library does not
/// offer.
///
/// The pipe is drained on a thread of its own rather than after the wait: a
/// child that fills a pipe blocks until somebody reads it, so polling for exit
/// while holding unread output is a deadlock rather than a timeout.
fn output_within(
    command: &mut Command,
    within: std::time::Duration,
) -> Result<std::process::Output, String> {
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start it: {e}"))?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());

    let deadline = std::time::Instant::now() + within;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(format!("cannot wait for it: {e}")),
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            return Err(format!("it has not finished after {} seconds", within.as_secs()));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Reads a child's pipe to its end on a thread of its own.
fn drain<R: std::io::Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    })
}
