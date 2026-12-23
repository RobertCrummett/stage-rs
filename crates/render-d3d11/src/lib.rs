//! D3D11 backend via hand-written COM vtables. The live target.
//!
//! The second consumer of ADR-0015's `RenderList`, and the one intended to
//! drive the presentation. ADR-0004 chose D3D11 and says why not D3D12, Vulkan,
//! OpenGL or Direct2D.
//!
//! It executes a `RenderList` and presents it through a swapchain, and it is
//! **what `present` uses unless told otherwise** — `--software` is the opt-out,
//! and a run that ends up in software says so and says why. The software
//! renderer is no longer the default and remains the correctness reference
//! whatever happens here (§64): every committed reference image is its output
//! exactly, and a GPU frame is compared against a freshly rendered software one
//! under a tolerance derived from the sample count.
//!
//! **Which card it runs on is chosen here, not by D3D11** (ADR-0016). A null
//! adapter takes DXGI's first, which on this machine was the processor's
//! integrated graphics rather than the card beside it -- silently, for the life
//! of the backend, at four times the frame time.
//!
//! One of only two crates in the workspace permitted `unsafe`, the other being
//! `stage-platform`. Everything else carries `#![forbid(unsafe_code)]`, which
//! is what makes ADR-0011's claim — that the compiler guarantees no other crate
//! contains platform-specific code — true rather than aspirational.
//!
//! Design: `docs/architecture/render-d3d11.md`

// Direct3D is Windows'; elsewhere this crate is empty (ADR-0011).
#![cfg(windows)]

pub mod adapter;
pub mod com;
pub mod device;
pub mod execute;
pub mod pipeline;
pub mod swapchain;
pub mod sys;
pub mod tessellations;

pub use adapter::{Adapter, adapters};
pub use com::{ComPtr, Error, HRESULT, Result};
pub use device::{
    Device, DeviceError, DeviceResult, Driver, Kept, LAYER_POOL, PROBE_WITHIN, RenderTarget, Timer,
    driver_answers,
};
pub use execute::{Executed, execute, needs_multisampling};
pub use pipeline::{Pipeline, Vertex};
pub use swapchain::{DetachedWindow, Presenter, Shown};
pub use tessellations::Tessellations;
