//! Children that behave badly, and the promises that have to survive them.
//!
//! `child.rs` drives a client that cooperates, which is the honest test of §23's
//! language independence. This file is the other half: a solver written by
//! somebody in a hurry, or by nobody in particular, and the frame loop's right
//! to keep running anyway (§34, §53).
//!
//! Each of these was a real failure before it was a test. A child writing
//! updates in a loop with nothing to slow it down produced 12.8 million reports
//! in one `poll` and a thirty-gigabyte allocation on the way to an abort; a
//! child that never read its stdin held a caller sending a large `Hello` for 89
//! seconds.
//!
//! **Every one of them is bounded in wall-clock time**, because the regression
//! each guards against is a *hang*: a test that waited for the answer would
//! stop reporting a failure and start being one.
//!
//! Skipped rather than failed where Python is not installed: an interpreter
//! belongs to the machine, not to this repository.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use stage_live::host::{Child, Program, Restart};
use stage_live::{Message, Report, Value};

/// Says a test stood down, in the one format the workspace counts.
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
        let ok = Command::new(candidate)
            .arg("-c")
            .arg("pass")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

/// Writes a script beside the client module and returns its path.
///
/// The process id and a counter, because two `cargo test` runs at once — one in
/// an editor, one in a terminal — otherwise overwrite each other's scripts
/// between the write and the spawn.
fn write_script(name: &str, body: &str) -> Option<PathBuf> {
    let dir = client_directory();
    if !dir.join("stage_live.py").is_file() {
        return None;
    }
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir()
        .join(format!("stage-hostile-{name}-{}-{unique}.py", std::process::id()));
    let preamble = format!(
        "import sys\nsys.path.insert(0, r{:?})\nimport stage_live as live\n",
        dir.display().to_string()
    );
    std::fs::write(&path, preamble + body).expect("a temporary script");
    Some(path)
}

/// A [`Program`] that runs a script, or `None` if there is no Python.
fn script(name: &str, body: &str) -> Option<Program> {
    let python = python()?;
    let path = write_script(name, body)?;
    Some(Program::new(python).arg(path.to_string_lossy().into_owned()).restart(Restart::NEVER))
}

#[test]
fn a_child_writing_as_fast_as_it_can_costs_a_bounded_poll() {
    // The abort this bound exists for. The loop below has no sleep in it, which
    // is not a contrived thing for a solver to do — a tight inner loop
    // reporting every iteration is the ordinary shape — and `poll` used to
    // return however many messages had accumulated since the last frame.
    let Some(program) = script(
        "flood",
        "live.wait_for_hello()\n\
         n = 0\n\
         while True:\n\
         \x20   live.scalar('misfit', n)\n\
         \x20   live.scalar('iteration', n)\n\
         \x20   n += 1\n",
    ) else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    child.greet(Message::Hello {
        version: stage_live::VERSION,
        targets: vec!["misfit".into(), "iteration".into()],
    });

    // Sixty polls, which is a second of a talk. Each is timed on its own,
    // because the failure being guarded against is one frame taking minutes
    // rather than an average creeping up.
    let mut worst = Duration::ZERO;
    let mut most = 0usize;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut polls = 0;
    while polls < 60 && Instant::now() < deadline {
        let began = Instant::now();
        let reports = child.poll();
        worst = worst.max(began.elapsed());
        most = most.max(reports.len());
        polls += 1;
        // What a frame loop does between polls.
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(polls, 60, "the polls themselves took longer than the whole budget");
    assert!(worst < Duration::from_millis(500), "one poll took {worst:?}");
    // Two names, so two updates survive coalescing however many arrived. The
    // slack is for the `Hello` echo a client might send and for stderr.
    assert!(most <= 16, "a poll returned {most} reports");
    // And it really did flood: without this the test would pass against a child
    // that never started.
    assert!(
        child.received() > 1_000,
        "only {} message(s) arrived, so nothing was being bounded",
        child.received()
    );

    child.shutdown(Duration::from_millis(200));
}

#[test]
fn only_the_newest_value_for_a_name_survives_a_poll() {
    // The other half of the bound above, stated as a property rather than as a
    // count: a thousand values for one curve between two frames are a thousand
    // layouts of which nine hundred and ninety-nine are drawn over before
    // anybody sees them.
    let Some(program) = script(
        "coalesce",
        "live.wait_for_hello()\n\
         for n in range(500):\n\
         \x20   live.scalar('misfit', n)\n\
         live.text('status', 'done')\n\
         live.log('and a log survives')\n\
         sys.stdout.flush()\n\
         import time\n\
         time.sleep(30)\n",
    ) else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    child.greet(Message::Hello {
        version: stage_live::VERSION,
        targets: vec!["misfit".into(), "status".into()],
    });

    let mut all = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        all.extend(child.poll());
        if all.iter().any(|r| matches!(r, Report::Message(Message::Log(_)))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let misfits: Vec<f64> = all
        .iter()
        .filter_map(|r| match r {
            Report::Message(Message::Update { target, value: Value::Scalar(x) })
                if target == "misfit" =>
            {
                Some(*x)
            }
            _ => None,
        })
        .collect();
    assert!(!misfits.is_empty(), "nothing arrived at all: {all:#?}");
    assert!(misfits.len() < 500, "nothing was coalesced: {} arrived whole", misfits.len());
    assert_eq!(
        misfits.last().copied(),
        Some(499.0),
        "the value that survives is the newest, not the first"
    );
    // All 500 are still *counted*: "has this thing said anything" is a question
    // about the child, not about what was worth drawing.
    assert!(child.received() >= 500, "{} counted", child.received());
    // And what happened rather than what a value became is kept whole.
    assert!(
        all.iter().any(|r| matches!(r, Report::Message(Message::Log(m)) if m.contains("survives"))),
        "{all:#?}"
    );

    child.shutdown(Duration::from_millis(200));
}

#[test]
fn a_child_that_never_reads_its_input_does_not_hold_the_caller() {
    // 89 seconds, measured, on the frame loop's own thread — with the doc
    // comment on `send` asserting it could not happen. A solver that does its
    // work and reports results without ever looking at its stdin is the
    // ordinary shape, not a hostile one; all it takes to turn that into a
    // frozen talk is a `Hello` bigger than one pipe buffer.
    let Some(program) = script("deaf", "import time\ntime.sleep(30)\n") else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    // Far past any pipe buffer: 64 KiB is the usual Windows default and 64 KiB
    // the usual Linux one, so a megabyte and a half leaves no room for doubt.
    let targets: Vec<String> = (0..200).map(|n| format!("{n:->8192}")).collect();
    let greeting = Message::Hello { version: stage_live::VERSION, targets };
    assert!(
        stage_live::protocol::encode(&greeting).len() > 1 << 20,
        "the greeting has to be bigger than a pipe buffer for this to test anything"
    );

    let began = Instant::now();
    child.greet(greeting);
    let took = began.elapsed();
    assert!(took < Duration::from_secs(1), "greet held the caller for {took:?}");

    // And the presentation carries on: a child that is not listening is not an
    // error anybody has to handle.
    assert!(child.is_running(), "{:?}", child.status());
    let began = Instant::now();
    let _ = child.poll();
    assert!(began.elapsed() < Duration::from_secs(1), "and neither does a poll");

    child.shutdown(Duration::from_millis(200));
}

#[test]
fn a_shutdown_is_not_held_up_by_a_child_that_is_not_listening() {
    // The same child, at the other end of the talk. Closing stdin is how a
    // client blocked on a read is told to stop, and the writing thread is what
    // closes it — so a queue that could not be drained must not keep `shutdown`
    // waiting either.
    let Some(program) = script("deaf-shutdown", "import time\ntime.sleep(30)\n") else {
        skip("no Python available");
        return;
    };

    let mut child = Child::start(program);
    for _ in 0..64 {
        child.send(&Message::Log("x".repeat(4096)));
    }
    let began = Instant::now();
    child.shutdown(Duration::from_millis(200));
    let took = began.elapsed();
    assert!(took < Duration::from_secs(5), "shutdown took {took:?}");
    assert!(!child.is_running());
}

// --- the Python client -------------------------------------------------------

/// Runs a script with raw bytes on its stdin and returns what it printed.
///
/// The only way to test the *client's* bounds: `Child::send` encodes valid
/// frames and nothing else, so a client's behaviour on a frame that is not one
/// cannot be reached through the host. Bounded by a deadline, because a client
/// that blocks is exactly the regression being watched for.
fn feed(name: &str, body: &str, bytes: &[u8]) -> Option<(bool, String)> {
    let python = python()?;
    let path = write_script(name, body)?;
    let mut process = Command::new(python)
        .arg(path.to_string_lossy().into_owned())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("an interpreter");

    let mut stdin = process.stdin.take().expect("a pipe");
    // Written on a thread of its own, because the client may well stop reading
    // — that is half of what is being tested — and a pipe nobody is reading
    // blocks the writer.
    let bytes = bytes.to_vec();
    let written = std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
        let _ = stdin.flush();
        // and dropped, which is the end-of-file the client needs to stop.
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match process.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = process.kill();
                let _ = written.join();
                let output = process.wait_with_output().expect("output");
                panic!("the client never finished: {}", String::from_utf8_lossy(&output.stderr));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let _ = written.join();
    let output = process.wait_with_output().expect("output");
    Some((output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned()))
}

/// A frame with an arbitrary length prefix and body.
fn framed(length: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = length.to_le_bytes().to_vec();
    bytes.extend_from_slice(body);
    bytes
}

#[test]
fn the_python_client_refuses_a_frame_it_could_not_hold() {
    // The client's half of `MAX_FRAME`. Without it a length prefix of
    // `u32::MAX` is four gigabytes of `_read_exactly` — which in Python is a
    // list of chunks growing until the machine gives up, on a solver that was
    // told to read one message.
    let report = "m = live.read_message()\n\
                  print('got', repr(m), file=sys.stderr)\n\
                  print('stopping', live.should_stop(), file=sys.stderr)\n";

    let Some((ok, said)) = feed("client-huge", report, &framed(u32::MAX, b"")) else {
        skip("no Python available");
        return;
    };
    assert!(ok, "the client should stand down rather than fail: {said}");
    assert!(said.contains("got None"), "{said}");
    assert!(said.contains("stopping True"), "{said}");
}

#[test]
fn the_python_client_returns_rather_than_raising_on_a_frame_that_stops_short() {
    // Three shapes of truncation, and none of them may raise. A raised
    // exception inside `listen`'s thread is the worst of them: the thread dies,
    // nothing else reads stdin, and `should_stop()` answers false for the rest
    // of the talk — so a solver in a polling loop never stops.
    let report = "m = live.read_message()\n\
                  print('got', repr(m), file=sys.stderr)\n";

    // A body shorter than the header it promises.
    let Some((ok, said)) = feed("client-short-header", report, &framed(20, b"abcdef")) else {
        skip("no Python available");
        return;
    };
    assert!(ok, "{said}");
    assert!(said.contains("got None"), "a body that never arrives is end of input: {said}");

    // A body too short even to hold a kind and a name length.
    let (ok, said) = feed("client-stub", report, &framed(2, b"ab")).expect("python");
    assert!(ok, "{said}");
    assert!(said.contains("got ("), "a verdict rather than a traceback: {said}");

    // A name length that runs off the end of its own body.
    let mut body = vec![7u8];
    body.extend_from_slice(&u32::MAX.to_le_bytes());
    let (ok, said) =
        feed("client-runaway-name", report, &framed(body.len() as u32, &body)).expect("python");
    assert!(ok, "{said}");
    assert!(said.contains("got ("), "a verdict rather than a traceback: {said}");
}

#[test]
fn a_listener_that_falls_over_still_says_stop() {
    // `listen` runs `read_message` on a daemon thread, and a solver's whole
    // shutdown path is `while not live.should_stop()`. An exception in that
    // thread used to end it silently and leave the flag false for ever — so the
    // solver polled a flag nothing could ever set, and the only thing that
    // stopped it was the kill at the end of `shutdown`.
    //
    // Raised deliberately here, from outside, because after the bounds above
    // there is no longer an input that provokes one — which is the point: the
    // guarantee is about *any* exception, not about the ones we can name.
    let body = "import time\n\
                def boom():\n\
                \x20   raise RuntimeError('the listener fell over')\n\
                live.read_message = boom\n\
                live.listen()\n\
                for _ in range(200):\n\
                \x20   if live.should_stop():\n\
                \x20       print('stopped', file=sys.stderr)\n\
                \x20       break\n\
                \x20   time.sleep(0.01)\n\
                else:\n\
                \x20   print('never stopped', file=sys.stderr)\n";

    let Some((ok, said)) = feed("client-listener", body, b"") else {
        skip("no Python available");
        return;
    };
    assert!(ok, "{said}");
    assert!(said.contains("stopped") && !said.contains("never stopped"), "{said}");
}
