//! Handles for external assets.
//!
//! AGENTS.md §31 requires a centralized resource system covering fonts, images,
//! SVGs, videos and external data, cached rather than repeatedly decoded and
//! diagnosed clearly when missing. §41 lists resource references as something a
//! scene node must be able to carry.
//!
//! # Why the scene holds a handle rather than the asset
//!
//! A [`ResourceId`] is an opaque number. The scene records *which* asset a node
//! needs; it never holds decoded pixels, glyph outlines or video frames.
//!
//! That is §64 made concrete. A scene must be usable without a GPU — for
//! layout, for PDF export, for testing, for headless rendering — and a scene
//! that owned a decoded 100-megapixel texture could not be any of those things
//! cheaply. It also means the same asset referenced by twenty slides is one
//! entry and one decode, which is §31's actual requirement.
//!
//! It has a second benefit worth naming: because the scene knows every asset it
//! references and nothing about their contents, "what does this presentation
//! need in order to run elsewhere?" is answerable by walking the registry. That
//! is exactly the question §28's portable package format has to answer.

use std::fmt;
use std::num::NonZeroU32;

/// What kind of asset a resource is.
///
/// Recorded at registration because a missing asset should say what it was
/// expected to be — "missing image" is a more useful diagnostic than "missing
/// file", and the two failures are fixed differently.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ResourceKind {
    /// A raster image: PNG or JPEG.
    Image,
    /// A vector figure.
    Svg,
    /// A font file.
    Font,
    /// A video file.
    Video,
    /// Numerical or textual data for a live object.
    Data,
}

impl ResourceKind {
    /// A short label for diagnostics.
    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Svg => "SVG",
            Self::Font => "font",
            Self::Video => "video",
            Self::Data => "data",
        }
    }
}

impl fmt::Display for ResourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A handle to a registered asset.
///
/// Opaque and cheap to copy. Meaningful only against the registry that issued
/// it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceId(NonZeroU32);

impl ResourceId {
    /// Builds a handle from a raw value.
    ///
    /// For registries that derive handles from slot positions. The caller owns
    /// uniqueness.
    #[inline]
    pub const fn from_raw(value: NonZeroU32) -> Self {
        Self(value)
    }

    /// The raw numeric value, for debugging and stable ordering.
    #[inline]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Debug for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "res#{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn handles_are_usable_as_map_keys() {
        let a = ResourceId::from_raw(NonZeroU32::new(1).unwrap());
        let b = ResourceId::from_raw(NonZeroU32::new(2).unwrap());
        let mut set = HashSet::new();
        set.insert(a);
        assert!(set.contains(&a));
        assert!(!set.contains(&b));
    }

    #[test]
    fn optional_handles_are_free() {
        // The niche optimisation is why this is NonZeroU32: a scene node stores
        // an optional resource, and eight bytes per node adds up.
        assert_eq!(size_of::<Option<ResourceId>>(), size_of::<ResourceId>());
    }

    #[test]
    fn kinds_describe_themselves_for_diagnostics() {
        assert_eq!(ResourceKind::Image.to_string(), "image");
        assert_eq!(ResourceKind::Svg.to_string(), "SVG");
    }

    #[test]
    fn debug_output_is_short() {
        let id = ResourceId::from_raw(NonZeroU32::new(7).unwrap());
        assert_eq!(format!("{id:?}"), "res#7");
    }
}
