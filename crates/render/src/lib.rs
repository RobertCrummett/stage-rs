//! The backend-independent [`RenderCommand`] interface, and the software
//! rasterizer that is its first consumer.
//!
//! A frame is *recorded* into a [`RenderList`] and then *executed* by a
//! backend. Both renderers consume the same list: the deterministic software
//! rasterizer used for verification, and the D3D11 backend that will drive the
//! live presentation. Neither defines the vocabulary — the scene does.
//!
//! This sentence described an interface that did not exist for most of the
//! project's life; [`command`] is now the thing it describes.
//!
//! Design: `docs/architecture/rendering.md`,
//! `docs/design/adr-0015-render-command-seam.md`

#![forbid(unsafe_code)]

pub mod cache;
pub mod clip;
pub mod command;
pub mod glyph_atlas;
pub mod loader;
pub mod raster;
pub mod scene_render;
pub mod texture;

pub use cache::{LoadError, TextureCache};
pub use clip::{Clip, ClipMask, Grid};
pub use command::{
    ClipId, ClipPlan, ClipRegion, ClipShape, Held, RenderCommand, RenderList, clip_plan,
    rectangular_clip,
};
pub use glyph_atlas::{AtlasStats, GlyphAtlas, GlyphKey, GlyphMask};
pub use loader::{Loaded, Loader};
pub use scene_render::{Bands, RenderStats, Seed};

// Re-exported so a renderer consumer needs one import, not two.
pub use raster::Canvas;
pub use stage_core::paint::Paint;
pub use stage_core::path::{Contour, FillRule, Path, PathBuilder, Verb};
pub use stage_core::stroke::{LineCap, LineJoin, Stroke};
pub use texture::{Texture, TextureId};
