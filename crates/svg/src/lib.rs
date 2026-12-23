//! XML parser and the SVG subset required by the reference decks.
//!
//! Design: `docs/architecture/imagery.md`

#![forbid(unsafe_code)]

pub mod data_uri;
pub mod parse;
pub mod path_data;
pub mod tree;
pub mod xml;

pub use parse::{Diagnostic, Parsed, parse};
pub use tree::{Document, Group, Image, Node, Shape};
pub use xml::{Element, parse as parse_xml};
