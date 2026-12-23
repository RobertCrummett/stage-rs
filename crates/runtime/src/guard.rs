//! The GPU on its own thread, behind a watchdog.
//!
//! # The failure this exists for
//!
//! A display driver can stop answering. Not fail -- *stop*: a call into it
//! enters the kernel and never comes back. It happened on the machine this
//! project is developed on, twice in one afternoon, with an AMD driver and a
//! virtual display adapter installed: once a few seconds into zooming a figure,
//! and then, because the first wedged process had jammed the driver for every
//! process after it, at the very first call of the next deck that started. A
//! thread inside such a call cannot be killed, so the process cannot be ended,
//! so Task Manager hangs enumerating it, and the presenter reboots. In the
//! middle of a talk that is the end of the talk.
//!
//! Nothing in user space can make that call return. What user space *can* do
//! is not be the thread that made it. So every Direct3D call the presentation
//! makes is made by a worker thread that owns the device, and the frame loop
//! only ever **asks** it and **waits with a deadline**. A worker that misses
//! its deadline is abandoned -- never joined, never spoken to again -- and the
//! frame loop carries on with the software renderer, which needs no driver and
//! draws the same scene (§64). The presenter sees one hitch and a line on the
//! `D` overlay, and finishes the talk.
//!
//! # What crosses the thread boundary, and why it is owned
//!
//! The frame loop records a slide into a [`RenderList`] on its own thread --
//! recording is pure CPU and needs no device -- and hands the worker an
//! **owned copy** ([`RenderList::to_owned`]) together with a snapshot of the
//! texture cache, which is a map of shared handles rather than of pixels
//! (`TextureCache` holds `Arc<Texture>`). An abandoned worker therefore owns
//! everything it might still be looking at, and the frame loop is free to
//! change its scene, drop its textures or exit without a single reference
//! dangling. The cost is a copy of the slide's geometry per frame -- a few
//! hundred kilobytes for a dense slide, a fraction of a millisecond -- against
//! the sixteen milliseconds a frame has, and is what buys the right to walk
//! away.
//!
//! # What this does not do
//!
//! It does not make the process exit cleanly afterwards. A thread wedged in
//! the kernel keeps the process alive as a one-thread husk after `main` has
//! returned, and only a reboot clears it. The watcher's reap is bounded
//! (`stage::toolchain`), so a husk costs the *next* rebuild nothing; and a
//! presenter with a husk behind their window still has their window, which is
//! the thing that matters between now and the end of the talk.
//!
//! Design: `docs/architecture/render-d3d11.md`, ADR-0020.

// Elsewhere than Windows there is no device to guard: `GuardedGpu::new`
// refuses, and the worker's side of the conversation is spoken only by the
// tests -- which still run there, because the watchdog is threads and
// channels and nothing else.
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use stage_core::{Color, Transform};
use stage_render::RenderList;
use stage_render::cache::TextureCache;
use stage_render::scene_render::{self, Frame};
use stage_scene::Scene;

use crate::renderer::{Drawn, Presented, Renderer, Uploaded};

/// How long the device gets to come up.
///
/// A cold driver start on a laptop that has powered its card down is a second
/// or two; shader compilation on first use is inside this too. Ten is generous
/// and still a bounded wait, where the alternative was for ever.
pub const CREATE_WITHIN: Duration = Duration::from_secs(10);

/// How long the first frame gets, which includes whatever the driver defers to
/// first use -- pipeline state, shader compilation, the swapchain's first
/// present.
pub const FIRST_FRAME_WITHIN: Duration = Duration::from_secs(10);

/// How long any later call gets.
///
/// A vsync'd present waits at most one refresh, an upload a few milliseconds,
/// a resize tens. Two seconds is a hundred frames late, which is a talk that
/// has already stopped moving; waiting longer for the driver to change its
/// mind buys nothing a presenter can see.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(2);

/// How long a worker gets to finish the call it is in when the guard goes.
///
/// The frame loop drops the guard on the way out of a talk, and on the way to
/// the software renderer. Dropping the channel ends the worker's loop -- after
/// the job it is in. Waiting for that job is what keeps the process from
/// exiting with a thread still inside the driver: on the development machine a
/// process ended that way, mid-present, is what jammed device creation for
/// every process until a reboot. A worker that is genuinely wedged is still
/// abandoned when this runs out; the wait is for the one that is merely slow.
///
/// **Not waited at all when the worker has already missed a deadline.** See
/// [`GuardedGpu::drop`]: by then the question has been asked and answered.
pub const EXIT_WITHIN: Duration = Duration::from_secs(3);

/// The `call` an unanswered request is reported under.
///
/// What `backends::device_lost_note` recognises, so the frame loop's existing
/// recovery -- swap to software, say so, redraw -- handles a driver that has
/// stopped answering exactly as it handles one that has reported a lost device.
pub const NO_ANSWER: &str = "d3d11 did not answer";

/// One unit of work for the GPU thread.
pub(crate) enum Job {
    Resize(u32, u32),
    Draw {
        /// What to clear to first, on the first draw of a frame.
        clear: Option<[f32; 4]>,
        list: RenderList<'static>,
        textures: TextureCache,
    },
    /// `Renderer::keep`.
    Keep,
    /// `Renderer::resume`.
    Resume,
    /// Shown no sooner than this many refreshes after the frame before.
    Present(u32),
    /// Time every frame on the card from now on.
    TimeFrames,
}

/// What the GPU thread has to say back.
pub(crate) enum Reply {
    /// The device is up, or why it is not. Always the first reply.
    Created(Result<Created, String>),
    Resized(stage_platform::Result<(u32, u32)>),
    Drawn(stage_platform::Result<Executed>),
    Kept(stage_platform::Result<()>),
    Resumed(stage_platform::Result<bool>),
    Presented(stage_platform::Result<Presented>),
    /// Whether the card will time frames.
    Timing(bool),
}

/// What a device says about itself once it exists.
#[derive(Clone, Debug, Default)]
pub(crate) struct Created {
    pub device: Option<String>,
    pub size: (u32, u32),
}

/// What one draw did, as the frame loop wants to know it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Executed {
    pub shapes_drawn: usize,
    pub images_drawn: usize,
    pub declined: usize,
    pub uploaded: Uploaded,
}

/// The thread's side of the conversation.
pub(crate) type Worker = Box<dyn FnOnce(Receiver<Job>, Sender<Reply>) + Send + 'static>;

/// A renderer whose every driver call is made on another thread and waited for
/// with a deadline.
pub struct GuardedGpu {
    /// `None` only while dropping, once the channel has been closed.
    jobs: Option<Sender<Job>>,
    replies: Receiver<Reply>,
    /// The worker, so that dropping the guard can wait -- for a bounded time
    /// -- for the call it is in to return before the process moves on.
    worker: Option<std::thread::JoinHandle<()>>,
    /// The child window the swapchain presents into. Destroyed when this is
    /// dropped -- which is what the frame loop does when it gives the driver
    /// up -- so the software renderer's painting of the parent is seen.
    /// Declared after the channels and the worker, because fields drop in
    /// declaration order: the channels close (and a living worker stops)
    /// before the window under its swapchain goes.
    surface: Option<stage_platform::GpuSurface>,
    device: Option<String>,
    size: (u32, u32),
    uploaded: Option<Uploaded>,
    pending_clear: Option<[f32; 4]>,
    /// How many refreshes each present waits after the one before:
    /// [`Renderer::pace`].
    refreshes: u32,
    /// What the display said after the last present.
    presented: Option<Presented>,
    /// Whether a frame has been presented, after which the deadlines tighten.
    warmed: bool,
    /// Set once a reply was missed. Every call afterwards fails at once, so a
    /// frame loop that has not yet swapped renderers cannot wait a second
    /// deadline out on a thread already known to be gone.
    dead: Option<String>,
    first_frame_within: Duration,
    answer_within: Duration,
    exit_within: Duration,
}

impl Drop for GuardedGpu {
    fn drop(&mut self) {
        // Close the channel first: a living worker leaves its loop after the
        // job in hand. Then give it `exit_within` to get there. Never a
        // blocking join -- the whole module exists because a thread in the
        // driver may never come back -- but a bounded wait, so that the common
        // case (a worker in a slow present, or between presents) ends the
        // thread cleanly instead of the process ending it mid-call.
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            // A worker already given up on is not waited for at all. The
            // question has been asked and answered: `ask` sat out its own
            // deadline and got nothing, and this drop is happening on the frame
            // thread at exactly the moment `surviving!` is swapping the
            // software renderer in. Three more seconds there is three seconds
            // of frozen window *after* the recovery has been decided -- five in
            // all, where the design promises one hitch. A worker that is merely
            // slow has never missed a deadline and is still waited for below.
            let deadline = match self.dead.is_some() {
                true => Instant::now(),
                false => Instant::now() + self.exit_within,
            };
            while !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
            // Otherwise abandoned: see the module note.
        }
    }
}

impl std::fmt::Debug for GuardedGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuardedGpu")
            .field("device", &self.device)
            .field("size", &self.size)
            .field("dead", &self.dead)
            .finish_non_exhaustive()
    }
}

impl GuardedGpu {
    /// A guarded renderer presenting to a window, if a device comes up in time.
    ///
    /// The error is a sentence for `InSoftware::Instead`: what the device said,
    /// or that it said nothing.
    pub fn new(
        window: &stage_platform::Window,
        width: u32,
        height: u32,
        adapter: Option<&str>,
    ) -> Result<Self, String> {
        // Direct3D is Windows'. Elsewhere there is no device to guard, and the
        // frame loop presents in software, saying why.
        #[cfg(not(windows))]
        {
            let _ = (window, width, height, adapter);
            Err("this build of stage has no GPU backend for this system".to_string())
        }
        #[cfg(windows)]
        {
            // The swapchain goes into a child of the window rather than the
            // window itself, so that giving the driver up can take the
            // swapchain off the screen: see `stage_platform::GpuSurface`.
            let surface = window
                .gpu_surface()
                .map_err(|error| format!("could not make a surface for the GPU: {error}"))?;
            // The handle crosses as a value the system validates on every use
            // (`DetachedWindow`): a worker that outlives the surface because it
            // is wedged never touches it again, and one that is merely late
            // makes a DXGI call on a dead window, which fails rather than
            // faults.
            let handle = stage_render_d3d11::DetachedWindow::of_surface(&surface);
            let adapter = adapter.map(str::to_string);
            let (width, height) = (width.max(1), height.max(1));
            let mut guard = Self::with_worker(
                Box::new(move |jobs, replies| {
                    serve(handle, width, height, adapter, &jobs, &replies)
                }),
                CREATE_WITHIN,
            )?;
            guard.surface = Some(surface);
            Ok(guard)
        }
    }

    /// A guarded renderer over any worker, waiting `create_within` for it to
    /// report a device.
    ///
    /// The seam the tests use: a worker that never answers, or answers late,
    /// or dies, stands in for a driver doing the same.
    pub(crate) fn with_worker(worker: Worker, create_within: Duration) -> Result<Self, String> {
        let (jobs, job_rx) = mpsc::channel();
        let (reply_tx, replies) = mpsc::channel();
        // Named, so a wedged one is recognisable in a debugger's thread list,
        // and never joined: see the module note.
        let spawned = std::thread::Builder::new()
            .name("stage-gpu".into())
            .spawn(move || worker(job_rx, reply_tx));
        let handle = match spawned {
            Ok(handle) => handle,
            Err(error) => return Err(format!("could not start the GPU thread: {error}")),
        };
        // The sender is dropped on every early return below, which ends a
        // worker that did answer late; one that never answers is left where it
        // is, exactly as `Drop` would leave it.
        let created = match replies.recv_timeout(create_within) {
            Ok(Reply::Created(Ok(created))) => created,
            Ok(Reply::Created(Err(why))) => return Err(why),
            Ok(_) => return Err("the GPU thread answered out of turn".to_string()),
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!(
                    "the Direct3D device did not come up within {} s; the driver is not answering",
                    create_within.as_secs()
                ));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err("the GPU thread ended before reporting a device".to_string());
            }
        };
        Ok(Self {
            jobs: Some(jobs),
            replies,
            worker: Some(handle),
            surface: None,
            device: created.device,
            size: created.size,
            uploaded: None,
            pending_clear: None,
            refreshes: 1,
            presented: None,
            warmed: false,
            dead: None,
            first_frame_within: FIRST_FRAME_WITHIN,
            answer_within: ANSWER_WITHIN,
            exit_within: EXIT_WITHIN,
        })
    }

    /// The same guard with shorter patience, for tests that should not take
    /// seconds to prove a deadline works.
    #[cfg(test)]
    fn with_deadlines(mut self, first: Duration, later: Duration) -> Self {
        self.first_frame_within = first;
        self.answer_within = later;
        self.exit_within = later;
        self
    }

    /// Whether a reply has been missed, and the sentence that says so.
    #[must_use]
    pub fn stopped_answering(&self) -> Option<&str> {
        self.dead.as_deref()
    }

    /// Asks the card to time every frame from now on, for a measurement
    /// ([`Presented::card_ms`]); whether it will.
    pub fn time_frames(&mut self) -> bool {
        matches!(self.ask(Job::TimeFrames), Ok(Reply::Timing(true)))
    }

    /// The deadline for the next call.
    fn within(&self) -> Duration {
        if self.warmed { self.answer_within } else { self.first_frame_within }
    }

    /// The error every call returns once the worker has been given up on.
    fn no_answer() -> stage_platform::Error {
        stage_platform::Error { call: NO_ANSWER, code: 0 }
    }

    /// Sends one job and waits for its reply, giving up at the deadline.
    fn ask(&mut self, job: Job) -> stage_platform::Result<Reply> {
        if self.dead.is_some() {
            return Err(Self::no_answer());
        }
        let within = self.within();
        let sent = self.jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok());
        if !sent {
            self.dead = Some("the GPU thread has ended".to_string());
            return Err(Self::no_answer());
        }
        let asked = Instant::now();
        match self.replies.recv_timeout(within) {
            Ok(reply) => Ok(reply),
            Err(RecvTimeoutError::Timeout) => {
                self.dead = Some(format!(
                    "the Direct3D driver did not answer within {:.1} s",
                    asked.elapsed().as_secs_f64()
                ));
                Err(Self::no_answer())
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.dead = Some("the GPU thread has ended".to_string());
                Err(Self::no_answer())
            }
        }
    }
}

impl Renderer for GuardedGpu {
    fn name(&self) -> &'static str {
        "d3d11"
    }

    fn device(&self) -> Option<String> {
        self.device.clone()
    }

    fn uploaded(&self) -> Option<Uploaded> {
        self.uploaded
    }

    fn resize(&mut self, width: u32, height: u32) -> stage_platform::Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == self.size {
            return Ok(());
        }
        // The child first, on this thread: a `user32` call that needs no
        // driver. Then the swapchain, on the worker's.
        if let Some(surface) = &self.surface {
            surface.resize(width, height);
        }
        match self.ask(Job::Resize(width, height))? {
            Reply::Resized(Ok(size)) => {
                self.size = size;
                Ok(())
            }
            Reply::Resized(Err(error)) => Err(error),
            _ => Err(Self::no_answer()),
        }
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn begin(&mut self, background: Color) {
        // Carried into the first draw rather than sent now: `begin` cannot
        // report a failure, and a clear that is part of the draw is one fewer
        // round trip per frame.
        self.pending_clear = Some(background.to_rgba8().map(|c| f32::from(c) / 255.0));
    }

    fn draw(
        &mut self,
        scene: &Scene,
        camera: Transform,
        frame: &Frame<'_>,
    ) -> stage_platform::Result<Drawn> {
        // Recorded here, on the frame loop's thread, where the scene is. What
        // crosses to the worker owns everything it refers to.
        let mut list = RenderList::new();
        let recorded = scene_render::record(scene, camera, frame, &mut list);
        let job = Job::Draw {
            clear: self.pending_clear.take(),
            list: list.to_owned(),
            textures: frame.textures.clone(),
        };
        match self.ask(job)? {
            Reply::Drawn(Ok(executed)) => {
                self.uploaded = Some(executed.uploaded);
                let mut stats = recorded;
                stats.shapes_drawn = executed.shapes_drawn;
                stats.images_drawn = executed.images_drawn;
                Ok(Drawn { stats, declined: executed.declined })
            }
            Reply::Drawn(Err(error)) => Err(error),
            _ => Err(Self::no_answer()),
        }
    }

    fn keep(&mut self) -> stage_platform::Result<()> {
        match self.ask(Job::Keep)? {
            Reply::Kept(kept) => kept,
            _ => Err(Self::no_answer()),
        }
    }

    fn resume(&mut self) -> stage_platform::Result<bool> {
        // In place of `begin`: the kept frame is the clear.
        self.pending_clear = None;
        match self.ask(Job::Resume)? {
            Reply::Resumed(resumed) => resumed,
            _ => Err(Self::no_answer()),
        }
    }

    fn pace(&mut self, refreshes: u32) {
        self.refreshes = refreshes.clamp(1, 4);
    }

    fn presented(&self) -> Option<Presented> {
        self.presented
    }

    fn present(&mut self) -> stage_platform::Result<()> {
        match self.ask(Job::Present(self.refreshes))? {
            Reply::Presented(Ok(presented)) => {
                self.warmed = true;
                self.presented = Some(presented);
                Ok(())
            }
            Reply::Presented(Err(error)) => Err(error),
            _ => Err(Self::no_answer()),
        }
    }
}

#[cfg(windows)]
/// The worker: owns the device, does what it is asked, answers each job once.
///
/// Ends when the guard drops its end of the channel. Never panics on a device
/// error -- every one is carried back as a reply -- because a panic here would
/// be a disconnected channel the guard could only report as "ended".
fn serve(
    handle: stage_render_d3d11::DetachedWindow,
    width: u32,
    height: u32,
    adapter: Option<String>,
    jobs: &Receiver<Job>,
    replies: &Sender<Reply>,
) {
    let presenter =
        stage_render_d3d11::Presenter::for_detached(handle, width, height, adapter.as_deref());
    let mut presenter = match presenter {
        Ok(presenter) => presenter,
        Err(error) => {
            let _ = replies.send(Reply::Created(Err(error.to_string())));
            return;
        }
    };
    let created = Created { device: describe(presenter.device()), size: presenter.size() };
    if replies.send(Reply::Created(Ok(created))).is_err() {
        return;
    }

    for job in jobs {
        let reply = match job {
            Job::Resize(width, height) => Reply::Resized(
                presenter.resize(width, height).map(|()| presenter.size()).map_err(as_platform),
            ),
            Job::Draw { clear, list, textures } => {
                if let Some(colour) = clear {
                    presenter.clear(colour);
                }
                let frame = Frame::new(&textures);
                Reply::Drawn(presenter.execute(&list, &frame).map_err(as_platform).map(
                    |executed| {
                        let device = presenter.device();
                        Executed {
                            shapes_drawn: executed.shapes_drawn,
                            images_drawn: executed.images_drawn,
                            declined: executed.declined(),
                            uploaded: Uploaded {
                                bytes: device.uploaded_bytes(),
                                budget: device.upload_budget(),
                                evictions: device.evictions(),
                                uploads: device.uploads(),
                            },
                        }
                    },
                ))
            }
            Job::Keep => Reply::Kept(presenter.keep().map_err(as_platform)),
            Job::Resume => Reply::Resumed(presenter.resume().map_err(as_platform)),
            Job::Present(refreshes) => Reply::Presented(
                presenter.present_after(refreshes).map_err(as_platform).map(|()| Presented {
                    present: presenter.presents(),
                    shown: presenter.shown().map(|shown| crate::renderer::Shown {
                        present: shown.present,
                        refresh: shown.refresh,
                        sampled: shown.sampled,
                        counter: shown.counter,
                    }),
                    card_ms: presenter.frame_time(),
                }),
            ),
            Job::TimeFrames => Reply::Timing(presenter.time_frames().is_ok()),
        };
        if replies.send(reply).is_err() {
            // The guard is gone: the frame loop swapped renderers or the talk
            // ended. Either way there is nobody to answer.
            return;
        }
    }
}

#[cfg(windows)]
/// The adapter's name, with the caveat `GpuRenderer::device` adds when nobody
/// chose it (ADR-0016).
fn describe(device: &stage_render_d3d11::Device) -> Option<String> {
    let adapter = device.adapter()?;
    let name = adapter.to_string();
    // Said out loud, because it is the one configuration known to make a
    // present take two seconds: a card that does not drive the display the
    // window is on presents through the one that does. The policy avoids it
    // when it can; when `--adapter` asked for this card, or nothing drives
    // the window's display, the presenter should at least be told.
    let blind = match (adapter.outputs, device.drives_the_window()) {
        (Some(0), _) => " (drives no display)",
        (_, Some(false)) => " (does not drive this display)",
        _ => "",
    };
    Some(match device.implicit_choice() {
        Some(why) => format!("{name}{blind} (left to D3D11, since {why})"),
        None => format!("{name}{blind}"),
    })
}

#[cfg(windows)]
fn as_platform(error: stage_render_d3d11::Error) -> stage_platform::Error {
    stage_platform::Error { call: error.call, code: error.code as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker that reports a device and then behaves as told.
    fn worker(behaviour: impl Fn(Job) -> Option<Reply> + Send + 'static) -> Worker {
        Box::new(move |jobs, replies| {
            let _ = replies.send(Reply::Created(Ok(Created {
                device: Some("a test device".into()),
                size: (640, 360),
            })));
            for job in jobs {
                match behaviour(job) {
                    Some(reply) => {
                        if replies.send(reply).is_err() {
                            return;
                        }
                    }
                    // "Wedged": never answer this one, or any after it.
                    None => loop {
                        std::thread::sleep(Duration::from_secs(60));
                    },
                }
            }
        })
    }

    fn quick(guard: GuardedGpu) -> GuardedGpu {
        guard.with_deadlines(Duration::from_millis(200), Duration::from_millis(100))
    }

    #[test]
    fn a_healthy_worker_answers_and_is_believed() {
        let mut gpu = quick(
            GuardedGpu::with_worker(
                worker(|job| match job {
                    Job::Resize(w, h) => Some(Reply::Resized(Ok((w, h)))),
                    Job::Present(_) => Some(Reply::Presented(Ok(Presented::default()))),
                    Job::Draw { .. } => Some(Reply::Drawn(Ok(Executed::default()))),
                    Job::Keep => Some(Reply::Kept(Ok(()))),
                    Job::Resume => Some(Reply::Resumed(Ok(true))),
                    Job::TimeFrames => Some(Reply::Timing(false)),
                }),
                Duration::from_secs(2),
            )
            .expect("a device"),
        );
        assert_eq!(gpu.device().as_deref(), Some("a test device"));
        assert_eq!(gpu.size(), (640, 360));
        gpu.resize(800, 450).expect("a resize");
        assert_eq!(gpu.size(), (800, 450));
        gpu.keep().expect("a keep");
        assert!(gpu.resume().expect("a resume"), "the worker said it began from the kept frame");
        gpu.present().expect("a present");
        assert!(gpu.stopped_answering().is_none());
    }

    #[test]
    fn a_worker_that_never_answers_is_given_up_on_at_the_deadline() {
        // The defect this module exists for: a call into the driver that never
        // returns. The frame loop must get an error back in bounded time, and
        // the error must be the one its software fallback recognises.
        let mut gpu = quick(
            GuardedGpu::with_worker(worker(|_| None), Duration::from_secs(2)).expect("a device"),
        );
        let asked = Instant::now();
        let error = gpu.resize(800, 450).expect_err("no answer");
        assert_eq!(error.call, NO_ANSWER);
        let waited = asked.elapsed();
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
        assert!(gpu.stopped_answering().is_some());
        assert_eq!(gpu.size(), (640, 360), "a resize that never happened is not recorded");
    }

    #[test]
    fn after_a_missed_answer_every_call_fails_at_once() {
        // Not a second deadline: a frame loop that has not yet swapped
        // renderers calls `draw` and `present` in the same frame, and waiting
        // the deadline out on each would turn one hitch into three.
        let mut gpu = quick(
            GuardedGpu::with_worker(worker(|_| None), Duration::from_secs(2)).expect("a device"),
        );
        let _ = gpu.resize(800, 450);
        let asked = Instant::now();
        assert_eq!(gpu.present().expect_err("dead").call, NO_ANSWER);
        assert_eq!(gpu.resize(1, 1).expect_err("dead").call, NO_ANSWER);
        assert!(asked.elapsed() < Duration::from_millis(50), "{:?}", asked.elapsed());
    }

    #[test]
    fn a_worker_that_dies_is_reported_the_same_way() {
        // A panic on the GPU thread, say. The channel closes, and the guard
        // reports it as the driver not answering, because to a presenter it
        // is the same event with the same remedy.
        let mut gpu = quick(
            GuardedGpu::with_worker(
                Box::new(|_jobs, replies| {
                    let _ = replies.send(Reply::Created(Ok(Created::default())));
                    // and return: the thread ends, taking its end of the channel.
                }),
                Duration::from_secs(2),
            )
            .expect("a device"),
        );
        assert_eq!(gpu.present().expect_err("dead").call, NO_ANSWER);
        assert_eq!(gpu.stopped_answering(), Some("the GPU thread has ended"));
    }

    #[test]
    fn a_device_that_never_comes_up_is_a_reason_to_present_in_software() {
        // The second half of what happened on the development machine: once
        // one process had jammed the driver, the next deck's device creation
        // never returned. That must be a sentence, not a hung window.
        let asked = Instant::now();
        let error = GuardedGpu::with_worker(
            Box::new(|_jobs, _replies| {
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                }
            }),
            Duration::from_millis(200),
        )
        .expect_err("no device");
        assert!(error.contains("did not come up"), "{error}");
        assert!(asked.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_device_that_refuses_says_why() {
        let error = GuardedGpu::with_worker(
            Box::new(|_jobs, replies| {
                let _ = replies.send(Reply::Created(Err("no adapter has a display".into())));
            }),
            Duration::from_secs(2),
        )
        .expect_err("refused");
        assert_eq!(error, "no adapter has a display");
    }

    #[test]
    fn dropping_the_guard_waits_for_a_slow_worker_but_not_for_a_wedged_one() {
        // A worker that takes a moment to finish its last job is joined, so
        // the thread ends cleanly; one that never finishes is left, and the
        // drop still returns within the exit deadline.
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = finished.clone();
        let slow = quick(
            GuardedGpu::with_worker(
                Box::new(move |jobs, replies| {
                    let _ = replies.send(Reply::Created(Ok(Created::default())));
                    for _job in jobs {}
                    std::thread::sleep(Duration::from_millis(30));
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }),
                Duration::from_secs(2),
            )
            .expect("a device"),
        );
        drop(slow);
        assert!(finished.load(std::sync::atomic::Ordering::SeqCst), "the slow worker was joined");

        let wedged = quick(
            GuardedGpu::with_worker(worker(|_| None), Duration::from_secs(2)).expect("a device"),
        );
        let _ = wedged;
        let asked = Instant::now();
        // `wedged` dropped at the end of the statement above; a second drop of
        // a fresh one measures the bound directly.
        let again = quick(
            GuardedGpu::with_worker(
                Box::new(|_jobs, replies| {
                    let _ = replies.send(Reply::Created(Ok(Created::default())));
                    loop {
                        std::thread::sleep(Duration::from_secs(60));
                    }
                }),
                Duration::from_secs(2),
            )
            .expect("a device"),
        );
        drop(again);
        assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    }

    #[test]
    fn dropping_a_guard_already_given_up_on_waits_for_nothing() {
        // The drop happens on the frame thread, inside `surviving!`, at the
        // moment the software renderer is being swapped in. Waiting the exit
        // deadline out there would add it to the deadline `ask` has just sat
        // through: one hitch becomes five seconds of frozen window.
        let mut gpu = quick(
            GuardedGpu::with_worker(worker(|_| None), Duration::from_secs(2)).expect("a device"),
        );
        // Long enough to measure against, and still short enough that a test
        // which got this wrong finishes.
        gpu.exit_within = Duration::from_secs(3);
        let _ = gpu.present();
        assert!(gpu.stopped_answering().is_some(), "the worker must be known dead");
        let asked = Instant::now();
        drop(gpu);
        assert!(asked.elapsed() < Duration::from_millis(200), "{:?}", asked.elapsed());
    }

    #[test]
    fn the_deadlines_are_bounded_and_ordered() {
        // The first frame may compile shaders; nothing after it may take long.
        assert!(CREATE_WITHIN <= Duration::from_secs(30));
        assert!(FIRST_FRAME_WITHIN <= Duration::from_secs(30));
        assert!(ANSWER_WITHIN < FIRST_FRAME_WITHIN);
        assert!(ANSWER_WITHIN >= Duration::from_millis(500), "a slow frame is not a wedge");
    }
}
