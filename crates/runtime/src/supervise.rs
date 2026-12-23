//! Giving a live program's children to the operating system to hold.
//!
//! `stage-live` says *when* a process tree must be owned and let go of;
//! `stage-platform` knows *how*, with a Job Object. Neither depends on the
//! other, and this is where they meet — the same arrangement, and for the same
//! reason, as [`crate::backends`] joining a renderer trait to two rasterizers.
//!
//! # Why the join is here and not in either crate
//!
//! It was in `stage-platform` first, which implemented `stage_live::Supervisor`
//! directly. That reads well — the consumer owning the interface is ordinary
//! dependency inversion — and it made the windowing crate depend on the
//! live-data crate, so `stage-render-d3d11` compiled `stage-live` to draw a
//! triangle, and two seconds joined a serial build chain that AGENTS.md §68
//! already identifies as most of a workspace build.
//!
//! The deciding cost was ahead rather than behind. ADR-0011 assigns process
//! spawning and pipes to `stage-platform`, and §23 names local sockets, named
//! pipes and shared memory for large numerical arrays as the next things to
//! investigate for IPC. All of those are OS calls, so all of them would make
//! `stage-live` depend on `stage-platform` — a cycle, which could only be
//! broken by undoing the dependency this module replaces. Twelve lines here
//! keep both crates leaves.

use std::sync::Arc;

use stage_live::Supervisor;
use stage_platform::ProcessGroup;

/// A platform process group, offered as the supervisor `stage-live` asks for.
///
/// Holds the group rather than borrowing it: a `Child` outlives any scope this
/// could be built in, and the group must outlive the child it owns — dropping
/// it early would kill the very tree it was made to hold.
struct Held(ProcessGroup);

impl Supervisor for Held {
    fn adopt(&self, process: &std::process::Child) -> Result<(), String> {
        self.0.adopt(process)
    }

    fn terminate(&self) {
        self.0.terminate();
    }
}

/// A supervisor for one live program, or the reason there is none.
///
/// A machine that will not give a job object is a limitation to report, never a
/// reason to refuse to run the program (§34): the deck runs, and the presenter
/// is told what will not be cleaned up.
pub fn group() -> Result<Arc<dyn Supervisor>, String> {
    stage_platform::process::group().map(|group| Arc::new(Held(group)) as Arc<dyn Supervisor>)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_is_a_supervisor_this_side_of_the_seam() {
        // The whole of what this module claims: a platform group satisfies the
        // trait `stage-live` declares, without either crate knowing the other.
        let supervisor = group().expect("a process group");
        // Terminating an empty group is not an error, which is what lets the
        // host call it on every exit without asking whether anything is in it.
        supervisor.terminate();
        supervisor.terminate();
    }

    #[test]
    fn one_group_per_program() {
        // A deck with three solvers has three, and stopping one must not stop
        // the others — so these are independent objects, not a shared one.
        let groups: Vec<_> = (0..4).map(|_| group().expect("a process group")).collect();
        assert_eq!(groups.len(), 4);
        groups[0].terminate();
    }
}
