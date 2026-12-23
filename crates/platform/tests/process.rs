//! A Job Object holds what it is given, and lets go when told.
//!
//! The OS half of the process-tree fix, tested without `stage-live` in sight —
//! which is the point of this file existing separately. `stage-platform`
//! depends on nothing, so what it offers has to be provable on its own terms:
//! a `std::process::Child`, a group, and a question about whether the process
//! is still there.
//!
//! The other half — a live program whose *grandchild* outlives it, which is the
//! defect this mechanism was built for — is `stage-runtime`'s
//! `tests/supervise.rs`, because that is where a `Child` and a `Group` meet.

// A real window and real processes, through Win32.
#![cfg(windows)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use stage_platform::ProcessGroup;

/// Says a test stood down, in the one format the workspace counts.
///
/// `stage_testkit::skip` is the canonical version, and this repeats its three
/// lines rather than taking the dependency: the prefix is what makes a run
/// countable (`cargo test … --nocapture 2>&1 | grep -c '^SKIP: '`), and this
/// crate should not acquire a test dependency on an image library to print one
/// line. If the format ever changes, it changes in both.
fn skip(reason: &str) {
    eprintln!("SKIP: {reason}");
}

/// A process that will sit there for a minute unless something stops it.
///
/// `ping` rather than `timeout` or `pause`: it needs no console and no stdin,
/// which a test harness gives it neither of.
fn a_patient_process() -> Option<Child> {
    Command::new("cmd.exe")
        .args(["/c", "ping", "-n", "60", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// Whether a child has exited, waiting up to `within` for it to.
fn exited(child: &mut Child, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn a_group_ends_the_process_it_adopted() {
    let Some(mut child) = a_patient_process() else {
        skip("cmd.exe would not start");
        return;
    };
    let group = ProcessGroup::new().expect("a job object");
    group.adopt(&child).expect("the process is adopted");

    // Still there: otherwise the assertion below would pass on a process that
    // had simply finished, which is the way this test could lie.
    assert!(!exited(&mut child, Duration::from_millis(200)), "it exited before being asked to");

    group.terminate();
    assert!(exited(&mut child, Duration::from_secs(5)), "the adopted process outlived its group");
}

#[test]
fn dropping_a_group_ends_it_too() {
    // `KILL_ON_JOB_CLOSE` rather than `TerminateJobObject`: the guarantee that
    // survives a runtime dying without running a single destructor, which is
    // the one that cannot be written in Rust.
    let Some(mut child) = a_patient_process() else {
        skip("cmd.exe would not start");
        return;
    };
    {
        let group = ProcessGroup::new().expect("a job object");
        group.adopt(&child).expect("the process is adopted");
    }
    assert!(exited(&mut child, Duration::from_secs(5)), "closing the last handle did not end it");
}

#[test]
fn a_group_reports_rather_than_refusing() {
    // §34: a machine that will not give a job object is a limitation to say out
    // loud, and `group()` is the form that says it in a sentence.
    match stage_platform::process::group() {
        Ok(group) => group.terminate(),
        Err(why) => {
            assert!(!why.is_empty(), "a refusal must say something");
            assert!(why.contains("outlive"), "it must say what it costs: {why}");
            skip(&format!("no job objects here: {why}"));
        }
    }
}
