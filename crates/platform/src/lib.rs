//! All Win32 FFI lives here. The only crate besides render-d3d11 permitted unsafe.
//!
//! This crate is one of ADR-0011's two platform seams. Everything above it —
//! parsing, evaluation, layout, the scene graph, text shaping, rasterization,
//! math, animation, the camera, PDF export and the entire software renderer —
//! is portable Rust with no operating-system calls, and the compiler enforces
//! that: every other crate except `stage-render-d3d11` carries
//! `#![forbid(unsafe_code)]`, and under ADR-0001 every OS call is an
//! `unsafe extern`.
//!
//! Porting the project therefore means reimplementing exactly what is here,
//! and nothing else.
//!
//! # Layering
//!
//! ```text
//! sys      raw declarations, no logic
//!  |
//! event    pure message -> PlatformEvent translation (unit-testable headlessly)
//!  |
//! window   window lifecycle and the message pump
//! ```
//!
//! The translation layer being pure is deliberate: it keeps the number of
//! decisions made inside the `unsafe` boundary as small as possible, and it
//! means input handling can be tested without opening a window.
//!
//! # Elsewhere than Windows
//!
//! The modules that are Win32 through and through -- the window, its pixel
//! buffer, the video reader, the process group, the console and the
//! clipboard -- are a different file on any other system, with the same names
//! and signatures: on a Mac, under `macos/`, made of AppKit; anywhere else,
//! under `elsewhere/`, which *refuses*, saying so -- a window that cannot be
//! made, a video this machine cannot decode. Everything a deck does without a window -- `check`,
//! `render`, `pdf`, `record`, `package` -- needs none of them, and builds and
//! runs on a Mac as it does here. The small modules that only touch the system
//! at one point (the clock, opening a link, an error's code, where fonts live)
//! carry both answers in one file. `sys` is compiled everywhere, because its
//! constants are what `event` translates and that translation is pure; its
//! `extern` blocks, which would ask the linker for Windows' libraries, are not.
//!
//! Design: `docs/architecture/platform.md`, ADR-0011

pub mod browser;
#[cfg_attr(not(windows), path = "elsewhere/clipboard.rs")]
pub mod clipboard;
pub mod clock;
#[cfg_attr(unix, path = "unix/console.rs")]
#[cfg_attr(all(not(windows), not(unix)), path = "elsewhere/console.rs")]
pub mod console;
pub mod crosshair;
pub mod error;
pub mod event;
pub mod fonts;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg_attr(target_os = "macos", path = "macos/media.rs")]
#[cfg_attr(all(not(windows), not(target_os = "macos")), path = "elsewhere/media.rs")]
pub mod media;
pub mod pointer;
#[cfg_attr(unix, path = "unix/process.rs")]
#[cfg_attr(all(not(windows), not(unix)), path = "elsewhere/process.rs")]
pub mod process;
#[cfg_attr(target_os = "macos", path = "macos/surface.rs")]
#[cfg_attr(all(not(windows), not(target_os = "macos")), path = "elsewhere/surface.rs")]
pub mod surface;
pub mod sys;
#[cfg_attr(target_os = "macos", path = "macos/window.rs")]
#[cfg_attr(all(not(windows), not(target_os = "macos")), path = "elsewhere/window.rs")]
pub mod window;
pub mod yuv;

pub use browser::open as open_url;
pub use clipboard::put as put_on_clipboard;
pub use clock::{Clock, FrameCounter};
pub use console::Title as ConsoleTitle;
pub use crosshair::{CrosshairLook, Sprite};
pub use error::{Error, Result};
pub use event::{Key, Modifiers, MouseButton, PlatformEvent};
pub use fonts::{colour_emoji_families, fallback_families, system_directories};
pub use pointer::PointerLook;
pub use process::Group as ProcessGroup;
pub use surface::Surface;
pub use window::{
    GpuSurface, Window, WindowConfig, init_dpi_awareness, on_a_display, primary_display,
};
