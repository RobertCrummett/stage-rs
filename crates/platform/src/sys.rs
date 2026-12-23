//! Hand-written Win32 declarations.
//!
//! ADR-0001 forbids third-party crates, including binding-only ones, so every
//! operating-system entry point the project uses is declared here directly
//! against the SDK headers. These are *declarations*, not logic: nothing in
//! this module does anything except describe an ABI.
//!
//! This is one of only two modules in the workspace permitted `unsafe` (the
//! other is `stage-render-d3d11`). Everything else in the project carries
//! `#![forbid(unsafe_code)]`, which is what makes ADR-0011's claim — that the
//! compiler guarantees no other crate contains platform-specific code — true
//! rather than aspirational.
//!
//! # Elsewhere than Windows
//!
//! The types and constants compile on any system, because [`crate::event`]'s
//! translation is pure arithmetic on them and is tested everywhere. The
//! `extern` blocks do not: each names a Windows library for the linker, which
//! another system's linker would look for and not find.
//!
//! # A note on `isize` versus `i32`
//!
//! `LPARAM`, `LRESULT` and the `SetWindowLongPtrW` family are pointer-sized.
//! Declaring them as `i32` builds fine on a 32-bit target and silently
//! truncates pointers on a 64-bit one, so they are `isize` throughout.

#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;

// ---------------------------------------------------------------------------
// Handle and primitive types
// ---------------------------------------------------------------------------

/// A window handle.
pub type HWND = *mut c_void;
/// A module instance handle.
pub type HINSTANCE = *mut c_void;
/// A menu handle.
pub type HMENU = *mut c_void;
/// An icon handle.
pub type HICON = *mut c_void;
/// A cursor handle.
pub type HCURSOR = *mut c_void;
/// A brush handle.
pub type HBRUSH = *mut c_void;
/// A DPI awareness context handle, used as an opaque sentinel value.
pub type DPI_AWARENESS_CONTEXT = isize;
/// A window procedure.
pub type WNDPROC = unsafe extern "system" fn(HWND, u32, usize, isize) -> isize;

// ---------------------------------------------------------------------------
// Structures
// ---------------------------------------------------------------------------

/// A cursor's or an icon's hot spot and pictures, from `GetIconInfo`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ICONINFO {
    /// Whether it is an icon rather than a cursor.
    pub fIcon: i32,
    /// The hot spot, across.
    pub xHotspot: u32,
    /// The hot spot, down.
    pub yHotspot: u32,
    /// The mask: for a monochrome cursor, the AND mask over the XOR mask.
    pub hbmMask: *mut c_void,
    /// The colour picture, or null for a monochrome cursor.
    pub hbmColor: *mut c_void,
}

/// A bitmap's dimensions, from `GetObjectW`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BITMAP {
    /// Always 0.
    pub bmType: i32,
    /// Width in pixels.
    pub bmWidth: i32,
    /// Height in pixels.
    pub bmHeight: i32,
    /// Bytes per row.
    pub bmWidthBytes: i32,
    /// Colour planes.
    pub bmPlanes: u16,
    /// Bits per pixel.
    pub bmBitsPixel: u16,
    /// The bits, for a DIB section only.
    pub bmBits: *mut c_void,
}

/// What `TrackMouseEvent` is asked to report, and for which window.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TRACKMOUSEEVENT {
    /// Size of the structure, in bytes.
    pub cbSize: u32,
    /// What to report: `TME_LEAVE`.
    pub dwFlags: u32,
    /// The window to report it for.
    pub hwndTrack: HWND,
    /// Hover time, unused here.
    pub dwHoverTime: u32,
}

/// A screen coordinate pair.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct POINT {
    /// Horizontal coordinate.
    pub x: i32,
    /// Vertical coordinate.
    pub y: i32,
}

/// A rectangle, stored as edges rather than origin and size.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RECT {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge, exclusive.
    pub right: i32,
    /// Bottom edge, exclusive.
    pub bottom: i32,
}

impl RECT {
    /// The width.
    #[inline]
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    /// The height.
    #[inline]
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
}

/// A window class registration.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WNDCLASSEXW {
    /// Size of this structure in bytes. Must be set before registering.
    pub cbSize: u32,
    /// Class style flags.
    pub style: u32,
    /// The window procedure.
    pub lpfnWndProc: Option<WNDPROC>,
    /// Extra bytes to allocate following the class structure.
    pub cbClsExtra: i32,
    /// Extra bytes to allocate following the window instance.
    pub cbWndExtra: i32,
    /// The owning module.
    pub hInstance: HINSTANCE,
    /// Class icon.
    pub hIcon: HICON,
    /// Class cursor.
    pub hCursor: HCURSOR,
    /// Background brush.
    pub hbrBackground: HBRUSH,
    /// Menu resource name.
    pub lpszMenuName: *const u16,
    /// Class name.
    pub lpszClassName: *const u16,
    /// Small class icon.
    pub hIconSm: HICON,
}

impl Default for WNDCLASSEXW {
    /// An all-zero class.
    ///
    /// Written out rather than derived because raw pointers have no `Default`.
    /// It exists for `GetClassInfoExW`, which fills every field including
    /// `cbSize` and so wants nothing set going in. Registering one of these
    /// would fail, which is correct: every call site that registers sets
    /// `cbSize` and a window procedure explicitly.
    fn default() -> Self {
        Self {
            cbSize: 0,
            style: 0,
            lpfnWndProc: None,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: core::ptr::null_mut(),
            hIcon: core::ptr::null_mut(),
            hCursor: core::ptr::null_mut(),
            hbrBackground: core::ptr::null_mut(),
            lpszMenuName: core::ptr::null(),
            lpszClassName: core::ptr::null(),
            hIconSm: core::ptr::null_mut(),
        }
    }
}

/// A queued window message.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MSG {
    /// Target window.
    pub hwnd: HWND,
    /// Message identifier.
    pub message: u32,
    /// First parameter.
    pub wParam: usize,
    /// Second parameter.
    pub lParam: isize,
    /// Time the message was posted.
    pub time: u32,
    /// Cursor position when the message was posted.
    pub pt: POINT,
}

/// A handle to a display.
pub type HMONITOR = *mut c_void;

/// What `GetMonitorInfoW` reports about a display.
///
/// `cbSize` must be set before the call: it is how the API knows whether it was
/// handed this structure or the longer `MONITORINFOEX`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MONITORINFO {
    /// The size of this structure, in bytes.
    pub cbSize: u32,
    /// The whole display, in virtual-screen coordinates.
    pub rcMonitor: RECT,
    /// The part of it not covered by the taskbar.
    pub rcWork: RECT,
    /// Flags; `MONITORINFOF_PRIMARY` is the only one defined.
    pub dwFlags: u32,
}

/// Creation parameters, delivered with `WM_NCCREATE`.
///
/// Only `lpCreateParams` is read, but the whole structure must be declared so
/// the field lands at the right offset.
#[repr(C)]
pub struct CREATESTRUCTW {
    /// The pointer passed as the final argument to `CreateWindowExW`.
    pub lpCreateParams: *mut c_void,
    /// The owning module.
    pub hInstance: HINSTANCE,
    /// The menu.
    pub hMenu: HMENU,
    /// The parent window.
    pub hwndParent: HWND,
    /// Height.
    pub cy: i32,
    /// Width.
    pub cx: i32,
    /// Vertical position.
    pub y: i32,
    /// Horizontal position.
    pub x: i32,
    /// Window style.
    pub style: i32,
    /// Window name.
    pub lpszName: *const u16,
    /// Class name.
    pub lpszClass: *const u16,
    /// Extended style.
    pub dwExStyle: u32,
}

// ---------------------------------------------------------------------------
// Window messages
// ---------------------------------------------------------------------------

/// Sent before the non-client area is created; carries `CREATESTRUCTW`.
pub const WM_NCCREATE: u32 = 0x0081;
/// Sent when the window is being destroyed.
pub const WM_DESTROY: u32 = 0x0002;
/// Sent when the client area size changed.
pub const WM_SIZE: u32 = 0x0005;
/// `WM_SIZE`'s `wParam` for "the window was minimised", whose size is 0x0.
pub const SIZE_MINIMIZED: usize = 1;
/// Sent when the window gains keyboard focus.
pub const WM_SETFOCUS: u32 = 0x0007;
/// Sent when the window loses keyboard focus.
pub const WM_KILLFOCUS: u32 = 0x0008;
/// Sent when the user asks to close the window.
pub const WM_CLOSE: u32 = 0x0010;
/// Posted to end the message loop.
pub const WM_QUIT: u32 = 0x0012;
/// A non-system key went down.
pub const WM_KEYDOWN: u32 = 0x0100;
/// A non-system key came up.
pub const WM_KEYUP: u32 = 0x0101;
/// A system key (alt combination) went down.
pub const WM_SYSKEYDOWN: u32 = 0x0104;
/// A system key came up.
pub const WM_SYSKEYUP: u32 = 0x0105;
/// A command from the window menu, or from one of the keys that stand for it.
pub const WM_SYSCOMMAND: u32 = 0x0112;
/// `WM_SYSCOMMAND`'s "the keyboard asked for the menu": alt or F10 alone, with
/// a character of nought, or alt and the character that opens an item.
///
/// The low four bits of `wParam` are the system's own, so it is compared after
/// masking them off (`wParam & 0xFFF0`), as the documentation says.
pub const SC_KEYMENU: usize = 0xF100;
/// A timer elapsed.
pub const WM_TIMER: u32 = 0x0113;
/// The mouse moved.
pub const WM_MOUSEMOVE: u32 = 0x0200;
/// Left button down.
pub const WM_LBUTTONDOWN: u32 = 0x0201;
/// Left button up.
pub const WM_LBUTTONUP: u32 = 0x0202;
/// Right button down.
pub const WM_RBUTTONDOWN: u32 = 0x0204;
/// Right button up.
pub const WM_RBUTTONUP: u32 = 0x0205;
/// Middle button down.
pub const WM_MBUTTONDOWN: u32 = 0x0207;
/// Middle button up.
pub const WM_MBUTTONUP: u32 = 0x0208;
/// The wheel turned.
pub const WM_MOUSEWHEEL: u32 = 0x020A;
/// The mouse capture was taken away.
pub const WM_CAPTURECHANGED: u32 = 0x0215;
/// The wheel was tilted sideways.
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
/// A modal move/resize loop is starting.
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
/// A modal move/resize loop has ended.
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
/// The window moved to a display with a different scale factor.
pub const WM_DPICHANGED: u32 = 0x02E0;

// ---------------------------------------------------------------------------
// Virtual key codes
// ---------------------------------------------------------------------------

/// Backspace.
pub const VK_BACK: u32 = 0x08;
/// Tab.
pub const VK_TAB: u32 = 0x09;
/// Return.
pub const VK_RETURN: u32 = 0x0D;
/// Either shift key.
pub const VK_SHIFT: u32 = 0x10;
/// Either control key.
pub const VK_CONTROL: u32 = 0x11;
/// Either alt key.
pub const VK_MENU: u32 = 0x12;
/// Escape.
pub const VK_ESCAPE: u32 = 0x1B;
/// Space bar.
pub const VK_SPACE: u32 = 0x20;
/// Page up.
pub const VK_PRIOR: u32 = 0x21;
/// Page down.
pub const VK_NEXT: u32 = 0x22;
/// End.
pub const VK_END: u32 = 0x23;
/// Home.
pub const VK_HOME: u32 = 0x24;
/// Left arrow.
pub const VK_LEFT: u32 = 0x25;
/// Up arrow.
pub const VK_UP: u32 = 0x26;
/// Right arrow.
pub const VK_RIGHT: u32 = 0x27;
/// Down arrow.
pub const VK_DOWN: u32 = 0x28;
/// Left shift.
pub const VK_LSHIFT: u32 = 0xA0;
/// Right shift.
pub const VK_RSHIFT: u32 = 0xA1;
/// Left control.
pub const VK_LCONTROL: u32 = 0xA2;
/// Right control.
pub const VK_RCONTROL: u32 = 0xA3;
/// Left alt.
pub const VK_LMENU: u32 = 0xA4;
/// Right alt.
pub const VK_RMENU: u32 = 0xA5;

// ---------------------------------------------------------------------------
// Styles and flags
// ---------------------------------------------------------------------------

/// Redraw the whole window when the width changes.
pub const CS_HREDRAW: u32 = 0x0002;
/// Redraw the whole window when the height changes.
pub const CS_VREDRAW: u32 = 0x0001;
/// A resizable window with a title bar, system menu and min/max buttons.
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
/// Let the system choose the position or size.
pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
/// Show the window in its current size and position.
pub const SW_SHOW: i32 = 5;
/// Show a window without activating it: whatever had the keyboard keeps it.
pub const SW_SHOWNA: i32 = 8;
/// The standard arrow cursor, as a resource ordinal.
pub const IDC_ARROW: u32 = 32512;
/// The crosshair cursor, as a resource ordinal.
pub const IDC_CROSS: u32 = 32515;
/// `WM_MOUSELEAVE`: the pointer left the client area, after `TrackMouseEvent`
/// asked to be told.
pub const WM_MOUSELEAVE: u32 = 0x02A3;
/// `TrackMouseEvent`'s flag for being told when the pointer leaves.
pub const TME_LEAVE: u32 = 0x0000_0002;
/// Window data slot holding the user pointer.
pub const GWLP_USERDATA: i32 = -21;
/// Remove the message from the queue after peeking.
pub const PM_REMOVE: u32 = 0x0001;
/// Do not activate the window when repositioning it.
pub const SWP_NOACTIVATE: u32 = 0x0010;
/// Do not change the Z order when repositioning.
pub const SWP_NOZORDER: u32 = 0x0004;
/// Keep the current position when resizing.
pub const SWP_NOMOVE: u32 = 0x0002;
/// Apply a changed frame style, sending `WM_NCCALCSIZE`.
///
/// Required after `SetWindowLongPtrW(GWL_STYLE, ..)`: without it the window
/// keeps drawing the frame it no longer has, which is the classic
/// half-fullscreen window with a ghost title bar.
pub const SWP_FRAMECHANGED: u32 = 0x0020;

/// Shift is held, in a mouse message's `wParam`.
pub const MK_SHIFT: u32 = 0x0004;
/// Control is held, in a mouse message's `wParam`.
pub const MK_CONTROL: u32 = 0x0008;
/// Raw input has arrived (`RegisterRawInputDevices`).
pub const WM_INPUT: u32 = 0x00FF;
/// Raw input for this window even when it does not have the keyboard.
pub const RIDEV_INPUTSINK: u32 = 0x0000_0100;
/// `GetRawInputData`: the whole record.
pub const RID_INPUT: u32 = 0x1000_0003;
/// A raw record from a keyboard.
pub const RIM_TYPEKEYBOARD: u32 = 1;
/// A raw record from a mouse.
pub const RIM_TYPEMOUSE: u32 = 0;
/// A raw record from another HID device: a touchpad's reports.
pub const RIM_TYPEHID: u32 = 2;
/// `GetRawInputData`: the head of the record only.
pub const RID_HEADER: u32 = 0x1000_0005;
/// `GetRawInputDeviceInfoW`: the device's name.
pub const RIDI_DEVICENAME: u32 = 0x2000_0007;
/// A raw mouse record's button flag: the wheel turned.
pub const RI_MOUSE_WHEEL: u16 = 0x0400;
/// A raw keyboard record's flag: the key went up.
pub const RI_KEY_BREAK: u16 = 1;

/// A window with no border and no title bar.
///
/// What borderless fullscreen is made of. `WS_VISIBLE` is kept alongside it so
/// that swapping the style does not hide the window.
pub const WS_POPUP: u32 = 0x8000_0000;
/// The window is on screen.
pub const WS_VISIBLE: u32 = 0x1000_0000;
/// A window inside another window's client area.
pub const WS_CHILD: u32 = 0x4000_0000;
/// Siblings do not paint over each other.
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
/// `WM_NCHITTEST`: which part of the window the pointer is over.
pub const WM_NCHITTEST: u32 = 0x0084;
/// `WM_NCHITTEST`'s answer for "not me -- ask the window underneath".
pub const HTTRANSPARENT: isize = -1;
/// `WM_NCHITTEST`'s answer for the client area, and what `WM_SETCURSOR`
/// carries in its low word when the pointer is over it.
pub const HTCLIENT: isize = 1;
/// `WM_SETCURSOR`: the pointer is over the window; set its shape. Answering 1
/// says the window has, and nothing else should.
pub const WM_SETCURSOR: u32 = 0x0020;
/// The system asks whether to erase the background before painting.
pub const WM_ERASEBKGND: u32 = 0x0014;
/// Window data slot holding the window style.
pub const GWL_STYLE: i32 = -16;
/// Ask for the primary monitor when the window is on none of them.
pub const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
/// Ask for the nearest monitor when the window is on none of them.
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
/// `MonitorFromRect` answers null for a rectangle that touches no display,
/// which is the question [`crate::on_a_display`] asks.
pub const MONITOR_DEFAULTTONULL: u32 = 0;

/// Per-monitor DPI awareness, version 2. See ADR-0002.
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: DPI_AWARENESS_CONTEXT = -4;

/// A device context handle.
pub type HDC = *mut c_void;

/// The header of a device-independent bitmap.
///
/// A negative `biHeight` means the rows run top-down, which is how every
/// rasteriser in this project stores them. Leaving it positive silently
/// presents every frame upside down.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct BITMAPINFOHEADER {
    /// Size of this structure in bytes.
    pub biSize: u32,
    /// Width in pixels.
    pub biWidth: i32,
    /// Height in pixels; negative for a top-down bitmap.
    pub biHeight: i32,
    /// Number of planes; always 1.
    pub biPlanes: u16,
    /// Bits per pixel.
    pub biBitCount: u16,
    /// Compression; [`BI_RGB`] for uncompressed.
    pub biCompression: u32,
    /// Image size in bytes; may be 0 for [`BI_RGB`].
    pub biSizeImage: u32,
    /// Horizontal resolution, pixels per metre.
    pub biXPelsPerMeter: i32,
    /// Vertical resolution, pixels per metre.
    pub biYPelsPerMeter: i32,
    /// Number of palette entries used.
    pub biClrUsed: u32,
    /// Number of palette entries required.
    pub biClrImportant: u32,
}

/// A bitmap header plus its colour table.
///
/// The colour table is empty for 32-bit [`BI_RGB`] bitmaps, but the parameter
/// is typed as a `BITMAPINFO` and the struct must be laid out as one.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct BITMAPINFO {
    /// The header.
    pub bmiHeader: BITMAPINFOHEADER,
    /// The colour table; unused at 32 bits per pixel.
    pub bmiColors: [u32; 3],
}

/// The header of a device-independent bitmap that says where each channel is,
/// alpha included: what a cursor made from a picture with transparency needs,
/// since a plain [`BITMAPINFOHEADER`] at 32 bits leaves the fourth byte unused.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct BITMAPV5HEADER {
    /// Size of this structure in bytes.
    pub bV5Size: u32,
    /// Width in pixels.
    pub bV5Width: i32,
    /// Height in pixels; negative for a top-down bitmap.
    pub bV5Height: i32,
    /// Number of planes; always 1.
    pub bV5Planes: u16,
    /// Bits per pixel.
    pub bV5BitCount: u16,
    /// Compression; [`BI_BITFIELDS`] with the masks below.
    pub bV5Compression: u32,
    /// Image size in bytes; may be 0.
    pub bV5SizeImage: u32,
    /// Horizontal resolution, pixels per metre.
    pub bV5XPelsPerMeter: i32,
    /// Vertical resolution, pixels per metre.
    pub bV5YPelsPerMeter: i32,
    /// Number of palette entries used.
    pub bV5ClrUsed: u32,
    /// Number of palette entries required.
    pub bV5ClrImportant: u32,
    /// Which bits are red.
    pub bV5RedMask: u32,
    /// Which bits are green.
    pub bV5GreenMask: u32,
    /// Which bits are blue.
    pub bV5BlueMask: u32,
    /// Which bits are alpha.
    pub bV5AlphaMask: u32,
    /// The colour space; 0 for calibrated RGB.
    pub bV5CSType: u32,
    /// The colour space's end points, unused here.
    pub bV5Endpoints: [i32; 9],
    /// Red gamma, unused here.
    pub bV5GammaRed: u32,
    /// Green gamma, unused here.
    pub bV5GammaGreen: u32,
    /// Blue gamma, unused here.
    pub bV5GammaBlue: u32,
    /// Rendering intent, unused here.
    pub bV5Intent: u32,
    /// Offset of profile data, unused here.
    pub bV5ProfileData: u32,
    /// Size of profile data, unused here.
    pub bV5ProfileSize: u32,
    /// Reserved; zero.
    pub bV5Reserved: u32,
}

/// Which devices a window takes raw input from (`RegisterRawInputDevices`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RAWINPUTDEVICE {
    /// The HID usage page: 1, generic desktop.
    pub usUsagePage: u16,
    /// The HID usage: 6, a keyboard.
    pub usUsage: u16,
    /// How: [`RIDEV_INPUTSINK`] for input while another window has the keyboard.
    pub dwFlags: u32,
    /// The window it goes to.
    pub hwndTarget: HWND,
}

/// The head of a raw input record.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RAWINPUTHEADER {
    /// What made it: [`RIM_TYPEKEYBOARD`] for a keyboard.
    pub dwType: u32,
    /// The record's size in bytes.
    pub dwSize: u32,
    /// The device it came from -- null for input a program injected.
    pub hDevice: *mut c_void,
    /// The `wParam` of the `WM_INPUT` it came in.
    pub wParam: usize,
}

/// A raw input record from a keyboard: its head, then the key.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RAWKEYBOARD_INPUT {
    /// The head.
    pub header: RAWINPUTHEADER,
    /// The scan code.
    pub MakeCode: u16,
    /// [`RI_KEY_BREAK`] when the key went up.
    pub Flags: u16,
    /// Reserved.
    pub Reserved: u16,
    /// The virtual key.
    pub VKey: u16,
    /// The window message it would be.
    pub Message: u32,
    /// Device-specific extra information.
    pub ExtraInformation: u32,
}

/// An uncompressed bitmap.
pub const BI_RGB: u32 = 0;
/// An uncompressed bitmap whose channels are where its masks say.
pub const BI_BITFIELDS: u32 = 3;
/// Colour table entries are literal RGB values rather than palette indices.
pub const DIB_RGB_COLORS: u32 = 0;
/// Raster operation: copy the source directly.
pub const SRCCOPY: u32 = 0x00CC_0020;
/// `StretchDIBits` returned failure.
///
/// The SDK defines `GDI_ERROR` as `0xFFFFFFFF`, which is `-1` in the signed
/// return this is compared against. It was **zero** here for most of the
/// project's life, and zero is a value `StretchDIBits` returns legitimately:
/// it answers with the number of scan lines it copied, and a destination
/// rectangle that is entirely clipped copies none of them. So the old constant
/// turned a frame that arrived intact into an error and let a genuine failure
/// through unreported, which is the wrong way round twice.
pub const GDI_ERROR: i32 = -1;

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------

// These are transcriptions of documented Win32 entry points; the authoritative
// reference is the SDK header and MSDN, so per-function doc comments here would
// only restate the name. `missing_docs` is allowed on the blocks for that
// reason, and nowhere else in the workspace.
#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    pub safe fn SetProcessDpiAwarenessContext(value: DPI_AWARENESS_CONTEXT) -> i32;
    pub fn RegisterClassExW(class: *const WNDCLASSEXW) -> u16;
    pub fn UnregisterClassW(class: *const u16, instance: HINSTANCE) -> i32;
    #[allow(clippy::too_many_arguments)]
    pub fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    pub fn DestroyWindow(hwnd: HWND) -> i32;
    pub safe fn PostQuitMessage(exit_code: i32);
    pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> i32;
    pub fn SendMessageW(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    pub fn GetClassInfoExW(instance: HINSTANCE, class: *const u16, out: *mut WNDCLASSEXW) -> i32;
    pub fn PeekMessageW(
        msg: *mut MSG,
        hwnd: HWND,
        filter_min: u32,
        filter_max: u32,
        remove: u32,
    ) -> i32;
    pub fn TranslateMessage(msg: *const MSG) -> i32;
    pub fn DispatchMessageW(msg: *const MSG) -> isize;
    pub fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    pub fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    pub fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    pub fn IsWindowVisible(hwnd: HWND) -> i32;
    pub fn GetDesktopWindow() -> HWND;
    pub fn GetForegroundWindow() -> HWND;
    pub fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    pub fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> i32;
    pub fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    pub fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HCURSOR;
    pub fn TrackMouseEvent(track: *mut TRACKMOUSEEVENT) -> i32;
    pub fn GetIconInfo(icon: HCURSOR, info: *mut ICONINFO) -> i32;
    pub fn CreateIconIndirect(info: *const ICONINFO) -> HICON;
    pub fn RegisterRawInputDevices(devices: *const RAWINPUTDEVICE, count: u32, size: u32) -> i32;
    pub fn GetRawInputData(
        raw: *mut c_void,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
        header: u32,
    ) -> u32;
    pub fn GetRawInputDeviceInfoW(
        device: *mut c_void,
        command: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> u32;
    pub fn GetMessageExtraInfo() -> isize;
    pub fn GetMessageTime() -> i32;
    pub fn DestroyIcon(icon: HICON) -> i32;
    pub fn GetDpiForSystem() -> u32;
    pub fn SetCursor(cursor: HCURSOR) -> HCURSOR;
    pub fn GetCursor() -> HCURSOR;
    pub fn GetCursorPos(point: *mut POINT) -> i32;
    pub fn SetCursorPos(x: i32, y: i32) -> i32;
    pub fn GetDpiForWindow(hwnd: HWND) -> u32;
    pub fn AdjustWindowRectExForDpi(
        rect: *mut RECT,
        style: u32,
        has_menu: i32,
        ex_style: u32,
        dpi: u32,
    ) -> i32;
    pub fn SetTimer(hwnd: HWND, id: usize, elapse: u32, callback: *mut c_void) -> usize;
    pub fn KillTimer(hwnd: HWND, id: usize) -> i32;
    pub fn SetCapture(hwnd: HWND) -> HWND;
    pub fn ReleaseCapture() -> i32;
    pub safe fn GetCapture() -> HWND;
    pub fn MonitorFromWindow(hwnd: HWND, flags: u32) -> HMONITOR;
    pub fn MonitorFromRect(rect: *const RECT, flags: u32) -> HMONITOR;
    pub fn GetMonitorInfoW(monitor: HMONITOR, info: *mut MONITORINFO) -> i32;
}

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    pub fn ShellExecuteW(
        hwnd: HWND,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> HINSTANCE;
}

/// `ShellExecuteW` returns a value **greater than 32** on success.
///
/// A genuine instance handle in the days when it returned one; today it is
/// simply an error code below that threshold or a success above it.
pub const SHELL_EXECUTE_MIN_SUCCESS: usize = 32;
/// Show the window normally.
pub const SW_SHOWNORMAL: i32 = 1;

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "gdi32")]
unsafe extern "system" {
    #[allow(clippy::too_many_arguments)]
    pub fn StretchDIBits(
        dc: HDC,
        x_dest: i32,
        y_dest: i32,
        w_dest: i32,
        h_dest: i32,
        x_src: i32,
        y_src: i32,
        w_src: i32,
        h_src: i32,
        bits: *const c_void,
        info: *const BITMAPINFO,
        usage: u32,
        rop: u32,
    ) -> i32;
    pub fn GetObjectW(object: *mut c_void, size: i32, out: *mut c_void) -> i32;
    pub fn GetDIBits(
        dc: HDC,
        bitmap: *mut c_void,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        info: *mut BITMAPINFO,
        usage: u32,
    ) -> i32;
    pub fn DeleteObject(object: *mut c_void) -> i32;
    pub fn CreateDIBSection(
        dc: HDC,
        info: *const c_void,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    pub fn CreateBitmap(
        width: i32,
        height: i32,
        planes: u32,
        bits_per_pixel: u32,
        bits: *const c_void,
    ) -> *mut c_void;
}

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(module_name: *const u16) -> HINSTANCE;
    pub safe fn GetLastError() -> u32;
    pub safe fn GetCurrentProcess() -> HANDLE;
    pub fn ReadProcessMemory(
        process: HANDLE,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    pub fn QueryPerformanceCounter(count: *mut i64) -> i32;
    pub fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    pub fn GlobalFree(mem: HGLOBAL) -> HGLOBAL;
    pub fn GlobalLock(mem: HGLOBAL) -> *mut c_void;
    pub fn GlobalUnlock(mem: HGLOBAL) -> i32;
    pub fn SetConsoleTitleW(title: *const u16) -> i32;
    pub fn GetConsoleTitleW(title: *mut u16, size: u32) -> u32;
    pub fn SetConsoleCtrlHandler(handler: Option<HANDLER_ROUTINE>, add: i32) -> i32;
}

/// A console control handler, called on Ctrl-C and on the ways a console can
/// end.
///
/// Returns non-zero to say the event was handled, which *stops* the default
/// action. Everything here returns zero: the title is put back and the process
/// still dies, because a watcher that swallowed Ctrl-C would be worse than a
/// stale title.
pub type HANDLER_ROUTINE = unsafe extern "system" fn(event: u32) -> i32;

/// A handle to a movable global memory block, which is what the clipboard
/// takes ownership of.
pub type HGLOBAL = *mut c_void;

/// Movable memory, which is what `SetClipboardData` requires: the clipboard
/// takes the handle and may move the block.
pub const GMEM_MOVEABLE: u32 = 0x0002;
/// UTF-16 text, the clipboard format everything on Windows understands.
pub const CF_UNICODETEXT: u32 = 13;

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    pub fn OpenClipboard(owner: HWND) -> i32;
    pub safe fn CloseClipboard() -> i32;
    pub safe fn EmptyClipboard() -> i32;
    pub fn SetClipboardData(format: u32, mem: HGLOBAL) -> HGLOBAL;
}

/// Hides a window from the compositor without hiding it from anything else.
///
/// A cloaked window is shown as far as Win32 is concerned — it has a device
/// context and a redirection surface, and can be drawn into — and the desktop
/// compositor simply does not put it on the screen. Uncloaking reveals whatever
/// was last drawn, in one composited frame.
pub const DWMWA_CLOAK: u32 = 13;

/// Whether the desktop compositor animates a window opening and closing.
///
/// Passed to `DwmSetWindowAttribute` as a `BOOL`: non-zero *disables* the
/// transitions, which is the way round the name reads.
pub const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "dwmapi")]
unsafe extern "system" {
    pub fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

// ---------------------------------------------------------------------------
// Job objects
// ---------------------------------------------------------------------------

/// A kernel object handle: a job, a process, a thread.
pub type HANDLE = *mut c_void;

/// The scheduling and resource limits of a job.
///
/// Only `LimitFlags` is written; the rest are zero and mean "no limit". The
/// whole structure is declared because it is the first member of
/// [`JOBOBJECT_EXTENDED_LIMIT_INFORMATION`] and every field after it depends
/// on this one being exactly the right size.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
    /// Per-process user-mode time limit, in 100ns units.
    pub PerProcessUserTimeLimit: i64,
    /// Per-job user-mode time limit, in 100ns units.
    pub PerJobUserTimeLimit: i64,
    /// Which of these limits are in force, and the `KILL_ON_JOB_CLOSE` flag.
    pub LimitFlags: u32,
    /// Minimum working set size, in bytes.
    pub MinimumWorkingSetSize: usize,
    /// Maximum working set size, in bytes.
    pub MaximumWorkingSetSize: usize,
    /// How many processes the job may hold.
    pub ActiveProcessLimit: u32,
    /// The processor affinity mask.
    pub Affinity: usize,
    /// The priority class every member runs at.
    pub PriorityClass: u32,
    /// The scheduling class, 0 to 9.
    pub SchedulingClass: u32,
}

/// I/O accounting for a job. Never read here; declared for the layout.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct IO_COUNTERS {
    /// Read operations performed.
    pub ReadOperationCount: u64,
    /// Write operations performed.
    pub WriteOperationCount: u64,
    /// Other operations performed.
    pub OtherOperationCount: u64,
    /// Bytes read.
    pub ReadTransferCount: u64,
    /// Bytes written.
    pub WriteTransferCount: u64,
    /// Bytes transferred by other operations.
    pub OtherTransferCount: u64,
}

/// What `SetInformationJobObject` takes for
/// [`JobObjectExtendedLimitInformation`].
///
/// `SetInformationJobObject` is handed the length of this structure and writes
/// nothing, but it *reads* `BasicLimitInformation.LimitFlags` at a fixed
/// offset: a wrong layout here sets some other limit, or none, and the failure
/// is silent — the call succeeds and the job simply does not kill its members.
/// Hence the size and offset assertions below.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    /// The basic limits, including the flags.
    pub BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION,
    /// I/O accounting, ignored on the way in.
    pub IoInfo: IO_COUNTERS,
    /// Per-process committed memory limit, in bytes.
    pub ProcessMemoryLimit: usize,
    /// Per-job committed memory limit, in bytes.
    pub JobMemoryLimit: usize,
    /// Peak per-process memory, ignored on the way in.
    pub PeakProcessMemoryUsed: usize,
    /// Peak per-job memory, ignored on the way in.
    pub PeakJobMemoryUsed: usize,
}

/// Kill every process in the job when the last handle to it closes.
///
/// The whole reason a job object is used here: it makes the process tree die
/// with the runtime even when the runtime dies without running any of its own
/// destructors.
pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

/// The `JOBOBJECTINFOCLASS` value naming
/// [`JOBOBJECT_EXTENDED_LIMIT_INFORMATION`].
///
/// The SDK spells it `JobObjectExtendedLimitInformation`; renamed here because
/// a constant in that case is unreadable beside the structure it selects.
pub const JOB_OBJECT_INFO_EXTENDED_LIMIT: i32 = 9;

/// `AssignProcessToJobObject` refuses a process that is already in a job it
/// cannot nest under.
pub const ERROR_ACCESS_DENIED: u32 = 5;

/// `CreateToolhelp32Snapshot`: include every process on the system.
pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
/// `OpenProcess` access enough to end a process.
pub const PROCESS_TERMINATE: u32 = 0x0001;
/// `OpenProcess` access enough to ask when a process started.
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
/// `INVALID_HANDLE_VALUE`, which is what a failed snapshot returns -- not null.
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

/// One process in a Toolhelp snapshot.
///
/// Only the id and the parent id are read; the rest is declared so that those
/// two land at the right offsets, which `sys::tests` asserts against the x64
/// SDK layout. `dwSize` must be set to the structure's size before the first
/// call, as with `MONITORINFO`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESSENTRY32W {
    /// The size of this structure, in bytes.
    pub dwSize: u32,
    /// Unused.
    pub cntUsage: u32,
    /// The process id.
    pub th32ProcessID: u32,
    /// Unused.
    pub th32DefaultHeapID: usize,
    /// Unused.
    pub th32ModuleID: u32,
    /// How many threads it has.
    pub cntThreads: u32,
    /// The id of the process that created it. Kept after that process dies,
    /// and reusable by a later process, which is why it is checked against
    /// creation times rather than trusted alone.
    pub th32ParentProcessID: u32,
    /// Unused.
    pub pcPriClassBase: i32,
    /// Unused.
    pub dwFlags: u32,
    /// The executable's name, NUL-terminated.
    pub szExeFile: [u16; 260],
}

impl Default for PROCESSENTRY32W {
    fn default() -> Self {
        Self {
            dwSize: 0,
            cntUsage: 0,
            th32ProcessID: 0,
            th32DefaultHeapID: 0,
            th32ModuleID: 0,
            cntThreads: 0,
            th32ParentProcessID: 0,
            pcPriClassBase: 0,
            dwFlags: 0,
            szExeFile: [0; 260],
        }
    }
}

/// A Windows time: 100-nanosecond intervals since 1601, split in two.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct FILETIME {
    /// The low 32 bits.
    pub dwLowDateTime: u32,
    /// The high 32 bits.
    pub dwHighDateTime: u32,
}

impl FILETIME {
    /// The whole value, for comparing two.
    pub fn as_u64(self) -> u64 {
        (u64::from(self.dwHighDateTime) << 32) | u64::from(self.dwLowDateTime)
    }
}

#[allow(missing_docs)]
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> HANDLE;
    pub fn SetInformationJobObject(
        job: HANDLE,
        class: i32,
        information: *const c_void,
        length: u32,
    ) -> i32;
    pub fn AssignProcessToJobObject(job: HANDLE, process: HANDLE) -> i32;
    pub fn TerminateJobObject(job: HANDLE, exit_code: u32) -> i32;
    pub fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> HANDLE;
    pub fn Process32FirstW(snapshot: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    pub fn Process32NextW(snapshot: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, process: u32) -> HANDLE;
    pub fn TerminateProcess(process: HANDLE, exit_code: u32) -> i32;
    pub fn GetProcessTimes(
        process: HANDLE,
        creation: *mut FILETIME,
        exit: *mut FILETIME,
        kernel: *mut FILETIME,
        user: *mut FILETIME,
    ) -> i32;
    pub fn CloseHandle(object: HANDLE) -> i32;
}

/// Encodes a string as a NUL-terminated UTF-16 buffer for the `*W` APIs.
///
/// The buffer must outlive the call that receives its pointer, which is why
/// this returns an owned `Vec` rather than a pointer.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_struct_matches_the_win32_abi() {
        // If this is wrong, PeekMessageW writes past the end of our MSG and
        // corrupts the stack. On x64 the SDK layout is 48 bytes.
        assert_eq!(size_of::<MSG>(), 48);
        assert_eq!(align_of::<MSG>(), 8);
    }

    #[test]
    fn pointer_sized_types_are_pointer_sized() {
        // Declaring LPARAM as i32 would build and silently truncate.
        assert_eq!(size_of::<isize>(), size_of::<*mut c_void>());
    }

    #[test]
    fn create_struct_puts_user_data_first() {
        // The window procedure reads lpCreateParams out of WM_NCCREATE to
        // recover its state pointer; a wrong offset yields a wild pointer.
        assert_eq!(std::mem::offset_of!(CREATESTRUCTW, lpCreateParams), 0);
    }

    #[test]
    fn wide_strings_are_nul_terminated() {
        let w = wide("Stage");
        assert_eq!(w.len(), 6);
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(&w[..5], &[b'S' as u16, b't' as u16, b'a' as u16, b'g' as u16, b'e' as u16]);
    }

    #[test]
    fn wide_handles_non_ascii() {
        // Window titles may contain anything; surrogate pairs must survive.
        let w = wide("α🌊");
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(w.len(), 4); // alpha + surrogate pair + NUL
    }

    #[test]
    fn rect_extents() {
        let r = RECT { left: 10, top: 20, right: 110, bottom: 220 };
        assert_eq!(r.width(), 100);
        assert_eq!(r.height(), 200);
    }

    #[test]
    fn job_limit_structs_match_the_win32_abi() {
        // `SetInformationJobObject` is handed the length of the extended
        // structure and reads `LimitFlags` from a fixed offset inside it. Get
        // either wrong and the call still *succeeds*: the job is created, no
        // limit is set, and the only symptom is a process tree that quietly
        // outlives the runtime. That is exactly the failure these assertions
        // exist to make impossible. Values are the x64 SDK layout.
        assert_eq!(size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>(), 64);
        assert_eq!(size_of::<IO_COUNTERS>(), 48);
        assert_eq!(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(), 144);
        assert_eq!(align_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(), 8);
        assert_eq!(std::mem::offset_of!(JOBOBJECT_BASIC_LIMIT_INFORMATION, LimitFlags), 16);
        assert_eq!(
            std::mem::offset_of!(JOBOBJECT_EXTENDED_LIMIT_INFORMATION, BasicLimitInformation),
            0
        );
        assert_eq!(std::mem::offset_of!(JOBOBJECT_EXTENDED_LIMIT_INFORMATION, IoInfo), 64);
        assert_eq!(
            std::mem::offset_of!(JOBOBJECT_EXTENDED_LIMIT_INFORMATION, ProcessMemoryLimit),
            112
        );
    }

    #[test]
    fn a_process_entry_matches_the_win32_abi() {
        // `Process32FirstW` writes the parent id at a fixed offset and refuses
        // a `dwSize` it does not recognise. Values are the x64 SDK layout.
        assert_eq!(size_of::<PROCESSENTRY32W>(), 568);
        assert_eq!(std::mem::offset_of!(PROCESSENTRY32W, th32ProcessID), 8);
        assert_eq!(std::mem::offset_of!(PROCESSENTRY32W, th32ParentProcessID), 32);
        assert_eq!(std::mem::offset_of!(PROCESSENTRY32W, szExeFile), 44);
        assert_eq!(size_of::<FILETIME>(), 8);
    }

    #[test]
    fn cw_usedefault_is_the_documented_sentinel() {
        assert_eq!(CW_USEDEFAULT, i32::MIN);
    }

    #[test]
    fn gdi_error_is_the_sdk_value_and_not_a_legitimate_result() {
        // `GDI_ERROR` is `0xFFFFFFFF`, and the comparison in `Surface::present`
        // is against a signed return, so it must be `-1` there. Zero is what
        // `StretchDIBits` answers when it copied no scan lines, which happens
        // to a fully clipped blit and is not a failure.
        assert_eq!(GDI_ERROR, -1);
        assert_eq!(GDI_ERROR as u32, 0xFFFF_FFFF);
        assert_ne!(GDI_ERROR, 0, "a zero-line copy is success, not an error");
    }
}
