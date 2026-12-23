//! Owning a child process and everything it starts.
//!
//! # The problem this exists for
//!
//! `TerminateProcess` kills one process. A live program (§23) is often not one
//! process: `py.exe` is a launcher that runs the real interpreter and waits for
//! it, a `.bat` runs under `cmd.exe`, `mpiexec` runs ranks. Killing the one this
//! runtime spawned leaves the rest of the tree running, and — because the
//! grandchildren inherit the child's stdout — holding the pipe `stage-live`
//! reads on the frame-loop thread. So the symptom is not a stray process in Task
//! Manager, it is a presentation that will not close.
//!
//! # The mechanism
//!
//! A **Job Object**. A process assigned to a job takes its children into the job
//! with it, so the job is the tree. `TerminateJobObject` ends all of them at
//! once, and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` ends them when the last handle
//! closes — which happens on drop, and also when the runtime dies without
//! running a single destructor. That second guarantee is the one that cannot be
//! written in Rust.
//!
//! # And a walk of the tree, because a job is not always enough
//!
//! A job holds what is created *inside* it. A launcher that starts the real
//! program with `CREATE_BREAKAWAY_FROM_JOB` -- or through a broker that does --
//! leaves the job holding the launcher and nothing else, and the process that
//! matters carries on outside it. This is not hypothetical: the Python install
//! manager that the Microsoft Store puts on `PATH` as `python.exe` does exactly
//! that, and was found doing it by the test that spawns a Python which spawns
//! a Python. Adopting the launcher suspended, before it had run a single
//! instruction, changed nothing: the interpreter still landed in no job at all.
//!
//! So [`Group::terminate`] also walks the process tree by parent id, from every
//! process it was asked to hold, and ends what it finds. A parent id is kept
//! after the parent dies and can be reused by a later process, so the walk
//! trusts it only when the creation times agree: a child born before its
//! supposed parent belongs to an earlier holder of that id and is left alone,
//! and a root whose id now names a process that started at a different time is
//! not followed at all.
//!
//! # This crate depends on nothing
//!
//! [`Group`] is a plain type with two inherent methods. It implements no trait
//! from anywhere else, and this crate takes no dependency to offer it.
//!
//! That is deliberate and was reversed once. The first version implemented
//! `stage_live::Supervisor` here, which reads well — the consumer owning the
//! interface is ordinary dependency inversion — and cost more than it looked.
//! It made `stage-platform` depend on `stage-live`, so every consumer of a
//! *window* compiled the live-data crate first: two seconds added to a serial
//! chain that AGENTS.md §68 already identifies as most of a workspace build,
//! paid by `stage-render-d3d11`, which has no interest in external processes.
//!
//! The deciding cost was future rather than present. ADR-0011 assigns process
//! spawning and pipes to *this* crate, and §23 names local sockets, named pipes
//! and shared memory for large numerical arrays as the next things to
//! investigate for IPC. Every one of those is an OS call, so every one of them
//! would need `stage-live` to depend on this crate — a cycle, undone only by
//! undoing that dependency first. So the trait stays in `stage-live`, `Group`
//! stays ignorant of it, and `stage-runtime` — which depends on both already —
//! joins them in a dozen lines (`stage_runtime::supervise`).
//!
//! # Failure is a limitation, not an error
//!
//! Everything here can fail — a job object is a kernel object like any other,
//! and a process already inside somebody else's job may be refused. A live
//! program that cannot be supervised still runs; what the presenter gets is a
//! sentence saying what will not be cleaned up (§34).

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::ptr;
use std::sync::Mutex;

use crate::error::{Error, Result};
use crate::sys;

/// What is added to a failure, so the sentence says what it costs.
const CONSEQUENCE: &str = "a live program's own children may outlive it";

/// A process tree, held by a Job Object.
///
/// Every process put in with [`Group::adopt`] — and everything those processes
/// start — dies when [`Group::terminate`] is called or when this is dropped.
pub struct Group {
    /// The job. Never null: [`Group::new`] fails instead.
    job: sys::HANDLE,
    /// Every process this was asked to hold, for the walk the job cannot do.
    ///
    /// Grows by one per adoption, which is one per restart of the program, and
    /// is never pruned: a member that is gone still has orphans worth finding,
    /// and the creation time is what keeps a reused id from being followed.
    members: Mutex<Vec<Member>>,
    /// A handle of this group's own to each member, held so its id stays its.
    ///
    /// The system gives an id out again only once the last handle to the
    /// process that had it is closed. While one of these is open, a member that
    /// has exited is still the only process its id has named since -- which is
    /// the one condition under which following that id to find its orphans is
    /// safe. See [`follows`]. Closed when the group is dropped.
    pins: Mutex<Vec<usize>>,
}

/// A process this group was asked to hold, as it was at adoption.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Member {
    /// Its id, which the system reuses once it is gone.
    pid: u32,
    /// When it started, as a `FILETIME`, so the id can be told from a later
    /// process that reused it. Zero when the system would not say, which
    /// accepts every candidate rather than none.
    started: u64,
    /// Whether this group holds a handle that keeps the id from being reused.
    ///
    /// False for anything found by walking, and for a member the system would
    /// not give a second handle to.
    pinned: bool,
}

// SAFETY: a job handle is a process-wide kernel handle and every entry point
// used here (`AssignProcessToJobObject`, `TerminateJobObject`, `CloseHandle`) is
// thread-safe. Nothing in this type is mutated after construction, so sharing it
// across threads shares an integer that the kernel serialises access to.
unsafe impl Send for Group {}
// SAFETY: as above; `&Group` grants only those three calls.
unsafe impl Sync for Group {}

impl Group {
    /// Creates an empty group whose members die with it.
    ///
    /// The limit is set at creation rather than at the first adoption, so that
    /// a group which cannot enforce anything is never handed out looking as
    /// though it can.
    pub fn new() -> Result<Self> {
        // SAFETY: both arguments are the documented "no attributes, no name"
        // nulls, which produce an unnamed job with a default security
        // descriptor.
        let job = unsafe { sys::CreateJobObjectW(ptr::null_mut(), ptr::null()) };
        if job.is_null() {
            return Err(Error::from_last("CreateJobObjectW"));
        }

        let mut limits = sys::JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = sys::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job` is a live job handle, the class matches the structure
        // being passed, and the length is that structure's own size. The
        // structure's layout is asserted in `sys::tests`, which is what makes
        // "matches" a checked claim rather than a hopeful one.
        let set = unsafe {
            sys::SetInformationJobObject(
                job,
                sys::JOB_OBJECT_INFO_EXTENDED_LIMIT,
                (&raw const limits).cast::<c_void>(),
                size_of::<sys::JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            let error = Error::from_last("SetInformationJobObject");
            // SAFETY: `job` was created above, has not been closed, and is not
            // used again.
            unsafe { sys::CloseHandle(job) };
            return Err(error);
        }
        Ok(Self { job, members: Mutex::new(Vec::new()), pins: Mutex::new(Vec::new()) })
    }

    /// Puts a process, and everything it goes on to start, in the job.
    ///
    /// # Nested jobs
    ///
    /// A process can already be in a job — a scheduled task, a container, a
    /// terminal that groups what it launches — and before Windows 8 that made
    /// this call fail with `ERROR_ACCESS_DENIED`. Windows 10 and 11 nest jobs
    /// instead, and the machine this is developed on is Windows 11, so the
    /// expected answer is success. The refusal is still handled rather than
    /// assumed away: it is named when it happens, because "access denied" on
    /// its own tells a presenter nothing about which of the two it was.
    pub fn adopt(&self, process: &std::process::Child) -> std::result::Result<(), String> {
        let handle = process.as_raw_handle().cast::<c_void>();
        // Recorded whether or not the job takes it: the walk is what works
        // when the job does not, and it needs to know where to start.
        //
        // And held, by a handle of this group's own: the one `std` owns is
        // closed when the host is done with the child, and from then on the id
        // is the system's to hand to anybody. A member the system will not open
        // again is recorded unpinned, and is not followed once it has gone.
        // SAFETY: opening a process by id with limited query access is always
        // sound; it fails rather than misbehaves, which is checked.
        let pin =
            unsafe { sys::OpenProcess(sys::PROCESS_QUERY_LIMITED_INFORMATION, 0, process.id()) };
        if !pin.is_null()
            && let Ok(mut pins) = self.pins.lock()
        {
            pins.push(pin as usize);
        }
        let member = Member {
            pid: process.id(),
            started: started_at(handle).unwrap_or(0),
            pinned: !pin.is_null(),
        };
        if let Ok(mut members) = self.members.lock() {
            members.push(member);
        }
        // SAFETY: `self.job` is a live job handle and `handle` is the process
        // handle `std` owns, which is valid for as long as the borrow of
        // `process` lasts — that is, for this call.
        if unsafe { sys::AssignProcessToJobObject(self.job, handle) } != 0 {
            return Ok(());
        }
        let error = Error::from_last("AssignProcessToJobObject");
        let nested = if error.code == sys::ERROR_ACCESS_DENIED {
            " (it is already in a job that will not nest)"
        } else {
            ""
        };
        Err(format!("{error}{nested}; {CONSEQUENCE}"))
    }

    /// Ends every process in the job.
    ///
    /// Safe to call on an empty or already-terminated job, which is what lets
    /// the host call it on every exit without asking first. The job itself
    /// survives, so a restarted child is adopted into the same one.
    pub fn terminate(&self) {
        // The tree is read *before* the job is ended, while the launcher whose
        // children escaped is still there to be a parent, and ended after, so
        // nothing it is still starting slips between the two.
        let escaped = descendants(&self.members());
        // SAFETY: `self.job` is a live job handle. The exit code is what the
        // members are reported as having exited with, and 1 says "killed".
        unsafe { sys::TerminateJobObject(self.job, 1) };
        end_all(&escaped);
    }

    /// What this group has been asked to hold.
    fn members(&self) -> Vec<Member> {
        self.members.lock().map(|members| members.clone()).unwrap_or_default()
    }
}

/// When a process started, from its handle.
fn started_at(process: sys::HANDLE) -> Option<u64> {
    let mut creation = sys::FILETIME::default();
    let mut exit = sys::FILETIME::default();
    let mut kernel = sys::FILETIME::default();
    let mut user = sys::FILETIME::default();
    // SAFETY: `process` is a live handle with query access, and the four
    // out-parameters are valid for the duration of the call.
    let got =
        unsafe { sys::GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) };
    (got != 0).then(|| creation.as_u64())
}

/// A process by id, with when it started, or `None` if there is no such
/// process or the system will not say.
fn describe(pid: u32) -> Option<Member> {
    // SAFETY: opening a process by id with limited query access is always
    // sound; it fails rather than misbehaves for an id that names nothing.
    let handle = unsafe { sys::OpenProcess(sys::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let started = started_at(handle);
    // SAFETY: `handle` was opened above and is not used afterwards.
    unsafe { sys::CloseHandle(handle) };
    started.map(|started| Member { pid, started, pinned: false })
}

/// Every process on the system, as `(id, parent id)`.
fn listing() -> Vec<(u32, u32)> {
    // SAFETY: a process snapshot takes no pointers; it fails with
    // `INVALID_HANDLE_VALUE` rather than null, which is checked.
    let snapshot = unsafe { sys::CreateToolhelp32Snapshot(sys::TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == sys::INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut entry = sys::PROCESSENTRY32W {
        dwSize: size_of::<sys::PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `snapshot` is live, `entry` is a valid out-parameter whose
    // `dwSize` is set as the API requires, and its layout is asserted against
    // the SDK's in `sys::tests`.
    let mut more = unsafe { sys::Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        out.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: as above.
        more = unsafe { sys::Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: `snapshot` was created above and is not used afterwards.
    unsafe { sys::CloseHandle(snapshot) };
    out
}

/// Everything descended from these processes that is still running, found by
/// parent id and checked by creation time.
///
/// Which roots are followed is [`follows`]. A candidate that started before
/// its supposed parent belongs to an earlier holder of that id and is skipped.
fn descendants(roots: &[Member]) -> Vec<Member> {
    let everyone = listing();
    if everyone.is_empty() {
        return Vec::new();
    }
    let mut frontier: Vec<Member> =
        roots.iter().copied().filter(|root| follows(root, describe(root.pid))).collect();
    let mut found: Vec<Member> = Vec::new();
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in &everyone {
            if ppid != parent.pid || pid == parent.pid {
                continue;
            }
            if found.iter().any(|seen| seen.pid == pid) || roots.iter().any(|root| root.pid == pid)
            {
                continue;
            }
            let Some(child) = describe(pid) else { continue };
            if child.started < parent.started {
                continue;
            }
            found.push(child);
            frontier.push(child);
        }
    }
    found
}

/// Whether a root's id can be followed to its children: whether the id is
/// still known to mean the process this group was given.
///
/// `now` is what the system says about that id today, or `None` if it names
/// nothing it will describe.
///
/// - **Running, and started when the member did**: the member itself.
/// - **Running, and started at another time**: the id has been given to
///   somebody else. Not followed; its children are theirs.
/// - **Gone, and pinned**: followed. Its orphans are exactly what the walk
///   exists to find, and the pin is what says the id has had no other owner.
/// - **Gone, and not pinned**: not followed. This used to be followed as well,
///   on the same argument, and without the pin the argument does not hold: a
///   launcher that was handed the dead member's id, started something and
///   exited leaves a process whose parent id is this one and which started
///   later -- everything the walk checks -- and which is nothing to do with
///   the deck. Ending it is ending a stranger's program. Members are kept for
///   the life of the group, which is the length of a talk, so the id had an
///   hour in which to come round again.
fn follows(root: &Member, now: Option<Member>) -> bool {
    match now {
        Some(now) => root.started == 0 || now.started == root.started,
        None => root.pinned,
    }
}

/// Ends each of these, if it is still the process that was found.
fn end_all(processes: &[Member]) {
    for member in processes {
        // SAFETY: opening by id is sound for any id; it fails for one that
        // names nothing, which is checked.
        let handle = unsafe {
            sys::OpenProcess(
                sys::PROCESS_TERMINATE | sys::PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                member.pid,
            )
        };
        if handle.is_null() {
            continue;
        }
        // Still the same process, not a newcomer that took the id in the
        // milliseconds since the walk.
        if started_at(handle) == Some(member.started) {
            // SAFETY: `handle` was opened with terminate access.
            unsafe { sys::TerminateProcess(handle, 1) };
        }
        // SAFETY: `handle` was opened above and is not used afterwards.
        unsafe { sys::CloseHandle(handle) };
    }
}

impl Drop for Group {
    /// Closes the job, which kills whatever is still in it.
    ///
    /// The last handle closing is what `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
    /// waits for, and it is also what happens when the process dies without
    /// unwinding — so this is belt and braces rather than the only guarantee.
    fn drop(&mut self) {
        // The walk here too, for what the job never held: closing the job
        // ends its members and nothing that broke away from it.
        let escaped = descendants(&self.members());
        // SAFETY: `self.job` was created in `new`, is closed exactly once, and
        // is not used afterwards.
        unsafe { sys::CloseHandle(self.job) };
        end_all(&escaped);
        // The pins last, once the walk that relied on them is done.
        if let Ok(mut pins) = self.pins.lock() {
            for pin in pins.drain(..) {
                // SAFETY: each was opened in `adopt`, is closed exactly once
                // here, and is not used afterwards.
                unsafe { sys::CloseHandle(pin as sys::HANDLE) };
            }
        }
    }
}

/// A process group for a live program, or the reason there is none.
///
/// The form a caller wants: one call, and a sentence to report if the answer is
/// no. Failure here is never a reason to refuse to run the program.
pub fn group() -> std::result::Result<Group, String> {
    Group::new().map_err(|error| format!("{error}; {CONSEQUENCE}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_can_be_created_and_dropped() {
        // The kernel objects are real; this is the only part of the mechanism
        // that can be checked without spawning anything.
        let group = Group::new().expect("a job object");
        // Terminating an empty job is not an error, and the host calls it on
        // every exit without asking whether there is anything in it.
        group.terminate();
        group.terminate();
        drop(group);
    }

    #[test]
    fn an_id_is_followed_only_while_it_is_known_to_be_the_members() {
        let member = Member { pid: 4242, started: 100, pinned: false };
        let same = Some(Member { pid: 4242, started: 100, pinned: false });
        let reused = Some(Member { pid: 4242, started: 900, pinned: false });
        assert!(follows(&member, same), "still running: it is itself");
        assert!(!follows(&member, reused), "the id is somebody else's now");
        // Gone. Whoever has had the id since is unknowable, so whatever calls
        // it a parent is not this group's to end.
        assert!(!follows(&member, None), "a dead id nothing holds is not followed");
        // Unless a handle was held, in which case nobody has had it since.
        assert!(follows(&Member { pinned: true, ..member }, None));
        // A member whose start the system would not give accepts whatever is
        // running under its id, as it always has, and nothing once it is gone.
        let unknown = Member { started: 0, ..member };
        assert!(follows(&unknown, reused));
        assert!(!follows(&unknown, None));
    }

    #[test]
    fn many_groups_coexist() {
        // One per live program, so a deck with three solvers has three, and
        // stopping one must not stop the others.
        let groups: Vec<_> = (0..8).map(|_| Group::new().expect("a job object")).collect();
        assert_eq!(groups.len(), 8);
    }

    #[test]
    fn the_runtime_form_answers_too() {
        // `group()` is what a caller reaches for: the same object, and a
        // sentence rather than an error code when there is none.
        let group = group().expect("a process group");
        group.terminate();
    }
}
