//! What a deck's own pointer looks like.
//!
//! The pointer over a slide is the system's arrow, whatever the machine has
//! made it: its user's colour and size on Windows (Settings, Accessibility,
//! Mouse pointer), AppKit's on a Mac. Over a projected slide that arrow is
//! small, white on a white page, and the room cannot see what is being pointed
//! at. A deck can bring its own instead (`Deck::pointer`): the regular arrow,
//! drawn by the window from a look ([`PointerLook::sprite`]) at the screen's
//! scale, as the deck's own crosshair is (`crate::crosshair`), so a deck with a
//! pink pointer has one on any machine.
//!
//! It is only the *regular* pointer. A crosshair over joined plots, a pointer
//! hidden under the light, and everything outside the slide -- the title bar,
//! the edges a window is resized by -- are as they were.

use crate::crosshair::Sprite;

/// The look of the regular arrow pointer: its size, how wide its outline is,
/// and the colours of its two parts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PointerLook {
    /// How many times the system's regular pointer at 100 % it is: 1 is
    /// twelve logical pixels wide and nineteen tall, tip to tail; 2 twice that,
    /// outline and all. No more than fits in 256 pixels, the largest pointer
    /// Windows draws; a scale that is not a positive number is no pointer, and
    /// the system's arrow stays.
    pub scale: f32,
    /// How wide the outline is, inside the arrow's edge, in logical pixels at
    /// scale 1 (so twice as wide at scale 2).
    pub outline: f32,
    /// The colour inside the outline, red, green, blue and alpha.
    pub core_rgba: [u8; 4],
    /// The outline's colour.
    pub outline_rgba: [u8; 4],
}

impl Default for PointerLook {
    /// Windows' standard arrow, which is what a machine that has not chosen a
    /// pointer shows: white, outlined in black, at its regular size.
    fn default() -> Self {
        Self {
            scale: 1.0,
            outline: 1.0,
            core_rgba: [255, 255, 255, 255],
            outline_rgba: [0, 0, 0, 255],
        }
    }
}

/// The arrow's edge at scale 1, in logical pixels from its tip, down being
/// positive: Windows' regular arrow, read off its picture at 100 % and drawn
/// as lines. A tip a pixel wide, so the pixel the pointer *is* is wholly
/// covered; the right edge at forty-five degrees down to the wing; the tail
/// slanting off at one across for two down; the foot of the left edge back up
/// at forty-five degrees to where the tail leaves it; and the left edge
/// straight, on a pixel's edge, so it is crisp at every whole scale.
const ARROW: [(f64, f64); 9] = [
    (0.0, 0.0),
    (1.0, 0.0),
    (12.0, 11.0),
    (12.0, 12.0),
    (7.5, 12.0),
    (10.5, 18.0),
    (7.0, 19.0),
    (25.0 / 6.0, 40.0 / 3.0),
    (0.0, 17.5),
];

/// How tall [`ARROW`] is, tip to tail, in logical pixels at scale 1.
const HEIGHT: f64 = 19.0;

/// The side of the largest picture a pointer is drawn in.
const LARGEST: f64 = 256.0;

/// Samples across and down each pixel, for its share of core and of outline.
const SAMPLES: usize = 4;

impl PointerLook {
    /// The arrow as a picture, for the pointer itself: square, as system
    /// pointers are, with the arrow in its top left corner and its tip on the
    /// hot spot, (0, 0). Rows top to bottom, four bytes a pixel in **straight**
    /// (not premultiplied) alpha, at `per_point` pixels to the logical pixel.
    ///
    /// Each pixel is covered by the share of it inside the arrow, and that
    /// share is outline within [`PointerLook::outline`] of the edge and core
    /// further in. A look whose scale is not a positive number has no picture
    /// (a sprite of size 0), which no window can make a pointer of.
    pub fn sprite(&self, per_point: f64) -> Sprite {
        let scale = f64::from(self.scale) * per_point;
        if !(scale.is_finite() && scale > 0.0) {
            return Sprite { size: 0, rgba: Vec::new(), hotspot: (0, 0) };
        }
        // Pixels to the arrow's logical pixel at scale 1.
        let k = scale.min(LARGEST / HEIGHT);
        let size = ((HEIGHT * k).ceil() as usize).clamp(1, LARGEST as usize);
        let outline = f64::from(self.outline).max(0.0);
        let width = ((12.0 * k).ceil() as usize).min(size);
        let unit = |c: u8| f64::from(c) / 255.0;
        let (core_a, edge_a) = (unit(self.core_rgba[3]), unit(self.outline_rgba[3]));
        let mut rgba = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..width {
                let (mut core, mut edge) = (0usize, 0usize);
                for j in 0..SAMPLES {
                    for i in 0..SAMPLES {
                        let at =
                            |p: usize, s: usize| (p as f64 + (s as f64 + 0.5) / SAMPLES as f64) / k;
                        let q = (at(x, i), at(y, j));
                        if inside(q) {
                            if to_the_edge(q) < outline {
                                edge += 1;
                            } else {
                                core += 1;
                            }
                        }
                    }
                }
                if core + edge == 0 {
                    continue;
                }
                let n = (SAMPLES * SAMPLES) as f64;
                let (core, edge) = (core as f64 / n * core_a, edge as f64 / n * edge_a);
                let alpha = core + edge;
                if alpha <= 0.0 {
                    continue;
                }
                let channel = |i: usize| {
                    let premultiplied =
                        unit(self.core_rgba[i]) * core + unit(self.outline_rgba[i]) * edge;
                    (premultiplied / alpha * 255.0).round().clamp(0.0, 255.0) as u8
                };
                let at = (y * size + x) * 4;
                rgba[at..at + 4].copy_from_slice(&[
                    channel(0),
                    channel(1),
                    channel(2),
                    (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
                ]);
            }
        }
        Sprite { size, rgba, hotspot: (0, 0) }
    }
}

/// Whether a point, in logical pixels from the tip at scale 1, is inside the
/// arrow: an odd number of its edges cross the line from it to the right.
fn inside((x, y): (f64, f64)) -> bool {
    let mut crossings = false;
    for (n, &(x0, y0)) in ARROW.iter().enumerate() {
        let (x1, y1) = ARROW[(n + 1) % ARROW.len()];
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
            crossings = !crossings;
        }
    }
    crossings
}

/// How far a point is from the arrow's nearest edge, in the same units.
fn to_the_edge((x, y): (f64, f64)) -> f64 {
    let mut nearest = f64::INFINITY;
    for (n, &(x0, y0)) in ARROW.iter().enumerate() {
        let (x1, y1) = ARROW[(n + 1) % ARROW.len()];
        let (dx, dy) = (x1 - x0, y1 - y0);
        let along = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let (ex, ey) = (x0 + along * dx - x, y0 + along * dy - y);
        nearest = nearest.min((ex * ex + ey * ey).sqrt());
    }
    nearest
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINK: [u8; 4] = [255, 0, 191, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    fn pink() -> PointerLook {
        PointerLook { core_rgba: PINK, outline_rgba: BLACK, ..PointerLook::default() }
    }

    fn pixel(sprite: &Sprite, x: usize, y: usize) -> [u8; 4] {
        let i = (y * sprite.size + x) * 4;
        [sprite.rgba[i], sprite.rgba[i + 1], sprite.rgba[i + 2], sprite.rgba[i + 3]]
    }

    #[test]
    fn the_standard_arrow_is_the_systems_size_with_its_tip_on_the_hot_spot() {
        // At 100 %: nineteen pixels square, as tall as the arrow; what shows is twelve across and nineteen down,
        // and the pixel the pointer is, top left, is outline and wholly covered.
        let sprite = PointerLook::default().sprite(1.0);
        assert_eq!((sprite.size, sprite.hotspot), (19, (0, 0)));
        assert_eq!(sprite.rgba.len(), 19 * 19 * 4);
        assert_eq!(pixel(&sprite, 0, 0), BLACK, "the tip, at the hot spot");
        let shows = |x: usize, y: usize| pixel(&sprite, x, y)[3] > 0;
        let across = (0..19).filter(|&x| (0..19).any(|y| shows(x, y))).max();
        let down = (0..19).filter(|&y| (0..19).any(|x| shows(x, y))).max();
        assert_eq!((across, down), (Some(11), Some(18)), "twelve by nineteen");
        // The left edge is a pixel of outline with the core beside it, all the way down the wing.
        for y in 3..12 {
            assert_eq!(pixel(&sprite, 0, y), BLACK, "the left edge at {y}");
            assert_eq!(pixel(&sprite, 1, y), WHITE, "the core beside it at {y}");
        }
        assert_eq!(pixel(&sprite, 3, 8), WHITE, "inside the wing");
        assert_eq!(pixel(&sprite, 11, 2)[3], 0, "past the right edge");
        assert_eq!(pixel(&sprite, 0, 18)[3], 0, "below the foot");
        assert_eq!(pixel(&sprite, 18, 0)[3], 0, "the far corner");
    }

    #[test]
    fn a_pink_arrow_is_pink_inside_and_outlined_all_round() {
        // At 200 %: the outline two pixels wide inside the edge, the core pink within it.
        let sprite = pink().sprite(2.0);
        assert_eq!((sprite.size, sprite.hotspot), (38, (0, 0)));
        for (x, y) in [(0, 0), (1, 1), (0, 1)] {
            assert_eq!(pixel(&sprite, x, y), BLACK, "the tip at {x}, {y}");
        }
        for y in 6..24 {
            assert_eq!(pixel(&sprite, 0, y), BLACK, "outline at the left edge, {y}");
            assert_eq!(pixel(&sprite, 1, y), BLACK, "two pixels of it, {y}");
            assert_eq!(pixel(&sprite, 2, y), PINK, "and the core inside, {y}");
        }
        assert_eq!(pixel(&sprite, 6, 16), PINK, "the middle of the wing");
        // Along the right edge, which is diagonal: from outside in, nothing, then outline, then core.
        let row = 16;
        let first = (0..38).rev().find(|&x| pixel(&sprite, x, row)[3] > 0).expect("the row shows");
        assert_eq!(pixel(&sprite, first + 1, row)[3], 0);
        assert_eq!(pixel(&sprite, first - 1, row), BLACK, "outline inside the right edge");
        assert_eq!(pixel(&sprite, first - 5, row), PINK, "then the core");
        // The tail, at 300 % where its core is several pixels wide: pink down its middle, outlined on both sides.
        let tail = pink().sprite(3.0);
        assert_eq!(pixel(&tail, 22, 47), PINK, "the middle of the tail");
        // Its edges are only partly covered, so their colour is the outline's, at whatever alpha.
        let row: Vec<[u8; 4]> =
            (14..30).map(|x| pixel(&tail, x, 47)).filter(|p| p[3] > 0).collect();
        assert_eq!(
            row.first().map(|p| [p[0], p[1], p[2]]),
            Some([0, 0, 0]),
            "outlined on its left"
        );
        assert_eq!(row.last().map(|p| [p[0], p[1], p[2]]), Some([0, 0, 0]), "and on its right");
    }

    #[test]
    fn twice_the_scale_is_the_arrow_a_screen_at_twice_the_density_draws() {
        let big = PointerLook { scale: 2.0, ..pink() };
        assert_eq!(big.sprite(1.0), pink().sprite(2.0), "outline and all");
        assert_eq!(big.sprite(1.25).size, 48, "at 125 %, 19 by 2.5 pixels, rounded up");
        assert_eq!(
            PointerLook { scale: 100.0, ..pink() }.sprite(2.0).size,
            256,
            "no more than the largest pointer"
        );
    }

    #[test]
    fn a_translucent_core_keeps_its_colour_in_straight_alpha() {
        let look = PointerLook {
            core_rgba: [255, 0, 191, 128],
            outline_rgba: [0, 0, 0, 0],
            ..PointerLook::default()
        };
        let sprite = look.sprite(1.0);
        assert_eq!(pixel(&sprite, 3, 8), [255, 0, 191, 128], "straight, not darkened by its alpha");
        assert_eq!(pixel(&sprite, 0, 8)[3], 0, "an outline with no alpha shows nothing");
    }

    #[test]
    fn a_scale_that_is_no_size_is_no_picture() {
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let sprite = PointerLook { scale, ..pink() }.sprite(1.0);
            assert_eq!(sprite.size, 0, "{scale}");
            assert!(sprite.rgba.is_empty(), "{scale}");
        }
        assert_eq!(pink().sprite(0.0).size, 0, "nor a screen with no pixels");
        let fat = PointerLook { outline: f32::NAN, ..pink() }.sprite(1.0);
        assert_eq!(pixel(&fat, 3, 8), PINK, "an outline that is no width is none");
    }
}
