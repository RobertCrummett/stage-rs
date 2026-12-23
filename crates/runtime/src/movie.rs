//! A compressed video file, offered as the decoder `stage-video` asks for.
//!
//! `stage-video` says *when* a picture is shown, and reads its pictures through
//! a trait so that it never has to know what decodes them. `stage-platform`
//! knows *how* the operating system decodes a file, and depends on nothing.
//! Neither depends on the other, and this is where they meet — the same
//! arrangement, and for the same reasons, as [`crate::supervise`] joining a
//! process group to `stage-live` (which has the argument at length) and
//! [`crate::backends`] joining a renderer trait to two rasterizers.
//!
//! ADR-0009 drew this seam before anything was on either side of it: "the
//! decoder is a frame source behind an interface, nothing more". What it buys
//! is that nothing above `stage-video` knows a codec exists, and that a second
//! platform is one more type here that implements [`Source`].

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use stage_platform::media::{self, Reader};
use stage_video::{Error, Frame, Opened, Source, Stream};

/// The platform's reader, as a source of frames.
///
/// Built on the thread that will use it and never moved: [`Stream::open`] runs
/// its argument on the worker it starts, which is what a reader tied to its
/// thread needs (`stage_platform::media` says why it is).
struct File {
    reader: Reader,
    pictures: Pictures,
}

impl File {
    fn new(reader: Reader) -> Self {
        Self { reader, pictures: Pictures::default() }
    }
}

/// Every picture's pixels a source has handed out and not yet let go of.
///
/// A picture is shared -- the stream keeps it, the texture cache draws from
/// it, the GPU's thread holds a snapshot -- and when all of them are done with
/// it, the one reference left is this one. Then it is storage the next picture
/// can be written over (`Reader::read_into`), rather than 33 MB a 4K picture
/// had to find new, fault in page by page, and give back from whichever
/// thread let go of it last: often the one drawing.
#[derive(Default)]
struct Pictures(Vec<Arc<Vec<u8>>>);

/// How many pictures' storage is kept when nothing holds it: enough for the
/// next read, and one to spare, without keeping a film's worth.
const SPARE_PICTURES: usize = 2;

impl Pictures {
    /// The storage of a picture nobody else holds, to write the next over; an
    /// empty one when every picture is still in use.
    fn spare(&mut self) -> Vec<u8> {
        // Nothing else holds a picture whose only reference is here, so
        // nothing can take another while this looks.
        match self.0.iter().position(|picture| Arc::strong_count(picture) == 1) {
            Some(at) => Arc::try_unwrap(self.0.swap_remove(at)).unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// Remembers a picture handed out, and gives back storage beyond what is
    /// worth keeping.
    fn hand_out(&mut self, picture: &Arc<Vec<u8>>) {
        self.0.push(Arc::clone(picture));
        let mut idle = 0;
        self.0.retain(|picture| {
            if Arc::strong_count(picture) > 1 {
                return true;
            }
            idle += 1;
            idle <= SPARE_PICTURES
        });
    }
}

impl File {
    /// A picture the reader made, as a frame, its storage remembered so that
    /// it can be written over once nobody holds it.
    fn frame(&mut self, picture: media::Picture) -> Frame {
        let rgba = Arc::new(picture.rgba);
        self.pictures.hand_out(&rgba);
        Frame {
            width: picture.width,
            height: picture.height,
            rgba,
            // Every reader writes its alpha as 255: Windows' from a decoder's
            // NV12 or the system's RGB32, a Mac's from NV12.
            opaque: true,
            time: picture.time,
        }
    }
}

impl Source for File {
    fn read(&mut self) -> Result<Option<Frame>, Error> {
        let storage = self.pictures.spare();
        match self.reader.read_into(storage) {
            Ok(Some(picture)) => Ok(Some(self.frame(picture))),
            Ok(None) => Ok(None),
            Err(error) => Err(Error::Undecodable(error.to_string())),
        }
    }

    fn seek(&mut self, to: Duration) -> Result<(), Error> {
        self.reader.seek(to).map_err(|error| Error::Undecodable(error.to_string()))
    }

    fn read_wanted(&mut self, wanted: &dyn Fn(Duration) -> bool) -> Result<Option<Frame>, Error> {
        let storage = self.pictures.spare();
        match self.reader.read_wanted(storage, wanted) {
            Ok(Some(picture)) => Ok(Some(self.frame(picture))),
            Ok(None) => Ok(None),
            Err(error) => Err(Error::Undecodable(error.to_string())),
        }
    }
}

/// What the platform said, as the video crate's error.
///
/// One variant for all of it, deliberately: whether the file is missing, is
/// not a video, needs a codec this machine lacks or met a machine with no
/// decoder at all, what a deck author needs is the sentence, and the platform
/// error already is one (§34).
fn refused(error: &media::Error) -> Error {
    Error::Unsupported(error.to_string())
}

/// Opens a compressed video file — an `.mp4`, or whatever else this machine
/// can decode.
///
/// The file is opened on a thread of its own and stays there; what comes back
/// is ready to be given to a `Player`.
pub fn open(path: &Path) -> Result<Stream, Error> {
    let path = path.to_path_buf();
    Stream::open(move || {
        let reader = Reader::open(&path).map_err(|error| refused(&error))?;
        Ok(Opened {
            size: reader.size(),
            duration: reader.duration(),
            // A rate that is not one -- zero, infinite, absurd -- is no rate.
            interval: reader
                .frame_rate()
                .filter(|rate| rate.is_finite() && (0.001..=10_000.0).contains(rate))
                .map(|rate| Duration::from_secs_f64(1.0 / rate)),
            source: Box::new(File::new(reader)),
        })
    })
}

/// A compressed video's size in pixels, without keeping it open.
///
/// For layout, which places a video by its aspect ratio before anything plays.
pub fn size(path: &Path) -> Result<(u32, u32), Error> {
    Reader::open(path).map(|reader| reader.size()).map_err(|error| refused(&error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_video::{Decoder, Playback, Player};
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::Instant;

    #[test]
    fn a_picture_nobody_holds_is_written_over_and_one_still_held_never_is() {
        let mut pictures = Pictures::default();
        assert!(pictures.spare().is_empty(), "nothing handed out yet: new storage");
        let held: Vec<Arc<Vec<u8>>> = (0..4u8).map(|n| Arc::new(vec![n; 16])).collect();
        for picture in &held {
            pictures.hand_out(picture);
        }
        assert!(pictures.spare().is_empty(), "every picture is still being looked at");

        // The stream and the texture let go of the second.
        let second = held[1].as_ptr();
        let mut held = held;
        drop(held.remove(1));
        let spare = pictures.spare();
        assert_eq!(spare.as_ptr(), second, "its storage, not new storage");
        assert_eq!(spare, vec![1u8; 16]);
        assert!(pictures.spare().is_empty(), "and it is handed out once");

        // When everything else is let go of, two are kept and the rest given
        // back.
        drop(held);
        let newest = Arc::new(vec![9u8; 16]);
        pictures.hand_out(&newest);
        assert_eq!(pictures.0.len(), 1 + SPARE_PICTURES, "the one in use and two idle ones");
    }

    #[test]
    fn a_file_that_is_not_a_video_is_a_sentence_and_not_a_presentation_that_will_not_start() {
        // This source file is as good a non-video as any, and is certainly
        // there. On a machine with no Media Foundation the sentence is a
        // different one, and it is still a sentence.
        let not_a_video = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("movie.rs");
        let refused = match open(&not_a_video) {
            Ok(_) => panic!("a Rust source file was opened as a video"),
            Err(error) => error,
        };
        assert!(matches!(refused, Error::Unsupported(_)), "{refused:?}");
        let said = refused.to_string();
        assert!(said.starts_with("this video cannot be decoded here: "), "{said}");
        assert!(size(&not_a_video).is_err());
    }

    /// The file, with each picture's own time written into its first pixels,
    /// and what reading it cost, so a probe can tell which picture is showing
    /// and whether the decoder kept up.
    struct Marked {
        file: File,
        tally: Arc<Tally>,
    }

    #[derive(Default)]
    struct Tally {
        seeks: AtomicUsize,
        reads: AtomicUsize,
        /// Microseconds spent in reads.
        reading: AtomicU64,
    }

    impl Source for Marked {
        fn read(&mut self) -> Result<Option<Frame>, Error> {
            let began = Instant::now();
            let mut frame = self.file.read()?;
            let spent = u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX);
            self.tally.reads.fetch_add(1, Ordering::Relaxed);
            self.tally.reading.fetch_add(spent, Ordering::Relaxed);
            if let Some(frame) = &mut frame {
                let stamp = u64::try_from(frame.time.as_nanos()).unwrap_or(u64::MAX);
                std::sync::Arc::make_mut(&mut frame.rgba)[..8]
                    .copy_from_slice(&stamp.to_le_bytes());
            }
            Ok(frame)
        }

        fn seek(&mut self, to: Duration) -> Result<(), Error> {
            self.tally.seeks.fetch_add(1, Ordering::Relaxed);
            self.file.seek(to)
        }

        fn read_wanted(
            &mut self,
            wanted: &dyn Fn(Duration) -> bool,
        ) -> Result<Option<Frame>, Error> {
            let began = Instant::now();
            let mut frame = self.file.read_wanted(wanted)?;
            let spent = u64::try_from(began.elapsed().as_micros()).unwrap_or(u64::MAX);
            self.tally.reads.fetch_add(1, Ordering::Relaxed);
            self.tally.reading.fetch_add(spent, Ordering::Relaxed);
            if let Some(frame) = &mut frame {
                let stamp = u64::try_from(frame.time.as_nanos()).unwrap_or(u64::MAX);
                std::sync::Arc::make_mut(&mut frame.rgba)[..8]
                    .copy_from_slice(&stamp.to_le_bytes());
            }
            Ok(frame)
        }
    }

    /// A probe, not a test: `STAGE_VIDEO=<file> cargo test --release -p
    /// stage-runtime played_at_speed -- --ignored --nocapture` plays a real
    /// file the way a talk does -- holding when behind, one call a 60 Hz
    /// frame, in real time -- at each speed `+` reaches, and says how far the
    /// picture showing fell behind the clock, how it moved, how often it was
    /// sought, and how busy the decoder was. `BEAT=<n>` steps it on a beat of
    /// n refreshes instead (`crate::pace`), the decoder told where the beat
    /// lands, as the frame loop does with a film on one.
    #[test]
    #[ignore = "reads the file named by STAGE_VIDEO"]
    fn played_at_speed() {
        let path =
            PathBuf::from(std::env::var("STAGE_VIDEO").expect("set STAGE_VIDEO to a video file"));
        let refresh = Duration::from_secs_f64(1.0 / 60.0);
        for speed in [1.0, 2.0, 4.0, 8.0] {
            let tally = Arc::new(Tally::default());
            let (counted, at) = (Arc::clone(&tally), path.clone());
            let stream = Stream::open(move || {
                let reader = Reader::open(&at).map_err(|error| refused(&error))?;
                Ok(Opened {
                    size: reader.size(),
                    duration: reader.duration(),
                    interval: reader.frame_rate().map(|rate| Duration::from_secs_f64(1.0 / rate)),
                    source: Box::new(Marked { file: File::new(reader), tally: counted }),
                })
            })
            .expect("the file opens")
            .hold_when_behind();
            let rate =
                stream.frame_interval().map_or(30.0, |interval| 1.0 / interval.as_secs_f64());
            let duration = stream.duration();
            let mut player = Player::new(Box::new(stream), Playback::AUTOPLAY).at_speed(speed);
            let beat = std::env::var("BEAT").ok().and_then(|n| n.parse::<u32>().ok());

            // The first picture, waited for, as arriving at a slide does.
            let deadline = Instant::now() + Duration::from_secs(5);
            let origin = loop {
                if let Some(frame) = player.current() {
                    break stamp(&frame);
                }
                assert!(Instant::now() < deadline, "no first picture");
                std::thread::yield_now();
            };
            let index = |frame: &Frame| {
                (stamp(frame).saturating_sub(origin) as f64 * 1e-9 * rate).round() as i64
            };

            let (mut shown, mut lags, mut steps) = (0i64, Vec::new(), BTreeMap::new());
            let wall = (duration.as_secs_f64() / speed).min(12.0) - 0.5;
            let began = Instant::now();
            let (mut last, mut tick) = (began, began);
            while began.elapsed().as_secs_f64() < wall {
                tick += refresh * beat.unwrap_or(1);
                while Instant::now() < tick {
                    std::thread::sleep(Duration::from_micros(500));
                }
                let now = Instant::now();
                let delta = match beat {
                    Some(n) => {
                        let step = refresh * n;
                        player.keep_to(Some(step));
                        step
                    }
                    None => now - last,
                };
                if let Some(frame) = player.advance(delta) {
                    let picture = index(&frame);
                    *steps.entry(picture - shown).or_insert(0usize) += 1;
                    shown = picture;
                }
                last = now;
                lags.push((player.at().as_secs_f64() * rate).floor() as i64 - shown);
            }
            let wall = began.elapsed().as_secs_f64();
            let reads = tally.reads.load(Ordering::Relaxed);
            let reading = tally.reading.load(Ordering::Relaxed) as f64 / 1e6;
            println!(
                "{speed}x: behind the clock by {:.1} pictures on average and {} at worst; sought {}                  times; steps between pictures shown {steps:?}; {reads} read at {:.1} ms each, the                  decoder busy {:.0}% of the time",
                lags.iter().sum::<i64>() as f64 / lags.len().max(1) as f64,
                lags.iter().copied().max().unwrap_or(0),
                tally.seeks.load(Ordering::Relaxed),
                reading * 1e3 / reads.max(1) as f64,
                reading / wall * 100.0,
            );
        }

        fn stamp(frame: &Frame) -> u64 {
            u64::from_le_bytes(frame.rgba[..8].try_into().expect("eight bytes"))
        }
    }
}
