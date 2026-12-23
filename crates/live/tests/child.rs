//! Running a real external program.
//!
//! §23's requirement is that the protocol be language-independent, and the only
//! honest test of that is a client written in another language. These drive
//! `examples/live/stage_live.py` — the same module a solver would use — through
//! a real process, real pipes and real exits.
//!
//! Skipped rather than failed where Python is not installed: it belongs to the
//! machine, not to this repository.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use stage_live::host::{Child, Program, Restart};
use stage_live::{Message, Report, Status, Value};

/// Says a test stood down, in the one format the workspace counts.
///
/// `stage_testkit::skip` is the canonical version, and this repeats its three
/// lines rather than taking the dependency: the prefix is what makes a run
/// countable (`cargo test … --nocapture 2>&1 | grep -c '^SKIP: '`), and neither
/// this crate nor `stage-live` should acquire a test dependency on an image
/// library to print one line. If the format ever changes, it changes in both.
fn skip(reason: &str) {
    eprintln!("SKIP: {reason}");
}

/// Where `stage_live.py` lives.
fn client_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/live")
}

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

/// Writes a script beside the client module and returns a program that runs it.
fn script(name: &str, body: &str) -> Option<Program> {
    let python = python()?;
    let dir = client_directory();
    if !dir.join("stage_live.py").is_file() {
        return None;
    }
    // The process id and a counter, because a fixed name is shared between two
    // `cargo test` runs at once — one in an editor, one in a terminal — and
    // each of them overwrites the other's script between the write and the
    // spawn. That fails rarely and unrepeatably, which is the worst kind of
    // test.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("stage-live-{name}-{}-{unique}.py", std::process::id()));
    // The client module is imported from its own directory, which is also where
    // a real solver would sit.
    let preamble = format!(
        "import sys\nsys.path.insert(0, r{:?})\nimport stage_live as live\n",
        dir.display().to_string()
    );
    std::fs::write(&path, preamble + body).expect("a temporary script");
    Some(Program::new(python).arg(path.to_string_lossy().into_owned()).restart(Restart::NEVER))
}

/// Polls until `done` says so, or gives up.
fn drain(
    child: &mut Child,
    until: Duration,
    mut done: impl FnMut(&[Report]) -> bool,
) -> Vec<Report> {
    let deadline = Instant::now() + until;
    let mut all = Vec::new();
    while Instant::now() < deadline {
        all.extend(child.poll());
        if done(&all) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    all
}

fn updates(reports: &[Report]) -> Vec<(&str, &Value)> {
    reports
        .iter()
        .filter_map(|report| match report {
            Report::Message(Message::Update { target, value }) => Some((target.as_str(), value)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_python_client_can_update_named_objects() {
    // The whole point of §23, end to end: another language, another process,
    // and a name the deck chose.
    let Some(program) = script(
        "updates",
        "live.wait_for_hello()\n\
         live.scalar('misfit', 2.31)\n\
         live.text('status', 'converged')\n\
         live.series('curve', [(0, 1), (1, 4), (2, 9)])\n",
    ) else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    assert!(child.is_running(), "{:?}", child.status());
    child.send(&Message::Hello {
        version: stage_live::VERSION,
        targets: vec!["misfit".into(), "status".into(), "curve".into()],
    });

    let reports = drain(&mut child, Duration::from_secs(20), |r| updates(r).len() >= 3);
    let updates = updates(&reports);
    assert_eq!(updates.len(), 3, "{reports:#?}");
    assert_eq!(updates[0], ("misfit", &Value::Scalar(2.31)));
    assert_eq!(updates[1], ("status", &Value::Text("converged".into())));
    assert_eq!(updates[2], ("curve", &Value::Series(vec![[0.0, 1.0], [1.0, 4.0], [2.0, 9.0]])));
}

#[test]
fn an_image_survives_the_round_trip_byte_for_byte() {
    // The payload that would be absurd as text, and the one §52 wants for a
    // live model.
    let Some(program) = script(
        "image",
        "live.wait_for_hello()\n\
         live.image('model', 2, 2, bytes(range(16)))\n",
    ) else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: vec!["model".into()] });

    let reports = drain(&mut child, Duration::from_secs(20), |r| !updates(r).is_empty());
    let updates = updates(&reports);
    assert_eq!(updates.len(), 1, "{reports:#?}");
    assert_eq!(updates[0].1, &Value::Image { width: 2, height: 2, rgba: (0..16).collect() });
}

#[test]
fn what_the_child_prints_is_passed_through_rather_than_parsed() {
    // Scientific code prints. stderr stays a free-for-all precisely so that a
    // stray `print` cannot corrupt a frame.
    let Some(program) = script(
        "stderr",
        "live.wait_for_hello()\n\
         print('a warning nobody suppressed', file=sys.stderr)\n\
         live.scalar('x', 1.0)\n",
    ) else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: vec!["x".into()] });

    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Stderr(_))) && !updates(r).is_empty()
    });
    assert!(
        reports.iter().any(|r| matches!(r, Report::Stderr(line) if line.contains("a warning"))),
        "{reports:#?}"
    );
    assert_eq!(updates(&reports).len(), 1, "and the protocol still worked");
}

#[test]
fn a_line_of_stderr_that_is_not_utf8_does_not_stop_the_drain() {
    // Python on Windows writes stderr in the machine's ANSI code page, so an
    // accented character in a traceback is not UTF-8. The drain used to stop on
    // the first one, and stopping is far worse than losing the line: nothing
    // reads the pipe afterwards, so the child blocks on its next few kilobytes
    // of output and never sends another result.
    let Some(program) = script(
        "raw-stderr",
        "live.wait_for_hello()\n\
         sys.stderr.buffer.write(b'a byte no code page agrees on: \\xff\\n')\n\
         sys.stderr.buffer.flush()\n\
         print('and the drain is still here', file=sys.stderr)\n\
         sys.stderr.flush()\n\
         live.scalar('x', 1.0)\n",
    ) else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: vec!["x".into()] });

    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Stderr(line) if line.contains("still here")))
            && !updates(r).is_empty()
    });
    assert!(
        reports.iter().any(|r| matches!(r, Report::Stderr(line) if line.contains("no code page"))),
        "the bad line itself arrives, lossily: {reports:#?}"
    );
    assert!(
        reports.iter().any(|r| matches!(r, Report::Stderr(line) if line.contains("still here"))),
        "and so does the one after it: {reports:#?}"
    );
    assert_eq!(updates(&reports).len(), 1, "and the child was never blocked on a full pipe");
}

#[test]
fn a_restarted_child_is_greeted_again() {
    // A replacement is a new process and knows nothing of what the first one
    // was told. Sending the inventory only once left every restarted client
    // blocked in `wait_for_hello` for the rest of the talk, with a status of
    // `Running` and nothing anywhere saying why it had gone quiet.
    let Some(program) = script(
        "greeting",
        "targets = live.wait_for_hello()\n\
         live.text('who', ','.join(targets))\n\
         sys.exit(1)\n",
    ) else {
        skip("no Python available");
        return;
    };
    let program = program.restart(Restart { attempts: 1, delay: Duration::from_millis(20) });

    let mut child = Child::start(program);
    child.greet(Message::Hello {
        version: stage_live::VERSION,
        targets: vec!["who".into(), "curve".into()],
    });

    let reports = drain(&mut child, Duration::from_secs(30), |r| updates(r).len() >= 2);
    let updates = updates(&reports);
    assert_eq!(updates.len(), 2, "one from each process: {reports:#?}");
    assert_eq!(
        updates[1],
        ("who", &Value::Text("who,curve".into())),
        "the second process was told the same inventory as the first"
    );
    assert_eq!(child.restarts(), 1);
}

#[test]
fn a_client_that_reports_a_failure_is_heard() {
    let Some(program) =
        script("failure", "live.wait_for_hello()\nlive.failed('the matrix is singular')\n")
    else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: Vec::new() });

    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Message(Message::Failed(_))))
    });
    assert!(
        reports
            .iter()
            .any(|r| matches!(r, Report::Message(Message::Failed(m)) if m.contains("singular"))),
        "{reports:#?}"
    );
}

#[test]
fn a_child_that_exits_leaves_the_presentation_running() {
    // §53's requirement, and the one that shapes everything: a dead solver must
    // not take the talk down with it.
    let Some(program) = script("exits", "live.wait_for_hello()\nsys.exit(3)\n") else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: Vec::new() });

    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Exited { .. }))
    });
    let exit = reports
        .iter()
        .find_map(|r| match r {
            Report::Exited { code, status } => Some((code, status)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected an exit: {reports:#?}"));
    assert_eq!(*exit.0, Some(3));
    assert!(matches!(exit.1, Status::Stopped { .. }), "{:?}", exit.1);
    assert!(!child.is_running());
}

#[test]
fn a_child_that_dies_is_restarted_the_agreed_number_of_times() {
    // §53. Backoff doubles, so a program that fails instantly on startup is not
    // respawned as fast as the machine can fork for the rest of a talk.
    let Some(program) = script("restart", "sys.exit(1)\n") else {
        skip("no Python available");
        return;
    };
    let program = program.restart(Restart { attempts: 2, delay: Duration::from_millis(20) });

    let mut child = Child::start(program);
    let reports = drain(&mut child, Duration::from_secs(30), |r| {
        r.iter().filter(|x| matches!(x, Report::Exited { .. })).count() >= 3
    });
    let exits = reports.iter().filter(|r| matches!(r, Report::Exited { .. })).count();
    assert_eq!(exits, 3, "the first run and two restarts: {reports:#?}");
    assert_eq!(child.restarts(), 2, "the budget is a total, not a rate");
    assert!(matches!(child.status(), Status::Stopped { .. }), "{:?}", child.status());

    // And it stays stopped: a budget that reset would keep trying for the rest
    // of the talk, which is exactly what it did before it had its own field.
    let after = drain(&mut child, Duration::from_millis(500), |_| false);
    assert!(after.is_empty(), "{after:#?}");
    assert!(!child.is_running());
}

#[test]
fn a_child_that_finishes_is_not_run_again() {
    // Exit code zero is "finished", not "died". The budget was consulted before
    // the code was, so a solver that converged and exited cleanly was started
    // again from the top -- three times by default, replaying its whole curve
    // on the slide each time.
    let Some(program) = script("finishes", "sys.exit(0)\n") else {
        skip("no Python available");
        return;
    };
    let program = program.restart(Restart { attempts: 3, delay: Duration::from_millis(20) });

    let mut child = Child::start(program);
    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Exited { .. }))
    });
    let Status::Stopped { reason } = child.status() else {
        panic!("a clean exit is the end of it: {:?} {reports:#?}", child.status())
    };
    assert_eq!(reason, "finished");

    // And it stays finished, for longer than every backoff there would be.
    let after = drain(&mut child, Duration::from_millis(500), |_| false);
    assert!(after.is_empty(), "{after:#?}");
    assert_eq!(child.restarts(), 0);
    assert!(!child.is_running());
}

#[test]
fn what_a_child_said_before_exiting_is_all_delivered() {
    // More than one poll's worth, written in a burst, and then gone. The exit
    // used to be acted on as soon as a poll stopped -- at its bound as readily
    // as at the end -- and everything still queued was dropped with the pipe:
    // the value left on the slide was the 4096th rather than the last.
    let Some(program) = script(
        "lastwords",
        "for n in range(6000):\n\
         \x20   live.scalar('misfit', float(n))\n",
    ) else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    // Long enough for it to have written everything and exited before the
    // first poll, which is the order that lost the tail.
    std::thread::sleep(Duration::from_secs(3));

    let reports = drain(&mut child, Duration::from_secs(20), |r| {
        r.iter().any(|x| matches!(x, Report::Exited { .. }))
    });
    assert!(reports.iter().any(|r| matches!(r, Report::Exited { .. })), "it never exited");
    let last = updates(&reports).last().map(|(_, value)| (*value).clone());
    assert_eq!(last, Some(Value::Scalar(5999.0)), "the last value sent is the one that counts");
    assert_eq!(child.received(), 6000, "and every one of them was read");
}

#[test]
fn a_shutdown_is_asked_for_before_it_is_enforced() {
    // A solver holding a file open should get the chance to close it.
    let Some(program) = script(
        "shutdown",
        "live.wait_for_hello()\n\
         live.listen()\n\
         import time\n\
         while not live.should_stop():\n\
         \x20   time.sleep(0.01)\n\
         live.log('stopping cleanly')\n",
    ) else {
        skip("no Python available");
        return;
    };
    let mut child = Child::start(program);
    child.send(&Message::Hello { version: stage_live::VERSION, targets: Vec::new() });
    // Give it a moment to reach its loop.
    drain(&mut child, Duration::from_millis(1500), |_| false);

    child.shutdown(Duration::from_secs(5));
    assert!(!child.is_running());
    assert!(matches!(child.status(), Status::Stopped { .. }));
}

/// A supervisor that records rather than kills.
///
/// The real one is a Job Object in `stage-platform` and is tested against real
/// grandchildren there (`platform/tests/process.rs`). What is checked here is
/// the contract this crate promises: adopted once per spawn — restarts
/// included, since a replacement is a new process and would otherwise escape —
/// and terminated when the process goes, however it goes.
#[derive(Default)]
struct Spy {
    adopted: std::sync::atomic::AtomicUsize,
    terminated: std::sync::atomic::AtomicUsize,
    /// Whether to refuse, standing in for an operating system that will not
    /// give a group.
    refuse: bool,
}

impl stage_live::Supervisor for Spy {
    fn adopt(&self, _process: &std::process::Child) -> Result<(), String> {
        self.adopted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.refuse { Err("no group to be had".into()) } else { Ok(()) }
    }

    fn terminate(&self) {
        self.terminated.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Spy {
    fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.adopted.load(Relaxed), self.terminated.load(Relaxed))
    }
}

#[test]
fn every_process_is_adopted_and_the_group_ends_with_it() {
    // A failing exit, because a clean one is finished and has no replacement.
    let Some(program) = script("supervised", "sys.exit(1)\n") else {
        skip("no Python available");
        return;
    };
    let program = program.restart(Restart { attempts: 1, delay: Duration::from_millis(20) });

    let spy = std::sync::Arc::new(Spy::default());
    let mut child = Child::start_under(program, spy.clone());
    assert_eq!(child.supervision(), None, "a group that accepted has nothing to report");

    drain(&mut child, Duration::from_secs(30), |r| {
        r.iter().filter(|x| matches!(x, Report::Exited { .. })).count() >= 2
    });

    let (adopted, terminated) = spy.counts();
    assert_eq!(adopted, 2, "the first process and its replacement, not just the first");
    assert!(terminated >= 2, "each exit takes whatever the process left behind with it");
}

#[test]
fn a_group_that_is_refused_is_reported_and_the_program_still_runs() {
    // §34's rule for a facility the machine will not give: say what is lost,
    // and carry on. A solver that cannot be supervised is still a solver.
    let Some(program) = script("unsupervised", "live.wait_for_hello()\nlive.scalar('x', 1.0)\n")
    else {
        skip("no Python available");
        return;
    };
    let spy = std::sync::Arc::new(Spy { refuse: true, ..Spy::default() });
    let mut child = Child::start_under(program, spy);
    assert!(child.is_running(), "{:?}", child.status());
    assert_eq!(child.supervision(), Some("no group to be had"));

    child.send(&Message::Hello { version: stage_live::VERSION, targets: vec!["x".into()] });
    let reports = drain(&mut child, Duration::from_secs(20), |r| !updates(r).is_empty());
    assert_eq!(updates(&reports).len(), 1, "and it did its job: {reports:#?}");
}

#[test]
fn a_program_that_cannot_be_run_says_so_rather_than_panicking() {
    // §34, and the case a presenter actually hits: a solver that is not on this
    // machine. The presentation must still open.
    let mut child = Child::start(Program::new("no-such-program-anywhere").restart(Restart::NEVER));
    assert!(!child.is_running());
    let Status::Stopped { reason } = child.status() else {
        panic!("expected a stopped child: {:?}", child.status())
    };
    assert!(reason.contains("no-such-program-anywhere"), "{reason}");
    assert!(child.poll().is_empty(), "nothing to report from a process that never started");
    assert!(!child.send(&Message::Shutdown), "and nothing to send to");
}
