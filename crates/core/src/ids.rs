//! Stable object identity.
//!
//! AGENTS.md §17 requires every meaningful scene object to be addressable, so
//! that source can eventually say `camera.zoom_to(<equation>)`, and explicitly
//! forbids relying on array indices for identity.
//!
//! Two different notions of identity are needed, and conflating them is the
//! trap this module exists to avoid:
//!
//! - [`NodeId`] is a *runtime handle*. Cheap to copy and compare, unique within
//!   one compilation, and meaningless across recompiles.
//! - [`Name`] is an *authored label* — the `<map>` or `<residual>` the user
//!   wrote. It survives recompilation, which is what makes §67's incremental
//!   updates and §24's `update(<curve>, data)` possible: after an edit, the
//!   node carrying a given name is still "the same object" to the presenter,
//!   even though its `NodeId` may differ.

use std::fmt::{self, Debug, Display};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

/// A runtime handle for a scene node, unique within one compilation.
///
/// Uses `NonZeroU64` so that `Option<NodeId>` costs no extra space — worth
/// having when every node stores an optional parent.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(NonZeroU64);

impl NodeId {
    /// Builds a handle from a raw value.
    ///
    /// For arena-backed containers that derive handles from slot positions
    /// rather than from an [`IdAllocator`]. The caller owns uniqueness: two
    /// nodes sharing a handle would silently alias.
    #[inline]
    pub const fn from_raw(value: NonZeroU64) -> Self {
        Self(value)
    }

    /// The raw numeric value. For debugging and stable ordering only; do not
    /// persist it or expose it in the source language.
    #[inline]
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Hands out unique [`NodeId`]s.
///
/// Deliberately monotonic and never reusing a freed id. Reuse would let a stale
/// handle silently address a different object — the kind of bug that shows up
/// as a camera zooming to the wrong figure halfway through a talk.
#[derive(Debug)]
pub struct IdAllocator {
    next: AtomicU64,
}

impl IdAllocator {
    /// Creates an allocator starting from the first valid id.
    #[inline]
    pub const fn new() -> Self {
        Self { next: AtomicU64::new(1) }
    }

    /// Allocates the next id.
    ///
    /// # Panics
    ///
    /// Panics if more than `u64::MAX - 1` ids are allocated, which cannot
    /// happen in practice: at one allocation per nanosecond it would take
    /// roughly 584 years.
    #[inline]
    pub fn allocate(&self) -> NodeId {
        let raw = self.next.fetch_add(1, Ordering::Relaxed);
        NodeId(NonZeroU64::new(raw).expect("id allocator exhausted"))
    }

    /// How many ids have been handed out.
    #[inline]
    pub fn count(&self) -> u64 {
        self.next.load(Ordering::Relaxed) - 1
    }
}

impl Default for IdAllocator {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

/// An authored semantic label, as written `<map>` or `<equation>` in source.
///
/// Names survive recompilation and are how live data, camera targets and
/// animations refer to objects.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(Box<str>);

impl Name {
    /// Creates a name, validating it.
    ///
    /// A name must be non-empty and consist of ASCII alphanumerics,
    /// underscores and hyphens, and must not begin with a digit. The
    /// restriction keeps names unambiguous in source syntax and safe to use as
    /// identifiers in the IPC protocol (ADR-0010), where they travel as UTF-8
    /// object ids.
    ///
    /// Returns `None` rather than sanitising, so a malformed name becomes a
    /// diagnostic pointing at the source location (§34) instead of silently
    /// binding to something the author did not write.
    pub fn new(name: impl Into<Box<str>>) -> Option<Self> {
        let name: Box<str> = name.into();
        let mut chars = name.chars();
        let first = chars.next()?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        Some(Self(name))
    }

    /// The name as a string slice.
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{}>", self.0)
    }
}

impl Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_monotonic() {
        let alloc = IdAllocator::new();
        let ids: Vec<NodeId> = (0..1000).map(|_| alloc.allocate()).collect();
        let unique: HashSet<NodeId> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 1000);
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(alloc.count(), 1000);
    }

    #[test]
    fn separate_allocators_are_independent() {
        let a = IdAllocator::new();
        let b = IdAllocator::new();
        assert_eq!(a.allocate(), b.allocate());
    }

    #[test]
    fn optional_id_is_free() {
        // The niche optimisation is the reason for NonZeroU64; if this ever
        // regresses, every scene node grows by 8 bytes.
        assert_eq!(size_of::<Option<NodeId>>(), size_of::<NodeId>());
    }

    #[test]
    fn ids_are_usable_as_map_keys() {
        let alloc = IdAllocator::new();
        let id = alloc.allocate();
        let mut set = HashSet::new();
        set.insert(id);
        assert!(set.contains(&id));
        assert!(!set.contains(&alloc.allocate()));
    }

    #[test]
    fn semantic_names_from_the_charter_are_valid() {
        // The examples §17 gives.
        for n in ["map", "equation", "model", "legend", "residual"] {
            assert!(Name::new(n).is_some(), "{n} should be a valid name");
        }
        assert!(Name::new("curve_2").is_some());
        assert!(Name::new("ternary-analogue").is_some());
        assert!(Name::new("_private").is_some());
    }

    #[test]
    fn malformed_names_are_rejected_rather_than_sanitised() {
        assert_eq!(Name::new(""), None);
        assert_eq!(Name::new("2fast"), None);
        assert_eq!(Name::new("has space"), None);
        assert_eq!(Name::new("has.dot"), None);
        assert_eq!(Name::new("-leading-hyphen"), None);
        // Non-ASCII is rejected because names travel over IPC as identifiers.
        assert_eq!(Name::new("équation"), None);
    }

    #[test]
    fn names_display_in_source_syntax() {
        let name = Name::new("residual").unwrap();
        assert_eq!(name.to_string(), "<residual>");
        assert_eq!(name.as_str(), "residual");
    }

    #[test]
    fn names_compare_by_value_not_identity() {
        assert_eq!(Name::new("map"), Name::new("map"));
        assert_ne!(Name::new("map"), Name::new("Map"));
    }
}
