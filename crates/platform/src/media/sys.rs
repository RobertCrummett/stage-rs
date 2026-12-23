//! Hand-written Media Foundation declarations.
//!
//! ADR-0009's decoder is `IMFSourceReader`, and ADR-0001 says how it is reached:
//! declared here against the SDK headers (`mfobjects.h`, `mfreadwrite.h`,
//! `mfapi.h`, `mfidl.h`), with no binding crate. These are *declarations* —
//! nothing in this module does anything except describe an ABI; `media` is
//! where they are called.
//!
//! # Every slot is named, including the unused ones
//!
//! The same rule `stage-render-d3d11`'s `sys` follows and for the same reason:
//! a method table is positional, so a table that only declared the methods in
//! use would have to count the ones it skipped, and a miscount calls a
//! different method with these arguments. Naming every slot in header order
//! means a transcription can be checked by reading down the header beside it,
//! and typing a slot later is a change in place that cannot shift anything.
//! The tests at the bottom hold the lengths and the positions that are called.
//!
//! # Nothing here is linked
//!
//! `mfplat.dll` and `mfreadwrite.dll` are **not** named in a `#[link]`. An
//! import is resolved when the process starts, and a Windows "N" edition
//! without the Media Feature Pack has neither file — so linking them would
//! mean a deck with no video in it at all refuses to start on that machine,
//! which is exactly backwards (§34: a clip that cannot be opened is a
//! diagnostic, never a presentation that will not start). They are loaded by
//! name the first time a compressed video is opened, and the five entry points
//! are found with `GetProcAddress`; [`Entry`] is their shapes.

// Names are the SDK headers', so that a search for one finds the other.
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, missing_docs)]

use std::ffi::c_void;

/// A COM status code. Negative is failure.
pub type HRESULT = i32;

/// A vtable slot this module does not call.
///
/// Present so the table has the right length and every later slot the right
/// index. Same size as any function pointer.
pub type Slot = *const c_void;

/// An interface or attribute identifier.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// A GUID as the headers print it: `DEFINE_GUID(name, l, w1, w2, b1 … b8)`.
pub const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> GUID {
    GUID { data1, data2, data3, data4 }
}

/// `DEFINE_MEDIATYPE_GUID(name, format)`: a FOURCC or `D3DFORMAT` in the first
/// field of one fixed GUID.
pub const fn media_subtype(format: u32) -> GUID {
    guid(format, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71])
}

// ---------------------------------------------------------------------------
// Identifiers (mfapi.h, mfidl.h, mfreadwrite.h, mfobjects.h)
// ---------------------------------------------------------------------------

/// `GUID_NULL`, which is how `SetCurrentPosition` is told "100 ns units".
pub const GUID_NULL: GUID = guid(0, 0, 0, [0; 8]);

/// `MF_MT_MAJOR_TYPE` {GUID}.
pub const MF_MT_MAJOR_TYPE: GUID =
    guid(0x48eb_a18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
/// `MF_MT_SUBTYPE` {GUID}.
pub const MF_MT_SUBTYPE: GUID =
    guid(0xf7e3_4c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
/// `MF_MT_FRAME_SIZE` {UINT64: width in the high half, height in the low}.
pub const MF_MT_FRAME_SIZE: GUID =
    guid(0x1652_c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
/// `MF_MT_FRAME_RATE` {UINT64: numerator in the high half, denominator in the low}.
pub const MF_MT_FRAME_RATE: GUID =
    guid(0xc459_a2e8, 0x3d2c, 0x4e44, [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0]);
/// `MF_MT_DEFAULT_STRIDE` {UINT32, read as a signed number: negative is bottom-up}.
pub const MF_MT_DEFAULT_STRIDE: GUID =
    guid(0x644b_4e48, 0x1e02, 0x4516, [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6]);
/// `MF_MT_MINIMUM_DISPLAY_APERTURE` {BLOB: [`MFVideoArea`]}.
pub const MF_MT_MINIMUM_DISPLAY_APERTURE: GUID =
    guid(0xd738_8766, 0x18fe, 0x48c6, [0xa1, 0x77, 0xee, 0x89, 0x48, 0x67, 0xc8, 0xc4]);
/// `MFMediaType_Video`.
pub const MFMediaType_Video: GUID =
    guid(0x7364_6976, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
/// `MFVideoFormat_RGB32`: `D3DFMT_X8R8G8B8` (22), which in memory is blue,
/// green, red and a byte that means nothing.
pub const MFVideoFormat_RGB32: GUID = media_subtype(22);
/// `MFVideoFormat_NV12`: the FourCC `NV12`, a plane of brightness and one of
/// colour at half the resolution each way -- what a decoder makes itself.
pub const MFVideoFormat_NV12: GUID = media_subtype(u32::from_le_bytes(*b"NV12"));
/// `MF_MT_YUV_MATRIX` {UINT32: `MFVideoTransferMatrix`}: which weights made Y.
pub const MF_MT_YUV_MATRIX: GUID =
    guid(0x3e23_d450, 0x2c75, 0x4d25, [0xa0, 0x0e, 0xb9, 0x16, 0x70, 0xd1, 0x23, 0x27]);
/// `MF_MT_VIDEO_NOMINAL_RANGE` {UINT32: `MFNominalRange`}: 0-255 or 16-235.
pub const MF_MT_VIDEO_NOMINAL_RANGE: GUID =
    guid(0xc21b_8ee5, 0xb956, 0x4071, [0x8d, 0xaf, 0x32, 0x5e, 0xdf, 0x5c, 0xab, 0x11]);
/// `MF_PD_DURATION` {UINT64, 100 ns units}.
pub const MF_PD_DURATION: GUID =
    guid(0x6c99_0d33, 0xbb8e, 0x477a, [0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a]);
/// `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` {UINT32 (BOOL)}: lets the reader
/// convert what the decoder produces into the RGB that is asked for.
pub const MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING: GUID =
    guid(0xfb39_4f3d, 0xccf1, 0x42ee, [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d]);
/// `IID_IMF2DBuffer`.
pub const IID_IMF2DBuffer: GUID =
    guid(0x7DC9_D5F9, 0x9ED9, 0x44ec, [0x9B, 0xBF, 0x06, 0x00, 0xBB, 0x58, 0x9F, 0xBB]);
/// `IID_IMF2DBuffer2` (Windows 8 and on).
pub const IID_IMF2DBuffer2: GUID =
    guid(0x33ae_5ea6, 0x4316, 0x436f, [0x8d, 0xdd, 0xd7, 0x3d, 0x22, 0xf8, 0x29, 0xec]);
/// `MF2DBuffer_LockFlags_Read`.
pub const MF2DBUFFER_LOCKFLAGS_READ: u32 = 0x1;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// `MF_VERSION`: `MF_SDK_VERSION << 16 | MF_API_VERSION` for Windows 7 and on.
pub const MF_VERSION: u32 = 0x0002_0070;
/// `MFSTARTUP_LITE`: no sockets, which a file needs none of.
pub const MFSTARTUP_LITE: u32 = 0x1;

/// `COINIT_MULTITHREADED`.
pub const COINIT_MULTITHREADED: u32 = 0x0;
/// `RPC_E_CHANGED_MODE`: this thread already has COM, in the other apartment.
pub const RPC_E_CHANGED_MODE: HRESULT = -0x7FFE_FEFA; // 0x80010106

/// `MF_SOURCE_READER_FIRST_VIDEO_STREAM`.
pub const MF_SOURCE_READER_FIRST_VIDEO_STREAM: u32 = 0xFFFF_FFFC;
/// `MF_SOURCE_READER_ALL_STREAMS`.
pub const MF_SOURCE_READER_ALL_STREAMS: u32 = 0xFFFF_FFFE;
/// `MF_SOURCE_READER_MEDIASOURCE`.
pub const MF_SOURCE_READER_MEDIASOURCE: u32 = 0xFFFF_FFFF;

/// `MF_SOURCE_READERF_ERROR`.
pub const MF_SOURCE_READERF_ERROR: u32 = 0x1;
/// `MF_SOURCE_READERF_ENDOFSTREAM`.
pub const MF_SOURCE_READERF_ENDOFSTREAM: u32 = 0x2;
/// `MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED`.
pub const MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED: u32 = 0x10;
/// `MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED`.
pub const MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED: u32 = 0x20;

/// `VT_EMPTY`.
pub const VT_EMPTY: u16 = 0;
/// `VT_I8`.
pub const VT_I8: u16 = 20;
/// `VT_UI8`.
pub const VT_UI8: u16 = 21;

/// `LOAD_LIBRARY_SEARCH_SYSTEM32`: the system's copy and nobody else's.
pub const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

// ---------------------------------------------------------------------------
// Structures
// ---------------------------------------------------------------------------

/// `PROPVARIANT`, as far as this module looks into it: the type tag and one
/// 64-bit value.
///
/// The real union is larger than its largest scalar on a 64-bit target — a
/// counted array is a length and a pointer — so the tail is spelled out; an
/// out-parameter that is too short is a write past the end of a local.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PROPVARIANT {
    pub vt: u16,
    pub reserved: [u16; 3],
    /// `hVal` / `uhVal`.
    pub value: i64,
    #[cfg(target_pointer_width = "64")]
    pub rest: u64,
}

impl PROPVARIANT {
    /// `VT_EMPTY`, which is what an out-parameter starts as.
    pub const EMPTY: Self = Self {
        vt: VT_EMPTY,
        reserved: [0; 3],
        value: 0,
        #[cfg(target_pointer_width = "64")]
        rest: 0,
    };
}

/// `MFOffset`: a fixed-point number, sixteen bits each side of the point.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct MFOffset {
    pub fract: u16,
    pub value: i16,
}

/// `SIZE`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

/// `MFVideoArea`: the part of a decoded frame that is picture.
///
/// A codec works in blocks, so 1080 rows are decoded as 1088 and the last
/// eight are padding. This says which rectangle is meant to be seen.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct MFVideoArea {
    pub OffsetX: MFOffset,
    pub OffsetY: MFOffset,
    pub Area: SIZE,
}

// ---------------------------------------------------------------------------
// Interfaces
// ---------------------------------------------------------------------------

/// The root of every COM interface.
#[repr(C)]
pub struct IUnknown {
    pub vtable: *const IUnknownVtbl,
}

/// `IUnknown`'s three slots, which begin every table below.
#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface:
        unsafe extern "system" fn(*mut IUnknown, *const GUID, *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(*mut IUnknown) -> u32,
    pub Release: unsafe extern "system" fn(*mut IUnknown) -> u32,
}

/// `IMFAttributes` (mfobjects.h): a store of values keyed by GUID.
#[repr(C)]
pub struct IMFAttributes {
    pub vtable: *const IMFAttributesVtbl,
}

/// `IMFAttributes`' table: thirty methods after `IUnknown`'s three.
///
/// `IMFMediaType` and `IMFSample` both begin with all thirty-three, which is
/// why those tables embed this one rather than repeating it.
#[repr(C)]
pub struct IMFAttributesVtbl {
    pub QueryInterface: Slot,
    pub AddRef: Slot,
    pub Release: Slot,
    pub GetItem: Slot,
    pub GetItemType: Slot,
    pub CompareItem: Slot,
    pub Compare: Slot,
    /// Slot 7.
    pub GetUINT32: unsafe extern "system" fn(*mut IMFAttributes, *const GUID, *mut u32) -> HRESULT,
    /// Slot 8.
    pub GetUINT64: unsafe extern "system" fn(*mut IMFAttributes, *const GUID, *mut u64) -> HRESULT,
    pub GetDouble: Slot,
    pub GetGUID: Slot,
    pub GetStringLength: Slot,
    pub GetString: Slot,
    pub GetAllocatedString: Slot,
    pub GetBlobSize: Slot,
    /// Slot 15. Buffer, its size, and how much was written.
    pub GetBlob: unsafe extern "system" fn(
        *mut IMFAttributes,
        *const GUID,
        *mut u8,
        u32,
        *mut u32,
    ) -> HRESULT,
    pub GetAllocatedBlob: Slot,
    pub GetUnknown: Slot,
    pub SetItem: Slot,
    pub DeleteItem: Slot,
    pub DeleteAllItems: Slot,
    /// Slot 21.
    pub SetUINT32: unsafe extern "system" fn(*mut IMFAttributes, *const GUID, u32) -> HRESULT,
    pub SetUINT64: Slot,
    pub SetDouble: Slot,
    /// Slot 24.
    pub SetGUID: unsafe extern "system" fn(*mut IMFAttributes, *const GUID, *const GUID) -> HRESULT,
    pub SetString: Slot,
    pub SetBlob: Slot,
    pub SetUnknown: Slot,
    pub LockStore: Slot,
    pub UnlockStore: Slot,
    pub GetCount: Slot,
    pub GetItemByIndex: Slot,
    pub CopyAllItems: Slot,
}

/// `IMFMediaType` (mfobjects.h): attributes that describe a format.
#[repr(C)]
pub struct IMFMediaType {
    pub vtable: *const IMFMediaTypeVtbl,
}

/// `IMFMediaType`'s table: `IMFAttributes`, then five of its own.
#[repr(C)]
pub struct IMFMediaTypeVtbl {
    pub attributes: IMFAttributesVtbl,
    pub GetMajorType: Slot,
    pub IsCompressedFormat: Slot,
    pub IsEqual: Slot,
    pub GetRepresentation: Slot,
    pub FreeRepresentation: Slot,
}

/// `IMFSample` (mfobjects.h): one frame, as buffers with a time on them.
#[repr(C)]
pub struct IMFSample {
    pub vtable: *const IMFSampleVtbl,
}

/// `IMFSample`'s table: `IMFAttributes`, then fourteen of its own.
#[repr(C)]
pub struct IMFSampleVtbl {
    pub attributes: IMFAttributesVtbl,
    pub GetSampleFlags: Slot,
    pub SetSampleFlags: Slot,
    pub GetSampleTime: Slot,
    pub SetSampleTime: Slot,
    pub GetSampleDuration: Slot,
    pub SetSampleDuration: Slot,
    pub GetBufferCount: Slot,
    pub GetBufferByIndex: Slot,
    /// Slot 41. The sample's one buffer, or a copy of all of them as one.
    pub ConvertToContiguousBuffer:
        unsafe extern "system" fn(*mut IMFSample, *mut *mut IMFMediaBuffer) -> HRESULT,
    pub AddBuffer: Slot,
    pub RemoveBufferByIndex: Slot,
    pub RemoveAllBuffers: Slot,
    pub GetTotalLength: Slot,
    pub CopyToBuffer: Slot,
}

/// `IMFMediaBuffer` (mfobjects.h): a block of memory.
#[repr(C)]
pub struct IMFMediaBuffer {
    pub vtable: *const IMFMediaBufferVtbl,
}

/// `IMFMediaBuffer`'s table.
#[repr(C)]
pub struct IMFMediaBufferVtbl {
    pub QueryInterface: Slot,
    pub AddRef: Slot,
    pub Release: Slot,
    /// Slot 3. The memory, how much there could be, and how much there is.
    pub Lock:
        unsafe extern "system" fn(*mut IMFMediaBuffer, *mut *mut u8, *mut u32, *mut u32) -> HRESULT,
    /// Slot 4.
    pub Unlock: unsafe extern "system" fn(*mut IMFMediaBuffer) -> HRESULT,
    pub GetCurrentLength: Slot,
    pub SetCurrentLength: Slot,
    pub GetMaxLength: Slot,
}

/// `IMF2DBuffer` (mfobjects.h): the same memory, as rows.
#[repr(C)]
pub struct IMF2DBuffer {
    pub vtable: *const IMF2DBufferVtbl,
}

/// `IMF2DBuffer`'s table.
#[repr(C)]
pub struct IMF2DBufferVtbl {
    pub QueryInterface: Slot,
    pub AddRef: Slot,
    pub Release: Slot,
    /// Slot 3. The first byte of the **top** row, and the distance from one
    /// row to the next — negative when the image is stored bottom-up.
    pub Lock2D: unsafe extern "system" fn(*mut IMF2DBuffer, *mut *mut u8, *mut i32) -> HRESULT,
    /// Slot 4.
    pub Unlock2D: unsafe extern "system" fn(*mut IMF2DBuffer) -> HRESULT,
    pub GetScanline0AndPitch: Slot,
    pub IsContiguousFormat: Slot,
    pub GetContiguousLength: Slot,
    pub ContiguousCopyTo: Slot,
    pub ContiguousCopyFrom: Slot,
}

/// `IMF2DBuffer2` (mfobjects.h): rows, and the extent of the memory they are in.
#[repr(C)]
pub struct IMF2DBuffer2 {
    pub vtable: *const IMF2DBuffer2Vtbl,
}

/// `IMF2DBuffer2`'s table: `IMF2DBuffer`'s, then two of its own.
#[repr(C)]
pub struct IMF2DBuffer2Vtbl {
    pub base: IMF2DBufferVtbl,
    /// Slot 10. Flags; then the top row and the pitch, as `Lock2D` gives them,
    /// and the first byte and length of the whole buffer they lie in.
    pub Lock2DSize: unsafe extern "system" fn(
        *mut IMF2DBuffer2,
        u32,
        *mut *mut u8,
        *mut i32,
        *mut *mut u8,
        *mut u32,
    ) -> HRESULT,
    pub Copy2DTo: Slot,
}

/// `IMFSourceReader` (mfreadwrite.h): a file, as decoded samples in order.
#[repr(C)]
pub struct IMFSourceReader {
    pub vtable: *const IMFSourceReaderVtbl,
}

/// `IMFSourceReader`'s table.
#[repr(C)]
pub struct IMFSourceReaderVtbl {
    pub QueryInterface: Slot,
    pub AddRef: Slot,
    pub Release: Slot,
    pub GetStreamSelection: Slot,
    /// Slot 4. Stream index, selected.
    pub SetStreamSelection: unsafe extern "system" fn(*mut IMFSourceReader, u32, i32) -> HRESULT,
    pub GetNativeMediaType: Slot,
    /// Slot 6.
    pub GetCurrentMediaType:
        unsafe extern "system" fn(*mut IMFSourceReader, u32, *mut *mut IMFMediaType) -> HRESULT,
    /// Slot 7. Stream index, reserved (null), the type.
    pub SetCurrentMediaType: unsafe extern "system" fn(
        *mut IMFSourceReader,
        u32,
        *mut u32,
        *mut IMFMediaType,
    ) -> HRESULT,
    /// Slot 8. The time format ([`GUID_NULL`]) and the position.
    pub SetCurrentPosition:
        unsafe extern "system" fn(*mut IMFSourceReader, *const GUID, *const PROPVARIANT) -> HRESULT,
    /// Slot 9. Stream index, control flags; then out: the stream that
    /// answered, what happened, the sample's time, and the sample — which is
    /// null at the end of the stream and for a gap.
    pub ReadSample: unsafe extern "system" fn(
        *mut IMFSourceReader,
        u32,
        u32,
        *mut u32,
        *mut u32,
        *mut i64,
        *mut *mut IMFSample,
    ) -> HRESULT,
    pub Flush: Slot,
    pub GetServiceForStream: Slot,
    /// Slot 12. Stream index (or the media source), the attribute, the value.
    pub GetPresentationAttribute: unsafe extern "system" fn(
        *mut IMFSourceReader,
        u32,
        *const GUID,
        *mut PROPVARIANT,
    ) -> HRESULT,
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// The shapes of the five functions found by name (mfapi.h, mfreadwrite.h).
pub mod Entry {
    use super::{HRESULT, IMFAttributes, IMFMediaType, IMFSourceReader};

    /// `MFStartup(Version, dwFlags)`.
    pub type MFStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
    /// `MFShutdown()`.
    pub type MFShutdown = unsafe extern "system" fn() -> HRESULT;
    /// `MFCreateAttributes(ppMFAttributes, cInitialSize)`.
    pub type MFCreateAttributes =
        unsafe extern "system" fn(*mut *mut IMFAttributes, u32) -> HRESULT;
    /// `MFCreateMediaType(ppMFType)`.
    pub type MFCreateMediaType = unsafe extern "system" fn(*mut *mut IMFMediaType) -> HRESULT;
    /// `MFCreateSourceReaderFromURL(pwszURL, pAttributes, ppSourceReader)`.
    pub type MFCreateSourceReaderFromURL = unsafe extern "system" fn(
        *const u16,
        *mut IMFAttributes,
        *mut *mut IMFSourceReader,
    ) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

// `ole32` is part of every Windows there is, so these two are ordinary imports.
#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, model: u32) -> HRESULT;
    pub fn CoUninitialize();
    pub fn PropVariantClear(value: *mut PROPVARIANT) -> HRESULT;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn every_table_is_as_long_as_its_header_says() {
        // A table that is one slot short calls the right methods and is still
        // wrong; one that is a slot long in the middle calls the wrong ones.
        // The counts are the headers': `IUnknown`'s three, then each
        // interface's own.
        let word = size_of::<Slot>();
        assert_eq!(size_of::<IUnknownVtbl>(), 3 * word);
        assert_eq!(size_of::<IMFAttributesVtbl>(), (3 + 30) * word);
        assert_eq!(size_of::<IMFMediaTypeVtbl>(), (3 + 30 + 5) * word);
        assert_eq!(size_of::<IMFSampleVtbl>(), (3 + 30 + 14) * word);
        assert_eq!(size_of::<IMFMediaBufferVtbl>(), (3 + 5) * word);
        assert_eq!(size_of::<IMF2DBufferVtbl>(), (3 + 7) * word);
        assert_eq!(size_of::<IMF2DBuffer2Vtbl>(), (3 + 7 + 2) * word);
        assert_eq!(size_of::<IMFSourceReaderVtbl>(), (3 + 10) * word);
    }

    #[test]
    fn the_methods_that_are_called_are_where_the_headers_put_them() {
        // `offset_of!` is the compile-time form of reading down the header
        // and counting, for exactly the slots a mistake would be called through.
        let word = size_of::<Slot>();
        assert_eq!(offset_of!(IMFAttributesVtbl, GetUINT32), 7 * word);
        assert_eq!(offset_of!(IMFAttributesVtbl, GetUINT64), 8 * word);
        assert_eq!(offset_of!(IMFAttributesVtbl, GetBlob), 15 * word);
        assert_eq!(offset_of!(IMFAttributesVtbl, SetUINT32), 21 * word);
        assert_eq!(offset_of!(IMFAttributesVtbl, SetGUID), 24 * word);
        assert_eq!(offset_of!(IMFSampleVtbl, ConvertToContiguousBuffer), 41 * word);
        assert_eq!(offset_of!(IMFMediaBufferVtbl, Lock), 3 * word);
        assert_eq!(offset_of!(IMFMediaBufferVtbl, Unlock), 4 * word);
        assert_eq!(offset_of!(IMF2DBufferVtbl, Lock2D), 3 * word);
        assert_eq!(offset_of!(IMF2DBufferVtbl, Unlock2D), 4 * word);
        assert_eq!(offset_of!(IMF2DBuffer2Vtbl, Lock2DSize), 10 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, SetStreamSelection), 4 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, GetCurrentMediaType), 6 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, SetCurrentMediaType), 7 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, SetCurrentPosition), 8 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, ReadSample), 9 * word);
        assert_eq!(offset_of!(IMFSourceReaderVtbl, GetPresentationAttribute), 12 * word);
    }

    #[test]
    fn the_structures_are_the_sizes_the_system_writes() {
        // Both are out-parameters: a `PROPVARIANT` the system fills, and a
        // blob it copies an `MFVideoArea` into. Too small is a write past the
        // end of a local.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<PROPVARIANT>(), 24);
        #[cfg(target_pointer_width = "32")]
        assert_eq!(size_of::<PROPVARIANT>(), 16);
        assert_eq!(size_of::<MFVideoArea>(), 16);
        assert_eq!(size_of::<GUID>(), 16);
    }

    #[test]
    fn a_media_subtype_is_its_format_in_the_fixed_guid() {
        // 00000016-0000-0010-8000-00AA00389B71, which is what a search for
        // `MFVideoFormat_RGB32` finds.
        assert_eq!(MFVideoFormat_RGB32.data1, 22);
        assert_eq!(MFVideoFormat_RGB32.data2, 0x0000);
        assert_eq!(MFVideoFormat_RGB32.data3, 0x0010);
        assert_eq!(MFVideoFormat_RGB32.data4, MFMediaType_Video.data4);
        // And the major type is the FOURCC `vids`, little-endian.
        assert_eq!(MFMediaType_Video.data1.to_le_bytes(), *b"vids");
    }

    #[test]
    fn the_named_codes_are_the_ones_the_headers_print() {
        assert_eq!(RPC_E_CHANGED_MODE as u32, 0x8001_0106);
        assert_eq!(MF_VERSION, (0x0002 << 16) | 0x0070);
    }
}
