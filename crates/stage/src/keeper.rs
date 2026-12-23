//! A talk that stops is opened again where it was.
//!
//! # What this is for
//!
//! The worst thing that can happen to a presentation is its window vanishing
//! in front of a room. Inside the runtime that is hard to reach now: a lost
//! device and a GPU renderer that keeps failing both hand over to the software
//! renderer, and the software renderer keeps its window whatever it meets
//! (`stage_runtime::backends::gave_up_note`). What is left is the process
//! itself ending -- a panic in code nobody thought could panic, an allocation
//! that failed, an abort -- and nothing inside a process can answer for that.
//!
//! So a deck asked to present runs a copy of itself to do the presenting,
//! asks the copy where it is four times a second, and if the copy stops
//! without having been closed, opens a new one there: the same slide and step,
//! camera, window, fullscreen or not. The second stop in a few minutes opens
//! it in software, in case the card was the cause; from the third it opens
//! with only the slide and step, the window and how it was presented, in case
//! something restored was; after the fifth in five minutes it stops and says
//! so, rather than flash a window at the room for ever.
//!
//! # How it knows where the talk is
//!
//! It asks, with the protocol `stage watch` already uses to reopen a rebuilt
//! deck without a flash (`stage_runtime::orders`): the copy runs with
//! `--reload`, answers `where?` with the same `resume:` line it prints when it
//! is closed, and shows its window once a finished frame is in it -- so the
//! window that replaces one that stopped arrives whole rather than empty. The
//! conversation is `crate::toolchain::Running`, the watcher's own. Nothing in
//! the runtime knows the talk is being kept.
//!
//! # When it does not
//!
//! - Under `stage watch`, which keeps the deck already, and in the copy
//!   itself: both run with `--reload`, which is how this recognises them.
//! - A talk somebody closed -- its window, `ctrl-Q` -- ends this too, with the
//!   copy's own exit code and its `resume:` line.
//! - A copy that stopped before it ever said where it was never got as far as
//!   presenting: a deck that cannot start, whose own message says why. It is
//!   not opened again.
//! - `STAGE_UNKEPT=1` in the environment turns all of it off.
//!
//! Ctrl-C at the terminal reaches both processes, as it reached the one there
//! used to be, and ends both.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use crate::toolchain::{Note, Running};

/// How often the talk is asked where it is.
///
/// What a stop can lose: a step taken less than this before it is reopened a
/// step back. A quarter of a second is shorter than anybody presses a key
/// twice, and a `where?` costs the copy one line of formatting.
const ASK_EVERY: Duration = Duration::from_millis(250);

/// How long the copy's last words are waited for once it has exited.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How many stops are allowed within [`STOPS_WITHIN`] before it is not opened
/// again.
const STOPS_ALLOWED: usize = 5;

/// The window [`STOPS_ALLOWED`] is counted over.
const STOPS_WITHIN: Duration = Duration::from_secs(300);

/// Presents through a kept copy, if this run should be kept.
///
/// `None` when it should not -- a watcher's run, the copy itself, the
/// environment saying not to, a platform with no window, or an executable that
/// cannot name itself -- and the caller presents as it always did.
pub fn keep_if_wanted(arguments: &[String]) -> Option<i32> {
    if !cfg!(any(windows, target_os = "macos")) || std::env::var_os("STAGE_UNKEPT").is_some() {
        return None;
    }
    if stage_runtime::Resume::parse(arguments).reload {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    Some(keep(&exe, arguments))
}

/// Presents through a copy of `exe`, opening it again where it was each time it
/// stops, and returns the exit code to leave with.
pub fn keep(exe: &Path, arguments: &[String]) -> i32 {
    let mut arguments = without_reload(arguments);
    let mut stops: Vec<Instant> = Vec::new();
    loop {
        let mut running = match Running::start(exe, &arguments) {
            Ok(running) => running,
            Err(error) => {
                eprintln!("the presentation could not be started: {error}");
                return 1;
            }
        };
        let heard = watch(&mut running);
        let code = heard.status.code().unwrap_or(1);
        if heard.closed || heard.status.success() {
            // What an unkept run would have printed last, consumed on the way
            // through because it is also what `where?` is answered with.
            if heard.closed
                && let Some(here) = &heard.here
            {
                println!("resume: {}", here.join(" "));
            }
            return code;
        }
        let Some(here) = heard.here else {
            // It never said where it was: it did not get as far as presenting,
            // and its own output has said why.
            return code;
        };
        let now = Instant::now();
        stops.retain(|at| now.duration_since(*at) < STOPS_WITHIN);
        stops.push(now);
        if stops.len() > STOPS_ALLOWED {
            eprintln!(
                "the presentation stopped unexpectedly ({}) for the {} time in {} minutes, and is \
                 not being opened again; to open it where it was:",
                heard.status,
                ordinal(stops.len()),
                STOPS_WITHIN.as_secs() / 60
            );
            println!("resume: {}", here.join(" "));
            return code;
        }
        arguments = reopening(&here, stops.len());
        let how = match stops.len() {
            1 => "",
            2 => ", in software",
            _ => ", in software, with only its slide and window",
        };
        eprintln!(
            "the presentation stopped unexpectedly ({}); opening it again at slide {}{how}",
            heard.status,
            value_of(&arguments, "--at").unwrap_or("1")
        );
    }
}

/// What a copy said before it ended, and how it ended.
struct Heard {
    status: ExitStatus,
    /// Where it last said it was.
    here: Option<Vec<String>>,
    /// Whether somebody closed it.
    closed: bool,
}

/// Takes in one thing a copy said.
fn take(note: Note, here: &mut Option<Vec<String>>, closed: &mut bool) {
    match note {
        Note::Resume(arguments) => *here = Some(arguments),
        Note::Left => *closed = true,
        Note::Ready => {}
    }
}

/// Asks a running copy where it is until it ends.
fn watch(running: &mut Running) -> Heard {
    let (mut here, mut closed) = (None, false);
    let mut next = Instant::now();
    let status = loop {
        while let Ok(note) = running.notes.try_recv() {
            take(note, &mut here, &mut closed);
        }
        match running.child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            // Not knowing is not a reason to open a second window over a
            // first that may still be up: say so, and stop keeping it.
            Err(error) => {
                eprintln!("the presentation can no longer be watched: {error}");
                match running.child.wait() {
                    Ok(status) => break status,
                    Err(_) => {
                        return Heard { status: exited_with(1), here, closed: true };
                    }
                }
            }
        }
        if Instant::now() >= next {
            // A closed pipe is a copy on its way out, which the next turn sees.
            let _ = writeln!(running.orders, "where?");
            let _ = running.orders.flush();
            next = Instant::now() + ASK_EVERY;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // The rest of what it said: the reader is still draining the pipe.
    let deadline = Instant::now() + LAST_WORDS;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match running.notes.recv_timeout(left) {
            Ok(note) => take(note, &mut here, &mut closed),
            Err(_) => break,
        }
    }
    Heard { status, here, closed }
}

/// The arguments that open a talk again after its `stops`th stop, from the
/// `resume:` arguments it last gave.
///
/// - Always without `--unfocused`, so the new window takes the keyboard: the
///   one it replaces is gone, and a presenter's next key must reach the talk.
/// - From the second, in software: `--software` added, and the card choice
///   taken out.
/// - From the third, only the slide and step, the window, fullscreen, the fit
///   and `--present`: whatever else was restored may be what stopped it.
fn reopening(here: &[String], stops: usize) -> Vec<String> {
    let kept: &[&str] = &["--at", "--window", "--fit", "--fullscreen", "--present", "--software"];
    let mut out = Vec::new();
    for (flag, value) in flags(here) {
        if flag == "--unfocused" || flag == "--reload" {
            continue;
        }
        if stops >= 2 && (flag == "--gpu" || flag == "--adapter" || flag.starts_with("--adapter="))
        {
            continue;
        }
        if stops >= 3 && !kept.contains(&flag.as_str()) {
            continue;
        }
        out.push(flag);
        out.extend(value);
    }
    if stops >= 2 && !out.iter().any(|argument| argument == "--software") {
        out.push("--software".to_string());
    }
    out
}

/// A command line without `--reload`, which `Running::start` adds.
fn without_reload(arguments: &[String]) -> Vec<String> {
    arguments.iter().filter(|argument| *argument != "--reload").cloned().collect()
}

/// The flags that carry a value as the next argument, as the runtime reads
/// them (`stage_runtime::Resume`).
const VALUED: [&str; 11] = [
    "--fit",
    "--view",
    "--at",
    "--camera",
    "--window",
    "--pane",
    "--blend",
    "--plot",
    "--spotlight",
    "--moved",
    "--adapter",
];

/// A command line as flags, each with its value if it takes one as the next
/// argument. A value written with `=` stays part of its flag's word.
fn flags(arguments: &[String]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let value = VALUED.contains(&word.as_str()).then(|| words.next().cloned()).flatten();
        out.push((word.clone(), value));
    }
    out
}

/// The value given for a flag, if it was given one.
fn value_of<'a>(arguments: &'a [String], flag: &str) -> Option<&'a str> {
    arguments
        .iter()
        .position(|argument| argument == flag)
        .and_then(|at| arguments.get(at + 1))
        .map(String::as_str)
}

/// "second", "third", and so on, for the few numbers this can say.
fn ordinal(n: usize) -> String {
    match n {
        1 => "first".to_string(),
        2 => "second".to_string(),
        3 => "third".to_string(),
        4 => "fourth".to_string(),
        5 => "fifth".to_string(),
        6 => "sixth".to_string(),
        n => format!("{n}th"),
    }
}

/// An exit status meaning "failed", for a copy whose own could not be read.
fn exited_with(code: u32) -> ExitStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt as _;
        ExitStatus::from_raw(code)
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        ExitStatus::from_raw(i32::try_from(code).unwrap_or(1) << 8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    const HERE: &str = "--at 12.3 --camera 2.500,4.000,1.250 --window 10,20,1280,720 --fullscreen \
                        --present --unfocused --adapter 9070 --bounds --pane west,2.0,1.0,1.0";

    #[test]
    fn the_first_stop_reopens_everything_but_the_lost_focus() {
        assert_eq!(
            reopening(&words(HERE), 1),
            words(
                "--at 12.3 --camera 2.500,4.000,1.250 --window 10,20,1280,720 --fullscreen --present \
                 --adapter 9070 --bounds --pane west,2.0,1.0,1.0"
            )
        );
    }

    #[test]
    fn the_second_stop_reopens_in_software() {
        assert_eq!(
            reopening(&words(HERE), 2),
            words(
                "--at 12.3 --camera 2.500,4.000,1.250 --window 10,20,1280,720 --fullscreen --present \
                 --bounds --pane west,2.0,1.0,1.0 --software"
            )
        );
        // Said once, however it was said before.
        let twice = reopening(&words("--at 2.1 --software"), 2);
        assert_eq!(twice, words("--at 2.1 --software"));
    }

    #[test]
    fn the_third_stop_reopens_only_the_slide_and_the_window() {
        assert_eq!(
            reopening(&words(HERE), 3),
            words("--at 12.3 --window 10,20,1280,720 --fullscreen --present --software")
        );
    }

    #[test]
    fn a_card_named_with_an_equals_sign_is_dropped_too() {
        assert_eq!(
            reopening(&words("--at 4.1 --adapter=9070 --gpu"), 1),
            words("--at 4.1 --adapter=9070 --gpu")
        );
        assert_eq!(
            reopening(&words("--at 4.1 --adapter=9070 --gpu"), 2),
            words("--at 4.1 --software")
        );
    }

    #[test]
    fn reload_is_never_passed_on_twice() {
        assert_eq!(without_reload(&words("--at 3 --reload --present")), words("--at 3 --present"));
        assert_eq!(reopening(&words("--at 3 --reload"), 1), words("--at 3"));
    }

    #[test]
    fn the_slide_said_is_the_one_reopened() {
        assert_eq!(value_of(&reopening(&words(HERE), 3), "--at"), Some("12.3"));
        assert_eq!(value_of(&words("--present"), "--at"), None);
    }
}
