//! The Objective-C runtime, declared by hand (ADR-0001), and the few
//! frameworks a window needs.
//!
//! AppKit is an Objective-C API, and from Rust it is reached the way the
//! compiler reaches it from C: look a class up by name, look a selector up by
//! name, and send a message with `objc_msgSend`. Nothing here knows what a
//! window is; `window.rs` and `surface.rs` say which messages to send.
//!
//! # `objc_msgSend` is not a variadic function
//!
//! It is declared in C as one and must never be *called* as one. It is a
//! trampoline that jumps to the method's implementation with the registers as
//! it found them, so the caller has to set them up exactly as that
//! implementation expects -- and on arm64 a variadic call puts its extra
//! arguments on the stack, where no method looks. So it is declared here with
//! no signature at all, and [`send!`] casts it to the exact one each call site
//! means. A struct returned in memory rather than in registers -- an `NSRect`,
//! on x86-64 only -- goes through `objc_msgSend_stret` instead ([`send_rect`]).
//!
//! # `BOOL`
//!
//! A `signed char` on x86-64 and a C `bool` on arm64: one byte either way, and
//! [`Bool`] at every boundary, read as "not zero".

#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::{c_char, c_void};

/// An Objective-C object.
pub type Id = *mut c_void;
/// A selector: a method's name, interned.
pub type Sel = *const c_void;
/// A class, which is also an object.
pub type Class = *mut c_void;
/// `BOOL`, one byte on both architectures.
pub type Bool = i8;
/// `YES`.
pub const YES: Bool = 1;
/// `NO`.
pub const NO: Bool = 0;
/// `nil`.
pub const NIL: Id = std::ptr::null_mut();

/// `CGFloat`: a double on every 64-bit Mac.
pub type CGFloat = f64;

/// `NSPoint` / `CGPoint`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSPoint {
    /// Across, in points.
    pub x: CGFloat,
    /// Up, in points: AppKit's origin is the bottom-left.
    pub y: CGFloat,
}

/// `NSSize` / `CGSize`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSSize {
    /// Width, in points.
    pub width: CGFloat,
    /// Height, in points.
    pub height: CGFloat,
}

/// `NSRect` / `CGRect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSRect {
    /// The bottom-left corner.
    pub origin: NSPoint,
    /// How big.
    pub size: NSSize,
}

impl NSRect {
    /// A rectangle from its corner and size.
    pub fn new(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> Self {
        Self { origin: NSPoint { x, y }, size: NSSize { width, height } }
    }
}

#[allow(missing_docs)]
#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Class;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    /// See the module note: never called through this declaration.
    pub fn objc_msgSend();
    /// The same, for a method that returns a struct in memory (x86-64).
    #[cfg(target_arch = "x86_64")]
    pub fn objc_msgSend_stret();
    pub fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
    pub fn objc_registerClassPair(class: Class);
    pub fn class_addMethod(
        class: Class,
        name: Sel,
        imp: *const c_void,
        types: *const c_char,
    ) -> Bool;
    pub fn class_addIvar(
        class: Class,
        name: *const c_char,
        size: usize,
        alignment: u8,
        types: *const c_char,
    ) -> Bool;
    pub fn class_getInstanceVariable(class: Class, name: *const c_char) -> *mut c_void;
    pub fn ivar_getOffset(ivar: *mut c_void) -> isize;
    pub fn object_getClass(object: Id) -> Class;
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
}

// The frameworks. Linked for their classes, which `objc_getClass` finds only
// if the framework is loaded, and for the few C functions and constants below.
#[allow(missing_docs)]
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[allow(missing_docs)]
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    /// `NSDefaultRunLoopMode`, an `NSString`.
    pub static NSDefaultRunLoopMode: Id;
}

#[allow(missing_docs)]
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

/// `CFTypeRef`, and every Core Foundation and Core Graphics object.
pub type CFTypeRef = *const c_void;

#[allow(missing_docs)]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(object: CFTypeRef);
    pub fn CFDataCreate(allocator: CFTypeRef, bytes: *const u8, length: isize) -> CFTypeRef;
    pub fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    pub fn CFDataGetLength(data: CFTypeRef) -> isize;
}

/// What a `CFData` holds: nothing, for an empty one, whose pointer is null.
///
/// # Safety
///
/// `data` must be a live `CFData`, and outlive the slice.
pub unsafe fn bytes_of<'a>(data: CFTypeRef) -> &'a [u8] {
    // SAFETY: the caller's; both only read the object.
    let (bytes, length) = unsafe { (CFDataGetBytePtr(data), CFDataGetLength(data)) };
    match usize::try_from(length) {
        // SAFETY: not null, and Core Foundation says how long it is.
        Ok(length) if !bytes.is_null() => unsafe { std::slice::from_raw_parts(bytes, length) },
        _ => &[],
    }
}

/// `kCGBitmapByteOrder32Little`: a 32-bit pixel stored least significant byte
/// first.
pub const kCGBitmapByteOrder32Little: u32 = 2 << 12;
/// `kCGImageAlphaNoneSkipFirst`: the pixel's first component, in its own byte
/// order, is unused. With the order above, memory reads B, G, R, unused --
/// which is exactly what the renderer writes for a window.
pub const kCGImageAlphaNoneSkipFirst: u32 = 6;
/// `kCGBitmapByteOrderDefault`: the components in memory in the order
/// named, so with the next one R, G, B, A.
pub const kCGBitmapByteOrderDefault: u32 = 0;
/// `kCGImageAlphaPremultipliedLast`: alpha last, the colour already
/// multiplied by it -- what a cursor's picture is handed over as.
pub const kCGImageAlphaPremultipliedLast: u32 = 1;
/// `kCGImageAlphaPremultipliedFirst`: alpha first, the colour already
/// multiplied by it. With the 32-bit little order, memory reads B, G, R, A.
pub const kCGImageAlphaPremultipliedFirst: u32 = 2;
/// `kCGRenderingIntentDefault`.
pub const kCGRenderingIntentDefault: i32 = 0;

#[allow(missing_docs)]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// `kCGColorSpaceSRGB`, a `CFStringRef`.
    pub static kCGColorSpaceSRGB: CFTypeRef;
    pub fn CGColorSpaceCreateWithName(name: CFTypeRef) -> CFTypeRef;
    pub fn CGDataProviderCreateWithCFData(data: CFTypeRef) -> CFTypeRef;
    pub fn CGDataProviderCopyData(provider: CFTypeRef) -> CFTypeRef;
    pub fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: CFTypeRef,
        bitmap_info: u32,
        provider: CFTypeRef,
        decode: *const CGFloat,
        should_interpolate: bool,
        intent: i32,
    ) -> CFTypeRef;
    pub fn CGImageGetWidth(image: CFTypeRef) -> usize;
    pub fn CGImageGetHeight(image: CFTypeRef) -> usize;
    pub fn CGImageGetBytesPerRow(image: CFTypeRef) -> usize;
    pub fn CGImageGetDataProvider(image: CFTypeRef) -> CFTypeRef;
    pub fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CFTypeRef,
        bitmap_info: u32,
    ) -> CFTypeRef;
    pub fn CGContextDrawImage(context: CFTypeRef, rect: NSRect, image: CFTypeRef);
}

/// A class by name. `name` ends in a NUL.
///
/// # Safety
///
/// `name` must be NUL-terminated.
pub unsafe fn class(name: &[u8]) -> Class {
    debug_assert_eq!(name.last(), Some(&0));
    // SAFETY: NUL-terminated, as the caller promised.
    unsafe { objc_getClass(name.as_ptr().cast()) }
}

/// A selector by name. `name` ends in a NUL.
///
/// # Safety
///
/// `name` must be NUL-terminated.
pub unsafe fn sel(name: &[u8]) -> Sel {
    debug_assert_eq!(name.last(), Some(&0));
    // SAFETY: NUL-terminated, as the caller promised.
    unsafe { sel_registerName(name.as_ptr().cast()) }
}

/// Sends a message with a stated signature.
///
/// `send!(Ret; receiver, b"selector:with:\0", argument => Type, ...)`. The
/// types are the method's, exactly: they are what the registers are set up
/// from (see the module note).
macro_rules! send {
    ($ret:ty; $receiver:expr, $selector:expr $(, $argument:expr => $kind:ty)* $(,)?) => {{
        let receiver: $crate::macos::objc::Id = $receiver;
        let selector = $crate::macos::objc::sel($selector);
        let function: unsafe extern "C" fn(
            $crate::macos::objc::Id,
            $crate::macos::objc::Sel
            $(, $kind)*
        ) -> $ret = std::mem::transmute(
            $crate::macos::objc::objc_msgSend as unsafe extern "C" fn(),
        );
        function(receiver, selector $(, $argument)*)
    }};
}
pub(crate) use send;

/// Sends a message that returns an `NSRect`.
///
/// On arm64 a 32-byte struct comes back through an indirect result register
/// that plain `objc_msgSend` honours; on x86-64 it needs the `_stret`
/// variant, which takes the result's address as a hidden first argument.
///
/// # Safety
///
/// `receiver` must answer `selector` with an `NSRect` and take no arguments.
pub unsafe fn send_rect(receiver: Id, selector: &[u8]) -> NSRect {
    // SAFETY: as the caller promised; the cast is to the method's signature.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            let mut out = NSRect::default();
            let function: unsafe extern "C" fn(*mut NSRect, Id, Sel) =
                std::mem::transmute(objc_msgSend_stret as unsafe extern "C" fn());
            function(&raw mut out, receiver, sel(selector));
            out
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            send!(NSRect; receiver, selector)
        }
    }
}

/// An `NSString` made from Rust text, owned by the caller (+1): release it.
///
/// # Safety
///
/// Must be called with AppKit's classes loaded, which linking does.
pub unsafe fn ns_string(text: &str) -> Id {
    /// `NSUTF8StringEncoding`.
    const UTF8: usize = 4;
    // SAFETY: `alloc` then the designated initialiser, with a pointer and a
    // length that describe `text`.
    unsafe {
        let blank = send!(Id; class(b"NSString\0"), b"alloc\0");
        send!(Id; blank, b"initWithBytes:length:encoding:\0",
            text.as_ptr().cast::<c_void>() => *const c_void,
            text.len() => usize,
            UTF8 => usize)
    }
}

/// An `NSString`'s text, if it is one and has any.
///
/// # Safety
///
/// `string` must be an `NSString` or nil.
pub unsafe fn rust_string(string: Id) -> Option<String> {
    if string.is_null() {
        return None;
    }
    // SAFETY: an `NSString`'s `UTF8String` is NUL-terminated and lives at
    // least as long as the autorelease pool the caller is in.
    unsafe {
        let bytes = send!(*const c_char; string, b"UTF8String\0");
        (!bytes.is_null()).then(|| std::ffi::CStr::from_ptr(bytes).to_string_lossy().into_owned())
    }
}

/// Releases an object this code owns.
///
/// # Safety
///
/// `object` must be owned (+1) by the caller, or nil.
pub unsafe fn release(object: Id) {
    if !object.is_null() {
        // SAFETY: as the caller promised.
        unsafe { send!((); object, b"release\0") };
    }
}

/// An autorelease pool for the length of a scope.
pub struct Pool(*mut c_void);

impl Pool {
    /// Pushes one.
    pub fn new() -> Self {
        // SAFETY: always callable; popped in `Drop`, in order.
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: the pool this pushed, popped once.
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_survive_the_round_trip() {
        let _pool = Pool::new();
        // SAFETY: AppKit is linked; the string is released once.
        unsafe {
            let made = ns_string("Radon · 222Rn ✓");
            assert_eq!(rust_string(made).as_deref(), Some("Radon · 222Rn ✓"));
            release(made);
        }
    }

    #[test]
    fn the_geometry_is_laid_out_as_appkit_lays_it_out() {
        assert_eq!(std::mem::size_of::<NSRect>(), 32);
        assert_eq!(std::mem::offset_of!(NSRect, size), 16);
    }
}
