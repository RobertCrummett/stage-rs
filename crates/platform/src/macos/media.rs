//! Compressed video on a Mac, decoded by the system (ADR-0009).
//!
//! The same four answers as Windows' `media.rs` -- how big, how long, the next
//! picture, start again from here -- from AVFoundation, by hand through the
//! Objective-C runtime (`super::objc`, ADR-0001), so a deck's `.mp4` plays on a
//! Mac as it does on Windows: decoded by the licensed decoder the system
//! already has, in hardware where there is one.
//!
//! ```text
//! file  ─►  AVAssetReader  ─►  CVPixelBuffer (NV12)  ─►  yuv  ─►  Picture (RGBA)
//! ```
//!
//! The decoder hands over NV12, its own pictures, and the colour is made here
//! on every core by `crate::yuv` -- the conversion Windows' reader uses, so a
//! film's colours are reached by the same arithmetic on both.
//!
//! # Seeking is starting again
//!
//! An `AVAssetReader` reads forwards from a time range fixed before it starts,
//! and cannot be moved. [`Reader::seek`] therefore replaces it with one whose
//! range begins at the time asked for. It hands over the picture showing at
//! that time first -- decoding from the key frame before it, out of sight --
//! which is the "at or before" that `stage-video` reads forward from.
//!
//! # It stays on the thread that opened it
//!
//! Raw object pointers keep [`Reader`] off other threads, as on Windows; the
//! stream that owns it opens it on its worker and keeps it there. Each call
//! makes its own autorelease pool, because a worker thread has none.
//!
//! # No sound, and no rotation
//!
//! Only the first video track is read. A track's preferred transform -- a
//! phone's portrait film -- is not applied; a figure rendered for a talk has
//! none.

use std::ffi::c_void;
use std::fmt::{self, Display};
use std::path::Path;
use std::time::Duration;

use crate::macos::objc::{self, Bool, CFTypeRef, Id, NIL, NO, NSSize, Pool, send};
use crate::yuv;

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
    /// Something the system needs is not here.
    Missing(&'static str),
    /// A call failed.
    Call(crate::Error),
    /// A picture arrived in a shape this cannot read.
    Layout(String),
    /// The system would not read the file, in its own words or ours.
    Refused(String),
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(what) => write!(
                f,
                "this machine has no {what}, so it cannot decode compressed video here. A \
                 directory of numbered frames needs none"
            ),
            Self::Call(error) => write!(f, "{error}"),
            Self::Layout(why) => write!(f, "a decoded picture could not be read: {why}"),
            Self::Refused(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

/// A result from this module.
pub type Result<T> = std::result::Result<T, Error>;

/// `CMTime`: a rational time, `value / timescale` seconds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

/// `CMTimeRange`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CMTimeRange {
    start: CMTime,
    duration: CMTime,
}

/// The pixel formats the decoder is asked for and may answer with: NV12 in
/// studio range (`'420v'`), and in full range (`'420f'`).
const NV12_STUDIO: u32 = u32::from_be_bytes(*b"420v");
const NV12_FULL: u32 = u32::from_be_bytes(*b"420f");
/// `kCVPixelBufferLock_ReadOnly`.
const READ_ONLY: u64 = 1;
/// `AVAssetReaderStatusFailed`.
const FAILED: isize = 3;

#[allow(missing_docs)]
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    pub static AVMediaTypeVideo: Id;
}

#[allow(missing_docs)]
#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    pub static kCMTimePositiveInfinity: CMTime;
    pub static kCMTimeZero: CMTime;
    pub fn CMTimeGetSeconds(time: CMTime) -> f64;
    pub fn CMTimeMakeWithSeconds(seconds: f64, timescale: i32) -> CMTime;
    pub fn CMSampleBufferGetPresentationTimeStamp(sample: CFTypeRef) -> CMTime;
    pub fn CMSampleBufferGetImageBuffer(sample: CFTypeRef) -> CFTypeRef;
}

#[allow(missing_docs)]
#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    pub static kCVPixelBufferPixelFormatTypeKey: CFTypeRef;
    pub static kCVImageBufferYCbCrMatrixKey: CFTypeRef;
    pub static kCVImageBufferYCbCrMatrix_ITU_R_709_2: CFTypeRef;
    pub static kCVImageBufferYCbCrMatrix_ITU_R_601_4: CFTypeRef;
    pub static kCVImageBufferYCbCrMatrix_ITU_R_2020: CFTypeRef;
    pub static kCVImageBufferYCbCrMatrix_SMPTE_240M_1995: CFTypeRef;
    pub fn CVPixelBufferLockBaseAddress(buffer: CFTypeRef, flags: u64) -> i32;
    pub fn CVPixelBufferUnlockBaseAddress(buffer: CFTypeRef, flags: u64) -> i32;
    pub fn CVPixelBufferGetPixelFormatType(buffer: CFTypeRef) -> u32;
    pub fn CVPixelBufferGetPlaneCount(buffer: CFTypeRef) -> usize;
    pub fn CVPixelBufferGetWidth(buffer: CFTypeRef) -> usize;
    pub fn CVPixelBufferGetHeight(buffer: CFTypeRef) -> usize;
    pub fn CVPixelBufferGetBaseAddressOfPlane(buffer: CFTypeRef, plane: usize) -> *const u8;
    pub fn CVPixelBufferGetBytesPerRowOfPlane(buffer: CFTypeRef, plane: usize) -> usize;
    pub fn CVPixelBufferGetHeightOfPlane(buffer: CFTypeRef, plane: usize) -> usize;
    pub fn CVBufferGetAttachment(buffer: CFTypeRef, key: CFTypeRef, mode: *mut u32) -> CFTypeRef;
}

#[allow(missing_docs)]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
}

/// Sends a message with no arguments that answers a struct too big for the
/// return registers -- a `CMTime` -- which on x86-64 needs the `_stret` path
/// (see `objc::send_rect`).
///
/// # Safety
///
/// `receiver` must answer `selector` with a `T` and take no arguments.
unsafe fn send_large<T: Default>(receiver: Id, selector: &[u8]) -> T {
    // SAFETY: as the caller promised; the cast is to the method's signature.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            let mut out = T::default();
            let function: unsafe extern "C" fn(*mut T, Id, objc::Sel) =
                std::mem::transmute(objc::objc_msgSend_stret as unsafe extern "C" fn());
            function(&raw mut out, receiver, objc::sel(selector));
            out
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            send!(T; receiver, selector)
        }
    }
}

/// A time as a duration, with anything before zero or not a time read as zero.
fn duration_of(time: CMTime) -> Duration {
    // SAFETY: a pure function of its argument.
    let seconds = unsafe { CMTimeGetSeconds(time) };
    if seconds.is_finite() && seconds > 0.0 {
        Duration::from_secs_f64(seconds)
    } else {
        Duration::ZERO
    }
}

/// An `NSError`'s sentence, or `fallback` when there is none.
///
/// # Safety
///
/// `error` must be an `NSError` or nil.
unsafe fn sentence(error: Id, fallback: &str) -> String {
    if error.is_null() {
        return fallback.to_string();
    }
    // SAFETY: an `NSError` answers `localizedDescription` with an `NSString`.
    unsafe { objc::rust_string(send!(Id; error, b"localizedDescription\0")) }
        .unwrap_or_else(|| fallback.to_string())
}

/// A compressed video file, read forwards one picture at a time.
pub struct Reader {
    asset: Id,
    track: Id,
    reader: Id,
    output: Id,
    size: (u32, u32),
    duration: Duration,
    rate: Option<f64>,
}

impl Reader {
    /// Opens a file and gets it ready to hand over RGBA pictures.
    ///
    /// # Errors
    ///
    /// When the file is not there, is not a video the system can read, or has
    /// no picture in it.
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(Error::Refused(format!("the file is not there: {}", path.display())));
        }
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let _pool = Pool::new();
        // SAFETY: documented AVFoundation and Foundation calls, each with the
        // types its selector takes. The asset and track arrive autoreleased
        // and are retained here (released in `Drop`); the path string is
        // released after the URL has copied it.
        let (asset, track, natural, duration, rate) = unsafe {
            let text = objc::ns_string(&absolute.to_string_lossy());
            let url = send!(Id; objc::class(b"NSURL\0"), b"fileURLWithPath:\0", text => Id);
            objc::release(text);
            let mut error: Id = NIL;
            let asset = send!(Id; objc::class(b"AVMutableMovie\0"), b"movieWithURL:options:error:\0",
                url => Id, NIL => Id, &raw mut error => *mut Id);
            if asset.is_null() {
                // The system's own words for this are seldom more than "the
                // operation could not be completed", so ours come first.
                let said = sentence(error, "no reason given");
                return Err(Error::Refused(format!(
                    "the system does not recognise this as a video file ({said})"
                )));
            }
            let tracks = send!(Id; asset, b"tracksWithMediaType:\0", AVMediaTypeVideo => Id);
            if tracks.is_null() || send!(usize; tracks, b"count\0") == 0 {
                return Err(Error::Refused(
                    "the system does not recognise this as a video file, or it has no picture in it"
                        .into(),
                ));
            }
            let track = send!(Id; tracks, b"objectAtIndex:\0", 0usize => usize);
            every_picture(track);
            send!(Id; asset, b"retain\0");
            send!(Id; track, b"retain\0");
            let natural = send!(NSSize; track, b"naturalSize\0");
            let duration = duration_of(send_large::<CMTime>(asset, b"duration\0"));
            let rate = f64::from(send!(f32; track, b"nominalFrameRate\0"));
            (asset, track, natural, duration, rate)
        };
        let size = (natural.width.round().max(0.0) as u32, natural.height.round().max(0.0) as u32);
        let mut made = Self {
            asset,
            track,
            reader: NIL,
            output: NIL,
            size,
            duration,
            rate: (rate.is_finite() && rate > 0.0).then_some(rate),
        };
        if size.0 == 0 || size.1 == 0 {
            return Err(Error::Layout(format!("the video says it is {}x{}", size.0, size.1)));
        }
        made.start(None)?;
        Ok(made)
    }

    /// Starts a reader at `from`, or at the beginning, replacing any other.
    fn start(&mut self, from: Option<Duration>) -> Result<()> {
        let _pool = Pool::new();
        self.stop();
        // SAFETY: documented calls with the types their selectors take. The
        // reader and output are `alloc`/`init` (+1), released in `stop`.
        unsafe {
            let mut error: Id = NIL;
            let blank = send!(Id; objc::class(b"AVAssetReader\0"), b"alloc\0");
            let reader = send!(Id; blank, b"initWithAsset:error:\0", self.asset => Id, &raw mut error => *mut Id);
            if reader.is_null() {
                return Err(Error::Refused(sentence(
                    error,
                    "the system would not read this video",
                )));
            }
            // Open-ended, from the start too: a file's last picture is often
            // stamped at or just past the length its header gives -- the
            // example film's is at 2.0000 s of a 1.9999 s film -- and a reader
            // left to the asset's own range drops it.
            let start = CMTimeMakeWithSeconds(from.unwrap_or_default().as_secs_f64(), 90_000);
            let range = CMTimeRange { start, duration: kCMTimePositiveInfinity };
            send!((); reader, b"setTimeRange:\0", range => CMTimeRange);
            // NV12, studio range: what the decoder makes, unconverted.
            let format = send!(Id; objc::class(b"NSNumber\0"), b"numberWithUnsignedInt:\0", NV12_STUDIO => u32);
            let settings = send!(Id; objc::class(b"NSDictionary\0"), b"dictionaryWithObject:forKey:\0",
                format => Id,
                kCVPixelBufferPixelFormatTypeKey.cast_mut() => *mut c_void);
            let blank = send!(Id; objc::class(b"AVAssetReaderTrackOutput\0"), b"alloc\0");
            let output = send!(Id; blank, b"initWithTrack:outputSettings:\0", self.track => Id, settings => Id);
            self.reader = reader;
            self.output = output;
            if output.is_null() || send!(Bool; reader, b"canAddOutput:\0", output => Id) == NO {
                return Err(Error::Refused(
                    "the system cannot hand over this video's pictures".into(),
                ));
            }
            send!((); output, b"setAlwaysCopiesSampleData:\0", NO => Bool);
            send!((); reader, b"addOutput:\0", output => Id);
            if send!(Bool; reader, b"startReading\0") == NO {
                let error = send!(Id; reader, b"error\0");
                return Err(Error::Refused(sentence(
                    error,
                    "the system would not start reading this video",
                )));
            }
        }
        Ok(())
    }

    /// Lets go of the reader and its output, if there are any.
    fn stop(&mut self) {
        // SAFETY: the reader and output this owns (+1), cancelled and released
        // once each.
        unsafe {
            if !self.reader.is_null() {
                send!((); self.reader, b"cancelReading\0");
            }
            objc::release(self.output);
            objc::release(self.reader);
        }
        self.output = NIL;
        self.reader = NIL;
    }

    /// The picture's size, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// How long the whole video lasts. Zero when the file does not say.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Frames a second, when the file says.
    pub fn frame_rate(&self) -> Option<f64> {
        self.rate
    }

    /// The next picture, or `None` at the end of the video.
    ///
    /// # Errors
    ///
    /// When the decoder fails, in its own words, or hands over a picture in a
    /// shape this cannot read.
    pub fn read(&mut self) -> Result<Option<Picture>> {
        self.read_into(Vec::new())
    }

    /// [`Reader::read`], writing the picture over `storage` when it is the
    /// right length: an earlier picture's, which nobody is looking at any more
    /// (`crate::yuv::to_rgba_into` says what that saves).
    ///
    /// # Errors
    ///
    /// As [`Reader::read`].
    pub fn read_into(&mut self, storage: Vec<u8>) -> Result<Option<Picture>> {
        self.read_wanted(storage, &|_| true)
    }

    /// [`Reader::read_into`] for the next picture whose time `wanted` says
    /// yes to: the ones before it are decoded and released without their
    /// planes being read or made into a picture. For a film shown one picture
    /// in several.
    ///
    /// # Errors
    ///
    /// As [`Reader::read`].
    pub fn read_wanted(
        &mut self,
        mut storage: Vec<u8>,
        wanted: &dyn Fn(Duration) -> bool,
    ) -> Result<Option<Picture>> {
        if self.output.is_null() {
            return Ok(None);
        }
        loop {
            let _pool = Pool::new();
            // SAFETY: `copyNextSampleBuffer` answers a sample this owns (+1),
            // or null at the end or on a failure, which `status` tells apart.
            let sample = unsafe { send!(CFTypeRef; self.output, b"copyNextSampleBuffer\0") };
            if sample.is_null() {
                // SAFETY: documented queries on the reader.
                let failed = unsafe { send!(isize; self.reader, b"status\0") } == FAILED;
                if failed {
                    // SAFETY: as above.
                    let error = unsafe { send!(Id; self.reader, b"error\0") };
                    // SAFETY: an `NSError` or nil.
                    return Err(Error::Refused(unsafe {
                        sentence(error, "the video could not be decoded")
                    }));
                }
                return Ok(None);
            }
            // SAFETY: the sample is live until released below; its image
            // buffer is borrowed from it.
            let picture = unsafe {
                let image = CMSampleBufferGetImageBuffer(sample);
                let time = duration_of(CMSampleBufferGetPresentationTimeStamp(sample));
                let picture = if image.is_null() || !wanted(time) {
                    None
                } else {
                    Some(
                        self.pixels(image, std::mem::take(&mut storage))
                            .map(|(width, height, rgba)| Picture { width, height, rgba, time }),
                    )
                };
                objc::CFRelease(sample);
                picture
            };
            // A sample with no picture in it -- a marker -- is passed over, and
            // so is one nobody wants to see.
            if let Some(picture) = picture {
                return picture.map(Some);
            }
        }
    }

    /// An image buffer's pixels, as RGBA at the video's size, in `storage`.
    ///
    /// # Safety
    ///
    /// `image` must be a live `CVPixelBuffer`.
    unsafe fn pixels(&self, image: CFTypeRef, mut storage: Vec<u8>) -> Result<(u32, u32, Vec<u8>)> {
        // SAFETY: the buffer is locked for reading around every access to its
        // planes, and each plane is read as the rows and row length the buffer
        // reports for it.
        unsafe {
            let format = CVPixelBufferGetPixelFormatType(image);
            if !matches!(format, NV12_STUDIO | NV12_FULL) || CVPixelBufferGetPlaneCount(image) != 2
            {
                let code = String::from_utf8_lossy(&format.to_be_bytes()).into_owned();
                return Err(Error::Layout(format!("pictures arrived as `{code}`, not NV12")));
            }
            if CVPixelBufferLockBaseAddress(image, READ_ONLY) != 0 {
                return Err(Error::Call(crate::Error {
                    call: "CVPixelBufferLockBaseAddress",
                    code: 0,
                }));
            }
            let width = CVPixelBufferGetWidth(image).min(self.size.0 as usize);
            let height = CVPixelBufferGetHeight(image).min(self.size.1 as usize);
            let plane = |n: usize| {
                let base = CVPixelBufferGetBaseAddressOfPlane(image, n);
                let pitch = CVPixelBufferGetBytesPerRowOfPlane(image, n);
                let rows = CVPixelBufferGetHeightOfPlane(image, n);
                (!base.is_null()).then(|| (std::slice::from_raw_parts(base, pitch * rows), pitch))
            };
            let converted = match (plane(0), plane(1)) {
                (Some((luma, pitch)), Some((chroma, chroma_pitch))) => {
                    let picture = yuv::Nv12 {
                        luma,
                        chroma,
                        pitch,
                        chroma_pitch,
                        origin: (0, 0),
                        size: (width, height),
                    };
                    yuv::to_rgba_into(
                        &picture,
                        matrix_of(image, width, height),
                        format == NV12_FULL,
                        yuv::threads(),
                        &mut storage,
                    )
                    .then_some(storage)
                }
                _ => None,
            };
            CVPixelBufferUnlockBaseAddress(image, READ_ONLY);
            let rgba = converted.ok_or_else(|| {
                Error::Layout(format!("{width}x{height} NV12 planes did not hold the picture"))
            })?;
            Ok((width as u32, height as u32, rgba))
        }
    }

    /// Moves to `to`, so that reading carries on from at or before it.
    ///
    /// # Errors
    ///
    /// When the system will not start reading again there.
    pub fn seek(&mut self, to: Duration) -> Result<()> {
        self.start(Some(to))
    }
}

/// Re-edits a movie's video track to present every picture its media holds,
/// from time zero.
///
/// A file's pictures are commonly stamped from one interval to exactly the
/// length its header gives -- the example film's from 0.0833 s to 2.0000 s of
/// a 1.9999 s film, and the talk's 4K films the same way -- so the last one
/// starts where the presentation ends, and AVFoundation, honouring the edit,
/// never hands it over. Media Foundation ignores the edit and hands over all
/// of them. Rewriting the edit to the media's own presentation range, placed
/// from zero, makes the two systems agree to the picture: the times then run
/// from zero, where Windows' run from the first picture's own, and the stream
/// that reads either measures from its first picture anyway.
///
/// Left as the file has it if the system will not take the new edit.
///
/// # Safety
///
/// `track` must be an `AVMutableMovieTrack`.
unsafe fn every_picture(track: Id) {
    // SAFETY: documented calls of `AVMutableMovieTrack`, with the time ranges
    // they take and answer by value.
    unsafe {
        let media = send_large::<CMTimeRange>(track, b"mediaPresentationTimeRange\0");
        let seconds = CMTimeGetSeconds(media.duration);
        if !(seconds.is_finite() && seconds > 0.0) {
            return;
        }
        let edited = send_large::<CMTimeRange>(track, b"timeRange\0");
        // Inserted in front first, which pushes the file's own edit along;
        // that is removed only once the new one is in, so a refusal leaves
        // the track as it was.
        let whole = CMTimeRange { start: kCMTimeZero, duration: media.duration };
        let taken = send!(Bool; track, b"insertMediaTimeRange:intoTimeRange:\0",
            media => CMTimeRange, whole => CMTimeRange);
        if taken != NO {
            let old = CMTimeRange { start: media.duration, duration: edited.duration };
            send!((); track, b"removeTimeRange:\0", old => CMTimeRange);
        }
    }
}

/// Which weights made a picture's brightness, as its buffer says, or as every
/// player assumes when it does not.
///
/// # Safety
///
/// `image` must be a live `CVPixelBuffer`.
unsafe fn matrix_of(image: CFTypeRef, width: usize, height: usize) -> yuv::Matrix {
    // SAFETY: a borrowed attachment, compared with the framework's constants.
    unsafe {
        let said = CVBufferGetAttachment(image, kCVImageBufferYCbCrMatrixKey, std::ptr::null_mut());
        let is = |known: CFTypeRef| !said.is_null() && CFEqual(said, known) != 0;
        if is(kCVImageBufferYCbCrMatrix_ITU_R_709_2) {
            yuv::Matrix::Bt709
        } else if is(kCVImageBufferYCbCrMatrix_ITU_R_601_4) {
            yuv::Matrix::Bt601
        } else if is(kCVImageBufferYCbCrMatrix_ITU_R_2020) {
            yuv::Matrix::Bt2020
        } else if is(kCVImageBufferYCbCrMatrix_SMPTE_240M_1995) {
            yuv::Matrix::Smpte240
        } else {
            yuv::Matrix::assumed(width as u32, height as u32)
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
        // SAFETY: the asset and track this retained in `open`, released once.
        unsafe {
            objc::release(self.track);
            objc::release(self.asset);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/wavefield.mp4")
    }

    #[test]
    fn the_example_film_reads_to_its_end_in_order() {
        let mut reader = Reader::open(&film()).expect("the example film opens");
        let (width, height) = reader.size();
        assert!(width > 0 && height > 0);
        assert!(reader.duration() > Duration::ZERO);
        let mut times = Vec::new();
        while let Some(picture) = reader.read().expect("decodes") {
            assert_eq!((picture.width, picture.height), (width, height));
            assert_eq!(picture.rgba.len(), (width * height * 4) as usize);
            times.push(picture.time);
        }
        assert!(times.len() > 1, "{} pictures", times.len());
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
    }

    #[test]
    fn a_seek_reads_on_from_at_or_before_the_time() {
        let mut reader = Reader::open(&film()).expect("the example film opens");
        let mut all = Vec::new();
        while let Some(picture) = reader.read().expect("decodes") {
            all.push(picture);
        }
        let middle = &all[all.len() / 2];
        reader.seek(middle.time).expect("sought");
        let first = reader.read().expect("decodes").expect("a picture");
        assert!(first.time <= middle.time, "{:?} is after {:?}", first.time, middle.time);
        // And reading forward reaches the very picture, pixel for pixel.
        let mut picture = first;
        while picture.time < middle.time {
            picture = reader.read().expect("decodes").expect("a picture");
        }
        assert_eq!(picture, *middle);
    }

    #[test]
    fn what_is_not_a_video_is_a_sentence() {
        let not_a_video = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("lib.rs");
        let refused = Reader::open(&not_a_video).err().expect("refused");
        assert!(refused.to_string().contains("video"), "{refused}");
        let missing = Reader::open(Path::new("/no/such/film.mp4")).err().expect("refused");
        assert!(missing.to_string().contains("not there"), "{missing}");
    }
}
