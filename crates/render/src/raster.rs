//! The deterministic software rasterizer.
//!
//! This is the project's **verification reference**, not the presentation
//! renderer (ADR-0004). It runs headlessly, produces bit-identical output on
//! every machine, and is what the golden-image harness and the D3D11 backend
//! are both checked against. Clarity and correctness therefore outrank speed
//! here — though it must stay fast enough to render every golden state on each
//! test run. (History: that was ~90 slides of the two reference decks, which
//! have since been removed — ADR-0017 — and is 28 committed images now.)
//!
//! # Coverage model
//!
//! Scanline sampling with **exact horizontal coverage** and `SUB_SAMPLES`
//! sub-scanlines vertically.
//!
//! For each sub-scanline the edge crossings are computed exactly, sorted, and
//! resolved into inside-spans by the fill rule. A span contributes exact
//! fractional coverage to the pixels at its ends and full coverage between —
//! so horizontal antialiasing is analytic, not sampled, and only the vertical
//! direction is quantised. That is far better quality per unit work than a
//! square supersampling grid: 16 sub-scanlines give roughly the quality of
//! 16x256 point sampling.
//!
//! An alternative was signed-area accumulation (the approach in font-rs and
//! similar). It is faster, but yields winding *density* rather than a winding
//! *number*, which makes the even-odd rule awkward — and even-odd is required,
//! since the reference pie-chart SVGs specify `fill-rule="evenodd"` (ADR-0007).

use crate::clip::Clip;
use crate::glyph_atlas::GlyphMask;

use stage_core::paint::Paint;
use stage_core::path::{Contour, FillRule, Path};
use stage_core::stroke::{Stroke, stroke_contours};
use stage_core::{Abs, Color, Point, Rect, Transform};

/// Vertical samples per pixel row.
///
/// 16 is the usual quality plateau: the residual error is dominated by the
/// exact horizontal coverage below this point, so doubling it again costs
/// twice the work for no visible change.
const SUB_SAMPLES: usize = 16;

/// Coverage below which a pixel is treated as uncovered.
///
/// One part in a million, against a smallest visible step of one in 255. Its
/// job is not accuracy but arithmetic: span deltas that ought to cancel leave a
/// residue, and a denormal float in every pixel of a wide row costs more than
/// the drawing does.
const COVERAGE_EPSILON: f32 = 1e-6;

/// Default curve flattening tolerance, in device pixels.
///
/// Chosen at a tenth of a pixel rather than the quarter-pixel that looks
/// sufficient, because **flattening error is one-sided**. A flattened curve is
/// always an inscribed polygon, never circumscribed, so the error does not
/// average out over a shape the way sampling noise does — it accumulates into a
/// systematic area deficit.
///
/// Measured: a circle of radius 20 flattened at 0.25px becomes a 24-gon whose
/// area is 1.15% short, even though no point of it deviates by more than
/// 0.17px. Relative area error runs roughly four to five times the pixel
/// tolerance for shapes this size. Invisible for a single filled shape;
/// not invisible when comparing against an oracle within a fixed tolerance.
///
/// Callers that measure geometry rather than look at it should tighten this
/// with [`Canvas::set_tolerance`].
pub const DEFAULT_TOLERANCE: f64 = 0.1;

/// An RGBA raster image.
///
/// Pixels are stored non-premultiplied to match [`Color`], whose compositing is
/// the oracle-verified path (see `stage-core`'s colour notes). Storing `Color`
/// rather than bytes costs memory but avoids quantising between layers, which
/// matters because a slide may composite many transparent overlays.
#[derive(Clone, PartialEq, Debug)]
pub struct Canvas {
    width: u32,
    height: u32,
    /// Which device row this canvas's first row *is*.
    ///
    /// Zero for a whole canvas. A horizontal band of one carries the row it
    /// starts at, so everything drawn into it uses the same absolute
    /// coordinates it would have used undivided — same camera, same transforms,
    /// same numbers.
    ///
    /// That is the point. An earlier version translated the *camera* up by the
    /// band's offset instead, which is algebraically the same and not the same
    /// in floating point: `(w*d + (f - y0))` and `(w*d + f) - y0` differ by a
    /// unit in the last place, and fourteen pixels of nine hundred thousand
    /// came out different. Offsetting the storage rather than the geometry
    /// leaves nothing to differ.
    y_origin: u32,
    pixels: Vec<Color>,
    tolerance: f64,
}

impl Canvas {
    /// Creates a fully transparent canvas.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            y_origin: 0,
            pixels: vec![Color::TRANSPARENT; (width as usize) * (height as usize)],
            tolerance: DEFAULT_TOLERANCE,
        }
    }

    /// Creates a canvas filled with a colour.
    ///
    /// Both reference decks set an opaque black page, so this is the usual
    /// starting point rather than transparency.
    pub fn filled(width: u32, height: u32, color: Color) -> Self {
        Self {
            width,
            height,
            y_origin: 0,
            pixels: vec![color; (width as usize) * (height as usize)],
            tolerance: DEFAULT_TOLERANCE,
        }
    }

    /// A canvas standing in for rows `y_origin..y_origin + height` of a larger
    /// one.
    ///
    /// Everything drawn into it uses the coordinates it would have used in the
    /// whole canvas; only where the pixels live differs. See [`Canvas`] for why
    /// that, rather than shifting the camera.
    pub fn band(width: u32, y_origin: u32, height: u32, tolerance: f64) -> Self {
        Self {
            width,
            height,
            y_origin,
            pixels: vec![Color::TRANSPARENT; (width as usize) * (height as usize)],
            tolerance,
        }
    }

    /// Reshapes an existing band to cover different rows, keeping its storage.
    ///
    /// For a caller holding a pool of bands across frames. The pixels are not
    /// cleared, because a band is seeded from the rows it owns before anything
    /// is drawn into it — allocating and zeroing sixteen of these every frame
    /// was **a third of the banded draw** on both reference decks.
    ///
    /// Returns false, changing nothing, if the storage is the wrong size; a
    /// caller that has changed canvas size makes new bands instead.
    pub fn rebind(&mut self, y_origin: u32, height: u32, tolerance: f64) -> bool {
        if self.pixels.len() != (self.width as usize) * (height as usize) {
            return false;
        }
        self.y_origin = y_origin;
        self.height = height;
        self.tolerance = tolerance.max(1e-4);
        true
    }

    /// The first device row this canvas holds.
    pub fn y_origin(&self) -> u32 {
        self.y_origin
    }

    /// Where a device row lands in this canvas's rows, if it is held here.
    #[inline]
    fn row_of(&self, y: u32) -> Option<usize> {
        let local = y.checked_sub(self.y_origin)?;
        (local < self.height).then(|| (local as usize) * (self.width as usize))
    }

    /// Sets the curve flattening tolerance in device pixels.
    ///
    /// See [`DEFAULT_TOLERANCE`] for why the default is tighter than it looks
    /// like it needs to be, and why measurement code should tighten it further.
    #[inline]
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.tolerance = tolerance.max(1e-4);
    }

    /// The current curve flattening tolerance.
    #[inline]
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    /// The width in pixels.
    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The height in pixels.
    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixels in row-major order.
    #[inline]
    pub fn pixels(&self) -> &[Color] {
        &self.pixels
    }

    /// The pixels, mutably. For compositing one canvas onto another.
    #[inline]
    pub fn pixels_mut(&mut self) -> &mut [Color] {
        &mut self.pixels
    }

    /// Reads one pixel, or transparent if out of bounds.
    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        if x >= self.width {
            return Color::TRANSPARENT;
        }
        match self.row_of(y) {
            Some(row) => self.pixels[row + (x as usize)],
            None => Color::TRANSPARENT,
        }
    }

    /// Quantises the whole canvas into 8-bit RGBA, across several threads.
    ///
    /// The step between a finished frame and a window, and it is not free: the
    /// canvas is four `f32` a pixel and the window wants four bytes, so every
    /// frame converts two million pixels and moves forty megabytes.
    ///
    /// It was 25.8 ms at 1920x1080 — *more than drawing the frame* once the
    /// renderer itself was parallel, and invisible in every measurement of
    /// `scene_render`, which is how an improvement fails to show up in
    /// practice. Across twenty cores it is 7.6 ms; the remainder is memory
    /// bandwidth rather than arithmetic.
    ///
    /// Writes into a buffer the caller keeps, because allocating eight
    /// megabytes a frame is its own cost. Does nothing if the buffer is the
    /// wrong size, which the caller checks by construction.
    pub fn write_rgba8_into(&self, out: &mut [u8], threads: usize) {
        self.quantise_into(out, threads, false);
    }

    /// The same, in the blue-green-red-alpha order a Windows surface wants.
    ///
    /// Writing this order rather than RGBA lets a frame go straight into the
    /// window's own buffer. The alternative — quantise to RGBA, then walk two
    /// million pixels again swapping two bytes — was two full passes and an
    /// eight-megabyte buffer between them, for a channel order.
    pub fn write_bgra8_into(&self, out: &mut [u8], threads: usize) {
        self.quantise_into(out, threads, true);
    }

    fn quantise_into(&self, out: &mut [u8], threads: usize, swap: bool) {
        // Loud in development, quiet on stage. A caller that hands over the
        // wrong-sized buffer has a bug — the frame loop resizes the surface
        // immediately before this, and reordering those two lines would black
        // the window — but §34 says a presentation does not die of it.
        debug_assert_eq!(
            out.len(),
            self.pixels.len() * 4,
            "a frame was quantised into a buffer of the wrong size, so nothing was written"
        );
        if out.len() != self.pixels.len() * 4 {
            return;
        }
        // A canvas with no pixels has nothing to write, and asking for it is
        // not a mistake: a window minimised on Windows reports a client area of
        // zero and the frame loop resizes to it. Guarded here because the chunk
        // size below is `rows * width`, which is zero for a zero-width canvas —
        // and `chunks_mut(0)` panics rather than yielding nothing.
        if self.pixels.is_empty() {
            return;
        }
        let threads = threads.max(1);
        let rows_each = (self.height as usize).div_ceil(threads).max(1);
        let pixels_each = rows_each * (self.width as usize);
        std::thread::scope(|scope| {
            for (slice, colours) in
                out.chunks_mut(pixels_each * 4).zip(self.pixels.chunks(pixels_each))
            {
                scope.spawn(move || {
                    for (slot, colour) in slice.as_chunks_mut::<4>().0.iter_mut().zip(colours) {
                        let [r, g, b, a] = colour.to_rgba8();
                        slot.copy_from_slice(&if swap { [b, g, r, a] } else { [r, g, b, a] });
                    }
                });
            }
        });
    }

    /// Replaces every pixel.
    pub fn clear(&mut self, color: Color) {
        self.pixels.fill(color);
    }

    /// The whole canvas as a rectangle in device pixels.
    pub fn bounds(&self) -> Rect {
        Rect::from_corners(
            Point::new(Abs::ZERO, Abs::pt(f64::from(self.y_origin))),
            Point::new(
                Abs::pt(f64::from(self.width)),
                Abs::pt(f64::from(self.y_origin + self.height)),
            ),
        )
    }

    /// Fills a path.
    ///
    /// `transform` maps the path's logical coordinates into device pixels.
    /// `clip`, when given, is a device-space rectangle outside which nothing is
    /// drawn.
    pub fn fill_path(
        &mut self,
        path: &Path,
        transform: Transform,
        paint: &Paint,
        clip: Option<&Clip>,
    ) {
        let contours = path.flatten(transform, self.tolerance);
        self.fill_contours(&contours, paint, clip);
    }

    /// Strokes a path.
    ///
    /// The stroke is converted into fillable stamps and filled as their union
    /// (see `stroke`), so this shares the whole coverage path with
    /// [`Canvas::fill_path`] rather than duplicating it.
    ///
    /// The stroke width is scaled by the transform, matching SVG and PDF, where
    /// a stroke is specified in user space and scales with the geometry. An
    /// anisotropic transform uses a single averaged width rather than an
    /// elliptical pen; every transform the reference decks use is exact.
    pub fn stroke_path(
        &mut self,
        path: &Path,
        transform: Transform,
        stroke: &Stroke,
        paint: &Paint,
        clip: Option<&Clip>,
    ) {
        let half_width = stroke.width.to_pt() * transform.scale_factor() / 2.0;
        if half_width <= 0.0 {
            return;
        }
        let region = match clip {
            Some(c) => self.bounds().intersect(c.bounds()),
            None => self.bounds(),
        };
        let contours = stage_core::stroke::reaching(
            path.flatten(transform, self.tolerance),
            stroke,
            half_width,
            [
                region.min.x.to_pt(),
                region.min.y.to_pt(),
                region.max.x.to_pt(),
                region.max.y.to_pt(),
            ],
        );
        let stamps = stroke_contours(&contours, stroke, half_width, self.tolerance);

        // The stamps overlap by construction, so the fill rule is forced rather
        // than taken from the paint: even-odd would turn every overlap into a
        // hole, which is exactly wrong at joins.
        let paint = Paint { fill_rule: FillRule::NonZero, ..*paint };
        self.fill_contours(&stamps, &paint, clip);
    }

    /// Fills already-flattened contours given in device pixels.
    ///
    /// The shared core of filling and stroking. Public because the scene
    /// renderer will want to hand over geometry it has already flattened rather
    /// than round-trip it back through a [`Path`].
    pub fn fill_contours(&mut self, contours: &[Contour], paint: &Paint, clip: Option<&Clip>) {
        let color = paint.effective_color();
        if color.is_transparent() || self.width == 0 || self.height == 0 {
            return;
        }

        let region = match clip {
            Some(c) => self.bounds().intersect(c.bounds()),
            None => self.bounds(),
        };
        let mask = clip.and_then(Clip::mask);
        // Whether a fully covered pixel can simply be written. A clip mask
        // softens coverage per pixel and a translucent paint has to read what
        // is underneath, so both rule the fast path out.
        let solid = mask.is_none() && color.a >= 1.0;
        let width = self.width as usize;
        let height = self.height;
        let y_origin = self.y_origin;
        // Absolute device row to a row of this canvas's own storage. A whole
        // canvas starts at zero and this is the identity; a band knows better.
        let row_of = move |y: u32| {
            let local = y.checked_sub(y_origin)?;
            (local < height).then(|| (local as usize) * width)
        };
        let pixels = &mut self.pixels;

        scan_contours(
            contours,
            paint.fill_rule,
            paint.anti_alias,
            width,
            // The absolute row limit, not this canvas's row count: `region`
            // is in device rows and a band's last row is not its height.
            y_origin + height,
            region,
            |y, x_offset, coverage| {
                let Some(row) = row_of(y) else { return };
                let mut i = 0;
                while i < coverage.len() {
                    let raw = coverage[i];
                    // The interior of a shape: fully covered, and the paint is
                    // opaque, so the result is the colour and nothing needs
                    // reading, fading or compositing. Written as a run, which
                    // the compiler turns into a wide store — against the
                    // per-pixel path's fade, branch, read, blend and write.
                    //
                    // This is most of what a slide *is*. A full-screen fill is
                    // two million interior pixels and about a hundred edge
                    // ones; before this it paid the edge price for all of them.
                    if solid && raw >= 1.0 {
                        let start = i;
                        while i < coverage.len() && coverage[i] >= 1.0 {
                            i += 1;
                        }
                        let from = row + x_offset + start;
                        pixels[from..row + x_offset + i].fill(color);
                        continue;
                    }
                    let x = x_offset + i;
                    i += 1;
                    if raw <= 0.0 {
                        continue;
                    }
                    // The clip mask multiplies coverage rather than gating it,
                    // so a clip path's own antialiased edge stays soft instead
                    // of reintroducing a hard boundary the clip was meant to
                    // avoid.
                    let cov = match mask {
                        Some(m) => raw.min(1.0) * m.coverage_at(x as u32, y),
                        None => raw.min(1.0),
                    };
                    if cov <= 0.0 {
                        continue;
                    }
                    let dst = &mut pixels[row + x];
                    *dst = color.fade(cov).over(*dst);
                }
            },
        );
    }

    /// Composites a cached glyph coverage mask at a device-space origin.
    ///
    /// This is the draw path the glyph atlas exists for: the outline was
    /// rasterized once at this size and is now a memcpy-shaped blend instead of
    /// a scan conversion. Compositing is deliberately identical to
    /// [`Canvas::fill_contours`] -- `color.fade(cov).over(dst)`, with the clip
    /// mask *multiplying* coverage rather than gating it -- so drawing a glyph
    /// through the atlas and drawing its path directly agree. §63 requires
    /// exactly that: the atlas is a cache, so bypassing it must change speed
    /// and nothing else.
    ///
    /// The mask carries its own device position, so there is no origin to pass
    /// and none to get wrong. It was rasterized under one specific transform
    /// and is valid under that one only -- see [`crate::glyph_atlas::GlyphKey`]
    /// for why moving it, even by a whole pixel, is not sound.
    pub fn blit_mask(&mut self, mask: &GlyphMask, color: Color, clip: Option<&Clip>) {
        if mask.is_blank() || color.is_transparent() || self.width == 0 || self.height == 0 {
            return;
        }
        let (mask_w, mask_h) = mask.size();
        // Where the mask's top-left lands on the canvas.
        let (x0, y0) = mask.origin();

        // Clamp to the canvas and to the clip's bounds in one step, so the
        // inner loops carry no bounds checks of their own.
        let region = match clip {
            Some(c) => self.bounds().intersect(c.bounds()),
            None => self.bounds(),
        };
        if region.is_empty() {
            return;
        }
        // Rows are absolute device rows, not this canvas's own indices: a band
        // holds rows `y_origin..y_origin + height` and `bounds()` says so. An
        // earlier version clamped the bottom against `self.height`, which is
        // the identity for a whole canvas and cut every band but the first down
        // to nothing. It went unnoticed because this function was not yet on
        // the drawing path.
        let clip_x0 = region.min.x.to_pt().floor().max(0.0) as i64;
        let clip_y0 = region.min.y.to_pt().floor().max(f64::from(self.y_origin)) as i64;
        let clip_x1 = region.max.x.to_pt().ceil().min(f64::from(self.width)) as i64;
        let clip_y1 =
            region.max.y.to_pt().ceil().min(f64::from(self.y_origin + self.height)) as i64;

        let start_x = x0.max(clip_x0);
        let start_y = y0.max(clip_y0);
        let end_x = (x0 + i64::from(mask_w)).min(clip_x1);
        let end_y = (y0 + i64::from(mask_h)).min(clip_y1);
        if start_x >= end_x || start_y >= end_y {
            return;
        }

        let clip_mask = clip.and_then(Clip::mask);
        let width = self.width as usize;
        let (y_origin, rows) = (self.y_origin, self.height);
        let row_of = move |y: i64| {
            let local = u32::try_from(y).ok()?.checked_sub(y_origin)?;
            (local < rows).then(|| (local as usize) * width)
        };
        for y in start_y..end_y {
            let src_y = (y - y0) as u32;
            let Some(row) = row_of(y) else { continue };
            for x in start_x..end_x {
                // Already clamped to 1.0 when the mask was built, which is
                // where `fill_contours` applies its own `min`. Nothing is
                // rescaled on the way out: the stored value *is* the coverage
                // the direct path would have blended.
                let mut cov = mask.coverage_at((x - x0) as u32, src_y);
                if cov <= 0.0 {
                    continue;
                }
                if let Some(m) = clip_mask {
                    cov *= m.coverage_at(x as u32, y as u32);
                }
                if cov <= 0.0 {
                    continue;
                }
                let dst = &mut self.pixels[row + x as usize];
                *dst = color.fade(cov).over(*dst);
            }
        }
    }

    /// Fills an axis-aligned rectangle.
    ///
    /// A convenience over [`Canvas::fill_path`]; the reference decks use plain
    /// rectangles heavily for occlusion panels and swatches.
    pub fn fill_rect(&mut self, rect: Rect, transform: Transform, paint: &Paint) {
        self.fill_path(&Path::rect(rect), transform, paint, None);
    }
}

/// Adds a horizontal span's contribution to a coverage row.
///
/// Split into three parts: a partially covered pixel at each end, and a fully
/// covered interior. The end pixels get their exact fractional overlap, which
/// is what makes horizontal antialiasing analytic rather than sampled.
///
/// The split is not cosmetic. Computing exact overlap for *every* pixel costs
/// two `f64` min/max, a compare and a conversion each, and a full-screen fill
/// runs this 32.8 million times (1080 rows x 16 sub-scanlines x 1900 pixels).
/// Interior pixels are fully covered by definition, so their contribution is
/// just `weight` — a plain add the compiler can vectorise. Measured: this took a
/// full-screen fill from 92 ms to well under a tenth of that.
#[inline]
fn add_span(
    coverage: &mut [f32],
    interior: &mut [f32],
    x0: f64,
    x1: f64,
    weight: f32,
    anti_alias: bool,
) {
    let width = coverage.len();
    if width == 0 {
        return;
    }
    let (x0, x1) = if anti_alias {
        (x0, x1)
    } else {
        // Aliased: snap to pixel centres so membership is all-or-nothing.
        ((x0 + 0.5).floor(), (x1 + 0.5).floor())
    };

    let x0 = x0.max(0.0);
    let x1 = x1.min(width as f64);
    if x1 <= x0 {
        return;
    }

    let first_full = x0.ceil();
    let last_full = x1.floor();

    if first_full > last_full {
        // The whole span lies inside a single pixel.
        let index = x0.floor() as usize;
        if index < width {
            coverage[index] += weight * (x1 - x0) as f32;
        }
        return;
    }

    if first_full > x0 {
        let index = x0.floor() as usize;
        if index < width {
            coverage[index] += weight * (first_full - x0) as f32;
        }
    }

    // The interior, as a pair of deltas rather than a write per pixel.
    //
    // This is where the renderer's frame budget was going. With sixteen
    // sub-samples a full-screen shape ran this loop 1080 x 16 x 1920 times —
    // thirty-three million float accumulations before a single pixel was
    // written, and about sixteen of the twenty milliseconds one such shape
    // cost. Two writes and a prefix sum over the row do the same arithmetic:
    // the running total *is* the coverage.
    let start = (first_full as usize).min(width);
    let end = (last_full as usize).min(width);
    if end > start {
        interior[start] += weight;
        interior[end] -= weight;
    }

    if x1 > last_full && end < width {
        coverage[end] += weight * (x1 - last_full) as f32;
    }
}

/// Runs the scanline algorithm over flattened contours, handing each covered
/// pixel row to `emit`.
///
/// Shared by filling and by clip-mask construction, so a clip path is
/// antialiased and resolved by exactly the same code that fills one. Two
/// implementations would eventually disagree at the sub-pixel level, and a clip
/// that disagrees with a fill by half a pixel shows up as a seam.
///
/// `region` bounds the work in device pixels. `emit` receives the row index, the
/// x offset of the first covered pixel, and a coverage slice covering only the
/// horizontal range the geometry actually touches.
///
/// That range matters. Clearing and scanning a full 1920-pixel row for an
/// 80-pixel-wide shape is 24x more work than the shape needs, and a slide is
/// mostly small shapes: measured at 500 small ellipses, restricting the range
/// took the frame from 73 ms to a fraction of it.
pub fn scan_contours(
    contours: &[Contour],
    fill_rule: FillRule,
    anti_alias: bool,
    width: usize,
    height: u32,
    region: Rect,
    mut emit: impl FnMut(u32, usize, &[f32]),
) {
    if contours.is_empty() || width == 0 || height == 0 || region.is_empty() {
        return;
    }

    let mut edges = Vec::new();
    for contour in contours {
        let pts = &contour.points;
        for i in 0..pts.len() {
            // Filling always treats a contour as closed, even when the author
            // never wrote a close: an open fill is meaningless, and SVG and PDF
            // both close implicitly here.
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            if let Some(edge) = Edge::new(a, b) {
                edges.push(edge);
            }
        }
    }
    if edges.is_empty() {
        return;
    }

    // Sorting by start row lets the active list be maintained by walking
    // forward, rather than testing every edge against every sub-scanline.
    edges.sort_by(|a, b| a.y_min.total_cmp(&b.y_min));

    let clip_x0 = region.min.x.to_pt();
    let clip_x1 = region.max.x.to_pt();

    // Narrow the working span to where the geometry actually is.
    let mut path_x0 = f64::INFINITY;
    let mut path_x1 = f64::NEG_INFINITY;
    for contour in contours {
        for point in &contour.points {
            path_x0 = path_x0.min(point[0]);
            path_x1 = path_x1.max(point[0]);
        }
    }
    let x_start = (path_x0.max(clip_x0).floor().max(0.0) as usize).min(width);
    let x_end = ((path_x1.min(clip_x1).ceil().max(0.0) as usize) + 1).min(width);
    if x_end <= x_start {
        return;
    }
    let span_width = x_end - x_start;
    let y_start = region.min.y.to_pt().floor().max(0.0) as u32;
    let y_end = (region.max.y.to_pt().ceil().max(0.0) as u32).min(height);

    // Restrict further to the rows the geometry actually touches.
    let path_y0 = edges.iter().map(|e| e.y_min).fold(f64::INFINITY, f64::min);
    let path_y1 = edges.iter().map(|e| e.y_max).fold(f64::NEG_INFINITY, f64::max);
    let y_start = y_start.max(path_y0.floor().max(0.0) as u32);
    let y_end = y_end.min((path_y1.ceil().max(0.0) as u32).saturating_add(1));

    let sub_weight = 1.0 / SUB_SAMPLES as f32;
    // Both rows in one allocation. They are the same length but for the delta
    // buffer's one extra slot — a span may end at the right edge and the
    // closing delta belongs one past it — and a shape pays this once. Five
    // hundred small ellipses is five hundred allocations, which is where the
    // per-shape cost of the delta scheme was going.
    let mut buffers = vec![0.0f32; span_width * 2 + 1];
    let (coverage, interior) = buffers.split_at_mut(span_width);
    let mut active: Vec<Edge> = Vec::new();
    let mut next_edge = 0usize;
    let mut crossings: Vec<(f64, i32)> = Vec::new();

    for y in y_start..y_end {
        coverage.fill(0.0);
        let mut touched = false;

        for sub in 0..SUB_SAMPLES {
            let sample_y = f64::from(y) + (sub as f64 + 0.5) / SUB_SAMPLES as f64;

            while next_edge < edges.len() && edges[next_edge].y_min <= sample_y {
                active.push(edges[next_edge]);
                next_edge += 1;
            }
            active.retain(|e| e.y_max > sample_y);
            if active.is_empty() {
                continue;
            }

            crossings.clear();
            for edge in &active {
                if edge.y_min <= sample_y && sample_y < edge.y_max {
                    crossings.push((edge.x_at(sample_y), edge.winding));
                }
            }
            if crossings.len() < 2 {
                continue;
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                let inside = match fill_rule {
                    FillRule::NonZero => winding != 0,
                    FillRule::EvenOdd => winding % 2 != 0,
                };
                if !inside {
                    continue;
                }
                let x0 = pair[0].0.max(clip_x0);
                let x1 = pair[1].0.min(clip_x1);
                if x1 > x0 {
                    touched = true;
                    // Shifted into the working span's coordinate space.
                    add_span(
                        coverage,
                        interior,
                        x0 - x_start as f64,
                        x1 - x_start as f64,
                        sub_weight,
                        anti_alias,
                    );
                }
            }
        }

        if touched {
            // Resolve the deltas into coverage, clearing as it goes so the next
            // row starts empty without a second pass.
            let mut running = 0.0f32;
            for i in 0..span_width {
                running += interior[i];
                interior[i] = 0.0;
                // Deltas that should cancel exactly often do not, leaving a
                // residue too small to see and slow to compute with: a
                // denormal float costs orders of magnitude more than a normal
                // one, and one left in every pixel of a wide row turns a skip
                // into the full blend path. A millionth of a level of coverage
                // is a four-thousandth of the smallest visible step.
                if running > COVERAGE_EPSILON {
                    coverage[i] += running;
                } else if running != 0.0 {
                    running = 0.0;
                }
            }
            interior[span_width] = 0.0;
            emit(y, x_start, coverage);
        }
    }
}

/// A non-horizontal edge, prepared for scanline intersection.
#[derive(Clone, Copy, Debug)]
struct Edge {
    y_min: f64,
    y_max: f64,
    /// x at `y_min`.
    x_at_min: f64,
    /// dx/dy.
    slope: f64,
    /// +1 when the edge runs downward, -1 upward. This is what makes the
    /// non-zero rule distinguishable from even-odd.
    winding: i32,
}

impl Edge {
    /// Builds an edge, or `None` if it is horizontal.
    ///
    /// Horizontal edges are dropped rather than special-cased: they can never
    /// cross a scanline, and keeping them would add spurious crossings exactly
    /// at their own y.
    fn new(a: [f64; 2], b: [f64; 2]) -> Option<Self> {
        if !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite() && b[1].is_finite()) {
            return None;
        }
        if a[1] == b[1] {
            return None;
        }
        let (top, bottom, winding) = if a[1] < b[1] { (a, b, 1) } else { (b, a, -1) };
        let dy = bottom[1] - top[1];
        Some(Self {
            y_min: top[1],
            y_max: bottom[1],
            x_at_min: top[0],
            slope: (bottom[0] - top[0]) / dy,
            winding,
        })
    }

    /// x where the edge crosses a horizontal line.
    #[inline]
    fn x_at(&self, y: f64) -> f64 {
        self.x_at_min + (y - self.y_min) * self.slope
    }
}

#[cfg(test)]
mod quantise_tests {
    use super::*;

    /// Every pixel is written, in the window's own channel order.
    ///
    /// The frame loop's last step, and the one with no golden image over it:
    /// the reference renders go out through PNG, not through a window.
    #[test]
    fn a_frame_is_written_whole_and_in_bgra() {
        let mut canvas = Canvas::filled(8, 4, Color::rgb(10, 20, 30));
        canvas.fill_rect(
            stage_core::Rect::from_corners(
                Point::new(Abs::pt(0.0), Abs::pt(0.0)),
                Point::new(Abs::pt(4.0), Abs::pt(2.0)),
            ),
            Transform::IDENTITY,
            &Paint::solid(Color::rgb(200, 100, 50)),
        );

        let mut out = vec![0xABu8; 8 * 4 * 4];
        canvas.write_bgra8_into(&mut out, 3);
        assert!(!out.contains(&0xAB), "some of the buffer was left untouched");

        // Blue first.
        assert_eq!(&out[0..4], &[50, 100, 200, 255]);
        // And the background, past the rectangle.
        let last = out.len() - 4;
        assert_eq!(&out[last..], &[30, 20, 10, 255]);
    }

    /// A buffer of the wrong size leaves it alone rather than writing part of a
    /// frame into it.
    ///
    /// Release behaviour; a debug build asserts instead, because in development
    /// this only happens when a caller is wrong.
    #[cfg(not(debug_assertions))]
    #[test]
    fn a_wrong_sized_buffer_is_refused() {
        let canvas = Canvas::filled(8, 4, Color::WHITE);
        let mut out = vec![0xABu8; 8 * 4 * 4 - 4];
        canvas.write_bgra8_into(&mut out, 2);
        assert!(out.iter().all(|b| *b == 0xAB));
    }

    /// A canvas with no pixels writes nothing rather than panicking.
    ///
    /// A minimised window reports a client area of zero and the frame loop
    /// resizes to it, so this is ordinary rather than hostile. It used to die
    /// inside `chunks_mut(0)`, which panics rather than yielding nothing —
    /// and the chunk size is `rows * width`, so a zero *width* was enough.
    #[test]
    fn a_canvas_with_no_pixels_writes_nothing() {
        for (width, height) in [(0u32, 0u32), (0, 16), (16, 0), (0, 1), (1, 0)] {
            let canvas = Canvas::filled(width, height, Color::WHITE);
            let mut out = Vec::new();
            canvas.write_rgba8_into(&mut out, 4);
            canvas.write_bgra8_into(&mut out, 1);
            assert!(out.is_empty());
        }
    }

    /// One thread and many write the same bytes.
    #[test]
    fn threads_do_not_change_the_output() {
        let canvas = Canvas::filled(64, 33, Color::rgb(7, 200, 91));
        let mut one = vec![0u8; 64 * 33 * 4];
        let mut many = vec![0u8; 64 * 33 * 4];
        canvas.write_bgra8_into(&mut one, 1);
        canvas.write_bgra8_into(&mut many, 16);
        assert_eq!(one, many);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Grid;
    use stage_core::stroke::{LineCap, LineJoin};
    use stage_core::{Corners, Size};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size(
            Point::new(Abs::pt(x), Abs::pt(y)),
            Size::new(Abs::pt(w), Abs::pt(h)),
        )
    }

    /// Mean alpha over the whole canvas, a cheap proxy for covered area.
    fn mean_alpha(canvas: &Canvas) -> f32 {
        let total: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        total / canvas.pixels().len() as f32
    }

    #[test]
    fn empty_canvas_is_transparent() {
        let canvas = Canvas::new(4, 4);
        assert!(canvas.pixels().iter().all(|c| c.is_transparent()));
        assert_eq!(canvas.pixel(0, 0), Color::TRANSPARENT);
    }

    #[test]
    fn out_of_bounds_reads_are_transparent_not_panics() {
        let canvas = Canvas::new(4, 4);
        assert_eq!(canvas.pixel(99, 99), Color::TRANSPARENT);
        assert_eq!(canvas.pixel(4, 0), Color::TRANSPARENT);
    }

    #[test]
    fn pixel_aligned_rect_fills_exactly() {
        let mut canvas = Canvas::new(10, 10);
        canvas.fill_rect(rect(2.0, 2.0, 6.0, 6.0), Transform::IDENTITY, &Paint::solid(Color::RED));

        // Interior is fully covered.
        assert_eq!(canvas.pixel(5, 5), Color::RED);
        assert_eq!(canvas.pixel(2, 2), Color::RED);
        // The max edge is exclusive, so column 8 is untouched.
        assert!(canvas.pixel(8, 5).is_transparent());
        assert!(canvas.pixel(1, 5).is_transparent());
    }

    #[test]
    fn covered_area_matches_geometry() {
        // 6x6 of a 10x10 canvas is 36%.
        let mut canvas = Canvas::new(10, 10);
        canvas.fill_rect(
            rect(2.0, 2.0, 6.0, 6.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert!((mean_alpha(&canvas) - 0.36).abs() < 1e-4, "got {}", mean_alpha(&canvas));
    }

    #[test]
    fn half_pixel_edges_are_antialiased() {
        // A rect ending mid-pixel must produce partial coverage, not a hard
        // edge -- this is the whole point of exact horizontal coverage.
        let mut canvas = Canvas::new(8, 8);
        canvas.fill_rect(
            rect(0.0, 0.0, 4.5, 8.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert_eq!(canvas.pixel(3, 4).a, 1.0);
        let partial = canvas.pixel(4, 4).a;
        assert!((partial - 0.5).abs() < 1e-3, "expected ~0.5 coverage, got {partial}");
        assert!(canvas.pixel(5, 4).is_transparent());
    }

    #[test]
    fn aliased_mode_produces_hard_edges() {
        let mut canvas = Canvas::new(8, 8);
        let paint = Paint::solid(Color::WHITE).aliased();
        canvas.fill_rect(rect(0.0, 0.0, 4.5, 8.0), Transform::IDENTITY, &paint);
        // Every pixel is either fully in or fully out.
        for p in canvas.pixels() {
            assert!(p.a == 0.0 || p.a == 1.0, "aliased fill produced alpha {}", p.a);
        }
    }

    #[test]
    fn subpixel_shape_still_registers() {
        // A shape thinner than a pixel must not vanish; hairlines in the SVG
        // assets depend on this.
        let mut canvas = Canvas::new(8, 8);
        canvas.fill_rect(
            rect(2.0, 0.0, 0.25, 8.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        let a = canvas.pixel(2, 4).a;
        assert!((a - 0.25).abs() < 1e-3, "expected ~0.25, got {a}");
    }

    #[test]
    fn fill_rules_differ_on_a_self_overlapping_path() {
        // Two nested squares wound the same direction: non-zero fills the
        // whole outer square, even-odd leaves a hole. The pie-chart SVGs
        // specify evenodd, so this distinction is load-bearing (ADR-0007).
        let mut path = Path::builder();
        path.move_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(0.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(10.0)));
        path.line_to(Point::new(Abs::pt(0.0), Abs::pt(10.0)));
        path.close();
        path.move_to(Point::new(Abs::pt(3.0), Abs::pt(3.0)));
        path.line_to(Point::new(Abs::pt(7.0), Abs::pt(3.0)));
        path.line_to(Point::new(Abs::pt(7.0), Abs::pt(7.0)));
        path.line_to(Point::new(Abs::pt(3.0), Abs::pt(7.0)));
        path.close();
        let path = path.finish();

        let mut nonzero = Canvas::new(10, 10);
        nonzero.fill_path(&path, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);

        let mut evenodd = Canvas::new(10, 10);
        let paint = Paint::solid(Color::WHITE).with_fill_rule(FillRule::EvenOdd);
        evenodd.fill_path(&path, Transform::IDENTITY, &paint, None);

        assert_eq!(nonzero.pixel(5, 5).a, 1.0, "non-zero should fill the centre");
        assert_eq!(evenodd.pixel(5, 5).a, 0.0, "even-odd should leave a hole");
        // Both agree outside the inner square.
        assert_eq!(nonzero.pixel(1, 5).a, 1.0);
        assert_eq!(evenodd.pixel(1, 5).a, 1.0);
    }

    #[test]
    fn opposite_winding_makes_a_hole_under_either_rule() {
        let mut path = Path::builder();
        path.move_to(Point::new(Abs::pt(0.0), Abs::pt(0.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(0.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(10.0)));
        path.line_to(Point::new(Abs::pt(0.0), Abs::pt(10.0)));
        path.close();
        // Reverse winding for the inner square.
        path.move_to(Point::new(Abs::pt(3.0), Abs::pt(3.0)));
        path.line_to(Point::new(Abs::pt(3.0), Abs::pt(7.0)));
        path.line_to(Point::new(Abs::pt(7.0), Abs::pt(7.0)));
        path.line_to(Point::new(Abs::pt(7.0), Abs::pt(3.0)));
        path.close();
        let path = path.finish();

        let mut canvas = Canvas::new(10, 10);
        canvas.fill_path(&path, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
        assert_eq!(canvas.pixel(5, 5).a, 0.0);
        assert_eq!(canvas.pixel(1, 1).a, 1.0);
    }

    #[test]
    fn alpha_composites_over_the_backdrop() {
        let mut canvas = Canvas::filled(4, 4, Color::WHITE);
        let paint = Paint::solid(Color::BLACK.with_alpha(0.5));
        canvas.fill_rect(rect(0.0, 0.0, 4.0, 4.0), Transform::IDENTITY, &paint);
        let p = canvas.pixel(2, 2);
        assert!(p.approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), 1e-4), "got {p:?}");
    }

    #[test]
    fn opacity_multiplies_the_paint_alpha() {
        let mut canvas = Canvas::filled(4, 4, Color::WHITE);
        let paint = Paint::solid(Color::BLACK).with_opacity(0.5);
        canvas.fill_rect(rect(0.0, 0.0, 4.0, 4.0), Transform::IDENTITY, &paint);
        assert!(canvas.pixel(2, 2).approx_eq(Color::new(0.5, 0.5, 0.5, 1.0), 1e-4));
    }

    #[test]
    fn layering_order_is_preserved() {
        // §12: source order determines what covers what.
        let mut canvas = Canvas::filled(4, 4, Color::WHITE);
        canvas.fill_rect(rect(0.0, 0.0, 4.0, 4.0), Transform::IDENTITY, &Paint::solid(Color::RED));
        canvas.fill_rect(rect(0.0, 0.0, 4.0, 4.0), Transform::IDENTITY, &Paint::solid(Color::BLUE));
        assert_eq!(canvas.pixel(2, 2), Color::BLUE);
    }

    #[test]
    fn fully_transparent_paint_draws_nothing() {
        let mut canvas = Canvas::filled(4, 4, Color::WHITE);
        let paint = Paint::solid(Color::BLACK.with_alpha(0.0));
        canvas.fill_rect(rect(0.0, 0.0, 4.0, 4.0), Transform::IDENTITY, &paint);
        assert_eq!(canvas.pixel(2, 2), Color::WHITE);
    }

    #[test]
    fn clip_rect_bounds_the_fill() {
        let mut canvas = Canvas::new(10, 10);
        let clip = Clip::rect(rect(0.0, 0.0, 5.0, 10.0));
        canvas.fill_path(
            &Path::rect(rect(0.0, 0.0, 10.0, 10.0)),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );
        assert_eq!(canvas.pixel(4, 5).a, 1.0);
        assert_eq!(canvas.pixel(5, 5).a, 0.0);
    }

    #[test]
    fn a_path_clip_restricts_the_fill_to_its_shape() {
        // Fill the whole canvas through a circular clip: the result must be the
        // circle, with the circle's own area.
        let circle = Path::ellipse(
            Point::new(Abs::pt(20.0), Abs::pt(20.0)),
            Size::new(Abs::pt(12.0), Abs::pt(12.0)),
        );
        let clip = Clip::rect(rect(0.0, 0.0, 40.0, 40.0)).intersect_path(
            &circle,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 0, height: 40 },
            0.005,
        );

        let mut canvas = Canvas::new(40, 40);
        canvas.set_tolerance(0.005);
        canvas.fill_path(
            &Path::rect(rect(0.0, 0.0, 40.0, 40.0)),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );

        assert_eq!(canvas.pixel(20, 20).a, 1.0, "centre should be filled");
        assert_eq!(canvas.pixel(1, 1).a, 0.0, "corner should be clipped away");

        let covered: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        let expected = std::f32::consts::PI * 144.0;
        assert!(
            (covered - expected).abs() / expected < 0.01,
            "clipped area {covered}, expected {expected}"
        );
    }

    #[test]
    fn clipped_edges_stay_antialiased() {
        // The reason the mask stores coverage rather than a boolean: gating on
        // a threshold would reintroduce the staircase antialiasing removes.
        let circle = Path::ellipse(
            Point::new(Abs::pt(20.0), Abs::pt(20.0)),
            Size::new(Abs::pt(12.0), Abs::pt(12.0)),
        );
        let clip = Clip::rect(rect(0.0, 0.0, 40.0, 40.0)).intersect_path(
            &circle,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 0, height: 40 },
            0.005,
        );
        let mut canvas = Canvas::new(40, 40);
        canvas.fill_path(
            &Path::rect(rect(0.0, 0.0, 40.0, 40.0)),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );
        let soft = canvas.pixels().iter().filter(|c| c.a > 0.05 && c.a < 0.95).count();
        assert!(soft > 20, "only {soft} antialiased pixels along the clip edge");
    }

    #[test]
    fn nested_clips_intersect_rather_than_replace() {
        let left = Path::rect(rect(0.0, 0.0, 25.0, 40.0));
        let top = Path::rect(rect(0.0, 0.0, 40.0, 25.0));
        let clip = Clip::rect(rect(0.0, 0.0, 40.0, 40.0))
            .intersect_path(
                &left,
                Transform::IDENTITY,
                FillRule::NonZero,
                Grid { width: 40, y_origin: 0, height: 40 },
                0.05,
            )
            .intersect_path(
                &top,
                Transform::IDENTITY,
                FillRule::NonZero,
                Grid { width: 40, y_origin: 0, height: 40 },
                0.05,
            );

        let mut canvas = Canvas::new(40, 40);
        canvas.fill_path(
            &Path::rect(rect(0.0, 0.0, 40.0, 40.0)),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );
        assert_eq!(canvas.pixel(10, 10).a, 1.0, "inside both clips");
        assert_eq!(canvas.pixel(30, 10).a, 0.0, "outside the first clip");
        assert_eq!(canvas.pixel(10, 30).a, 0.0, "outside the second clip");
    }

    #[test]
    fn strokes_respect_clip_masks_too() {
        let circle = Path::ellipse(
            Point::new(Abs::pt(20.0), Abs::pt(20.0)),
            Size::new(Abs::pt(10.0), Abs::pt(10.0)),
        );
        let clip = Clip::rect(rect(0.0, 0.0, 40.0, 40.0)).intersect_path(
            &circle,
            Transform::IDENTITY,
            FillRule::NonZero,
            Grid { width: 40, y_origin: 0, height: 40 },
            0.05,
        );
        let mut canvas = Canvas::new(40, 40);
        canvas.stroke_path(
            &Path::line(
                Point::new(Abs::pt(0.0), Abs::pt(20.0)),
                Point::new(Abs::pt(40.0), Abs::pt(20.0)),
            ),
            Transform::IDENTITY,
            &Stroke::new(Abs::pt(6.0)),
            &Paint::solid(Color::WHITE),
            Some(&clip),
        );
        assert_eq!(canvas.pixel(20, 20).a, 1.0, "stroke inside the clip");
        assert_eq!(canvas.pixel(2, 20).a, 0.0, "stroke outside the clip");
    }

    #[test]
    fn geometry_outside_the_canvas_is_skipped_safely() {
        let mut canvas = Canvas::new(8, 8);
        // Entirely off to the left, and entirely above.
        canvas.fill_rect(
            rect(-100.0, -100.0, 50.0, 50.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert!(canvas.pixels().iter().all(|c| c.is_transparent()));
        // Straddling the edge must clip, not panic.
        canvas.fill_rect(
            rect(-4.0, -4.0, 8.0, 8.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert_eq!(canvas.pixel(0, 0).a, 1.0);
        assert_eq!(canvas.pixel(5, 5).a, 0.0);
    }

    #[test]
    fn transform_is_honoured() {
        let mut canvas = Canvas::new(20, 20);
        let t = Transform::translate(Abs::pt(10.0), Abs::pt(10.0));
        canvas.fill_rect(rect(0.0, 0.0, 5.0, 5.0), t, &Paint::solid(Color::WHITE));
        assert_eq!(canvas.pixel(12, 12).a, 1.0);
        assert_eq!(canvas.pixel(2, 2).a, 0.0);
    }

    #[test]
    fn rotated_square_covers_the_same_area() {
        // Area is rotation-invariant; if coverage changed, the rasterizer is
        // losing or double-counting spans at the diagonal edges.
        let mut upright = Canvas::new(60, 60);
        let square = rect(20.0, 20.0, 20.0, 20.0);
        upright.fill_rect(square, Transform::IDENTITY, &Paint::solid(Color::WHITE));

        let mut turned = Canvas::new(60, 60);
        let t = Transform::rotate_about(
            stage_core::Angle::deg(45.0),
            Point::new(Abs::pt(30.0), Abs::pt(30.0)),
        );
        turned.fill_rect(square, t, &Paint::solid(Color::WHITE));

        let a = mean_alpha(&upright);
        let b = mean_alpha(&turned);
        assert!((a - b).abs() < 0.005, "upright {a} vs rotated {b}");
    }

    #[test]
    fn a_circle_has_the_area_of_a_circle() {
        // Independent check that curve flattening and coverage agree with
        // analysis: pi r^2 for r = 20 is 1256.6 px.
        let mut canvas = Canvas::new(64, 64);
        // Tight tolerance: this measures the rasterizer, so flattening must not
        // be the dominant error term.
        canvas.set_tolerance(0.005);
        let circle = Path::ellipse(
            Point::new(Abs::pt(32.0), Abs::pt(32.0)),
            Size::new(Abs::pt(20.0), Abs::pt(20.0)),
        );
        canvas.fill_path(&circle, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
        let covered: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        let expected = std::f32::consts::PI * 20.0 * 20.0;
        let error = (covered - expected).abs() / expected;
        assert!(error < 0.005, "covered {covered}, expected {expected}, error {error}");
    }

    #[test]
    fn rounded_rect_removes_area_at_the_corners() {
        let r = rect(0.0, 0.0, 40.0, 40.0);
        let mut square = Canvas::new(40, 40);
        square.fill_path(&Path::rect(r), Transform::IDENTITY, &Paint::solid(Color::WHITE), None);

        let mut rounded = Canvas::new(40, 40);
        rounded.set_tolerance(0.005);
        let path = Path::rounded_rect(r, Corners::splat(Abs::pt(10.0)));
        rounded.fill_path(&path, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);

        let lost: f32 = square.pixels().iter().map(|c| c.a).sum::<f32>()
            - rounded.pixels().iter().map(|c| c.a).sum::<f32>();
        // Four corners each lose r^2 - (pi r^2)/4 = 100 - 78.54 = 21.46.
        let expected = 4.0 * (100.0 - std::f32::consts::PI * 100.0 / 4.0);
        assert!((lost - expected).abs() / expected < 0.02, "lost {lost}, expected {expected}");
    }

    #[test]
    fn rasterization_is_deterministic() {
        // The whole verification story depends on this.
        let path = Path::ellipse(
            Point::new(Abs::pt(20.0), Abs::pt(20.0)),
            Size::new(Abs::pt(15.0), Abs::pt(9.0)),
        );
        let render = || {
            let mut c = Canvas::new(40, 40);
            c.fill_path(&path, Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
            c
        };
        assert_eq!(render(), render());
    }

    #[test]
    fn degenerate_paths_draw_nothing() {
        let mut canvas = Canvas::new(8, 8);
        canvas.fill_path(&Path::new(), Transform::IDENTITY, &Paint::solid(Color::WHITE), None);
        // A zero-area rectangle has only horizontal and coincident edges.
        canvas.fill_rect(
            rect(2.0, 2.0, 0.0, 5.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        canvas.fill_rect(
            rect(2.0, 2.0, 5.0, 0.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert!(canvas.pixels().iter().all(|c| c.is_transparent()));
    }

    #[test]
    fn stroked_line_has_the_area_of_a_rectangle() {
        let mut canvas = Canvas::new(40, 40);
        let line = Path::line(
            Point::new(Abs::pt(5.0), Abs::pt(20.0)),
            Point::new(Abs::pt(35.0), Abs::pt(20.0)),
        );
        canvas.stroke_path(
            &line,
            Transform::IDENTITY,
            &Stroke::new(Abs::pt(4.0)),
            &Paint::solid(Color::WHITE),
            None,
        );
        let covered: f32 = canvas.pixels().iter().map(|c| c.a).sum();
        // 30 long by 4 wide, butt caps, so exactly 120.
        assert!((covered - 120.0).abs() < 0.5, "covered {covered}");
    }

    #[test]
    fn stroke_width_scales_with_the_transform() {
        // SVG and PDF both scale strokes with the geometry; a stroke that kept
        // its device width would thin out visibly as the camera zooms in.
        let line = Path::line(
            Point::new(Abs::pt(2.0), Abs::pt(10.0)),
            Point::new(Abs::pt(18.0), Abs::pt(10.0)),
        );
        let area = |scale: f64| {
            let mut canvas = Canvas::new(80, 80);
            canvas.stroke_path(
                &line,
                Transform::uniform_scale(scale),
                &Stroke::new(Abs::pt(2.0)),
                &Paint::solid(Color::WHITE),
                None,
            );
            canvas.pixels().iter().map(|c| c.a).sum::<f32>()
        };
        // Doubling the scale doubles both length and width, so area quadruples.
        let ratio = area(2.0) / area(1.0);
        assert!((ratio - 4.0).abs() < 0.1, "area ratio was {ratio}");
    }

    #[test]
    fn a_stroked_corner_has_no_hole_at_the_join() {
        // The failure mode the positive-orientation rule exists to prevent:
        // stamps of opposite winding cancel and punch a hole at the corner.
        let mut path = Path::builder();
        path.move_to(Point::new(Abs::pt(10.0), Abs::pt(40.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(10.0)));
        path.line_to(Point::new(Abs::pt(40.0), Abs::pt(10.0)));
        let path = path.finish();

        for join in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel] {
            let mut canvas = Canvas::new(50, 50);
            canvas.stroke_path(
                &path,
                Transform::IDENTITY,
                &Stroke::new(Abs::pt(8.0)).with_join(join),
                &Paint::solid(Color::WHITE),
                None,
            );
            // The corner itself must be solid for every join style.
            assert_eq!(canvas.pixel(10, 10).a, 1.0, "hole at the corner with {join:?}");
            assert_eq!(canvas.pixel(8, 12).a, 1.0, "hole inside the corner with {join:?}");
        }
    }

    #[test]
    fn join_styles_differ_only_outside_the_corner() {
        let mut path = Path::builder();
        path.move_to(Point::new(Abs::pt(10.0), Abs::pt(40.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(10.0)));
        path.line_to(Point::new(Abs::pt(40.0), Abs::pt(10.0)));
        let path = path.finish();

        let render = |join: LineJoin| {
            let mut canvas = Canvas::new(50, 50);
            canvas.stroke_path(
                &path,
                Transform::IDENTITY,
                &Stroke::new(Abs::pt(8.0)).with_join(join),
                &Paint::solid(Color::WHITE),
                None,
            );
            canvas.pixels().iter().map(|c| c.a).sum::<f32>()
        };
        // A miter covers the most, then round, then bevel.
        let (miter, round, bevel) =
            (render(LineJoin::Miter), render(LineJoin::Round), render(LineJoin::Bevel));
        assert!(miter > round, "miter {miter} should exceed round {round}");
        assert!(round > bevel, "round {round} should exceed bevel {bevel}");
    }

    #[test]
    fn caps_extend_the_stroke() {
        let line = Path::line(
            Point::new(Abs::pt(10.0), Abs::pt(20.0)),
            Point::new(Abs::pt(30.0), Abs::pt(20.0)),
        );
        let render = |cap: LineCap| {
            let mut canvas = Canvas::new(40, 40);
            canvas.stroke_path(
                &line,
                Transform::IDENTITY,
                &Stroke::new(Abs::pt(6.0)).with_cap(cap),
                &Paint::solid(Color::WHITE),
                None,
            );
            canvas.pixels().iter().map(|c| c.a).sum::<f32>()
        };
        let butt = render(LineCap::Butt);
        // Square adds a half-width block at each end: 2 * 3 * 6 = 36.
        assert!((render(LineCap::Square) - butt - 36.0).abs() < 1.0);
        // Round adds two half-discs, i.e. one full circle of radius 3.
        let round_extra = render(LineCap::Round) - butt;
        let expected = std::f32::consts::PI * 9.0;
        assert!((round_extra - expected).abs() < 1.0, "round added {round_extra}");
    }

    #[test]
    fn transparent_stroke_does_not_double_composite_at_overlaps() {
        // Stamps overlap by construction. If the fill counted them twice, the
        // corner would come out darker than the rest of the stroke.
        let mut path = Path::builder();
        path.move_to(Point::new(Abs::pt(10.0), Abs::pt(40.0)));
        path.line_to(Point::new(Abs::pt(10.0), Abs::pt(10.0)));
        path.line_to(Point::new(Abs::pt(40.0), Abs::pt(10.0)));
        let path = path.finish();

        let mut canvas = Canvas::filled(50, 50, Color::WHITE);
        canvas.stroke_path(
            &path,
            Transform::IDENTITY,
            &Stroke::new(Abs::pt(8.0)),
            &Paint::solid(Color::BLACK.with_alpha(0.5)),
            None,
        );
        let straight = canvas.pixel(10, 25);
        let corner = canvas.pixel(10, 10);
        assert!(
            straight.approx_eq(corner, 1e-4),
            "overlap composited twice: straight {straight:?} vs corner {corner:?}"
        );
    }

    #[test]
    fn zero_sized_canvas_is_harmless() {
        let mut canvas = Canvas::new(0, 0);
        canvas.fill_rect(
            rect(0.0, 0.0, 10.0, 10.0),
            Transform::IDENTITY,
            &Paint::solid(Color::WHITE),
        );
        assert_eq!(canvas.pixels().len(), 0);
    }
}
