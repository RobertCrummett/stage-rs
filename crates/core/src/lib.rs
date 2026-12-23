//! Units, geometry, transforms, colour, stable IDs and diagnostics. No I/O, no GPU.
//!
//! This crate is the vocabulary every other crate speaks. It deliberately has
//! no dependencies at all, not even on the rest of the workspace, so that
//! layout, export and testing can use it without dragging in a renderer
//! (AGENTS.md §64).
//!
//! Design: `docs/architecture/core.md`

#![forbid(unsafe_code)]

pub mod color;
pub mod diag;
pub mod geom;
pub mod ids;
pub mod link;
pub mod paint;
pub mod path;
pub mod plane;
pub mod resource;
pub mod scalar;
pub mod stroke;
pub mod transform;
pub mod units;

pub use color::Color;
pub use diag::{Diagnostic, Diagnostics, Origin, Severity, SourceId, Span};
pub use geom::{Corners, Point, Rect, Sides, Size};
pub use ids::{IdAllocator, Name, NodeId};
pub use link::Link;
pub use paint::Paint;
pub use path::{Contour, FillRule, Path, PathBuilder, Verb};
pub use plane::{Extent, PlaneMap, PlanePoint, extent};
pub use resource::{ResourceId, ResourceKind};
pub use scalar::Scalar;
pub use stroke::{LineCap, LineJoin, Stroke};
pub use transform::Transform;
pub use units::{Abs, Angle, Em, Length, Ratio, Rel};
