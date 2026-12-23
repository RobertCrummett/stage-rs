//! OpenType parsing, shaping, glyph outlines, COLR/CPAL and the MATH table.
//!
//! §6 calls font handling a major subsystem and forbids shortcuts: text must
//! stay structured from font file through to glyph positions, never rasterized
//! into an image during layout. ADR-0005 and ADR-0006 set the shape of this
//! crate — in particular that a CFF/Type2 interpreter is not optional, since
//! New Computer Modern Math is CFF-flavoured and no equation renders without it.
//!
//! Design: `docs/architecture/text.md`

#![forbid(unsafe_code)]

pub mod cff;
pub mod cff_write;
pub mod chain;
pub mod cmap;
pub mod colr;
pub mod coverage;
pub mod discover;
pub mod font;
pub mod glyf;
pub mod gpos;
pub mod gsub;
pub mod kern;
pub mod math;
pub mod metrics;
pub mod name;
pub mod report;
pub mod sfnt;
pub mod shape;
pub mod unicode;
mod unicode_data;

pub use cff::CffOutlines;
pub use cff_write::to_cid_keyed;
pub use chain::{Cut, FontChain, Resolved, Role};
pub use cmap::{Cmap, Variation};
pub use colr::{Colr, Layer};
pub use coverage::{ClassDef, Coverage};
pub use discover::{FontFile, Library, LoadedFont, MissingFont};
pub use font::{Font, OutlineFormat};
pub use glyf::Outlines;
pub use gpos::Gpos;
pub use kern::Kern;
pub use math::{AssemblyPart, GlyphConstruction, MathConstants, MathTable, Variant};
pub use metrics::{GlyphId, HorizontalMetrics, LocaFormat, Metrics};
pub use name::Names;
pub use report::{MissingChar, missing_char, unknown_symbol};
pub use sfnt::{Directory, Error, Reader, Tag, tags};
pub use shape::{PositionedGlyph, ShapedRun, shape, shape_cut, shape_in};
pub use unicode::{block_name, char_name, describe, suggest, symbol};
