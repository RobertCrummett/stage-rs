//! Textures: decoded images, downsampled, with a mip chain.
//!
//! AGENTS.md §8 requires image scaling, cropping, transparency and positioning,
//! and warns that large images must not require unnecessary CPU copies every
//! frame. §31 requires resources be cached rather than repeatedly decoded.
//!
//! # Why downsampling is a requirement, not an optimisation
//!
//! `Sponsors.png` in the reference decks was **13333 x 7500** — 100 megapixels,
//! 400 MB as RGBA8 — and it was placed at `width: 100%`, which on a 4K display
//! is about 3840 px of actual demand. Storing it at full resolution would cost
//! a hundred times the memory that can possibly be displayed, and sampling it
//! naively would read scattered source pixels for every destination pixel,
//! thrashing cache on every frame.
//!
//! So a texture is capped at [`DEFAULT_MAX_DIMENSION`] on decode, and carries a
//! mip chain below that. Both are policy rather than physics, and both are
//! adjustable, but neither is optional at these asset sizes.
//!
//! History: those decks were removed (ADR-0017). The figures are kept because
//! the argument is about what a scientific figure exported from a GIS package
//! is *like*, which has not changed, and `Sponsors.png` is named again below.
//!
//! # Premultiplied alpha, and why it matters here
//!
//! Levels are stored **premultiplied**. This is not a micro-optimisation; it is
//! a correctness requirement for downsampling.
//!
//! Averaging non-premultiplied pixels lets the colour of a fully transparent
//! pixel contribute to its neighbours. A logo exported on a transparent
//! background usually has black in its invisible pixels, so every mip level
//! would grow a dark halo around the artwork — the classic "black fringe" bug.
//! Premultiplying first weights each colour by its own alpha, so invisible
//! pixels contribute nothing. `cgem-logo.png` had exactly this structure, and
//! appeared on the title slide of both reference decks — history, since those
//! were removed (ADR-0017); any logo exported with transparency is the same
//! case.

use stage_core::{Abs, Color, Point, Rect, Transform};
use std::sync::Arc;

/// Largest dimension a texture is stored at, in pixels.
///
/// 4096 comfortably exceeds a 16-inch-wide page on a 4K display (~3840 px), so
/// the reference decks never sample beyond level 0 at full-screen scale.
pub const DEFAULT_MAX_DIMENSION: u32 = 4096;

/// One resolution of a texture, premultiplied RGBA8.
///
/// The pixels are shared, so that a texture can be made over a film's picture
/// without copying it: an opaque picture premultiplies to itself, and a 4K one
/// is 33 MB that the thread drawing the slide used to copy thirty times a
/// second (see [`Texture::from_opaque_rgba8_shared`]). Shared storage also
/// makes a copy of a texture -- `Arc::make_mut` on a cache another thread is
/// drawing from -- cost a count rather than every level's pixels.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Level {
    width: u32,
    height: u32,
    pixels: Arc<Vec<u8>>,
}

impl Level {
    /// Reads a pixel, clamping coordinates to the edge.
    ///
    /// Clamping rather than wrapping: an image sampled slightly outside its own
    /// bounds should repeat its edge, not its opposite edge.
    #[inline]
    fn texel(&self, x: i64, y: i64) -> [f32; 4] {
        let x = x.clamp(0, self.width as i64 - 1) as usize;
        let y = y.clamp(0, self.height as i64 - 1) as usize;
        let i = (y * self.width as usize + x) * 4;
        [
            BYTE_TO_UNIT[self.pixels[i] as usize],
            BYTE_TO_UNIT[self.pixels[i + 1] as usize],
            BYTE_TO_UNIT[self.pixels[i + 2] as usize],
            BYTE_TO_UNIT[self.pixels[i + 3] as usize],
        ]
    }
}

/// A bilinear sampler with everything constant along one output row worked out.
///
/// # Why this exists
///
/// Drawing a full-bleed figure at 1920x1080 cost 96 ms, of which **90 was the
/// sampler**: with `sample_color` replaced by a constant, the same figure cost
/// 6.1 ms — the same as a plain rectangle. So the write path, the coverage
/// machinery and the compositing were never the problem, and neither was the
/// canvas's pixel format.
///
/// What the general sampler redoes two million times is the *vertical* half of
/// a bilinear tap. Along a row the sample point moves by `(du, dv)`, and `dv`
/// is zero whenever the image is axis-aligned — no rotation, no skew — which a
/// figure placed on a slide almost always is. Then `v` is the same for every
/// pixel in the row, and so are the two source rows being blended, the vertical
/// fraction between them, and their byte offsets. One `floor`, one saturating
/// cast, one multiply and two clamps, hoisted out of the innermost loop in the
/// renderer.
///
/// The arithmetic is otherwise the same operations in the same order as
/// [`sample_level`], deliberately: this must produce the same bits, because
/// every committed reference image is a claim about them.
struct RowSampler<'a> {
    level: &'a Level,
    width: f64,
    max_x: i64,
    /// Byte offsets of the two source rows this output row blends.
    row0: usize,
    row1: usize,
    /// How far between them.
    fy: f32,
}

impl<'a> RowSampler<'a> {
    /// Prepares to sample one output row at texture coordinate `v`.
    fn new(level: &'a Level, v: f64) -> Self {
        let y = v * f64::from(level.height) - 0.5;
        let y0 = y.floor();
        let fy = (y - y0) as f32;
        let y0 = y0 as i64;
        let max_y = i64::from(level.height) - 1;
        let stride = level.width as usize * 4;
        Self {
            level,
            width: f64::from(level.width),
            max_x: i64::from(level.width) - 1,
            row0: y0.clamp(0, max_y) as usize * stride,
            row1: (y0 + 1).clamp(0, max_y) as usize * stride,
            fy,
        }
    }

    /// One premultiplied sample.
    #[inline]
    fn at(&self, u: f64) -> [f32; 4] {
        let x = u * self.width - 0.5;
        let x0 = x.floor();
        let fx = (x - x0) as f32;
        let x0 = x0 as i64;
        let a = x0.clamp(0, self.max_x) as usize * 4;
        let b = (x0 + 1).clamp(0, self.max_x) as usize * 4;

        let px = &self.level.pixels;
        let mut out = [0.0f32; 4];
        for i in 0..4 {
            let c00 = BYTE_TO_UNIT[px[self.row0 + a + i] as usize];
            let c10 = BYTE_TO_UNIT[px[self.row0 + b + i] as usize];
            let c01 = BYTE_TO_UNIT[px[self.row1 + a + i] as usize];
            let c11 = BYTE_TO_UNIT[px[self.row1 + b + i] as usize];
            let top = c00 + (c10 - c00) * fx;
            let bottom = c01 + (c11 - c01) * fx;
            out[i] = top + (bottom - top) * self.fy;
        }
        out
    }
}

/// Every byte value as a fraction of one.
///
/// This replaced four divisions per texel. Bilinear sampling reads four texels,
/// so a pixel cost **sixteen** divisions — at twenty-odd cycles each, on two
/// million pixels, that was most of what drawing a full-screen image cost.
///
/// A table rather than a multiply by `1.0 / 255.0`, because the reciprocal of
/// 255 is not exact in binary and multiplying by it would round differently
/// from dividing. Every entry here is the value the division produced, so the
/// pixels are the same ones and the ninety reference images do not move. One
/// kilobyte, read constantly, which is as hot as memory gets.
const BYTE_TO_UNIT: [f32; 256] = {
    let mut table = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        table[i] = i as f32 / 255.0;
        i += 1;
    }
    table
};

/// A window onto part of the source, at higher resolution than any mip level.
///
/// The answer to AGENTS.md §18 for raster figures. A mip chain can only get
/// *coarser* than what was stored, so once the camera magnifies past level
/// zero there is nothing left to show and the image goes soft — which is
/// exactly the "screenshot, scaled" that §18 forbids.
///
/// Storing the whole source instead is not an option at these sizes:
/// `Sponsors.png` is 100 megapixels, 400 MB as RGBA. But a *window* is bounded
/// by the viewport rather than by the file, because however far the camera
/// zooms in, it can only ever show a screenful. So the detail that is loaded is
/// the part being looked at, and it costs the same whether the figure is 4
/// megapixels or 400.
#[derive(Clone, PartialEq, Debug)]
struct Detail {
    /// The region of the source it covers, in normalised coordinates.
    u0: f64,
    v0: f64,
    u1: f64,
    v1: f64,
    /// Its texels per source pixel. Compared against a mip level's, to be sure
    /// the window is actually an improvement before preferring it.
    resolution: f64,
    level: Level,
}

/// A texture's identity, unique for the life of the process.
///
/// Minted by [`Texture::uid`]'s owner at construction. Two textures decoded
/// from the same file are two textures and get two ids: the point is not to
/// deduplicate content but to let a cache elsewhere know, soundly, whether the
/// thing it uploaded is still the thing it is being asked about.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct TextureId(u64);

impl TextureId {
    /// The next unused identity.
    fn next() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // `Relaxed` is enough: the only requirement is that no two calls return
        // the same value, and nothing is ordered against this.
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A decoded image ready to be drawn.
#[derive(Clone, PartialEq, Debug)]
pub struct Texture {
    /// What distinguishes this texture from every other one ever made.
    ///
    /// A `ResourceId` identifies an asset *within one deck's* resource table
    /// and says nothing across two, so a downstream cache keyed on one serves
    /// the wrong picture — which is not hypothetical, it cost a title slide in
    /// the D3D11 backend. Level dimensions and pixel-buffer addresses are no
    /// better: an allocation freed and remade lands wherever it lands.
    ///
    /// So identity is minted here, once, and is unique for the life of the
    /// process. A consumer that uploads a texture somewhere else can key on it
    /// and be right by construction.
    uid: TextureId,
    /// How many times the detail window has been set or cleared.
    ///
    /// A detail window changes a texture *in place*, so its [`TextureId`] stays
    /// the same and a downstream cache keyed on that alone would serve the old
    /// window — or none. This is the rest of the key.
    detail_age: u32,
    /// Which texture this one stands in the place of, if it replaced one.
    ///
    /// See [`Texture::lineage`].
    lineage: TextureId,
    /// The mip chain, finest first. Level zero is always there; the rest are
    /// either all built at construction or each built the first time something
    /// asks for it. See [`Texture::from_rgba8_deferred`].
    levels: Vec<std::sync::OnceLock<Level>>,
    /// A higher-resolution window, when the camera has asked for one.
    detail: Option<Detail>,
    /// Whether the finest levels have been dropped to save memory.
    ///
    /// A shed texture still draws — that is the entire point of shedding rather
    /// than forgetting — but it draws softly, and whoever set the budget should
    /// read the file again when there is room.
    shed: bool,
    /// The dimensions the image was decoded at, before any cap was applied.
    ///
    /// Kept because layout must use the *authored* aspect ratio, not whatever
    /// the storage cap rounded it to.
    source_width: u32,
    source_height: u32,
}

/// Turns a premultiplied sample back into this project's straight-alpha colour.
///
/// One division rather than three. `r / a, g / a, b / a` is the obvious
/// spelling and costs about sixty cycles a pixel — two million of them for a
/// full-screen image, which was a third of what drawing one cost.
///
/// Not bit-identical to dividing three times: `x * (1/a)` rounds once more.
/// The difference is a unit in the last place of an `f32`, four thousand times
/// smaller than the smallest step a colour channel can take once it is written
/// out as a byte.
#[inline]
fn unpremultiply(r: f32, g: f32, b: f32, a: f32) -> Color {
    // An opaque texel needs no division at all, and a photograph is opaque on
    // every one of its pixels. This runs once per drawn pixel, so a full-bleed
    // figure was paying two million reciprocals to divide by one.
    //
    // Exact rather than approximate: `BYTE_TO_UNIT[255]` is 1.0, and the
    // bilinear blend of four alphas that are all 1.0 is `1 + (1 - 1) * f`,
    // which is 1.0 for every `f`. So an opaque source reaches here as exactly
    // 1.0 and this branch is taken, rather than nearly taken.
    if a >= 1.0 {
        return Color::new(r, g, b, 1.0);
    }
    let inv = 1.0 / a;
    Color::new(r * inv, g * inv, b * inv, a)
}

impl Texture {
    /// Builds a texture from 8-bit non-premultiplied RGBA.
    ///
    /// Returns `None` if the buffer length does not match the dimensions.
    pub fn from_rgba8(width: u32, height: u32, pixels: &[u8]) -> Option<Self> {
        Self::from_rgba8_capped(width, height, pixels, DEFAULT_MAX_DIMENSION)
    }

    /// Builds a texture with an explicit resolution cap.
    pub fn from_rgba8_capped(
        width: u32,
        height: u32,
        pixels: &[u8],
        max_dimension: u32,
    ) -> Option<Self> {
        let texture = Self::from_rgba8_deferred(width, height, pixels, max_dimension)?;
        // Every level now, while a decoder thread is the one paying: a figure
        // from a file is drawn at whatever size the camera chooses, and the
        // frame that first shows it small must not be the one that builds the
        // chain.
        let _ = texture.level(texture.levels.len() - 1);
        Some(texture)
    }

    /// Builds a texture whose coarser levels are made when they are first
    /// wanted, rather than now.
    ///
    /// For pixels that will be **replaced before long**: a frame of a film, a
    /// frame of a live model. A mip chain is a third again of the base level
    /// and takes longer to build than the base level takes to copy, and a film
    /// drawn at its own size or larger never reads past level zero -- so every
    /// frame of it was paying for ten levels and using one, thirty times a
    /// second.
    ///
    /// **The picture is the same one.** Each level is the area average of the
    /// one above it, computed by the same function from the same bytes whenever
    /// it is computed, so a texture built this way samples bit for bit as one
    /// built by [`Texture::from_rgba8_capped`] does. A test holds it to that at
    /// every level. What differs is only *when* the work happens, which is why
    /// a figure read from a file does not use this: its first small draw would
    /// stall a frame.
    pub fn from_rgba8_deferred(
        width: u32,
        height: u32,
        pixels: &[u8],
        max_dimension: u32,
    ) -> Option<Self> {
        if pixels.len() != (width as usize) * (height as usize) * 4 {
            return None;
        }
        if width == 0 || height == 0 {
            return None;
        }
        Some(Self::over(
            Level { width, height, pixels: Arc::new(premultiply(pixels)) },
            max_dimension,
        ))
    }

    /// [`Texture::from_rgba8_deferred`] over pixels that are **opaque**,
    /// sharing them rather than copying them.
    ///
    /// For a film's pictures, which a decoder hands over as one shared buffer
    /// and which are opaque by construction: an opaque pixel premultiplies to
    /// itself, so the buffer already *is* level zero. Copying it anyway was the
    /// whole of what putting a picture in a texture cost -- for a 3840 x 2160
    /// film, 18 to 52 ms of the thread that draws, for every picture, which is
    /// longer than a picture of a thirty-a-second film lasts.
    ///
    /// The caller vouches for the opacity; it is checked in a debug build. A
    /// picture with any alpha below 255 must go through
    /// [`Texture::from_rgba8_deferred`], which premultiplies it. Above the cap,
    /// the picture is reduced as it would be there, into storage of its own.
    pub fn from_opaque_rgba8_shared(
        width: u32,
        height: u32,
        pixels: Arc<Vec<u8>>,
        max_dimension: u32,
    ) -> Option<Self> {
        if pixels.len() != (width as usize) * (height as usize) * 4 {
            return None;
        }
        if width == 0 || height == 0 {
            return None;
        }
        debug_assert!(
            pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255),
            "a picture said to be opaque is not"
        );
        Some(Self::over(Level { width, height, pixels }, max_dimension))
    }

    /// A deferred texture whose level zero is `base`, reduced to the cap if it
    /// is larger.
    fn over(mut base: Level, max_dimension: u32) -> Self {
        let (width, height) = (base.width, base.height);

        // TODO(P2): downsample during decoding rather than after. Right now a
        // 100-megapixel source is fully materialised (400 MB) before being
        // reduced; folding the reduction into row unfiltering would avoid that
        // peak entirely.
        let cap = max_dimension.max(1);
        if base.width > cap || base.height > cap {
            let (width, height) = fit_within(base.width, base.height, cap);
            base = resample(&base, width, height);
        }

        // How many levels there will be is a fact about the base level's size,
        // so the chain can be the right length before any of it exists.
        let mut count = 1usize;
        let (mut w, mut h) = (base.width, base.height);
        while w > 1 || h > 1 {
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            count += 1;
        }
        let mut levels = Vec::with_capacity(count);
        levels.push(std::sync::OnceLock::from(base));
        levels.resize_with(count, std::sync::OnceLock::new);

        let uid = TextureId::next();
        Self {
            uid,
            detail_age: 0,
            lineage: uid,
            levels,
            detail: None,
            shed: false,
            source_width: width,
            source_height: height,
        }
    }

    /// One level of the chain, building it -- and whatever lies between it and
    /// the finest level already built -- if nothing has asked for it yet.
    ///
    /// `index` past the end means the coarsest level, as it always has.
    fn level(&self, index: usize) -> &Level {
        let index = index.min(self.levels.len() - 1);
        self.levels[index].get_or_init(|| {
            // Level zero is set at construction and `shed_to` builds a level
            // before it promotes it, so this is never reached for index zero.
            let previous = self.level(index.saturating_sub(1));
            let (width, height) = ((previous.width / 2).max(1), (previous.height / 2).max(1));
            if previous.width == width * 2 && previous.height == height * 2 {
                halve(previous)
            } else {
                resample(previous, width, height)
            }
        })
    }

    /// The texture this one succeeds, or itself if it succeeds none.
    ///
    /// # Why identity is not enough
    ///
    /// [`Texture::uid`] says whether two textures are the same texture, and
    /// that is the right key for something that has uploaded one. What it
    /// cannot say is that a texture has been *replaced*: a film puts a new
    /// texture under one resource thirty times a second, each with an identity
    /// of its own, and a cache keyed on identity has no way to know the last
    /// twenty-nine are dead. The D3D11 backend kept every one of them until its
    /// byte budget pushed them out -- a second of film filled it -- and then
    /// reported, truthfully by its own count and falsely in fact, that the
    /// deck's figures did not fit.
    ///
    /// A lineage is the identity of the *first* texture in a run of
    /// replacements, handed down by [`TextureCache`](crate::TextureCache) when
    /// one texture takes another's place. Anything holding an upload for a
    /// lineage under a different [`Texture::uid`] is holding something nobody
    /// will ask for again.
    pub fn lineage(&self) -> TextureId {
        self.lineage
    }

    /// Records that this texture takes the place of `previous`.
    #[must_use]
    pub(crate) fn succeeding(mut self, previous: &Texture) -> Self {
        self.lineage = previous.lineage;
        self
    }

    /// The full-resolution level as straight 8-bit RGBA.
    ///
    /// Textures are stored premultiplied, because that is what compositing
    /// wants; PDF wants a colour plane and an alpha plane kept apart, so this
    /// undoes it. Reversing the multiply loses precision where alpha is small,
    /// which is invisible at eight bits and is why the operation is offered
    /// rather than the storage changed.
    ///
    /// Level zero is what was stored, which may already be smaller than the
    /// file if the resolution cap applied.
    pub fn base_rgba8(&self) -> (u32, u32, Vec<u8>) {
        let level = self.level(0);
        let mut out = Vec::with_capacity(level.pixels.len());
        for pixel in level.pixels.as_chunks::<4>().0 {
            let alpha = pixel[3];
            if alpha == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let unmultiply = |c: u8| {
                ((u32::from(c) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255) as u8
            };
            out.extend_from_slice(&[
                unmultiply(pixel[0]),
                unmultiply(pixel[1]),
                unmultiply(pixel[2]),
                alpha,
            ]);
        }
        (level.width, level.height, out)
    }

    /// What distinguishes this texture from every other one. See [`TextureId`].
    pub fn uid(&self) -> TextureId {
        self.uid
    }

    /// How many times the detail window has changed.
    ///
    /// Part of the key for anything that uploads a detail window elsewhere: the
    /// window changes in place, so [`Texture::uid`] alone does not distinguish
    /// one from the next.
    pub fn detail_age(&self) -> u32 {
        self.detail_age
    }

    /// The detail window's pixels as stored: **premultiplied** RGBA.
    ///
    /// `None` when there is no window, or when the one there is no finer than
    /// the mip level being drawn — which is the same test
    /// [`Texture::sample_color`] makes before preferring it, and has to be, or
    /// two renderers would disagree about which pixels to use.
    pub fn detail_premultiplied(&self, level: usize) -> Option<(u32, u32, &[u8])> {
        let detail = self.detail.as_ref()?;
        (detail.resolution > self.resolution_of(level)).then_some((
            detail.level.width,
            detail.level.height,
            detail.level.pixels.as_slice(),
        ))
    }

    /// One mip level exactly as it is stored: **premultiplied** RGBA.
    ///
    /// [`Texture::base_rgba8`] un-multiplies, because its caller wants pixels a
    /// file format can hold. This one deliberately does not, because its caller
    /// wants pixels a *filter* can interpolate — and interpolating
    /// un-premultiplied colour is wrong wherever alpha varies, which is the
    /// reason the storage is premultiplied in the first place.
    ///
    /// Added for the D3D11 backend, which uploads a level and lets the GPU do
    /// the bilinear tap. It has to be the same numbers this crate would have
    /// interpolated, or the two renderers disagree everywhere an image is soft.
    pub fn level_premultiplied(&self, level: usize) -> (u32, u32, &[u8]) {
        let level = self.level(level);
        (level.width, level.height, level.pixels.as_slice())
    }

    /// The dimensions the image was authored at, before any storage cap.
    ///
    /// Layout must use these: an image placed at `width: 5.8in` derives its
    /// height from the *authored* aspect ratio, which must not shift because
    /// storage happened to round differently.
    pub fn source_size(&self) -> (u32, u32) {
        (self.source_width, self.source_height)
    }

    /// The stored dimensions of level 0.
    pub fn size(&self) -> (u32, u32) {
        let level = self.level(0);
        (level.width, level.height)
    }

    /// How many mip levels the texture has.
    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Total bytes across every level that exists, and the detail window if
    /// there is one.
    ///
    /// "That exists" matters only for a texture built by
    /// [`Texture::from_rgba8_deferred`], whose coarser levels are not there
    /// until something samples them; for every other texture it is the whole
    /// chain.
    pub fn memory_usage(&self) -> usize {
        self.levels.iter().filter_map(|l| l.get()).map(|l| l.pixels.len()).sum::<usize>()
            + self.detail.as_ref().map_or(0, |d| d.level.pixels.len())
    }

    /// Chooses a mip level for a given destination-to-source scale.
    ///
    /// `scale` is destination pixels per source pixel: below 1 the image is
    /// being shrunk and a smaller level is appropriate.
    fn level_for_scale(&self, scale: f64) -> usize {
        if !scale.is_finite() || scale >= 1.0 {
            return 0;
        }
        // Each level halves, so the level is -log2(scale).
        let level = (-scale.log2()).floor().max(0.0);
        (level as usize).min(self.levels.len() - 1)
    }

    /// Samples with bilinear filtering at normalised coordinates.
    ///
    /// Returns **premultiplied** RGBA, matching the storage.
    fn sample(&self, level: usize, u: f64, v: f64) -> [f32; 4] {
        sample_level(self.level(level), u, v)
    }

    /// Samples and converts to a non-premultiplied [`Color`].
    ///
    /// Reads the detail window instead where there is one covering this point
    /// and it is finer than the level asked for — which is the whole mechanism
    /// by which zooming past the stored resolution shows real pixels rather
    /// than magnified ones. Everything above this call is unchanged by it: the
    /// rasterizer asks for a colour at a point and gets the best one available.
    pub fn sample_color(&self, level: usize, u: f64, v: f64) -> Color {
        if let Some(detail) = &self.detail
            && u >= detail.u0
            && u < detail.u1
            && v >= detail.v0
            && v < detail.v1
            && detail.resolution > self.resolution_of(level)
        {
            let [r, g, b, a] = sample_level(
                &detail.level,
                (u - detail.u0) / (detail.u1 - detail.u0),
                (v - detail.v0) / (detail.v1 - detail.v0),
            );
            return if a <= 0.0 { Color::TRANSPARENT } else { unpremultiply(r, g, b, a) };
        }
        let [r, g, b, a] = self.sample(level, u, v);
        if a <= 0.0 {
            return Color::TRANSPARENT;
        }
        unpremultiply(r, g, b, a)
    }

    /// Samples as [`Texture::sample_color`] does, crisply where the image is
    /// magnified.
    ///
    /// `fu` and `fv` are how far one device pixel reaches across the image,
    /// in normalised coordinates: the footprint of a pixel, `|∂u/∂x| + |∂u/∂y|`
    /// and the same for `v`, which is what a GPU's `fwidth` measures. Where a
    /// pixel covers less than a texel of the grid actually sampled -- the mip
    /// level, or the detail window when that is the one used -- the texel is
    /// drawn as a square of its own colour, its edge one device pixel wide
    /// ([`sharpen`]); where it covers a texel or more, this is exactly
    /// [`Texture::sample_color`].
    pub fn sample_color_crisp(&self, level: usize, u: f64, v: f64, fu: f64, fv: f64) -> Color {
        let (grid, gu, gv, gfu, gfv) = match &self.detail {
            Some(detail)
                if u >= detail.u0
                    && u < detail.u1
                    && v >= detail.v0
                    && v < detail.v1
                    && detail.resolution > self.resolution_of(level) =>
            {
                let (wu, wv) = (detail.u1 - detail.u0, detail.v1 - detail.v0);
                (&detail.level, (u - detail.u0) / wu, (v - detail.v0) / wv, fu / wu, fv / wv)
            }
            _ => (self.level(level), u, v, fu, fv),
        };
        let (w, h) = (f64::from(grid.width), f64::from(grid.height));
        let (zoom_u, zoom_v) = (1.0 / (gfu * w), 1.0 / (gfv * h));
        if !(zoom_u > 1.0 || zoom_v > 1.0) {
            return self.sample_color(level, u, v);
        }
        let [r, g, b, a] = sample_level(grid, sharpen(gu, zoom_u, w), sharpen(gv, zoom_v, h));
        if a <= 0.0 {
            return Color::TRANSPARENT;
        }
        unpremultiply(r, g, b, a)
    }

    /// The size of a mip level, in texels.
    fn level_size(&self, level: usize) -> (f64, f64) {
        let level = self.level(level);
        (f64::from(level.width), f64::from(level.height))
    }

    /// A row sampler, when one can stand in for [`Texture::sample_color`].
    ///
    /// `None` where a detail window is in play: that window is chosen per
    /// *point*, so a row cannot assume it is either inside or outside one, and
    /// the general path handles it.
    fn row_sampler(&self, level: usize, v: f64) -> Option<RowSampler<'_>> {
        self.detail.is_none().then(|| RowSampler::new(self.level(level), v))
    }

    /// The unit rectangle the texture occupies in its own coordinate space.
    pub fn unit_rect(&self) -> Rect {
        Rect::from_corners(
            Point::ZERO,
            Point::new(
                Abs::pt(f64::from(self.source_width)),
                Abs::pt(f64::from(self.source_height)),
            ),
        )
    }

    /// A level's texels per source pixel.
    fn resolution_of(&self, level: usize) -> f64 {
        let level = self.level(level);
        f64::from(level.width) / f64::from(self.source_width.max(1))
    }

    /// Puts a higher-resolution window over part of the source.
    ///
    /// `region` is in source pixels — the same space [`Texture::unit_rect`] and
    /// an image node's crop are in. `width` by `height` is the resolution the
    /// window was decoded at, which is normally the size it will be drawn at
    /// rather than the region's full extent: there is no point holding four
    /// thousand source pixels to draw across two thousand device ones.
    ///
    /// Returns false, changing nothing, if the buffer does not match its
    /// dimensions or the region falls outside the image. A window that is not
    /// finer than the mip level under it is stored anyway and simply never
    /// preferred, so a caller need not do the comparison itself.
    pub fn set_detail(&mut self, region: Rect, width: u32, height: u32, rgba: &[u8]) -> bool {
        if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
            return false;
        }
        let (sw, sh) = (f64::from(self.source_width), f64::from(self.source_height));
        let (u0, v0) = (region.min.x.to_pt() / sw, region.min.y.to_pt() / sh);
        let (u1, v1) = (region.max.x.to_pt() / sw, region.max.y.to_pt() / sh);
        if !(u1 > u0 && v1 > v0) || u0 < 0.0 || v0 < 0.0 || u1 > 1.0 + 1e-9 || v1 > 1.0 + 1e-9 {
            return false;
        }
        self.detail_age = self.detail_age.wrapping_add(1);
        self.detail = Some(Detail {
            u0,
            v0,
            u1,
            v1,
            resolution: f64::from(width) / ((u1 - u0) * sw).max(f64::MIN_POSITIVE),
            level: Level { width, height, pixels: Arc::new(premultiply(rgba)) },
        });
        true
    }

    /// Drops levels finer than `cap` **on either axis**, keeping the coarse ones.
    ///
    /// Returns the bytes given back.
    ///
    /// Width alone was the test, which let a tall figure past it entirely: a
    /// 1000x4000 map is four megapixels and sheds nothing against a cap of
    /// 1024, so the budget that asked for the shed got nothing back and asked
    /// again. A cap is a statement about how much of a figure is worth keeping,
    /// and that is bounded by its larger side.
    ///
    /// # Why not simply forget the texture
    ///
    /// Because a figure that is not resident draws **nothing**, and a slide
    /// that draws nothing for the two seconds its figure takes to decode looks
    /// broken rather than busy. A mip chain costs a third of its base level in
    /// total, so keeping only the small end of it is nearly free: a 4096-pixel
    /// figure shed to 512 gives back 98% of its memory and still shows the
    /// presenter's audience what the figure *is*.
    ///
    /// The last level is never dropped, so a shed texture is always drawable.
    /// Any detail window goes with the fine levels; it was finer still.
    pub fn shed_to(&mut self, cap: u32) -> usize {
        let before = self.memory_usage();
        self.detail_age = self.detail_age.wrapping_add(1);
        self.detail = None;
        while self.levels.len() > 1 && {
            let finest = self.level(0);
            finest.width.max(finest.height) > cap.max(1)
        } {
            // Built before the level it is built *from* goes: a deferred
            // texture may not have it yet, and after the removal there would be
            // nothing left to make it out of.
            let _ = self.level(1);
            self.levels.remove(0);
            self.shed = true;
        }
        before - self.memory_usage()
    }

    /// Whether this texture has had its finest levels dropped.
    ///
    /// The signal to read the file again: everything else about a shed texture
    /// behaves exactly as a small one would, which is what keeps the drawing
    /// path from having to know about any of this.
    pub fn is_shed(&self) -> bool {
        self.shed
    }

    /// Drops the detail window, if there is one.
    ///
    /// What a camera pulling back does, and what a memory budget does to the
    /// figure nobody is looking at.
    pub fn clear_detail(&mut self) {
        self.detail_age = self.detail_age.wrapping_add(1);
        self.detail = None;
    }

    /// The region the detail window covers, in source pixels.
    pub fn detail_region(&self) -> Option<Rect> {
        let detail = self.detail.as_ref()?;
        let (sw, sh) = (f64::from(self.source_width), f64::from(self.source_height));
        Some(Rect::from_corners(
            Point::new(Abs::pt(detail.u0 * sw), Abs::pt(detail.v0 * sh)),
            Point::new(Abs::pt(detail.u1 * sw), Abs::pt(detail.v1 * sh)),
        ))
    }

    /// How much finer the detail window is than level zero, or 1 with none.
    ///
    /// The number a debug overlay wants: "you are looking at this figure at
    /// three times the resolution it is stored at".
    pub fn detail_factor(&self) -> f64 {
        self.detail.as_ref().map_or(1.0, |d| d.resolution / self.resolution_of(0))
    }

    /// Chooses a level appropriate for drawing under a transform.
    ///
    /// The transform maps *source pixels* to device pixels, so its scale factor
    /// is directly the ratio the level selection needs.
    ///
    /// # Which axis, when they disagree
    ///
    /// A wide crop squeezed into a square box is minified far more across than
    /// down: 4000x1000 into 400x400 is 0.1 one way and 0.4 the other. A single
    /// mip level cannot be right for both, and `scale_factor` — the geometric
    /// mean, sqrt(|det|) — split the difference and was wrong for both: level 2
    /// there magnifies the vertical axis from 250 rows to 400, which reads as
    /// softness in a figure whose file has the pixels.
    ///
    /// **The larger axis scale wins**, deliberately: the level is chosen for
    /// the axis that is minified least, so the sharper axis is served at its
    /// own resolution and the other is downsampled by the bilinear tap on the
    /// way. The alternative — the smaller scale, which is what a GPU without
    /// anisotropic filtering does — never aliases but blurs the axis that had
    /// detail to show, and this is a presentation system whose figures are read
    /// rather than flown past. The remedy for the aliasing that remains is a
    /// genuinely anisotropic tap, which is a separate piece of work.
    pub fn level_for_transform(&self, transform: Transform) -> usize {
        // Level 0 may already be a reduction of the source, so one level-0
        // texel covers several source pixels. Level selection works in texels,
        // not source pixels -- getting this ratio the wrong way round makes a
        // capped texture choose a level far too small and come out visibly soft.
        let texels_per_source_pixel =
            f64::from(self.level(0).width) / f64::from(self.source_width.max(1));
        // Column norms: (a, b) is where the source's x unit lands, (c, d) its
        // y unit. Shear and rotation are handled by construction, and for an
        // axis-aligned placement these are simply |a| and |d|.
        let sx = transform.a.hypot(transform.b);
        let sy = transform.c.hypot(transform.d);
        self.level_for_scale(sx.max(sy) / texels_per_source_pixel.max(f64::MIN_POSITIVE))
    }
}

/// Moves a sample point so that a magnified image draws as crisp squares.
///
/// `c` is a normalised coordinate across a grid of `n` texels, and `zoom` how
/// many device pixels one texel spans there. Where `zoom` is one or less the
/// point is returned as it is: the image is not magnified and the bilinear
/// filter is right. Where it is more, the point is pulled to the centre of its
/// texel except within half a device pixel of a texel edge, where it runs
/// across the edge linearly. Bilinear sampling at the moved point then gives
/// each texel its own flat colour with a one-pixel antialiased edge: crisp at
/// any magnification, with none of the uneven blocks plain nearest-neighbour
/// sampling draws at a zoom that is not a whole number. (The "sharp bilinear"
/// construction; the Direct3D renderer does the same in its pixel shader.)
///
/// Continuous in `zoom`: at exactly one the band is the whole texel and the
/// point does not move, so there is no step in the picture where an image
/// grows past its own size.
fn sharpen(c: f64, zoom: f64, n: f64) -> f64 {
    if zoom <= 1.0 || !zoom.is_finite() {
        return c;
    }
    // Texel `i` spans [i, i + 1], its centre at i + 1/2; edges are the whole numbers.
    let t = c * n;
    let edge = t.round();
    (edge + ((t - edge) * zoom).clamp(-0.5, 0.5)) / n
}

/// Bilinear sample of one level at normalised coordinates.
///
/// Returns **premultiplied** RGBA, matching the storage.
fn sample_level(level: &Level, u: f64, v: f64) -> [f32; 4] {
    // Texel centres sit at half-integer positions.
    let x = u * f64::from(level.width) - 0.5;
    let y = v * f64::from(level.height) - 0.5;
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0) as f32;
    let fy = (y - y0) as f32;
    let (x0, y0) = (x0 as i64, y0 as i64);

    let c00 = level.texel(x0, y0);
    let c10 = level.texel(x0 + 1, y0);
    let c01 = level.texel(x0, y0 + 1);
    let c11 = level.texel(x0 + 1, y0 + 1);

    let mut out = [0.0f32; 4];
    for i in 0..4 {
        let top = c00[i] + (c10[i] - c00[i]) * fx;
        let bottom = c01[i] + (c11[i] - c01[i]) * fx;
        out[i] = top + (bottom - top) * fy;
    }
    out
}

/// Multiplies colour channels by alpha.
fn premultiply(pixels: &[u8]) -> Vec<u8> {
    // Copied whole, and then only what is not opaque is touched: an opaque
    // pixel premultiplies to itself, every pixel of a film is opaque, and so
    // is nearly every pixel of a figure. Building the output four bytes at a
    // time cost 15 ms on a 3840 x 2160 film picture, on the thread that draws,
    // thirty times a second.
    let mut out = pixels.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a == 255 {
            continue;
        }
        // Rounded rather than truncated: truncation darkens every semi-
        // transparent pixel by up to one level per operation.
        let scale = |v: u8| (((u32::from(v) * a) + 127) / 255) as u8;
        p[0] = scale(p[0]);
        p[1] = scale(p[1]);
        p[2] = scale(p[2]);
    }
    out
}

/// The largest size with the same aspect ratio that fits within a square cap.
///
/// Rounded to the nearest pixel and floored at one, so a very wide, very short
/// image reduces rather than collapsing to nothing.
fn fit_within(width: u32, height: u32, cap: u32) -> (u32, u32) {
    let scale = f64::from(cap) / f64::from(width.max(height));
    let round = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (round(width).min(cap), round(height).min(cap))
}

/// How each destination pixel of one axis draws on the source.
///
/// Returns, per destination pixel, the first source index it touches and the
/// weight of each source pixel from there on. The weights are the *overlap* of
/// the destination pixel's footprint with each source pixel, normalised to sum
/// to one — which is what makes this an area average rather than a point
/// sample, and is the whole reason a reduction to an arbitrary size does not
/// alias.
fn axis_weights(source: u32, dest: u32) -> Vec<(usize, Vec<f32>)> {
    let ratio = f64::from(source) / f64::from(dest);
    (0..dest)
        .map(|i| {
            let start = f64::from(i) * ratio;
            let end = start + ratio;
            let first = start.floor() as usize;
            let last = ((end.ceil() as usize).max(first + 1)).min(source as usize);
            let weights = (first..last)
                .map(|sx| {
                    let lo = start.max(sx as f64);
                    let hi = end.min(sx as f64 + 1.0);
                    ((hi - lo).max(0.0) / ratio) as f32
                })
                .collect();
            (first, weights)
        })
        .collect()
}

/// Resamples one source row into a destination row of premultiplied floats.
fn resample_row(level: &Level, y: i64, weights: &[(usize, Vec<f32>)], out: &mut [f32]) {
    for (x, (first, ws)) in weights.iter().enumerate() {
        let mut sum = [0.0f32; 4];
        for (i, &w) in ws.iter().enumerate() {
            let texel = level.texel((first + i) as i64, y);
            for c in 0..4 {
                sum[c] += texel[c] * w;
            }
        }
        out[x * 4..x * 4 + 4].copy_from_slice(&sum);
    }
}

/// The size a picture could be to be made ready to draw in under half the time,
/// or `None` if it is already quick, or too small for it to matter.
///
/// Every smaller level is half the one above. A side that halves exactly takes
/// [`halve`]; an odd one takes [`resample`], which weighs every pixel and is
/// about ten times slower: 4095 x 4095 takes a second and 4096 x 4096 a tenth.
///
/// Both sides rounded up to a multiple of eight, and not merely to an even
/// number: 4002 is even and halves to 2001. Three exact halvings leave a
/// sixty-fourth of the pixels, where which way it goes no longer shows.
///
/// `None` as well above `max_dimension`, where a picture is reduced to an
/// arbitrary size first and no padding helps.
pub fn quicker_size(width: u32, height: u32, max_dimension: u32) -> Option<(u32, u32)> {
    /// Fewer pixels than this the slow way are a few hundredths of a second.
    const WORTH_SAYING: u64 = 1_500_000;

    if width == 0 || height == 0 || width.max(height) > max_dimension {
        return None;
    }
    let mut slowly = 0u64;
    let (mut w, mut h) = (width, height);
    while w > 1 && h > 1 {
        if w % 2 == 1 || h % 2 == 1 {
            slowly += u64::from(w) * u64::from(h);
        }
        (w, h) = (w / 2, h / 2);
    }
    let better = (width.next_multiple_of(8), height.next_multiple_of(8));
    (slowly >= WORTH_SAYING && better != (width, height) && better.0.max(better.1) <= max_dimension)
        .then_some(better)
}

/// A level of even width and height reduced to half each way: what
/// [`resample`] makes of it, bit for bit, in a fraction of the time.
///
/// # Why it exists
///
/// A film drawn at less than half its size -- a 4K film in a window under
/// 1920 pixels across, or on a 1080p projector -- is drawn from level one, and
/// every picture is a new texture whose level one has to be made. `resample`
/// is general: weights per pixel, a clamped lookup per texel, one thread.
/// Measured on the radon talk's morning film, it took 46 to 104 ms of the GPU
/// worker a picture, where a picture lasts 33.
///
/// # Why it is the same picture
///
/// At exactly half, every weight `resample` computes is 0.5 and every source
/// pixel is claimed by one destination pixel, so its arithmetic for a pixel is
/// the two horizontal pairs `a * 0.5 + b * 0.5`, then the same of the two
/// results, then `* 255`, rounded. This is those operations in that order on
/// the same `f32`s (a product by 0.5 is exact, so there is nothing for an
/// order to change but the sums, which are kept as they were). A test holds
/// the two to every byte. Rows are independent, so they are shared among the
/// cores when there are enough of them to be worth it.
fn halve(level: &Level) -> Level {
    let (width, height) = (level.width / 2, level.height / 2);
    let span = width as usize * 4;
    let source_span = level.width as usize * 4;
    let mut pixels = vec![0u8; span * height as usize];
    let rows = |first: usize, band: &mut [u8]| {
        for (n, out) in band.chunks_exact_mut(span).enumerate() {
            let y = first + n;
            let top = &level.pixels[2 * y * source_span..][..source_span];
            let bottom = &level.pixels[(2 * y + 1) * source_span..][..source_span];
            for (x, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                for (c, value) in pixel.iter_mut().enumerate() {
                    let at = 8 * x + c;
                    let upper = BYTE_TO_UNIT[top[at] as usize] * 0.5
                        + BYTE_TO_UNIT[top[at + 4] as usize] * 0.5;
                    let lower = BYTE_TO_UNIT[bottom[at] as usize] * 0.5
                        + BYTE_TO_UNIT[bottom[at + 4] as usize] * 0.5;
                    let v = upper * 0.5 + lower * 0.5;
                    *value = (v * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    };
    // A quarter of a megapixel out is about where a thread starts paying for
    // itself; a figure's small levels stay on the thread that asked.
    let threads = if span * (height as usize) < 1 << 20 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(8)
    };
    if threads == 1 {
        rows(0, &mut pixels);
    } else {
        let each = (height as usize).div_ceil(threads);
        std::thread::scope(|scope| {
            for (n, band) in pixels.chunks_mut(each * span).enumerate() {
                let rows = &rows;
                scope.spawn(move || rows(n * each, band));
            }
        });
    }
    Level { width, height, pixels: Arc::new(pixels) }
}

/// Reduces a level to an exact size by area averaging.
///
/// # Why not repeated halving
///
/// Halving is what a mip chain wants, and it is what the storage cap used to
/// do — but a cap enforced by halving overshoots badly. Thirty of the reference
/// figures are 4330 px wide against a 4096 px cap: six percent too large, and
/// one halving stored them at 2165, discarding half the resolution the file
/// held for the sake of a six percent excess. At 11.6 inches on a 4K display
/// that is visibly soft *before* the presenter has zoomed at all.
///
/// # Why it is done a row at a time
///
/// The obvious separable implementation resamples horizontally into a full
/// intermediate buffer and then vertically. For `Sponsors.png` that buffer is
/// 4096 x 7500 x 4 floats — 490 MB, worse than the problem it is solving.
///
/// Area weights *tile* the source: destination pixel `i` covers `[i·r,
/// (i+1)·r)` and no source row is claimed by two destination rows. So a source
/// row is needed for exactly one destination row, and the intermediate can be a
/// single row rather than an image. Peak extra memory is `2 · width · 4` floats.
fn resample(level: &Level, width: u32, height: u32) -> Level {
    let (width, height) = (width.max(1), height.max(1));
    if level.width == width && level.height == height {
        return level.clone();
    }
    let horizontal = axis_weights(level.width, width);
    let vertical = axis_weights(level.height, height);

    let span = width as usize * 4;
    let mut row = vec![0.0f32; span];
    let mut accumulated = vec![0.0f32; span];
    let mut pixels = Vec::with_capacity(span * height as usize);

    for (first, weights) in &vertical {
        accumulated.fill(0.0);
        for (i, &weight) in weights.iter().enumerate() {
            resample_row(level, (first + i) as i64, &horizontal, &mut row);
            for (a, r) in accumulated.iter_mut().zip(row.iter()) {
                *a += r * weight;
            }
        }
        pixels.extend(accumulated.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
    }
    Level { width, height, pixels: Arc::new(pixels) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image where every pixel is a distinct colour, so filtering errors
    /// show up rather than being masked by uniformity.
    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&[
                    (x * 255 / width.max(1)) as u8,
                    (y * 255 / height.max(1)) as u8,
                    128,
                    255,
                ]);
            }
        }
        pixels
    }

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        rgba.iter().copied().cycle().take((width * height * 4) as usize).collect()
    }

    #[test]
    fn a_texture_keeps_its_source_dimensions() {
        let t = Texture::from_rgba8(64, 32, &gradient(64, 32)).unwrap();
        assert_eq!(t.source_size(), (64, 32));
        assert_eq!(t.size(), (64, 32));
    }

    #[test]
    fn a_size_that_does_not_halve_is_told_one_that_does() {
        let quicker = |w, h| quicker_size(w, h, DEFAULT_MAX_DIMENSION);
        assert_eq!(quicker(4095, 4095), Some((4096, 4096)), "one pixel is enough");
        assert_eq!(quicker(4095, 4096), Some((4096, 4096)), "one side is enough to be slow");
        // Even, and slow all the same: it halves to 2001.
        assert_eq!(quicker(4002, 4002), Some((4008, 4008)));
        for (w, h) in [(4096, 4096), (4008, 4008), (3000, 2000), (1920, 1080)] {
            assert_eq!(quicker(w, h), None, "{w} x {h} is quick already");
        }
        assert_eq!(quicker(701, 701), None, "too small to matter");
        assert_eq!(quicker(5001, 5001), None, "reduced first, so padding is no help");
        assert_eq!(quicker(0, 5000), None);
        assert_eq!(quicker(u32::MAX, u32::MAX), None);
        // Whatever is suggested is never itself complained about.
        for side in 1200..=4096 {
            if let Some((w, h)) = quicker(side, side) {
                assert_eq!(quicker(w, h), None, "{side} was told {w}");
            }
        }
    }

    #[test]
    fn mip_levels_halve_down_to_one_pixel() {
        let t = Texture::from_rgba8(64, 64, &gradient(64, 64)).unwrap();
        // 64, 32, 16, 8, 4, 2, 1
        assert_eq!(t.level_count(), 7);
    }

    #[test]
    fn non_square_images_reduce_to_one_pixel_too() {
        // A 64x1 image must not loop forever on the height, nor stop early.
        let t = Texture::from_rgba8(64, 1, &gradient(64, 1)).unwrap();
        assert_eq!(t.level_count(), 7);
    }

    /// A cap enforced by halving overshoots: an image six percent too large
    /// came back at half the cap. ADR-0014 stage 1.
    #[test]
    fn the_cap_is_met_exactly_rather_than_overshot() {
        let (width, height) = (300u32, 200u32);
        let pixels = vec![200u8; (width * height * 4) as usize];
        let texture = Texture::from_rgba8_capped(width, height, &pixels, 256).expect("texture");
        assert_eq!(
            texture.size(),
            (256, 171),
            "a 300x200 image under a 256 cap should be 256 wide, not 150"
        );
        assert_eq!(texture.source_size(), (300, 200), "the authored size is unchanged");
    }

    /// The aspect ratio survives the reduction, which is what stops a figure
    /// from being drawn stretched.
    #[test]
    fn reduction_keeps_the_aspect_ratio() {
        let (width, height) = (4330u32, 3307u32);
        let pixels = vec![128u8; (width * height * 4) as usize];
        let texture = Texture::from_rgba8_capped(width, height, &pixels, 512).expect("texture");
        let (w, h) = texture.size();
        assert_eq!(w, 512);
        let authored = f64::from(width) / f64::from(height);
        let stored = f64::from(w) / f64::from(h);
        assert!((authored - stored).abs() < 0.005, "{authored} vs {stored}");
    }

    /// Area averaging must conserve the image: a flat field stays exactly that
    /// colour, edges and all. A naive weight normalisation darkens the border.
    #[test]
    fn reduction_conserves_a_flat_colour() {
        let (width, height) = (997u32, 613u32);
        let pixels: Vec<u8> = (0..width * height).flat_map(|_| [70u8, 140, 210, 255]).collect();
        let texture = Texture::from_rgba8_capped(width, height, &pixels, 400).expect("texture");
        for (u, v) in [(0.001, 0.001), (0.5, 0.5), (0.999, 0.999), (0.02, 0.97)] {
            let c = texture.sample_color(0, u, v);
            assert!((c.r - 70.0 / 255.0).abs() < 0.01, "red drifted at ({u}, {v}): {}", c.r);
            assert!((c.g - 140.0 / 255.0).abs() < 0.01, "green drifted at ({u}, {v}): {}", c.g);
            assert!((c.b - 210.0 / 255.0).abs() < 0.01, "blue drifted at ({u}, {v}): {}", c.b);
            assert!((c.a - 1.0).abs() < 0.01, "alpha drifted at ({u}, {v}): {}", c.a);
        }
    }

    /// The point of the change, stated as a measurement: a fine pattern
    /// survives a reduction that just clears the cap, where halving destroyed
    /// it. Contrast across a two-pixel stripe pattern is the thing being
    /// preserved.
    #[test]
    fn a_reduction_just_past_the_cap_keeps_the_detail() {
        let (width, height) = (520u32, 400u32);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..height {
            for x in 0..width {
                let v = if (x / 4) % 2 == 0 { 0u8 } else { 255 };
                pixels.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let texture = Texture::from_rgba8_capped(width, height, &pixels, 512).expect("texture");
        assert_eq!(texture.size().0, 512);
        let (w, _, rgba) = texture.base_rgba8();
        let row: Vec<u8> = (0..w).map(|x| rgba[(x as usize) * 4]).collect();
        let (low, high) = (*row.iter().min().expect("a row"), *row.iter().max().expect("a row"));
        assert!(
            u32::from(high) - u32::from(low) > 200,
            "a 4-pixel stripe pattern reduced by 1.6% should still be near full contrast, but spans {low}..{high}"
        );
    }

    #[test]
    fn the_resolution_cap_reduces_oversized_images() {
        // The Sponsors.png case in miniature: far more source pixels than can
        // ever be displayed.
        let t = Texture::from_rgba8_capped(256, 128, &gradient(256, 128), 64).unwrap();
        assert_eq!(t.size(), (64, 32), "should have halved twice");
        assert_eq!(t.source_size(), (256, 128), "authored size must survive the cap");
    }

    #[test]
    fn capping_bounds_memory() {
        let uncapped = Texture::from_rgba8_capped(512, 512, &solid(512, 512, [1, 2, 3, 4]), 4096);
        let capped = Texture::from_rgba8_capped(512, 512, &solid(512, 512, [1, 2, 3, 4]), 64);
        let big = uncapped.unwrap().memory_usage();
        let small = capped.unwrap().memory_usage();
        assert!(small * 8 < big, "cap saved too little: {small} vs {big}");
    }

    #[test]
    fn mips_cost_about_a_third_extra() {
        // The classic 1 + 1/4 + 1/16 + ... = 4/3 series. A wildly different
        // figure would mean levels are being built wrong.
        let t = Texture::from_rgba8(256, 256, &solid(256, 256, [9, 9, 9, 255])).unwrap();
        let base = 256 * 256 * 4;
        let ratio = t.memory_usage() as f64 / f64::from(base);
        assert!((ratio - 4.0 / 3.0).abs() < 0.02, "mip overhead was {ratio}");
    }

    #[test]
    fn downsampling_does_not_bleed_colour_from_transparent_pixels() {
        // The black-fringe bug this module premultiplies to avoid. Half the
        // image is opaque white; the other half is transparent BLACK, which is
        // what exporters typically write. Averaging without premultiplying
        // would darken the white to grey.
        let mut pixels = Vec::new();
        for _ in 0..2 {
            pixels.extend_from_slice(&[255, 255, 255, 255]);
            pixels.extend_from_slice(&[0, 0, 0, 0]);
        }
        let t = Texture::from_rgba8(2, 2, &pixels).unwrap();
        let reduced = t.sample_color(1, 0.5, 0.5);

        assert!(
            reduced.r > 0.99 && reduced.g > 0.99 && reduced.b > 0.99,
            "transparent black bled into the colour: {reduced:?}"
        );
        // Alpha still halves, which is correct: half the area is transparent.
        assert!((reduced.a - 0.5).abs() < 0.01, "alpha was {}", reduced.a);
    }

    #[test]
    fn sampling_a_solid_image_returns_that_colour() {
        let t = Texture::from_rgba8(16, 16, &solid(16, 16, [200, 100, 50, 255])).unwrap();
        let c = t.sample_color(0, 0.5, 0.5);
        assert!(c.approx_eq(Color::rgb(200, 100, 50), 2.0 / 255.0), "got {c:?}");
    }

    #[test]
    fn sampling_interpolates_between_texels() {
        // Two texels, black and white. The midpoint must be grey; nearest-
        // neighbour sampling would give one or the other.
        let pixels = [0u8, 0, 0, 255, 255, 255, 255, 255];
        let t = Texture::from_rgba8(2, 1, &pixels).unwrap();
        let mid = t.sample_color(0, 0.5, 0.5);
        assert!((mid.r - 0.5).abs() < 0.01, "expected grey, got {mid:?}");
    }

    #[test]
    fn sampling_outside_the_image_clamps_to_the_edge() {
        // Wrapping would make the left edge sample the right edge, which shows
        // as a bright seam on any image with different edges.
        let pixels = [255u8, 0, 0, 255, 0, 0, 255, 255];
        let t = Texture::from_rgba8(2, 1, &pixels).unwrap();
        let far_left = t.sample_color(0, -5.0, 0.5);
        assert!(far_left.approx_eq(Color::RED, 0.02), "got {far_left:?}");
        let far_right = t.sample_color(0, 5.0, 0.5);
        assert!(far_right.approx_eq(Color::BLUE, 0.02), "got {far_right:?}");
    }

    #[test]
    fn level_selection_follows_the_scale() {
        let t = Texture::from_rgba8(64, 64, &gradient(64, 64)).unwrap();
        assert_eq!(t.level_for_scale(2.0), 0, "magnifying uses full resolution");
        assert_eq!(t.level_for_scale(1.0), 0);
        assert_eq!(t.level_for_scale(0.5), 1);
        assert_eq!(t.level_for_scale(0.25), 2);
        assert_eq!(t.level_for_scale(0.125), 3);
    }

    #[test]
    fn level_selection_is_bounded_for_absurd_scales() {
        let t = Texture::from_rgba8(16, 16, &gradient(16, 16)).unwrap();
        assert_eq!(t.level_for_scale(1e-30), t.level_count() - 1);
        assert_eq!(t.level_for_scale(f64::NAN), 0);
        assert_eq!(t.level_for_scale(0.0), t.level_count() - 1);
    }

    #[test]
    fn level_selection_accounts_for_a_capped_base() {
        // A capped texture's level 0 is already reduced, so it must not choose
        // a level as though it were still full resolution -- that would sample
        // too small a mip and come out visibly soft.
        let capped = Texture::from_rgba8_capped(256, 256, &gradient(256, 256), 64).unwrap();
        // Drawing at source scale 1.0 means level 0 of the *capped* texture.
        assert_eq!(capped.level_for_transform(Transform::IDENTITY), 0);
        // Drawing at 4x magnification still cannot do better than level 0.
        assert_eq!(capped.level_for_transform(Transform::uniform_scale(4.0)), 0);
        // Shrinking by 8 relative to source is a factor of 2 below the cap.
        assert_eq!(capped.level_for_transform(Transform::uniform_scale(0.125)), 1);
    }

    #[test]
    fn an_anisotropic_placement_takes_the_level_of_the_sharper_axis() {
        // A 4000x1000 crop dropped into a 400x400 box: 0.1 across and 0.4 down.
        // `Transform::scale_factor` is sqrt(|det|), the geometric mean, which
        // is 0.2 -- level 2, magnifying the vertical axis from 250 rows to 400
        // in a figure whose file has the pixels. The larger axis scale gives
        // level 1, which serves the sharper axis at its own resolution.
        let t = Texture::from_rgba8(4000, 1000, &solid(4000, 1000, [7, 7, 7, 255])).unwrap();
        let squeezed = Transform::scale(0.1, 0.4);
        assert_eq!(t.level_for_scale(0.2), 2, "the geometric mean is what this replaces");
        assert_eq!(t.level_for_transform(squeezed), 1);

        // The other way round is the same decision seen from the other side.
        assert_eq!(t.level_for_transform(Transform::scale(0.4, 0.1)), 1);

        // Rotation must not change it: the column norms of a rotated scale are
        // the scales, which is why this reads them rather than the components.
        let turned = Transform::rotate(stage_core::Angle::deg(90.0)).pre_concat(squeezed);
        assert_eq!(t.level_for_transform(turned), 1);

        // And an isotropic placement is exactly what it always was.
        assert_eq!(t.level_for_transform(Transform::uniform_scale(0.25)), t.level_for_scale(0.25));
    }

    #[test]
    fn shedding_bounds_the_taller_axis_too() {
        // Width alone was the test, so a 1000x4000 map -- four megapixels --
        // shed nothing against a cap of 1024 and the budget that asked got
        // nothing back.
        let mut tall = Texture::from_rgba8(256, 1024, &solid(256, 1024, [3, 3, 3, 255])).unwrap();
        let before = tall.memory_usage();
        let freed = tall.shed_to(256);
        assert!(freed > 0, "a tall figure shed nothing at all");
        assert!(tall.is_shed());
        assert!(tall.size().1 <= 256, "the taller axis is still over the cap: {:?}", tall.size());
        assert!(tall.memory_usage() < before / 4);

        // A figure already inside the cap on both axes is left alone.
        let mut small = Texture::from_rgba8(64, 64, &solid(64, 64, [3, 3, 3, 255])).unwrap();
        assert_eq!(small.shed_to(256), 0);
        assert!(!small.is_shed());
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert_eq!(Texture::from_rgba8(4, 4, &[0; 10]), None);
        assert_eq!(Texture::from_rgba8(0, 4, &[]), None);
        assert_eq!(Texture::from_rgba8(4, 0, &[]), None);
    }

    #[test]
    fn premultiplication_rounds_rather_than_truncating() {
        // Truncating darkens every semi-transparent pixel by up to one level,
        // which compounds across mip levels.
        let out = premultiply(&[255, 255, 255, 128]);
        assert_eq!(out, vec![128, 128, 128, 128]);
        // Fully opaque and fully transparent must both be exact.
        assert_eq!(premultiply(&[200, 100, 50, 255]), vec![200, 100, 50, 255]);
        assert_eq!(premultiply(&[200, 100, 50, 0]), vec![0, 0, 0, 0]);
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

impl crate::Canvas {
    /// Draws a texture, mapping its source-pixel space through `transform`.
    ///
    /// Coverage comes from rasterizing the image's quad through the shared
    /// [`scan_contours`](crate::raster::scan_contours) path, so an image edge is
    /// antialiased by exactly the same code as any other shape — and a rotated
    /// image gets soft edges rather than a staircase, for free.
    ///
    /// Colour comes from bilinear sampling of a mip level chosen from the
    /// transform's scale, so shrinking a large image averages source pixels
    /// instead of point-sampling one of them and aliasing.
    pub fn draw_image(
        &mut self,
        texture: &Texture,
        transform: Transform,
        opacity: f32,
        clip: Option<&crate::Clip>,
    ) {
        self.draw_image_region(texture, texture.unit_rect(), transform, opacity, clip);
    }

    /// Draws part of a texture.
    ///
    /// `source` is a rectangle in **source pixels**; `transform` maps that same
    /// source-pixel space to device pixels. Cropping therefore needs no special
    /// handling in sampling — restricting the quad restricts which texels the
    /// inverse transform can reach.
    pub fn draw_image_region(
        &mut self,
        texture: &Texture,
        source: Rect,
        transform: Transform,
        opacity: f32,
        clip: Option<&crate::Clip>,
    ) {
        // `is_nan` spelled out rather than folded into a negated comparison,
        // which clippy objects to and is right to. A NaN opacity multiplies
        // into every pixel the image covers and stays there, through the layer
        // composite and into the quantiser, surfacing as a wrong colour a long
        // way from whatever produced it — and `opacity <= 0.0` is *false* for
        // NaN, so the obvious guard lets it straight through. The scene cannot
        // currently produce one (`Scene::set_opacity` clamps, and `f32::clamp`
        // turns a NaN into zero), but that is an argument about today's callers
        // rather than about this function.
        if opacity <= 0.0 || opacity.is_nan() || source.is_empty() {
            return;
        }
        // A degenerate transform collapses the image to nothing, and its
        // inverse does not exist -- there is no sensible pixel to sample.
        let Some(inverse) = transform.invert() else { return };

        let (source_w, source_h) = texture.source_size();
        // Reciprocals, because the mapping to texture coordinates happens once
        // per pixel and a division is twenty-odd cycles against a multiply's
        // four. Two million pixels make that the difference between a frame and
        // a fifth of one.
        let (inv_source_w, inv_source_h) =
            (1.0 / f64::from(source_w.max(1)), 1.0 / f64::from(source_h.max(1)));
        // Device to texture is affine, so stepping one pixel along a row moves
        // the sample point by a constant. Six multiplies and two adds a pixel
        // become two adds — and the constant is the same for every row, so it
        // is computed once for the whole image rather than once per row.
        let du = inverse.a * inv_source_w;
        let dv = inverse.b * inv_source_h;
        let level = texture.level_for_transform(transform);
        // How far one device pixel reaches across the image, in normalised
        // coordinates: for `u` and for `v`, its change along a row plus its
        // change down a column, which is what a GPU's `fwidth` measures.
        // Constant over an affine draw.
        let (fu, fv) = (
            (inverse.a.abs() + inverse.c.abs()) * inv_source_w,
            (inverse.b.abs() + inverse.d.abs()) * inv_source_h,
        );
        // Device pixels to a texel of the level, and whether either is more
        // than one, so the image is drawn crisp (`sharpen`). Not where it is
        // shrunk or drawn at its own size: those draw exactly as they always
        // have. A detail window is finer than the level, so it can be
        // magnified where the level is not; `sample_color_crisp` decides.
        let (level_w, level_h) = texture.level_size(level);
        let (zoom_u, zoom_v) = (1.0 / (fu * level_w), 1.0 / (fv * level_h));
        let crisp = zoom_u > 1.0 || zoom_v > 1.0 || texture.detail.is_some();

        let quad = stage_core::Path::rect(source);
        let contours = quad.flatten(transform, self.tolerance());

        let region = match clip {
            Some(c) => self.bounds().intersect(c.bounds()),
            None => self.bounds(),
        };
        let mask = clip.and_then(crate::Clip::mask);
        let width = self.width() as usize;
        let height = self.height();
        let y_origin = self.y_origin();
        let row_of = move |y: u32| {
            let local = y.checked_sub(y_origin)?;
            (local < height).then(|| (local as usize) * width)
        };

        // The pixel buffer is borrowed once, up front, so the closure can
        // composite in place. Collecting pending writes into a Vec first --
        // which an earlier version did, to dodge a borrow conflict -- allocated
        // ~40 MB for a full-screen image and walked the results twice.
        let pixels = self.pixels_mut();

        crate::raster::scan_contours(
            &contours,
            stage_core::FillRule::NonZero,
            true,
            width,
            // Absolute row limit, as in `fill_contours`.
            y_origin + height,
            region,
            |y, x_offset, coverage| {
                let Some(row) = row_of(y) else { return };
                // Where the row starts, mapped once.
                let origin =
                    Point::new(Abs::pt(x_offset as f64 + 0.5), Abs::pt(f64::from(y) + 0.5));
                let local = inverse.apply(origin);
                let mut u = local.x.to_pt() * inv_source_w;
                let mut v = local.y.to_pt() * inv_source_h;

                // Along a row the sample point moves by `(du, dv)`. A zero
                // `dv` means the image is axis-aligned, so every pixel in this
                // row shares its `v` — and the vertical half of every bilinear
                // tap in the row is the same work done once. See `RowSampler`.
                // Magnified, the row is sampled at its sharpened `v`, which is
                // as constant along the row as `v` is.
                let row_v = if crisp { sharpen(v, zoom_v, level_h) } else { v };
                let sampler = (dv == 0.0).then(|| texture.row_sampler(level, row_v)).flatten();

                for (i, &raw) in coverage.iter().enumerate() {
                    // Advanced for every pixel, covered or not: skipping the
                    // step on an uncovered one would put the rest of the row
                    // out of register with the image.
                    let (pu, pv) = (u, v);
                    u += du;
                    v += dv;
                    if raw <= 0.0 {
                        continue;
                    }
                    let x = x_offset + i;
                    let mut cov = raw.min(1.0) * opacity;
                    if let Some(mask) = mask {
                        cov *= mask.coverage_at(x as u32, y);
                    }
                    if cov <= 0.0 {
                        continue;
                    }
                    let colour = match &sampler {
                        Some(row) => {
                            let at = if crisp { sharpen(pu, zoom_u, level_w) } else { pu };
                            let [r, g, b, a] = row.at(at);
                            if a <= 0.0 {
                                continue;
                            }
                            unpremultiply(r, g, b, a)
                        }
                        None if crisp => texture.sample_color_crisp(level, pu, pv, fu, fv),
                        None => texture.sample_color(level, pu, pv),
                    };
                    if colour.a <= 0.0 {
                        continue;
                    }
                    let index = row + x;
                    pixels[index] = colour.fade(cov).over(pixels[index]);
                }
            },
        );
    }
}

#[cfg(test)]
mod row_sampler_tests {
    use super::*;

    /// A texture with structure in both directions and varying alpha.
    fn varied(w: u32, h: u32) -> Texture {
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                pixels.extend_from_slice(&[
                    (x * 7 % 256) as u8,
                    (y * 11 % 256) as u8,
                    ((x + y) * 13 % 256) as u8,
                    // Opaque, translucent and clear all appear.
                    ((x * y) % 256) as u8,
                ]);
            }
        }
        Texture::from_rgba8(w, h, &pixels).expect("a texture")
    }

    /// The row sampler and the general sampler agree, **bit for bit**.
    ///
    /// They are two implementations of one thing, and only one of them runs for
    /// any given image: an axis-aligned figure takes the row path, a rotated
    /// one takes the general path. If they diverged, rotated figures would be
    /// right and every other figure subtly wrong — which no reference image
    /// would catch, because the references were regenerated from whichever path
    /// was live when they were written.
    ///
    /// Equality rather than a tolerance, on purpose. The row sampler exists to
    /// do the same arithmetic in the same order with the vertical half hoisted,
    /// so anything but exact agreement is a defect rather than rounding.
    #[test]
    fn the_row_sampler_agrees_with_the_general_one_bit_for_bit() {
        let texture = varied(37, 23);
        let mut compared = 0;

        // Off-grid on purpose: whole-texel coordinates would exercise neither
        // interpolation weight.
        for step in 0..97 {
            let v = f64::from(step) / 96.0 * 1.2 - 0.1; // outside 0..1 at both ends
            let row = texture.row_sampler(0, v).expect("no detail window");
            for tick in 0..131 {
                let u = f64::from(tick) / 130.0 * 1.2 - 0.1;
                let fast = row.at(u);
                let general = texture.sample(0, u, v);
                assert_eq!(
                    fast, general,
                    "u={u}, v={v}: the row sampler and the general sampler diverged",
                );
                compared += 1;
            }
        }
        assert_eq!(compared, 97 * 131, "the loops must actually have run");
    }

    /// And agreement survives the un-premultiply, which is where alpha matters.
    #[test]
    fn both_paths_produce_the_same_colour() {
        let texture = varied(16, 16);
        for step in 0..29 {
            let v = f64::from(step) / 28.0;
            let row = texture.row_sampler(0, v).expect("no detail window");
            for tick in 0..31 {
                let u = f64::from(tick) / 30.0;
                let [r, g, b, a] = row.at(u);
                let fast = if a <= 0.0 { Color::TRANSPARENT } else { unpremultiply(r, g, b, a) };
                assert_eq!(fast, texture.sample_color(0, u, v), "u={u}, v={v}");
            }
        }
    }

    /// A texture with a detail window declines the fast path.
    ///
    /// The window is chosen per *point*, so a row cannot assume it is either
    /// inside or outside one. Taking the fast path there would silently ignore
    /// the sharpened pixels a viewer zoomed in to see.
    #[test]
    fn a_detail_window_falls_back_to_the_general_sampler() {
        let mut texture = varied(32, 32);
        assert!(texture.row_sampler(0, 0.5).is_some(), "no window yet");

        let region = Rect::from_corners(
            Point::new(Abs::pt(4.0), Abs::pt(4.0)),
            Point::new(Abs::pt(12.0), Abs::pt(12.0)),
        );
        assert!(texture.set_detail(region, 16, 16, &[200; 16 * 16 * 4]), "the window is accepted");
        assert!(texture.row_sampler(0, 0.5).is_none(), "a window must decline the fast path");
    }
}

#[cfg(test)]
mod draw_tests {
    use super::*;
    use crate::{Canvas, Clip};
    use stage_core::{Angle, Size};

    fn checker(size: u32) -> Texture {
        let mut pixels = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let on = (x / 4 + y / 4) % 2 == 0;
                let v = if on { 255 } else { 0 };
                pixels.extend_from_slice(&[v, v, v, 255]);
            }
        }
        Texture::from_rgba8(size, size, &pixels).unwrap()
    }

    fn solid_texture(size: u32, rgba: [u8; 4]) -> Texture {
        let pixels: Vec<u8> =
            rgba.iter().copied().cycle().take((size * size * 4) as usize).collect();
        Texture::from_rgba8(size, size, &pixels).unwrap()
    }

    #[test]
    fn an_image_lands_where_the_transform_puts_it() {
        let texture = solid_texture(10, [255, 0, 0, 255]);
        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        canvas.draw_image(&texture, Transform::translate(Abs::pt(10.0), Abs::pt(10.0)), 1.0, None);
        assert_eq!(canvas.pixel(15, 15), Color::RED);
        assert_eq!(canvas.pixel(5, 5), Color::BLACK);
        assert_eq!(canvas.pixel(25, 25), Color::BLACK);
    }

    #[test]
    fn scaling_stretches_the_image() {
        let texture = solid_texture(10, [255, 255, 255, 255]);
        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        canvas.draw_image(&texture, Transform::uniform_scale(3.0), 1.0, None);
        assert_eq!(canvas.pixel(25, 25), Color::WHITE);
        assert_eq!(canvas.pixel(35, 35), Color::BLACK);
    }

    #[test]
    fn covered_area_matches_the_destination_rectangle() {
        let texture = solid_texture(10, [255, 255, 255, 255]);
        let mut canvas = Canvas::new(40, 40);
        canvas.draw_image(&texture, Transform::uniform_scale(2.0), 1.0, None);
        let covered: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        assert!((covered - 400.0).abs() < 1.0, "covered {covered}, expected 400");
    }

    #[test]
    fn a_rotated_image_has_antialiased_edges() {
        // Edges come from the shared scanline path, so rotation must produce
        // soft edges rather than a staircase.
        let texture = solid_texture(20, [255, 255, 255, 255]);
        let mut canvas = Canvas::new(60, 60);
        let t = Transform::translate(Abs::pt(30.0), Abs::pt(30.0))
            .pre_concat(Transform::rotate(Angle::deg(30.0)))
            .pre_concat(Transform::translate(Abs::pt(-10.0), Abs::pt(-10.0)));
        canvas.draw_image(&texture, t, 1.0, None);

        let soft = canvas.pixels().iter().filter(|c| c.a > 0.05 && c.a < 0.95).count();
        assert!(soft > 20, "only {soft} antialiased edge pixels");
        // Area is preserved under rotation.
        let covered: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        assert!((covered - 400.0).abs() < 5.0, "covered {covered}");
    }

    #[test]
    fn opacity_fades_the_image() {
        let texture = solid_texture(20, [255, 255, 255, 255]);
        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        canvas.draw_image(&texture, Transform::IDENTITY, 0.5, None);
        assert!(canvas.pixel(10, 10).approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), 1e-3));
    }

    #[test]
    fn transparent_pixels_let_the_backdrop_through() {
        let texture = solid_texture(20, [255, 0, 0, 0]);
        let mut canvas = Canvas::filled(20, 20, Color::WHITE);
        canvas.draw_image(&texture, Transform::IDENTITY, 1.0, None);
        assert_eq!(canvas.pixel(10, 10), Color::WHITE);
    }

    #[test]
    fn clips_apply_to_images() {
        let texture = solid_texture(40, [255, 255, 255, 255]);
        let mut canvas = Canvas::filled(40, 40, Color::BLACK);
        let clip = Clip::rect(Rect::from_origin_size(
            Point::ZERO,
            Size::new(Abs::pt(20.0), Abs::pt(40.0)),
        ));
        canvas.draw_image(&texture, Transform::IDENTITY, 1.0, Some(&clip));
        assert_eq!(canvas.pixel(10, 20), Color::WHITE);
        assert_eq!(canvas.pixel(30, 20), Color::BLACK);
    }

    #[test]
    fn shrinking_uses_a_mip_level_instead_of_aliasing() {
        // A fine checkerboard shrunk hard should average towards mid-grey.
        // Point-sampling would land on one phase and produce near-black or
        // near-white, plus shimmer under any camera movement.
        let texture = checker(64);
        let mut canvas = Canvas::new(8, 8);
        canvas.draw_image(&texture, Transform::uniform_scale(8.0 / 64.0), 1.0, None);
        let centre = canvas.pixel(4, 4);
        assert!(
            centre.r > 0.25 && centre.r < 0.75,
            "expected averaged grey, got {centre:?} -- looks like point sampling"
        );
    }

    /// Two texels, red then blue, as an image one row tall.
    fn red_blue() -> Texture {
        Texture::from_rgba8(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).unwrap()
    }

    /// The pixels of one row that are neither nearly red nor nearly blue: the
    /// width of the boundary between them.
    fn blend_band(canvas: &Canvas, y: u32, width: u32) -> usize {
        (0..width)
            .filter(|&x| {
                let c = canvas.pixel(x, y);
                !(c.approx_eq(Color::RED, 0.02) || c.approx_eq(Color::BLUE, 0.02))
            })
            .count()
    }

    #[test]
    fn a_magnified_image_keeps_its_texels_square_and_crisp() {
        // Two texels drawn sixteen pixels wide: each pixel of the image is
        // eight device pixels, and the edge between them is at most one device
        // pixel of blend. Bilinear filtering spread it over eight, a purple
        // ramp across the middle of the picture -- the blur the user saw.
        let mut canvas = Canvas::filled(16, 8, Color::BLACK);
        canvas.draw_image(&red_blue(), Transform::scale(8.0, 8.0), 1.0, None);
        assert!(blend_band(&canvas, 4, 16) <= 1, "{} blended pixels", blend_band(&canvas, 4, 16));
        assert!(canvas.pixel(2, 4).approx_eq(Color::RED, 1e-3), "{:?}", canvas.pixel(2, 4));
        assert!(canvas.pixel(13, 4).approx_eq(Color::BLUE, 1e-3), "{:?}", canvas.pixel(13, 4));
        // Not a whole-number zoom either: the edge stays one pixel wide.
        let mut canvas = Canvas::filled(16, 8, Color::BLACK);
        canvas.draw_image(&red_blue(), Transform::scale(5.3, 5.3), 1.0, None);
        assert!(
            blend_band(&canvas, 2, 10) <= 1,
            "{} blended pixels at 5.3x",
            blend_band(&canvas, 2, 10)
        );
        // And turned, on a clear canvas so that only the image is counted: the
        // sampler is the general one there, and is crisp too.
        let mut canvas = Canvas::new(32, 32);
        let turned = Transform::translate(Abs::pt(16.0), Abs::pt(4.0))
            .pre_concat(Transform::rotate(Angle::deg(90.0)))
            .pre_concat(Transform::scale(12.0, 12.0));
        canvas.draw_image(&red_blue(), turned, 1.0, None);
        let column: Vec<Color> =
            (0..32).map(|y| canvas.pixel(10, y)).filter(|c| c.a > 0.5).collect();
        let is = |want: Color| column.iter().filter(|c| c.approx_eq(want, 0.02)).count();
        assert!(
            is(Color::RED) > 8 && is(Color::BLUE) > 8,
            "the column misses the image: {column:?}"
        );
        let blended = column.len() - is(Color::RED) - is(Color::BLUE);
        assert!(blended <= 1, "{blended} blended pixels down the turned image");
    }

    #[test]
    fn an_image_at_its_own_size_or_smaller_draws_exactly_as_before() {
        // The crisp path is for magnification alone. At one texel to a pixel,
        // and shrunk, the draw must be the bilinear sampler's: every committed
        // reference image depends on it. (To within the rounding of stepping
        // along a row against computing each point afresh; sharpening would
        // move a sample by up to half a texel, and miss by far more.)
        let texture = checker(16);
        for scale in [1.0, 0.75, 0.5] {
            let mut drawn = Canvas::filled(20, 20, Color::BLACK);
            drawn.draw_image(&texture, Transform::uniform_scale(scale), 1.0, None);
            let level = texture.level_for_transform(Transform::uniform_scale(scale));
            for y in 0..20u32 {
                for x in 0..20u32 {
                    let (u, v) =
                        ((f64::from(x) + 0.5) / scale / 16.0, (f64::from(y) + 0.5) / scale / 16.0);
                    if u >= 1.0 || v >= 1.0 {
                        continue;
                    }
                    let want = texture.sample_color(level, u, v).over(Color::BLACK);
                    let got = drawn.pixel(x, y);
                    assert!(
                        got.approx_eq(want, 1e-5),
                        "at ({x}, {y}), scale {scale}: {got:?}, not {want:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn sharpening_leaves_an_unmagnified_point_alone() {
        for c in [0.0, 0.13, 0.5, 0.99] {
            assert_eq!(sharpen(c, 1.0, 16.0), c);
            assert_eq!(sharpen(c, 0.4, 16.0), c);
        }
        // Magnified eight times, so half a device pixel is a sixteenth of a
        // texel. Further than that from an edge, a point is its texel's centre;
        // a quarter of a pixel from the edge, it is half way to the edge; on
        // the edge, it stays there.
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(sharpen(0.3 / 2.0, 8.0, 2.0), 0.5 / 2.0));
        assert!(near(sharpen((1.0 - 1.0 / 16.0) / 2.0, 8.0, 2.0), 0.5 / 2.0));
        assert!(near(sharpen((1.0 - 1.0 / 32.0) / 2.0, 8.0, 2.0), 0.75 / 2.0));
        assert!(near(sharpen(0.5, 8.0, 2.0), 0.5));
    }

    #[test]
    fn a_degenerate_transform_draws_nothing_rather_than_dividing_by_zero() {
        let texture = solid_texture(10, [255, 255, 255, 255]);
        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        canvas.draw_image(&texture, Transform::scale(0.0, 1.0), 1.0, None);
        assert!(canvas.pixels().iter().all(|c| *c == Color::BLACK));
    }

    #[test]
    fn geometry_off_canvas_is_skipped_safely() {
        let texture = solid_texture(10, [255, 255, 255, 255]);
        let mut canvas = Canvas::filled(20, 20, Color::BLACK);
        canvas.draw_image(&texture, Transform::translate(Abs::pt(-500.0), Abs::ZERO), 1.0, None);
        assert!(canvas.pixels().iter().all(|c| *c == Color::BLACK));
    }

    #[test]
    fn drawing_is_deterministic() {
        let texture = checker(32);
        let render = || {
            let mut c = Canvas::new(40, 40);
            c.draw_image(&texture, Transform::rotate(Angle::deg(17.0)), 1.0, None);
            c
        };
        assert_eq!(render(), render());
    }

    /// Pixels with something different in every one, so that a level built
    /// from the wrong bytes cannot agree by accident.
    fn noise(width: u32, height: u32) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| {
                let v = i.wrapping_mul(2_654_435_761);
                [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, 128 + (v as u8 >> 1)]
            })
            .collect()
    }

    #[test]
    fn a_deferred_texture_builds_no_level_it_is_not_asked_for() {
        // What a frame of a film costs. Drawn at its own size it is sampled at
        // level zero and replaced a thirtieth of a second later, and it used to
        // have ten coarser levels built for it first.
        let pixels = noise(64, 48);
        let texture = Texture::from_rgba8_deferred(64, 48, &pixels, 4096).expect("a texture");
        assert_eq!(texture.memory_usage(), 64 * 48 * 4, "only the base level exists");
        assert_eq!(texture.level_count(), 7, "and the chain is still its full length");

        // Asking for level two builds one and two and nothing past them.
        let _ = texture.sample_color(2, 0.5, 0.5);
        assert_eq!(texture.memory_usage(), (64 * 48 + 32 * 24 + 16 * 12) * 4);
    }

    #[test]
    fn a_deferred_texture_samples_exactly_as_an_eager_one_does() {
        // The condition the deferral was allowed under: *when* a level is built
        // may change, what is in it may not. Every level, byte for byte, in an
        // order chosen to build the chain out of sequence.
        let pixels = noise(96, 40);
        let eager = Texture::from_rgba8_capped(96, 40, &pixels, 64).expect("a texture");
        let lazy = Texture::from_rgba8_deferred(96, 40, &pixels, 64).expect("a texture");
        assert_eq!(eager.level_count(), lazy.level_count());
        for level in (0..eager.level_count()).rev() {
            assert_eq!(
                eager.level_premultiplied(level),
                lazy.level_premultiplied(level),
                "level {level}"
            );
        }
        assert_eq!(eager.memory_usage(), lazy.memory_usage(), "and now all of it exists");
    }

    #[test]
    fn shedding_a_deferred_texture_keeps_what_an_eager_one_would() {
        // `shed_to` promotes a coarser level to the front, and a deferred
        // texture may not have built it. Dropping the level it would have been
        // built *from* first leaves nothing to draw.
        let pixels = noise(64, 64);
        let mut eager = Texture::from_rgba8_capped(64, 64, &pixels, 4096).expect("a texture");
        let mut lazy = Texture::from_rgba8_deferred(64, 64, &pixels, 4096).expect("a texture");
        eager.shed_to(16);
        lazy.shed_to(16);
        assert_eq!(lazy.size(), (16, 16));
        assert_eq!(eager.level_premultiplied(0), lazy.level_premultiplied(0));
    }

    #[test]
    fn halving_is_resampling_to_half_bit_for_bit() {
        // `halve` stands in for `resample` wherever a level is exactly half
        // the one above it, which is every film's level one, so it must be
        // the same bytes: every reference image is a claim about them.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut byte = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        };
        // Small, odd-sized halves, and one large enough to be shared among
        // threads.
        for (width, height) in [(2u32, 2u32), (6, 4), (34, 18), (1280, 900)] {
            let mut pixels: Vec<u8> = (0..width * height * 4).map(|_| byte()).collect();
            // Some opaque and some not, as a figure has; premultiplied, as
            // levels are stored.
            for pixel in pixels.as_chunks_mut::<4>().0.iter_mut().step_by(3) {
                pixel[3] = 255;
            }
            let level = Level { width, height, pixels: Arc::new(premultiply(&pixels)) };
            let resampled = resample(&level, width / 2, height / 2);
            assert_eq!(halve(&level), resampled, "{width}x{height}");
        }
    }

    #[test]
    fn a_texture_is_its_own_lineage_until_it_replaces_another() {
        let first = solid_texture(4, [10, 20, 30, 255]);
        assert_eq!(first.lineage(), first.uid());
        let second = solid_texture(4, [40, 50, 60, 255]).succeeding(&first);
        let third = solid_texture(4, [70, 80, 90, 255]).succeeding(&second);
        assert_ne!(third.uid(), first.uid(), "three textures, three identities");
        assert_eq!(third.lineage(), first.uid(), "and one line of succession");
    }
}
