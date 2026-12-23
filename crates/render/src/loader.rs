//! Decoding images off the frame thread, on more than one core.
//!
//! # Why this exists
//!
//! Measured on the radiometric deck (§68) — history: that deck has since been
//! removed (ADR-0017) and this has not been retaken: 37 PNG figures, 510
//! megapixels,
//! **17.8 s to decode and 13.0 s to build textures from** — half a minute
//! before the first slide appears, on one core, while the other seven sit idle.
//! Reading the files costs 0.07 s, so this is entirely compute.
//!
//! Decoding one figure has nothing to do with decoding another, so this is the
//! rare case where the parallel version is also the simple one: a queue, some
//! workers, and a channel back.
//!
//! # Two ways to use it
//!
//! **Wait for everything.** An export, a headless render, `check` — anything
//! that must not begin until every figure is in hand. [`Loader::wait`] blocks,
//! and the whole cost divides by the core count.
//!
//! **Ask, and carry on.** A presentation shows its first slide immediately and
//! decodes the rest while the presenter talks over it. [`Loader::drain`] takes
//! whatever has arrived without blocking, so a frame never waits on a decoder.
//! Jobs can be pushed to the front of the queue, which is how the slide being
//! walked onto overtakes the forty behind it.
//!
//! # Zero dependencies
//!
//! `std::thread`, `std::sync::mpsc`, a `Mutex` and a `Condvar` (ADR-0001).
//! There is no work stealing and no thread-pool crate; the jobs are tens of
//! milliseconds each and hundreds in number, so a single queue is not a
//! contention problem and pretending otherwise would be inventing work.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;

use stage_core::{Rect, ResourceId};

use crate::Texture;
use crate::cache::LoadError;

/// How long [`Loader::wait`] waits for the next answer before giving up.
///
/// Generous on purpose: this is a backstop against a worker that will never
/// answer, not a performance bound. The slowest single figure measured in this
/// project is a 100-megapixel PNG at a couple of seconds, so a minute is two
/// orders of magnitude of headroom — and the alternative to having a number
/// here is a process that has to be killed.
const WAIT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

/// An image to decode.
struct Job {
    id: ResourceId,
    path: PathBuf,
    max_dimension: u32,
    /// The region wanted, in source pixels, for a detail window.
    ///
    /// `None` asks for the whole image reduced to `max_dimension`; `Some` asks
    /// for that region at `max_dimension` across, which is how zooming in gets
    /// pixels the stored levels do not have.
    region: Option<Rect>,
    /// Pixels already in hand to cut the region from.
    ///
    /// A figure being examined closely is asked for repeatedly — a pan moves
    /// the window, a further zoom sharpens it — and re-reading the file each
    /// time costs the whole decode again. Handing back the decoded file with
    /// the first window, and passing it in for the rest, turns the second and
    /// later windows into a crop.
    source: Option<Arc<stage_image::Image>>,
}

/// A decoded image, or why it could not be.
pub struct Loaded {
    /// Which resource this answers.
    pub id: ResourceId,
    /// The region asked for, if this was a detail request.
    pub region: Option<Rect>,
    /// The texture, or the failure worth reporting (§34).
    ///
    /// For a detail request the texture holds only the region, so its own
    /// `source_size` is the region's size and not the file's.
    pub result: Result<Texture, LoadError>,
    /// The decoded file this window was cut from, when it was decoded here.
    ///
    /// Worth keeping while a figure is being examined: the next window over the
    /// same figure is then a crop rather than another whole decode. `None` when
    /// the caller supplied the pixels, or when this was not a window at all.
    pub source: Option<Arc<stage_image::Image>>,
}

/// The shared queue. `open` false means no more work will be accepted.
struct Queue {
    state: Mutex<State>,
    ready: Condvar,
}

struct State {
    pending: VecDeque<Job>,
    open: bool,
}

/// A pool of decoder threads.
pub struct Loader {
    queue: Arc<Queue>,
    finished: mpsc::Receiver<Loaded>,
    workers: Vec<JoinHandle<()>>,
    /// Jobs requested and not yet handed back.
    ///
    /// Counted rather than derived from the queue: a job a worker has taken is
    /// in neither the queue nor the channel, and a caller waiting for
    /// "everything" must not conclude it is finished in that window.
    outstanding: Arc<AtomicUsize>,
    /// Requests [`Loader::wait`] gave up waiting for. See there.
    lost: AtomicUsize,
}

impl Loader {
    /// Starts a pool.
    ///
    /// `threads` of zero means one per core **less one**. The missing core is
    /// deliberate: a presentation decodes the rest of its deck while showing
    /// its first slide, and a pool that took every core would do it by
    /// stuttering the frame the presenter is standing in front of. On a batch
    /// export that costs a few percent, which is the cheaper mistake.
    pub fn new(threads: usize) -> Self {
        let threads = if threads == 0 {
            std::thread::available_parallelism()
                .map_or(4, std::num::NonZeroUsize::get)
                .saturating_sub(1)
                .max(1)
        } else {
            threads
        };
        let queue = Arc::new(Queue {
            state: Mutex::new(State { pending: VecDeque::new(), open: true }),
            ready: Condvar::new(),
        });
        let (sender, finished) = mpsc::channel();
        let outstanding = Arc::new(AtomicUsize::new(0));

        let workers = (0..threads)
            .map(|_| {
                let queue = Arc::clone(&queue);
                let sender = sender.clone();
                std::thread::spawn(move || work(&queue, &sender))
            })
            .collect();

        Self { queue, finished, workers, outstanding, lost: AtomicUsize::new(0) }
    }

    /// Asks for an image, behind everything already queued.
    pub fn request(&self, id: ResourceId, path: PathBuf, max_dimension: u32) {
        self.push(Job { id, path, max_dimension, region: None, source: None }, false);
    }

    /// Asks for one region of an image at a given resolution, urgently.
    ///
    /// The camera has zoomed into part of a figure and wants pixels the stored
    /// levels do not have. Always ahead of the queue: a detail window that
    /// arrives after the presenter has moved on is wasted work, and there is
    /// always something to draw in the meantime.
    pub fn request_detail(
        &self,
        id: ResourceId,
        path: PathBuf,
        region: Rect,
        across: u32,
        source: Option<Arc<stage_image::Image>>,
    ) {
        self.push(Job { id, path, max_dimension: across, region: Some(region), source }, true);
    }

    /// Asks for an image ahead of everything already queued.
    ///
    /// For the slide a presenter has just moved to: it is wanted now, and the
    /// rest of the deck can wait a few milliseconds longer.
    pub fn request_first(&self, id: ResourceId, path: PathBuf, max_dimension: u32) {
        self.push(Job { id, path, max_dimension, region: None, source: None }, true);
    }

    fn push(&self, job: Job, first: bool) {
        let mut state = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.open {
            return;
        }
        self.outstanding.fetch_add(1, Ordering::SeqCst);
        if first {
            state.pending.push_front(job);
        } else {
            state.pending.push_back(job);
        }
        drop(state);
        self.queue.ready.notify_one();
    }

    /// Everything that has finished, without blocking.
    pub fn drain(&self) -> Vec<Loaded> {
        let mut out = Vec::new();
        while let Ok(loaded) = self.finished.try_recv() {
            self.outstanding.fetch_sub(1, Ordering::SeqCst);
            out.push(loaded);
        }
        out
    }

    /// Everything that was asked for, blocking until all of it is here.
    ///
    /// # It gives up rather than waiting for ever
    ///
    /// `outstanding` counts jobs *requested*, and it is decremented when one
    /// comes back — so a job that never comes back leaves this loop waiting on
    /// a channel the other workers are keeping open. `recv` then blocks for the
    /// life of the process, with no diagnostic, no frame and nothing to kill
    /// but the process itself. §34 does not allow that, and an export or a
    /// headless render is exactly where it would happen, since those are what
    /// wait for everything.
    ///
    /// A worker that *unwinds* is handled where it unwinds (see [`work`]) and
    /// answers with an error like any other failure. This is the backstop for
    /// the rest: a decode wedged in the kernel, or a thread that is gone
    /// without having sent. [`Loader::lost`] says how many were given up on,
    /// and they are cleared from `outstanding` so a second `wait` does not
    /// serve the same sentence again.
    ///
    /// The deadline is per message rather than for the whole call, so a deck of
    /// three hundred figures is not held to the same bound as one figure.
    pub fn wait(&self) -> Vec<Loaded> {
        let mut out = Vec::new();
        while self.outstanding.load(Ordering::SeqCst) > 0 {
            match self.finished.recv_timeout(WAIT_DEADLINE) {
                Ok(loaded) => {
                    self.outstanding.fetch_sub(1, Ordering::SeqCst);
                    out.push(loaded);
                }
                // Every worker is gone, so nothing more can arrive; or none of
                // them has answered inside the deadline. Return what did rather
                // than wait for what will not.
                Err(_) => {
                    let abandoned = self.outstanding.swap(0, Ordering::SeqCst);
                    self.lost.fetch_add(abandoned, Ordering::SeqCst);
                    break;
                }
            }
        }
        out
    }

    /// How many requests have been given up on rather than answered.
    ///
    /// Zero on every healthy run. Nonzero means [`Loader::wait`] hit its
    /// deadline, which is a fault in a decoder or in the machine rather than in
    /// a deck — but a caller that asked for forty figures and got thirty-nine
    /// should be able to say which of the two it is.
    pub fn lost(&self) -> usize {
        self.lost.load(Ordering::SeqCst)
    }

    /// How many requests have not yet been handed back.
    pub fn outstanding(&self) -> usize {
        self.outstanding.load(Ordering::SeqCst)
    }

    /// How many threads are decoding.
    pub fn threads(&self) -> usize {
        self.workers.len()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        {
            let mut state = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
            state.open = false;
            state.pending.clear();
        }
        self.queue.ready.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loader")
            .field("threads", &self.workers.len())
            .field("outstanding", &self.outstanding())
            .finish()
    }
}

/// Test-only: a path whose decode unwinds.
///
/// The failure below is the one the pool has to survive and the one no input
/// can be relied on to produce: a decoder that panics is a *bug* in a decoder,
/// so there is no file that reliably causes one. Without a seam the recovery
/// path is code that runs only when something has already gone wrong, which is
/// exactly the kind that rots unnoticed.
#[cfg(test)]
const PANICS_ON_DECODE: &str = "make-the-decoder-panic";

/// One worker: take a job, decode it, send it back, repeat.
fn work(queue: &Queue, sender: &mpsc::Sender<Loaded>) {
    loop {
        let job = {
            let mut state = queue.state.lock().unwrap_or_else(|e| e.into_inner());
            while state.pending.is_empty() && state.open {
                state = queue.ready.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            match state.pending.pop_front() {
                Some(job) => job,
                // Closed and empty: nothing more will ever arrive.
                None => return,
            }
        };
        // Taken before the job is moved, because they are what the answer needs
        // if the decode does not come back with one.
        let (id, region) = (job.id, job.region);
        // A decoder is several thousand lines of arithmetic over a file this
        // project did not write, and §34 says a malformed presentation must not
        // crash. But a panic here is worse than a crash: the job is never sent,
        // so `outstanding` is never decremented, and `Loader::wait` blocks for
        // ever on a channel the *other* workers are keeping open — a hang with
        // no diagnostic and nothing to kill but the process. Catching it turns
        // that into one figure that failed, reported like any other failure.
        //
        // `AssertUnwindSafe` because the job is moved in and nothing outside
        // this closure can observe whatever state it was halfway through.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || decode(job)));
        let (result, source, covered) = outcome.unwrap_or_else(|_| {
            (Err(LoadError::Undecodable("the decoder panicked".to_string())), None, None)
        });
        // The region the pixels *cover*, where a window was cut: a crop lands
        // on whole pixels and a request does not, and the answer has to
        // describe what is in the texture rather than what was asked for.
        let region = covered.or(region);
        if sender.send(Loaded { id, region, result, source }).is_err() {
            return;
        }
    }
}

/// What [`decode`] hands back: the texture, the decoded file if this job is
/// what decoded it, and the region a window actually covers.
type Decoded = (Result<Texture, LoadError>, Option<Arc<stage_image::Image>>, Option<Rect>);

/// The decoding half of a job: whole file, or one window of one.
///
/// Split out of [`work`] so that the whole of it sits inside one
/// `catch_unwind` and nothing that has to answer afterwards is inside with it.
fn decode(job: Job) -> Decoded {
    #[cfg(test)]
    assert!(
        !job.path.ends_with(PANICS_ON_DECODE),
        "a decoder panicked, deliberately: {}",
        job.path.display()
    );
    let window =
        |image: &stage_image::Image, region: Rect| match crop(image, region, job.max_dimension) {
            Ok((texture, covered)) => (Ok(texture), Some(covered)),
            Err(e) => (Err(e), None),
        };
    match job.region {
        // Cheap: the file is already decoded, so this is a crop.
        Some(region) if job.source.is_some() => {
            let held = job.source.as_ref().expect("just matched");
            let (cut, covered) = window(held, region);
            (cut, None, covered)
        }
        Some(region) => match read_and_decode(&job.path) {
            Ok(image) => {
                let (cut, covered) = window(&image, region);
                // Handed back whether or not the crop worked: the next window
                // will want it either way.
                (cut, Some(Arc::new(image)), covered)
            }
            Err(e) => (Err(e), None, None),
        },
        None => (decode_file(&job.path, job.max_dimension), None, None),
    }
}

/// Reads and decodes one file into a texture.
///
/// Shared with the synchronous path, so a figure loaded in the background is
/// the one that would have been loaded in the foreground.
pub(crate) fn decode_file(path: &Path, max_dimension: u32) -> Result<Texture, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError::Unreadable(e.to_string()))?;
    // Sniffed, not taken from the extension -- see stage_image::decode.
    let image = stage_image::decode(&bytes).map_err(|e| LoadError::Undecodable(e.to_string()))?;
    Texture::from_rgba8_capped(image.width, image.height, &image.pixels, max_dimension)
        .ok_or(LoadError::Unusable)
}

/// Reads and decodes a whole file.
///
/// Separate from [`decode_file`] because a detail window needs the *pixels*
/// rather than a reduced texture: the whole point is the resolution the cap
/// would have thrown away.
fn read_and_decode(path: &Path) -> Result<stage_image::Image, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError::Unreadable(e.to_string()))?;
    stage_image::decode(&bytes).map_err(|e| LoadError::Undecodable(e.to_string()))
}

/// Cuts one region out of decoded pixels, at a chosen resolution.
///
/// # Why the whole file has to be decoded at least once
///
/// PNG filters each row against the row above it, so the bottom-right corner
/// of an image cannot be read without inflating almost all of it; JPEG's
/// entropy coding is sequential for the same practical reason. Decoding a crop
/// cheaply needs the file to have been *written* for it, which the author's
/// figures were not, and ADR-0014 explains why demanding that of an author is
/// the wrong answer.
///
/// So the saving is in what is *kept* — a window the size of the viewport
/// rather than a hundred megapixels of RGBA — and in the decode happening on a
/// worker thread while the coarse image stays on screen. The second window over
/// the same figure is a crop of pixels already in hand, which is why the
/// decoded file is handed back with the first.
///
/// # What comes back with the texture
///
/// The rectangle of the source the texture **covers**, which is not the one
/// that was asked for. A window is wanted over whatever part of a figure the
/// screen can see, and that is a fractional rectangle; a crop is rows and
/// columns. The request used to be handed straight back as the answer, so a
/// window cut from columns 100 to 613 was registered over 100.4 to 612.7 --
/// stretched by a fraction of a source pixel and slid by up to half of one.
/// Zoomed in far enough for a detail window to matter, half a source pixel is
/// several on the screen: the figure stepped sideways as its sharper pixels
/// arrived, and stopped lining up with whatever was drawn over it.
///
/// # What `across` bounds
///
/// The window's **width**, because that is what the caller computed it from
/// and what [`Texture::set_detail`] measures a window's resolution by. It was
/// applied as a cap on the *longer* side, which is the same thing for a region
/// wider than it is tall and is not for a tall one: a borehole log, a section,
/// any narrow figure filling the height of the screen came back at a fraction
/// of the resolution asked for -- often coarser than the level it was meant to
/// improve on, so it was never preferred, and never good enough to stop the
/// view asking again.
pub(crate) fn crop(
    image: &stage_image::Image,
    region: Rect,
    across: u32,
) -> Result<(Texture, Rect), LoadError> {
    let clamp = |v: f64, hi: u32| v.round().clamp(0.0, f64::from(hi)) as u32;
    let x0 = clamp(region.min.x.to_pt(), image.width);
    let y0 = clamp(region.min.y.to_pt(), image.height);
    let x1 = clamp(region.max.x.to_pt(), image.width).max(x0 + 1).min(image.width);
    let y1 = clamp(region.max.y.to_pt(), image.height).max(y0 + 1).min(image.height);
    let (width, height) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if width == 0 || height == 0 {
        return Err(LoadError::Unusable);
    }

    let mut cropped = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in y0..y1 {
        let start = ((y as usize) * (image.width as usize) + (x0 as usize)) * 4;
        cropped.extend_from_slice(&image.pixels[start..start + (width as usize) * 4]);
    }

    // `from_rgba8_capped` bounds the longer side, so a tall window is given the
    // bound that leaves its *width* at `across`. Held under `MOST_TALL` so a
    // sliver a few pixels wide and a whole figure tall cannot turn a request
    // for a screenful into one for a hundred megapixels.
    let across = across.max(1);
    let cap = if height > width {
        let tall = (f64::from(across) * f64::from(height) / f64::from(width)).round();
        tall.clamp(f64::from(across), f64::from(MOST_TALL.max(across))) as u32
    } else {
        across
    };
    let texture =
        Texture::from_rgba8_capped(width, height, &cropped, cap).ok_or(LoadError::Unusable)?;
    let point = |x: u32, y: u32| {
        stage_core::Point::new(stage_core::Abs::pt(f64::from(x)), stage_core::Abs::pt(f64::from(y)))
    };
    Ok((texture, Rect::from_corners(point(x0, y0), point(x1, y1))))
}

/// The most rows a detail window may hold, however tall its region.
///
/// Twice the storage cap a whole figure is held under, and the same number the
/// runtime bounds a window's width by.
const MOST_TALL: u32 = 8192;

#[cfg(test)]
mod tests {
    use super::*;

    /// A distinct handle; the loader never looks one up, it only passes it back.
    fn id(n: u32) -> ResourceId {
        ResourceId::from_raw(std::num::NonZeroU32::new(n).expect("non-zero"))
    }

    fn figures() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/frames"))
    }

    /// A real figure to hand the loader.
    ///
    /// **Never a skip.** This used to stand down when the directory was absent
    /// and assert only on a file inside it, on the rule that a missing
    /// directory means a machine without the assets. That rule is what the
    /// three tests below fell through: they named a figure that had been
    /// renamed, a wrong name looks exactly like a machine without the assets,
    /// and everything the loader does went untested while reporting five
    /// passes. The frames are committed to this repository, so their absence is
    /// a rename or a bad checkout and nothing else —
    /// `stage_testkit::required_assets` is where that rule now lives, and
    /// `required` says which file and which suite when one goes missing.
    fn a_real_figure() -> PathBuf {
        stage_testkit::required("examples/assets/frames/frame-000.png")
    }

    #[test]
    fn a_pool_with_nothing_to_do_shuts_down() {
        let loader = Loader::new(3);
        assert_eq!(loader.outstanding(), 0);
        assert!(loader.drain().is_empty());
    }

    #[test]
    fn every_request_comes_back() {
        let path = a_real_figure();
        let loader = Loader::new(4);
        for n in 1..=6 {
            loader.request(id(n), path.clone(), 512);
        }
        let loaded = loader.wait();
        assert_eq!(loaded.len(), 6, "every request must be answered");
        assert_eq!(loader.outstanding(), 0);
        // Answered is not the same as loaded: a failure comes back too, and
        // counting alone would pass against a figure that never decoded.
        for one in &loaded {
            let texture = one.result.as_ref().expect("the figure decoded");
            assert!(texture.source_size().0 > 0, "an empty texture is not a load");
        }
    }

    /// A pool is used again after it has been drained to empty.
    ///
    /// Which is what a presentation does: everything is waited for once at the
    /// start, and figures are asked for again for the rest of the talk.
    #[test]
    fn a_pool_still_works_after_everything_has_been_waited_for() {
        let path = a_real_figure();
        let loader = Loader::new(3);
        for n in 1..=4 {
            loader.request(id(n), path.clone(), 256);
        }
        assert_eq!(loader.wait().len(), 4);
        assert_eq!(loader.outstanding(), 0);

        // And again, the way a slide change does.
        loader.request_first(id(9), path, 256);
        let again = loader.wait();
        assert_eq!(again.len(), 1, "a pool drained to empty must still answer");
        assert_eq!(again[0].id, id(9));
        assert!(again[0].result.is_ok(), "and must still decode");
    }

    #[test]
    fn a_missing_file_comes_back_as_a_failure_rather_than_a_hang() {
        let loader = Loader::new(2);
        loader.request(id(1), figures().join("NoSuchFigure.png"), 512);
        let loaded = loader.wait();
        assert_eq!(loaded.len(), 1);
        assert!(matches!(loaded[0].result, Err(LoadError::Unreadable(_))));
    }

    /// The failure that used to wedge the pool for the life of the process.
    ///
    /// A worker that unwinds never sends, so `outstanding` never falls and the
    /// other workers keep the channel open: `wait` blocked for ever, with no
    /// diagnostic. Now the panic is caught where it happens and comes back as a
    /// failed figure, which is what §34 asks for — and the *other* jobs on the
    /// same pool still answer, which is the half that proves the worker was not
    /// simply lost.
    #[test]
    fn a_panicking_decoder_answers_with_a_failure_rather_than_hanging() {
        let good = a_real_figure();
        // One worker, so the panicking job and the good ones share a thread and
        // the test would deadlock rather than merely fail if the guard were
        // gone.
        let loader = Loader::new(1);
        loader.request(id(1), figures().join(PANICS_ON_DECODE), 256);
        loader.request(id(2), good.clone(), 256);
        loader.request(id(3), good, 256);

        let loaded = loader.wait();
        assert_eq!(loaded.len(), 3, "every request must be answered, panic or not");
        assert_eq!(loader.outstanding(), 0);
        assert_eq!(loader.lost(), 0, "nothing was given up on; the panic was answered");

        let failed = loaded.iter().find(|one| one.id == id(1)).expect("the panicking job");
        match &failed.result {
            Err(LoadError::Undecodable(why)) => assert!(why.contains("panicked"), "{why}"),
            other => panic!("expected a reported failure, got {other:?}"),
        }
        for one in loaded.iter().filter(|one| one.id != id(1)) {
            assert!(one.result.is_ok(), "a panic in one job must not spoil the others");
        }
    }

    #[test]
    fn an_urgent_request_is_still_answered() {
        let path = a_real_figure();
        let loader = Loader::new(1);
        loader.request(id(1), path.clone(), 256);
        loader.request_first(id(2), path, 256);
        let loaded = loader.wait();
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().all(|one| one.result.is_ok()), "both decoded");
    }

    /// A decoded image of one flat colour, for the crops below: what they are
    /// asked about is where the window is, not what is in it.
    fn flat(width: u32, height: u32) -> stage_image::Image {
        stage_image::Image {
            width,
            height,
            pixels: vec![255; (width as usize) * (height as usize) * 4],
            dpi: None,
        }
    }

    fn region(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        let at = |x, y| stage_core::Point::new(stage_core::Abs::pt(x), stage_core::Abs::pt(y));
        Rect::from_corners(at(x0, y0), at(x1, y1))
    }

    #[test]
    fn a_window_says_which_pixels_it_was_cut_from() {
        // The view asks for whatever part of a figure the screen can see, and
        // that is never whole pixels. The crop is. Registering the window over
        // the *request* slid it by up to half a source pixel -- several device
        // pixels, at the zoom where a window is wanted at all.
        let image = flat(200, 100);
        let (texture, covered) =
            crop(&image, region(10.4, 20.6, 110.3, 80.2), 4096).expect("a window");
        assert_eq!(covered, region(10.0, 21.0, 110.0, 80.0), "the rows and columns it holds");
        assert_eq!(texture.size(), (100, 59), "and it holds exactly those");
    }

    #[test]
    fn the_loader_answers_with_the_region_the_window_covers() {
        // The same thing, through the door the runtime uses: `Loaded::region`
        // is what `TextureCache::absorb` registers the window over.
        let loader = Loader::new(1);
        let asked = region(10.4, 20.6, 110.3, 80.2);
        loader.request_detail(id(1), PathBuf::new(), asked, 4096, Some(Arc::new(flat(200, 100))));
        let loaded = loader.wait();
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].result.is_ok());
        assert_eq!(loaded[0].region, Some(region(10.0, 21.0, 110.0, 80.0)));
    }

    #[test]
    fn a_tall_window_is_as_wide_as_it_was_asked_to_be() {
        // `across` is a width: the view computes it from the region's width and
        // a window's resolution is measured along its width. Applied as a bound
        // on the longer side it gave a tall region -- a borehole log filling
        // the height of the screen -- a third of what was asked, which was
        // coarser than the level it was meant to improve on.
        let image = flat(1000, 3000);
        let (tall, _) = crop(&image, region(0.0, 0.0, 1000.0, 3000.0), 720).expect("a window");
        assert_eq!(tall.size(), (720, 2160));

        // A wide one is unchanged: its longer side *is* its width.
        let image = flat(3000, 1000);
        let (wide, _) = crop(&image, region(0.0, 0.0, 3000.0, 1000.0), 720).expect("a window");
        assert_eq!(wide.size(), (720, 240));
    }

    #[test]
    fn a_sliver_cannot_ask_for_a_hundred_megapixels() {
        // Four pixels wide and a whole figure tall, asked for at a screen's
        // width: scaling the height to match would be 6000 times the request.
        let image = flat(4, 12000);
        let (texture, _) = crop(&image, region(0.0, 0.0, 4.0, 12000.0), 2000).expect("a window");
        let (_, h) = texture.size();
        assert!(h <= MOST_TALL, "{h} rows");
    }
}
