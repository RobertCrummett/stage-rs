//! Owning a child process and everything it starts, on a Mac or Linux.
//!
//! The problem is Windows' (`process.rs` there has it at length): a live
//! program is often several processes, and ending the one this runtime started
//! leaves the rest running and holding the pipe it reads. Windows answers with
//! a job object. A POSIX system has the older answer, the **process group**.
//!
//! # The mechanism
//!
//! A live program is started as the leader of a group of its own
//! (`stage-live` asks for it with `CommandExt::process_group(0)`), so the group
//! is born before the program runs an instruction and everything it starts is
//! born into it. There is no window for a child to escape in, which on Windows
//! there is. [`Group::terminate`] ends the whole group with one `kill` of its
//! negative id, and then walks the tree from each leader for anything that left
//! the group on purpose (`setsid`, a daemon's double fork), as Windows walks
//! for what broke away from its job.
//!
//! # However the presentation ends -- nearly
//!
//! Windows closes a job when its last handle goes, which happens even when the
//! runtime dies without unwinding. Nothing here can watch for that from
//! outside, so the endings that can be caught are: a group is ended when it is
//! dropped, and when the process is interrupted, terminated or hung up on --
//! Ctrl-C at the terminal no longer reaches a live program, which is in a group
//! of its own, so the runtime passes it on. A process started with one of those
//! signals ignored keeps ignoring it. **`kill -9` is the one ending that leaves
//! a live program running**: nothing in a process runs after it.
//!
//! # Failure is a limitation, not an error
//!
//! As on Windows: a program that cannot be supervised still runs, and the
//! presenter is told what will not be cleaned up (§34).

use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::error::Result;

/// What is added to a failure, so the sentence says what it costs.
const CONSEQUENCE: &str = "a live program's own children may outlive it";

// `<signal.h>`: the same numbers on a Mac and on Linux.
const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;
/// `SIG_DFL` and `SIG_IGN`, as the handler values `signal` takes and returns.
const DEFAULT: usize = 0;
const IGNORE: usize = 1;

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
    fn getpgid(pid: i32) -> i32;
    fn signal(signal: i32, handler: usize) -> usize;
    fn raise(signal: i32) -> i32;
}

/// The groups alive in this process, for the signal handler to end: a fixed
/// table of atomics, because a handler may touch nothing that allocates or
/// locks. Zero is an empty slot.
static LIVE: [AtomicI32; 64] = [const { AtomicI32::new(0) }; 64];

/// Records a group for the handler, if there is room; a full table only means
/// that group is not ended by a signal, and is still ended on drop.
fn register(group: i32) {
    for slot in &LIVE {
        if slot.compare_exchange(0, group, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            return;
        }
    }
}

/// Forgets a group the handler no longer needs to end.
fn unregister(group: i32) {
    for slot in &LIVE {
        let _ = slot.compare_exchange(group, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// Ends every registered group, then lets the signal do what it would have.
///
/// Async-signal-safe: atomic loads, `kill`, `signal` and `raise`, nothing else.
extern "C" fn pass_on(received: i32) {
    for slot in &LIVE {
        let group = slot.load(Ordering::Acquire);
        if group > 0 {
            // SAFETY: `kill` is async-signal-safe and takes any values.
            unsafe { kill(-group, SIGKILL) };
        }
    }
    // Then whatever was there before -- the terminal title's handler, say --
    // or the signal's default action.
    let slot = ENDINGS.iter().position(|&ending| ending == received);
    let previous = slot.map_or(DEFAULT, |n| PREVIOUS[n].load(Ordering::Acquire));
    if previous > IGNORE {
        // SAFETY: a handler `signal` returned, so of this signature.
        let handler: extern "C" fn(i32) = unsafe { std::mem::transmute(previous) };
        handler(received);
    } else {
        // SAFETY: both are async-signal-safe; the default action is what the
        // signal was going to do before this handler was installed.
        unsafe {
            signal(received, DEFAULT);
            raise(received);
        }
    }
}

/// The endings caught, and the handler each had before, to pass it on to.
const ENDINGS: [i32; 3] = [SIGINT, SIGTERM, SIGHUP];
static PREVIOUS: [std::sync::atomic::AtomicUsize; 3] =
    [const { std::sync::atomic::AtomicUsize::new(DEFAULT) }; 3];

/// Installs [`pass_on`] for the endings it can catch, once, leaving alone any
/// signal this process was started ignoring -- a deck run in the background
/// by a shell that ignores interrupts must go on ignoring them.
fn watch_for_endings() {
    static WATCHING: OnceLock<()> = OnceLock::new();
    WATCHING.get_or_init(|| {
        for (n, ending) in ENDINGS.into_iter().enumerate() {
            // SAFETY: installing a handler of the right signature; the
            // previous one is kept to pass on to, or restored outright if it
            // was "ignore".
            unsafe {
                let previous = signal(ending, pass_on as extern "C" fn(i32) as usize);
                if previous == IGNORE {
                    signal(ending, IGNORE);
                } else {
                    PREVIOUS[n].store(previous, Ordering::Release);
                }
            }
        }
    });
}

/// A process tree, held as process groups.
///
/// Every process put in with [`Group::adopt`] -- and everything it starts --
/// dies when [`Group::terminate`] is called or when this is dropped.
#[derive(Debug)]
pub struct Group {
    /// The leaders adopted: each is its own group's id.
    leaders: Mutex<Vec<i32>>,
}

impl Group {
    /// Creates an empty group, and arranges for groups to be ended when the
    /// process is interrupted.
    ///
    /// # Errors
    ///
    /// None on a POSIX system; the signature is Windows', where a job object
    /// can be refused.
    pub fn new() -> Result<Self> {
        watch_for_endings();
        Ok(Self { leaders: Mutex::new(Vec::new()) })
    }

    /// Takes a process, and everything it goes on to start, into the group.
    ///
    /// # Errors
    ///
    /// When the process does not lead a group of its own -- it was not started
    /// with `process_group(0)` -- because ending its group would end whatever
    /// group it shares, this process's included.
    pub fn adopt(&self, process: &std::process::Child) -> std::result::Result<(), String> {
        let pid =
            i32::try_from(process.id()).map_err(|_| format!("process id {}", process.id()))?;
        // SAFETY: `getpgid` takes any pid and answers -1 for one that is gone.
        let group = unsafe { getpgid(pid) };
        if group != pid {
            return Err(format!(
                "process {pid} does not lead a process group of its own, so it cannot be ended \
                 with everything it starts; {CONSEQUENCE}"
            ));
        }
        if let Ok(mut leaders) = self.leaders.lock() {
            leaders.push(pid);
        }
        register(pid);
        Ok(())
    }

    /// Ends every process in the group.
    ///
    /// Safe to call on an empty or already-ended group, which is what lets the
    /// host call it on every exit without asking first; a restarted child is
    /// adopted into the same group.
    pub fn terminate(&self) {
        let leaders = self
            .leaders
            .lock()
            .map(|mut leaders| std::mem::take(&mut *leaders))
            .unwrap_or_default();
        for leader in leaders {
            // The walk first, while the tree still hangs together: a process
            // whose parent has gone is handed to `launchd` or `init`, and
            // nothing can find it by its family after that. Only from a leader
            // that is still its own group's: a pid can be reused, and a reused
            // one leads nothing of ours.
            // SAFETY: as in `adopt`.
            let escaped =
                if unsafe { getpgid(leader) } == leader { descendants(leader) } else { Vec::new() };
            // SAFETY: `kill` takes any values; a group that is gone answers
            // an error, which is the outcome wanted.
            unsafe { kill(-leader, SIGKILL) };
            for pid in escaped {
                // SAFETY: as above.
                unsafe { kill(pid, SIGKILL) };
            }
            unregister(leader);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// Every process descended from `root`, found by parent id: the ones that
/// left its group on purpose and so are not ended with it.
fn descendants(root: i32) -> Vec<i32> {
    let mut found = Vec::new();
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        for child in children(parent) {
            if !found.contains(&child) && child != root {
                found.push(child);
                pending.push(child);
            }
        }
    }
    found
}

/// A process's children, from the kernel's own list.
#[cfg(target_os = "macos")]
fn children(parent: i32) -> Vec<i32> {
    unsafe extern "C" {
        fn proc_listchildpids(parent: i32, buffer: *mut i32, bytes: i32) -> i32;
    }
    let mut buffer = vec![0i32; 4096];
    let bytes = i32::try_from(buffer.len() * std::mem::size_of::<i32>()).unwrap_or(i32::MAX);
    // SAFETY: the buffer is as long as the length given; the answer is how
    // many pids were written, or -1.
    let count = unsafe { proc_listchildpids(parent, buffer.as_mut_ptr(), bytes) };
    buffer.truncate(usize::try_from(count).unwrap_or(0).min(buffer.len()));
    buffer.retain(|&pid| pid > 0);
    buffer
}

/// A process's children, from `/proc`: every process whose parent it is.
#[cfg(not(target_os = "macos"))]
fn children(parent: i32) -> Vec<i32> {
    let Ok(processes) = std::fs::read_dir("/proc") else { return Vec::new() };
    processes
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| {
            // The parent is the fourth field of `stat`, after a name in
            // parentheses that may itself contain spaces and parentheses.
            std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().is_some_and(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse::<i32>().ok())
                    == Some(parent)
            })
        })
        .collect()
}

/// A process group for a live program, or the reason there is none.
///
/// # Errors
///
/// Never on a POSIX system; see [`Group::new`].
pub fn group() -> std::result::Result<Group, String> {
    Group::new().map_err(|error| format!("{error}; {CONSEQUENCE}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 asks only whether the process exists.
        unsafe { kill(pid, 0) == 0 }
    }

    fn gone_within(pid: i32, child: &mut std::process::Child) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let _ = child.try_wait();
            if !alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_group_ends_its_leader_and_what_the_leader_started() {
        // A shell that starts a sleeper and waits: two processes, one group.
        let mut leader = Command::new("/bin/sh")
            .args(["-c", "sleep 60 & echo $!; wait"])
            .stdout(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("a shell");
        let mut line = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(leader.stdout.take().expect("its output")),
            &mut line,
        )
        .expect("the sleeper's pid");
        let sleeper: i32 = line.trim().parse().expect("a pid");
        let group = Group::new().expect("a group");
        group.adopt(&leader).expect("adopted");
        assert!(alive(sleeper), "the grandchild is running");
        group.terminate();
        let pid = leader.id() as i32;
        assert!(gone_within(pid, &mut leader), "the leader is gone");
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(sleeper) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(sleeper), "and so is what it started");
        group.terminate();
    }

    #[test]
    fn a_process_that_shares_this_ones_group_is_refused() {
        // Ending its group would end this test, and the terminal it runs in.
        let mut shared = Command::new("/bin/sleep").arg("5").spawn().expect("a sleeper");
        let group = Group::new().expect("a group");
        let refused = group.adopt(&shared).expect_err("not a leader");
        assert!(refused.contains("does not lead a process group"), "{refused}");
        let _ = shared.kill();
        let _ = shared.wait();
    }

    #[test]
    fn a_dropped_group_ends_what_it_held() {
        let mut leader =
            Command::new("/bin/sleep").arg("60").process_group(0).spawn().expect("a sleeper");
        let pid = leader.id() as i32;
        {
            let group = Group::new().expect("a group");
            group.adopt(&leader).expect("adopted");
        }
        assert!(gone_within(pid, &mut leader), "dropping the group ended it");
    }
}
