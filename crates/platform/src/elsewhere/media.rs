//! Compressed video, on a system with no reader written for it yet.
//!
//! Windows reads a film through Media Foundation; this is the same names and
//! signatures, and [`Reader::open`] refuses with a sentence that says what does
//! work: a directory of numbered frames, which `stage-video` decodes itself and
//! plays the same everywhere. `check` reports the refusal as it reports any
//! video that cannot be decoded, and the rest of the deck is unaffected.
//!
//! The colour conversion a reader here would need, NV12 to RGBA, is already
//! portable: `crate::yuv`.

use std::convert::Infallible;
use std::fmt::{self, Display};
use std::path::Path;
use std::time::Duration;

/// One decoded picture.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Picture {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// `width * height * 4` bytes of straight 8-bit RGBA, top row first.
    pub rgba: Vec<u8>,
    /// When in the video it belongs.
    pub time: Duration,
}

/// Why a compressed video could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// There is no decoder for compressed video on this system, in this build.
    Missing(&'static str),
    /// A call failed.
    Call(crate::Error),
    /// A picture arrived in a shape this cannot read.
    Layout(String),
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // "this machine has no", as on a Windows without Media
            // Foundation: the same fact, in the words the rest of the engine
            // and its tests already recognise.
            Self::Missing(what) => write!(
                f,
                "this machine has no {what} this build of stage can use, so it cannot decode \
                 compressed video here. A directory of numbered frames needs none, and plays \
                 the same everywhere"
            ),
            Self::Call(error) => write!(f, "{error}"),
            Self::Layout(why) => write!(f, "a decoded picture could not be read: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// A result from this module.
pub type Result<T> = std::result::Result<T, Error>;

/// A compressed video file, which cannot be opened here.
#[derive(Debug)]
pub struct Reader {
    never: Infallible,
}

impl Reader {
    /// Refuses, saying what would work instead.
    ///
    /// # Errors
    ///
    /// Always, here.
    pub fn open(_path: &Path) -> Result<Self> {
        Err(Error::Missing("video decoder"))
    }

    /// Unreachable: there is no reader.
    pub fn size(&self) -> (u32, u32) {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn duration(&self) -> Duration {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn frame_rate(&self) -> Option<f64> {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn read(&mut self) -> Result<Option<Picture>> {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn read_into(&mut self, _storage: Vec<u8>) -> Result<Option<Picture>> {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn read_wanted(
        &mut self,
        _storage: Vec<u8>,
        _wanted: &dyn Fn(Duration) -> bool,
    ) -> Result<Option<Picture>> {
        match self.never {}
    }

    /// Unreachable: there is no reader.
    pub fn seek(&mut self, _to: Duration) -> Result<()> {
        match self.never {}
    }
}
