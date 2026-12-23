//! The registry of assets a presentation references.
//!
//! Records *what* each resource is and where it came from, never its contents.
//! Decoded pixels live in the renderer's cache; see [`ResourceId`]'s notes for
//! why that separation matters.

use stage_core::{ResourceId, ResourceKind, Span};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

/// One registered asset.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ResourceEntry {
    /// The path as written in the source, **relative to the package root**.
    ///
    /// Deliberately not absolute. §28 warns against assuming a presentation
    /// runs from the directory it was authored in; storing an absolute path
    /// here would bake the author's machine into the scene and break the moment
    /// the package is copied.
    pub path: PathBuf,
    /// What the asset is expected to be.
    pub kind: ResourceKind,
    /// Where it was first referenced, for diagnostics (§34).
    pub span: Span,
}

/// Every asset a presentation references.
#[derive(Clone, Default, Debug)]
pub struct Resources {
    entries: Vec<ResourceEntry>,
    by_key: HashMap<(PathBuf, ResourceKind), ResourceId>,
}

impl Resources {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an asset, returning a handle.
    ///
    /// **Deduplicates by path and kind.** This is where §31's "do not
    /// repeatedly decode the same image" is actually enforced: `cgem-logo.png`
    /// appears on both title slides and `Sponsors.png` on several, and each
    /// must resolve to one entry and therefore one decode. Doing it here rather
    /// than in the renderer's cache means the deduplication also shows up in
    /// the answer to "what assets does this presentation need?".
    ///
    /// The span of the *first* reference is kept. A missing asset should point
    /// at where it was first asked for; later references are the same mistake.
    pub fn register(
        &mut self,
        path: impl Into<PathBuf>,
        kind: ResourceKind,
        span: Span,
    ) -> ResourceId {
        let path = path.into();
        let key = (path.clone(), kind);
        if let Some(&existing) = self.by_key.get(&key) {
            return existing;
        }
        let id = ResourceId::from_raw(
            NonZeroU32::new(self.entries.len() as u32 + 1).expect("index + 1 is non-zero"),
        );
        self.entries.push(ResourceEntry { path, kind, span });
        self.by_key.insert(key, id);
        id
    }

    /// Looks up an entry.
    pub fn get(&self, id: ResourceId) -> Option<&ResourceEntry> {
        self.entries.get(id.get() as usize - 1)
    }

    /// Finds an already-registered asset without registering one.
    pub fn find(&self, path: impl AsRef<Path>, kind: ResourceKind) -> Option<ResourceId> {
        self.by_key.get(&(path.as_ref().to_path_buf(), kind)).copied()
    }

    /// How many distinct assets are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry with its handle, in registration order.
    ///
    /// This is the packaging query (§28): walking it answers "what does this
    /// presentation need in order to run somewhere else?".
    pub fn iter(&self) -> impl Iterator<Item = (ResourceId, &ResourceEntry)> {
        self.entries.iter().enumerate().map(|(i, entry)| {
            let id = ResourceId::from_raw(NonZeroU32::new(i as u32 + 1).expect("non-zero"));
            (id, entry)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::SourceId;

    fn span(start: u32) -> Span {
        Span::new(SourceId(0), start, start + 10)
    }

    #[test]
    fn registering_returns_a_usable_handle() {
        let mut resources = Resources::new();
        let id = resources.register("Figures/logo.png", ResourceKind::Image, span(0));
        let entry = resources.get(id).expect("registered");
        assert_eq!(entry.path, PathBuf::from("Figures/logo.png"));
        assert_eq!(entry.kind, ResourceKind::Image);
        assert_eq!(resources.len(), 1);
    }

    #[test]
    fn the_same_asset_registers_once() {
        // §31: cgem-logo.png appears on both title slides and must decode once.
        let mut resources = Resources::new();
        let a = resources.register("Figures/cgem-logo.png", ResourceKind::Image, span(0));
        let b = resources.register("Figures/cgem-logo.png", ResourceKind::Image, span(500));
        assert_eq!(a, b);
        assert_eq!(resources.len(), 1);
    }

    #[test]
    fn the_first_reference_span_is_kept() {
        // A missing asset should point at where it was first asked for.
        let mut resources = Resources::new();
        let id = resources.register("missing.png", ResourceKind::Image, span(10));
        resources.register("missing.png", ResourceKind::Image, span(900));
        assert_eq!(resources.get(id).unwrap().span, span(10));
    }

    #[test]
    fn the_same_path_as_a_different_kind_is_a_different_resource() {
        // Contrived, but the alternative is handing a font decoder a PNG.
        let mut resources = Resources::new();
        let image = resources.register("thing", ResourceKind::Image, span(0));
        let font = resources.register("thing", ResourceKind::Font, span(0));
        assert_ne!(image, font);
        assert_eq!(resources.len(), 2);
    }

    #[test]
    fn distinct_assets_get_distinct_handles() {
        let mut resources = Resources::new();
        let ids: Vec<_> = (0..50)
            .map(|i| resources.register(format!("f{i}.png"), ResourceKind::Image, span(0)))
            .collect();
        let unique: std::collections::HashSet<_> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 50);
    }

    #[test]
    fn find_does_not_register() {
        let mut resources = Resources::new();
        assert_eq!(resources.find("nothing.png", ResourceKind::Image), None);
        assert!(resources.is_empty());
        let id = resources.register("something.png", ResourceKind::Image, span(0));
        assert_eq!(resources.find("something.png", ResourceKind::Image), Some(id));
    }

    #[test]
    fn a_foreign_handle_does_not_resolve() {
        let resources = Resources::new();
        let bogus = ResourceId::from_raw(NonZeroU32::new(99).unwrap());
        assert!(resources.get(bogus).is_none());
    }

    #[test]
    fn iteration_answers_the_packaging_question() {
        // §28: what does this presentation need in order to run elsewhere?
        let mut resources = Resources::new();
        resources.register("a.png", ResourceKind::Image, span(0));
        resources.register("b.svg", ResourceKind::Svg, span(0));
        resources.register("a.png", ResourceKind::Image, span(0));

        let listed: Vec<_> = resources.iter().map(|(_, e)| e.path.clone()).collect();
        assert_eq!(listed, vec![PathBuf::from("a.png"), PathBuf::from("b.svg")]);
        for (id, _) in resources.iter() {
            assert!(resources.get(id).is_some(), "iteration handle must resolve");
        }
    }
}
