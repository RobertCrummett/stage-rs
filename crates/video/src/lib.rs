//! Video: frames, and where they come from.
//!
//! §26 wants a video to be an ordinary object in a scene — one that can sit in
//! any rectangle, alongside anything else, under the camera — rather than a
//! full-screen mode the runtime switches into. So this crate owns the part that
//! is about *presentation*: what a frame is, when it should be shown, and what
//! play, pause, seek and loop mean. It owns no codec.
//!
//! ```text
//!     decoder  ─►  frame  ─►  texture  ─►  scene node
//! ```
//!
//! ADR-0009 sets the line. A codec is not presentation logic, H.264 is patent
//! encumbered, and an operating system already has a licensed hardware decoder;
//! §1 permits OS APIs and forbids depending on somebody else's *presentation*
//! architecture. So [`Decoder`] is a trait, and what implements it is a detail.
//!
//! # What is here now
//!
//! - [`Frames`], an image sequence, which needs no codec at all and is what a
//!   scientific animation usually is to begin with: a directory of PNGs from a
//!   simulation.
//! - [`Generated`], which makes its own frames, so everything above this can be
//!   tested with no media file and no platform.
//! - [`Stream`], for a video that can only be read forwards and sought — a
//!   compressed file. What decodes it is a [`Source`], which this crate does
//!   not know: on Windows the runtime hands it Media Foundation, reached
//!   through `stage-platform`. An `.mp4` is the case this exists for.
//!
//! Design: `docs/design/adr-0009-video.md`

#![forbid(unsafe_code)]

mod frames;
mod player;
mod stream;

use std::time::Duration;

pub use frames::{Frames, Generated};
pub use player::{Playback, Player};
pub use stream::{Opened, Source, Stream};

/// One decoded frame.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Frame {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// `width * height * 4` bytes of straight 8-bit RGBA.
    ///
    /// Shared, because a frame is handed on more than once: a decoder keeps
    /// the picture showing, to give it again when asked, and gives it to the
    /// player too. At 3840 x 2160 a copy of it was 33 MB, made on the thread
    /// that draws, for every picture of a film.
    pub rgba: std::sync::Arc<Vec<u8>>,
    /// Whether every alpha in `rgba` is 255, as the decoder knows by how it
    /// made the picture rather than by looking.
    ///
    /// A film's pictures are: the operating system's decoder hands over colour
    /// with no transparency in it. A directory of PNGs may not be, and says
    /// false. What it buys is that an opaque picture can be drawn from the
    /// very buffer it was decoded into -- premultiplying it changes nothing --
    /// where any other must be premultiplied into a copy first
    /// (`stage_render::cache::TextureCache::insert_shared_rgba8`).
    pub opaque: bool,
    /// When in the video this frame belongs.
    pub time: Duration,
}

/// Where frames come from.
///
/// Deliberately small. Everything about *when* a frame is shown belongs to
/// [`Player`], so an implementation only has to answer "what is showing at this
/// time", and the same player drives a file, a generator, or a hardware
/// decoder.
pub trait Decoder {
    /// The frame size, in pixels.
    fn size(&self) -> (u32, u32);

    /// How long the whole thing lasts.
    fn duration(&self) -> Duration;

    /// The frame that should be showing at `time`.
    ///
    /// Returns `None` when it is the same frame as last time, so a caller
    /// showing a ten-frames-a-second animation at sixty frames a second uploads
    /// a texture ten times rather than sixty. That is the difference between a
    /// video costing nothing and costing a core.
    fn frame_at(&mut self, time: Duration) -> Option<Frame>;

    /// Forgets which frame was last returned, so the next call produces one.
    ///
    /// Called after a seek: the time may land on the frame that is already
    /// showing, and the caller still needs the pixels — a scene rebuilt from
    /// scratch has nothing in its texture.
    fn invalidate(&mut self);

    /// The most recent frame that could not be shown, if there was one.
    ///
    /// [`Self::frame_at`] answers "is there a new frame", and `None` from it
    /// means "nothing has changed" far more often than it means "something is
    /// wrong" — so a failure that is a *diagnostic* (§34) needs somewhere else
    /// to go. A decoder that cannot fail says nothing here, which is why this
    /// has a default.
    fn failure(&self) -> Option<&Error> {
        None
    }

    /// How long one frame is shown for, when the video has a steady rate.
    ///
    /// What "one frame on" means, which is a question only the thing that
    /// knows where the frames are can answer: a directory of frames knows its
    /// rate because the deck gave it one, and a file knows because it says. A
    /// decoder that cannot tell answers `None`, and [`Player::step`] then
    /// moves by a thirtieth of a second, which is a frame of most things.
    fn frame_interval(&self) -> Option<Duration> {
        None
    }

    /// When the picture on screen belongs, on [`Self::frame_at`]'s clock, if
    /// the decoder can say.
    ///
    /// For a decoder that always has the picture asked for, that is the time
    /// last asked for, and the default says nothing. A file held while a late
    /// picture decodes ([`Stream::hold_when_behind`]) can be showing one from
    /// well before the clock -- and where the picture is, is where the
    /// presenter sees the film, and where a pause has to stop it.
    fn showing(&self) -> Option<Duration> {
        None
    }

    /// The film will be looked at every `step` of its own time from now on
    /// -- a beat kept to the display (`stage_runtime::pace`) -- or, `None`,
    /// at whatever times come.
    ///
    /// A hint, for a decoder that can use it: one that must decode every
    /// picture to reach any (a compressed file) need only make pictures of
    /// those the beat lands on. The answer to [`Self::frame_at`] is the
    /// picture due either way; the default ignores it.
    fn sample_every(&mut self, step: Option<Duration>) {
        let _ = step;
    }
}

/// What went wrong opening a video.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The path is not a directory, or holds no frames.
    NoFrames(String),
    /// A frame could not be read.
    Unreadable(String),
    /// A frame was read but could not be decoded.
    Undecodable(String),
    /// The frames are not all the same size.
    Ragged {
        /// What the first frame was.
        expected: (u32, u32),
        /// What this one is.
        found: (u32, u32),
        /// Which file.
        file: String,
    },
    /// The frame rate is not a rate.
    ///
    /// Kept as the text it was written as rather than as the number, so that
    /// this enum stays `Eq` — an `f64` in it would make comparing two errors a
    /// question about `NaN`, and `NaN` is one of the values being refused.
    BadRate {
        /// What was asked for.
        fps: String,
    },
    /// Nothing on this machine can decode this; the text says why.
    Unsupported(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFrames(path) => write!(
                f,
                "`{path}` holds no frames; a video is a directory of numbered \
                 PNG or JPEG files"
            ),
            Self::Unreadable(why) => write!(f, "could not read a frame: {why}"),
            Self::Undecodable(why) => write!(f, "could not decode a frame: {why}"),
            Self::Ragged { expected, found, file } => write!(
                f,
                "`{file}` is {}x{} but the first frame is {}x{}; every frame \
                 must be the same size",
                found.0, found.1, expected.0, expected.1
            ),
            Self::BadRate { fps } => write!(
                f,
                "`{fps}` is not a number of frames a second; it must be finite \
                 and between 0.001 and 10000. A rate of nothing is not a still \
                 image — say how long the one frame should last instead"
            ),
            Self::Unsupported(why) => write!(f, "this video cannot be decoded here: {why}"),
        }
    }
}

impl std::error::Error for Error {}
