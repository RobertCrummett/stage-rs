//! Two decoders that need no codec.
//!
//! [`Frames`] plays a directory of images. That is not a fallback for want of
//! something better: a simulation writes frames, a solver writes frames, and a
//! scientist showing an evolving model usually has a directory of PNGs long
//! before they have an MP4. It also decodes with this project's own PNG and
//! JPEG readers, so it works wherever the runtime does.
//!
//! [`Generated`] makes frames from a function, so everything that consumes
//! video can be tested with no file, no platform and no fixture.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use crate::{Decoder, Error, Frame};

/// The slowest a sequence may be played, in frames a second.
///
/// A frame every thousand seconds. The bound is about arithmetic rather than
/// taste: the interval is `1.0 / fps` handed to `Duration::from_secs_f64`,
/// which **panics** on a value that is not finite or does not fit — so a rate
/// of `1e-20`, which is an entirely ordinary thing to fall out of a division in
/// a deck, took the talk with it from inside the decoder rather than producing
/// a diagnostic (§34).
const SLOWEST_FPS: f64 = 0.001;

/// The fastest a sequence may be played, in frames a second.
///
/// Ten thousand is a hundred and sixty times a 60 Hz display, so everything
/// past it is the same picture: whatever is showing when the frame is drawn.
/// A number larger than this is a mistake being reported rather than a rate
/// being honoured.
const FASTEST_FPS: f64 = 10_000.0;

/// A video that is a directory of numbered images.
///
/// **Files are ordered by the number at the end of their name**, when every one
/// of them has one: `frame-2.png` before `frame-10.png`, whatever the padding.
/// Sorting by name was the original rule and it was wrong in the ordinary case
/// — a simulation writing `frame-1` through `frame-100` is what a scientist
/// actually has, and by name that plays 1, 10, 100, 11, 12. Padding fixes it
/// and nobody remembers to. Where even one file ends in something other than a
/// number the order falls back to the name, because then there is no numbering
/// to honour and a stray file should be an obvious mistake rather than a
/// silently reordered animation.
///
/// # Decoding happens ahead of the frame it is needed for
///
/// A 1080p PNG is ten to thirty milliseconds to decode, and a frame at 60 Hz is
/// sixteen. Decoding on the thread that draws meant a video was a dropped frame
/// every time it advanced. So the *next* frame is decoded on a worker thread
/// while the current one is on screen, which at ten frames a second gives the
/// worker a hundred milliseconds to do a job that takes thirty.
///
/// What comes out is the same either way: a frame that has not arrived is
/// decoded here rather than waited for, so the answer never depends on how fast
/// the worker was and §59's byte-identical recording is untouched. That is the
/// default. [`Frames::hold_when_behind`] asks for the other trade — hold the
/// previous picture and take the new one when it comes — which is right for a
/// presentation and wrong for a recording.
pub struct Frames {
    files: Vec<PathBuf>,
    size: (u32, u32),
    /// How long each frame is shown.
    interval: Duration,
    /// Which file was decoded last, so an unchanged frame costs nothing.
    showing: Option<usize>,
    /// Whether to hold the last picture rather than decode on this thread.
    ///
    /// Off by default, because the caller that must not have it is the one that
    /// cannot ask: `record` drives a player through the same `advance` a
    /// presentation does, and a decision made on whether a worker thread had
    /// finished would make a recording differ from run to run.
    hold: bool,
    /// The worker, and what it has been asked for.
    ahead: Option<ReadAhead>,
    /// The most recent frame that could not be shown, and why.
    ///
    /// Kept rather than dropped, because a frame that will not decode is
    /// skipped and a skipped frame is invisible: what the presenter sees is the
    /// previous picture held a little longer, which looks exactly like a slow
    /// simulation. Not cleared by a later frame that works — the point is to be
    /// able to say afterwards that a file in the sequence is bad.
    failure: Option<Error>,
}

/// A frame being decoded somewhere else.
///
/// At most one is in flight, which is what keeps the bookkeeping to two fields:
/// a decode that has been asked for and not answered, and an answer that
/// arrived before it was wanted. Two ahead would buy a hundred milliseconds
/// this does not need and a state machine that is harder to be sure of.
struct ReadAhead {
    /// What to decode next. Never blocks the frame thread: a full queue means
    /// the worker is behind, and the answer to that is to decode here.
    want: SyncSender<(usize, PathBuf)>,
    /// What it decoded.
    done: Receiver<(usize, Result<Frame, Error>)>,
    /// What the worker was asked for and has not yet answered.
    outstanding: Option<usize>,
    /// An answer that has arrived and not yet been wanted.
    ready: Option<(usize, Result<Frame, Error>)>,
}

impl ReadAhead {
    /// Starts a worker.
    fn start() -> Self {
        let (want, asked) = sync_channel::<(usize, PathBuf)>(1);
        let (answered, done) = sync_channel::<(usize, Result<Frame, Error>)>(1);
        std::thread::spawn(move || {
            while let Ok((index, path)) = asked.recv() {
                // A failed send means the sequence was dropped, which is the
                // only way this thread ever ends — there is nothing to tell it
                // to stop, and nothing that needs to.
                if answered.send((index, decode(&path))).is_err() {
                    break;
                }
            }
        });
        Self { want, done, outstanding: None, ready: None }
    }

    /// Takes whatever the worker has finished, without waiting.
    fn collect(&mut self) {
        while let Ok(answer) = self.done.try_recv() {
            self.outstanding = None;
            self.ready = Some(answer);
        }
    }

    /// The answer for `index`, if it is already here.
    fn take(&mut self, index: usize) -> Option<Result<Frame, Error>> {
        self.collect();
        match &self.ready {
            Some((at, _)) if *at == index => self.ready.take().map(|(_, result)| result),
            _ => None,
        }
    }

    /// Waits for an answer that is already on its way.
    ///
    /// Only ever called with the index the worker is actually working on, so
    /// this is at most one decode's wait — the same wait decoding here would
    /// have cost, minus however much of it is already done.
    fn wait(&mut self, index: usize) -> Option<Result<Frame, Error>> {
        while self.outstanding == Some(index) {
            let Ok((at, result)) = self.done.recv() else {
                self.outstanding = None;
                return None;
            };
            self.outstanding = None;
            if at == index {
                return Some(result);
            }
            // Somebody else's answer, kept rather than dropped: throwing it
            // away means decoding that file again the moment it is asked for.
            self.ready = Some((at, result));
        }
        self.take(index)
    }

    /// Asks for a frame, if the worker is free to take it.
    fn request(&mut self, index: usize, path: PathBuf) {
        self.collect();
        if self.outstanding.is_some() {
            return;
        }
        match &self.ready {
            Some((at, _)) if *at == index => return,
            // A stale answer nobody will want: dropped now rather than left to
            // be mistaken for the one being asked for.
            Some(_) => self.ready = None,
            None => {}
        }
        if self.want.try_send((index, path)).is_ok() {
            self.outstanding = Some(index);
        }
    }
}

/// How long each frame is shown, or why that rate is not one.
fn interval_for(fps: f64) -> Result<Duration, Error> {
    if !fps.is_finite() || !(SLOWEST_FPS..=FASTEST_FPS).contains(&fps) {
        return Err(Error::BadRate { fps: format!("{fps}") });
    }
    Ok(Duration::from_secs_f64(1.0 / fps))
}

/// The number a file's name ends in, if it ends in one.
///
/// The last run of ASCII digits in the stem, so `frame-010` is ten and
/// `run2/step-7` is seven. A run too long to be a number at all — forty digits,
/// say — is not one, and the directory falls back to sorting by name.
fn trailing_number(path: &Path) -> Option<u64> {
    let stem = path.file_stem()?.to_str()?;
    let without = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if without.len() == stem.len() {
        return None;
    }
    stem[without.len()..].parse().ok()
}

impl Frames {
    /// Opens a directory of frames, shown at `fps` frames a second.
    ///
    /// The first frame is decoded here, both to learn the size and so that a
    /// directory of something that is not an image fails when the deck is
    /// compiled rather than when the presenter reaches the slide.
    pub fn open(directory: &Path, fps: f64) -> Result<Self, Error> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
            .map_err(|e| Error::Unreadable(format!("{}: {e}", directory.display())))?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.extension().is_some_and(|e| {
                    let e = e.to_ascii_lowercase();
                    e == "png" || e == "jpg" || e == "jpeg"
                })
            })
            .collect();

        // Numerically when there is a numbering, by name when there is not.
        // A `Vec<Option<u64>>` collected into an `Option<Vec<u64>>` is the
        // whole of the test: one file without a number and the answer is
        // `None` and the fallback applies to all of them, which is what stops a
        // directory holding `frame-1.png` and `poster.png` from being reordered
        // around the odd one out.
        match files.iter().map(|path| trailing_number(path)).collect::<Option<Vec<u64>>>() {
            Some(numbers) => {
                let mut ordered: Vec<(u64, PathBuf)> = numbers.into_iter().zip(files).collect();
                ordered.sort();
                files = ordered.into_iter().map(|(_, path)| path).collect();
            }
            None => files.sort(),
        }

        if files.is_empty() {
            return Err(Error::NoFrames(directory.display().to_string()));
        }

        // Before the first decode, because a rate that is not a rate is a
        // mistake in the deck and reading a file cannot tell anybody about it.
        let interval = interval_for(fps)?;
        let first = decode(&files[0])?;

        let mut ahead = ReadAhead::start();
        // The frame that was just decoded to learn the size is the frame that
        // will be asked for first. Handing it to the worker's slot rather than
        // dropping it saves reading the file twice.
        let size = (first.width, first.height);
        ahead.ready = Some((0, Ok(first)));

        Ok(Self {
            files,
            size,
            interval,
            showing: None,
            failure: None,
            hold: false,
            ahead: Some(ahead),
        })
    }

    /// Shows the previous picture when the next frame is not decoded yet.
    ///
    /// For a **presentation**, and only for one. The default decodes on the
    /// calling thread when the worker has not finished, which costs a late
    /// frame and always produces the same answer; this drops the frame instead,
    /// which is what a room should see — a video a thirtieth of a second behind
    /// is invisible, and a frame loop that stalls is not.
    ///
    /// It must not be used by anything that has to be reproducible. §59's
    /// recording is byte-identical because the same sequence of ticks produces
    /// the same frames; with this on, what is produced depends on whether a
    /// worker thread had finished, which is a property of the machine and the
    /// day.
    #[must_use]
    pub fn hold_when_behind(mut self) -> Self {
        self.hold = true;
        self
    }

    /// How many frames there are.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether there are none. Never true for an opened sequence.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Which frame belongs at a time.
    fn index_at(&self, time: Duration) -> usize {
        let per = self.interval.as_secs_f64();
        if per <= 0.0 {
            return 0;
        }
        let index = (time.as_secs_f64() / per).floor().max(0.0) as usize;
        index.min(self.files.len() - 1)
    }

    /// One frame's pixels, from the worker if it has them and from here if not.
    ///
    /// `None` means "hold what is showing", which only happens under
    /// [`Frames::hold_when_behind`].
    fn fetch(&mut self, index: usize) -> Option<Result<Frame, Error>> {
        let path = self.files[index].clone();
        if let Some(ahead) = &mut self.ahead {
            if let Some(result) = ahead.take(index) {
                return Some(result);
            }
            if ahead.outstanding == Some(index) {
                // Already being decoded. Waiting for it is never worse than
                // decoding it here, since some of it is done.
                return if self.hold { None } else { ahead.wait(index) };
            }
            if self.hold {
                ahead.request(index, path);
                return None;
            }
        }
        Some(decode(&path))
    }

    /// Asks the worker for the frame after this one.
    fn look_ahead(&mut self, index: usize) {
        let next = index + 1;
        if next >= self.files.len() {
            return;
        }
        let path = self.files[next].clone();
        if let Some(ahead) = &mut self.ahead {
            ahead.request(next, path);
        }
    }
}

impl Decoder for Frames {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn duration(&self) -> Duration {
        // Checked, because neither factor is this crate's to choose. `Duration
        // * u32` panics on overflow, and an hour-long frame — which
        // `SLOWEST_FPS` permits — times a directory of a million files is past
        // what a `Duration` holds. Saturating is the right answer for the same
        // reason a player clamps a seek: the number is a bound, and a video
        // that lasts longer than the universe lasts until somebody stops it.
        let frames = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
        self.interval.checked_mul(frames).unwrap_or(Duration::MAX)
    }

    fn frame_interval(&self) -> Option<Duration> {
        Some(self.interval)
    }

    fn frame_at(&mut self, time: Duration) -> Option<Frame> {
        let index = self.index_at(time);
        if self.showing == Some(index) {
            return None;
        }

        // Fetched before `showing` is moved on, because under
        // `hold_when_behind` there may be nothing to show yet — and a frame
        // recorded as showing that never arrived is one the sequence would skip
        // past for ever.
        let fetched = self.fetch(index)?;

        // Recorded *before* the result is looked at, which is what the comment
        // here used to claim while the code did the opposite: a file that would
        // not decode returned early and left `showing` alone, so the same
        // broken file was read and rejected again on every single frame — sixty
        // file reads a second for as long as the slide was up, which is
        // precisely the cost this field exists to avoid.
        self.showing = Some(index);
        self.look_ahead(index);

        // A frame that will not decode is skipped rather than fatal: one bad
        // file in a thousand should cost one frame, not the talk (§34). The
        // diagnosis is kept, because a skipped frame looks like a slow
        // simulation and nothing else would ever say which file it was.
        let frame = match fetched {
            Ok(frame) => frame,
            Err(error) => {
                self.failure = Some(error);
                return None;
            }
        };

        if (frame.width, frame.height) != self.size {
            // A ragged sequence would stretch or tear. Reported when the
            // sequence is opened would be better, and would mean decoding every
            // frame up front; this is the cheap check that still refuses to
            // draw the wrong thing — and now says so, rather than leaving a
            // presenter with a video that mysteriously stops moving.
            self.failure = Some(Error::Ragged {
                expected: self.size,
                found: (frame.width, frame.height),
                file: self.files[index].display().to_string(),
            });
            return None;
        }
        Some(Frame { time, ..frame })
    }

    fn invalidate(&mut self) {
        self.showing = None;
    }

    fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
}

/// Reads and decodes one image file.
fn decode(path: &Path) -> Result<Frame, Error> {
    let bytes =
        std::fs::read(path).map_err(|e| Error::Unreadable(format!("{}: {e}", path.display())))?;
    let is_jpeg = path.extension().is_some_and(|e| {
        let e = e.to_ascii_lowercase();
        e == "jpg" || e == "jpeg"
    });

    let image = if is_jpeg {
        stage_image::jpeg::decode(&bytes)
            .map_err(|e| Error::Undecodable(format!("{}: {e}", path.display())))?
    } else {
        stage_image::png::decode(&bytes)
            .map_err(|e| Error::Undecodable(format!("{}: {e}", path.display())))?
    };

    // Not said to be opaque even when it is: a PNG may carry alpha, and the
    // pixels are premultiplied into a copy on the way to a texture, as any
    // figure's are.
    Ok(Frame {
        width: image.width,
        height: image.height,
        rgba: std::sync::Arc::new(image.pixels),
        opaque: false,
        time: Duration::ZERO,
    })
}

/// A video whose frames are computed rather than read.
///
/// So that everything above this crate — the scene node, the player, the
/// runtime's clock — can be tested with no media file, no platform decoder and
/// no fixture to keep in the repository.
pub struct Generated {
    size: (u32, u32),
    interval: Duration,
    count: usize,
    paint: Box<dyn Fn(usize, u32, u32) -> [u8; 4] + Send>,
    showing: Option<usize>,
}

impl Generated {
    /// A sequence of `count` frames, `width` by `height`, at `fps`.
    ///
    /// `paint` is given the frame number and a pixel's coordinates and returns
    /// its colour.
    ///
    /// The rate is checked exactly as [`Frames::open`] checks it. A fixture
    /// that quietly rounded a bad rate into a good one would be a fixture that
    /// cannot be used to test what happens to a bad one, which is most of what
    /// this type is for.
    pub fn new(
        width: u32,
        height: u32,
        count: usize,
        fps: f64,
        paint: impl Fn(usize, u32, u32) -> [u8; 4] + Send + 'static,
    ) -> Result<Self, Error> {
        Ok(Self {
            size: (width, height),
            interval: interval_for(fps)?,
            count: count.max(1),
            paint: Box::new(paint),
            showing: None,
        })
    }

    /// A sequence that cycles through solid colours, one per frame.
    ///
    /// The simplest thing that makes "which frame is showing" visible in a
    /// rendered image.
    pub fn solid(width: u32, height: u32, colours: Vec<[u8; 4]>, fps: f64) -> Result<Self, Error> {
        let count = colours.len().max(1);
        Self::new(width, height, count, fps, move |frame, _, _| {
            colours.get(frame % colours.len().max(1)).copied().unwrap_or([0, 0, 0, 255])
        })
    }
}

impl Decoder for Generated {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn duration(&self) -> Duration {
        // As for `Frames`: neither factor is chosen here, and `Duration * u32`
        // panics rather than saturating.
        let frames = u32::try_from(self.count).unwrap_or(u32::MAX);
        self.interval.checked_mul(frames).unwrap_or(Duration::MAX)
    }

    fn frame_interval(&self) -> Option<Duration> {
        Some(self.interval)
    }

    fn frame_at(&mut self, time: Duration) -> Option<Frame> {
        let per = self.interval.as_secs_f64();
        let index = if per > 0.0 {
            ((time.as_secs_f64() / per).floor().max(0.0) as usize).min(self.count - 1)
        } else {
            0
        };
        if self.showing == Some(index) {
            return None;
        }
        self.showing = Some(index);

        let (width, height) = self.size;
        // Widened before it is multiplied, not after. `width * height * 4` in
        // `u32` overflows at a little over a thousand by a thousand pixels and
        // reserves a small number, so the `Vec` then grows by doubling all the
        // way up — which is a fixture that gets slower the bigger the frame,
        // for a reason nobody would look for. On a 32-bit target it would be a
        // wrong answer rather than a slow one.
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&(self.paint)(index, x, y));
            }
        }
        Some(Frame { width, height, rgba: std::sync::Arc::new(rgba), opaque: false, time })
    }

    fn invalidate(&mut self) {
        self.showing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generated() -> Generated {
        Generated::solid(2, 2, vec![[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]], 10.0)
            .expect("ten a second is a rate")
    }

    /// An empty directory nothing else is using.
    ///
    /// The process id and a counter, because a fixed name is shared between
    /// two `cargo test` runs at once — one in an editor, one in a terminal —
    /// and the first thing each of them does is delete the other's frames.
    /// That fails rarely and confusingly, which is the worst kind of test.
    fn scratch(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("stage-video-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        dir
    }

    /// Writes a `width` by `height` frame of one colour.
    fn write_frame(dir: &Path, name: &str, width: u32, height: u32, colour: [u8; 4]) {
        let pixels: Vec<u8> = colour.repeat((width * height) as usize);
        let png = stage_image::png::encode_rgba8(width, height, &pixels).expect("encode");
        std::fs::write(dir.join(name), png).expect("write");
    }

    #[test]
    fn a_frame_is_produced_for_the_time_it_belongs_to() {
        let mut video = generated();
        let first = video.frame_at(Duration::ZERO).expect("a frame");
        assert_eq!(first.rgba[..4], [255, 0, 0, 255]);

        let second = video.frame_at(Duration::from_millis(150)).expect("a frame");
        assert_eq!(second.rgba[..4], [0, 255, 0, 255]);
    }

    #[test]
    fn asking_twice_within_one_frame_costs_nothing() {
        // A ten-frames-a-second animation shown at sixty must upload ten
        // textures a second, not sixty.
        let mut video = generated();
        assert!(video.frame_at(Duration::from_millis(10)).is_some());
        assert!(video.frame_at(Duration::from_millis(20)).is_none());
        assert!(video.frame_at(Duration::from_millis(99)).is_none());
        assert!(video.frame_at(Duration::from_millis(100)).is_some(), "the next frame");
    }

    #[test]
    fn seeking_back_to_the_same_frame_still_gives_the_pixels() {
        // A scene rebuilt from scratch has nothing in its texture, so a seek
        // that lands on the frame already showing still has to produce one.
        let mut video = generated();
        video.frame_at(Duration::ZERO).expect("a frame");
        assert!(video.frame_at(Duration::ZERO).is_none());
        video.invalidate();
        assert!(video.frame_at(Duration::ZERO).is_some());
    }

    #[test]
    fn a_time_past_the_end_holds_the_last_frame() {
        // What a player does about the end is the player's business; a decoder
        // asked for an impossible time should answer rather than fail.
        let mut video = generated();
        let last = video.frame_at(Duration::from_secs(10)).expect("a frame");
        assert_eq!(last.rgba[..4], [0, 0, 255, 255], "the third and last");
    }

    #[test]
    fn the_duration_is_the_frames_times_their_interval() {
        assert_eq!(generated().duration(), Duration::from_millis(300));
    }

    #[test]
    fn a_directory_with_no_images_says_so() {
        // §34, and the mistake a presenter actually makes: pointing at the
        // parent directory rather than the frames.
        let dir = scratch("empty");
        std::fs::write(dir.join("notes.txt"), "not a frame").expect("a file");

        let Err(error) = Frames::open(&dir, 10.0) else { panic!("expected a diagnosis") };
        assert!(matches!(error, Error::NoFrames(_)), "{error:?}");
        assert!(error.to_string().contains("directory of numbered"), "{error}");
    }

    #[test]
    fn frames_are_taken_in_sorted_order() {
        let dir = scratch("order");
        for (index, colour) in
            [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]].into_iter().enumerate()
        {
            write_frame(&dir, &format!("frame-{index:03}.png"), 2, 2, colour);
        }

        let mut video = Frames::open(&dir, 10.0).expect("opens");
        assert_eq!(video.len(), 3);
        assert_eq!(video.size(), (2, 2));
        assert_eq!(video.frame_at(Duration::ZERO).expect("a frame").rgba[..4], [255, 0, 0, 255]);
        assert_eq!(
            video.frame_at(Duration::from_millis(250)).expect("a frame").rgba[..4],
            [0, 0, 255, 255]
        );
    }

    #[test]
    fn unpadded_numbers_are_ordered_by_their_value_and_not_by_their_text() {
        // What a simulation writes, and what sorting by name did with it:
        // 1, 10, 11, 2, 3 … — an animation that plays its tenth frame second
        // and says nothing about it. Padding fixes it and nobody remembers to.
        let dir = scratch("natural");
        let colours = [
            [10u8, 0, 0, 255],
            [20, 0, 0, 255],
            [30, 0, 0, 255],
            [40, 0, 0, 255],
            [50, 0, 0, 255],
            [60, 0, 0, 255],
            [70, 0, 0, 255],
            [80, 0, 0, 255],
            [90, 0, 0, 255],
            [100, 0, 0, 255],
            [110, 0, 0, 255],
        ];
        for (index, colour) in colours.into_iter().enumerate() {
            write_frame(&dir, &format!("frame-{}.png", index + 1), 2, 2, colour);
        }

        let mut video = Frames::open(&dir, 10.0).expect("opens");
        assert_eq!(video.len(), 11);
        for (index, colour) in colours.into_iter().enumerate() {
            // Asked for in the *middle* of each frame's hundred milliseconds.
            // On the boundary, `0.3 / 0.1` is 2.9999999999999996 in binary
            // floating point and the answer is the frame before — which is a
            // sharpness in `index_at` rather than in the ordering, and not what
            // this test is about.
            let at = Duration::from_millis(100 * index as u64 + 50);
            let frame = video.frame_at(at).unwrap_or_else(|| panic!("frame {index}"));
            assert_eq!(frame.rgba[..4], colour, "frame {index}");
        }
    }

    #[test]
    fn a_directory_with_one_unnumbered_file_falls_back_to_the_name() {
        // There is no numbering to honour, so there is nothing to be clever
        // about — and a stray file should be an obvious mistake rather than a
        // silently reordered animation.
        let dir = scratch("mixed");
        write_frame(&dir, "poster.png", 2, 2, [255, 0, 0, 255]);
        write_frame(&dir, "frame-2.png", 2, 2, [0, 255, 0, 255]);
        write_frame(&dir, "frame-10.png", 2, 2, [0, 0, 255, 255]);

        let mut video = Frames::open(&dir, 10.0).expect("opens");
        assert_eq!(video.len(), 3);
        // By name: frame-10, frame-2, poster.
        assert_eq!(video.frame_at(Duration::ZERO).expect("a frame").rgba[..4], [0, 0, 255, 255]);
        assert_eq!(
            video.frame_at(Duration::from_millis(100)).expect("a frame").rgba[..4],
            [0, 255, 0, 255]
        );
        assert_eq!(
            video.frame_at(Duration::from_millis(200)).expect("a frame").rgba[..4],
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn a_rate_that_is_not_a_rate_is_refused_rather_than_divided_by() {
        // `Duration::from_secs_f64(1.0 / 1e-20)` panics, and it panics from
        // inside a decoder while a deck is being opened — which is the one
        // thing §34 says must not happen for a mistake in a deck. Zero used to
        // mean "an hour a frame", silently, which is not what anybody who typed
        // it meant either.
        let dir = scratch("rate");
        write_frame(&dir, "frame-000.png", 2, 2, [255, 0, 0, 255]);

        for bad in [0.0, -10.0, f64::NAN, f64::INFINITY, 1e-20, 1e12] {
            let Err(error) = Frames::open(&dir, bad) else {
                panic!("expected a diagnosis for {bad}")
            };
            assert!(matches!(error, Error::BadRate { .. }), "{bad}: {error:?}");
            assert!(error.to_string().contains("frames a second"), "{error}");

            let generated = Generated::solid(2, 2, vec![[0, 0, 0, 255]], bad);
            assert!(matches!(generated, Err(Error::BadRate { .. })), "{bad}");
        }

        // And the edges are in, so a legitimately slow sequence still opens.
        assert!(Frames::open(&dir, SLOWEST_FPS).is_ok());
        assert!(Frames::open(&dir, FASTEST_FPS).is_ok());
    }

    #[test]
    fn a_very_slow_sequence_has_a_duration_rather_than_a_panic() {
        // `Duration * u32` panics on overflow, and the slowest rate this
        // permits is a thousand seconds a frame — so a directory with enough
        // files in it overflows a `Duration` on a method nothing expects to
        // fail. Saturating is the right answer for the same reason a seek is
        // clamped.
        let dir = scratch("slow");
        write_frame(&dir, "frame-000.png", 2, 2, [255, 0, 0, 255]);
        let video = Frames::open(&dir, SLOWEST_FPS).expect("opens");
        assert_eq!(video.duration(), Duration::from_secs(1000));

        // A thousand seconds a frame and more frames than a `u32` can count:
        // the count saturates, the multiplication is checked, and what comes
        // out is a very long time rather than a panic in a method nobody
        // expects to fail.
        let generated = Generated::new(1, 1, usize::MAX, SLOWEST_FPS, |_, _, _| [0, 0, 0, 255])
            .expect("a rate");
        assert_eq!(generated.duration(), Duration::from_secs(1000 * u64::from(u32::MAX)));
    }

    #[test]
    fn reading_ahead_does_not_change_which_frame_comes_out() {
        // The property §59's byte-identical recording rests on. A frame decoded
        // by a worker and a frame decoded here must be the same frame, and
        // which of the two happened must not depend on how fast the machine
        // was — so by default `frame_at` waits for a decode that is already
        // running rather than showing something else.
        let dir = scratch("ahead");
        let colours = [[10u8, 0, 0, 255], [20, 0, 0, 255], [30, 0, 0, 255], [40, 0, 0, 255]];
        for (index, colour) in colours.into_iter().enumerate() {
            write_frame(&dir, &format!("frame-{index:03}.png"), 2, 2, colour);
        }

        // Twice over, with a pause in one of them so that the worker is
        // certainly finished and certainly not, and the same frames either way.
        for rest in [Duration::ZERO, Duration::from_millis(30)] {
            let mut video = Frames::open(&dir, 10.0).expect("opens");
            let mut seen = Vec::new();
            for index in 0..colours.len() {
                std::thread::sleep(rest);
                let at = Duration::from_millis(100 * index as u64 + 50);
                seen.push(video.frame_at(at).expect("a frame").rgba[..4].to_vec());
            }
            assert_eq!(
                seen,
                colours.iter().map(|c| c.to_vec()).collect::<Vec<_>>(),
                "with {rest:?} between frames"
            );
        }
    }

    #[test]
    fn holding_when_behind_shows_the_last_picture_and_then_catches_up() {
        // The other trade, for a presentation rather than a recording: a frame
        // that is not decoded yet is not waited for. What a room sees is the
        // previous picture held a moment longer, which is invisible; what it
        // would otherwise see is a frame loop stalling on a file read.
        let dir = scratch("hold");
        for (index, colour) in [[10u8, 0, 0, 255], [20, 0, 0, 255]].into_iter().enumerate() {
            write_frame(&dir, &format!("frame-{index:03}.png"), 2, 2, colour);
        }

        let mut video = Frames::open(&dir, 10.0).expect("opens").hold_when_behind();
        // The first frame was decoded when the sequence was opened, so it is
        // there immediately whatever the worker is doing.
        assert_eq!(video.frame_at(Duration::ZERO).expect("a frame").rgba[..4], [10, 0, 0, 255]);

        // The second arrives when it arrives, and it does arrive. Bounded, so
        // a sequence that never catches up fails rather than hangs.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut got = None;
        while std::time::Instant::now() < deadline {
            if let Some(frame) = video.frame_at(Duration::from_millis(100)) {
                got = Some(frame);
                break;
            }
        }
        assert_eq!(got.expect("it caught up").rgba[..4], [20, 0, 0, 255]);
    }

    #[test]
    fn a_frame_that_will_not_decode_is_reported_and_not_read_again() {
        // Both halves of one bug. The failure was silent, and — because the
        // frame was only recorded as showing *after* a successful decode — the
        // broken file was read again on every frame for as long as the slide
        // was up, which is the opposite of what this is meant to cost.
        let dir = scratch("undecodable");
        write_frame(&dir, "frame-000.png", 2, 2, [255, 0, 0, 255]);
        std::fs::write(dir.join("frame-001.png"), b"\x89PNG\r\n\x1a\n and then rubbish")
            .expect("write");

        let mut video = Frames::open(&dir, 10.0).expect("the first frame is fine");
        assert!(video.frame_at(Duration::ZERO).is_some());
        assert!(video.frame_at(Duration::from_millis(100)).is_none(), "the bad frame is skipped");
        let failure = video.failure().expect("a diagnosis rather than silence");
        assert!(matches!(failure, Error::Undecodable(_)), "{failure:?}");
        assert!(failure.to_string().contains("frame-001"), "{failure}");

        // Repairing the file behind its back is how "it was not read again" is
        // asserted: a retry would find a perfectly good frame here.
        write_frame(&dir, "frame-001.png", 2, 2, [0, 255, 0, 255]);
        assert!(
            video.frame_at(Duration::from_millis(100)).is_none(),
            "the failure was remembered, not retried"
        );
    }

    #[test]
    fn a_frame_of_the_wrong_size_names_the_file_that_is_ragged() {
        // A sequence re-exported with a different crop halfway through. Drawing
        // it would stretch or tear; drawing nothing and saying nothing left a
        // presenter with a video that had inexplicably stopped moving.
        let dir = scratch("ragged");
        write_frame(&dir, "frame-000.png", 4, 2, [255, 0, 0, 255]);
        write_frame(&dir, "frame-001.png", 3, 3, [0, 255, 0, 255]);

        let mut video = Frames::open(&dir, 10.0).expect("opens");
        assert!(video.frame_at(Duration::ZERO).is_some());
        assert!(video.frame_at(Duration::from_millis(100)).is_none());

        let failure = video.failure().expect("a diagnosis");
        let Error::Ragged { expected, found, file } = failure else {
            panic!("expected a ragged sequence: {failure:?}")
        };
        assert_eq!(*expected, (4, 2));
        assert_eq!(*found, (3, 3));
        assert!(file.contains("frame-001"), "{file}");
    }
}
