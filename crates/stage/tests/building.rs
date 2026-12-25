//! `stage build`, end to end (§58).
//!
//! A deck is a Rust program, so building one is a `rustc` invocation — long,
//! naming a directory inside this repository, and producing errors about the
//! *engine* when it is slightly wrong. `stage build talk.rs` is that invocation
//! with the workable-out parts worked out.
//!
//! This builds a real deck and runs it, because every interesting thing here is
//! about the world: where the rlibs are, what rustc names the output, and
//! whether the result is something the operating system will actually execute.
//! A unit test of the argument list would assert that the code says what it
//! says.

use std::path::{Path, PathBuf};

/// A scratch directory of this test's own, emptied first.
fn scratch(name: &str) -> PathBuf {
    let at = std::env::temp_dir().join("stage-toolchain-tests").join(name);
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).expect("a scratch directory");
    at
}

/// The smallest deck there is, which is also the one the README hands out.
///
/// Read from the file rather than written out here, so that these tests build
/// the deck a reader would actually build. The file has a number in front of
/// it because `examples/` is a ladder now.
fn hello() -> String {
    let at = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/01-hello.rs"));
    std::fs::read_to_string(at).expect("examples/01-hello.rs is part of the repository")
}

#[test]
fn a_deck_builds_beside_its_source_and_runs() {
    let at = scratch("builds");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");

    let built = match stage::toolchain::build(&source, &[]) {
        Ok(built) => built,
        Err(complaint) => panic!("build failed: {complaint}"),
    };
    // Beside its source, which is where `deck_root!()` looks for assets and
    // what gets copied to the conference laptop (§28).
    assert_eq!(built.parent(), Some(at.as_path()), "built somewhere else: {}", built.display());
    assert!(built.is_file());

    // And the operating system will run it. On Windows that means rustc must
    // have named it `talk.exe`: a file called `talk` with no extension is not
    // executable there, which `-o` would have produced.
    let code = stage::toolchain::run(&source, &["check".to_string()]);
    assert_eq!(code, 0, "the built deck did not check cleanly");
}

/// The two ways of naming the wrong thing are both said plainly.
#[test]
fn what_is_not_a_deck_is_reported_rather_than_attempted() {
    let at = scratch("not-a-deck");

    let missing = at.join("nothing.rs");
    let complaint = stage::toolchain::build(&missing, &[]).unwrap_err();
    assert!(!complaint.is_the_deck(), "not a thing rustc could have said: {complaint}");
    assert!(complaint.to_string().contains("no such file"), "{complaint}");

    let wrong = at.join("notes.txt");
    std::fs::write(&wrong, "not a deck").expect("writing the file");
    let complaint = stage::toolchain::build(&wrong, &[]).unwrap_err();
    assert!(!complaint.is_the_deck(), "{complaint}");
    assert!(complaint.to_string().contains(".rs file"), "{complaint}");
}

/// A deck that does not compile fails with rustc's words and nothing else.
///
/// rustc has already said what is wrong, on the line that is wrong, which is
/// the whole reason a deck is Rust rather than markup (§15b). Anything added
/// after a good diagnostic is noise, so the error is exactly what rustc said —
/// which is also why it comes back as a value rather than going straight to the
/// terminal: this test can then read it, instead of the gate's output carrying
/// twenty lines of a deliberately broken build.
#[test]
fn a_broken_deck_leaves_the_diagnosis_to_rustc() {
    let at = scratch("broken");
    let source = at.join("talk.rs");
    let mut deck = hello();
    deck.push_str("\nfn _rot() { let _ = stage::prelude::text(\"x\").no_such_method(); }\n");
    std::fs::write(&source, deck).expect("writing the deck");

    let complaint = stage::toolchain::build(&source, &[]).unwrap_err();
    // The kind matters as much as the words: this is the one a watch loop waits
    // out rather than gives up on.
    assert!(complaint.is_the_deck(), "a broken deck is the deck's failure: {complaint}");
    let said = complaint.to_string();
    assert!(said.contains("no_such_method"), "rustc's own message: {said}");
    assert!(
        !said.contains("stage build") && !said.contains("cannot run"),
        "nothing of its own added on top: {said}"
    );
    assert!(
        !at.join("talk.exe").is_file() && !at.join("talk").is_file(),
        "a failed build must not leave an executable behind"
    );
}

/// Building over a deck that is *running* moves the old executable aside.
///
/// Windows refuses to overwrite a file something has open, so rebuilding while
/// presenting failed with a link error that named neither the presentation nor
/// the rebuild. This holds the file open the way a running deck does.
#[test]
fn a_held_executable_is_moved_aside_rather_than_failing_the_build() {
    let at = scratch("held");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("the first build");

    // Held open for reading, as a running process holds its own image.
    let holding = std::fs::File::open(&built).expect("holding it open");
    let again = stage::toolchain::build(&source, &[]);
    drop(holding);

    let again = match again {
        Ok(path) => path,
        Err(complaint) => panic!("rebuilding over a held executable failed: {complaint}"),
    };
    assert_eq!(again, built, "the new one lands at the same path");
}

/// The engine is found from this test binary's own location, not from a guess.
///
/// `stage` sits in `target/<profile>/` with its rlibs in a directory below,
/// whichever profile built it. Guessing "release" would silently build a deck
/// against a different engine than the one the tool came from.
#[test]
fn the_engine_is_found_beside_whatever_is_running() {
    let exe = std::env::current_exe().expect("a test binary knows where it is");
    let engine = stage::toolchain::engine().expect("this test was linked against one");
    assert!(engine.rlib.is_file(), "{engine:?}");
    // In the profile directory this test is in, and not some other build's.
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().expect("cargo's own directory");
    let within = exe.strip_prefix(target).expect("a test binary is inside it");
    let profile = target.join(within.components().next().expect("and in a profile"));
    assert!(engine.rlib.starts_with(&profile), "{engine:?} is not in {}", profile.display());
    // And the same walk the toolchain does finds a workspace from here.
    assert!(
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates")).is_dir(),
        "the staleness check has sources to compare against"
    );
}

/// A failed build leaves the previous executable where it was.
///
/// The old one has to be moved aside before the linker can write, and the usual
/// reason to rebuild is that the last build is *running* — which is the file it
/// would be reloaded from. Losing it to a typo would be a poor trade for the
/// convenience of not typing a rustc command.
#[test]
fn a_failed_build_does_not_cost_the_previous_executable() {
    let at = scratch("kept");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("the first build");
    let before = std::fs::metadata(&built).expect("it exists").len();

    std::fs::write(&source, "fn main() { this is not Rust }").expect("breaking the deck");
    assert!(stage::toolchain::build(&source, &[]).is_err(), "that should not compile");

    let after = std::fs::metadata(&built).expect("the old executable is still there").len();
    assert_eq!(before, after, "and is the same one");
    assert!(
        !at.join(format!("talk.old.{}{}", std::process::id(), std::env::consts::EXE_SUFFIX))
            .is_file(),
        "and nothing was left lying beside it"
    );
}

/// The watch loop's build is half the length and the same to run.
///
/// The claim `build_with` rests on: the *engine* is already an optimised rlib,
/// and a deck's own code is structure-building, so leaving it unoptimised buys
/// build time for nothing.
///
/// **Measured, and not asserted at all.** This used to check "only the
/// direction", on the grounds that a timing assertion with a threshold in it
/// fails on somebody else's machine for no reason — but a direction *is* a
/// threshold, of zero, and it is the tightest one there is. On this machine,
/// with the rest of the suite building decks beside it, the two came out at
/// 1.0928 s and 1.0892 s and the test failed while nothing was wrong. A linker
/// invocation is most of both numbers and the difference between them is a
/// fraction of what the scheduler does to either.
///
/// What is still asserted is not about time: both builds produce an executable,
/// and both of those executables `check` cleanly. The numbers are printed, which
/// is what §68 asks for and is where the claim is actually visible — the
/// difference is roughly a factor of two when the machine is quiet.
#[test]
fn an_unoptimised_deck_builds_faster_and_runs_the_same() {
    let at = scratch("speed");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");

    let timing = |optimise: bool| {
        // Once to warm anything cacheable, then the one that counts.
        let _ = stage::toolchain::build_with(&source, &[], optimise);
        let started = std::time::Instant::now();
        let exe = stage::toolchain::build_with(&source, &[], optimise).expect("the build");
        let built = started.elapsed();

        // The executable directly, not through `run`, which would build it
        // again and fold that back into the number being compared.
        //
        // Bounded, because `status()` is not: a deck that wedges would stop the
        // gate for the life of the machine with nothing said.
        let started = std::time::Instant::now();
        let status = status_within(
            std::process::Command::new(&exe).arg("check").stdout(std::process::Stdio::null()),
            DECK_WITHIN,
        )
        .unwrap_or_else(|e| panic!("running the built deck: {e}"));
        // The half of the claim that is not about time, and the one worth
        // asserting: both builds produce a deck that runs and checks cleanly.
        assert!(
            status.success(),
            "a deck built with optimise={optimise} did not check cleanly: {:?}",
            status.code()
        );
        (built, started.elapsed())
    };

    let (fast_build, fast_run) = timing(false);
    let (slow_build, slow_run) = timing(true);
    println!("unoptimised: built in {fast_build:?}, checked in {fast_run:?}");
    println!("optimised:   built in {slow_build:?}, checked in {slow_run:?}");
}

/// How long a built deck gets to answer before a test gives up on it.
const DECK_WITHIN: std::time::Duration = std::time::Duration::from_secs(120);

/// `Command::status()` with a deadline, which the standard library does not
/// offer.
///
/// No pipes, so nothing has to be drained while this polls — the caller sends
/// the deck's output to the null device.
fn status_within(
    command: &mut std::process::Command,
    within: std::time::Duration,
) -> Result<std::process::ExitStatus, String> {
    let mut child = command.spawn().map_err(|e| format!("cannot start it: {e}"))?;
    let deadline = std::time::Instant::now() + within;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(e) => return Err(format!("cannot wait for it: {e}")),
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            return Err(format!("it has not finished after {} seconds", within.as_secs()));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A build that cannot even start leaves the previous executable where it was.
///
/// The third of the three ways the aside was lost, and the one a `?` hid: the
/// old executable is renamed before `rustc` is run, and the `?` on "could not
/// start rustc" returned past the two `if let`s that put it back. On a machine
/// with no toolchain on the path — which is exactly when that error happens —
/// the deck somebody was presenting from simply disappeared.
///
/// Provoked without unsetting `PATH`, which a test cannot do for one child
/// without doing it for the whole process: `extra` reaches `rustc` untouched, so
/// an argument it rejects is a build that starts and fails, and an *output
/// directory* that is not writable is a build that succeeds and writes nothing.
/// Both are below.
#[test]
fn a_build_that_writes_nothing_leaves_the_previous_executable_in_place() {
    let at = scratch("nothing-written");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("the first build");
    let before = std::fs::read(&built).expect("it exists");

    // `--emit=metadata` is a perfectly good rustc invocation that exits zero and
    // writes no executable. Before the guard, the aside was deleted on the
    // strength of that exit status and the executable was looked for afterwards.
    let complaint = stage::toolchain::build(&source, &["--emit=metadata".to_string()])
        .expect_err("no executable, so not a success");
    assert!(!complaint.is_the_deck(), "not something rustc said about the deck: {complaint}");

    let after = std::fs::read(&built).expect("the previous executable is still there");
    assert_eq!(before.len(), after.len(), "and is the one that was there before");
    assert!(
        !at.join(format!("talk.old.{}{}", std::process::id(), std::env::consts::EXE_SUFFIX))
            .is_file(),
        "and nothing was left lying beside it"
    );
    // The metadata rustc did write is beside it, which is what was asked for.
    let _ = std::fs::remove_file(at.join("libtalk.rmeta"));
}

/// And a build interrupted between the rename and the link is recoverable.
///
/// Ctrl-C in the middle of a rebuild leaves `talk.old.<pid>.exe` and no
/// `talk.exe`, because nothing ran the restore. The sweep at the top of the next
/// build then deleted it as a leftover — so the executable survived the
/// interruption and was destroyed by the recovery. An `.old.` file with no
/// current executable beside it is the *only* copy, and is put back.
#[test]
fn an_interrupted_build_does_not_lose_the_executable_to_the_next_sweep() {
    let at = scratch("interrupted");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("the first build");
    let before = std::fs::read(&built).expect("it exists");

    // Exactly what a Ctrl-C between the rename and the link leaves behind.
    let orphan = at.join(format!("talk.old.99999{}", std::env::consts::EXE_SUFFIX));
    std::fs::rename(&built, &orphan).expect("moving it aside by hand");
    assert!(!built.is_file(), "the state an interrupted build leaves");

    // A build that does not compile, so nothing new is written and the recovery
    // is the only thing that can put the file back.
    std::fs::write(&source, "fn main() { this is not Rust }").expect("breaking the deck");
    assert!(stage::toolchain::build(&source, &[]).is_err(), "that should not compile");

    let after = std::fs::read(&built).expect("the executable was recovered rather than swept");
    assert_eq!(before.len(), after.len(), "and it is the same one");
}

/// The sweep deletes what a build set aside, and nothing an author named.
///
/// It matched everything beginning `talk.old.`, so `talk.old.rs` -- what
/// somebody calls the copy they are keeping -- was deleted by the next build.
#[test]
fn the_sweep_leaves_the_authors_own_old_files_alone() {
    let at = scratch("authors-old");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let kept = ["talk.old.rs", "talk.old.2025.pdf", "talk.old.v2.exe", "talk.old.notes"];
    for name in kept {
        std::fs::write(at.join(name), name).expect("an author's file");
    }
    let leftover = at.join(format!("talk.old.99999{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&leftover, "a previous build").expect("a leftover");

    // Twice, because the sweep runs only while there is a current executable.
    for _ in 0..2 {
        stage::toolchain::build(&source, &[]).expect("it builds");
    }

    for name in kept {
        let found =
            std::fs::read_to_string(at.join(name)).expect("the author's file is still there");
        assert_eq!(found, name, "and is what it was");
    }
    assert!(!leftover.is_file(), "a previous build's executable is still swept");
}

/// A built deck runs on a Windows that has never installed the Visual C++
/// redistributable: it imports no `VCRUNTIME*.dll` or `MSVCP*.dll`, only what
/// Windows itself ships.
///
/// Read from the executable's own import table rather than by running it, so
/// that a machine which *has* the redistributable -- every developer's -- still
/// fails this when the C runtime goes back to being a DLL.
#[test]
#[cfg(all(windows, target_env = "msvc"))]
fn a_built_deck_carries_its_c_runtime() {
    let at = scratch("crt");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("it builds");
    let image = std::fs::read(&built).expect("the executable");
    let imports = imported_dlls(&image).expect("a PE image with an import table");
    assert!(imports.iter().any(|dll| dll.eq_ignore_ascii_case("kernel32.dll")), "{imports:?}");
    let redistributable: Vec<_> = imports
        .iter()
        .filter(|dll| {
            let dll = dll.to_ascii_lowercase();
            dll.starts_with("vcruntime") || dll.starts_with("msvcp")
        })
        .collect();
    assert!(
        redistributable.is_empty(),
        "a built deck needs {redistributable:?}, which Windows does not ship"
    );
}

/// And it takes Windows' own libraries from Windows' own directory, never from
/// the folder it was copied to: a `dwmapi.dll` left beside a talk is not loaded.
///
/// Read from the header rather than by planting one, because a build that got
/// this wrong would answer with a dialog box and wait.
#[test]
#[cfg(all(windows, target_env = "msvc"))]
fn a_built_deck_loads_system_libraries_from_the_system_alone() {
    let at = scratch("planted");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("it builds");
    let image = std::fs::read(&built).expect("the executable");
    let image = Pe::read(&image).expect("a PE image");
    // `IMAGE_LOAD_CONFIG_DIRECTORY64::DependentLoadFlags`, in data directory 10.
    let config = image.directory(10).expect("a load configuration");
    assert_eq!(image.u16_at(config + 0x4E), Some(0x800), "LOAD_LIBRARY_SEARCH_SYSTEM32");
}

/// A PE32+ image, as far as these tests read one.
#[cfg(all(windows, target_env = "msvc"))]
struct Pe<'a> {
    image: &'a [u8],
    /// Where the optional header is, how long it is, and how many sections
    /// follow it.
    optional: usize,
    optional_size: usize,
    sections: usize,
}

#[cfg(all(windows, target_env = "msvc"))]
impl<'a> Pe<'a> {
    fn read(image: &'a [u8]) -> Option<Self> {
        let mut pe = Self { image, optional: 0, optional_size: 0, sections: 0 };
        let at = pe.u32_at(0x3C)? as usize;
        (image.get(at..at + 4)? == b"PE\0\0").then_some(())?;
        pe.sections = usize::from(pe.u16_at(at + 6)?);
        pe.optional_size = usize::from(pe.u16_at(at + 20)?);
        pe.optional = at + 24;
        (pe.u16_at(pe.optional)? == 0x20B).then_some(pe) // PE32+
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.image.get(at..at + 2)?.try_into().ok()?))
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.image.get(at..at + 4)?.try_into().ok()?))
    }

    /// A relative virtual address as a file offset, through the section table.
    fn offset(&self, rva: u32) -> Option<usize> {
        let table = self.optional + self.optional_size;
        (0..self.sections).find_map(|n| {
            let header = table + n * 40;
            let (size, address, raw) =
                (self.u32_at(header + 8)?, self.u32_at(header + 12)?, self.u32_at(header + 20)?);
            (address..address + size).contains(&rva).then(|| (rva - address + raw) as usize)
        })
    }

    /// Where a data directory's contents are in the file.
    fn directory(&self, n: usize) -> Option<usize> {
        self.offset(self.u32_at(self.optional + 112 + n * 8)?)
    }
}

/// The DLL names in a PE32+ image's import directory.
#[cfg(all(windows, target_env = "msvc"))]
fn imported_dlls(image: &[u8]) -> Option<Vec<String>> {
    let pe = Pe::read(image)?;
    let mut names = Vec::new();
    let mut descriptor = pe.directory(1)?;
    loop {
        let name_rva = pe.u32_at(descriptor + 12)?;
        if name_rva == 0 {
            break;
        }
        let start = pe.offset(name_rva)?;
        let end = start + image.get(start..)?.iter().position(|&byte| byte == 0)?;
        names.push(String::from_utf8_lossy(&image[start..end]).into_owned());
        descriptor += 20;
    }
    Some(names)
}

/// One executable for both kinds of Mac, which runs as each.
///
/// Builds the engine for both (`cargo build --target`), which is minutes the
/// first time on a machine, so it is run by asking:
/// `cargo test -p stage --test building universal -- --ignored`. Needs the
/// Intel standard library (`rustup target add x86_64-apple-darwin`) and
/// Rosetta, and says which is missing rather than failing on it.
#[test]
#[cfg(target_os = "macos")]
#[ignore = "builds the engine for both kinds of Mac: minutes the first time"]
fn a_universal_deck_runs_on_both_kinds_of_mac() {
    let at = scratch("universal");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = match stage::toolchain::build_universal(&source) {
        Ok(built) => built,
        Err(complaint) if complaint.to_string().contains("rustup target add") => {
            eprintln!("SKIP: {complaint}");
            return;
        }
        Err(complaint) => panic!("{complaint}"),
    };
    let archs =
        std::process::Command::new("lipo").arg("-archs").arg(&built).output().expect("lipo");
    let archs = String::from_utf8_lossy(&archs.stdout);
    assert!(archs.contains("arm64") && archs.contains("x86_64"), "{archs}");
    for arch in ["arm64", "x86_64"] {
        let ran = std::process::Command::new("arch")
            .arg(format!("-{arch}"))
            .arg(&built)
            .arg("check")
            .output()
            .expect("arch");
        let said = String::from_utf8_lossy(&ran.stderr);
        if arch == "x86_64" && said.contains("posix_spawnp") {
            eprintln!("SKIP: no Rosetta here to run the Intel half: {said}");
            continue;
        }
        assert!(ran.status.success(), "as {arch}: {said}");
    }
}

/// Content nested as deep as layout allows is built, laid out and dropped on
/// the main thread, whose stack is one megabyte on Windows unless the linker is
/// asked for more. It overflowed at two hundred boxes, and that is not an error
/// a deck can report: the process is gone.
#[test]
fn a_deeply_nested_deck_is_checked_rather_than_killed() {
    let at = scratch("nested");
    let source = at.join("talk.rs");
    let deck = "use stage::prelude::*;
fn main() -> ExitCode {
    let mut inner: Content = text(\"x\").into_content();
    for _ in 0..1000 { inner = boxed().body(inner); }
    Deck::new().font_directory(\"no-such-place\").slide(inner).run()
}";
    std::fs::write(&source, deck).expect("writing the deck");
    let built = stage::toolchain::build(&source, &[]).expect("it builds");
    let ran = std::process::Command::new(built).arg("check").output().expect("it starts");
    let said =
        format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert!(ran.status.code().is_some_and(|code| code >= 0), "{:?}: {said}", ran.status);
    assert!(said.contains("nested more than"), "{said}");
    assert!(said.contains("there is no font directory no-such-place"), "{said}");
}
