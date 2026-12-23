//! Mathematical AST and MATH-table-driven layout.
//!
//! §7 makes mathematics first-class and forbids the easy route: an equation
//! must become structured scene objects, not a bitmap. A fraction is a node
//! with a numerator and a denominator, individually addressable so the camera
//! can zoom to one and an animation can highlight the other.
//!
//! The pipeline is:
//!
//! ```text
//! MathNode (what it is)  ->  layout  ->  MathBox (where it goes)  ->  scene
//! ```
//!
//! `stage-text` reports what the font says; this crate decides what to do about
//! it. Neither knows about a GPU (§64), so an equation can be measured, tested
//! and exported to PDF without one.
//!
//! Design: `docs/architecture/math.md`

#![forbid(unsafe_code)]

pub mod ast;
pub mod class;
pub mod layout;
pub mod parse;
pub mod style;
pub mod variant;

pub use ast::{MathNode, math_char};
pub use class::{Class, Space, class_of, resolve_binary, spacing};
pub use layout::{Content, Context, MathBox, Placed, visit};
pub use parse::{MathError, parse};
pub use style::{Level, Style};
pub use variant::Variant;
