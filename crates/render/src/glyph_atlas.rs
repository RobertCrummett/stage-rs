//! A cache of rasterized glyphs, keyed on the *exact* device transform.
//!
//! §6 ends its pipeline at `rasterization → GPU/text atlas`, and ADR-0005
//! settles the hard part: **an atlas populated at one size is wrong at every
//! other size**. §18 requires smooth arbitrary zoom, so caching a 48pt bitmap
//! and scaling it under the camera would be the screenshot-scaling §18
//! explicitly forbids. Glyphs are therefore re-rasterized at device resolution
//! and the cache exists only to stop "on demand" meaning "every frame".
//!
//! # Why the key is exact, and not quantized
//!
//! The first version of this module quantized: device size snapped to a
//! geometric ladder, horizontal position snapped to quarter-pixel buckets. That
//! bought reuse *during* a zoom, at the price of drawing text up to 9% from its
//! true size and up to an eighth of a pixel from its true position.
//!
//! It was the wrong trade, for two reasons that only became visible once the
//! cache was measured rather than reasoned about:
//!
//! - **It cannot be bypassed without changing the picture**, which contradicts
//!   the promise below and §63. A cache whose output differs from the thing it
//!   caches is not a cache.
//! - **It was not needed.** Quantization existed to raise the hit rate on a
//!   moving camera. Admission control (below) makes a moving camera cost
//!   nothing at all, which is strictly better than making it cheap.
//!
//! So the key carries the transform's linear part and the fractional part of
//! its translation as *raw bits*. Two glyphs share a mask when they would have
//! been rasterized identically, and never otherwise.
//!
//! # Admission: the second sighting, never the first
//!
//! Rasterizing into a mask and blitting it is **not** free relative to filling
//! the outline straight into the canvas, and a camera pan reuses nothing: every
//! glyph lands on a fresh fractional offset every frame. `examples/atlas_bench`
//! measures both workloads over twenty frames of 1704 glyphs:
//!
//! | | direct | eager cache | this design |
//! |---|---|---|---|
//! | static slide | 32.3 ms | 5.6 ms | **7.8 ms** |
//! | camera pan | 30.9 ms | **36.0 ms** | **32.5 ms** |
//! | pan residency | — | **23.6 MB** | **28 KB** |
//!
//! An eager cache — rasterize on first sight, keep it — is the obvious
//! implementation and it makes a pan *slower* than having no cache at all,
//! while retaining 23.6 MB in twenty frames. A fifteen-second pan would be
//! about a gigabyte. Glyphs were 33-43% of a frame on the reference decks
//! (history: those were removed, ADR-0017, and this has not been retaken), so
//! this is a stall an audience can see, bought in exchange for a speedup on
//! frames that were never the problem.
//!
//! Hence: [`GlyphAtlas::note`] records a key on its first sighting and builds
//! the mask only on its second. A pan sights each key once and pays a hash
//! probe; stationary text sights every key every frame and pays the
//! rasterization once, then hits forever.
//!
//! The residual 4% on a pan is bookkeeping — two hash lookups per glyph.
//!
//! # What it is actually worth, which is less than the above suggests
//!
//! Twelve lines of dense body text is not what a slide looks like.
//! `stage/tests/frame_cost.rs`'s `what_the_glyph_cache_is_worth` measured both
//! reference decks at 1920, and the honest numbers are much smaller. History:
//! those decks were removed (ADR-0017) and this has not been measured against
//! `examples/` since.
//!
//! | | uncached | cold | warm | moving |
//! |---|---|---|---|---|
//! | radiometric, 4 cores | 12.6 ms | 12.5 | **11.7** | 12.7 |
//! | ergodic, 4 cores | 12.2 ms | 12.1 | **10.7** | 12.2 |
//!
//! So: **7-14% off a frame that redraws with the text stationary**, nothing on
//! the frame a slide first appears on, and nothing on a moving one. Worth
//! having and not transformative — a real slide is mostly figure, and images
//! were dealt with separately (`RowSampler`, ADR-0014).
//!
//! The gap between 4.4x on body text and 1.1x on a real deck is the reminder
//! that a synthetic benchmark measures the thing it was built out of.
//!
//! # Residency follows the frame, rather than a budget guess
//!
//! Because sightings are per-frame, a key not seen this frame is a key this
//! frame does not want. [`GlyphAtlas::end_frame`] drops those outright, so what
//! stays resident is what the current picture actually draws — twelve lines of
//! 28pt text is about 50 KB — and a zoom sweep that touches a hundred thousand
//! distinct keys retains none of them. A byte budget survives only as a
//! backstop against a pathological single frame.
//!
//! # This is a cache, and nothing depends on it
//!
//! §63 requires outlines to stay in the scene. They do: the atlas can be
//! cleared, shrunk or bypassed entirely and **the same pixels come out**, only
//! slower. That is a stronger claim than the quantized design could make, and
//! `tests/atlas_blit.rs` holds it to bit-exactness rather than to a tolerance.
//!
//! # Layering
//!
//! The atlas has no idea what a font is. Its key is opaque integers, so this
//! module does not depend on `stage-text` and the text engine does not depend
//! on a renderer. The caller — which owns both — assigns font ids.

use crate::raster::scan_contours;
use stage_core::{Abs, FillRule, Path, Point, Rect, Transform};
use std::collections::HashMap;

/// What identifies a rasterized glyph.
///
/// `font` is assigned by the caller; the atlas only compares it. Two fonts must
/// never share an id, or one will serve the other's outlines.
///
/// The transform is carried as raw bits rather than as floats, so that the key
/// is `Eq + Hash` and so that "the same transform" means bitwise sameness.
/// Anything less exact would let one mask serve a position it was not
/// rasterized for, which is the whole failure this design exists to avoid.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct GlyphKey {
    /// Caller-assigned font identity.
    pub font: u64,
    /// Glyph index within that font.
    pub glyph: u16,
    /// The linear part of the device transform — scale, shear, rotation.
    linear: [u64; 4],
    /// The device translation, **whole pixels included**.
    ///
    /// It is tempting to key on only the fractional part, on the reasoning that
    /// a mask rasterized at one sub-pixel offset is valid at every whole-pixel
    /// offset of it. That reasoning is false here, and the way it fails is worth
    /// recording because it looks so much like it should hold.
    ///
    /// Curves are flattened by Wang's formula, whose segment count comes from a
    /// second difference — `p0 - 2*p1 + p2`. That is translation-invariant in
    /// exact arithmetic and *not* in `f64`: evaluated on coordinates around 880
    /// rather than around 16, the rounding differs, and a glyph of Segoe UI
    /// Symbol at 20pt flattened to **61 points at one origin and 60 at
    /// another**. Different polygon, different coverage, up to 7/255 in the
    /// interior of the glyph. Found by comparing whole reference slides, not by
    /// reasoning — the reasoning said it was fine.
    ///
    /// Keying on the whole translation costs a mask per position rather than
    /// per sub-pixel offset, which is a few hundred kilobytes and no speed: a
    /// still picture redraws every glyph at exactly the position it had last
    /// frame, which is the case the cache exists for.
    translation: [u64; 2],
}

impl GlyphKey {
    /// Builds a key from the transform that would place the glyph on the canvas.
    pub fn new(font: u64, glyph: u16, device: Transform) -> Self {
        Self {
            font,
            glyph,
            linear: [
                normalize(device.a).to_bits(),
                normalize(device.b).to_bits(),
                normalize(device.c).to_bits(),
                normalize(device.d).to_bits(),
            ],
            translation: [
                normalize(device.e.to_pt()).to_bits(),
                normalize(device.f.to_pt()).to_bits(),
            ],
        }
    }
}

/// Collapses `-0.0` onto `0.0`.
///
/// The two are equal as numbers and identical as geometry, but differ in their
/// bits, so without this a run that happened to produce one and then the other
/// would rasterize the same glyph twice and hit neither entry.
#[inline]
fn normalize(v: f64) -> f64 {
    v + 0.0
}

/// Whether a transform can be cached at all.
///
/// A non-finite or degenerate transform is left to the direct path rather than
/// given a special case here: it draws nothing useful either way, and the point
/// of the cache is that declining to use it is always safe.
pub fn is_cacheable(device: Transform) -> bool {
    device.a.is_finite()
        && device.b.is_finite()
        && device.c.is_finite()
        && device.d.is_finite()
        && device.e.to_pt().is_finite()
        && device.f.to_pt().is_finite()
        && device.determinant() != 0.0
}

/// A rasterized glyph: a coverage bitmap and where it sits relative to the
/// whole-pixel origin it is blitted at.
///
/// Tight to the inked area rather than to an em box. Most glyphs ink a small
/// fraction of their em, and a presentation touches thousands of them.
///
/// # Coverage is `f32`, not `u8`
///
/// Four times the memory, and not negotiable. The rasterizer computes analytic
/// coverage in `f32` and [`crate::Canvas::fill_contours`] blends it directly;
/// rounding it to a byte on the way into a mask makes the cached path differ
/// from the direct one by up to half of 1/255 per pixel. That is small, it is
/// still a visible change in the weight of text, and it would mean the cache
/// could not be switched on without moving every committed reference image.
/// Residency is bounded by the frame (see the module docs), so the four times
/// is being paid on tens of kilobytes.
#[derive(Clone, PartialEq, Debug)]
pub struct GlyphMask {
    width: u32,
    height: u32,
    left: i64,
    top: i64,
    coverage: Vec<f32>,
}

impl GlyphMask {
    /// An empty mask, for a glyph that inks nothing — a space, say.
    ///
    /// Worth caching rather than treating as a failure: otherwise every space
    /// on every slide is a cache miss that re-rasterizes nothing.
    pub fn blank() -> Self {
        Self { width: 0, height: 0, left: 0, top: 0, coverage: Vec::new() }
    }

    /// Whether the glyph inks anything.
    pub fn is_blank(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Mask dimensions in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Where the mask's top-left sits, in **absolute device pixels**.
    ///
    /// The mask carries its own position rather than an offset from a supplied
    /// origin, because the key already pins it to one device transform. That
    /// removes the class of bug where a caller supplies the wrong origin, and
    /// leaves [`crate::Canvas::blit_mask`] with nothing to get wrong.
    pub fn origin(&self) -> (i64, i64) {
        (self.left, self.top)
    }

    /// Coverage at a pixel within the mask, or zero outside it.
    #[inline]
    pub fn coverage_at(&self, x: u32, y: u32) -> f32 {
        if x >= self.width || y >= self.height {
            return 0.0;
        }
        self.coverage[(y as usize) * (self.width as usize) + (x as usize)]
    }

    /// The raw coverage buffer, row-major.
    pub fn coverage(&self) -> &[f32] {
        &self.coverage
    }

    /// Bytes this mask occupies, for the atlas budget.
    pub fn bytes(&self) -> usize {
        self.coverage.len() * size_of::<f32>()
    }

    /// Rasterizes an outline under the device transform that places it.
    ///
    /// **Unbounded**: the mask is as large as the transform makes it, which at
    /// a thousandfold zoom (§18's camera has no smaller limit) is gigabytes for
    /// one letter. Anything on a frame path wants
    /// [`GlyphMask::rasterize_within`]; this is for tests and benchmarks, which
    /// choose their own transforms.
    ///
    /// Deliberately the same work [`crate::Canvas::fill_path`] would do to the
    /// same outline: the same flattening, under the *same transform*, at the
    /// same tolerance, with the same fill rule and antialiasing, through the
    /// same `scan_contours`. Only the destination differs.
    ///
    /// "Under the same transform" is load-bearing. Flattening is not invariant
    /// under translation in floating point (see [`GlyphKey`]), so a mask
    /// flattened at a convenient origin and moved into place is a *different
    /// polygon* from the one a direct fill produces. The contours are therefore
    /// flattened at their true device position and only then shifted into the
    /// buffer, by a whole number of pixels — which is exact, since the shift is
    /// within a factor of two of the coordinate it is subtracted from.
    pub fn rasterize(outline: &Path, device: Transform, tolerance: f64) -> Self {
        Self::rasterize_within(outline, device, tolerance, usize::MAX)
            .expect("an unbounded budget refuses nothing")
    }

    /// The same, refusing anything that would not fit `budget` bytes.
    ///
    /// `None` means *not rasterized*, and is deliberately not a blank mask: a
    /// blank is a glyph that inks nothing and the draw path treats it as
    /// finished, so returning one here would make a letter vanish rather than
    /// fall back to filling its outline.
    ///
    /// # Why the size is computed before the buffer is allocated
    ///
    /// A mask is `width * height * 4` bytes of coverage, and the two dimensions
    /// come from the device transform, which the camera drives. §18 requires
    /// smooth arbitrary zoom and the runtime allows a factor of a thousand, at
    /// which one 28pt letter is tens of thousands of pixels across — tens of
    /// gigabytes, allocated and scanned before any budget was consulted. The
    /// bound is therefore checked on the *arithmetic*, before `vec!`, rather
    /// than on the mask afterwards.
    pub fn rasterize_within(
        outline: &Path,
        device: Transform,
        tolerance: f64,
        budget: usize,
    ) -> Option<Self> {
        let contours = outline.flatten(device, tolerance);

        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for contour in &contours {
            for point in &contour.points {
                for axis in 0..2 {
                    min[axis] = min[axis].min(point[axis]);
                    max[axis] = max[axis].max(point[axis]);
                }
            }
        }
        if !(min[0].is_finite() && min[1].is_finite() && max[0] > min[0] && max[1] > min[1]) {
            return Some(Self::blank());
        }

        let left = min[0].floor();
        let top = min[1].floor();
        let width = (max[0].ceil() - left) as u32;
        let height = (max[1].ceil() - top) as u32;
        if width == 0 || height == 0 {
            return Some(Self::blank());
        }
        // Saturating, because a saturated `as u32` on either dimension makes
        // the product overflow: the answer wanted is "far too big", and any
        // number past the budget says it.
        let bytes = u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(size_of::<f32>() as u64);
        if bytes > budget as u64 {
            return None;
        }

        // Scanned in **absolute device coordinates**, exactly as a direct fill
        // would scan them, and only the *output* is moved into a tight buffer.
        //
        // The tempting alternative is to shift the contours to the buffer's
        // origin first. It is wrong for the same reason keying on a fractional
        // offset is wrong: an edge crossing is `x0 + t * dx`, and evaluating
        // that around 613 rather than around 11 rounds differently. Shifting
        // first left one pixel of ninety reference slides differing in the
        // `f32` canvas -- invisible at eight bits, but not the same number, and
        // "the same, near enough" is what this cache exists not to be.
        //
        // The one-pixel margins match what `fill_contours` passes for a whole
        // canvas, so `scan_contours` narrows its span to the same range and its
        // edge pixels clamp against the same bound. Rows and columns outside
        // the mask are dropped by the callback; they carry no coverage, since
        // the geometry does not reach them.
        let bound = |v: f64| Abs::pt(v);
        let region = Rect::from_corners(
            Point::new(bound(left), bound(top)),
            Point::new(bound(left + f64::from(width) + 1.0), bound(top + f64::from(height) + 1.0)),
        );

        let mut coverage = vec![0f32; (width as usize) * (height as usize)];
        let (left_px, top_px) = (left as i64, top as i64);
        scan_contours(
            &contours,
            // Non-zero is the rule for glyph outlines: counters are wound
            // opposite their contours precisely so non-zero cuts them out.
            FillRule::NonZero,
            true,
            (left_px + i64::from(width) + 1).max(0) as usize,
            (top_px + i64::from(height) + 1).max(0) as u32,
            region,
            |y, x_offset, row| {
                let Some(local_y) = i64::from(y).checked_sub(top_px) else { return };
                if local_y < 0 || local_y >= i64::from(height) {
                    return;
                }
                let base = (local_y as usize) * (width as usize);
                for (i, &cov) in row.iter().enumerate() {
                    if cov <= 0.0 {
                        continue;
                    }
                    let local_x = (x_offset as i64) + (i as i64) - left_px;
                    if local_x < 0 || local_x >= i64::from(width) {
                        continue;
                    }
                    // `min(1.0)` and nothing else, which is exactly what
                    // `fill_contours` applies before blending. Storing the
                    // clamped value rather than the raw one keeps the two
                    // paths bit-identical without the blit repeating work.
                    coverage[base + local_x as usize] = cov.min(1.0);
                }
            },
        );

        Some(Self { width, height, left: left_px, top: top_px, coverage })
    }
}

/// Flattening tolerance in device pixels.
///
/// Deliberately the same value the canvas uses. It is tempting to relax this —
/// a quarter pixel looks well below what anti-aliased coverage can express —
/// but [`crate::raster::DEFAULT_TOLERANCE`] explains why that reasoning fails:
/// flattening error is *one-sided*, since a flattened curve is always an
/// inscribed polygon and never a circumscribed one, so it accumulates into a
/// systematic area deficit instead of averaging out.
///
/// The practical consequence is sharper than the theory. A mask flattened at
/// 0.25 differed from the same outline filled directly at 0.1 by up to 28/255
/// in coverage at 24 ppem — a visible difference in weight, and a violation of
/// the promise that the atlas is a cache which changes speed and nothing else.
/// Caught by `tests/atlas_blit.rs`.
pub const TOLERANCE: f64 = crate::raster::DEFAULT_TOLERANCE;

/// How the atlas has been performing. §68 asks for real measurements rather
/// than intuition about caches.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct AtlasStats {
    /// Draws served from a resident mask.
    pub hits: u64,
    /// Draws that fell through to the direct path.
    pub misses: u64,
    /// Masks built — necessarily fewer than `misses`, because admission builds
    /// nothing on a key's first sighting.
    pub rasterized: u64,
    /// Entries dropped: unsighted at the end of a frame, or over budget.
    pub evictions: u64,
    /// Bytes of coverage currently resident.
    pub bytes: usize,
    /// Entries currently resident, including keys sighted once that carry no
    /// mask yet.
    pub entries: usize,
    /// Keys that will never be given a mask, because one would not fit the
    /// budget.
    ///
    /// A zoom deep enough to make one glyph larger than the whole atlas is the
    /// case, and it is not an error: the direct path draws those correctly.
    /// Worth counting because a frame that suddenly stops hitting the cache
    /// otherwise looks like the cache having been switched off.
    pub refused: u64,
}

impl AtlasStats {
    /// Fraction of draws served from the cache, or `None` before any draw.
    pub fn hit_rate(&self) -> Option<f64> {
        let total = self.hits + self.misses;
        (total > 0).then_some(self.hits as f64 / total as f64)
    }
}

struct Entry {
    /// `None` until the key has been sighted a second time.
    mask: Option<GlyphMask>,
    /// Frame this key was last sighted in.
    seen: u64,
    /// Whether building a mask for this key was tried and refused.
    ///
    /// Without it a glyph too large for the budget was re-rasterized on every
    /// frame that sighted it — the one case where the cache costs strictly more
    /// than having none, since the work is thrown away each time and the direct
    /// path still has to draw the glyph. `mask: None` alone cannot say this: it
    /// is also what a key sighted exactly once looks like.
    refused: bool,
}

/// A cache of rasterized glyphs with per-frame admission and residency.
///
/// The usual shape of a frame:
///
/// ```text
/// atlas.begin_frame();
/// for each glyph:  atlas.note(key, || GlyphMask::rasterize(..));   // prepass
/// for each glyph:  match atlas.peek(&key) { Some(m) => blit, None => fill }
/// atlas.end_frame();
/// ```
///
/// The prepass is separate from the draw so that the draw needs only `&self`:
/// the software renderer splits a canvas into horizontal bands across threads,
/// and a cache mutated during drawing would need a lock on the hottest path in
/// the renderer. Sighting is single-threaded and cheap; drawing is parallel and
/// read-only.
pub struct GlyphAtlas {
    entries: HashMap<GlyphKey, Entry>,
    budget: usize,
    bytes: usize,
    frame: u64,
    hits: u64,
    misses: u64,
    rasterized: u64,
    evictions: u64,
    refused: u64,
}

impl GlyphAtlas {
    /// Default budget: 16 MB of coverage.
    ///
    /// A backstop, not the mechanism. Residency is normally governed by what
    /// the current frame sights, which for real slides is two orders of
    /// magnitude under this.
    pub const DEFAULT_BUDGET: usize = 16 * 1024 * 1024;

    /// An atlas with the default budget.
    pub fn new() -> Self {
        Self::with_budget(Self::DEFAULT_BUDGET)
    }

    /// An atlas with an explicit byte budget.
    ///
    /// A budget of zero is legal and makes every draw a miss, which is the
    /// honest way to measure what the cache is worth.
    pub fn with_budget(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            bytes: 0,
            frame: 0,
            hits: 0,
            misses: 0,
            rasterized: 0,
            evictions: 0,
            refused: 0,
        }
    }

    /// Opens a frame's sighting pass.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// Records that this frame wants `key`, building its mask on the *second*
    /// consecutive frame that wants it.
    ///
    /// `rasterize` is called at most once per key and only on a second
    /// sighting, so a caller may do the work of fetching an outline lazily.
    ///
    /// It is handed the byte budget a mask has to fit in and may answer `None`
    /// to say it will not fit — which is how a glyph the camera has blown up to
    /// gigabytes is declined **before** the buffer is allocated rather than
    /// after. A refusal is remembered, so the question is asked once per key
    /// and not once per frame; see [`Entry::refused`].
    pub fn note(&mut self, key: GlyphKey, rasterize: impl FnOnce(usize) -> Option<GlyphMask>) {
        let frame = self.frame;
        let budget = self.budget;
        match self.entries.get_mut(&key) {
            None => {
                // First sighting. Remember it and let the draw go the direct
                // way; if the picture is moving, this key will never be seen
                // again and rasterizing a mask for it would be pure loss.
                self.entries.insert(key, Entry { mask: None, seen: frame, refused: false });
            }
            Some(entry) => {
                entry.seen = frame;
                if entry.mask.is_some() || entry.refused {
                    return;
                }
                // A mask too large to fit the budget alone is not retained:
                // keeping it would mean evicting everything else to hold one
                // glyph. The direct path draws it, correctly, every frame.
                let Some(mask) = rasterize(budget) else {
                    entry.refused = true;
                    self.refused += 1;
                    return;
                };
                let bytes = mask.bytes();
                if bytes > budget {
                    entry.refused = true;
                    self.refused += 1;
                    return;
                }
                entry.mask = Some(mask);
                self.bytes += bytes;
                self.rasterized += 1;
                self.evict_to_budget();
            }
        }
    }

    /// The mask for `key` if one is resident, counting a hit or a miss.
    ///
    /// This is the single-threaded draw path and the one that keeps the
    /// statistics honest.
    pub fn get(&mut self, key: &GlyphKey) -> Option<&GlyphMask> {
        if self.entries.get(key).and_then(|e| e.mask.as_ref()).is_some() {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        self.entries.get(key).and_then(|e| e.mask.as_ref())
    }

    /// The mask for `key` without counting anything, and without needing
    /// `&mut`. This is what the parallel draw path uses.
    #[inline]
    pub fn peek(&self, key: &GlyphKey) -> Option<&GlyphMask> {
        self.entries.get(key).and_then(|e| e.mask.as_ref())
    }

    /// Adds to the hit and miss counters from a draw pass that used [`peek`].
    ///
    /// The band threads cannot touch the counters themselves — they hold `&self`
    /// — so they count locally and hand the totals back here.
    ///
    /// [`peek`]: GlyphAtlas::peek
    pub fn record(&mut self, hits: u64, misses: u64) {
        self.hits += hits;
        self.misses += misses;
    }

    /// Closes the frame, dropping everything this frame did not sight.
    ///
    /// This is the residency policy. A key the current picture does not draw is
    /// a key worth nothing, and holding it would let a camera sweep accumulate
    /// every intermediate position it passed through.
    pub fn end_frame(&mut self) {
        let frame = self.frame;
        let mut freed = 0;
        let before = self.entries.len();
        self.entries.retain(|_, entry| {
            if entry.seen == frame {
                return true;
            }
            freed += entry.mask.as_ref().map_or(0, GlyphMask::bytes);
            false
        });
        self.bytes -= freed;
        self.evictions += (before - self.entries.len()) as u64;
    }

    /// Drops everything. The scene is unaffected — outlines live there (§63).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    /// Current counters.
    pub fn stats(&self) -> AtlasStats {
        AtlasStats {
            hits: self.hits,
            misses: self.misses,
            rasterized: self.rasterized,
            evictions: self.evictions,
            bytes: self.bytes,
            entries: self.entries.len(),
            refused: self.refused,
        }
    }

    /// Evicts least-recently-sighted masks until within budget.
    ///
    /// Only masks are dropped, and only their entries with them: a key sighted
    /// once carries no coverage, so evicting it would free nothing while
    /// throwing away the sighting that admission depends on.
    fn evict_to_budget(&mut self) {
        while self.bytes > self.budget {
            let victim = self
                .entries
                .iter()
                .filter(|(_, e)| e.mask.is_some())
                .min_by_key(|(_, e)| e.seen)
                .map(|(k, _)| *k);
            let Some(victim) = victim else { break };
            if let Some(entry) = self.entries.remove(&victim) {
                self.bytes -= entry.mask.as_ref().map_or(0, GlyphMask::bytes);
                self.evictions += 1;
            }
        }
    }
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for GlyphAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlyphAtlas")
            .field("budget", &self.budget)
            .field("stats", &self.stats())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square, as a stand-in for an outline. The atlas does not know what a
    /// font is, so a rectangle exercises it exactly as a letter would.
    fn square() -> Path {
        Path::rect(Rect::from_corners(
            Point::new(Abs::pt(0.0), Abs::pt(0.0)),
            Point::new(Abs::pt(6.0), Abs::pt(6.0)),
        ))
    }

    fn at(x: f64, y: f64) -> Transform {
        Transform::translate(Abs::pt(x), Abs::pt(y))
    }

    #[test]
    fn the_first_sighting_of_a_key_builds_nothing() {
        let mut atlas = GlyphAtlas::new();
        atlas.begin_frame();
        atlas
            .note(GlyphKey::new(0, 1, at(2.0, 3.0)), |_| panic!("must not rasterize on sight one"));
        assert_eq!(atlas.stats().rasterized, 0);
        assert!(atlas.peek(&GlyphKey::new(0, 1, at(2.0, 3.0))).is_none());
    }

    #[test]
    fn the_second_sighting_builds_the_mask() {
        let key = GlyphKey::new(0, 1, at(2.0, 3.0));
        let mut atlas = GlyphAtlas::new();
        for _ in 0..2 {
            atlas.begin_frame();
            atlas.note(key, |b| GlyphMask::rasterize_within(&square(), at(0.0, 0.0), TOLERANCE, b));
            atlas.end_frame();
        }
        assert_eq!(atlas.stats().rasterized, 1);
        assert!(atlas.peek(&key).is_some());
    }

    /// The property the whole admission policy exists for: a moving picture
    /// never repeats a key, so it must never pay to rasterize one.
    #[test]
    fn a_moving_picture_rasterizes_nothing_and_retains_nothing() {
        let mut atlas = GlyphAtlas::new();
        for frame in 0..60 {
            atlas.begin_frame();
            // A different subpixel offset every frame, as a camera pan gives.
            let x = f64::from(frame) * 0.37;
            atlas.note(GlyphKey::new(0, 1, at(x, 0.0)), |_| {
                panic!("a key seen once must not be rasterized")
            });
            atlas.end_frame();
        }
        let stats = atlas.stats();
        assert_eq!(stats.rasterized, 0);
        assert_eq!(stats.bytes, 0, "a sweep must not accumulate residency");
        assert_eq!(stats.entries, 1, "only the current frame's sighting is held");
    }

    #[test]
    fn a_key_not_sighted_this_frame_is_dropped_with_its_mask() {
        let key = GlyphKey::new(0, 1, at(2.0, 3.0));
        let mut atlas = GlyphAtlas::new();
        for _ in 0..2 {
            atlas.begin_frame();
            atlas.note(key, |b| GlyphMask::rasterize_within(&square(), at(0.0, 0.0), TOLERANCE, b));
            atlas.end_frame();
        }
        assert!(atlas.stats().bytes > 0);

        atlas.begin_frame();
        atlas.end_frame();
        assert_eq!(atlas.stats().bytes, 0);
        assert_eq!(atlas.stats().entries, 0);
        assert!(atlas.peek(&key).is_none());
    }

    /// Any move at all is a different key, whole-pixel moves included.
    ///
    /// The tempting alternative -- share a mask across whole-pixel offsets --
    /// is unsound, and [`GlyphKey`] records why. This test is what stops
    /// somebody re-deriving that temptation and finding it plausible.
    #[test]
    fn every_distinct_position_is_a_distinct_key() {
        let base = GlyphKey::new(0, 1, at(2.25, 3.5));
        assert_eq!(base, GlyphKey::new(0, 1, at(2.25, 3.5)));
        assert_ne!(base, GlyphKey::new(0, 1, at(9.25, 3.5)), "a whole-pixel move");
        assert_ne!(base, GlyphKey::new(0, 1, at(2.25, 41.5)), "a whole-row move");
        assert_ne!(base, GlyphKey::new(0, 1, at(2.5, 3.5)), "a sub-pixel move");
        assert_ne!(base, GlyphKey::new(0, 1, at(2.25, 3.75)), "a sub-row move");
    }

    /// A mask must land exactly where a direct fill would have put the ink.
    #[test]
    fn a_mask_reports_the_device_pixels_it_covers() {
        let mask = GlyphMask::rasterize(&square(), at(20.5, 30.5), TOLERANCE);
        // A 6x6 square from 20.5 to 26.5 inks pixels 20..=26 each way.
        assert_eq!(mask.origin(), (20, 30));
        assert_eq!(mask.size(), (7, 7));

        let flush = GlyphMask::rasterize(&square(), at(20.0, 30.0), TOLERANCE);
        assert_eq!(flush.origin(), (20, 30));
        assert_eq!(flush.size(), (6, 6));
    }

    #[test]
    fn scale_and_shear_are_part_of_the_key() {
        let plain = GlyphKey::new(0, 1, at(0.0, 0.0));
        let scaled = GlyphKey::new(0, 1, Transform::uniform_scale(2.0).post_concat(at(0.0, 0.0)));
        assert_ne!(plain, scaled);

        // A hair's difference in scale is a different rasterization, so it must
        // be a different key. This is the quantization the ladder used to do.
        let a = GlyphKey::new(0, 1, Transform::uniform_scale(2.0));
        let b = GlyphKey::new(0, 1, Transform::uniform_scale(2.000_000_001));
        assert_ne!(a, b);
    }

    #[test]
    fn negative_zero_does_not_split_a_key() {
        let a = GlyphKey::new(0, 1, Transform::new(1.0, 0.0, 0.0, 1.0, Abs::ZERO, Abs::ZERO));
        let b = GlyphKey::new(0, 1, Transform::new(1.0, -0.0, -0.0, 1.0, Abs::ZERO, Abs::ZERO));
        assert_eq!(a, b);
    }

    #[test]
    fn a_degenerate_transform_is_not_cacheable() {
        assert!(is_cacheable(Transform::uniform_scale(2.0)));
        assert!(!is_cacheable(Transform::scale(0.0, 1.0)));
        assert!(!is_cacheable(Transform::uniform_scale(f64::NAN)));
        assert!(!is_cacheable(Transform::translate(Abs::pt(f64::INFINITY), Abs::ZERO)));
    }

    /// A budget too small for a single mask must not evict the world trying to
    /// fit it. The draw falls through to the direct path, which is always safe.
    ///
    /// Counting the closure is the whole test. Asserting only `peek` and
    /// `bytes` could not fail: both answer the same before the fix and after
    /// it, and the bug was that the refusal was *repeated* — rasterized,
    /// measured, thrown away, every frame the key was sighted in.
    #[test]
    fn a_mask_larger_than_the_budget_is_built_once_and_not_retained() {
        let key = GlyphKey::new(0, 1, at(0.0, 0.0));
        let mut atlas = GlyphAtlas::with_budget(4);
        let mut asked = 0usize;
        for _ in 0..5 {
            atlas.begin_frame();
            atlas.note(key, |b| {
                asked += 1;
                GlyphMask::rasterize_within(&square(), at(0.0, 0.0), TOLERANCE, b)
            });
            atlas.end_frame();
        }
        assert_eq!(asked, 1, "the refusal must be remembered, not re-tried every frame");
        assert!(atlas.peek(&key).is_none());
        assert_eq!(atlas.stats().bytes, 0);
        assert_eq!(atlas.stats().rasterized, 0);
        assert_eq!(atlas.stats().refused, 1);
    }

    /// A glyph the camera has blown up past the budget must not be *allocated*
    /// before it is refused.
    ///
    /// §18's camera zooms to a factor of a thousand, at which one letter is a
    /// mask of gigabytes — computed, filled and only then measured against the
    /// budget. The size is arithmetic on two numbers, so it can be known before
    /// a byte is asked for.
    #[test]
    fn a_glyph_blown_up_past_the_budget_allocates_nothing() {
        // A 6pt square at a thousandfold zoom is 6000 x 6000 pixels: 144 MB of
        // `f32` coverage, against the default sixteen.
        let huge = Transform::uniform_scale(1000.0);
        assert!(
            GlyphMask::rasterize_within(&square(), huge, TOLERANCE, GlyphAtlas::DEFAULT_BUDGET)
                .is_none(),
            "a mask past the budget must be refused rather than built"
        );

        let key = GlyphKey::new(0, 1, huge);
        let mut atlas = GlyphAtlas::new();
        for _ in 0..2 {
            atlas.begin_frame();
            atlas.note(key, |b| GlyphMask::rasterize_within(&square(), huge, TOLERANCE, b));
            atlas.end_frame();
        }
        assert_eq!(atlas.stats().rasterized, 0, "nothing that large may be retained");
        assert_eq!(atlas.stats().bytes, 0);
        // And the draw path is told nothing is resident, so it fills the
        // outline itself — which is correct, merely slower.
        assert!(atlas.peek(&key).is_none());
    }

    #[test]
    fn an_empty_outline_caches_as_a_blank_rather_than_failing() {
        let key = GlyphKey::new(0, 1, at(0.0, 0.0));
        let mut atlas = GlyphAtlas::new();
        for _ in 0..2 {
            atlas.begin_frame();
            atlas.note(key, |b| {
                GlyphMask::rasterize_within(&Path::new(), at(0.0, 0.0), TOLERANCE, b)
            });
            atlas.end_frame();
        }
        let mask = atlas.peek(&key).expect("a blank is still an entry");
        assert!(mask.is_blank());
        assert_eq!(mask.bytes(), 0);
    }

    #[test]
    fn a_mask_is_tight_to_the_ink() {
        // A 6x6 square at a half-pixel offset touches seven pixels each way.
        assert_eq!(GlyphMask::rasterize(&square(), at(0.5, 0.5), TOLERANCE).size(), (7, 7));
        assert_eq!(GlyphMask::rasterize(&square(), at(0.0, 0.0), TOLERANCE).size(), (6, 6));
    }
}
