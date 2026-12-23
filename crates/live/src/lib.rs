//! Live data: letting an external computation change a slide while it is on
//! screen.
//!
//! §23 is the requirement and it comes with a prohibition: the runtime must not
//! execute arbitrary external programs *inside itself*. So this crate owns the
//! boundary — a [protocol](protocol) of bytes and a [host](host) that runs a
//! child process and speaks it — and knows nothing about scenes, layout or
//! rendering. What arrives is a name and a value; what a name means is the
//! runtime's business (§29).
//!
//! ```text
//!     runtime  ──spawn──►  child process
//!        ▲                      │
//!        └──── frames ──────────┘   stdin/stdout
//! ```
//!
//! Design: `docs/architecture/ipc.md`, `docs/design/adr-0010-ipc.md`

#![forbid(unsafe_code)]

pub mod host;
pub mod protocol;

pub use host::{Child, Program, Report, Restart, Status, Supervisor};
pub use protocol::{Message, VERSION, Value};
