//! Killing a process *tree*, against real processes.
//!
//! The defect this proves gone: `TerminateProcess` ends the process that was
//! spawned and nothing it started. A deck that runs `py solver.py` gets a
//! launcher, which starts the real interpreter — so stopping the launcher left
//! an interpreter running, holding the pipe `stage-live` reads on the frame
//! loop's thread. The visible symptom was a presentation that would not close.
//!
//! So the test is deliberately shaped like the defect: a child that starts a
//! grandchild which would outlive it, and an assertion about the *grandchild*
//! after the child has been stopped. The grandchild reports itself by writing a
//! counter to a file every 50 ms; a counter that stops advancing is a process
//! that is gone.
//!
//! [`survives_without_a_group`] is the control, and it is what makes the other
//! test mean anything: it asserts that the same grandchild, unsupervised, is
//! still counting after its parent has been killed. Without it a broken
//! heartbeat would read as a passing test.
//!
//! Skipped rather than failed where Python is not installed: it belongs to the
//! machine, not to this repository.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use stage_live::host::{Child, Program, Restart};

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

/// A Python interpreter, or `None` if there is not one.
///
/// `py` is in the list on purpose. It is the launcher — the case that made this
/// worth fixing — and this suite is happy to be handed it.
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

/// Paths nothing else in this run will use.
///
/// The process id and a counter, because two `cargo test` runs at once — one in
/// an editor, one in a terminal — would otherwise read each other's heartbeat.
fn scratch(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stem =
        std::env::temp_dir().join(format!("stage-tree-{name}-{}-{unique}", std::process::id()));
    (stem.with_extension("py"), stem.with_extension("beat"), stem.with_extension("stop"))
}

/// A program that starts a grandchild counting to itself, then waits for ever.
///
/// The grandchild inherits the child's pipes, exactly as a launcher's
/// interpreter does — which is the half of the defect that hangs the frame loop
/// rather than merely leaking a process. It stops on its own after twenty
/// seconds, or as soon as the stop file appears, so a failing test cannot leave
/// anything behind.
fn heartbeat_program(name: &str) -> Option<(Program, PathBuf, PathBuf)> {
    let python = python()?;
    let (script, beat, stop) = scratch(name);
    // `os.replace` rather than a bare write: the reader must never catch the
    // file truncated and half written.
    let grandchild = "import sys, os, time\n\
         beat, stop = sys.argv[1], sys.argv[2]\n\
         i = 0\n\
         while i < 400 and not os.path.exists(stop):\n\
         \x20   i += 1\n\
         \x20   tmp = beat + '.tmp'\n\
         \x20   open(tmp, 'w').write(str(i))\n\
         \x20   os.replace(tmp, beat)\n\
         \x20   time.sleep(0.05)\n";
    let body = format!(
        "import subprocess, sys, time\n\
         subprocess.Popen([sys.executable, '-c', {grandchild:?}, sys.argv[1], sys.argv[2]])\n\
         while True:\n\
         \x20   time.sleep(0.05)\n"
    );
    std::fs::write(&script, body).expect("a temporary script");
    let program = Program::new(python)
        .arg(script.to_string_lossy().into_owned())
        .arg(beat.to_string_lossy().into_owned())
        .arg(stop.to_string_lossy().into_owned())
        .restart(Restart::NEVER);
    Some((program, beat, stop))
}

/// The grandchild's counter, or `None` if it has not written one yet.
fn beats(path: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Waits until the grandchild is definitely alive and counting.
fn wait_until_counting(child: &mut Child, beat: &std::path::Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let _ = child.poll();
        if let Some(n) = beats(beat)
            && n >= 2
        {
            return n;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the grandchild never started counting");
}

/// Whether the counter advances over the next second.
///
/// A second is far longer than the 50 ms beat, so a living process cannot look
/// dead merely by being slow.
fn still_counting(beat: &std::path::Path) -> bool {
    let before = beats(beat);
    std::thread::sleep(Duration::from_secs(1));
    beats(beat) != before
}

#[test]

fn a_grandchild_dies_with_the_child_it_was_started_by() {
    let Some((program, beat, stop)) = heartbeat_program("killed") else {
        skip("no Python available");
        return;
    };

    let group = stage_runtime::supervise::group().expect("a process group");
    let mut child = Child::start_under(program, group);
    assert!(child.is_running(), "{:?}", child.status());
    assert_eq!(child.supervision(), None, "the process was adopted");

    let counted = wait_until_counting(&mut child, &beat);

    // What a presenter does at the end of a talk.
    let asked = Instant::now();
    child.shutdown(Duration::from_millis(200));
    assert!(!child.is_running());
    // And it did not hang: the whole point is that stopping is prompt even
    // though a grandchild holds the child's pipes.
    assert!(asked.elapsed() < Duration::from_secs(5), "shutdown took {:?}", asked.elapsed());

    // Give the kernel a moment to finish tearing the job down, then watch.
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !still_counting(&beat),
        "the grandchild outlived the child it was started by (last count {:?}, first {counted})",
        beats(&beat),
    );

    let _ = std::fs::write(&stop, "");
}

#[test]
fn a_grandchild_survives_without_a_group() {
    // The control. This is the defect itself, asserted, so that the test above
    // cannot pass because the heartbeat never worked.
    let Some((program, beat, stop)) = heartbeat_program("orphan") else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    wait_until_counting(&mut child, &beat);
    child.shutdown(Duration::from_millis(200));
    assert!(!child.is_running());

    std::thread::sleep(Duration::from_millis(300));
    let survived = still_counting(&beat);

    // Stop it before asserting anything: a panic here must not leave a process
    // counting for the next twenty seconds.
    std::fs::write(&stop, "").expect("a stop file");
    assert!(survived, "unsupervised, the grandchild is expected to outlive its parent");
}
