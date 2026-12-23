//! Placement: turning content into positioned scene nodes.
//!
//! §33 asks for a deliberately small layout system -- absolute placement,
//! boxes, text blocks, image placement, basic flow within containers -- built
//! so later features do not require rewriting the scene graph.
//!
//! This crate is where the pieces meet. `stage-text` shapes runs, `stage-math`
//! lays out equations, and neither knows what a scene is (§64); this is the
//! layer that takes their coordinates and produces the retained nodes §16 makes
//! the central object.
//!
//! Design: `docs/architecture/layout.md`

#![forbid(unsafe_code)]

pub mod document;
pub mod math;
pub mod plot;
pub mod svg;

pub use document::{
    Assets, Fonts, Frame, MathFont, NoAssets, Page, PlotSlot, Relaid, Rendered, ResolvedImage,
    Slot, VideoSlot, relay_out, render, replot,
};
pub use math::{Face, LowerStats, Speech, bounds_of, lower, names};
