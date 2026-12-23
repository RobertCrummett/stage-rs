//! Large shapes tessellated in an earlier frame, kept to be drawn again.
//!
//! Everything [`crate::execute`] draws is flattened, stroked and fanned into
//! triangles on the processor, on every frame, because the vertex buffer is
//! written afresh each one. For most of a slide that is the right trade: a
//! glyph is a few dozen vertices and costs less to make again than to look up.
//! A plotted survey is not. On the survey talk's slide 23 the overview's
//! flight lines are two shapes and four hundred thousand vertices, and a zoom
//! of the close-up beside it -- which lowers the overview again only to move
//! the box on it -- made all of them again on every frame: most of the GPU
//! worker's 30 to 70 ms there, for lines that had not moved.
//!
//! So a large shape's vertices are kept, and a shape that comes back the same
//! is queued from them ([`crate::device::Device::queue_built`]) instead of
//! being made again.
//!
//! # The same means every input, bit for bit
//!
//! A shape's vertices are a function of its path, its transform to device
//! pixels, its fill and stroke as they reach the device (colour with opacity
//! folded in, rule, width, caps, joins, miter limit), and the size of the
//! target, which places a pixel in clip space. All of those are the key, and a
//! hit is compared in full -- every point of the path to the bit -- not
//! trusted to a hash. So a kept shape is exactly the vertices making it again
//! would give, which is what lets this be a cache rather than an
//! approximation: the picture cannot change.
//!
//! What is *not* kept is a shape whose transform moved, so a camera pan or a
//! zoom of the plot itself still makes its own geometry again. Keeping that
//! would mean tessellating in the path's own space and applying the view as a
//! transform, which is not exact for a stroke (its width is in device pixels)
//! and was not needed.
//!
//! # Only what stays
//!
//! A shape is kept when it is drawn the same in a frame and the one after, not
//! the first time it is drawn. Every line of a plot being zoomed is new on
//! every frame, and copying each one into the cache on its way to a frame that
//! will never ask for it again would be the cost this exists to remove, paid
//! for nothing. Nor is a view come back to after a while: a drag that returns
//! over the ground it covered would otherwise copy every line on the way back.

use std::collections::HashMap;

use stage_core::{Paint, Path, Stroke, Transform};

use crate::device::{Coverage, Written};
use crate::pipeline::Vertex;

/// The fewest path points a shape needs before it is worth keeping.
///
/// Below it -- glyphs, markers, a plot's frame and ticks -- making the
/// vertices again costs about what finding them would.
pub const KEPT_FROM: usize = 256;

/// The most vertices kept at once, 32 MB of them.
///
/// Enough for the survey talk's heaviest slide twice over. Past it the shapes
/// used longest ago go first.
pub const MOST_KEPT: usize = 1 << 20;

/// How many shapes are remembered as seen once, waiting to be seen again.
const MOST_SIGHTED: usize = 4096;

/// How many lists back a shape can have been seen and still be kept when it is
/// seen again.
///
/// A frame is the slide's list and then an overlay's or two, and only lists
/// that hold a large shape count (`Tessellations::count_list`), so this is a
/// frame or two whatever is drawn over the slide.
const RECENT: u64 = 3;

/// What a shape's vertices are made from, besides its path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Key {
    hash: u64,
    rest: [u64; 15],
}

impl Key {
    /// The key for a shape, or `None` for one too small to keep.
    ///
    /// `fill` and `stroke` as they reach the device, with opacity folded in;
    /// `size` the target's.
    pub(crate) fn of(
        path: &Path,
        transform: Transform,
        fill: Option<Paint>,
        stroke: Option<(Stroke, Paint)>,
        size: (u32, u32),
    ) -> Option<Self> {
        if path.points().len() < KEPT_FROM {
            return None;
        }
        let colour = |paint: Paint| {
            let c = paint.effective_color();
            [c.r, c.g, c.b, c.a].map(|v| u64::from(v.to_bits()))
        };
        let mut rest = [0u64; 15];
        rest[..6].copy_from_slice(&[
            transform.a.to_bits(),
            transform.b.to_bits(),
            transform.c.to_bits(),
            transform.d.to_bits(),
            transform.e.to_pt().to_bits(),
            transform.f.to_pt().to_bits(),
        ]);
        rest[6] = (u64::from(size.0) << 32) | u64::from(size.1);
        if let Some(paint) = fill {
            let [r, g, b, a] = colour(paint);
            rest[7] = 1 + paint.fill_rule as u64;
            rest[8] = (r << 32) | g;
            rest[9] = (b << 32) | a;
        }
        if let Some((stroke, paint)) = stroke {
            let [r, g, b, a] = colour(paint);
            rest[10] = 1 + ((stroke.cap as u64) << 8) + ((stroke.join as u64) << 16);
            rest[11] = stroke.width.to_pt().to_bits();
            rest[12] = stroke.miter_limit.to_bits();
            rest[13] = (r << 32) | g;
            rest[14] = (b << 32) | a;
        }
        let mut hash = Mix::default();
        rest.iter().for_each(|&word| hash.add(word));
        path.verbs().iter().for_each(|&verb| hash.add(verb as u64));
        for point in path.points() {
            hash.add(point.x.to_pt().to_bits());
            hash.add(point.y.to_pt().to_bits());
        }
        Some(Self { hash: hash.0, rest })
    }
}

/// A multiply-and-rotate hash over words: a key is hashed once a frame over
/// every point of a large path, so it has to be cheap, and a collision costs
/// only a full comparison that fails.
#[derive(Default)]
struct Mix(u64);

impl Mix {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// One pass of a kept shape: its vertices as [`crate::device::Device::queue`]
/// wrote them.
#[derive(Debug)]
pub(crate) struct Built {
    pub vertices: Vec<Vertex>,
    /// How many of `vertices` are the stencil fan; the rest are the cover.
    pub stencil: usize,
    pub rule: Coverage,
}

impl Built {
    /// A copy of what was just queued.
    pub(crate) fn of(written: Written, vertices: &[Vertex], rule: Coverage) -> Self {
        Self { vertices: vertices.to_vec(), stencil: written.stencil, rule }
    }
}

/// A kept shape: its fill and its stroke, each what the device queued for it,
/// or nothing where nothing was.
#[derive(Debug, Default)]
pub(crate) struct Shape {
    pub fill: Option<Built>,
    pub stroke: Option<Built>,
    /// Whether the stroke had no geometry (`Executed::stroked`).
    pub stroke_drew_nothing: bool,
}

impl Shape {
    fn vertices(&self) -> usize {
        [&self.fill, &self.stroke].into_iter().flatten().map(|built| built.vertices.len()).sum()
    }
}

struct Entry {
    key: Key,
    /// The path the vertices were made from, compared point by point on a hit.
    path: Path,
    shape: Shape,
    /// When it was last drawn, by [`Tessellations::clock`].
    used: u64,
}

/// The kept shapes, and those seen once.
#[derive(Default)]
pub struct Tessellations {
    kept: HashMap<u64, Entry>,
    /// Hashes of shapes drawn and not kept, with the list each was drawn in,
    /// so that the same shape in a list soon after is known.
    sighted: HashMap<u64, u64>,
    /// How many vertices `kept` holds.
    vertices: usize,
    /// Counts lookups, for which kept shape was used longest ago.
    clock: u64,
    /// Counts the lists that have looked up a shape.
    lists: u64,
    /// Whether the list being drawn has been counted in `lists`.
    counted: bool,
}

impl std::fmt::Debug for Tessellations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tessellations")
            .field("shapes", &self.kept.len())
            .field("vertices", &self.vertices)
            .finish_non_exhaustive()
    }
}

impl Tessellations {
    /// None kept.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many shapes are kept, and how many vertices they hold.
    #[must_use]
    pub fn held(&self) -> (usize, usize) {
        (self.kept.len(), self.vertices)
    }

    /// Begins a list: the shapes looked up from here on are drawn after the
    /// ones before.
    pub(crate) fn begin_list(&mut self) {
        self.counted = false;
    }

    /// Counts the list being drawn, once, on its first large shape.
    fn count_list(&mut self) {
        if !self.counted {
            self.counted = true;
            self.lists += 1;
        }
    }

    /// The kept shape this is, if it is one.
    pub(crate) fn get(&mut self, key: &Key, path: &Path) -> Option<&Shape> {
        self.count_list();
        self.clock += 1;
        let entry = self.kept.get_mut(&key.hash)?;
        let same = entry.key == *key
            && entry.path.verbs() == path.verbs()
            && entry.path.points().len() == path.points().len()
            && entry.path.points().iter().zip(path.points()).all(|(a, b)| {
                a.x.to_pt().to_bits() == b.x.to_pt().to_bits()
                    && a.y.to_pt().to_bits() == b.y.to_pt().to_bits()
            });
        if !same {
            return None;
        }
        entry.used = self.clock;
        Some(&entry.shape)
    }

    /// Whether a shape not kept should be kept once it is drawn: whether it
    /// was drawn the same in one of the last few lists.
    ///
    /// Remembers it as seen in this one when it was not.
    pub(crate) fn wanted(&mut self, key: &Key) -> bool {
        self.count_list();
        let now = self.lists;
        if let Some(&then) = self.sighted.get(&key.hash)
            && then < now
            && now - then <= RECENT
        {
            self.sighted.remove(&key.hash);
            return true;
        }
        // Shapes that change every frame are each seen once, so this would
        // grow without bound; what was seen too long ago to count is forgotten.
        if self.sighted.len() >= MOST_SIGHTED {
            self.sighted.retain(|_, then| now - *then <= RECENT);
        }
        self.sighted.insert(key.hash, now);
        false
    }

    /// Keeps a shape that has just been drawn, making room by forgetting those
    /// used longest ago.
    pub(crate) fn keep(&mut self, key: Key, path: &Path, shape: Shape) {
        let size = shape.vertices();
        if size > MOST_KEPT {
            return;
        }
        if let Some(old) = self.kept.remove(&key.hash) {
            self.vertices -= old.shape.vertices();
        }
        if self.vertices + size > MOST_KEPT {
            let mut by_age: Vec<(u64, u64)> =
                self.kept.iter().map(|(hash, entry)| (entry.used, *hash)).collect();
            by_age.sort_unstable();
            for (_, hash) in by_age {
                if self.vertices + size <= MOST_KEPT {
                    break;
                }
                if let Some(old) = self.kept.remove(&hash) {
                    self.vertices -= old.shape.vertices();
                }
            }
        }
        self.clock += 1;
        self.vertices += size;
        self.kept.insert(key.hash, Entry { key, path: path.clone(), shape, used: self.clock });
    }

    /// Forgets every kept shape, and every shape seen.
    pub fn clear(&mut self) {
        self.kept.clear();
        self.sighted.clear();
        self.vertices = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{Abs, Color, Point};

    fn zigzag(points: usize, lift: f64) -> Path {
        let mut builder = Path::builder();
        for i in 0..points {
            let at = Point::new(Abs::pt(i as f64), Abs::pt(lift + (i % 2) as f64));
            if i == 0 {
                builder.move_to(at)
            } else {
                builder.line_to(at)
            };
        }
        builder.finish()
    }

    fn key(path: &Path) -> Key {
        let stroke = (Stroke::new(Abs::pt(1.0)), Paint::solid(Color::WHITE));
        Key::of(path, Transform::IDENTITY, None, Some(stroke), (640, 480)).expect("large enough")
    }

    fn shape(vertices: usize) -> Shape {
        let vertex = Vertex::at(0.0, 0.0, (640, 480), [1.0; 4]);
        Shape {
            stroke: Some(Built {
                vertices: vec![vertex; vertices],
                stencil: vertices - 6,
                rule: Coverage::Union,
            }),
            ..Shape::default()
        }
    }

    #[test]
    fn a_small_shape_has_no_key() {
        let stroke = (Stroke::new(Abs::pt(1.0)), Paint::solid(Color::WHITE));
        let small = zigzag(KEPT_FROM - 1, 0.0);
        assert!(Key::of(&small, Transform::IDENTITY, None, Some(stroke), (640, 480)).is_none());
    }

    #[test]
    fn a_shape_is_kept_when_it_is_drawn_the_same_in_the_next_list() {
        let mut kept = Tessellations::new();
        let path = zigzag(300, 0.0);
        let key = key(&path);
        kept.begin_list();
        assert!(kept.get(&key, &path).is_none());
        assert!(!kept.wanted(&key), "the first time is only a sighting");
        assert!(!kept.wanted(&key), "and so is the same shape twice in one list");
        kept.begin_list();
        assert!(kept.get(&key, &path).is_none());
        assert!(kept.wanted(&key), "the next list's is a shape that stayed");
        kept.keep(key, &path, shape(60));
        kept.begin_list();
        assert_eq!(kept.get(&key, &path).map(Shape::vertices), Some(60));
    }

    #[test]
    fn a_shape_come_back_to_after_a_while_is_not_kept() {
        // A drag out and back over the same ground draws each view twice, far
        // apart: copying every line on the way back would cost more than it
        // saved.
        let mut kept = Tessellations::new();
        let path = zigzag(300, 0.0);
        let key = key(&path);
        kept.begin_list();
        assert!(kept.get(&key, &path).is_none());
        assert!(!kept.wanted(&key));
        for lift in 1..=RECENT {
            kept.begin_list();
            let other = zigzag(300, lift as f64);
            assert!(kept.get(&self::key(&other), &other).is_none());
            assert!(!kept.wanted(&self::key(&other)));
        }
        kept.begin_list();
        assert!(kept.get(&key, &path).is_none());
        assert!(!kept.wanted(&key), "seen {} lists ago", RECENT + 1);

        // And a list that draws no large shape does not count against one.
        kept.begin_list();
        kept.begin_list();
        assert!(kept.get(&key, &path).is_none());
        assert!(kept.wanted(&key), "the list before that drew one counts");
    }

    #[test]
    fn anything_that_changes_the_vertices_changes_the_key() {
        let path = zigzag(300, 0.0);
        let stroke =
            |width: f64, colour: Color| Some((Stroke::new(Abs::pt(width)), Paint::solid(colour)));
        let base = Key::of(&path, Transform::IDENTITY, None, stroke(1.0, Color::WHITE), (640, 480));
        let others = [
            Key::of(
                &zigzag(300, 0.5),
                Transform::IDENTITY,
                None,
                stroke(1.0, Color::WHITE),
                (640, 480),
            ),
            Key::of(
                &path,
                Transform::translate(Abs::pt(0.25), Abs::ZERO),
                None,
                stroke(1.0, Color::WHITE),
                (640, 480),
            ),
            Key::of(&path, Transform::IDENTITY, None, stroke(1.5, Color::WHITE), (640, 480)),
            Key::of(&path, Transform::IDENTITY, None, stroke(1.0, Color::BLACK), (640, 480)),
            Key::of(
                &path,
                Transform::IDENTITY,
                Some(Paint::solid(Color::WHITE)),
                stroke(1.0, Color::WHITE),
                (640, 480),
            ),
            Key::of(&path, Transform::IDENTITY, None, stroke(1.0, Color::WHITE), (640, 481)),
            Key::of(
                &path,
                Transform::IDENTITY,
                None,
                Some((
                    Stroke::new(Abs::pt(1.0)).with_join(stage_core::LineJoin::Round),
                    Paint::solid(Color::WHITE),
                )),
                (640, 480),
            ),
        ];
        for other in others {
            assert_ne!(base, other);
        }
    }

    #[test]
    fn a_hit_is_the_same_path_point_for_point_not_merely_the_same_hash() {
        // Two paths given one key, as a collision would: the second must not
        // be handed the first one's vertices.
        let mut kept = Tessellations::new();
        let path = zigzag(300, 0.0);
        let moved = zigzag(300, 1e-9);
        let key = key(&path);
        kept.keep(key, &path, shape(60));
        assert!(kept.get(&key, &moved).is_none());
        assert!(kept.get(&key, &path).is_some());
    }

    #[test]
    fn past_the_budget_the_shape_used_longest_ago_goes() {
        let mut kept = Tessellations::new();
        let paths: Vec<Path> = (0..3).map(|i| zigzag(300, f64::from(i))).collect();
        let third = MOST_KEPT / 3 + 1;
        kept.keep(key(&paths[0]), &paths[0], shape(third));
        kept.keep(key(&paths[1]), &paths[1], shape(third));
        // The first is used again, so the second is now the oldest.
        assert!(kept.get(&key(&paths[0]), &paths[0]).is_some());
        kept.keep(key(&paths[2]), &paths[2], shape(third));
        assert!(kept.get(&key(&paths[0]), &paths[0]).is_some());
        assert!(kept.get(&key(&paths[1]), &paths[1]).is_none());
        assert!(kept.get(&key(&paths[2]), &paths[2]).is_some());
        assert!(kept.held().1 <= MOST_KEPT);

        // And one larger than the whole budget is never kept at all.
        let huge = zigzag(400, 9.0);
        kept.keep(key(&huge), &huge, shape(MOST_KEPT + 1));
        assert!(kept.get(&key(&huge), &huge).is_none());
    }
}
