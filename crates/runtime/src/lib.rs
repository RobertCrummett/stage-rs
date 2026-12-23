//! The presentation runtime: camera, states, input and the frame loop.
//!
//! §29 keeps these apart from everything below them. The camera does not know
//! what a window is; the scene does not know what a camera is. What connects
//! them is a `Transform`, which the renderer already accepts.
//!
//! Design: `docs/architecture/runtime.md`

#![forbid(unsafe_code)]

pub mod action;
pub mod anim;
pub mod app;
pub mod arrange;
pub mod audit;
pub mod backends;
pub mod blends;
pub mod camera;
pub mod control;
pub mod debug;
pub mod deck;
pub mod detail;
pub mod finder;
pub mod fit;
pub mod guard;
pub mod input;
pub mod motion;
pub mod movie;
pub mod orders;
pub mod outline;
pub mod pace;
pub mod package;
pub mod panes;
mod pictures;
pub mod plots;
pub mod rebuilt;
pub mod renderer;
pub mod spotlight;
pub mod state;
pub mod supervise;

pub use action::Action;
pub use anim::{Animate, Easing, Tween};
pub use app::{Grid, LeftAt, Options, Overlays, Resume, Session, run};
pub use arrange::{Change, MovedLook};
pub use audit::Note;
pub use backends::SoftwareRenderer;
#[cfg(windows)]
pub use backends::{GpuRenderer, adapters, preferred_adapter};
pub use camera::{Camera, MAX_ZOOM, MIN_ZOOM};
pub use control::{Applied, apply};
pub use deck::{Compiled, Figures, FontRequest};
pub use detail::Request;
pub use finder::{Finder, Found};
pub use fit::{Fit, Placement};
pub use input::{Bindings, Input};
pub use motion::{Timeline, Track};
pub use orders::{Order, Orders};
pub use outline::Outlined;
pub use rebuilt::Rebuilt;
pub use renderer::{Drawn, Renderer};
pub use spotlight::{Light, SpotLook, Spotlight};
pub use stage_layout::Fonts;
pub use stage_live::host::{Program, Restart};
pub use state::{Framing, NodeState, State};
