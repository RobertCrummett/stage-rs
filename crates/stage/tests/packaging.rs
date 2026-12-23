//! `<deck> package <dir>`, end to end (§28, §57).
//!
//! A built deck is an executable and presenting must not require a toolchain,
//! so the unit that travels is the executable plus what it reads. The runtime
//! works out what that unit *is* (`stage_runtime::package::manifest`, which has
//! its own tests); this is the half that touches the disk — makes the directory,
//! copies the files, writes the note, and decides the exit code.
//!
//! That half had none. It is also the half where a mistake is expensive in a way
//! a wrong pixel is not: a package that quietly leaves a figure behind is
//! discovered on somebody else's machine, ten minutes before a talk.
//!
//! The three cases are the three answers it can give: it worked, the directory
//! could not be made, and something the deck names is not there to copy.

use stage::prelude::*;

/// A scratch directory of this test's own, emptied first.
fn scratch(name: &str) -> std::path::PathBuf {
    let at = std::env::temp_dir().join("stage-packaging-tests").join(name);
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).expect("a scratch directory");
    at
}

/// A one-slide deck with one figure, resolving against `root`.
///
/// No fonts named, so this says nothing about Arial and runs the same on a
/// machine that has none — what is under test is the copying, and a deck without
/// a figure would not exercise it at all.
fn deck_with_a_figure(root: &std::path::Path) -> Deck {
    Deck::new().title("packaged").assets(root.to_path_buf()).slide(content![
        place(Top + Left).at(inches(1.0), inches(1.0)).body(image("mark.png").width(inches(2.0))),
    ])
}

/// Puts a committed figure where a deck can name it.
///
/// Copied rather than pointed at, so that the "a deleted asset" case below can
/// delete it without touching the repository.
fn with_a_figure(at: &std::path::Path) -> std::path::PathBuf {
    let figure = at.join("mark.png");
    std::fs::copy(stage_testkit::figure("mark.png"), &figure).expect("copying the figure");
    figure
}

/// A deck with no programs whose own directory is `at`, which is also where
/// [`deck_with_a_figure`] keeps its figure: the plainest layout there is.
fn beside(at: &std::path::Path) -> stage::driver::Travels<'_> {
    stage::driver::Travels { programs: &[], deck_root: at }
}

#[test]
fn a_package_holds_the_executable_and_every_asset() {
    let at = scratch("good");
    with_a_figure(&at);
    let into = at.join("package");

    let deck = deck_with_a_figure(&at);
    let compiled = deck.compile();
    let code = stage::driver::package(
        &compiled,
        "packaged",
        &beside(&at),
        into.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 0, "packaging a deck with one figure should succeed");

    // The executable, under the name it already has. Under `cargo test` that is
    // this test binary, which is exactly the point: `package` copies whatever is
    // running, because that is what a built deck is.
    let exe = std::env::current_exe().expect("a test binary knows where it is");
    let name = exe.file_name().expect("it has a name");
    assert!(into.join(name).is_file(), "the presentation itself did not travel");

    // The figure, beside the executable -- because this deck keeps its figures
    // in its own directory, so that is where a copy of it will look (§28). A
    // deck that keeps them under `assets/` is the test at the end of this file.
    assert!(into.join("mark.png").is_file(), "the figure did not travel");

    // And the note, for whoever opens the directory rather than the terminal.
    let note = std::fs::read_to_string(into.join("READ ME.txt")).expect("a note was written");
    assert!(note.contains("packaged"), "the note should name the talk: {note}");
}

#[test]
fn a_directory_that_cannot_be_made_is_reported_rather_than_half_written() {
    let at = scratch("blocked");
    with_a_figure(&at);

    // A *file* where the package directory should go, which is the ordinary way
    // this fails: a path typed with a name already taken.
    let into = at.join("package");
    std::fs::write(&into, "not a directory").expect("writing the obstruction");

    let deck = deck_with_a_figure(&at);
    let compiled = deck.compile();
    let code = stage::driver::package(
        &compiled,
        "packaged",
        &beside(&at),
        into.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 1, "a package that could not be made must not report success");
    // And the obstruction is untouched, rather than having been written over.
    let left = std::fs::read_to_string(&into).expect("the obstruction is still a readable file");
    assert_eq!(left, "not a directory");
}

#[test]
fn an_asset_that_is_not_there_fails_the_package() {
    let at = scratch("missing");
    let figure = with_a_figure(&at);
    let into = at.join("package");

    let deck = deck_with_a_figure(&at);
    let compiled = deck.compile();
    // Deleted *after* compiling, which is the case that matters: the deck has
    // the figure's pixels in hand and would present perfectly, so nothing except
    // the manifest can tell that the package would be incomplete.
    std::fs::remove_file(&figure).expect("deleting the figure");

    let code = stage::driver::package(
        &compiled,
        "packaged",
        &beside(&at),
        into.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 1, "a package missing a figure must not report success");
    assert!(!into.join("mark.png").is_file(), "and the figure is not there");
    // The rest of the package is still written, so a presenter can see what did
    // travel and put the missing file in by hand.
    let exe = std::env::current_exe().expect("a test binary knows where it is");
    assert!(into.join(exe.file_name().expect("a name")).is_file());
}

/// A deck that keeps its figures in a directory of their own and runs a
/// program, which is how every deck in `examples/` that has a figure is
/// written.
const WITH_ITS_OWN_ASSETS: &str = r#"
use stage::prelude::*;

fn main() -> ExitCode {
    Deck::new()
        .title("packaged")
        .assets(deck_root!().join("assets"))
        .program(
            Program::new("python")
                .arg(deck_root!().join("solver.py").to_string_lossy().into_owned()),
        )
        .slide(content![
            place(Top + Left).at(inches(1.0), inches(1.0)).body(image("mark.png").width(inches(2.0))),
        ])
        .run()
}
"#;

/// The claim itself: copy the package, run it there, and it finds everything.
///
/// Every other test here asks whether the files were *written*. None asked
/// whether the packaged deck could *read* them, and it could not: a deck that
/// says `.assets(deck_root!().join("assets"))` looks under `assets/` beside
/// itself, and its figures were written beside the executable instead -- under
/// a line saying the package would run with nothing else installed. The tests
/// passed because their deck kept its figure in its own directory, the one
/// layout where the two places are the same.
///
/// So this builds a real deck, packages it through its own command line, and
/// asks the *copy* what it can see, from the copy's own directory.
#[test]
fn a_packaged_deck_finds_its_assets_from_where_it_was_copied_to() {
    let at = scratch("travels");
    std::fs::create_dir_all(at.join("assets")).expect("the deck's assets directory");
    with_a_figure(&at.join("assets"));
    std::fs::write(at.join("solver.py"), "# the deck's program\n").expect("writing the script");
    let source = at.join("talk.rs");
    std::fs::write(&source, WITH_ITS_OWN_ASSETS).expect("writing the deck");

    let built = match stage::toolchain::build(&source, &[]) {
        Ok(built) => built,
        Err(complaint) => panic!("build failed: {complaint}"),
    };
    let into = at.join("package");
    let packaged = std::process::Command::new(&built)
        .arg("package")
        .arg(&into)
        .output()
        .expect("the deck that was just built runs");
    let said = String::from_utf8_lossy(&packaged.stdout).into_owned();
    assert!(packaged.status.success(), "packaging failed:\n{said}");

    // Where the copy will look, not where the deck named it from.
    assert!(into.join("assets").join("mark.png").is_file(), "the figure is not under assets/");
    // And the program's script, which was no part of a package at all.
    assert!(into.join("solver.py").is_file(), "the program's script did not travel");
    // The interpreter cannot be copied, so it is asked for -- and the package
    // must not claim to need nothing.
    assert!(said.contains("install `python` there"), "{said}");
    assert!(!said.contains("with nothing else installed"), "{said}");

    // Now the copy, from its own directory, with the original's figure gone so
    // that nothing but the package can be answering.
    std::fs::remove_file(at.join("assets").join("mark.png")).expect("removing the original");
    let name = built.file_name().expect("the deck has a name");
    let checked = std::process::Command::new(into.join(name))
        .arg("check")
        .current_dir(&into)
        .output()
        .expect("the packaged deck runs");
    let said = String::from_utf8_lossy(&checked.stdout).into_owned();
    assert!(checked.status.success(), "the packaged deck does not check cleanly:\n{said}");
    assert!(!said.contains("  missing: "), "the packaged deck cannot find a figure:\n{said}");
    assert!(said.contains("assets: 1 file(s)"), "it should see its one figure:\n{said}");
}

/// A deck whose assets are not under it is refused, before anything is written.
///
/// `deck_root!().join("../assets")` is how `examples/demo` shares the examples'
/// figures. A copy of it would look *outside* whatever directory it was copied
/// into, so there is no place in a package to put them; writing them somewhere
/// and reporting success is the failure the test above is about.
#[test]
fn assets_that_are_not_under_the_deck_refuse_the_package() {
    let at = scratch("outside");
    with_a_figure(&at);
    let deck_root = at.join("deck");
    std::fs::create_dir_all(&deck_root).expect("the deck's own directory");
    let into = at.join("package");

    let deck = deck_with_a_figure(&at);
    let compiled = deck.compile();
    let travels = stage::driver::Travels { programs: &[], deck_root: &deck_root };
    let code = stage::driver::package(
        &compiled,
        "packaged",
        &travels,
        into.to_str().expect("a utf-8 path"),
        0,
    );
    assert_eq!(code, 1, "a package the deck could not read must not report success");
    assert!(!into.exists(), "and nothing was written that somebody might then copy");
}
