//! The texture cache: decoded pixels, keyed by resource handle.
//!
//! AGENTS.md §31 requires resources be cached, lifetime-managed, and *diagnosed
//! clearly when missing*. This is the image half; fonts, SVG and video get the
//! same treatment in their phases.
//!
//! # Failures are remembered
//!
//! The non-obvious requirement. A frame loop asks for every visible resource
//! sixty times a second, so a cache that only remembers *successes* re-attempts
//! a missing file sixty times a second — hammering the filesystem and
//! re-emitting the same diagnostic forever.
//!
//! Failures are therefore cached too. An asset is looked for once; after that
//! the recorded error is returned. `TextureCache::retry_failed` exists for the
//! one case where that is wrong: a live-reloading editor where the author has
//! just created the missing file.
//!
//! # Paths
//!
//! Resolution is always `package_root.join(entry.path)`. §28 is explicit that a
//! presentation must not assume it runs from the directory it was authored in,
//! so nothing here ever touches the current working directory.

use crate::Texture;
use stage_core::{Diagnostic, ResourceId, ResourceKind};
use stage_scene::Resources;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// Why a resource could not be turned into a texture.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LoadError {
    /// The handle is not in the registry.
    Unregistered,
    /// The registry says this resource is not an image.
    WrongKind(ResourceKind),
    /// The file could not be read.
    Unreadable(String),
    /// The file was read but could not be decoded.
    Undecodable(String),
    /// The image decoded but its dimensions are unusable.
    Unusable,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unregistered => f.write_str("resource is not registered"),
            Self::WrongKind(kind) => write!(f, "resource is a {kind}, not an image"),
            Self::Unreadable(why) => write!(f, "could not read: {why}"),
            Self::Undecodable(why) => write!(f, "could not decode: {why}"),
            Self::Unusable => f.write_str("image has no usable dimensions"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The diagnostic for an image that could not be loaded.
fn unreadable(
    resources: &Resources,
    id: ResourceId,
    package_root: &Path,
    error: &LoadError,
) -> Diagnostic {
    let entry = resources.get(id);
    let path = entry.map_or_else(|| "<unregistered>".to_string(), |e| e.path.display().to_string());
    let span = entry.map_or(stage_core::Span::DETACHED, |e| e.span);
    Diagnostic::error(span, format!("image '{path}' could not be loaded"))
        .with_note(error.to_string())
        .with_note(format!("looked in {}", package_root.display()))
}

/// Decoded textures, keyed by resource handle.
#[derive(Debug, Clone)]
pub struct TextureCache {
    /// Shared, so a snapshot of the cache is a copy of a map of handles rather
    /// than of the pixels. A renderer on another thread holds a snapshot for
    /// the length of a frame; a write here while it does copies that one
    /// texture (`Arc::make_mut`) rather than racing it.
    textures: HashMap<ResourceId, Arc<Texture>>,
    failures: HashMap<ResourceId, LoadError>,
    max_dimension: u32,
}

impl TextureCache {
    /// Creates an empty cache with the default resolution cap.
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            failures: HashMap::new(),
            max_dimension: crate::texture::DEFAULT_MAX_DIMENSION,
        }
    }

    /// Creates a cache with an explicit resolution cap.
    ///
    /// Lower caps trade sharpness for memory; see the notes on
    /// [`DEFAULT_MAX_DIMENSION`](crate::texture::DEFAULT_MAX_DIMENSION).
    pub fn with_max_dimension(max_dimension: u32) -> Self {
        Self { max_dimension: max_dimension.max(1), ..Self::new() }
    }

    /// A texture already in the cache, without attempting to load.
    ///
    /// The rendering path uses this: a frame must never block on file I/O.
    pub fn get(&self, id: ResourceId) -> Option<&Texture> {
        self.textures.get(&id).map(|texture| &**texture)
    }

    /// A resident texture, mutably, for putting a detail window on it.
    ///
    /// Deliberately narrow in intent: nothing should be *editing* a decoded
    /// figure. What this exists for is `Texture::set_detail` and its opposite,
    /// which change what resolution the figure can be sampled at without
    /// changing what it depicts.
    pub fn get_mut(&mut self, id: ResourceId) -> Option<&mut Texture> {
        self.textures.get_mut(&id).map(Arc::make_mut)
    }

    /// Drops a resident texture, so its memory goes back.
    ///
    /// Returns whether there was one. Deliberately not called "remove": what
    /// this does is forget a *decode*, not a resource — the handle stays valid,
    /// the registry still knows where the file is, and asking for it again
    /// reads it again. That is what makes a memory budget possible without any
    /// caller having to know whether a figure happens to be resident.
    pub fn forget(&mut self, id: ResourceId) -> bool {
        self.textures.remove(&id).is_some()
    }

    /// Drops a resident texture's finest levels, keeping it drawable.
    ///
    /// Returns the bytes given back. Preferred over [`TextureCache::forget`]
    /// wherever the figure might be looked at again, which is nearly always:
    /// a shed figure is soft, a forgotten one is a hole.
    pub fn shed(&mut self, id: ResourceId, cap: u32) -> usize {
        self.textures.get_mut(&id).map_or(0, |texture| Arc::make_mut(texture).shed_to(cap))
    }

    /// Whether a previous load attempt failed.
    pub fn failure(&self, id: ResourceId) -> Option<&LoadError> {
        self.failures.get(&id)
    }

    /// Every resident texture's handle, in no particular order.
    ///
    /// For a caller that has to walk what is loaded: a memory report, a debug
    /// overlay, a test. Not for the drawing path, which is given the handle it
    /// wants by the scene.
    pub fn iter_ids(&self) -> impl Iterator<Item = ResourceId> + '_ {
        self.textures.keys().copied()
    }

    /// How many textures are resident.
    pub fn len(&self) -> usize {
        self.textures.len()
    }

    /// Whether nothing is resident.
    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }

    /// Total bytes held across every texture.
    ///
    /// §68 asks for memory to be tracked with real numbers rather than
    /// estimated; this is the number.
    pub fn memory_usage(&self) -> usize {
        self.textures.values().map(|texture| texture.memory_usage()).sum()
    }

    /// Loads a resource if it is not already cached.
    ///
    /// Idempotent, and cheap on the second call — including when the first call
    /// failed.
    pub fn load(
        &mut self,
        resources: &Resources,
        id: ResourceId,
        package_root: &Path,
    ) -> Result<&Texture, LoadError> {
        if self.textures.contains_key(&id) {
            return Ok(&self.textures[&id]);
        }
        if let Some(error) = self.failures.get(&id) {
            return Err(error.clone());
        }

        match self.load_uncached(resources, id, package_root) {
            Ok(texture) => {
                self.textures.insert(id, Arc::new(texture));
                Ok(&self.textures[&id])
            }
            Err(error) => {
                self.failures.insert(id, error.clone());
                Err(error)
            }
        }
    }

    /// Puts decoded pixels in directly, replacing whatever was there.
    ///
    /// For live data (§24): a program sends a frame of an evolving model, and
    /// nothing about the slide changes except what that texture holds. The node
    /// already knows how large it is drawn, so no layout runs and no other
    /// object is touched — which is the cheapest an update can be.
    pub fn insert_rgba8(
        &mut self,
        id: ResourceId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), LoadError> {
        // Deferred, because this is the door a film comes through: a frame put
        // here is usually gone a thirtieth of a second later, having been drawn
        // once at its own size, and building ten coarser levels for it first
        // cost more than everything else about showing it. The picture is the
        // same; see `Texture::from_rgba8_deferred`.
        match Texture::from_rgba8_deferred(width, height, rgba, self.max_dimension) {
            Some(texture) => {
                self.replace(id, texture);
                self.failures.remove(&id);
                Ok(())
            }
            None => Err(LoadError::Unusable),
        }
    }

    /// [`TextureCache::insert_rgba8`] for pixels already in shared storage: a
    /// picture of a film, which its decoder keeps as well.
    ///
    /// When the pixels are `opaque` -- every alpha 255, which the caller knows
    /// rather than this guesses -- the texture is made over them with no copy
    /// (`Texture::from_opaque_rgba8_shared`). A 4K film's picture is 33 MB, and
    /// copying it here was most of what showing one cost the thread that draws.
    /// Otherwise they are premultiplied into storage of their own, exactly as
    /// `insert_rgba8` does. The picture is the same either way.
    pub fn insert_shared_rgba8(
        &mut self,
        id: ResourceId,
        width: u32,
        height: u32,
        rgba: &Arc<Vec<u8>>,
        opaque: bool,
    ) -> Result<(), LoadError> {
        if !opaque {
            return self.insert_rgba8(id, width, height, rgba);
        }
        match Texture::from_opaque_rgba8_shared(width, height, Arc::clone(rgba), self.max_dimension)
        {
            Some(texture) => {
                self.replace(id, texture);
                self.failures.remove(&id);
                Ok(())
            }
            None => Err(LoadError::Unusable),
        }
    }

    /// Puts a texture made elsewhere under a handle, replacing what was there.
    ///
    /// [`TextureCache::insert_rgba8`] in two halves, for a caller that made the
    /// texture on another thread because making it is most of the cost.
    pub fn insert_texture(&mut self, id: ResourceId, texture: Texture) {
        self.replace(id, texture);
        self.failures.remove(&id);
    }

    /// Puts a texture under a handle, saying so if another was there.
    ///
    /// The one place a texture *takes another's place*, and so the one place a
    /// lineage is handed on (`Texture::lineage`): whatever uploaded the old
    /// pixels somewhere else can tell, from the new texture alone, that it is
    /// holding something dead.
    fn replace(&mut self, id: ResourceId, texture: Texture) {
        let texture = match self.textures.get(&id) {
            Some(previous) => texture.succeeding(previous),
            None => texture,
        };
        self.textures.insert(id, Arc::new(texture));
    }

    /// Decodes and caches an image from bytes already in hand.
    ///
    /// For images that arrive *inside* another asset rather than beside it: an
    /// SVG's `<image>` carries its own PNG as a data URI, and there is no path
    /// to read it from. Registering it here keeps one texture cache (§31)
    /// rather than giving figures a second one.
    ///
    /// Does nothing if the id is already cached, so a figure drawn on several
    /// slides decodes once.
    pub fn insert(&mut self, id: ResourceId, bytes: &[u8]) -> Result<(), LoadError> {
        if self.textures.contains_key(&id) {
            return Ok(());
        }
        let result = stage_image::decode(bytes)
            .map_err(|e| LoadError::Undecodable(e.to_string()))
            .and_then(|image| {
                Texture::from_rgba8_capped(
                    image.width,
                    image.height,
                    &image.pixels,
                    self.max_dimension,
                )
                .ok_or(LoadError::Unusable)
            });
        match result {
            Ok(texture) => {
                self.textures.insert(id, Arc::new(texture));
                Ok(())
            }
            Err(error) => {
                self.failures.insert(id, error.clone());
                Err(error)
            }
        }
    }

    fn load_uncached(
        &self,
        resources: &Resources,
        id: ResourceId,
        package_root: &Path,
    ) -> Result<Texture, LoadError> {
        let entry = resources.get(id).ok_or(LoadError::Unregistered)?;
        if entry.kind != ResourceKind::Image {
            return Err(LoadError::WrongKind(entry.kind));
        }

        crate::loader::decode_file(&package_root.join(&entry.path), self.max_dimension)
    }

    /// Takes a decoded image from the background loader.
    ///
    /// The same bookkeeping the synchronous path does, so a figure that arrived
    /// on a worker thread is indistinguishable from one loaded in place.
    pub fn absorb(&mut self, loaded: crate::loader::Loaded) -> Result<(), LoadError> {
        match (loaded.region, loaded.result) {
            // A detail window goes *onto* the texture rather than replacing it:
            // the coarse levels stay, so pulling the camera back is free and
            // nothing has to be reloaded to draw the whole figure again.
            (Some(region), Ok(window)) => {
                let Some(texture) = self.textures.get_mut(&loaded.id) else {
                    // The figure was evicted while its detail was in flight.
                    // Dropping the window is right: there is nothing to put it
                    // on, and it would be the wrong region by the time there is.
                    return Ok(());
                };
                let (width, height) = window.size();
                let (_, _, rgba) = window.base_rgba8();
                Arc::make_mut(texture).set_detail(region, width, height, &rgba);
                Ok(())
            }
            (Some(_), Err(error)) => Err(error),
            (None, Ok(texture)) => {
                // Usually the first texture under this handle. When it is not,
                // it is a figure read again after its fine levels were shed,
                // and the shed one's uploads are as dead as a film's last
                // frame.
                self.replace(loaded.id, texture);
                self.failures.remove(&loaded.id);
                Ok(())
            }
            (None, Err(error)) => {
                self.failures.insert(loaded.id, error.clone());
                Err(error)
            }
        }
    }

    /// Which images in a registry are not yet resident, with their paths.
    ///
    /// What a caller needs in order to queue them: the cache knows what it
    /// holds, the registry knows what exists, and neither should have to know
    /// about threads.
    pub fn missing(
        &self,
        resources: &Resources,
        package_root: &Path,
    ) -> Vec<(ResourceId, std::path::PathBuf)> {
        resources
            .iter()
            .filter(|(id, entry)| {
                entry.kind == ResourceKind::Image
                    && !self.textures.contains_key(id)
                    && !self.failures.contains_key(id)
            })
            .map(|(id, entry)| (id, package_root.join(&entry.path)))
            .collect()
    }

    /// The resolution cap this cache decodes to.
    pub fn max_dimension(&self) -> u32 {
        self.max_dimension
    }

    /// Loads every image in the registry, collecting diagnostics.
    ///
    /// Continues past failures rather than stopping at the first, so one
    /// missing asset reports itself alongside every other problem instead of
    /// masking them (§34). Each diagnostic carries the span where the asset was
    /// first referenced.
    pub fn load_all(&mut self, resources: &Resources, package_root: &Path) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let images: Vec<ResourceId> = resources
            .iter()
            .filter(|(_, entry)| entry.kind == ResourceKind::Image)
            .map(|(id, _)| id)
            .collect();

        // On every core. Decoding one figure has nothing to do with decoding
        // another, and on the radiometric deck this is thirty-one seconds of
        // work that was being done on one thread. See `crate::loader`.
        let loader = crate::loader::Loader::new(0);
        let requested = self.missing(resources, package_root);
        for (id, path) in &requested {
            loader.request(*id, path.clone(), self.max_dimension);
        }
        // Sorted so the diagnostics come out in registry order rather than in
        // whatever order the workers happened to finish: a deck with two
        // missing figures must report them the same way twice.
        let mut arrived: Vec<(ResourceId, Result<Texture, LoadError>)> =
            loader.wait().into_iter().map(|l| (l.id, l.result)).collect();
        arrived.sort_by_key(|(id, _)| images.iter().position(|other| other == id));
        let mut answered = Vec::new();
        for (id, result) in arrived {
            answered.push(id);
            if let Err(error) =
                self.absorb(crate::loader::Loaded { id, region: None, result, source: None })
            {
                diagnostics.push(unreadable(resources, id, package_root, &error));
            }
        }
        // A figure that was asked for and never came back. `Loader::wait` gives
        // up after its deadline rather than blocking for ever (§34), so this is
        // reachable — and a deck that quietly lost a figure with no diagnostic
        // is the failure the deadline was introduced to avoid, not one to
        // replace it with. Recorded as a failure so a later call says the same
        // thing rather than trying again and hanging again.
        for (id, _) in &requested {
            if !answered.contains(id) {
                let error = LoadError::Undecodable("the decoder never answered".to_string());
                diagnostics.push(unreadable(resources, *id, package_root, &error));
                self.failures.insert(*id, error);
            }
        }
        // An image the loader was never asked for because a previous call had
        // already recorded its failure still has to report itself: `load_all`
        // answers "what is wrong with this deck", and that does not change
        // depending on how many times it has been asked.
        for id in images {
            if !answered.contains(&id)
                && !requested.iter().any(|(other, _)| *other == id)
                && let Some(error) = self.failures.get(&id).cloned()
            {
                diagnostics.push(unreadable(resources, id, package_root, &error));
            }
        }
        diagnostics
    }

    /// Forgets recorded failures so they will be attempted again.
    ///
    /// For a live-reloading editor, where the author may have just created the
    /// file that was missing. Not for the frame loop.
    pub fn retry_failed(&mut self) {
        self.failures.clear();
    }

    /// Drops every cached texture.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.failures.clear();
    }
}

impl Default for TextureCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{SourceId, Span};

    fn root() -> &'static Path {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
    }

    fn span() -> Span {
        Span::new(SourceId(0), 10, 20)
    }

    #[test]
    fn loads_a_real_asset() {
        let mut resources = Resources::new();
        let id = resources.register("examples/assets/mark.png", ResourceKind::Image, span());
        let mut cache = TextureCache::new();
        let texture = cache.load(&resources, id, root()).expect("loads");
        assert_eq!(texture.source_size(), (96, 96));
        assert_eq!(cache.len(), 1);
        assert!(cache.memory_usage() > 0);
    }

    #[test]
    fn a_second_load_is_cached_rather_than_re_decoded() {
        let mut resources = Resources::new();
        let id = resources.register("examples/assets/mark.png", ResourceKind::Image, span());
        let mut cache = TextureCache::new();

        let first = std::time::Instant::now();
        cache.load(&resources, id, root()).expect("loads");
        let cold = first.elapsed();

        let second = std::time::Instant::now();
        cache.load(&resources, id, root()).expect("loads");
        let warm = second.elapsed();

        assert_eq!(cache.len(), 1, "should not have loaded twice");
        // Decoding a 1.4 Mpx PNG takes milliseconds; a hit is a hash lookup.
        assert!(warm * 10 < cold, "cache hit took {warm:?} against a cold {cold:?}");
    }

    #[test]
    fn a_missing_file_reports_where_it_was_referenced() {
        let mut resources = Resources::new();
        let id = resources.register("nope/missing.png", ResourceKind::Image, span());
        let mut cache = TextureCache::new();

        let error = cache.load(&resources, id, root()).expect_err("should fail");
        assert!(matches!(error, LoadError::Unreadable(_)), "got {error:?}");

        let diagnostics = cache.load_all(&resources, root());
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].message.contains("missing.png"));
        assert_eq!(diagnostics[0].span, span(), "must point at the first reference");
        assert!(diagnostics[0].notes.iter().any(|n| n.contains("looked in")));
    }

    #[test]
    fn failures_are_remembered_rather_than_retried() {
        // A frame loop asks sixty times a second. Retrying a missing file that
        // often hammers the filesystem and re-emits the same diagnostic forever.
        let mut resources = Resources::new();
        let id = resources.register("nope/missing.png", ResourceKind::Image, span());
        let mut cache = TextureCache::new();

        assert!(cache.load(&resources, id, root()).is_err());
        assert!(cache.failure(id).is_some(), "failure should be recorded");

        let start = std::time::Instant::now();
        for _ in 0..10_000 {
            let _ = cache.load(&resources, id, root());
        }
        // 10,000 filesystem probes would take far longer than this.
        assert!(start.elapsed().as_millis() < 100, "looks like it retried the filesystem");
    }

    #[test]
    fn retry_clears_remembered_failures() {
        let mut resources = Resources::new();
        let id = resources.register("nope/missing.png", ResourceKind::Image, span());
        let mut cache = TextureCache::new();
        let _ = cache.load(&resources, id, root());
        assert!(cache.failure(id).is_some());
        cache.retry_failed();
        assert!(cache.failure(id).is_none());
    }

    #[test]
    fn a_non_image_resource_is_refused_with_a_useful_message() {
        let mut resources = Resources::new();
        let id = resources.register("something.ttf", ResourceKind::Font, span());
        let mut cache = TextureCache::new();
        let error = cache.load(&resources, id, root()).expect_err("should refuse");
        assert_eq!(error, LoadError::WrongKind(ResourceKind::Font));
        assert!(error.to_string().contains("font"));
    }

    #[test]
    fn an_unregistered_handle_is_refused() {
        let resources = Resources::new();
        let bogus = ResourceId::from_raw(std::num::NonZeroU32::new(42).unwrap());
        let mut cache = TextureCache::new();
        assert_eq!(cache.load(&resources, bogus, root()), Err(LoadError::Unregistered));
    }

    #[test]
    fn a_corrupt_file_is_diagnosed_not_crashed() {
        // §34: never crash on a malformed asset when a diagnostic will do.
        let mut resources = Resources::new();
        // A real file that is definitively not a PNG.
        let id = resources.register("Cargo.toml", ResourceKind::Image, span());
        let mut cache = TextureCache::new();
        let error = cache.load(&resources, id, root()).expect_err("should fail");
        assert!(matches!(error, LoadError::Undecodable(_)), "got {error:?}");
    }

    #[test]
    fn load_all_continues_past_the_first_failure() {
        let mut resources = Resources::new();
        resources.register("missing-a.png", ResourceKind::Image, span());
        resources.register("examples/assets/mark.png", ResourceKind::Image, span());
        resources.register("missing-b.png", ResourceKind::Image, span());

        let mut cache = TextureCache::new();
        let diagnostics = cache.load_all(&resources, root());
        assert_eq!(diagnostics.len(), 2, "both failures should report");
        assert_eq!(cache.len(), 1, "the good one should still have loaded");
    }

    #[test]
    fn the_resolution_cap_is_honoured() {
        // A figure comfortably larger than the cap, or the test asserts
        // nothing: an image already under it would pass however the cap was
        // implemented.
        let mut resources = Resources::new();
        let id = resources.register("examples/assets/spiral.png", ResourceKind::Image, span());
        let mut cache = TextureCache::with_max_dimension(512);
        let texture = cache.load(&resources, id, root()).expect("loads");
        let (w, h) = texture.size();
        assert!(w <= 512 && h <= 512, "stored at {w}x{h}");
        assert!(w == 512 || h == 512, "and scaled to the cap rather than under it: {w}x{h}");
        assert_eq!(texture.source_size(), (2424, 2145), "authored size survives");
    }

    #[test]
    fn a_replaced_texture_hands_its_lineage_to_the_one_that_replaces_it() {
        // A film puts a new texture under one handle every frame. Each is a
        // different texture and has to be -- an upload of the last frame must
        // not be served for this one -- but something downstream also has to be
        // able to tell that the last frame is *gone*, or it keeps it.
        let id = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let other = ResourceId::from_raw(std::num::NonZeroU32::new(2).expect("nonzero"));
        let mut cache = TextureCache::new();
        let frame = |shade: u8| vec![shade; 8 * 8 * 4];

        cache.insert_rgba8(id, 8, 8, &frame(10)).expect("a frame");
        let (first, line) = {
            let texture = cache.get(id).expect("resident");
            (texture.uid(), texture.lineage())
        };
        assert_eq!(first, line, "the first texture under a handle starts the line");

        cache.insert_rgba8(id, 8, 8, &frame(20)).expect("the next frame");
        cache.insert_rgba8(id, 8, 8, &frame(30)).expect("and the one after");
        let texture = cache.get(id).expect("resident");
        assert_ne!(texture.uid(), first, "a new frame is a new texture");
        assert_eq!(texture.lineage(), line, "in the same line as the frames before it");

        // A different handle is a different line, however alike the pixels.
        cache.insert_rgba8(other, 8, 8, &frame(30)).expect("another figure");
        assert_ne!(cache.get(other).expect("resident").lineage(), line);
    }

    #[test]
    fn pixels_put_in_directly_do_not_build_a_mip_chain_until_one_is_wanted() {
        // The door a film's frames come through. See
        // `Texture::from_rgba8_deferred`.
        let id = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut cache = TextureCache::new();
        cache.insert_rgba8(id, 32, 32, &vec![200; 32 * 32 * 4]).expect("a frame");
        assert_eq!(cache.memory_usage(), 32 * 32 * 4);
    }

    #[test]
    fn an_opaque_picture_is_drawn_from_its_own_buffer_and_any_other_is_copied() {
        // A film's picture is 33 MB at 4K, and copying it on its way into a
        // texture was most of what showing it cost the thread that draws.
        let id = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut cache = TextureCache::new();
        let picture: Arc<Vec<u8>> =
            Arc::new((0..4 * 4).flat_map(|n| [n as u8 * 10, 7, 200, 255]).collect());
        cache.insert_shared_rgba8(id, 4, 4, &picture, true).expect("a picture");
        let texture = cache.get(id).expect("resident");
        let (_, _, stored) = texture.level_premultiplied(0);
        assert_eq!(stored.as_ptr(), picture.as_ptr(), "the decoder's buffer, not a copy of it");

        // The same picture through the copying door is the same texture.
        let other = ResourceId::from_raw(std::num::NonZeroU32::new(2).expect("nonzero"));
        cache.insert_rgba8(other, 4, 4, &picture).expect("a picture");
        let copied = cache.get(other).expect("resident").level_premultiplied(0).2.to_vec();
        assert_eq!(copied, cache.get(id).expect("resident").level_premultiplied(0).2);

        // Pixels that are not opaque are premultiplied into storage of their
        // own, so a half-transparent white is stored as half-bright.
        let translucent = Arc::new([255u8, 255, 255, 128].repeat(4));
        cache.insert_shared_rgba8(id, 2, 2, &translucent, false).expect("a picture");
        let (_, _, stored) = cache.get(id).expect("resident").level_premultiplied(0);
        assert_ne!(stored.as_ptr(), translucent.as_ptr());
        assert_eq!(&stored[..4], &[128, 128, 128, 128]);
    }
}
