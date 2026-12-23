//! Running the child process and speaking to it.
//!
//! §23 forbids executing an external program inside the renderer. This is the
//! interface it asks for instead: a process with redirected handles, read on
//! its own threads, delivering whole messages to whoever asks for them.
//!
//! # What the frame loop is promised
//!
//! A presentation cannot afford to wait on a solver between frames, and a pipe
//! is full of ways to wait. This used to say "nothing here blocks the frame
//! loop", which was a claim about the reading half stated as a claim about all
//! of it. Each half is now true separately, and each is true for its own
//! reason:
//!
//! - **A read never reaches the frame loop.** Every stream gets a thread that
//!   does nothing but read and forward down a *bounded* channel, so a child
//!   that outruns the presentation fills the channel, fills the pipe, and is
//!   made to wait by the kernel — rather than growing a queue in this process
//!   until the machine gives up.
//! - **A write never reaches the frame loop either.** `write_all` on a pipe
//!   whose reader is not reading blocks until it is, which for a child that
//!   never reads its stdin is for ever: a large `Hello` to one of those held
//!   the caller for 89 seconds. So [`Child::send`] hands bytes to a bounded
//!   channel and a writing thread, and says `false` rather than waiting when
//!   the channel is full.
//! - **Nothing is ever joined here.** A reader blocked on a pipe a grandchild
//!   still holds never returns, and joining it on the frame loop's thread is a
//!   presentation that will not close. Threads are abandoned instead: a leaked
//!   thread that is blocked for ever costs a stack, and a frozen talk costs the
//!   talk.
//! - **One poll is bounded**, in messages and in bytes, so a child in a tight
//!   loop costs a bounded amount of work per frame instead of however much it
//!   managed to send. What is left over is waiting at the next poll.
//!
//! # A dead child must not end the talk
//!
//! §53's requirement, and the one that decides the shape of everything here. A
//! child that exits, crashes, or writes nonsense leaves the presentation
//! running and the affected objects showing their last known values. What the
//! presenter gets is a diagnostic, and — if asked for — a restart with backoff.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::protocol::{self, Decoder, Error, Message};

/// Something that owns a child's whole process tree.
///
/// # Why this is a hole rather than an implementation
///
/// Stopping a child stops the process that was started and nothing it started
/// in turn. That is not a corner case: `py.exe` is a launcher that runs a
/// *second* process, the real interpreter, so `py solver.py` leaves an
/// interpreter running when the deck closes — and, worse, holding the pipe this
/// host reads. [`Child::finish`] joins its reader threads, which the frame loop
/// calls, so a grandchild on the other end of that pipe hangs the presentation
/// rather than merely leaking a process. A solver run through a shell, a batch
/// file or `mpiexec` has the same shape.
///
/// Killing a *tree* is an operating-system facility — a Job Object on Windows,
/// a process group elsewhere — and every one of them needs `unsafe`, which this
/// crate forbids (`#![forbid(unsafe_code)]`) so that the protocol and the host
/// stay `std`-only and portable. So the mechanism is a hole: this crate says
/// when a process appears and when it must go, and `stage-platform` — the crate
/// that owns every OS call in the project — fills it in (§29).
///
/// # What an implementation must promise
///
/// - [`adopt`](Supervisor::adopt) puts a freshly spawned process, and
///   everything it later starts, into the group. It is called once per spawn,
///   including after a restart.
/// - [`terminate`](Supervisor::terminate) ends every process in the group. It
///   may be called more than once, and on a group that is already empty.
/// - Dropping the implementation should also end the group, so that a runtime
///   which dies without running destructors does not leave a solver behind.
///
/// It is entirely optional: a [`Child`] with no supervisor behaves exactly as
/// one always has, which is what keeps this crate's own tests — and any future
/// platform with no such facility — working.
pub trait Supervisor: Send + Sync {
    /// Takes ownership of a process that has just been started.
    ///
    /// The error is a sentence for a presenter, not a code: it is reported and
    /// the program runs anyway, because a live program that cannot be
    /// supervised is still a live program (§34).
    fn adopt(&self, process: &std::process::Child) -> Result<(), String>;

    /// Ends every process in the group, whatever started it.
    fn terminate(&self);
}

/// The most stderr that is forwarded as one line, in bytes.
///
/// stderr is a free-for-all by design, which includes a child that writes
/// megabytes without a newline in them — a progress bar redrawn with carriage
/// returns is the ordinary case. Longer output is passed on in pieces rather
/// than buffered whole, because the alternative is an allocation the child
/// chooses the size of (§34).
const MAX_STDERR_LINE: usize = 64 * 1024;

/// How long a killed process gets to disappear before it is given up on.
///
/// See [`Child::shutdown_all`]: a process the kernel cannot reap would otherwise
/// hold the caller for ever. An ended process is gone in a few milliseconds, so
/// this is only ever waited out on one that is not going to go -- and what is
/// waiting is a deck somebody has closed. It was two seconds.
const REAP_WITHIN: Duration = Duration::from_millis(500);

/// How many reads' worth of messages may be waiting to be taken.
const INBOUND_BATCHES: usize = 64;

/// How many bytes of them, which is the bound that matters: see [`Held`].
///
/// What the channel of raw chunks this replaced could hold. One message larger
/// than all of it is let through by itself.
const MOST_HELD: usize = 4 << 20;

/// How many lines of stderr may be waiting.
///
/// The same argument. Each is at most [`MAX_STDERR_LINE`], so this is four
/// megabytes at its very worst and a few kilobytes in practice.
const INBOUND_LINES: usize = 64;

/// How many messages may be waiting to be written to a child.
///
/// Small, because everything the runtime sends a child is small and rare: an
/// opening inventory, and a request to stop. A queue deeper than this means
/// nobody is reading the other end, which is a fact to report rather than a
/// backlog to keep.
const OUTBOUND_MESSAGES: usize = 32;

/// The most messages one [`Child::poll`] will take.
///
/// A frame's worth of work rather than a child's worth. A poll that drained
/// everything pending was unbounded in exactly the direction that matters: a
/// child writing as fast as it can produced 12.8 million reports in one call
/// and a thirty-gigabyte allocation on the way to abort. Four thousand updates
/// is far more than any real solver sends between two frames, and what is left
/// over is not lost — it is waiting at the next poll, sixteen milliseconds
/// later.
const MOST_PER_POLL: usize = 4096;

/// The most bytes of payload one [`Child::poll`] will take.
///
/// The second half of the bound, because [`MOST_PER_POLL`] alone is a bound on
/// *messages* and a message can be a 64 MiB image. Eight megabytes is two 1080p
/// frames, which is more live imagery than a slide can show in a sixtieth of a
/// second.
const MOST_BYTES_PER_POLL: usize = 8 << 20;

/// How many threads may be stranded on pipes before restarting is given up on.
///
/// A reader blocked on a pipe that a grandchild still holds never returns, and
/// is never joined (see [`Child::finish`]). One of those is a leaked stack; one
/// per restart, for the length of a talk, is a leak with a slope. When a
/// program leaves them behind faster than they retire, the honest thing is to
/// stop restarting it and say so — the program is not being cleaned up, and
/// starting it again will not begin to be.
const MOST_STRANDED: usize = 8;

/// How a child is started.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Program {
    /// The executable.
    pub command: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The directory it runs in.
    ///
    /// A deck's assets directory, usually: a solver reading a data file beside
    /// the deck should find it whether or not the presentation was started from
    /// there (§28).
    pub directory: Option<PathBuf>,
    /// What to do when it stops on its own.
    pub restart: Restart,
    /// Whether it is told where the pointer is ([`Message::Pointer`]).
    ///
    /// Asked for by the deck, per program, because only a program written to
    /// read it should be sent it: a version-1 client that blocks on its input
    /// for a `Shutdown` would otherwise be woken by every movement of the mouse.
    pub follows_pointer: bool,
    /// Planes whose drags are the program's ([`Self::grabs`]).
    pub grabs: Vec<String>,
    /// Planes whose shift-wheel is the program's ([`Self::wheels`]).
    pub wheels: Vec<String>,
}

impl Program {
    /// A program with no arguments, run where the runtime was started.
    pub fn new(command: impl Into<PathBuf>) -> Self {
        Self {
            command: command.into(),
            args: Vec::new(),
            directory: None,
            restart: Restart::default(),
            follows_pointer: false,
            grabs: Vec::new(),
            wheels: Vec::new(),
        }
    }

    /// Asks for [`Message::Pointer`]: where the pointer is on a plane, whenever
    /// that changes. For a program that answers a question about the place a
    /// presenter is pointing at.
    #[must_use]
    pub fn follows_pointer(mut self) -> Self {
        self.follows_pointer = true;
        self
    }

    /// Claims the drags that begin on a figure on `plane`: instead of panning
    /// the slide, such a drag is sent to the program as [`Message::Pointer`]s
    /// with `held` set, in the plane's units, until the button comes up -- for
    /// a picture a presenter turns by hand. A click there is the program's too:
    /// one `held` message at the place, then one without. Implies
    /// [`Self::follows_pointer`].
    #[must_use]
    pub fn grabs(mut self, plane: impl Into<String>) -> Self {
        self.follows_pointer = true;
        self.grabs.push(plane.into());
        self
    }

    /// Claims the shift-wheel over a figure on `plane`, where nothing on the
    /// slide wants it (a blend under the pointer still does, §19c): sent to the
    /// program as [`Message::Wheel`]s, for a setting turned by hand over a live
    /// picture -- the size of a window, a threshold. The bare wheel is still
    /// the plot's or the pane's, and control-wheel the slide's. Implies
    /// [`Self::follows_pointer`].
    #[must_use]
    pub fn wheels(mut self, plane: impl Into<String>) -> Self {
        self.follows_pointer = true;
        self.wheels.push(plane.into());
        self
    }

    /// Adds an argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Sets the working directory.
    #[must_use]
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    /// Sets what happens when it stops.
    #[must_use]
    pub fn restart(mut self, restart: Restart) -> Self {
        self.restart = restart;
        self
    }
}

/// What to do when a child exits without being asked to.
///
/// Only when it exits *badly*. A program that returns zero has finished, and
/// is left finished whatever the budget here says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Restart {
    /// How many times to try again, over the child's whole lifetime. Zero
    /// never restarts.
    ///
    /// A total budget rather than a rate: a program that works for ten minutes
    /// and then dies has probably met something it cannot handle, and a
    /// presenter would rather see that said once than watch it fail again every
    /// few seconds for the rest of the talk.
    pub attempts: u32,
    /// How long to wait before the first attempt.
    ///
    /// Doubling after each failure, because a program that fails instantly on
    /// startup would otherwise be respawned as fast as the machine can fork,
    /// for the rest of the talk.
    pub delay: Duration,
}

impl Default for Restart {
    /// Three attempts, starting at a quarter second.
    ///
    /// Enough to ride out a transient — a file being rewritten, a port not yet
    /// bound — and few enough that a program which simply does not work stops
    /// trying while the presenter is still on the slide.
    fn default() -> Self {
        Self { attempts: 3, delay: Duration::from_millis(250) }
    }
}

/// Longer than any talk, for a wait the clock cannot count to.
const A_YEAR: Duration = Duration::from_secs(365 * 24 * 60 * 60);

impl Restart {
    /// Never restart.
    pub const NEVER: Self = Self { attempts: 0, delay: Duration::ZERO };
}

/// What the child is doing.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Status {
    /// Started and not known to have stopped.
    Running,
    /// Stopped, and waiting out the backoff before being started again.
    Restarting {
        /// Which attempt is next, counting from one.
        attempt: u32,
    },
    /// Stopped for good. What is on screen stays as it was.
    Stopped {
        /// Why, in words a presenter can act on.
        reason: String,
    },
}

/// Something that happened, for the caller to report or act on.
#[derive(Clone, PartialEq, Debug)]
pub enum Report {
    /// A message the child sent.
    Message(Message),
    /// A line the child wrote to stderr.
    ///
    /// Passed through rather than parsed: scientific code prints, and stderr
    /// stays a free-for-all precisely so that printing cannot corrupt the
    /// protocol.
    Stderr(String),
    /// A frame that could not be understood. The stream carries on.
    Malformed(protocol::Error),
    /// The child stopped.
    Exited {
        /// Its exit code, if it had one.
        code: Option<i32>,
        /// What happens next.
        status: Status,
    },
}

/// Roughly what a message costs to hold, in bytes.
///
/// Only the payload, because only the payload varies: the point of the number
/// is to stop one poll holding an arbitrary number of megapixel images, and the
/// twenty-odd bytes of enum around each one make no difference to that.
fn weight(message: &Message) -> usize {
    match message {
        Message::Update { target, value } => {
            target.len()
                + match value {
                    protocol::Value::Scalar(_) => 8,
                    protocol::Value::Text(text) => text.len(),
                    protocol::Value::Series(points) => points.len() * 16,
                    protocol::Value::Image { rgba, .. } => rgba.len(),
                }
        }
        Message::Log(text) | Message::Failed(text) => text.len(),
        Message::Hello { targets, .. } => targets.iter().map(String::len).sum(),
        Message::Tick(_) => 8,
        Message::Shutdown => 0,
        Message::Pointer { plane, .. } => plane.len() + 17,
        Message::Wheel { plane, .. } => plane.len() + 24,
    }
}

/// One thing a child sent, decoded, or why it could not be.
type Arrival = Result<Message, Error>;

/// Everything one read of the pipe completed.
struct Batch {
    arrivals: Vec<Arrival>,
    /// What they cost to hold, given back to [`Held`] when they are taken.
    weight: usize,
}

/// How much a reader thread has decoded that nobody has taken.
///
/// The channel bounds how many *batches* wait, and a batch may be one picture
/// of 64 MiB, so counting them bounds nothing that matters. This counts bytes.
#[derive(Default)]
struct Held {
    state: Mutex<HeldState>,
    freed: Condvar,
    /// The reader has bytes it has not finished handing over. An exited child
    /// is not finished with while this is set: see [`Child::poll`].
    working: AtomicBool,
}

#[derive(Default)]
struct HeldState {
    bytes: usize,
    /// Nobody will take anything again, so the reader is to stop.
    closed: bool,
}

impl Held {
    /// Waits for room and takes it, or answers `false` once nobody is reading.
    ///
    /// Something larger than the whole allowance is let through alone, when
    /// nothing else is held: refusing it would be a reader waiting for ever.
    /// Waiting here stops the thread reading, which fills the pipe, which
    /// stops the child -- the pipe's own backpressure, let through.
    fn take(&self, weight: usize) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !state.closed && state.bytes > 0 && state.bytes + weight > MOST_HELD {
            state = self.freed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.bytes += weight;
        !state.closed
    }

    fn give_back(&self, weight: usize) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.bytes = state.bytes.saturating_sub(weight);
        self.freed.notify_all();
    }

    fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        self.freed.notify_all();
    }
}

/// The frame loop's end of what a child sends.
///
/// Dropping it lets the reader go, whether it is waiting for room in the
/// channel or for room in [`Held`].
struct Inbox {
    batches: Receiver<Batch>,
    /// What is left of the batch being worked through: a poll may stop at its
    /// bound part way.
    ready: VecDeque<Arrival>,
    held: Arc<Held>,
}

impl Inbox {
    /// The next thing the child sent. Never blocks.
    ///
    /// The error says whether the pipe behind it has closed as well.
    fn next(&mut self) -> Result<Arrival, TryRecvError> {
        loop {
            if let Some(arrival) = self.ready.pop_front() {
                return Ok(arrival);
            }
            let batch = self.batches.try_recv()?;
            self.held.give_back(batch.weight);
            self.ready.extend(batch.arrivals);
        }
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.held.close();
    }
}

/// Reads a child's stdout, decodes it, and hands over what it completes.
///
/// **Decoded here rather than by whoever polls.** A picture of 4096 pixels
/// square is 64 MiB, and putting its frame together and copying the pixels out
/// of it held the frame loop for up to 70 ms -- four frames, every time a
/// solver sent one. What a poll does now is move a pointer.
fn read_messages(mut stdout: impl Read, batches: &SyncSender<Batch>, held: &Held) {
    let mut decoder = Decoder::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match stdout.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        held.working.store(true, Ordering::SeqCst);
        // Taken rather than fed, so the room a large picture needed is given up
        // with it.
        decoder.take(buffer[..read].to_vec());
        let mut arrivals = Vec::new();
        let mut weight = 0usize;
        while let Some(arrival) = decoder.next_message() {
            // With what holding it costs beside its payload, or a chunk of
            // empty frames would weigh nothing.
            weight += size_of::<Arrival>() + arrival.as_ref().map_or(0, self::weight);
            arrivals.push(arrival);
        }
        if !arrivals.is_empty() {
            // Blocking, deliberately, in both. Dropping what does not fit would
            // lose something the child said; waiting stops the child instead.
            if !held.take(weight) || batches.send(Batch { arrivals, weight }).is_err() {
                return;
            }
        }
        held.working.store(false, Ordering::SeqCst);
    }
}

/// Asks a question until the answer is yes or the time is up.
fn until(within: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A running external program.
pub struct Child {
    program: Program,
    running: Option<Running>,
    status: Status,
    /// When the backoff ends, and which attempt is next.
    waiting: Option<(Instant, u32)>,
    /// How many times it has been restarted, over the child's whole lifetime.
    ///
    /// Its own field rather than read back out of [`Status`], which is what it
    /// was: spawning sets the status to `Running`, so the count was lost on
    /// every restart and the budget never ran out.
    restarts: u32,
    started: Instant,
    /// How many messages have arrived, over the child's whole lifetime.
    ///
    /// For §58's live-process diagnostics. A count that survives a restart,
    /// because "has this thing ever said anything?" is a different question
    /// from "has it said anything since it came back".
    received: u64,
    /// When the last one arrived, if any.
    ///
    /// The number a presenter actually wants: a solver that stopped sending
    /// three minutes ago looks exactly like one that is thinking hard, and
    /// nothing else on screen distinguishes them.
    last: Option<Instant>,
    /// What every process this child runs is told as soon as it starts.
    ///
    /// Kept rather than sent once, because a restart is a *new* process that
    /// knows nothing of what the first one was told. Sending the inventory only
    /// to the first one left every replacement blocked in its opening read for
    /// the rest of the talk, with a status of `Running` and nothing to say why.
    greeting: Option<Message>,
    /// Who owns the process tree, if anybody does.
    ///
    /// Held for the child's whole life rather than per process, so that a
    /// restart lands in the same group and so that dropping the child drops the
    /// group — which is the last line of defence against an orphan.
    supervisor: Option<Arc<dyn Supervisor>>,
    /// Why supervision is not in effect, if it was asked for and refused.
    supervision: Option<String>,
    /// Threads that were left blocked on a pipe rather than joined.
    ///
    /// Handles only — there is no way to end a thread stuck in a blocking read,
    /// which is exactly why they are abandoned (see [`Child::finish`]). Kept so
    /// that the ones which *did* retire can be dropped, and so that a program
    /// stranding one per restart is noticed rather than leaking quietly for the
    /// length of a talk.
    stranded: Vec<JoinHandle<()>>,
}

/// The parts that exist only while the process does.
struct Running {
    process: std::process::Child,
    /// Where a message is queued for the writing thread.
    ///
    /// A channel rather than the pipe, because `write_all` on a pipe nobody is
    /// reading blocks until somebody does. Dropping this is how stdin is
    /// closed: the writing thread's `recv` fails once the queue is drained, it
    /// returns, and the handle goes with it — so a client blocked on a read
    /// still sees end-of-file at shutdown.
    outbound: Option<SyncSender<Vec<u8>>>,
    messages: Inbox,
    errors: Receiver<String>,
    /// The two readers and the writer.
    threads: Vec<JoinHandle<()>>,
    /// The exit code, and when the exit was first seen, once it has been.
    ///
    /// Kept because seeing the exit and acting on it are no longer the same
    /// moment: what the child wrote before it went is read first, over as many
    /// polls as that takes. See [`Child::poll`].
    exited: Option<(Option<i32>, Instant)>,
}

/// How long an exited child's output is waited for when its pipe is still open.
///
/// A reader thread forwards what the child wrote a moment after the child
/// wrote it, and a process can be gone before that moment has passed. So an
/// exit seen with the pipe open and nothing waiting is not yet believed to be
/// the end of what the child said. Bounded, because a pipe a grandchild is
/// holding never closes, and it is the exit's own handling that ends the
/// grandchild.
const LAST_WORDS_WITHIN: Duration = Duration::from_millis(100);

impl Child {
    /// Starts a program.
    ///
    /// Never fails outright: a command that cannot be run leaves a stopped
    /// child whose status says why, because a missing solver must not stop a
    /// presentation from opening (§34).
    pub fn start(program: Program) -> Self {
        Self::start_with_greeting(program, None)
    }

    /// Starts a program and tells every process it runs the same thing first.
    ///
    /// The greeting is sent to this process now and to each replacement as it
    /// starts, which is what a client blocked in `wait_for_hello` needs: a
    /// restarted solver is a new process, and nothing it was told before it
    /// died reaches it.
    pub fn start_with_greeting(program: Program, greeting: Option<Message>) -> Self {
        Self::start_full(program, greeting, None)
    }

    /// Starts a program with its whole process tree under a [`Supervisor`].
    ///
    /// What this buys is that stopping the child stops whatever the child
    /// started: a launcher's real interpreter, a shell's command, an
    /// `mpiexec`'s ranks. Without it those outlive the talk, and one of them
    /// holding this host's pipe hangs the frame loop rather than merely
    /// leaking.
    ///
    /// Never fails for want of supervision: if the group refuses the process
    /// the program still runs, and [`Child::supervision`] says why it is
    /// unsupervised (§34).
    pub fn start_under(program: Program, supervisor: Arc<dyn Supervisor>) -> Self {
        Self::start_full(program, None, Some(supervisor))
    }

    /// The one constructor; the public three differ only in what they pass.
    fn start_full(
        program: Program,
        greeting: Option<Message>,
        supervisor: Option<Arc<dyn Supervisor>>,
    ) -> Self {
        let mut child = Self {
            program,
            running: None,
            status: Status::Running,
            waiting: None,
            restarts: 0,
            started: Instant::now(),
            received: 0,
            last: None,
            greeting,
            supervisor,
            supervision: None,
            stranded: Vec::new(),
        };
        child.spawn();
        child
    }

    /// Why this child's process tree is *not* supervised, if it was meant to be.
    ///
    /// `None` covers both of the ordinary cases — supervised, or never asked to
    /// be — because neither is something to report. A sentence here means a
    /// group was asked for and the operating system declined, which a presenter
    /// should hear once: the program runs, and what it starts may outlive it.
    pub fn supervision(&self) -> Option<&str> {
        self.supervision.as_deref()
    }

    /// Sends a message now and sends it again to every restarted process.
    ///
    /// For the opening inventory (§23): the deck's live names are as true for
    /// the fourth process as for the first, and a client that waits to be told
    /// them waits for ever otherwise. Returns whether this process got it.
    pub fn greet(&mut self, message: Message) -> bool {
        let sent = self.send(&message);
        self.greeting = Some(message);
        sent
    }

    /// What it is doing.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Whether it is running right now.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// How long since it was first started.
    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    /// The program this is running, for a diagnostic that names it.
    pub fn program(&self) -> &Program {
        &self.program
    }

    /// How many messages it has sent over its whole lifetime.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// How long since the last message, or `None` if it has never sent one.
    pub fn since_last_message(&self) -> Option<Duration> {
        self.last.map(|at| at.elapsed())
    }

    /// How many times it has been restarted.
    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    /// What has happened since the last call, up to a frame's worth. Never
    /// blocks.
    ///
    /// Called once a frame, and **bounded**: at most [`MOST_PER_POLL`] messages
    /// and [`MOST_BYTES_PER_POLL`] bytes of payload, plus the same bound again
    /// on lines of stderr. Whatever is left stays in the pipe and arrives at
    /// the next poll.
    ///
    /// That bound is not a nicety. This used to drain everything pending into
    /// one vector, which is unbounded in the one direction that matters: a
    /// child running `while True: live.scalar(...)` with nothing to slow it
    /// down produced 12.8 million reports in a single call, and the allocation
    /// that grew to hold them reached thirty gigabytes and aborted. A
    /// presentation has sixteen milliseconds; what it cannot read in them is
    /// not lost, it is next.
    ///
    /// **Only the newest update for each name survives a poll.** A solver that
    /// sent a thousand values for one curve between two frames has a thousand
    /// values of which nine hundred and ninety-nine would be laid out, drawn
    /// over, and never seen. The runtime coalesces again on its own side; doing
    /// it here is what keeps the vector this returns proportional to the number
    /// of *names* rather than to how fast the child is writing. A `Log`, a
    /// `Failed`, a line of stderr and an exit are all kept: those are things
    /// that happened, not values that were superseded.
    pub fn poll(&mut self) -> Vec<Report> {
        let mut reports = Vec::new();

        if let Some((until, attempt)) = self.waiting
            && Instant::now() >= until
        {
            self.waiting = None;
            self.restarts = attempt;
            self.spawn();
        }

        let Some(running) = &mut self.running else {
            return reports;
        };

        let mut lines = 0usize;
        let mut line_bytes = 0usize;
        while lines < MOST_PER_POLL && line_bytes < MOST_BYTES_PER_POLL {
            let Ok(line) = running.errors.try_recv() else { break };
            lines += 1;
            line_bytes += line.len();
            reports.push(Report::Stderr(line));
        }

        // A disconnected channel means the child closed stdout, which is not the
        // same as the child stopping — a solver that has sent its last result
        // and gone to sleep is still running, and declaring it dead would
        // restart it for no reason. Only `try_wait` decides that.
        //
        // The messages were put together on the reader's own thread
        // (`read_messages`), so taking one costs the same whatever is in it.
        let mut arrived = 0u64;
        let mut taken = 0usize;
        let mut bytes = 0usize;
        // Where the newest update for each name is, so an older one for the
        // same name can be struck out without shuffling the vector.
        let mut newest: HashMap<String, usize> = HashMap::new();
        let mut superseded = vec![false; reports.len()];
        let mut dropped = 0usize;
        // Why the loop ended: `None` is the bound, which means there may be
        // more; otherwise it ran dry, and the flag says whether the pipe behind
        // it has closed as well.
        let mut dry: Option<bool> = None;
        while taken < MOST_PER_POLL && bytes < MOST_BYTES_PER_POLL {
            // Asked *before* looking: a reader that finishes a batch between
            // the two has then left it where the look finds it.
            let working = running.messages.held.working.load(Ordering::SeqCst);
            let result = match running.messages.next() {
                Ok(arrival) => arrival,
                Err(TryRecvError::Disconnected) => {
                    dry = Some(true);
                    break;
                }
                Err(TryRecvError::Empty) => {
                    // Nothing yet. If the reader is in the middle of something,
                    // there is more to come, and that is not dry.
                    dry = (!working).then_some(false);
                    break;
                }
            };
            taken += 1;
            let report = match result {
                Ok(message) => {
                    arrived += 1;
                    bytes += weight(&message);
                    if let Message::Update { target, .. } = &message
                        && let Some(older) = newest.insert(target.clone(), reports.len())
                    {
                        superseded[older] = true;
                        dropped += 1;
                    }
                    Report::Message(message)
                }
                Err(error) => Report::Malformed(error),
            };
            reports.push(report);
            superseded.push(false);
        }
        if arrived > 0 {
            // Counted before coalescing: "has this thing said anything" is a
            // question about the child, not about what was worth drawing.
            self.received += arrived;
            self.last = Some(Instant::now());
        }
        if dropped > 0 {
            let mut index = 0;
            reports.retain(|_| {
                let keep = !superseded[index];
                index += 1;
                keep
            });
        }

        // Checked after draining, so the last thing a child said before exiting
        // is delivered rather than lost to the race.
        if running.exited.is_none() {
            let code = match running.process.try_wait() {
                Ok(Some(status)) => Some(status.code()),
                Ok(None) => None,
                // The handle is unusable, which is as good as gone.
                Err(_) => Some(None),
            };
            running.exited = code.map(|code| (code, Instant::now()));
        }
        if let Some((code, seen)) = running.exited {
            // "After draining" has to mean *drained*, and this used to act on
            // the exit whenever the loop above had stopped — including when it
            // stopped at its bound. Everything still queued went with the
            // receiver: a solver that sent five thousand values in a burst and
            // exited left the 4096th on the slide rather than the one it
            // converged to. So an exit is acted on only once there is nothing
            // left to read: the pipe has closed, or it is open and has been
            // empty for long enough that nothing more is coming.
            let finished = match dry {
                None => false,
                Some(true) => true,
                Some(false) => seen.elapsed() >= LAST_WORDS_WITHIN,
            };
            if finished && lines < MOST_PER_POLL && line_bytes < MOST_BYTES_PER_POLL {
                self.finish(code, &mut reports);
            }
        }
        reports
    }

    /// Sends a message. Never blocks.
    ///
    /// Returns whether it was *queued*, which is as much as anything can
    /// truthfully say: the bytes go to a writing thread, and whether the child
    /// ever reads them is the child's business.
    ///
    /// The queue is what makes the promise keepable. Writing to the pipe here
    /// was the obvious implementation and it blocks — `write_all` returns when
    /// the last byte has been accepted, and a pipe whose reader is not reading
    /// accepts one buffer and then nothing. A child that never touches its
    /// stdin held a caller sending a large `Hello` for 89 seconds, on the frame
    /// loop's thread, while the doc comment on this function said it could not
    /// happen. A full queue is now `false` and a frame that carries on, which
    /// is what every caller already did with `false`.
    pub fn send(&mut self, message: &Message) -> bool {
        let Some(running) = &mut self.running else { return false };
        let Some(outbound) = &running.outbound else { return false };
        outbound.try_send(protocol::encode(message)).is_ok()
    }

    /// Asks the child to stop, and waits briefly for it to.
    ///
    /// Graceful first — a `Shutdown` message and a moment to act on it — then
    /// forceful. A solver holding a file open should get the chance to close it.
    pub fn shutdown(&mut self, grace: Duration) {
        Self::shutdown_all(std::slice::from_mut(self), grace);
    }

    /// Stops several children as [`Child::shutdown`] stops one, in the time it
    /// takes to stop the slowest rather than in the sum of all of them.
    ///
    /// Every one is asked before any is waited for, `grace` runs once for all
    /// of them, and so does the wait for what had to be ended by force.
    pub fn shutdown_all(children: &mut [Self], grace: Duration) {
        for child in children.iter_mut() {
            child.ask_to_stop();
        }
        until(grace, || children.iter_mut().all(Self::has_gone));

        for child in children.iter_mut() {
            child.end();
        }
        // Bounded. On Windows `kill` returns once termination is *signalled*,
        // and a process with a thread stuck in kernel mode is never reaped --
        // so an unbounded `wait` here would hang the presentation's own exit
        // on a solver the machine cannot end. A process that has not gone
        // after this long is left to the operating system, which is all
        // anybody could do with it anyway.
        until(REAP_WITHIN, || children.iter_mut().all(Self::has_gone));

        for child in children {
            child.let_go();
        }
    }

    /// The asking half of a shutdown: a message, and the end of its input.
    fn ask_to_stop(&mut self) {
        self.send(&Message::Shutdown);
        // Closing stdin is the other half of asking: a client blocked on a read
        // sees end-of-file, which is the idiom in every language §23 names.
        //
        // Dropping the queue is how that is done now that the pipe belongs to a
        // writing thread. `Receiver::recv` yields what was already queued before
        // it reports the disconnection, so the `Shutdown` above is written and
        // *then* the thread returns, dropping the pipe with it.
        if let Some(running) = &mut self.running {
            running.outbound = None;
        }
    }

    /// Whether the process is over, or was never there.
    fn has_gone(&mut self) -> bool {
        self.running.as_mut().is_none_or(|running| !matches!(running.process.try_wait(), Ok(None)))
    }

    /// The forceful half: ends the process and everything it started.
    ///
    /// The tree first, then the process.
    ///
    /// `kill` is `TerminateProcess` on Windows, which has no notion of a
    /// process tree: anything the child started outlives it. That is not a
    /// corner case — `py.exe` is a launcher that runs a *second* process, the
    /// real interpreter, so a deck that spawns `py solver.py` and is closed
    /// mid-solve would leave the interpreter running until it finished on its
    /// own. A solver spawned through a shell, a batch file or `mpiexec` is the
    /// same shape. A [`Supervisor`] is what makes the whole tree go; `kill`
    /// afterwards is for the unsupervised case and costs nothing when the
    /// process is already gone.
    fn end(&mut self) {
        let Some(running) = &mut self.running else { return };
        if let Some(supervisor) = &self.supervisor {
            supervisor.terminate();
        }
        let _ = running.process.kill();
    }

    /// Lets go of a process that has been ended, whether or not it has gone.
    fn let_go(&mut self) {
        // One that died and is waiting out its backoff is stopped by not being
        // started again; one that had finished keeps the status it finished with.
        if self.waiting.take().is_some() {
            self.status = Status::Stopped { reason: "asked to stop".into() };
        }
        let gone = self.has_gone();
        let Some(running) = self.running.take() else { return };
        if !gone {
            // Handed to somebody whose time is not the presentation's.
            //
            // Dropping a `std::process::Child` does not wait for it, which on
            // Unix leaves a zombie in the process table for as long as this
            // process lives — a talk that spawns and stops a solver per slide
            // accumulates them, and nothing ever collects them because the only
            // handle was just dropped. A detached thread blocked in `wait` is
            // the price, and on the platform where that wait may never return
            // (a thread wedged in a driver) it is a stack rather than the frame
            // loop.
            let mut process = running.process;
            self.stranded.push(std::thread::spawn(move || {
                let _ = process.wait();
            }));
        }
        // Never joined. See `finish`.
        let _ = self.strand(running.threads);
        // Asked for, so no restart.
        self.status = Status::Stopped { reason: "asked to stop".into() };
    }

    /// Keeps the handles of threads that were abandoned rather than joined, and
    /// says how many were still blocked from *before* this batch.
    ///
    /// Dropping the ones that have retired is all the cleanup there is: a
    /// thread blocked in `read` on a pipe a grandchild still holds cannot be
    /// ended from outside, in Rust or otherwise. What this buys is that the
    /// usual case — a child that exits and whose readers return immediately —
    /// accumulates nothing, and that the unusual one is *countable*.
    ///
    /// The count deliberately excludes what has just been handed over. A thread
    /// abandoned microseconds ago has usually not yet noticed its pipe is
    /// closed, so counting this batch would report every ordinary restart as a
    /// leak; what is counted is what survived at least one restart, which a
    /// thread with a pipe to read cannot.
    fn strand(&mut self, threads: Vec<JoinHandle<()>>) -> usize {
        self.stranded.retain(|thread| !thread.is_finished());
        let lingering = self.stranded.len();
        self.stranded.extend(threads.into_iter().filter(|thread| !thread.is_finished()));
        lingering
    }

    /// Starts the process, recording why if it cannot be started.
    fn spawn(&mut self) {
        let mut command = Command::new(&self.program.command);
        command
            .args(&self.program.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(directory) = &self.program.directory {
            command.current_dir(directory);
        }
        // A group of its own on a POSIX system, from before its first
        // instruction, so that it and everything it starts can be ended
        // together (`stage_platform::process` there). Windows' job object is
        // joined after the spawn instead; see below.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);

        let mut process = match command.spawn() {
            Ok(process) => process,
            Err(e) => {
                self.status = Status::Stopped {
                    reason: format!("cannot run {}: {e}", self.program.command.display()),
                };
                self.running = None;
                return;
            }
        };

        // Adopted before anything else is done with it, because the one thing
        // that can escape the group is a process the child starts before it is
        // in one. That race is real and is accepted deliberately: closing it
        // means `CREATE_SUSPENDED` and a `ResumeThread`, and `std::process`
        // hands back no thread handle to resume — so it would mean this crate
        // spawning through `CreateProcessW` itself, pipes and all, which is
        // both `unsafe` (forbidden here) and a reimplementation of the standard
        // library. The window is the few microseconds between `CreateProcess`
        // returning and the next line of Rust; the case it guards against is a
        // launcher that must first read a file and start an interpreter, which
        // is milliseconds away. Nothing observed has ever escaped it.
        if let Some(supervisor) = &self.supervisor {
            self.supervision = supervisor.adopt(&process).err();
        }

        let mut threads = Vec::new();

        // The writing half, on its own thread.
        //
        // `write_all` to a pipe blocks until the child has read enough of it to
        // make room, and a child that never reads its stdin never does — which
        // is not hypothetical: a solver that does its work and reports results
        // without ever looking at its input is the *ordinary* shape, and a
        // large enough `Hello` to one of those blocked the caller for 89
        // seconds. On the frame loop's thread that is the talk.
        let mut outbound = None;
        if let Some(mut stdin) = process.stdin.take() {
            let (queue, waiting) = sync_channel::<Vec<u8>>(OUTBOUND_MESSAGES);
            outbound = Some(queue);
            threads.push(std::thread::spawn(move || {
                while let Ok(bytes) = waiting.recv() {
                    if stdin.write_all(&bytes).and_then(|()| stdin.flush()).is_err() {
                        break;
                    }
                }
                // and `stdin` is dropped here, which is the end-of-file a
                // client blocked on a read is waiting for.
            }));
        }

        // Bounded, so that a child which outruns the presentation is made to
        // wait by the kernel rather than buffered here without limit.
        let (message_tx, batches) = sync_channel::<Batch>(INBOUND_BATCHES);
        let held = Arc::new(Held::default());
        let messages = Inbox { batches, ready: VecDeque::new(), held: Arc::clone(&held) };
        if let Some(stdout) = process.stdout.take() {
            threads.push(std::thread::spawn(move || read_messages(stdout, &message_tx, &held)));
        }

        let (error_tx, errors) = sync_channel::<String>(INBOUND_LINES);
        if let Some(stderr) = process.stderr.take() {
            threads.push(std::thread::spawn(move || {
                // Bytes rather than lines, and lossy rather than strict. A
                // `lines()` iterator yields an error for a line that is not
                // UTF-8 and this loop used to stop on it — which is not merely
                // a lost message: nothing drains the pipe afterwards, so the
                // child blocks on its next few kilobytes of stderr and never
                // sends another result. Python on Windows writes stderr in the
                // machine's ANSI code page, so an accented character in a
                // traceback was enough to deadlock a solver.
                let mut reader = std::io::BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    // Read through a `take`, so a child that writes a gigabyte
                    // with no newline in it is forwarded in pieces rather than
                    // growing this buffer until the machine gives up (§34).
                    let limited = &mut std::io::Read::take(&mut reader, MAX_STDERR_LINE as u64);
                    match std::io::BufRead::read_until(limited, b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            while let Some(b'\n' | b'\r') = line.last() {
                                line.pop();
                            }
                            let text = String::from_utf8_lossy(&line).into_owned();
                            if error_tx.send(text).is_err() {
                                break;
                            }
                        }
                    }
                }
            }));
        }

        self.running = Some(Running { process, outbound, messages, errors, threads, exited: None });
        self.status = Status::Running;

        // A replacement is a new process and knows nothing of what the last one
        // was told, so whatever was said to the first one is said again here.
        // Without this a restarted client waits for its inventory for ever
        // while the runtime reports it as running perfectly well.
        if let Some(greeting) = self.greeting.clone() {
            self.send(&greeting);
        }
    }

    /// Records an exit and decides whether to try again.
    fn finish(&mut self, code: Option<i32>, reports: &mut Vec<Report>) {
        // How many threads from *earlier* processes are still blocked on pipes.
        let mut lingering = 0usize;

        // Whatever the child left behind goes with it, and it goes first. A
        // grandchild still holding the child's stdout means the reader is
        // blocked in `read` on a pipe that will never close; terminating the
        // group closes the last handle to that pipe and the read returns zero.
        // A group survives being terminated, so a restart still has one to be
        // adopted into.
        if let Some(supervisor) = &self.supervisor {
            supervisor.terminate();
        }
        if let Some(running) = self.running.take() {
            // Dropping the receivers and the queue ends the threads, which are
            // blocked on pipes that are now closed — *if* they are closed.
            //
            // This used to join them, and that was a hang waiting to happen on
            // the frame loop's own thread. With no supervisor to terminate the
            // group (the operating system may simply refuse to give one, and
            // says so through `Child::supervision`) a grandchild holding the
            // child's stdout leaves the reader blocked for ever, and the join
            // with it: the symptom was not a stray process in Task Manager but
            // a presentation that would not close. The terminate above is the
            // *usual* remedy and it is not a guarantee, so nothing here may
            // depend on it.
            //
            // So they are abandoned. A leaked thread blocked for ever costs a
            // stack that is never reclaimed; a join that never returns costs
            // the talk. `strand` keeps the handles so that the ones which did
            // retire are dropped, and so that a program leaving one behind per
            // restart is noticed.
            drop(running.messages);
            drop(running.errors);
            drop(running.outbound);
            lingering = self.strand(running.threads);
        }

        let next = self.restarts + 1;
        self.status = if lingering >= MOST_STRANDED {
            // Restarting a program that strands a thread every time is a leak
            // with a slope, and the next attempt will strand another. §34: say
            // what is happening and why it stopped, rather than doing it again.
            self.waiting = None;
            Status::Stopped {
                reason: format!(
                    "left {lingering} reader thread(s) blocked on pipes that were never \
                     closed, so it will not be started again; something it ran is still \
                     holding its output — a launcher, a shell, or an `mpiexec` — and the \
                     process group could not take it"
                ),
            }
        } else if code == Some(0) {
            // Finished, which is not a failure and is never restarted. A
            // restart is for a program that *died*; one that did its work and
            // exited cleanly would otherwise be run again from the top — the
            // demonstration deck's solver converged, said so, and then replayed
            // its whole residual curve three more times in front of the room,
            // because the budget was consulted before the exit code was.
            self.waiting = None;
            Status::Stopped { reason: "finished".into() }
        } else if next <= self.program.restart.attempts {
            // Doubling, so a program that fails instantly on startup is not
            // respawned as fast as the machine can fork for the rest of a talk.
            let delay = self.program.restart.delay.saturating_mul(1 << self.restarts.min(8));
            // A wait past the end of the clock is one nobody will see out.
            let now = Instant::now();
            self.waiting = Some((now.checked_add(delay).unwrap_or(now + A_YEAR), next));
            Status::Restarting { attempt: next }
        } else {
            Status::Stopped {
                reason: match code {
                    Some(code) => format!("exited with code {code}"),
                    None => "stopped unexpectedly".into(),
                },
            }
        };
        reports.push(Report::Exited { code, status: self.status.clone() });
    }
}

impl Drop for Child {
    /// Stops the process rather than leaving it running after the talk.
    fn drop(&mut self) {
        if self.running.is_some() {
            self.shutdown(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Value, encode};

    fn picture(side: u32, shade: u8) -> Vec<u8> {
        let rgba = vec![shade; (side * side * 4) as usize];
        encode(&Message::Update {
            target: "model".into(),
            value: Value::Image { width: side, height: side, rgba },
        })
    }

    fn reading(bytes: Vec<u8>) -> (Inbox, JoinHandle<()>) {
        let (tx, batches) = sync_channel(INBOUND_BATCHES);
        let held = Arc::new(Held::default());
        let inbox = Inbox { batches, ready: VecDeque::new(), held: Arc::clone(&held) };
        let reader =
            std::thread::spawn(move || read_messages(std::io::Cursor::new(bytes), &tx, &held));
        (inbox, reader)
    }

    fn shades(inbox: &mut Inbox) -> Vec<u8> {
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match inbox.next() {
                Ok(Ok(Message::Update { value: Value::Image { rgba, .. }, .. })) => {
                    out.push(rgba[0]);
                }
                Ok(other) => panic!("{other:?}"),
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(1)),
                Err(TryRecvError::Disconnected) => return out,
            }
        }
        panic!("the reader never finished; {} arrived", out.len());
    }

    #[test]
    fn a_reader_holds_a_few_megabytes_however_much_is_sent() {
        // Forty megabytes of pictures, and nobody taking any.
        let bytes: Vec<u8> = (0..40).flat_map(|n| picture(512, n)).collect();
        let (mut inbox, reader) = reading(bytes);
        let mut most = 0;
        for _ in 0..50 {
            most = most.max(inbox.held.state.lock().expect("a lock").bytes);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(most > 0 && most <= MOST_HELD, "{most} bytes held");
        assert!(!reader.is_finished(), "it is waiting for room");
        // And all of it arrives, in order, once somebody does.
        assert_eq!(shades(&mut inbox), (0..40).collect::<Vec<u8>>());
        reader.join().expect("a clean end");
    }

    #[test]
    fn one_picture_larger_than_the_whole_allowance_still_arrives() {
        let bytes: Vec<u8> = (0..3).flat_map(|n| picture(1500, n)).collect();
        assert!(bytes.len() / 3 > MOST_HELD);
        let (mut inbox, reader) = reading(bytes);
        assert_eq!(shades(&mut inbox), [0, 1, 2]);
        reader.join().expect("a clean end");
    }

    #[test]
    fn letting_go_of_the_inbox_lets_the_reader_go() {
        let (inbox, reader) = reading((0..40).flat_map(|n| picture(512, n)).collect());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!reader.is_finished());
        drop(inbox);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !reader.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(reader.is_finished(), "a reader waiting for room nobody will make");
    }
}
