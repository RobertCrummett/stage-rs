//! Compressed video, decoded by the operating system.
//!
//! ADR-0009: a codec is not presentation logic, H.264 is patent encumbered, and
//! Windows already has a licensed decoder — so an `.mp4` is read through Media
//! Foundation's source reader, by hand-written COM (ADR-0001), and this module
//! is the whole of what the project knows about it.
//!
//! ```text
//! file  ─►  IMFSourceReader  ─►  IMFSample (NV12 rows)  ─►  yuv  ─►  Picture (RGBA)
//! ```
//!
//! The rows are read where the decoder wrote them (`IMF2DBuffer2`), and the
//! picture is written over storage the caller hands back once nobody holds
//! the picture it held ([`Reader::read_into`]): a 4K picture is 12 MB in and
//! 33 MB out, thirty times a second, and every copy and every fresh allocation
//! of it was measured costing a 4K film its rate.
//!
//! [`Reader`] answers four questions: how big the picture is, how long the
//! video lasts, what the next picture is, and "start again from here". *When* a
//! picture is shown is not asked here at all; that belongs to `stage-video`,
//! which drives this through a trait and knows nothing about COM.
//!
//! # A plain type, joined to the trait somewhere else
//!
//! This crate is the bottom of the workspace and depends on nothing
//! (`Cargo.toml` says why), so it cannot implement `stage_video`'s trait.
//! [`Reader`] is a plain type with inherent methods and the runtime joins the
//! two in a dozen lines — the same shape as `process::Group` and
//! `stage_runtime::supervise`.
//!
//! # It stays on the thread that opened it
//!
//! Opening a reader initialises COM on the calling thread and starts Media
//! Foundation, and dropping it undoes both — and COM's rule is that the thread
//! that initialised is the thread that uninitialises. [`Reader`] holds raw
//! interface pointers, so the compiler already refuses to move it to another
//! thread; this paragraph is why nobody should add the `unsafe impl Send` that
//! would make it compile.
//!
//! # A machine without Media Foundation
//!
//! Nothing is linked (see `sys`). The two libraries are loaded by name the
//! first time a video is opened, and their absence — a Windows "N" edition
//! without the Media Feature Pack — is [`Error::Missing`], a sentence on a
//! slide rather than a deck that will not start.
//!
//! # No sound
//!
//! Only the first video stream is selected. §26 lists audio as "eventually",
//! and a talk given in a room is the last place it is missed.
//!
//! Design: `docs/design/adr-0009-video.md`, `docs/architecture/video.md`

pub mod sys;

use crate::yuv;

use std::ffi::c_void;
use std::fmt::{self, Display};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::sync::OnceLock;
use std::time::Duration;

use sys::HRESULT;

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
    /// Media Foundation is not on this machine, or not all of it.
    Missing(&'static str),
    /// A call failed; the `HRESULT` is in the platform error's `code`.
    Call(crate::Error),
    /// A picture arrived in a shape this cannot read.
    Layout(String),
}

impl Error {
    fn call(call: &'static str, code: HRESULT) -> Self {
        Self::Call(crate::Error { call, code: code as u32 })
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(what) => write!(
                f,
                "this machine has no `{what}`, so it cannot decode compressed video; on a \
                 Windows N edition that is the Media Feature Pack. A directory of numbered \
                 frames needs neither"
            ),
            Self::Call(error) => match explain(error.code) {
                Some(why) => write!(f, "{why} ({error})"),
                None => write!(f, "{error}"),
            },
            Self::Layout(why) => write!(f, "a decoded picture could not be read: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// What the codes somebody is actually going to meet mean.
///
/// An `HRESULT` is searchable and says nothing. These are the four a deck
/// author produces by ordinary mistakes — a wrong name, a file that is not a
/// video, a codec this machine has no decoder for — said as what to do about
/// them (§34).
fn explain(code: u32) -> Option<&'static str> {
    match code {
        0x8007_0002 | 0x8007_0003 => Some("the file is not there"),
        0xC00D_36C4 => Some("the system does not recognise this as a video file"),
        0xC00D_5212 => Some(
            "no decoder for this video's codec is installed on this machine; H.264 in an \
             `.mp4` is the one every Windows has",
        ),
        0xC00D_36B4 => Some("the system cannot produce pictures from this video's format"),
        _ => None,
    }
}

/// A result from this module.
pub type Result<T> = std::result::Result<T, Error>;

// ---------------------------------------------------------------------------
// The libraries, found by name
// ---------------------------------------------------------------------------

/// The five entry points, once found.
#[derive(Clone, Copy)]
struct Entries {
    startup: sys::Entry::MFStartup,
    shutdown: sys::Entry::MFShutdown,
    create_attributes: sys::Entry::MFCreateAttributes,
    create_media_type: sys::Entry::MFCreateMediaType,
    create_reader: sys::Entry::MFCreateSourceReaderFromURL,
}

/// Loads the two libraries and finds what is needed in them, once a process.
///
/// Never unloaded: a library that has been started and shut down is cheaper to
/// leave in the address space than to prove nothing still points into.
fn entries() -> Result<Entries> {
    static FOUND: OnceLock<Result<Entries>> = OnceLock::new();
    FOUND.get_or_init(find_entries).clone()
}

fn find_entries() -> Result<Entries> {
    let platform = library("mfplat.dll")?;
    let readwrite = library("mfreadwrite.dll")?;
    // SAFETY: each address was returned by `GetProcAddress` for the export of
    // that name in the system's own library, and the type it is given is that
    // export's signature as `mfapi.h` and `mfreadwrite.h` declare it. A data
    // pointer and a function pointer are the same size on every Windows
    // target, which `Slot`'s tests in `sys` also rely on.
    unsafe {
        Ok(Entries {
            startup: std::mem::transmute::<*const c_void, sys::Entry::MFStartup>(export(
                platform,
                c"MFStartup".to_bytes_with_nul(),
                "MFStartup",
            )?),
            shutdown: std::mem::transmute::<*const c_void, sys::Entry::MFShutdown>(export(
                platform,
                c"MFShutdown".to_bytes_with_nul(),
                "MFShutdown",
            )?),
            create_attributes: std::mem::transmute::<*const c_void, sys::Entry::MFCreateAttributes>(
                export(platform, c"MFCreateAttributes".to_bytes_with_nul(), "MFCreateAttributes")?,
            ),
            create_media_type: std::mem::transmute::<*const c_void, sys::Entry::MFCreateMediaType>(
                export(platform, c"MFCreateMediaType".to_bytes_with_nul(), "MFCreateMediaType")?,
            ),
            create_reader: std::mem::transmute::<
                *const c_void,
                sys::Entry::MFCreateSourceReaderFromURL,
            >(export(
                readwrite,
                c"MFCreateSourceReaderFromURL".to_bytes_with_nul(),
                "MFCreateSourceReaderFromURL",
            )?),
        })
    }
}

/// A system library, by name.
fn library(name: &'static str) -> Result<*mut c_void> {
    let wide = crate::sys::wide(name);
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call;
    // the file handle is reserved and null; the flag restricts the search to
    // the system directory, so a file of this name beside a deck is not what
    // gets loaded.
    let module = unsafe {
        sys::LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), sys::LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    if module.is_null() { Err(Error::Missing(name)) } else { Ok(module) }
}

/// One export of a loaded library.
fn export(module: *mut c_void, name: &[u8], said: &'static str) -> Result<*const c_void> {
    debug_assert_eq!(name.last(), Some(&0), "an export's name is NUL-terminated");
    // SAFETY: `module` came from `LoadLibraryExW` and is never unloaded;
    // `name` is NUL-terminated ASCII that outlives the call.
    let address = unsafe { sys::GetProcAddress(module, name.as_ptr()) };
    if address.is_null() { Err(Error::Missing(said)) } else { Ok(address) }
}

// ---------------------------------------------------------------------------
// COM, as much of it as this needs
// ---------------------------------------------------------------------------

/// An owning interface pointer: released when dropped.
///
/// `stage-render-d3d11` has the fuller version of this (`com::ComPtr`) and is
/// the pattern; it sits above this crate, so it cannot be used from here.
/// ADR-0009 records that the two are one idea in two places.
struct Com<T>(NonNull<T>);

impl<T> Com<T> {
    /// Takes over a reference a `Create*` or a `Get*` handed out.
    ///
    /// # Safety
    ///
    /// `raw` must be null or a live COM interface pointer whose reference this
    /// takes over, and `T` must be a `#[repr(C)]` struct whose only field is a
    /// pointer to a table beginning with `IUnknown`'s three slots — true of
    /// every interface in `sys`.
    unsafe fn take(call: &'static str, code: HRESULT, raw: *mut T) -> Result<Self> {
        if code < 0 {
            return Err(Error::call(call, code));
        }
        // A success that left null would otherwise be a crash somewhere later
        // with nothing to say why. `E_POINTER`.
        NonNull::new(raw).map(Self).ok_or(Error::call(call, -0x7FFF_BFFD))
    }

    fn raw(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T> Drop for Com<T> {
    fn drop(&mut self) {
        let unknown = self.0.as_ptr().cast::<sys::IUnknown>();
        // SAFETY: `take`'s contract — the pointer is live, this owns one
        // reference to it, and its table begins with `IUnknown`'s slots.
        unsafe {
            ((*(*unknown).vtable).Release)(unknown);
        }
    }
}

fn check(call: &'static str, code: HRESULT) -> Result<()> {
    if code < 0 { Err(Error::call(call, code)) } else { Ok(()) }
}

/// COM on this thread and Media Foundation in this process, for as long as a
/// reader lives.
struct Started {
    entries: Entries,
    /// Whether this is what initialised COM here, and so what must undo it.
    com: bool,
}

impl Started {
    fn new() -> Result<Self> {
        let entries = entries()?;
        // SAFETY: the reserved argument is null as documented. Called on the
        // thread that will make every later call and drop this.
        let code = unsafe { sys::CoInitializeEx(ptr::null_mut(), sys::COINIT_MULTITHREADED) };
        // A thread that already has COM in the other apartment is fine to use
        // and is not this code's to uninitialise; `S_FALSE` (already
        // initialised, same apartment) *is* counted and must be balanced.
        let com = match code {
            sys::RPC_E_CHANGED_MODE => false,
            code if code < 0 => return Err(Error::call("CoInitializeEx", code)),
            _ => true,
        };
        // SAFETY: the entry point was found by name in `mfplat.dll` with this
        // signature; the arguments are plain integers.
        let code = unsafe { (entries.startup)(sys::MF_VERSION, sys::MFSTARTUP_LITE) };
        if code < 0 {
            if com {
                // SAFETY: balances the `CoInitializeEx` above, on its thread.
                unsafe { sys::CoUninitialize() };
            }
            return Err(Error::call("MFStartup", code));
        }
        Ok(Self { entries, com })
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: balances `MFStartup` and then `CoInitializeEx`, in that
        // order and on the thread that made them — `Reader` cannot leave it.
        // Every interface the reader held has been released first: `Started`
        // is the last field of `Reader`, and fields drop in order.
        unsafe {
            (self.entries.shutdown)();
            if self.com {
                sys::CoUninitialize();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The picture's shape
// ---------------------------------------------------------------------------

/// Where the picture is inside what the decoder hands over.
///
/// A codec works in blocks of sixteen, so a 1920 x 1080 film is decoded as
/// 1920 x 1088 and the last eight rows are padding. `coded` is the size of the
/// memory; the rest is the rectangle that is meant to be seen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Layout {
    /// The decoded size, in pixels.
    coded: (u32, u32),
    /// The visible rectangle's left and top, inside `coded`.
    origin: (u32, u32),
    /// The visible rectangle's size: the size of a [`Picture`].
    visible: (u32, u32),
    /// The distance from one row to the next when the buffer does not say:
    /// negative when the image is stored bottom-up.
    stride: i32,
}

impl Layout {
    /// From the output type's attributes: frame size, default stride, and the
    /// display aperture if there is one.
    fn new(
        frame_size: u64,
        stride: Option<i32>,
        aperture: Option<sys::MFVideoArea>,
        bytes: u32,
    ) -> Result<Self> {
        let coded = unpack(frame_size);
        if coded.0 == 0 || coded.1 == 0 {
            return Err(Error::Layout(format!("the video says it is {}x{}", coded.0, coded.1)));
        }
        let whole = ((0, 0), coded);
        let (origin, visible) = match aperture {
            Some(area) => {
                let x = u32::try_from(area.OffsetX.value).unwrap_or(0);
                let y = u32::try_from(area.OffsetY.value).unwrap_or(0);
                let w = u32::try_from(area.Area.cx).unwrap_or(0);
                let h = u32::try_from(area.Area.cy).unwrap_or(0);
                // An aperture that does not fit inside the frame is not an
                // aperture, and following it would read past the rows there
                // are. The whole frame is the answer nobody can be hurt by.
                let fits = w > 0
                    && h > 0
                    && x.checked_add(w).is_some_and(|right| right <= coded.0)
                    && y.checked_add(h).is_some_and(|bottom| bottom <= coded.1);
                if fits { ((x, y), (w, h)) } else { whole }
            }
            None => whole,
        };
        let natural = i32::try_from(u64::from(coded.0) * u64::from(bytes))
            .map_err(|_| Error::Layout(format!("a picture {} pixels wide", coded.0)))?;
        Ok(Self { coded, origin, visible, stride: stride.filter(|s| *s != 0).unwrap_or(natural) })
    }
}

/// A size or a ratio, as Media Foundation packs two numbers into one.
fn unpack(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

/// Copies the visible rectangle out of decoded memory, as RGBA.
///
/// `memory` is every coded row, `top` the offset of the **top** row's first
/// byte and `pitch` the distance from one row to the next — negative when the
/// image is stored bottom-up, which is why `top` is not simply zero. The
/// source is blue, green, red and a byte that means nothing (`RGB32`); what
/// comes out is red, green, blue and opaque.
///
/// Pure, and bounds-checked throughout: this is the one place the numbers a
/// file supplies meet memory, so it takes a slice and returns `None` rather
/// than trusting any of them.
fn rows_to_rgba(memory: &[u8], top: usize, pitch: isize, layout: Layout) -> Option<Vec<u8>> {
    let (width, height) = (layout.visible.0 as usize, layout.visible.1 as usize);
    let across = width.checked_mul(4)?;
    if across == 0 || height == 0 {
        return None;
    }
    // Allocated once and written in place: at 1920 x 1080 this loop is two
    // million pixels a picture, thirty times a second. Measured on a real
    // 1080p file, growing a vector a pixel at a time instead cost 1.7 ms of
    // the 21 ms a picture took; the rest is the system's decode and its
    // conversion to RGB, which nothing here can touch.
    let mut rgba = vec![0u8; across.checked_mul(height)?];
    let left = (layout.origin.0 as usize).checked_mul(4)?;
    for (row, into) in rgba.chunks_exact_mut(across).enumerate() {
        let down = isize::try_from(layout.origin.1 as usize + row).ok()?;
        let start = isize::try_from(top).ok()?.checked_add(down.checked_mul(pitch)?)?;
        let start = usize::try_from(start).ok()?.checked_add(left)?;
        let source = memory.get(start..start.checked_add(across)?)?;
        for (pixel, from) in
            into.as_chunks_mut::<4>().0.iter_mut().zip(source.as_chunks::<4>().0.iter())
        {
            pixel[0] = from[2];
            pixel[1] = from[1];
            pixel[2] = from[0];
            pixel[3] = 255;
        }
    }
    Some(rgba)
}

/// Where the top row starts, and how much memory the rows span, for a buffer
/// that is `rows` rows of `across` bytes `pitch` apart.
///
/// `None` when the numbers do not describe a block of memory at all.
fn span(rows: u32, across: usize, pitch: isize) -> Option<(usize, usize)> {
    let between = pitch.unsigned_abs().checked_mul(rows.checked_sub(1)? as usize)?;
    let length = between.checked_add(across)?;
    // Bottom-up: the top row is the *last* one in memory.
    Some((if pitch < 0 { between } else { 0 }, length))
}

// ---------------------------------------------------------------------------
// The reader
// ---------------------------------------------------------------------------

/// A compressed video file, read forwards one picture at a time.
///
/// Not `Send`, on purpose: see the module documentation.
pub struct Reader {
    // Field order is drop order: the interface, then what it came from.
    reader: Com<sys::IMFSourceReader>,
    layout: Layout,
    /// How a picture's colour is to be read when the decoder hands over NV12,
    /// as it does for every file it can: the matrix, and whether the range is
    /// full. `None` when it hands over RGB32 from the system's converter.
    nv12: Option<(yuv::Matrix, bool)>,
    duration: Duration,
    /// Frames a second, when the file says.
    rate: Option<f64>,
    /// What was read while the last picture was being converted: the next
    /// picture, the end, or what went wrong. See [`Reader::read_into`].
    ahead: Option<Ahead>,
    /// Held for its `Drop`: COM and Media Foundation, for as long as `reader`
    /// and any sample read ahead.
    _started: Started,
}

/// A sample read from the decoder and not yet converted, with the shape its
/// rows were in when it was read.
struct Pending {
    sample: Com<sys::IMFSample>,
    layout: Layout,
    time: Duration,
}

/// What a read made while the picture before it was converted found.
enum Ahead {
    Picture(Pending),
    End,
    Failed(Error),
}

impl Reader {
    /// Opens a file and gets it ready to hand over RGBA pictures.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_preferring(path, true)
    }

    /// [`Reader::open`], saying whether to ask the decoder for NV12 first. Only
    /// a test asks for RGB32 alone: it is the system's own conversion, which
    /// is what the NV12 one is checked against.
    fn open_preferring(path: &Path, nv12: bool) -> Result<Self> {
        let started = Started::new()?;
        let entries = started.entries;

        // Absolute, because the source reader resolves a relative name
        // against a directory of its own choosing; not canonical, because the
        // `\\?\` form that produces is one it does not read.
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let url: Vec<u16> = absolute.as_os_str().encode_wide().chain(Some(0)).collect();

        let mut raw = ptr::null_mut();
        // SAFETY: the entry point has this signature; `raw` is a live local.
        let code = unsafe { (entries.create_attributes)(&raw mut raw, 1) };
        // SAFETY: on success `raw` is a reference this takes over.
        let attributes = unsafe { Com::take("MFCreateAttributes", code, raw)? };
        // SAFETY: `attributes` is live; the key is a live constant.
        let code = unsafe {
            ((*(*attributes.raw()).vtable).SetUINT32)(
                attributes.raw(),
                &sys::MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
                1,
            )
        };
        check("IMFAttributes::SetUINT32", code)?;

        let mut raw = ptr::null_mut();
        // SAFETY: `url` is NUL-terminated and outlives the call; `attributes`
        // is live; `raw` is a live local.
        let code = unsafe { (entries.create_reader)(url.as_ptr(), attributes.raw(), &raw mut raw) };
        // SAFETY: on success `raw` is a reference this takes over.
        let reader = unsafe { Com::take("MFCreateSourceReaderFromURL", code, raw)? };
        let table = reader.raw();

        // The picture and nothing else: a sound track that is selected is one
        // that gets decoded, for nobody.
        // SAFETY: `reader` is live; the arguments are plain integers.
        unsafe {
            let vtable = &*(*table).vtable;
            check(
                "IMFSourceReader::SetStreamSelection",
                (vtable.SetStreamSelection)(table, sys::MF_SOURCE_READER_ALL_STREAMS, 0),
            )?;
            check(
                "IMFSourceReader::SetStreamSelection",
                (vtable.SetStreamSelection)(table, sys::MF_SOURCE_READER_FIRST_VIDEO_STREAM, 1),
            )?;
        }

        // Ask for NV12, the decoder's own pictures, and make them RGBA here on
        // every core (`yuv`); RGB32 from the system's converter only when NV12
        // is not on offer. That conversion was nearly the whole cost of a 4K
        // picture -- 36.7 ms of it against 3.2 for the decode -- so a 4K film
        // fell behind its clock. ADR-0009 argues for NV12 converted on the
        // GPU; converted here, it is already ten times faster.
        let ask = |subtype: &sys::GUID| -> Result<()> {
            let mut raw = ptr::null_mut();
            // SAFETY: the entry point has this signature; `raw` is a live local.
            let code = unsafe { (entries.create_media_type)(&raw mut raw) };
            // SAFETY: on success `raw` is a reference this takes over.
            let wanted = unsafe { Com::take("MFCreateMediaType", code, raw)? };
            // SAFETY: `wanted` is live and its table begins with
            // `IMFAttributes`'; the keys and values are live constants.
            // `reader` is live, and the reserved argument is null as documented.
            unsafe {
                let attributes = wanted.raw().cast::<sys::IMFAttributes>();
                let vtable = &(*(*wanted.raw()).vtable).attributes;
                check(
                    "IMFMediaType::SetGUID",
                    (vtable.SetGUID)(attributes, &sys::MF_MT_MAJOR_TYPE, &sys::MFMediaType_Video),
                )?;
                check(
                    "IMFMediaType::SetGUID",
                    (vtable.SetGUID)(attributes, &sys::MF_MT_SUBTYPE, subtype),
                )?;
                check(
                    "IMFSourceReader::SetCurrentMediaType",
                    ((*(*table).vtable).SetCurrentMediaType)(
                        table,
                        sys::MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                        ptr::null_mut(),
                        wanted.raw(),
                    ),
                )
            }
        };
        let nv12 = nv12 && ask(&sys::MFVideoFormat_NV12).is_ok();
        if !nv12 {
            ask(&sys::MFVideoFormat_RGB32)?;
        }

        let (layout, rate) = describe(&reader, if nv12 { 1 } else { 4 })?;
        let nv12 = nv12.then(|| colour_of(&reader, layout.visible));

        let mut value = sys::PROPVARIANT::EMPTY;
        // SAFETY: `reader` is live; the key is a live constant; `value` is a
        // live local of the size the system writes (`sys` tests hold it).
        let code = unsafe {
            ((*(*table).vtable).GetPresentationAttribute)(
                table,
                sys::MF_SOURCE_READER_MEDIASOURCE,
                &sys::MF_PD_DURATION,
                &raw mut value,
            )
        };
        // A stream with no length — a capture device, a broken index — is one
        // that lasts no time rather than one that cannot be opened: the
        // pictures still come.
        let duration = if code >= 0 && value.vt == sys::VT_UI8 {
            Duration::from_nanos((value.value as u64).saturating_mul(100))
        } else {
            Duration::ZERO
        };
        // SAFETY: `value` was initialised above and is cleared exactly once;
        // for a scalar this frees nothing, and for anything else it frees
        // what the system allocated.
        unsafe { sys::PropVariantClear(&raw mut value) };

        Ok(Self { reader, layout, nv12, duration, rate, ahead: None, _started: started })
    }

    /// The picture's size, in pixels.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        self.layout.visible
    }

    /// How long the whole video lasts. Zero when the file does not say.
    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Frames a second, when the file says.
    ///
    /// For information: pictures carry their own times and are shown by those.
    #[must_use]
    pub fn frame_rate(&self) -> Option<f64> {
        self.rate
    }

    /// The next picture, or `None` at the end of the video.
    pub fn read(&mut self) -> Result<Option<Picture>> {
        self.read_into(Vec::new())
    }

    /// [`Reader::read`], writing the picture over `storage` when it is the
    /// right length: an earlier picture's, which nobody is looking at any more
    /// (`crate::yuv::to_rgba_into` says what that saves).
    ///
    /// # One picture converted while the next is decoded
    ///
    /// Reading a picture is two waits, one after the other: Media Foundation
    /// decoding it (`ReadSample`), then the conversion to RGBA. With a MATLAB
    /// pool on twenty of this machine's cores, a 4K picture of the radon
    /// talk's morning film was 13.5 ms of the first and 15 of the second, so
    /// the reader made 30 pictures a second for a film of 30 and had nothing
    /// to catch up with: a film that fell behind once stayed behind. So while
    /// a picture is converted on the cores, the next is read on this thread,
    /// and kept for the next call; the decoder's objects never leave the
    /// thread that made them, only the locked rows are read elsewhere.
    ///
    /// What that read finds is said in order: a picture read ahead is the
    /// next picture, the end is `None` after the picture before it, and a
    /// failure is the error after it. A seek forgets it.
    pub fn read_into(&mut self, storage: Vec<u8>) -> Result<Option<Picture>> {
        let pending = match self.ahead.take() {
            Some(Ahead::Picture(pending)) => pending,
            Some(Ahead::End) => return Ok(None),
            Some(Ahead::Failed(error)) => return Err(error),
            None => match self.next_sample()? {
                Some(pending) => pending,
                None => return Ok(None),
            },
        };
        let layout = pending.layout;
        let (rgba, next) = match self.nv12 {
            Some((matrix, full_range)) => match Planes::lock(&pending.sample, layout) {
                Ok(planes) => {
                    let (converted, next) = std::thread::scope(|scope| {
                        let converting = planes.picture().map(|picture| {
                            scope.spawn(move || {
                                let mut storage = storage;
                                let threads = yuv::threads();
                                let done = yuv::to_rgba_into(
                                    &picture,
                                    matrix,
                                    full_range,
                                    threads,
                                    &mut storage,
                                );
                                done.then_some(storage)
                            })
                        });
                        let next = self.next_sample();
                        (converting.and_then(|converting| converting.join().ok().flatten()), next)
                    });
                    drop(planes);
                    let rgba = converted.ok_or_else(|| {
                        Error::Layout(format!(
                            "{}x{} NV12 rows did not fit the memory they came in",
                            layout.coded.0, layout.coded.1
                        ))
                    });
                    (rgba, next)
                }
                Err(error) => (Err(error), self.next_sample()),
            },
            None => (rgb32_pixels(&pending.sample, layout), self.next_sample()),
        };
        self.ahead = Some(match next {
            Ok(Some(pending)) => Ahead::Picture(pending),
            Ok(None) => Ahead::End,
            Err(error) => Ahead::Failed(error),
        });
        let (width, height) = layout.visible;
        Ok(Some(Picture { width, height, rgba: rgba?, time: pending.time }))
    }

    /// [`Reader::read_into`] for the next picture whose time `wanted` says
    /// yes to: the ones before it are decoded -- they have to be, each is
    /// made from the ones before -- and dropped without their rows being
    /// read or made into a picture, which at 3840 x 2160 was the larger half
    /// of a picture's cost. For a film shown one picture in several.
    pub fn read_wanted(
        &mut self,
        storage: Vec<u8>,
        wanted: &dyn Fn(Duration) -> bool,
    ) -> Result<Option<Picture>> {
        loop {
            let pending = match self.ahead.take() {
                Some(Ahead::Picture(pending)) => pending,
                Some(Ahead::End) => return Ok(None),
                Some(Ahead::Failed(error)) => return Err(error),
                None => match self.next_sample()? {
                    Some(pending) => pending,
                    None => return Ok(None),
                },
            };
            if wanted(pending.time) {
                self.ahead = Some(Ahead::Picture(pending));
                return self.read_into(storage);
            }
        }
    }

    /// The next sample the decoder hands over, with the shape of its rows;
    /// `None` at the end.
    fn next_sample(&mut self) -> Result<Option<Pending>> {
        let table = self.reader.raw();
        loop {
            let (mut stream, mut flags, mut time) = (0u32, 0u32, 0i64);
            let mut raw = ptr::null_mut();
            // SAFETY: `reader` is live and every out-parameter is a live
            // local. Synchronous mode: the call returns with the sample.
            let code = unsafe {
                ((*(*table).vtable).ReadSample)(
                    table,
                    sys::MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                    0,
                    &raw mut stream,
                    &raw mut flags,
                    &raw mut time,
                    &raw mut raw,
                )
            };
            // Taken before anything can return, so a sample is never leaked.
            // SAFETY: null or a reference this takes over.
            let sample = NonNull::new(raw).map(Com);
            check("IMFSourceReader::ReadSample", code)?;
            if flags & sys::MF_SOURCE_READERF_ERROR != 0 {
                return Err(Error::Layout("the stream reported an error".to_string()));
            }
            if flags
                & (sys::MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED
                    | sys::MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED)
                != 0
            {
                // The file changed its mind about its format part way
                // through. What the rows mean has to be read again; whether a
                // different *size* can be shown is for whoever asked. The
                // picture before this one, if it is still being converted,
                // keeps the shape it was read with.
                self.layout = describe(&self.reader, if self.nv12.is_some() { 1 } else { 4 })?.0;
            }
            let Some(sample) = sample else {
                if flags & sys::MF_SOURCE_READERF_ENDOFSTREAM != 0 {
                    return Ok(None);
                }
                // A gap in the stream: no picture, and not the end.
                continue;
            };
            let time = Duration::from_nanos(u64::try_from(time).unwrap_or(0).saturating_mul(100));
            return Ok(Some(Pending { sample, layout: self.layout, time }));
        }
    }

    /// Moves to `to`, so that reading carries on from at or before it.
    ///
    /// **At or before**, not at: a compressed video can only be entered at a
    /// key frame, and the reader goes to the nearest one that is not past the
    /// time asked for. Whoever calls this reads forward to the picture they
    /// want, which is what `stage-video` does.
    pub fn seek(&mut self, to: Duration) -> Result<()> {
        // What was read ahead is from the place being left.
        self.ahead = None;
        let ticks = i64::try_from(to.as_nanos() / 100).unwrap_or(i64::MAX);
        let position = sys::PROPVARIANT { vt: sys::VT_I8, value: ticks, ..sys::PROPVARIANT::EMPTY };
        let table = self.reader.raw();
        // SAFETY: `reader` is live; both arguments are live for the call.
        let code = unsafe {
            ((*(*table).vtable).SetCurrentPosition)(table, &sys::GUID_NULL, &raw const position)
        };
        check("IMFSourceReader::SetCurrentPosition", code)
    }
}

/// A sample's one buffer, joined into one if it came in several.
fn contiguous(sample: &Com<sys::IMFSample>) -> Result<Com<sys::IMFMediaBuffer>> {
    let mut raw = ptr::null_mut();
    // SAFETY: `sample` is live; `raw` is a live local.
    let code = unsafe {
        ((*(*sample.raw()).vtable).ConvertToContiguousBuffer)(sample.raw(), &raw mut raw)
    };
    // SAFETY: on success `raw` is a reference this takes over.
    unsafe { Com::take("IMFSample::ConvertToContiguousBuffer", code, raw) }
}

/// An RGB32 sample's pixels, as RGBA: what the system's converter hands over
/// when the decoder offers no NV12.
fn rgb32_pixels(sample: &Com<sys::IMFSample>, layout: Layout) -> Result<Vec<u8>> {
    let buffer = contiguous(sample)?;
    let across = (layout.coded.0 as usize)
        .checked_mul(4)
        .ok_or_else(|| Error::Layout("a row too long to address".to_string()))?;
    let unreadable = || {
        Error::Layout(format!(
            "{}x{} rows did not fit the memory they came in",
            layout.coded.0, layout.coded.1
        ))
    };

    // As rows, when the buffer can say where its rows are — which is the
    // only way to learn the real pitch, padding and all.
    let mut rows: *mut c_void = ptr::null_mut();
    // SAFETY: `buffer` is live; the identifier is `IMF2DBuffer`'s, so a
    // success leaves a pointer of that type; `rows` is a live local.
    let code = unsafe {
        let unknown = buffer.raw().cast::<sys::IUnknown>();
        ((*(*unknown).vtable).QueryInterface)(unknown, &sys::IID_IMF2DBuffer, &raw mut rows)
    };
    if code >= 0
        && let Some(rows) = NonNull::new(rows.cast::<sys::IMF2DBuffer>()).map(Com)
    {
        let (mut first, mut pitch) = (ptr::null_mut::<u8>(), 0i32);
        // SAFETY: `rows` is live; both out-parameters are live locals.
        let code =
            unsafe { ((*(*rows.raw()).vtable).Lock2D)(rows.raw(), &raw mut first, &raw mut pitch) };
        check("IMF2DBuffer::Lock2D", code)?;
        let pitch = pitch as isize;
        let copied = span(layout.coded.1, across, pitch).and_then(|(top, length)| {
            if first.is_null() {
                return None;
            }
            // SAFETY: `Lock2D` succeeded, so `first` is the top row of
            // `coded.1` rows of at least `across` bytes, `pitch` apart,
            // readable until `Unlock2D`. `span` is that block: it starts
            // `top` bytes before `first` and is `length` long.
            let memory = unsafe { std::slice::from_raw_parts(first.sub(top), length) };
            rows_to_rgba(memory, top, pitch, layout)
        });
        // SAFETY: balances the `Lock2D` above; the slice is gone.
        unsafe { ((*(*rows.raw()).vtable).Unlock2D)(rows.raw()) };
        return copied.ok_or_else(unreadable);
    }

    // As a block, laid out the way the format's default stride says.
    let (mut memory, mut length) = (ptr::null_mut::<u8>(), 0u32);
    // SAFETY: `buffer` is live; the out-parameters are live locals, and
    // the maximum length is not wanted (null is allowed).
    let code = unsafe {
        ((*(*buffer.raw()).vtable).Lock)(
            buffer.raw(),
            &raw mut memory,
            ptr::null_mut(),
            &raw mut length,
        )
    };
    check("IMFMediaBuffer::Lock", code)?;
    let pitch = layout.stride as isize;
    let copied = span(layout.coded.1, across, pitch).and_then(|(top, needed)| {
        if memory.is_null() || needed > length as usize {
            return None;
        }
        // SAFETY: `Lock` succeeded, so `memory` is `length` readable
        // bytes until `Unlock`.
        let memory = unsafe { std::slice::from_raw_parts(memory, length as usize) };
        rows_to_rgba(memory, top, pitch, layout)
    });
    // SAFETY: balances the `Lock` above; the slice is gone.
    unsafe { ((*(*buffer.raw()).vtable).Unlock)(buffer.raw()) };
    copied.ok_or_else(unreadable)
}

/// The shape of the pictures a reader is producing now, and their rate.
///
/// `bytes` is how many bytes a pixel of the brightness plane takes: four for
/// RGB32, one for NV12. A stream that gives no stride is laid out with that
/// many, packed.
fn describe(reader: &Com<sys::IMFSourceReader>, bytes: u32) -> Result<(Layout, Option<f64>)> {
    let mut raw = ptr::null_mut();
    // SAFETY: `reader` is live; `raw` is a live local.
    let code = unsafe {
        ((*(*reader.raw()).vtable).GetCurrentMediaType)(
            reader.raw(),
            sys::MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            &raw mut raw,
        )
    };
    // SAFETY: on success `raw` is a reference this takes over.
    let current = unsafe { Com::take("IMFSourceReader::GetCurrentMediaType", code, raw)? };
    let attributes = current.raw().cast::<sys::IMFAttributes>();
    // SAFETY: `current` is live and its table begins with `IMFAttributes`'.
    let vtable = unsafe { &(*(*current.raw()).vtable).attributes };

    let mut frame_size = 0u64;
    // SAFETY: `attributes` is live; key and out-parameter are live.
    let code =
        unsafe { (vtable.GetUINT64)(attributes, &sys::MF_MT_FRAME_SIZE, &raw mut frame_size) };
    check("IMFMediaType::GetUINT64(MF_MT_FRAME_SIZE)", code)?;

    // The rest are optional: a type that does not say gets the plain answer.
    let mut stride = 0u32;
    // SAFETY: as above.
    let code =
        unsafe { (vtable.GetUINT32)(attributes, &sys::MF_MT_DEFAULT_STRIDE, &raw mut stride) };
    let stride = (code >= 0).then_some(stride as i32);

    let mut area = sys::MFVideoArea::default();
    let mut written = 0u32;
    // SAFETY: as above; the buffer is `area` itself, and its size is given.
    let code = unsafe {
        (vtable.GetBlob)(
            attributes,
            &sys::MF_MT_MINIMUM_DISPLAY_APERTURE,
            (&raw mut area).cast::<u8>(),
            size_of::<sys::MFVideoArea>() as u32,
            &raw mut written,
        )
    };
    let aperture = (code >= 0 && written as usize == size_of::<sys::MFVideoArea>()).then_some(area);

    let mut rate = 0u64;
    // SAFETY: as above.
    let code = unsafe { (vtable.GetUINT64)(attributes, &sys::MF_MT_FRAME_RATE, &raw mut rate) };
    let rate = (code >= 0)
        .then(|| unpack(rate))
        .filter(|(_, per)| *per != 0)
        .map(|(frames, per)| f64::from(frames) / f64::from(per));

    Ok((Layout::new(frame_size, stride, aperture, bytes)?, rate))
}

/// How an NV12 stream's colour is to be read: the matrix and whether the range
/// is full, as its type says, or as the system assumes when it does not --
/// BT.709 above standard definition, and studio range, which is what nearly
/// every file is.
fn colour_of(reader: &Com<sys::IMFSourceReader>, visible: (u32, u32)) -> (yuv::Matrix, bool) {
    let assumed = (yuv::Matrix::assumed(visible.0, visible.1), false);
    let mut raw = ptr::null_mut();
    // SAFETY: `reader` is live; `raw` is a live local.
    let code = unsafe {
        ((*(*reader.raw()).vtable).GetCurrentMediaType)(
            reader.raw(),
            sys::MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            &raw mut raw,
        )
    };
    // SAFETY: on success `raw` is a reference this takes over.
    let Ok(current) = (unsafe { Com::take("IMFSourceReader::GetCurrentMediaType", code, raw) })
    else {
        return assumed;
    };
    let attributes = current.raw().cast::<sys::IMFAttributes>();
    // SAFETY: `current` is live and its table begins with `IMFAttributes`'.
    let vtable = unsafe { &(*(*current.raw()).vtable).attributes };
    let read = |key: &sys::GUID| {
        let mut value = 0u32;
        // SAFETY: `attributes` is live; key and out-parameter are live.
        let code = unsafe { (vtable.GetUINT32)(attributes, key, &raw mut value) };
        (code >= 0).then_some(value)
    };
    // `MFVideoTransferMatrix`: 1 BT.709, 2 BT.601, 3 SMPTE 240M, 4 and 5 BT.2020.
    let matrix = match read(&sys::MF_MT_YUV_MATRIX) {
        Some(1) => yuv::Matrix::Bt709,
        Some(2) => yuv::Matrix::Bt601,
        Some(3) => yuv::Matrix::Smpte240,
        Some(4 | 5) => yuv::Matrix::Bt2020,
        _ => assumed.0,
    };
    // `MFNominalRange`: 1 is 0-255, 2 is 16-235.
    let full_range = read(&sys::MF_MT_VIDEO_NOMINAL_RANGE) == Some(1);
    (matrix, full_range)
}

/// An NV12 sample's planes, locked for reading until this is dropped.
///
/// Locked where the decoder wrote them when the buffer can say where that is:
/// `IMFMediaBuffer::Lock` on a decoder's picture hands over a contiguous copy
/// of it, made for the asking -- measured on a 3840 x 2160 film, 1 to 3 ms
/// when the machine was quiet and 13 ms with a MATLAB pool running, for every
/// picture, before a byte had been converted. `IMF2DBuffer2::Lock2DSize`
/// hands over the rows where they are, with their pitch and the extent of the
/// memory they lie in, which is what the planes are checked against. The
/// colour plane follows the brightness plane's coded rows at the same pitch,
/// as the system lays out NV12 in a buffer of rows.
///
/// A buffer that cannot say, or says something that does not hold a picture,
/// is locked the old way, as one contiguous block: the brightness plane's
/// rows at the layout's stride and then the colour plane's, half as many,
/// checked against the length the lock reports.
struct Planes {
    lock: Locked,
    /// The locked memory: `length` bytes from `start`, the rows beginning
    /// `into` bytes in, `pitch` apart.
    start: *const u8,
    length: usize,
    into: usize,
    pitch: usize,
    layout: Layout,
}

/// Which lock [`Planes`] holds, and so which unlock it owes.
enum Locked {
    Rows(Com<sys::IMF2DBuffer2>),
    Block(Com<sys::IMFMediaBuffer>),
}

impl Planes {
    fn lock(sample: &Com<sys::IMFSample>, layout: Layout) -> Result<Self> {
        let buffer = contiguous(sample)?;
        if let Some(planes) = Self::rows(&buffer, layout) {
            return Ok(planes);
        }
        let (mut memory, mut length) = (ptr::null_mut::<u8>(), 0u32);
        // SAFETY: `buffer` is live; the out-parameters are live locals, and
        // the maximum length is not wanted (null is allowed).
        let code = unsafe {
            ((*(*buffer.raw()).vtable).Lock)(
                buffer.raw(),
                &raw mut memory,
                ptr::null_mut(),
                &raw mut length,
            )
        };
        check("IMFMediaBuffer::Lock", code)?;
        // Held from here, so the lock is let go of however this ends.
        let planes = Self {
            lock: Locked::Block(buffer),
            start: memory,
            length: length as usize,
            into: 0,
            pitch: usize::try_from(layout.stride).unwrap_or(0),
            layout,
        };
        if memory.is_null() || planes.pitch == 0 {
            return Err(Error::Layout(format!(
                "{}x{} NV12 rows did not fit the {length} bytes they came in",
                layout.coded.0, layout.coded.1
            )));
        }
        Ok(planes)
    }

    /// The rows where the decoder wrote them, when the buffer can say.
    fn rows(buffer: &Com<sys::IMFMediaBuffer>, layout: Layout) -> Option<Self> {
        let mut raw: *mut c_void = ptr::null_mut();
        // SAFETY: `buffer` is live; the identifier is `IMF2DBuffer2`'s, so a
        // success leaves a pointer of that type, which `Com` takes over.
        let code = unsafe {
            let unknown = buffer.raw().cast::<sys::IUnknown>();
            ((*(*unknown).vtable).QueryInterface)(unknown, &sys::IID_IMF2DBuffer2, &raw mut raw)
        };
        if code < 0 {
            return None;
        }
        let rows = NonNull::new(raw.cast::<sys::IMF2DBuffer2>()).map(Com)?;
        let (mut first, mut pitch) = (ptr::null_mut::<u8>(), 0i32);
        let (mut start, mut length) = (ptr::null_mut::<u8>(), 0u32);
        // SAFETY: `rows` is live; every out-parameter is a live local.
        let code = unsafe {
            ((*(*rows.raw()).vtable).Lock2DSize)(
                rows.raw(),
                sys::MF2DBUFFER_LOCKFLAGS_READ,
                &raw mut first,
                &raw mut pitch,
                &raw mut start,
                &raw mut length,
            )
        };
        if code < 0 {
            return None;
        }
        // Held from here, so the lock is let go of however this ends.
        let planes = Self {
            lock: Locked::Rows(rows),
            start,
            length: length as usize,
            into: (first as usize).wrapping_sub(start as usize),
            // Top-down rows only: NV12 is never stored the other way up,
            // and a buffer that says it is gets the contiguous lock instead.
            pitch: usize::try_from(pitch).unwrap_or(0),
            layout,
        };
        let usable = !first.is_null()
            && !start.is_null()
            && first as usize >= start as usize
            && planes.pitch > 0
            && planes.picture().is_some();
        usable.then_some(planes)
    }

    /// The planes as the conversion reads them; `None` when they do not hold
    /// the picture the layout says they do.
    fn picture(&self) -> Option<yuv::Nv12<'_>> {
        if self.start.is_null() {
            return None;
        }
        // SAFETY: the lock this holds succeeded, so `start` is `length`
        // readable bytes until it is let go of, which is not before `self` is.
        let all = unsafe { std::slice::from_raw_parts(self.start, self.length) };
        let planes = all.get(self.into..)?;
        let luma_length = self.pitch.checked_mul(self.layout.coded.1 as usize)?;
        let (luma, chroma) = (planes.get(..luma_length)?, planes.get(luma_length..)?);
        let picture = yuv::Nv12 {
            luma,
            chroma,
            pitch: self.pitch,
            chroma_pitch: self.pitch,
            origin: (self.layout.origin.0 as usize, self.layout.origin.1 as usize),
            size: (self.layout.visible.0 as usize, self.layout.visible.1 as usize),
        };
        // Checked here as well as by the conversion, so that a picture that
        // does not fit is found while the buffer can still be locked the
        // other way.
        yuv::fits(&picture).then_some(picture)
    }
}

impl Drop for Planes {
    fn drop(&mut self) {
        // SAFETY: balances the lock taken in `lock` or `rows`; nothing that
        // borrowed the memory outlives `self`.
        unsafe {
            match &self.lock {
                Locked::Rows(rows) => {
                    ((*(*rows.raw()).vtable).base.Unlock2D)(rows.raw().cast::<sys::IMF2DBuffer>());
                }
                Locked::Block(buffer) => {
                    ((*(*buffer.raw()).vtable).Unlock)(buffer.raw());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(coded: (u32, u32), origin: (u32, u32), visible: (u32, u32)) -> Layout {
        Layout { coded, origin, visible, stride: coded.0 as i32 * 4 }
    }

    /// A coded image whose pixel at (x, y) is blue `x`, green `y`, red 200.
    fn image(width: u32, height: u32, pitch: usize) -> Vec<u8> {
        let mut memory = vec![0xEE; pitch * height as usize];
        for y in 0..height {
            for x in 0..width {
                let at = y as usize * pitch + x as usize * 4;
                memory[at..at + 4].copy_from_slice(&[x as u8, y as u8, 200, 7]);
            }
        }
        memory
    }

    #[test]
    fn blue_green_red_becomes_red_green_blue_and_opaque() {
        let memory = image(2, 1, 8);
        let rgba = rows_to_rgba(&memory, 0, 8, layout((2, 1), (0, 0), (2, 1))).expect("fits");
        // The fourth byte of `RGB32` means nothing; a picture is opaque.
        assert_eq!(rgba, [200, 0, 0, 255, 200, 0, 1, 255]);
    }

    #[test]
    fn padding_at_the_end_of_a_row_is_stepped_over() {
        // Three pixels in a sixteen-byte row: the pitch is the buffer's, and
        // is not the width times four.
        let memory = image(3, 2, 16);
        let rgba = rows_to_rgba(&memory, 0, 16, layout((3, 2), (0, 0), (3, 2))).expect("fits");
        assert_eq!(rgba.len(), 3 * 2 * 4);
        assert_eq!(&rgba[12..16], &[200, 1, 0, 255], "the second row starts at the pitch");
    }

    #[test]
    fn a_bottom_up_image_comes_out_the_right_way_up() {
        // Stored last row first: the top row is at the end of the memory and
        // each next one is a pitch *earlier*.
        let stored = image(2, 3, 8);
        let mut flipped = Vec::new();
        for row in stored.as_chunks::<8>().0.iter().rev() {
            flipped.extend_from_slice(row);
        }
        let (top, length) = span(3, 8, -8).expect("a block");
        assert_eq!((top, length), (16, 24));
        let rgba = rows_to_rgba(&flipped, top, -8, layout((2, 3), (0, 0), (2, 3))).expect("fits");
        let upright = rows_to_rgba(&stored, 0, 8, layout((2, 3), (0, 0), (2, 3))).expect("fits");
        assert_eq!(rgba, upright);
    }

    #[test]
    fn only_the_visible_rectangle_is_copied() {
        // 1080 rows are decoded as 1088; this is that, in miniature, with an
        // offset as well.
        let memory = image(4, 4, 16);
        let rgba = rows_to_rgba(&memory, 0, 16, layout((4, 4), (1, 2), (2, 1))).expect("fits");
        assert_eq!(rgba, [200, 2, 1, 255, 200, 2, 2, 255]);
    }

    #[test]
    fn rows_that_are_not_there_are_refused_rather_than_read() {
        // The numbers come from a file. A height that is past the memory is
        // an answer of "no", never a read.
        let memory = image(2, 2, 8);
        assert!(rows_to_rgba(&memory, 0, 8, layout((2, 3), (0, 0), (2, 3))).is_none());
        assert!(rows_to_rgba(&memory, 0, 8, layout((3, 2), (0, 0), (3, 2))).is_none());
        assert!(rows_to_rgba(&memory, 0, -8, layout((2, 2), (0, 0), (2, 2))).is_none());
    }

    #[test]
    fn a_size_is_two_numbers_in_one() {
        assert_eq!(unpack((1920u64 << 32) | 1080), (1920, 1080));
        assert_eq!(unpack((30000u64 << 32) | 1001), (30000, 1001));
    }

    #[test]
    fn the_display_aperture_is_what_a_picture_is() {
        let area = sys::MFVideoArea {
            OffsetX: sys::MFOffset::default(),
            OffsetY: sys::MFOffset::default(),
            Area: sys::SIZE { cx: 1920, cy: 1080 },
        };
        let layout = Layout::new((1920u64 << 32) | 1088, None, Some(area), 4).expect("a layout");
        assert_eq!(layout.coded, (1920, 1088));
        assert_eq!(layout.visible, (1920, 1080));
        assert_eq!(layout.stride, 1920 * 4);
    }

    #[test]
    fn an_aperture_that_does_not_fit_is_not_followed() {
        let area = sys::MFVideoArea {
            OffsetX: sys::MFOffset { fract: 0, value: 8 },
            OffsetY: sys::MFOffset::default(),
            Area: sys::SIZE { cx: 1920, cy: 1080 },
        };
        let layout = Layout::new((1920u64 << 32) | 1088, None, Some(area), 4).expect("a layout");
        assert_eq!(layout.visible, (1920, 1088), "the whole frame, which cannot overrun");
        assert!(Layout::new(0, None, None, 4).is_err(), "a video of no size is not a video");
    }

    #[test]
    fn the_codes_an_author_meets_say_what_to_do() {
        let missing = Error::call("MFCreateSourceReaderFromURL", 0x8007_0002u32 as i32);
        assert!(missing.to_string().starts_with("the file is not there"), "{missing}");
        assert!(missing.to_string().contains("0x80070002"), "and the code is still there");
        let other = Error::call("x", 0x8000_4005u32 as i32);
        assert_eq!(other.to_string(), "x failed (HRESULT 0x80004005)");
        // A machine with no decoder at all. The tests above this crate stand
        // down on these words and on nothing else, so they are held here.
        let none = Error::Missing("mfplat.dll").to_string();
        assert!(none.starts_with("this machine has no `mfplat.dll`"), "{none}");
    }

    fn film() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/wavefield.mp4")
    }

    /// The example film, or `None` on a machine with no Media Foundation.
    fn open_film() -> Option<Reader> {
        match Reader::open(&film()) {
            Ok(reader) => Some(reader),
            Err(Error::Missing(what)) => {
                eprintln!("skipped: this machine has no {what}");
                None
            }
            Err(error) => panic!("the example film does not open: {error}"),
        }
    }

    #[test]
    fn the_example_film_reads_to_its_end_in_order_and_then_says_so() {
        // Each picture is converted while the next is read, so the end is
        // found a picture early: it must still come after the last picture,
        // and keep coming.
        let Some(mut reader) = open_film() else { return };
        let (width, height) = reader.size();
        let mut times = Vec::new();
        while let Some(picture) = reader.read().expect("decodes") {
            assert_eq!((picture.width, picture.height), (width, height));
            assert_eq!(picture.rgba.len(), (width * height * 4) as usize);
            times.push(picture.time);
        }
        assert!(times.len() > 1, "{} pictures", times.len());
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
        assert!(reader.read().expect("the end again").is_none());
    }

    #[test]
    fn a_seek_forgets_the_picture_read_ahead_and_reads_on_from_at_or_before_the_time() {
        let Some(mut reader) = open_film() else { return };
        let mut all = Vec::new();
        while let Some(picture) = reader.read().expect("decodes") {
            all.push(picture);
        }
        // Read the first picture, which reads the second ahead; then go well
        // past it. What comes next is from where the seek went, not the
        // second picture.
        reader.seek(Duration::ZERO).expect("back to the start");
        let first = reader.read().expect("decodes").expect("a picture");
        assert_eq!(first, all[0]);
        let middle = &all[all.len() * 2 / 3];
        reader.seek(middle.time).expect("sought");
        let landed = reader.read().expect("decodes").expect("a picture");
        assert!(landed.time <= middle.time, "{:?} is after {:?}", landed.time, middle.time);
        assert_ne!(landed.time, all[1].time, "the picture read ahead before the seek");
        // And reading forward reaches the very picture, pixel for pixel.
        let mut picture = landed;
        while picture.time < middle.time {
            picture = reader.read().expect("decodes").expect("a picture");
        }
        assert_eq!(picture, *middle);
    }

    #[test]
    fn storage_handed_back_is_written_over_with_the_same_picture() {
        // `read_into` with an earlier picture's storage gives the picture a
        // fresh read gives, whatever was in the storage before.
        let Some(mut fresh) = open_film() else { return };
        let Some(mut reused) = open_film() else { return };
        let mut storage = Vec::new();
        for _ in 0..4 {
            let made = fresh.read().expect("decodes").expect("a picture");
            let mut written = reused.read_into(storage).expect("decodes").expect("a picture");
            assert_eq!(written, made);
            written.rgba.fill(0x5A);
            storage = written.rgba;
        }
    }

    #[test]
    fn a_file_that_is_not_there_is_an_error_and_not_a_crash() {
        // The whole path through COM and Media Foundation, as far as it can
        // go with no media file: start, ask, be told no, shut down. On a
        // machine without Media Foundation the answer is `Missing`, which is
        // also an answer.
        match Reader::open(Path::new("no-such-directory/no-such-video.mp4")) {
            Ok(_) => panic!("a file that does not exist was opened"),
            Err(Error::Missing(what)) => eprintln!("skipped: this machine has no {what}"),
            Err(error) => assert!(error.to_string().contains("not there"), "{error}"),
        }
    }

    /// A probe, not a test: `STAGE_VIDEO=<file> cargo test --release -p
    /// stage-platform nv12_against_the_system -- --ignored --nocapture` reads
    /// a real file both ways -- NV12 converted here, and RGB32 from the
    /// system's converter -- and says how far apart the pictures are and what
    /// each way costs a picture.
    #[test]
    #[ignore = "reads the file named by STAGE_VIDEO"]
    fn nv12_against_the_system() {
        let path = std::env::var("STAGE_VIDEO").expect("set STAGE_VIDEO to a video file");
        let mut ours = Reader::open_preferring(Path::new(&path), true).expect("the file opens");
        let mut system = Reader::open_preferring(Path::new(&path), false).expect("the file opens");
        assert!(ours.nv12.is_some(), "the decoder offered no NV12");
        assert!(system.nv12.is_none());
        println!("colour: {:?}", ours.nv12);
        let (mut t_ours, mut t_system, mut worst, mut total, mut pixels, mut off) =
            (Duration::ZERO, Duration::ZERO, 0u8, 0u64, 0u64, 0u64);
        for n in 0..60 {
            let began = std::time::Instant::now();
            let a = ours.read().expect("decodes").expect("a picture");
            t_ours += began.elapsed();
            let began = std::time::Instant::now();
            let b = system.read().expect("decodes").expect("a picture");
            t_system += began.elapsed();
            assert_eq!((a.width, a.height, a.time), (b.width, b.height, b.time), "picture {n}");
            for (x, y) in a.rgba.iter().zip(&b.rgba) {
                let d = x.abs_diff(*y);
                worst = worst.max(d);
                total += u64::from(d);
                off += u64::from(d > 4);
            }
            pixels += a.rgba.len() as u64;
        }
        println!(
            "60 pictures: ours {:?} each, the system's {:?} each; channels apart by {:.3} on average,              {worst} at worst, {:.4}% by more than 4",
            t_ours / 60,
            t_system / 60,
            total as f64 / pixels as f64,
            100.0 * off as f64 / pixels as f64
        );
        let average = total as f64 / pixels as f64;
        assert!(average < 1.5, "the two ways disagree");
    }

    /// A probe, not a test: `STAGE_VIDEO=<file> cargo test -p stage-platform
    /// probe -- --ignored --nocapture` reads a real file to its end and says
    /// what it found and what each picture cost. Ignored because it needs a
    /// file this repository does not have; `tests/media.rs` is the test.
    #[test]
    #[ignore = "reads the file named by STAGE_VIDEO"]
    fn probe() {
        let path = std::env::var("STAGE_VIDEO").expect("set STAGE_VIDEO to a video file");
        let began = std::time::Instant::now();
        let mut reader = Reader::open(Path::new(&path)).expect("the file opens");
        println!(
            "{path}: {:?}, {:?}, {:?} frames a second; opened in {:?}",
            reader.size(),
            reader.duration(),
            reader.frame_rate(),
            began.elapsed()
        );
        println!("layout {:?}", reader.layout);
        let began = std::time::Instant::now();
        let (mut count, mut last) = (0u32, Duration::ZERO);
        while let Some(picture) = reader.read().expect("a picture decodes") {
            if count < 3 {
                let middle = (picture.height / 2 * picture.width + picture.width / 2) as usize * 4;
                println!(
                    "picture {count} at {:?}: middle pixel {:?}",
                    picture.time,
                    &picture.rgba[middle..middle + 4]
                );
            }
            assert_eq!(picture.rgba.len(), (picture.width * picture.height * 4) as usize);
            count += 1;
            last = picture.time;
        }
        println!(
            "{count} pictures, the last at {last:?}; {:?} each",
            began.elapsed() / count.max(1)
        );
        let began = std::time::Instant::now();
        let half = reader.duration() / 2;
        reader.seek(half).expect("a seek");
        let landed = reader.read().expect("a picture after a seek").expect("not the end");
        println!("a seek to {half:?} lands at {:?} in {:?}", landed.time, began.elapsed());
    }
}
