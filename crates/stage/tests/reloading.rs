//! The conversation a watcher has with a running deck (§58).
//!
//! `stage watch` no longer closes a window to reload it. It builds the
//! replacement behind the one that is up, waits for it to have a frame in it,
//! and only then takes the old one down — so what an author sees on saving a
//! file is the slide changing rather than the desktop.
//!
//! Three things have to hold for that, and none of them can be checked without
//! a real process and a real window:
//!
//! - a deck started with `--reload` **says `ready`** once its window is up, and
//!   is not on screen before that;
//! - it **answers `where?`** while it is running, with the same `resume:` line
//!   it would print on the way out;
//! - it **goes when told to `quit`**, cleanly and promptly.
//!
//! The watcher's half is `stage::toolchain`, the deck's half is
//! `stage_runtime::orders`, and this drives one against the other. A unit test
//! of either alone would assert that the code says what it says.
//!
//! Every wait here is bounded. A test that hangs waiting for a window is worse
//! than one that fails.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long anything here waits before giving up.
///
/// Long enough to build a font chain and lay out a slide on a loaded machine,
/// short enough that a broken handover fails the gate rather than stalling it.
const PATIENCE: Duration = Duration::from_secs(60);

/// A scratch directory of this test's own, emptied first.
fn scratch(name: &str) -> PathBuf {
    let at = std::env::temp_dir().join("stage-reload-tests").join(name);
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).expect("a scratch directory");
    at
}

/// The smallest deck there is, which is also the one the README hands out.
fn hello() -> String {
    let at = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/01-hello.rs"));
    std::fs::read_to_string(at).expect("examples/01-hello.rs is part of the repository")
}

/// A deck under supervision, and the two ends of the conversation with it.
struct Watched {
    child: Child,
    orders: ChildStdin,
    lines: Receiver<String>,
}

impl Watched {
    /// Builds a deck and starts it the way `watch` does.
    fn start(source: &std::path::Path, arguments: &[&str]) -> Self {
        let built = match stage::toolchain::build_with(source, &[], false) {
            Ok(built) => built,
            Err(complaint) => panic!("the deck did not build: {complaint}"),
        };
        let mut child = Command::new(&built)
            .args(arguments)
            .arg("--reload")
            // Which renderer, said rather than inherited. Direct3D is what a
            // presentation runs on now, and these tests would silently have
            // started using it when the default moved — a test whose meaning
            // changed without anybody deciding it should. What is under test
            // here is the *handover*: a window built behind the one on screen,
            // shown once it has a frame in it, saying `ready` when it does.
            // That is renderer-independent by construction — the frame loop
            // shows the window when a frame has been drawn, whichever backend
            // drew it — so this pins the one that needs no adapter, and the
            // tests still run on a machine that has none.
            .arg("--software")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the deck runs");
        let orders = child.stdin.take().expect("piped");
        let out = child.stdout.take().expect("piped");

        // On a thread, because reading a line blocks and every wait here has a
        // deadline on it.
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, orders, lines }
    }

    /// Waits for a line matching `want`, collecting everything on the way.
    ///
    /// Returns what was said and everything before it, so a failure can print
    /// what the deck actually did instead of only that it did not do the right
    /// thing.
    fn wait_for(&mut self, want: impl Fn(&str) -> bool) -> (Option<String>, Vec<String>) {
        let deadline = Instant::now() + PATIENCE;
        let mut heard = Vec::new();
        loop {
            match self.lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    if want(&line) {
                        return (Some(line), heard);
                    }
                    heard.push(line);
                }
                Err(RecvTimeoutError::Disconnected) => return (None, heard),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() > deadline {
                return (None, heard);
            }
        }
    }

    /// Sends one line of the protocol.
    fn say(&mut self, order: &str) {
        writeln!(self.orders, "{order}").expect("the deck's input is open");
        self.orders.flush().expect("flush");
    }

    /// Waits for the process to end, and says whether it did.
    fn ended_within(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for Watched {
    /// A test that fails must not leave a window on somebody's screen.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The whole handover, in the order `watch` performs it.
///
/// One test rather than three, deliberately: each step needs the one before it
/// to have happened, and three tests would open three windows to assert three
/// parts of one sequence.
#[test]
#[cfg_attr(
    not(any(windows, target_os = "macos")),
    ignore = "opens a presentation window, which this build has only on Windows and macOS"
)]
fn a_supervised_deck_says_when_it_is_up_answers_where_it_is_and_goes_when_told() {
    let at = scratch("handover");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");

    let mut deck = Watched::start(&source, &["--at", "1.1"]);

    // 1. It says when its window is on screen. This is what lets the watcher
    //    keep the *previous* window up until there is something to replace it
    //    with, which is the whole point of the exercise.
    let (ready, before) = deck.wait_for(|line| line.trim() == "ready");
    assert!(ready.is_some(), "the deck never said it was ready; it said: {before:?}");

    // 2. It answers where it is, while it is still running. The line is the
    //    same one it would print on the way out, so the watcher can pass it
    //    straight to the replacement without reading it.
    deck.say("where?");
    let (resume, heard) = deck.wait_for(|line| line.starts_with("resume: "));
    let resume = resume.unwrap_or_else(|| panic!("no answer to `where?`; it said: {heard:?}"));
    assert!(resume.contains("--at 1.1"), "the answer does not say where it is: {resume:?}");
    // And the answer is something the runtime can read back, which is what
    // makes the loop composable: nothing between the two ends parses it.
    let arguments: Vec<String> =
        resume["resume: ".len()..].split_whitespace().map(str::to_string).collect();
    let read_back = stage_runtime::Resume::parse(&arguments);
    assert_eq!(read_back.at, Some((1, 1)), "the resume line does not round-trip: {resume:?}");
    // And which renderer, through a real process rather than through a struct.
    // Direct3D is the default now, so a handover that dropped `--software`
    // would move the deck onto the other renderer on the next save — silently,
    // since only the run that was *asked* for software says so at startup.
    assert!(read_back.software, "the run was in software and the line did not say so: {resume:?}");

    // Asking twice is not a special case, and must not end anything.
    deck.say("where?");
    let (again, _) = deck.wait_for(|line| line.starts_with("resume: "));
    assert!(again.is_some(), "a second `where?` went unanswered");

    // 3. It goes when told, without being killed -- which is what shuts down
    //    any external programs it started rather than orphaning them.
    deck.say("quit");
    assert!(deck.ended_within(PATIENCE), "the deck did not close when told to");
}

/// A deck told not to take the keyboard does not take it, and says so.
///
/// The second defect the handover had, and the one that made it unusable: an
/// author writing a deck in an editor beside the presentation is **typing**, and
/// a replacement that activates on every save sends the next keystroke into the
/// presentation. Getting back means reaching for the mouse, once per save.
///
/// So focus is carried across a handover like the slide and the camera are. This
/// drives the whole round trip: open a window that must not take the keyboard,
/// check it did not, and check that what it answers `where?` with would open the
/// *next* one the same way.
#[test]
#[cfg_attr(
    not(any(windows, target_os = "macos")),
    ignore = "opens a presentation window, which this build has only on Windows and macOS"
)]
fn a_window_told_not_to_take_the_keyboard_does_not_take_it() {
    let at = scratch("unfocused");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");

    let mut deck = Watched::start(&source, &["--at", "1.1", "--unfocused"]);
    let (ready, before) = deck.wait_for(|line| line.trim() == "ready");
    assert!(ready.is_some(), "the deck never opened; it said: {before:?}");

    deck.say("where?");
    let (resume, heard) = deck.wait_for(|line| line.starts_with("resume: "));
    let resume = resume.unwrap_or_else(|| panic!("no answer to `where?`; it said: {heard:?}"));

    // It reports what it *found*, by asking the operating system which window
    // has the keyboard -- not what it was told. A window shown without being
    // activated cannot have become the foreground one on its own, so this is
    // both halves at once: it did not steal the focus, and it noticed.
    assert!(
        resume.contains("--unfocused"),
        "the deck took the keyboard, or did not notice that it had not: {resume:?}",
    );
    let arguments: Vec<String> =
        resume["resume: ".len()..].split_whitespace().map(str::to_string).collect();
    assert!(
        stage_runtime::Resume::parse(&arguments).unfocused,
        "the next window would take the keyboard: {resume:?}",
    );

    deck.say("quit");
    assert!(deck.ended_within(PATIENCE), "the deck did not close when told to");
}

/// A deck nobody is watching takes no orders and needs no `--reload`.
///
/// The guard on the feature: standard input is a terminal somebody may type
/// into, and a presentation that closed because of a stray keystroke would be a
/// hazard rather than a convenience. `check` is used because it needs no
/// window — what is under test is that the words mean nothing here.
#[test]
fn an_unsupervised_deck_ignores_the_protocol() {
    let at = scratch("unsupervised");
    let source = at.join("talk.rs");
    std::fs::write(&source, hello()).expect("writing the deck");
    let built = stage::toolchain::build_with(&source, &[], false).expect("the deck builds");

    let mut child = Command::new(&built)
        .arg("check")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the deck runs");
    {
        let mut orders = child.stdin.take().expect("piped");
        let _ = writeln!(orders, "quit");
    }
    let out = child.wait_with_output().expect("it finishes");
    assert!(out.status.success(), "`check` should not have been disturbed by what was typed at it");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("slide(s)"), "it did not check the deck: {said}");
}
