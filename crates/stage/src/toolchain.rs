//! Building a deck, which is a Rust program rather than a document (§15b).
//!
//! # Why this is here at all
//!
//! A deck is one file that uses the engine, so building it is one `rustc`
//! invocation. That invocation is not hard, but it is long, it names a
//! directory inside this repository, and getting it slightly wrong produces an
//! error about the *engine* rather than about the deck:
//!
//! ```text
//! rustc --edition 2024 -Copt-level=2 -L dependency=<where cargo put the rlibs> \
//!       --extern stage=<rlib> --out-dir . talk.rs
//! ```
//!
//! Nobody types that twice. They copy it into a comment at the top of their
//! deck, where it goes stale — which is exactly what happened to this project's
//! first user, whose deck carried a hand-copied command and a list of keys from
//! several months earlier.
//!
//! `stage build talk.rs` is that command with the parts that can be worked out
//! worked out. It is a convenience over `rustc`, not a build system: no
//! manifest, no lock file, no dependency resolution, nothing cached. The whole
//! of it is "find the engine, then call the compiler".
//!
//! # What it knows that a hand-typed command does not
//!
//! - **Where cargo put the engine**, which is cargo's own business and moved in
//!   Rust 1.100: see [`Engine`].
//! - **Which `libstage` to use.** A target directory accumulates rlibs from
//!   previous builds, and `--extern stage` with no path refuses to choose
//!   between them — `error[E0464]: multiple candidates` — which is a failure to
//!   compile a deck that has nothing wrong with it. This passes the newest by
//!   path, so nothing has to be deleted.
//! - **That the engine may be older than its source**, and then it is rebuilt
//!   first. A deck built against a stale engine fails with errors about API
//!   that has since changed — or, worse, compiles and *is* the old engine. This
//!   used to be a warning naming the `cargo build` that would fix it; the
//!   warning was read by nobody for an afternoon, so the tool now runs the
//!   command, and refuses to build the deck if it cannot. That is the one place
//!   this calls cargo, and it does so only when a file has changed.
//! - **That a running deck holds its own executable open.** Windows refuses to
//!   overwrite it, so rebuilding while presenting failed with a link error that
//!   named neither the presentation nor the rebuild. Renaming a running
//!   executable *is* allowed, which is the standard way out.
//! - **`--out-dir` rather than `-o`.** On Windows `-o talk` writes a file called
//!   `talk` with no extension, which Windows will not run. Left to name the file
//!   itself, rustc writes `talk.exe`.
//! - **Where the executable belongs**: beside its source, which is the
//!   directory `deck_root!()` names and a deck's assets resolve under (§28).

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What to say when `rustc` itself cannot be run.
///
/// A `const` rather than a line-continued literal, because `cargo fmt` reflows
/// a `\` continuation onto one line while keeping the indentation, and what
/// comes out has twenty spaces in the middle of a sentence.
const NO_RUSTC: &str = "cannot run rustc -- is a Rust toolchain on the path?";

/// Why a build did not produce an executable.
///
/// Two kinds, and the difference decides what a caller should do: a deck that
/// does not compile is the ordinary case while writing one and the thing to do
/// is wait for the next save, while a missing engine or a missing toolchain
/// will not be fixed by waiting and looking like a hang would be worse than
/// saying so.
///
/// That distinction used to be carried by whether the message was *empty*,
/// because rustc's diagnostics went straight to the terminal and there was
/// nothing to return. Capturing them filled the string in, and the watch loop
/// silently changed from "wait for a save" to "give up" — a sentinel stops
/// being a sentinel the moment the thing it stood for changes. It is a type
/// now.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Failure {
    /// The deck does not compile. rustc's own message, verbatim and alone.
    Rustc(String),
    /// Something before the compiler got involved.
    Setup(String),
    /// The engine is older than its sources and could not be rebuilt.
    ///
    /// Neither of the other two: waiting for the *deck* to change will not fix
    /// it, and yet it is not a reason to give up either -- under `stage watch`
    /// it is somebody half way through an edit to the engine, and the window
    /// should stay up while they finish it.
    Engine(String),
}

impl Failure {
    /// Whether waiting for the source to change could fix this.
    pub fn is_the_deck(&self) -> bool {
        matches!(self, Self::Rustc(_))
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rustc(said) => f.write_str(said.trim_end()),
            Self::Setup(said) | Self::Engine(said) => f.write_str(said),
        }
    }
}

/// Compiles a one-file deck, and says where it put the executable.
///
/// `extra` is passed to `rustc` untouched, after the source, so a deck can be
/// built with `-g` or a `--cfg` without this having to know about either.
pub fn build(source: &Path, extra: &[String]) -> Result<PathBuf, Failure> {
    build_with(source, extra, true)
}

/// The two kinds of Mac, as Rust names them.
const MACS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

/// The oldest macOS an Intel build targets, unless the environment says.
///
/// Rust's default for an Intel Mac is 10.12, and for a target that old the SDK
/// links Core Media through a Swift library that was not yet part of macOS, by
/// an rpath nothing sets: the deck stopped at launch with "Library not loaded:
/// @rpath/libswiftCoreMedia.dylib". From 10.15 that library is the system's.
/// Apple silicon starts at 11.0, which Rust keeps whatever this says. The
/// workspace's `.cargo/config.toml` says the same for cargo's builds.
const INTEL_MACS_FROM: &str = "10.15";

/// Sets [`INTEL_MACS_FROM`] on a compiler invocation, unless the environment
/// has a deployment target of its own.
fn oldest_mac(command: &mut Command) {
    if std::env::var_os("MACOSX_DEPLOYMENT_TARGET").is_none() {
        command.env("MACOSX_DEPLOYMENT_TARGET", INTEL_MACS_FROM);
    }
}

/// Builds a deck as one executable for both kinds of Mac.
///
/// A deck built on Apple silicon runs on Apple silicon, and an Intel Mac will
/// not start it; built on Intel it runs on both, but on Apple silicon only
/// through Rosetta. A talk handed to a Mac nobody has seen should not depend on
/// which. So the engine is built for each (`cargo build --target`, which is
/// quick when it is current), the deck is compiled against each, and `lipo`
/// joins the two into one file that runs natively on either.
///
/// # Errors
///
/// Anywhere but a Mac; when a target's standard library is not installed --
/// the sentence says the `rustup` line that installs it -- and when the deck
/// does not compile, in rustc's own words.
pub fn build_universal(source: &Path) -> Result<PathBuf, Failure> {
    if !cfg!(target_os = "macos") {
        return Err(Failure::Setup(
            "`--universal` makes one executable for both kinds of Mac, and is built on a Mac"
                .to_string(),
        ));
    }
    let rlib = engine().map_err(Failure::Setup)?.rlib;
    let (Some(workspace), Some(target_dir)) =
        (workspace_of(&rlib), profile_dir(&rlib).and_then(Path::parent))
    else {
        return Err(Failure::Setup("this tool cannot tell where its workspace is".to_string()));
    };
    let out_dir = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let stem = source
        .file_stem()
        .ok_or_else(|| Failure::Setup(format!("{}: no file name to build", source.display())))?
        .to_string_lossy()
        .into_owned();

    let mut slices = Vec::new();
    for triple in MACS {
        eprintln!("--- the engine, for {triple} ---");
        let mut cargo = Command::new("cargo");
        oldest_mac(&mut cargo);
        let built = cargo
            .current_dir(&workspace)
            .args(["build", "--release", "-p", "stage", "--target", triple])
            .arg("--target-dir")
            .arg(target_dir)
            .status()
            .map_err(|e| {
                Failure::Setup(format!("cargo could not be run ({e}) -- is it on the path?"))
            })?;
        if !built.success() {
            return Err(Failure::Engine(format!(
                "the engine did not build for {triple}; if cargo said the target is not \
                 installed, `rustup target add {triple}` installs it"
            )));
        }
        let profile = target_dir.join(triple).join("release");
        let engine = Engine::newest_in(&profile).ok_or_else(|| {
            Failure::Engine(format!("no libstage-*.rlib under {}", profile.display()))
        })?;
        let slice = out_dir.join(format!("{stem}.{triple}"));
        let mut rustc = Command::new("rustc");
        oldest_mac(&mut rustc);
        let output = rustc
            .args(["--edition", "2024", "-Copt-level=2", "--target", triple])
            .args(engine.link_arguments())
            .arg("-o")
            .arg(&slice)
            .arg(source)
            .output()
            .map_err(|e| Failure::Setup(format!("rustc could not be run ({e})")))?;
        if !output.status.success() {
            return Err(Failure::Rustc(String::from_utf8_lossy(&output.stderr).into_owned()));
        }
        slices.push(slice);
    }

    // Joined beside the slices and then moved into place, so a deck running
    // from the old file carries on from it.
    let joined = out_dir.join(format!("{stem}.universal"));
    let lipo = Command::new("lipo")
        .arg("-create")
        .arg("-output")
        .arg(&joined)
        .args(&slices)
        .output()
        .map_err(|e| {
            Failure::Setup(format!("lipo could not be run ({e}); it comes with Xcode's tools"))
        })?;
    for slice in &slices {
        let _ = std::fs::remove_file(slice);
    }
    if !lipo.status.success() {
        return Err(Failure::Setup(format!(
            "lipo would not join the two: {}",
            String::from_utf8_lossy(&lipo.stderr).trim()
        )));
    }
    let executable = out_dir.join(&stem);
    std::fs::rename(&joined, &executable).map_err(|e| {
        Failure::Setup(format!("cannot put {} in place: {e}", executable.display()))
    })?;
    Ok(executable)
}

/// [`build`], saying whether to optimise the deck's own code.
///
/// Unoptimised roughly halves the build — 1.0 s to 0.6 s — and costs nothing to
/// run, because the *engine* is already an optimised rlib and a deck's own code
/// is structure-building.
///
/// Measured rather than assumed. Rendering every state of the playground deck
/// takes 1001 ms built with `-O` and 1011 ms without; `check` on the hello deck
/// came out *faster* unoptimised on one run and slower on another. Both
/// differences are noise, which is the finding: there is nothing here to trade
/// away.
///
/// So `watch` builds without it and `build` builds with it. The distinction is
/// not really optimisation, it is what the artefact is *for*: `watch` makes
/// something to look at for four seconds, `build` makes the thing that gets
/// copied to the conference laptop.
///
/// The exception §15b invites is a deck that *computes* — reads a data file,
/// runs a solver, generates a hundred slides from a directory. That code is the
/// deck's own, and unoptimised it is unoptimised. `stage watch --release` is
/// the way out.
pub fn build_with(source: &Path, extra: &[String], optimise: bool) -> Result<PathBuf, Failure> {
    if !source.is_file() {
        return Err(Failure::Setup(format!("{}: no such file", source.display())));
    }
    if source.extension().is_none_or(|extension| extension != "rs") {
        return Err(Failure::Setup(format!("{}: a deck is a .rs file", source.display())));
    }

    let mut engine = engine().map_err(Failure::Setup)?;
    // A deck is never built against an engine older than the engine's own
    // sources: see `bring_up_to_date`, and `staleness` for what it cost when
    // this was a warning.
    if staleness(&engine.rlib).is_some() {
        engine = bring_up_to_date(&engine.rlib)?;
    }

    // Beside the source: that is where `deck_root!()` looks for assets, and the
    // directory as a whole is what gets copied to the conference laptop (§28).
    let out_dir = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let stem = source
        .file_stem()
        .ok_or_else(|| Failure::Setup(format!("{}: no file name to build", source.display())))?
        .to_string_lossy()
        .into_owned();

    // Armed: every way out of this function from here on either confirms a new
    // executable or puts the old one back. See [`Aside`].
    let mut aside = clear_the_way(&out_dir, &stem);

    let level = if optimise { "-Copt-level=2" } else { "-Copt-level=0" };
    // Built once and used twice, which is the whole of the fix. The echoed line
    // used to be written out by hand and had drifted: it omitted
    // `-L dependency=<deps>` and whatever `extra` carried, so the command it
    // printed was not the command it ran and could not be pasted into a shell to
    // reproduce anything. A line that is nearly right is worse than none.
    let mut args: Vec<std::ffi::OsString> = vec!["--edition".into(), "2024".into(), level.into()];
    args.extend(engine.link_arguments());
    args.extend(["--out-dir".into(), out_dir.clone().into(), source.into()]);
    // The C runtime inside the executable rather than beside it. Linked the
    // default way, a deck imports `VCRUNTIME140.dll`, which is the Visual C++
    // redistributable and not part of Windows: a conference laptop that has
    // never installed it refuses to start the talk, naming a file the
    // presenter has never heard of. Static, it imports only what every Windows
    // 10 and 11 has -- the Universal CRT is part of the system -- for 166 KB on
    // the radiometric talk.
    if cfg!(all(windows, target_env = "msvc")) {
        args.push("-Ctarget-feature=+crt-static".into());
        // And the system's libraries from the system's directory. Windows looks
        // beside an executable first, so a `dwmapi.dll` in the folder a talk was
        // copied to -- a downloads folder, a shared stick -- would be loaded into
        // it. 0x800 is `LOAD_LIBRARY_SEARCH_SYSTEM32`, and a deck needs nothing
        // from anywhere else. `.cargo/config.toml` says it for the workspace.
        args.push("-Clink-arg=/DEPENDENTLOADFLAG:0x800".into());
        // And eight megabytes of stack, which is what a Mac gives a program;
        // Windows gives one. Content is a tree and is built, laid out and
        // dropped by recursion, and running out is not an error a deck can
        // report: the process stops. Address space, not memory.
        args.push("-Clink-arg=/STACK:8388608".into());
    }
    args.extend(extra.iter().map(std::ffi::OsString::from));

    // In full, including *which* engine. "Was it built against the library I
    // just rebuilt?" is the question behind most confusing deck errors, and an
    // elided command cannot answer it.
    eprintln!(
        "+ rustc {}",
        args.iter().map(|argument| argument.to_string_lossy()).collect::<Vec<_>>().join(" ")
    );

    let mut command = Command::new("rustc");
    command.args(&args);
    if cfg!(target_os = "macos") {
        oldest_mac(&mut command);
    }
    // Captured rather than inherited, so the diagnostic is *data*. It reads
    // the same either way -- the caller writes it straight to stderr,
    // uninterrupted, which is what an editor's error format needs -- but a
    // test can then look at it, and a test that deliberately breaks a deck
    // stops spraying twenty lines of rustc into the middle of the gate.
    let output = output_within(command, BUILD_WITHIN)?;
    // Warnings on a build that succeeded still belong on screen.
    if output.status.success() && !output.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    if !output.status.success() {
        // The previous build goes back, which `aside`'s own `Drop` does on the
        // way out of here. A failed compile must not cost somebody the
        // executable they already had -- especially since the usual reason to
        // rebuild is that the last one is *running*, and this is the file it
        // would be reloaded from.
        //
        // rustc's own words, verbatim and alone. It has already said what is
        // wrong, on the line that is wrong, which is the whole reason a deck is
        // Rust rather than markup (§15b); anything added here would be noise
        // after a good diagnostic.
        return Err(Failure::Rustc(String::from_utf8_lossy(&output.stderr).into_owned()));
    }

    // **The new executable is confirmed before the old one is let go**, which is
    // the order this had backwards: the aside was deleted on the strength of
    // rustc's exit status and the executable was looked for afterwards, so a
    // successful run that wrote nothing -- `--emit` in `extra`, an out-dir that
    // is not writable, a linker that reported success and produced no file --
    // deleted the previous build and then reported a failure.
    for candidate in [out_dir.join(format!("{stem}.exe")), out_dir.join(&stem)] {
        if candidate.is_file() {
            if let Some(aside) = &mut aside {
                aside.superseded();
            }
            return Ok(candidate);
        }
    }
    Err(Failure::Setup(format!(
        "rustc reported success but wrote no executable in {}",
        out_dir.display()
    )))
}

/// How long `rustc` gets before the build is given up on.
///
/// Five minutes, which is two orders of magnitude past what a one-file deck
/// costs (240 ms, measured) and generous enough to cover a cold file cache, a
/// machine under load, and an antivirus scanner reading the rlib.
///
/// It is here because `Command::output()` has no bound at all, and a linker that
/// stops answering is not hypothetical on this platform -- §30 records a driver
/// wedging a thread the kernel cannot bring back. Under `stage watch` that meant
/// the loop stopped rebuilding, stopped diagnosing and stopped exiting, with a
/// window still on screen and nothing to say why.
const BUILD_WITHIN: std::time::Duration = std::time::Duration::from_secs(300);

/// Runs a command to completion, capturing its output, and gives up after
/// `within`.
///
/// `Command::output()` with a deadline, which the standard library does not
/// offer. The two pipes are drained on threads of their own rather than after
/// the wait, because a child that fills a pipe blocks until somebody reads it --
/// so polling for exit while holding unread output is a deadlock, not a timeout.
fn output_within(
    mut command: Command,
    within: std::time::Duration,
) -> Result<std::process::Output, Failure> {
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Failure::Setup(format!("{NO_RUSTC}: {e}")))?;

    let (out, err) = (child.stdout.take(), child.stderr.take());
    let out = std::thread::spawn(move || read_all(out));
    let err = std::thread::spawn(move || read_all(err));

    let deadline = std::time::Instant::now() + within;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(Failure::Setup(format!("cannot wait for rustc: {e}"))),
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            // The reading threads are left to end on their own when the pipes
            // close. Joining them here would be waiting again, on exactly the
            // thing that has already failed to answer.
            return Err(Failure::Setup(format!(
                "rustc has not finished after {} seconds and has been stopped",
                within.as_secs()
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Reads a pipe to its end, or returns nothing when there was no pipe.
fn read_all(pipe: Option<impl std::io::Read>) -> Vec<u8> {
    let mut buffer = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut buffer);
    }
    buffer
}

/// Builds a deck and then runs it, passing on whatever follows.
///
/// Returns the deck's own exit code, so `stage run talk.rs check` fails the way
/// `talk.exe check` does — which is what makes it usable in a script.
pub fn run(source: &Path, args: &[String]) -> i32 {
    let built = match build(source, &[]) {
        Ok(path) => path,
        Err(complaint) => {
            eprintln!("{complaint}");
            return 1;
        }
    };
    match Command::new(&built).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("cannot run {}: {e}", built.display());
            1
        }
    }
}

/// The engine as cargo left it on disk: the library a deck names, and the
/// directories holding the crates that library was built from.
///
/// # Two layouts
///
/// Until Rust 1.100 every rlib of a profile sat in one directory:
///
/// ```text
/// target/release/deps/libstage-<hash>.rlib
/// target/release/deps/libstage_core-<hash>.rlib
/// ```
///
/// From 1.100 each crate has a directory of its own:
///
/// ```text
/// target/release/build/stage/<hash>/out/libstage-<hash>.rlib
/// target/release/build/stage-core/<hash>/out/libstage_core-<hash>.rlib
/// ```
///
/// Cargo says the layout is internal and may change again. Its JSON messages
/// are the supported way to ask, and asking is a run of cargo on every deck
/// build, which this tool otherwise avoids; so both layouts are looked for, and
/// a third would be reported as an engine that is not there.
///
/// A target directory used by two toolchains holds both at once. The newest
/// library wins whichever layout it is in, and brings its own layout's
/// directories with it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Engine {
    /// The library a deck is linked against.
    pub rlib: PathBuf,
    /// Every directory `rustc` has to search for what that library depends on.
    pub search: Vec<PathBuf>,
}

impl Engine {
    /// The most recently built engine in a profile directory
    /// (`target/<profile>`), or `None` if none has been built there.
    ///
    /// Newest by modification time, which is what cargo wrote last. The
    /// alternative -- deleting the others, as an earlier shell script did --
    /// takes files away from somebody who may be bisecting with them.
    #[must_use]
    pub fn newest_in(profile: &Path) -> Option<Self> {
        let deps = profile.join("deps");
        let own: Vec<PathBuf> = subdirectories(&profile.join("build"))
            .iter()
            .flat_map(|package| subdirectories(package))
            .map(|unit| unit.join("out"))
            .collect();

        let rlib = std::iter::once(&deps)
            .chain(&own)
            .flat_map(|directory| libraries(directory))
            .filter(|path| {
                path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("libstage-"))
            })
            .filter_map(|path| Some((path.metadata().and_then(|m| m.modified()).ok()?, path)))
            .max_by_key(|(when, _)| *when)
            .map(|(_, path)| path)?;

        // `rustc` picks each dependency by the hash recorded in the library
        // that wants it, so directories left over from an earlier build are
        // searched and not used.
        let search = if rlib.parent() == Some(&deps) {
            vec![deps]
        } else {
            own.into_iter().filter(|directory| !libraries(directory).is_empty()).collect()
        };
        Some(Self { rlib, search })
    }

    /// What `rustc` has to be told to link a deck against this engine.
    #[must_use]
    pub fn link_arguments(&self) -> Vec<std::ffi::OsString> {
        let mut arguments = Vec::new();
        for directory in &self.search {
            arguments.push("-L".into());
            arguments.push(format!("dependency={}", directory.display()).into());
        }
        arguments.push("--extern".into());
        arguments.push(format!("stage={}", self.rlib.display()).into());
        arguments
    }
}

/// The directories directly inside one, in name order so that the command they
/// end up in is the same from one build to the next.
fn subdirectories(at: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(at) else { return Vec::new() };
    let mut found: Vec<PathBuf> =
        entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    found.sort();
    found
}

/// The `.rlib` files directly inside a directory.
fn libraries(at: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(at) else { return Vec::new() };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rlib"))
        .collect()
}

/// The engine built alongside whatever is running.
///
/// Derived from the executable rather than from a profile name or an
/// environment variable: `stage` sits in `target/<profile>/`, whichever profile
/// built it, and a guess at "release" would silently build a deck against the
/// wrong engine. A *test* binary is further in -- `deps/` in one layout,
/// `build/stage/<hash>/out/` in the other -- so this climbs until it is standing
/// in a directory with an engine in it, and no further than either needs.
///
/// # Errors
///
/// When there is no engine there, in a sentence that says how to build one.
pub fn engine() -> Result<Engine, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("cannot find this tool's own location: {e}"))?;
    exe.ancestors().skip(1).take(5).find_map(Engine::newest_in).ok_or_else(|| {
        format!(
            "no engine beside {}\n  a deck is built against the engine's own library, \
             libstage-*.rlib, which is not here; run `cargo build --release` in its repository",
            exe.display()
        )
    })
}

/// The profile directory a library is in: `target/<profile>`, from either of
/// the places [`Engine`] finds one.
fn profile_dir(rlib: &Path) -> Option<&Path> {
    let holding = rlib.parent()?;
    if holding.file_name()? == "out" {
        // `<profile>/build/<package>/<hash>/out`.
        holding.ancestors().nth(4)
    } else {
        // `<profile>/deps`.
        holding.parent()
    }
}

/// Complains if the engine's sources are newer than the engine.
///
/// A deck built against a stale rlib fails with errors about API that has since
/// changed — errors about the *engine*, pointing at lines of the deck. The fix
/// is one command, and the only hard part is knowing that is the problem.
///
/// `None` when there are no sources to compare against, which is the normal
/// case for a `stage` copied out with no repository around it.
///
/// # It does not always fail, which is the worse case
///
/// The paragraph above is the kind half. The other half is a deck that
/// *compiles* against the old engine and runs as the old engine: the first
/// compressed video this project played was a black rectangle on the machine
/// it was pulled onto, for a whole afternoon, because the `stage` in use had
/// been built a month before the commit that taught it to read a file. Nothing
/// was wrong with the deck or with the machine. The warning was printed -- one
/// line, above rustc's echo, in a terminal behind a presentation.
///
/// So it names the command for *this* build rather than always saying
/// `--release`, and [`watch`] says it again where it will be seen: last, and
/// in the terminal's title.
fn staleness(rlib: &Path) -> Option<String> {
    let built = rlib.metadata().and_then(|meta| meta.modified()).ok()?;
    let crates = workspace_of(rlib)?.join("crates");
    let newest = match inputs_listing(rlib).and_then(|listing| newest_input(&listing)) {
        Some(newest) => newest,
        None => newest_source(&crates)?,
    };
    (newest > built).then(|| {
        format!(
            "the engine's sources are newer than the library a deck would be built \
             against, so this deck gets the engine as it was and not as it is; \
             run `{}` first",
            rebuild_command(rlib)
        )
    })
}

/// Rebuilds the engine a deck here links against, or says why it could not.
///
/// The one place this tool runs cargo (the module documentation says why it
/// otherwise never does), and only when [`staleness`] has found a source newer
/// than the library -- so the 240 ms loop of `stage watch` is untouched until
/// somebody changes the engine, and then costs what the engine costs.
///
/// Only the library, `-p stage`: the whole workspace would relink `stage`
/// itself, which is the program running this and which Windows will not let be
/// overwritten. Into the target directory *this* tool was found in rather than
/// wherever cargo would choose, so the library that is rebuilt is the one that
/// will be linked.
///
/// Cargo's output goes straight to the terminal: it is fifteen seconds, and
/// fifteen seconds of nothing looks like a hang.
fn bring_up_to_date(rlib: &Path) -> Result<Engine, Failure> {
    let command_line = rebuild_command(rlib);
    let refused = |why: String| {
        Failure::Engine(format!(
            "the engine's sources are newer than the library a deck would be built against, \
             and a deck built now would be the engine as it was.\n  {why}\n  \
             Run `{command_line}` and see what it says; the deck has not been built."
        ))
    };
    let (Some(workspace), Some(profile), Some(target)) =
        (workspace_of(rlib), profile_dir(rlib), profile_dir(rlib).and_then(Path::parent))
    else {
        return Err(refused("This tool cannot tell where its workspace is.".to_string()));
    };
    eprintln!("--- the engine's sources have changed; rebuilding it first ({command_line}) ---");

    let mut command = Command::new("cargo");
    command.current_dir(&workspace).args(["build", "-p", "stage"]);
    match profile_of(rlib).as_deref() {
        Some("debug") => {}
        Some("release") | None => {
            command.arg("--release");
        }
        Some(other) => {
            command.args(["--profile", other]);
        }
    }
    command.arg("--target-dir").arg(target);
    let mut child = command
        .spawn()
        .map_err(|e| refused(format!("cargo could not be run ({e}) -- is it on the path?")))?;
    // Bounded, like the deck's own build and for the same reason: under
    // `stage watch` an unbounded wait is a loop that never comes back.
    let deadline = std::time::Instant::now() + ENGINE_WITHIN;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(refused(format!("cargo could not be waited for: {e}."))),
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            return Err(refused(format!(
                "cargo had not finished after {} minutes and has been stopped.",
                ENGINE_WITHIN.as_secs() / 60
            )));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    if !status.success() {
        return Err(refused("The engine does not build; cargo's own words are above.".to_string()));
    }
    // Asked again rather than assumed. A build that succeeded and left the
    // library older than its sources has built something else -- and saying
    // "rebuilt" over a stale engine is the failure this exists to end.
    match Engine::newest_in(profile) {
        Some(engine) if staleness(&engine.rlib).is_none() => Ok(engine),
        _ => Err(refused(
            "cargo reported success, and the library here is still older than its sources."
                .to_string(),
        )),
    }
}

/// How long cargo gets to rebuild the engine.
///
/// A clean release build of this workspace is under two minutes on the machines
/// it has been built on; twenty is a machine under load with a cold cache.
const ENGINE_WITHIN: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// The profile a library was built with: `debug`, `release`, or a named one.
fn profile_of(rlib: &Path) -> Option<String> {
    Some(profile_dir(rlib)?.file_name()?.to_string_lossy().into_owned())
}

/// What a deck that is already built has to say about its own age, if
/// anything.
///
/// The other half of [`bring_up_to_date`]. That makes sure a deck is *built*
/// against the engine as it is; this is for the executable that was built last
/// week and is run today, directly, with nothing in between to check. Its
/// engine is inside it. If the engine's sources have changed since, it is the
/// engine as it was -- which is not wrong, and is exactly the thing somebody
/// chasing "why does my change do nothing" needs to be told.
///
/// By the executable's own date against the sources it was built from, whose
/// location it knows from having been compiled there. `None` wherever those
/// sources are not: a deck copied to a conference laptop has no workspace
/// beside it and nothing to be behind (§28), and says nothing.
#[must_use]
pub fn behind_the_engine() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    // `crates/stage`, as it was when this library was compiled.
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?;
    behind(&exe, workspace)
}

/// [`behind_the_engine`], for an executable and a workspace that are named.
fn behind(exe: &Path, workspace: &Path) -> Option<String> {
    if !workspace.join("Cargo.toml").is_file() {
        return None;
    }
    let built = exe.metadata().and_then(|meta| meta.modified()).ok()?;
    let newest =
        newest_listed_in(workspace).or_else(|| newest_source(&workspace.join("crates")))?;
    (newest > built).then(|| {
        "this deck was built before the engine's sources last changed, so it is running the \
         engine as it was then. `stage build <deck>.rs` rebuilds it; `stage run` and \
         `stage watch` always do"
            .to_string()
    })
}

/// The command that rebuilds the engine a deck here links against.
///
/// By the profile directory the rlib is in, because that is the one `stage`
/// itself came from: telling somebody running `target/debug/stage` to build
/// `--release` rebuilds a library their decks never see.
fn rebuild_command(rlib: &Path) -> String {
    match profile_of(rlib).as_deref() {
        Some("debug") => "cargo build".to_string(),
        Some("release") | None => "cargo build --release".to_string(),
        Some(other) => format!("cargo build --profile {other}"),
    }
}

/// The workspace this tool was built inside, if it still exists.
fn workspace_of(rlib: &Path) -> Option<PathBuf> {
    let mut at = rlib.parent()?;
    loop {
        if at.join("Cargo.toml").is_file() && at.join("crates").is_dir() {
            return Some(at.to_path_buf());
        }
        at = at.parent()?;
    }
}

/// Whether a directory holds sources a deck would never link against.
///
/// `tests/` and `examples/` are compiled into their own binaries, not into the
/// rlib: editing one cannot make the library a deck links against stale, and
/// saying it does is a warning that is always wrong at exactly the wrong moment
/// — the gate rebuilds the library, somebody edits a test, and the next deck
/// build claims the engine needs rebuilding. Found by editing a test.
///
/// By name rather than by path, so it holds for a crate's own `tests` and for
/// any nested one — including a `tests` directory *under* `src`, which is a
/// `#[cfg(test)]` module split into files and is no more part of the rlib than
/// the integration tests are. `benches` and `bin` for the same reason: each is
/// a binary of its own.
fn not_the_library(directory: &Path) -> bool {
    directory
        .file_name()
        .is_some_and(|name| ["tests", "examples", "benches", "bin"].iter().any(|not| name == *not))
}

/// Whether a source file is one the library is never built from.
///
/// The directory rule's other half, and the half that was a trap rather than a
/// nuisance. Two files under `crates` are sources and are not inputs to
/// `libstage`: a `main.rs`, which is a *binary's* root (`crates/cli/src/main.rs`
/// is the `stage` tool itself, which depends on the library and not the other
/// way round), and a `tests.rs`, which by this workspace's convention is a
/// `#[cfg(test)] mod tests;` (`crates/scene/src/tests.rs`). Editing either made
/// the engine "stale", `cargo build -p stage` then correctly did nothing, the
/// library was still older than the file, and every deck build was refused —
/// "cargo reported success, and the library here is still older than its
/// sources" — until somebody touched an unrelated file that *is* an input.
///
/// By name, like the directories, so it costs a comparison and needs no
/// manifest read and no dependency graph: asking cargo which files the library
/// is built from would be exact, and would be a `cargo metadata` on every deck
/// build. What the names cannot see is a library crate nothing in `stage`'s
/// dependency closure uses; there is none today, and one would show up as that
/// same refusal.
fn not_a_library_source(file: &Path) -> bool {
    file.file_name().is_some_and(|name| name == "main.rs" || name == "tests.rs")
}

/// Cargo's list of what the library beside `rlib` was built from.
///
/// Cargo writes `<profile>/libstage.d` with every build of the library: every
/// file that went into it, on *this* system. That is the question staleness
/// asks, and walking the sources is only an approximation of it -- one that
/// became wrong once the engine had files for more than one system. A Mac's
/// window is a source on Windows that Windows never compiles, so editing it
/// made the engine look stale there for good: cargo, asked to rebuild, rightly
/// had nothing to do, and every deck build was refused.
fn inputs_listing(rlib: &Path) -> Option<PathBuf> {
    let profile = profile_dir(rlib)?;
    let stem = rlib.file_stem()?.to_str()?;
    // `libstage-0123456789abcdef` is the library cargo describes as `libstage`.
    let name = stem.rsplit_once('-').map_or(stem, |(name, _)| name);
    Some(profile.join(format!("{name}.d"))).filter(|listing| listing.is_file())
}

/// The newest of the engine's listed inputs, from whichever profile was built
/// last: what [`behind`] compares a deck with, which knows the workspace but
/// not which of its libraries the deck was linked against.
fn newest_listed_in(workspace: &Path) -> Option<std::time::SystemTime> {
    let Ok(profiles) = std::fs::read_dir(workspace.join("target")) else { return None };
    let latest = profiles
        .flatten()
        .map(|profile| profile.path().join("libstage.d"))
        .filter_map(|listing| {
            let when = listing.metadata().and_then(|meta| meta.modified()).ok()?;
            Some((when, listing))
        })
        .max_by_key(|(when, _)| *when)?;
    newest_input(&latest.1)
}

/// When the newest input in a dependency listing was last written.
///
/// A listed file that is no longer there is a change -- a module renamed or
/// removed -- and counts as written now. `None` for a listing that cannot be
/// read or names nothing, which leaves the caller to walk the sources.
fn newest_input(listing: &Path) -> Option<std::time::SystemTime> {
    let text = std::fs::read_to_string(listing).ok()?;
    text.lines()
        .filter_map(|line| line.split_once(": ").map(|(_, inputs)| inputs))
        .flat_map(listed_paths)
        .map(|input| {
            Path::new(&input)
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or_else(|_| std::time::SystemTime::now())
        })
        .max()
}

/// The paths in a make-style list: separated by spaces, with a space inside a
/// path written `\ ` -- `C:\Users\My\ Name\x.rs` is one path. A backslash
/// before anything else is a Windows separator and is kept.
fn listed_paths(list: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut current = String::new();
    let mut characters = list.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.peek() == Some(&' ') => {
                current.push(' ');
                characters.next();
            }
            space if space.is_whitespace() => {
                if !current.is_empty() {
                    paths.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        paths.push(current);
    }
    paths
}

/// When any `.rs` under a directory was last written.
///
/// Walks rather than globbing. A workspace's `crates` is a few hundred files,
/// which is a few milliseconds, and being wrong about staleness costs more than
/// that.
///
/// Only what the *library* is built from: see [`not_the_library`] for the
/// directories left out and [`not_a_library_source`] for the files.
fn newest_source(at: &Path) -> Option<std::time::SystemTime> {
    let mut newest: Option<std::time::SystemTime> = None;
    let mut pending = vec![at.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if !not_the_library(&path) {
                    pending.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !not_a_library_source(&path)
                && let Ok(when) = path.metadata().and_then(|meta| meta.modified())
                && newest.is_none_or(|seen| when > seen)
            {
                newest = Some(when);
            }
        }
    }
    newest
}

/// A deck's previous executable, renamed out of the linker's way.
///
/// **The previous executable goes back unless something better has taken its
/// place.** That used to be a pair of `if let`s on the two ways out of
/// [`build_with`] that anybody had thought of, which left three ways out that
/// nobody had: `?` on a `rustc` that would not start, a successful build that
/// wrote no file, and a Ctrl-C in the middle. The first two returned an error
/// having silently deleted or abandoned the file; the third left it as
/// `talk.old.1234.exe` for the next build's sweep to remove. In all three the
/// deck somebody was presenting from was gone.
///
/// A guard is the shape that cannot have that hole. Every path out of the
/// function runs `Drop`, including a panic and including a path added next year
/// by somebody who has not read this; the *one* path that must not restore says
/// so explicitly, after the new executable has been confirmed on disk.
struct Aside {
    /// Where the executable was, and where it goes back to.
    was: PathBuf,
    /// Where it is now.
    now: PathBuf,
    /// Set once a new executable has been confirmed in its place.
    replaced: bool,
}

impl Aside {
    /// Says a new executable is on disk, so the old one is not wanted back.
    ///
    /// It usually deletes; if a deck is still running from it, it will not, and
    /// a later build sweeps it.
    fn superseded(&mut self) {
        self.replaced = true;
        let _ = std::fs::remove_file(&self.now);
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if !self.replaced {
            let _ = std::fs::rename(&self.now, &self.was);
        }
    }
}

/// Moves a deck's existing executable out of the way, if there is one.
///
/// A deck that is *running* holds its own executable open, and the linker
/// cannot open a file for writing while anything holds it: rebuilding while
/// presenting failed with `LNK1104: cannot open file talk.exe`, which names
/// neither the presentation nor the rebuild. Renaming a running executable
/// **is** allowed, so the running process finishes from the file it already
/// has open and the linker writes a new one at the same path.
///
/// Done unconditionally rather than only when the file is held, because there
/// is no cheap way to ask. The obvious probe — open it for appending — succeeds
/// on a file the linker then cannot open at all, since a plain read handle in
/// Rust shares more than `link.exe` is willing to accept. Testing by trying was
/// wrong in the one direction that matters, so this does not test.
///
/// The [`Aside`] it returns is what puts the file back; the caller's only job is
/// to call [`Aside::superseded`] once there is a new executable.
fn clear_the_way(out_dir: &Path, stem: &str) -> Option<Aside> {
    let current = || {
        [out_dir.join(format!("{stem}.exe")), out_dir.join(stem)]
            .into_iter()
            .find(|candidate| candidate.is_file())
    };

    // Sweep what earlier rebuilds could not delete, first rather than last: the
    // process holding one may still be alive when this build finishes.
    //
    // **But only while there is a current executable to have superseded them.**
    // An `.old.` file with no `talk.exe` beside it is not a leftover, it is the
    // *only* copy: a build interrupted between the rename and the link leaves
    // exactly that, and sweeping it was the last step of losing somebody's deck.
    // Rather than merely spare it, the newest one is put back — which is the
    // state the interrupted build would have left had it been able to finish
    // its own `Drop`.
    let asides = old_executables(out_dir, stem);
    if current().is_some() {
        for old in &asides {
            let _ = std::fs::remove_file(old);
        }
    } else if let Some(newest) = asides.last() {
        // `talk.exe` on Windows and `talk` elsewhere: put back under any other
        // name, the only copy is one nothing will run.
        let _ = std::fs::rename(newest, out_dir.join(format!("{stem}{EXE_SUFFIX}")));
    }

    let candidate = current()?;
    let now = out_dir.join(format!("{stem}.old.{}{EXE_SUFFIX}", std::process::id()));
    match std::fs::rename(&candidate, &now) {
        Ok(()) => Some(Aside { was: candidate, now, replaced: false }),
        Err(e) => {
            eprintln!(
                "note: {} could not be moved aside ({e}); if a deck is running from it, close it first",
                candidate.display()
            );
            None
        }
    }
}

/// Every executable a build of this deck set aside, oldest first.
///
/// Exactly `{stem}.old.<pid>{EXE_SUFFIX}`, the name [`clear_the_way`] gives one,
/// and nothing else: what this returns is **deleted**. It used to be anything
/// beginning `{stem}.old.`, which is also what somebody calls the copy of a
/// source file they are keeping, and `talk.old.rs` went with the leftovers.
///
/// Ordered by modification time so that "the newest" means what it says where
/// several interrupted builds have left one each.
fn old_executables(out_dir: &Path, stem: &str) -> Vec<PathBuf> {
    let prefix = format!("{stem}.old.");
    let Ok(entries) = std::fs::read_dir(out_dir) else { return Vec::new() };
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            name.to_str()
                .and_then(|name| name.strip_prefix(&prefix)?.strip_suffix(EXE_SUFFIX))
                .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|entry| {
            let path = entry.path();
            let when = path.metadata().and_then(|meta| meta.modified()).ok()?;
            Some((when, path))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// How often the source file is looked at while a deck is open.
///
/// Polling rather than a file-system notification API. `ReadDirectoryChangesW`
/// and `inotify` are two more platform surfaces to own for a question that is
/// one `stat` of one file, and at this interval the cost is unmeasurable next
/// to the compile it triggers. It also cannot miss an editor that writes to a
/// temporary file and renames over the original, which is what most of them do
/// and what watchers most often get wrong.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(400);

/// Presents a deck, rebuilding and replacing it whenever its source changes.
///
/// The authoring loop, and what §58 means by source reload. A deck is a Rust
/// *program* (§15b), so reload is rebuild-and-replace rather than re-parse:
/// `rustc` does the first half and this does the second.
///
/// # The handover, and why it is this way round
///
/// The window belongs to a process, so the process is what has to be replaced.
/// The obvious order — close the old one, build the new one, open it where the
/// old one was — works, and reads badly: the window vanishes, the desktop shows
/// through for the second the new process spends compiling fonts and laying out
/// a slide, and then a window arrives in the same place. Nothing is lost, and
/// the eye is thrown on every save, which for somebody adjusting a figure *is*
/// the experience.
///
/// So it is the other way round. While the old window is still up:
///
/// 1. rebuild,
/// 2. ask the running deck where it is (`where?`, answered with the `resume:`
///    line it would print on the way out — current, rather than a second old),
/// 3. start the replacement **hidden**, at that slide, step, camera and window,
/// 4. wait for it to say `ready`, which it does once its first frame is drawn
///    and its window is on screen,
/// 5. only then tell the old one to `quit`.
///
/// What an author sees is the slide changing. There is no moment with no window
/// in it, and the second the rebuild takes is a second of looking at the old
/// slide rather than at the desktop. `stage_runtime::orders` is the other end
/// of it.
///
/// Nothing here parses the `resume:` line. It is passed back verbatim, so a new
/// thing worth restoring is added to `LeftAt::arguments` in the runtime and
/// works here without a change.
///
/// # Saying so when it fails
///
/// A rebuild that does not compile leaves the window exactly as it was, which
/// is the right thing to do and is indistinguishable from a build that is still
/// running, from an edit that changed nothing visible, and from a save that
/// never reached the disk. The terminal is usually behind the presentation, so
/// the state goes in its **title**, where a tab strip or a taskbar shows it
/// without being switched to: `building`, `BUILD FAILED`, `DECK FAILED`, or the
/// deck's name when all is well. Failures lead with the shouting because titles
/// are truncated from the right.
///
/// # Ending
///
/// Close the window, or interrupt it. Both stop the loop — a window that came
/// back after being closed was the old behaviour and was nobody's intent; it
/// was an artefact of the loop being unable to tell a rebuild from a person. It
/// can tell now, because it is the one doing the replacing.
pub fn watch(source: &Path, optimise: bool) -> i32 {
    let deck = source
        .file_name()
        .map_or_else(|| source.display().to_string(), |name| name.to_string_lossy().into_owned());
    // Restored when this returns, and when it is interrupted.
    let title = stage_platform::ConsoleTitle::take();

    // What to open with. Replaced by whatever the running deck says when asked.
    let mut resume: Vec<String> = vec!["--at".into(), "1.1".into()];
    let mut running: Option<Running> = None;

    loop {
        title.set(&Doing::Building.title(&deck));
        // Noted before the build rather than after it, so that a save made
        // while this one is compiling, or while its window is coming up, is
        // seen as a change by the wait at the bottom of the loop.
        let as_built = changed_at(source);
        match build_with(source, &[], optimise) {
            Ok(built) => {
                // Asked while the old window is still up, so the answer is
                // where the presenter is rather than where they were.
                if let Some(old) = &mut running
                    && let Some(current) = old.ask_where()
                {
                    resume = current;
                }
                let mut next = match Running::start(&built, &resume) {
                    Ok(next) => next,
                    Err(e) => {
                        eprintln!("cannot run {}: {e}", built.display());
                        // Whatever is on screen is this loop's to shut down.
                        // Returning without doing so left a presentation running
                        // with nothing watching it and no terminal attached to
                        // it -- and, since a deck holds its own executable open,
                        // no way to rebuild over it either.
                        if let Some(old) = running.take() {
                            old.tell_to_quit();
                        }
                        return 1;
                    }
                };
                if next.wait_until_ready() {
                    let first = running.is_none();
                    // Only now, with the replacement on screen in front of it.
                    if let Some(old) = running.take() {
                        old.tell_to_quit();
                    }
                    running = Some(next);
                    title.set(&Doing::Watching.title(&deck));
                    if first {
                        eprintln!(
                            "--- presenting {deck} ({}); edit and save to reload, \
                             close the window or Ctrl-C to stop ---",
                            resume.join(" ")
                        );
                    } else {
                        eprintln!("--- reloaded, {} ---", resume.join(" "));
                    }
                } else {
                    // It compiled and then did not open: a panic while building
                    // the deck, an unreadable font directory, a deck with no
                    // slides in it. The same thing to do as a compile error --
                    // say so, keep whatever is on screen, wait for the next
                    // save -- because it is fixed the same way.
                    next.tell_to_quit();
                    title.set(&Doing::DeckFailed.title(&deck));
                    eprintln!("--- it compiled but did not open; waiting for the next save ---");
                }
            }
            Err(Failure::Engine(complaint)) => {
                // Somebody is half way through a change to the engine, and
                // cargo has said what is wrong with it. The window stays, on
                // the engine it was built with, and the title says which that
                // is; the next save of the deck tries again.
                eprintln!("{complaint}");
                title.set(&Doing::StaleEngine.title(&deck));
                eprintln!(
                    "--- the engine does not build; {}. Save the deck to try again ---",
                    if running.is_some() {
                        "the window is unchanged, and is the engine as it was"
                    } else {
                        "nothing is open yet"
                    }
                );
            }
            Err(complaint) => {
                eprintln!("{complaint}");
                if !complaint.is_the_deck() {
                    // No engine, no toolchain, no such file. Waiting for a save
                    // would not fix it, and looking like a hang would be worse
                    // than saying so.
                    //
                    // The deck on screen goes with the loop, for the reason
                    // above: this is the only thing that can shut it down.
                    if let Some(old) = running.take() {
                        old.tell_to_quit();
                    }
                    return 1;
                }
                // rustc said where. Wait for the next save rather than
                // rebuilding in a tight loop against the same error.
                title.set(&Doing::BuildFailed.title(&deck));
                eprintln!(
                    "--- it does not compile; {} ---",
                    if running.is_some() {
                        "the window is unchanged"
                    } else {
                        "nothing is open yet"
                    }
                );
            }
        }

        match wait_for_a_change_or_the_end(source, as_built, running.as_mut()) {
            Waited::Changed => eprintln!("--- {deck} changed ---"),
            Waited::Ended => {
                eprintln!("--- the window was closed; not watching any more ---");
                return 0;
            }
        }
    }
}

/// What a watch loop is doing, as a terminal title.
///
/// A separate type from the loop so the words can be tested without building
/// anything, and so that adding a state is one arm rather than a `format!` in
/// the middle of a `match` on something else.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Doing {
    /// A deck is up and its source is being watched.
    Watching,
    /// rustc is running.
    Building,
    /// It does not compile.
    BuildFailed,
    /// It compiled and would not open.
    DeckFailed,
    /// The engine's sources have changed and it could not be rebuilt.
    ///
    /// Whatever is on screen is the deck as the *older* engine draws it, which
    /// looks like a bug in whatever changed since -- so it is said where a
    /// truncated tab shows it.
    StaleEngine,
}

impl Doing {
    /// The title to show, for a deck with this file name.
    ///
    /// **The interesting word comes first.** A terminal tab shows the first
    /// twenty characters or so and cuts the rest, so a title of
    /// `talk.rs - BUILD FAILED` would read `talk.rs - BUI` in exactly the
    /// situation it exists for.
    fn title(self, deck: &str) -> String {
        match self {
            Self::Watching => format!("stage watch - {deck}"),
            Self::Building => format!("building - {deck}"),
            Self::BuildFailed => format!("BUILD FAILED - {deck}"),
            Self::DeckFailed => format!("DECK FAILED - {deck}"),
            Self::StaleEngine => format!("OLD ENGINE - {deck}"),
        }
    }
}

/// How long to wait for a replacement to get its first frame on screen.
///
/// Generous, because it covers reading every figure in a deck, and bounded,
/// because the alternative to a bound is a loop that never comes back if a deck
/// hangs before it opens. A deck that *exits* is noticed straight away
/// regardless, so this is only reached by one that is genuinely stuck.
const READY_WITHIN: std::time::Duration = std::time::Duration::from_secs(120);

/// How long to wait for a running deck to say where it is.
///
/// One frame's work, so this is far longer than it needs to be. It is here so
/// that a wedged deck costs the handover a moment rather than costing the loop
/// everything: the previous `resume:` is used instead, which is a slide or two
/// stale at worst.
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a deck gets to close itself before it is stopped.
const CLOSE_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a stopped deck gets to actually go away before it is given up on.
///
/// A killed process normally vanishes within milliseconds. One that is still
/// there after this long has a thread the kernel cannot bring back -- wedged in
/// a driver, typically -- and no amount of waiting changes that. See
/// [`Running::tell_to_quit`].
const REAP_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Something a deck said that the loop acts on.
pub(crate) enum Note {
    /// Its window is up with a frame in it.
    Ready,
    /// Where it is, as the arguments that would open it there.
    Resume(Vec<String>),
    /// Somebody closed it: the `left at` line a deck prints only then, which
    /// is still echoed. How the keeper (`crate::keeper`) tells a talk that was
    /// closed from one that stopped, since a deck with diagnostics exits
    /// non-zero either way.
    Left,
}

/// A deck that is running, and the two ends of the conversation with it.
///
/// `stage watch`'s, and the keeper's (`crate::keeper`), which watches a talk
/// the same way to open it again if it stops.
pub(crate) struct Running {
    pub(crate) child: std::process::Child,
    /// Where `where?` and `quit` are written.
    pub(crate) orders: std::process::ChildStdin,
    /// What it has said, filled by a thread that echoes everything else.
    pub(crate) notes: std::sync::mpsc::Receiver<Note>,
}

impl Running {
    /// Starts a deck, hidden, at the given position.
    pub(crate) fn start(built: &Path, resume: &[String]) -> std::io::Result<Self> {
        let mut child = Command::new(built)
            .args(resume)
            // Which turns on all of it: the hidden window, the `ready` line and
            // taking orders at all. One flag, because they are one feature.
            .arg("--reload")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let (orders, out) = match (child.stdin.take(), child.stdout.take()) {
            (Some(orders), Some(out)) => (orders, out),
            _ => {
                let _ = child.kill();
                return Err(std::io::Error::other("the deck's pipes were not created"));
            }
        };

        let (sender, notes) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                // Protocol lines are consumed rather than echoed. They are this
                // loop's business, and a `resume:` line printed on every save
                // would bury the one line that matters when a build goes wrong.
                let note = if line == "ready" {
                    Note::Ready
                } else if let Some(arguments) = resume_from(&line) {
                    Note::Resume(arguments)
                } else if line.starts_with("left at ") {
                    // Said, and noted: a person closed the window.
                    println!("{line}");
                    Note::Left
                } else {
                    // Everything else is the deck's own output -- diagnostics,
                    // whatever an external program said -- and belongs on
                    // screen as it arrives.
                    println!("{line}");
                    continue;
                };
                if sender.send(note).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, orders, notes })
    }

    /// Waits until the window is up, or until it is clear it will not be.
    ///
    /// `false` for a deck that ended first, which is how a panic, a deck with
    /// no slides and an unreadable figure all arrive here.
    fn wait_until_ready(&mut self) -> bool {
        self.wait_for(READY_WITHIN, |note| matches!(note, Note::Ready).then_some(())).is_some()
    }

    /// Asks a running deck where it is, and waits briefly for the answer.
    ///
    /// **Anything already in the channel is thrown away first.** A `where?` that
    /// timed out at [`ANSWER_WITHIN`] does not cancel the deck's answer; it
    /// arrives a moment later and sits in the channel, and the *next* ask then
    /// returned it immediately. What that restores is where the presenter was
    /// one rebuild ago, which on a deck somebody is stepping through is a wrong
    /// slide delivered with no sign that anything went wrong -- and the
    /// timed-out ask is exactly the case where being wrong is most likely.
    fn ask_where(&mut self) -> Option<Vec<String>> {
        use std::io::Write as _;
        while self.notes.try_recv().is_ok() {}
        writeln!(self.orders, "where?").ok()?;
        self.orders.flush().ok()?;
        self.wait_for(ANSWER_WITHIN, |note| match note {
            Note::Resume(arguments) => Some(arguments),
            Note::Ready | Note::Left => None,
        })
    }

    /// Waits for a note this cares about, giving up after `within`.
    ///
    /// Polls rather than blocking for the whole budget so that a deck which
    /// *exits* is noticed straight away: waiting two minutes for a `ready` from
    /// a process that died in the first second would make a panic look like a
    /// hang.
    fn wait_for<T>(
        &mut self,
        within: std::time::Duration,
        mut want: impl FnMut(Note) -> Option<T>,
    ) -> Option<T> {
        let deadline = std::time::Instant::now() + within;
        loop {
            match self.notes.recv_timeout(std::time::Duration::from_millis(20)) {
                Ok(note) => {
                    if let Some(found) = want(note) {
                        return Some(found);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if self.has_ended() || std::time::Instant::now() > deadline {
                return None;
            }
        }
    }

    /// Whether the deck has exited.
    fn has_ended(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)) | Err(_))
    }

    /// Tells a deck it has been replaced, and waits for it to go.
    ///
    /// Asked rather than killed, so that external programs (§23) are shut down
    /// with it instead of being orphaned, and so that anything it holds open is
    /// released before the next build tries to overwrite it. Killed only if it
    /// will not go, because a watch loop that could be stopped by a wedged deck
    /// would be worse than an abrupt end.
    fn tell_to_quit(mut self) {
        use std::io::Write as _;
        let _ = writeln!(self.orders, "quit");
        let _ = self.orders.flush();
        // Closing the pipe as well: a deck too old to know the word still sees
        // its standard input end, and one already on its way out is unaffected.
        drop(self.orders);

        let deadline = std::time::Instant::now() + CLOSE_WITHIN;
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!("--- the previous deck did not close; stopping it ---");
        let _ = self.child.kill();
        // Bounded, like the wait above it, and for a sharper reason. On
        // Windows `TerminateProcess` returns once termination is *signalled*;
        // the process is not reaped until every thread has left kernel mode,
        // and a thread stuck inside a display driver never does. `wait()` here
        // then blocks for the life of the machine, and the watch loop is dead:
        // no rebuild, no diagnostic, no exit. That is exactly how one session
        // ended -- five decks each with one thread left, immune to `taskkill`,
        // and a watcher that had silently stopped rebuilding. A deck that
        // cannot be killed must not take the watcher with it: say so and carry
        // on, and `clear_the_way` sweeps the executable up on a later build.
        let deadline = std::time::Instant::now() + REAP_WITHIN;
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!(
            "--- the previous deck (pid {}) could not be stopped; leaving it and carrying on ---",
            self.child.id()
        );
    }
}

/// Why a wait ended.
enum Waited {
    /// The source was written.
    Changed,
    /// The presentation was closed.
    Ended,
}

/// Blocks until the source changes or the deck's window is closed.
///
/// The second half is what makes closing the window stop the loop. Before the
/// watcher owned the handover it could not tell the two apart, so closing a
/// window reopened it — which is not a thing anybody asked for, and took a
/// Ctrl-C to escape.
///
/// `was` is when the source was last written **as of the build that is now on
/// screen** — read by the caller before that build started, not here. Reading
/// it here was the obvious thing and lost saves: a file written while rustc was
/// running became the baseline, so the change that should have triggered the
/// next rebuild was the thing every later look was compared against.
fn wait_for_a_change_or_the_end(
    source: &Path,
    was: Option<std::time::SystemTime>,
    mut running: Option<&mut Running>,
) -> Waited {
    loop {
        if let Some(deck) = running.as_mut()
            && deck.has_ended()
        {
            return Waited::Ended;
        }
        // The *existing* file being different, rather than merely different:
        // most editors save by writing a temporary file and renaming it over
        // the original, so the source is briefly absent, and rebuilding in that
        // instant fails with "no such file" through nobody's fault.
        let now = changed_at(source);
        if now.is_some() && now != was {
            return Waited::Changed;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// When a file was last written, or `None` if it is not there.
///
/// An editor that saves by writing a temporary file and renaming over the
/// original makes the file briefly absent, so this has to have an answer for
/// that rather than failing.
fn changed_at(source: &Path) -> Option<std::time::SystemTime> {
    source.metadata().and_then(|meta| meta.modified()).ok()
}

/// The arguments a deck asked to be reopened with, out of one line of output.
///
/// Split but never interpreted. `LeftAt::arguments` in the runtime decides what
/// is worth restoring — the slide and step, whether the overlay was up, where
/// the camera was — and this passes whatever it says through untouched, so
/// adding to that list needs no change here.
///
/// It opens with a flag, as every one the runtime writes does. What comes back
/// is the front of a command line, where a bare word would be a *verb*.
fn resume_from(line: &str) -> Option<Vec<String>> {
    let arguments: Vec<String> =
        line.strip_prefix("resume: ")?.split_whitespace().map(str::to_string).collect();
    arguments.first().is_some_and(|first| first.starts_with("--")).then_some(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resume_line_becomes_arguments_and_anything_else_does_not() {
        assert_eq!(
            resume_from("resume: --at 7.2 --bounds --camera 2.400,5.100,3.200"),
            Some(vec![
                "--at".to_string(),
                "7.2".to_string(),
                "--bounds".to_string(),
                "--camera".to_string(),
                "2.400,5.100,3.200".to_string(),
            ])
        );
        assert_eq!(resume_from("left at 7.2"), None);
        assert_eq!(resume_from("resume:"), None, "a prefix with nothing after it is nothing");
        assert_eq!(resume_from("resume: "), None);
        assert_eq!(resume_from("resume: pdf C:/notes.pdf"), None, "a verb is not a position");
        assert_eq!(resume_from("  resume: --at 1.1"), None, "the prefix is the whole start");
    }

    /// The state a watch loop is in is readable from a truncated tab.
    ///
    /// The whole reason the title is written at all is that the terminal is
    /// behind the presentation: what is visible is a tab or a taskbar button,
    /// which shows the first few characters and cuts the rest. A title that
    /// began with the deck's name would say `talk.rs - BUI` in exactly the
    /// situation it exists for.
    #[test]
    fn a_failure_is_the_first_thing_a_title_says() {
        assert_eq!(Doing::BuildFailed.title("talk.rs"), "BUILD FAILED - talk.rs");
        assert_eq!(Doing::DeckFailed.title("talk.rs"), "DECK FAILED - talk.rs");
        for doing in [Doing::BuildFailed, Doing::DeckFailed] {
            let title = doing.title("a-deck-with-quite-a-long-name.rs");
            assert!(
                title[..12].contains("FAIL"),
                "a cut-off tab would not show the failure: {title}"
            );
        }
    }

    /// And the ordinary states say what is happening, and which deck.
    #[test]
    fn every_state_names_the_deck() {
        assert_eq!(Doing::Watching.title("talk.rs"), "stage watch - talk.rs");
        assert_eq!(Doing::Building.title("talk.rs"), "building - talk.rs");
        assert_eq!(Doing::StaleEngine.title("talk.rs"), "OLD ENGINE - talk.rs");
        for doing in [
            Doing::Watching,
            Doing::Building,
            Doing::BuildFailed,
            Doing::DeckFailed,
            Doing::StaleEngine,
        ] {
            assert!(doing.title("talk.rs").contains("talk.rs"), "{doing:?} does not name the deck");
        }
    }

    /// The rebuild that is suggested is the one that reaches the deck.
    ///
    /// It used to say `cargo build --release` whatever built `stage`, which
    /// for a `target/debug/stage` rebuilds a library no deck there links.
    #[test]
    fn the_rebuild_command_is_for_the_profile_the_engine_is_in() {
        let rlib = |profile: &str| {
            Path::new("target").join(profile).join("deps").join("libstage-0123456789abcdef.rlib")
        };
        assert_eq!(rebuild_command(&rlib("release")), "cargo build --release");
        assert_eq!(rebuild_command(&rlib("debug")), "cargo build");
        assert_eq!(rebuild_command(&rlib("quick")), "cargo build --profile quick");
        // And from where cargo puts it since Rust 1.100.
        let rlib = |profile: &str| {
            Path::new("target").join(profile).join("build/stage/0123/out/libstage-0123.rlib")
        };
        assert_eq!(rebuild_command(&rlib("release")), "cargo build --release");
        assert_eq!(rebuild_command(&rlib("debug")), "cargo build");
        assert_eq!(rebuild_command(&rlib("quick")), "cargo build --profile quick");
    }

    /// Cargo moved the libraries in Rust 1.100, and a target directory that two
    /// toolchains have used holds both arrangements.
    #[test]
    fn the_engine_is_found_in_either_of_cargos_layouts() {
        let root = std::env::temp_dir().join(format!("stage-layouts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let profile = root.join("target").join("release");
        assert_eq!(Engine::newest_in(&profile), None, "nothing has been built");

        let write = |path: PathBuf, minutes_ago: u64| {
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            std::fs::write(&path, "").expect("a file");
            let when =
                std::time::SystemTime::now() - std::time::Duration::from_secs(60 * minutes_ago);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(when))
                .expect("a time");
            path
        };

        // All in one place, with an older build beside the current one.
        let deps = profile.join("deps");
        write(deps.join("libstage-aaaa.rlib"), 50);
        let old = write(deps.join("libstage-bbbb.rlib"), 40);
        // Newer than either, and not the engine.
        write(deps.join("libstage_core-cccc.rlib"), 1);
        // A build script's output, which the old arrangement also keeps here.
        write(profile.join("build/thing-dddd/out/libstage-eeee.rlib"), 1);
        let found = Engine::newest_in(&profile).expect("an engine");
        assert_eq!(found, Engine { rlib: old.clone(), search: vec![deps] });
        assert_eq!(profile_dir(&old), Some(profile.as_path()));

        // Then a newer cargo builds in the same target directory.
        let build = profile.join("build");
        let new = write(build.join("stage/ffff/out/libstage-ffff.rlib"), 5);
        write(build.join("stage-core/0000/out/libstage_core-0000.rlib"), 6);
        // A test binary has a directory too, with no library in it.
        write(build.join("stage/1111/out/building-1111"), 1);
        let found = Engine::newest_in(&profile).expect("an engine");
        assert_eq!(found.rlib, new);
        assert_eq!(
            found.search,
            vec![build.join("stage/ffff/out"), build.join("stage-core/0000/out")]
        );
        assert_eq!(profile_dir(&new), Some(profile.as_path()));
        assert_eq!(found.link_arguments().len(), 6, "two directories and the library");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A library older than its sources says so, and names what it costs.
    #[test]
    fn an_engine_older_than_its_sources_is_said_to_be() {
        let root = std::env::temp_dir().join(format!("stage-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let deps = root.join("target").join("debug").join("deps");
        let source = root.join("crates").join("engine").join("src");
        std::fs::create_dir_all(&deps).expect("deps");
        std::fs::create_dir_all(&source).expect("src");
        std::fs::write(root.join("Cargo.toml"), "[workspace]").expect("a manifest");
        let rlib = deps.join("libstage-0123456789abcdef.rlib");
        std::fs::write(&rlib, "").expect("an rlib");
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&rlib)
            .and_then(|file| file.set_modified(then))
            .expect("an hour ago");
        std::fs::write(source.join("lib.rs"), "").expect("a source");

        let said = staleness(&rlib).expect("the source is an hour newer");
        assert!(said.contains("`cargo build`"), "{said}");
        assert!(!said.contains("--release"), "{said}");
        assert!(said.contains("as it was"), "and what it costs: {said}");

        // An executable built when that library was is behind the same
        // sources, and one with no workspace beside it has nothing to be
        // behind.
        assert!(behind(&rlib, &root).is_some_and(|said| said.contains("as it was")));
        assert_eq!(behind(&rlib, &root.join("nowhere")), None);

        // Rebuilt: nothing to say.
        std::fs::File::options()
            .write(true)
            .open(&rlib)
            .and_then(|file| file.set_modified(then + std::time::Duration::from_secs(7200)))
            .expect("an hour from now");
        assert_eq!(staleness(&rlib), None);
        assert_eq!(behind(&rlib, &root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A stale engine that cannot be rebuilt refuses the deck, and says so as
    /// its own kind of failure.
    ///
    /// A workspace with a manifest cargo will not accept, so the rebuild fails
    /// whatever toolchain is or is not here -- cargo missing altogether is the
    /// same answer by another road.
    #[test]
    fn an_engine_that_cannot_be_rebuilt_refuses_the_deck_rather_than_building_it_stale() {
        let root = std::env::temp_dir().join(format!("stage-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let deps = root.join("target").join("debug").join("deps");
        let source = root.join("crates").join("engine").join("src");
        std::fs::create_dir_all(&deps).expect("deps");
        std::fs::create_dir_all(&source).expect("src");
        std::fs::write(root.join("Cargo.toml"), "this is not a manifest").expect("a manifest");
        let rlib = deps.join("libstage-0123456789abcdef.rlib");
        std::fs::write(&rlib, "").expect("an rlib");
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&rlib)
            .and_then(|file| file.set_modified(then))
            .expect("an hour ago");
        std::fs::write(source.join("lib.rs"), "").expect("a source");

        let refused = bring_up_to_date(&rlib).expect_err("there is nothing there to build");
        assert!(matches!(refused, Failure::Engine(_)), "{refused:?}");
        assert!(!refused.is_the_deck(), "waiting for the deck to change does not fix an engine");
        let said = refused.to_string();
        assert!(said.contains("the deck has not been built"), "{said}");
        assert!(said.contains("`cargo build`"), "and what to run: {said}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A test is not part of the library a deck links against.
    ///
    /// The symptom was a warning that could not be acted on: edit a file under
    /// `crates/*/tests`, and the next `stage build` said the engine's sources
    /// were newer than the library and to run `cargo build --release` -- which
    /// would rebuild the same rlib, byte for byte, and say it again.
    #[test]
    fn tests_and_examples_are_not_the_librarys_sources() {
        assert!(not_the_library(Path::new("crates/stage/tests")));
        assert!(not_the_library(Path::new("crates/stage/examples")));
        assert!(!not_the_library(Path::new("crates/stage/src")));
        // By name, so a nested one counts too, and a file merely mentioning
        // the word does not.
        assert!(not_the_library(Path::new("crates/runtime/src/tests")));
        assert!(!not_the_library(Path::new("crates/tests-support/src")));
    }

    /// And the walk skips them, which is the behaviour the warning depends on.
    #[test]
    fn a_listing_is_read_as_make_writes_it() {
        assert_eq!(
            listed_paths(r"C:\work\src\lib.rs C:\My\ Name\src\a.rs  /Users/me/b.rs"),
            vec![r"C:\work\src\lib.rs", r"C:\My Name\src\a.rs", "/Users/me/b.rs"]
        );
        assert!(listed_paths("").is_empty());
    }

    /// What cargo built the library from decides, not every file in the tree:
    /// a newer source this system never compiles -- another system's window --
    /// is not a reason to rebuild, and a newer source it does compile is.
    #[test]
    fn only_what_the_library_was_built_from_makes_it_stale() {
        let root = std::env::temp_dir().join(format!("stage-listed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let profile = root.join("target").join("release");
        let deps = profile.join("deps");
        let source = root.join("crates").join("engine").join("src");
        std::fs::create_dir_all(&deps).expect("deps");
        std::fs::create_dir_all(source.join("elsewhere")).expect("src");
        std::fs::write(root.join("Cargo.toml"), "[workspace]").expect("a manifest");
        let lib = source.join("lib.rs");
        std::fs::write(&lib, "").expect("a source");
        let rlib = deps.join("libstage-0123456789abcdef.rlib");
        std::fs::write(&rlib, "").expect("an rlib");
        let listing = format!("{}: {}\n", profile.join("libstage.rlib").display(), lib.display());
        std::fs::write(profile.join("libstage.d"), listing).expect("a listing");
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let age = |path: &Path, when: std::time::SystemTime| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .and_then(|file| file.set_modified(when))
                .expect("a time");
        };
        age(&lib, then);
        age(&rlib, then + std::time::Duration::from_secs(60));
        // Written now, and not listed: another system's source.
        std::fs::write(source.join("elsewhere").join("window.rs"), "").expect("another source");
        assert_eq!(staleness(&rlib), None, "a file the library is not built from changed");
        assert_eq!(behind(&rlib, &root), None);
        // The listed source changes: that is stale.
        std::fs::write(&lib, "// changed").expect("an edit");
        assert!(staleness(&rlib).is_some(), "a file the library is built from changed");
        assert!(behind(&rlib, &root).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_staleness_walk_ignores_a_tests_directory() {
        let root = std::env::temp_dir().join(format!("stage-staleness-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).expect("a temporary directory");
        std::fs::write(root.join("src/lib.rs"), "// library\n").expect("a source file");
        let library = newest_source(&root).expect("the library's own source");

        // Written afterwards, so a walk that counted it would report a later
        // time. Sleeping first because a file system's timestamp resolution is
        // not a nanosecond.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(root.join("tests")).expect("a tests directory");
        std::fs::write(root.join("tests/whatever.rs"), "// a test\n").expect("a test file");
        assert_eq!(newest_source(&root), Some(library), "a test must not make the library stale");

        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join("src/other.rs"), "// more library\n").expect("a source file");
        assert!(newest_source(&root) > Some(library), "but a source still does");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nor is a binary's root, or a test module kept in a file of its own.
    ///
    /// The symptom here was worse than a warning: edit `crates/cli/src/main.rs`
    /// -- the `stage` tool, which nothing in the library depends on -- and
    /// every deck build was *refused*. The engine looked stale, `cargo build -p
    /// stage` rightly rebuilt nothing, the library was still older than the
    /// file, and the tool said cargo had built something else. Nothing but
    /// touching an unrelated source got out of it.
    #[test]
    fn a_binarys_root_and_a_test_module_do_not_make_the_library_stale() {
        assert!(not_a_library_source(Path::new("crates/cli/src/main.rs")));
        assert!(not_a_library_source(Path::new("crates/scene/src/tests.rs")));
        assert!(!not_a_library_source(Path::new("crates/scene/src/lib.rs")));
        // A module that merely has a similar name is the library's own:
        // `crates/deck/src/build.rs` is the whole authoring API.
        assert!(!not_a_library_source(Path::new("crates/deck/src/build.rs")));
        assert!(!not_a_library_source(Path::new("crates/runtime/src/maintests.rs")));
        // And the directories a crate keeps other binaries in.
        assert!(not_the_library(Path::new("crates/stage/benches")));
        assert!(not_the_library(Path::new("crates/stage/src/bin")));

        let root = std::env::temp_dir().join(format!("stage-inputs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let library = root.join("engine").join("src");
        let tool = root.join("cli").join("src");
        std::fs::create_dir_all(&library).expect("a library crate");
        std::fs::create_dir_all(&tool).expect("a binary crate");
        std::fs::write(library.join("lib.rs"), "// library\n").expect("a source file");
        let built_from = newest_source(&root).expect("the library's own source");

        // Each written afterwards, so a walk that counted any of them would
        // report a later time.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(tool.join("main.rs"), "fn main() {}\n").expect("the tool");
        std::fs::write(library.join("tests.rs"), "// a test module\n").expect("a test module");
        std::fs::create_dir_all(library.join("tests")).expect("a split test module");
        std::fs::write(library.join("tests/more.rs"), "// more of it\n").expect("its file");
        assert_eq!(
            newest_source(&root),
            Some(built_from),
            "none of these is compiled into the library a deck links"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A save made while a build is running is a change, not the new normal.
    ///
    /// The baseline used to be read *after* the build and the handover, so a
    /// file saved during them was already "what the file looks like" by the
    /// time anything compared against it: the window showed the older source,
    /// the title said all was well, and nothing rebuilt until the next save.
    /// That is a second for a deck and a quarter of a minute when the engine
    /// is rebuilt first, which is plenty of time to save twice.
    #[test]
    fn a_save_made_during_a_build_is_not_lost() {
        let root = std::env::temp_dir().join(format!("stage-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a temporary directory");
        let source = root.join("talk.rs");
        std::fs::write(&source, "// as the build read it\n").expect("a deck");

        // What the loop notes before it starts building...
        let before_the_build = changed_at(&source);
        // ...and the save that lands while rustc is still running.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&source, "// saved again, mid-build\n").expect("a second save");

        // On a thread, because the failure is a wait that never returns.
        let (sender, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let changed = matches!(
                wait_for_a_change_or_the_end(&source, before_the_build, None),
                Waited::Changed
            );
            let _ = sender.send(changed);
        });
        let changed = answered.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(changed, Ok(true), "the save made during the build was never noticed");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A file that is briefly absent has an answer rather than a failure.
    ///
    /// Most editors save by writing a temporary file and renaming it over the
    /// original, so the source does not exist for an instant. A watch loop that
    /// treated that as an error would fire on every save of every file.
    #[test]
    fn a_missing_file_has_a_modification_time_of_none() {
        assert_eq!(changed_at(Path::new("no-such-file-anywhere.rs")), None);
    }
}
