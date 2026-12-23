//! What the system's crosshair pointer looks like (§25).
//!
//! Over a plot that shows the same ground as others, the pointer is the
//! system's crosshair, and each of the others draws a cross where the pointer
//! is in its own units. The two have to look the same: the drawn one is read
//! as the pointer's twin, and a twin that is a different size or colour reads
//! as something else. So the drawn cross is made from the real pointer's
//! measurements -- how far its arms reach, how thick its core and its outline
//! are, and their colours -- in logical pixels, which the caller multiplies by
//! the window's scale to land on the same physical size.
//!
//! On Windows they are read from the system's own `IDC_CROSS` when asked,
//! which is the only way to match it: the pointer's colour and size are the
//! user's to choose (Settings, Accessibility, Mouse pointer), and a machine
//! that has chosen a pink pointer has a pink crosshair. macOS draws one
//! crosshair, measured once ([`CrosshairLook::MAC`]).
//!
//! Or a deck says what its crosshair is (`Deck::crosshair`), and then nothing
//! is read: the pointer itself is drawn from the look ([`CrosshairLook::sprite`])
//! as the crosses are ([`CrosshairLook::bars`]), on either system, so a deck
//! with a pink crosshair has one on a Mac too.

/// The look of a crosshair pointer, in logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CrosshairLook {
    /// From the centre to the end of each arm's core.
    pub reach: f32,
    /// How wide the core is.
    pub core: f32,
    /// How wide the outline is, on each side of the core and past each end.
    pub outline: f32,
    /// The core's colour, red, green, blue and alpha.
    pub core_rgba: [u8; 4],
    /// The outline's colour.
    pub outline_rgba: [u8; 4],
}

impl Default for CrosshairLook {
    /// Windows' standard crosshair, which is what a machine that has not
    /// chosen a pointer colour shows: black, outlined in white.
    fn default() -> Self {
        Self {
            reach: 8.5,
            core: 1.0,
            outline: 1.0,
            core_rgba: [0, 0, 0, 255],
            outline_rgba: [255, 255, 255, 255],
        }
    }
}

impl CrosshairLook {
    /// macOS's `NSCursor crosshairCursor`, measured from its image (24 by 24
    /// points, hot spot at 11, 11; read on an M2 under macOS 15): a one-point
    /// core in near-black, (35, 32, 32), its arms reaching 6.5 points from
    /// the centre, outlined by a point of white. Its faint drop shadow is
    /// left out: a shadow on a plot reads as a mark on the data.
    pub const MAC: Self = Self {
        reach: 6.5,
        core: 1.0,
        outline: 1.0,
        core_rgba: [35, 32, 32, 255],
        outline_rgba: [255, 255, 255, 255],
    };

    /// Measures a crosshair from its picture: `rgba` is `width` by `height`
    /// pixels, rows top to bottom, four bytes each; `hotspot` is where its
    /// arms cross; `pixels_per_point` is how many of its pixels make a
    /// logical pixel (2 for a picture made for 200 %).
    ///
    /// The core is the colour at the hot spot. Along the hot spot's row it
    /// reaches as far as that colour does; across the middle of one arm it is
    /// as wide as that colour is; and the outline is whatever opaque colour
    /// lies beyond the core, as far as it goes. `None` for a picture with no
    /// opaque core at its hot spot.
    pub fn from_image(
        width: usize,
        height: usize,
        rgba: &[u8],
        hotspot: (usize, usize),
        pixels_per_point: f32,
    ) -> Option<Self> {
        if rgba.len() < width * height * 4 || pixels_per_point <= 0.0 {
            return None;
        }
        let pixel = |x: isize, y: isize| -> Option<[u8; 4]> {
            if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
                return None;
            }
            let at = (y as usize * width + x as usize) * 4;
            Some([rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]])
        };
        let opaque = |p: Option<[u8; 4]>| p.is_some_and(|p| p[3] >= 128);
        let (hx, hy) = (hotspot.0 as isize, hotspot.1 as isize);
        let core = pixel(hx, hy).filter(|p| p[3] >= 128)?;
        let like = |p: Option<[u8; 4]>| {
            p.is_some_and(|p| {
                p[3] >= 128
                    && (0..3).map(|i| (i32::from(p[i]) - i32::from(core[i])).abs()).sum::<i32>()
                        < 60
            })
        };
        // How far a run of pixels goes from a start, one step at a time.
        let run = |mut x: isize,
                   mut y: isize,
                   dx: isize,
                   dy: isize,
                   keep: &dyn Fn(Option<[u8; 4]>) -> bool| {
            let mut n = 0;
            while keep(pixel(x + dx, y + dy)) {
                x += dx;
                y += dy;
                n += 1;
            }
            (n, x, y)
        };
        // Along the row: the core from end to end.
        let (right, rx, _) = run(hx, hy, 1, 0, &like);
        let (left, _, _) = run(hx, hy, -1, 0, &like);
        let length = (right + left + 1) as f32;
        // Across the middle of the right arm: the core's width, then the
        // outline beyond it on one side.
        let probe = hx + right / 2;
        let (up, _, top) = run(probe, hy, 0, -1, &like);
        let (down, _, _) = run(probe, hy, 0, 1, &like);
        let width_px = (up + down + 1) as f32;
        let beyond = |p: Option<[u8; 4]>| opaque(p) && !like(p);
        let (outline_px, _, _) = run(probe, top, 0, -1, &beyond);
        // The outline's colour: just past the core's edge, or past its end.
        let outline = pixel(probe, top - 1)
            .filter(|p| beyond(Some(*p)))
            .or_else(|| pixel(rx + 1, hy).filter(|p| beyond(Some(*p))))
            .unwrap_or([255, 255, 255, 255]);
        Some(Self {
            reach: length / 2.0 / pixels_per_point,
            core: width_px / pixels_per_point,
            outline: outline_px as f32 / pixels_per_point,
            core_rgba: core,
            outline_rgba: [outline[0], outline[1], outline[2], 255],
        })
        .filter(Self::is_plausible)
    }

    /// Whether this can be a crosshair at all: arms at least two logical
    /// pixels long, a core and an outline each no wider than half an arm.
    ///
    /// A picture whose transparency was lost on the way out of the system --
    /// which `GetDIBits` does to a scaled system pointer, whose mask then calls
    /// every pixel opaque -- measures as an outline as wide as the picture, and
    /// was drawn as a black square at every joined plot (28 October 2026, a
    /// laptop at 125 % with a pointer of size 2). One read on a hot spot that
    /// sits on an arm's edge measures arms one pixel long. Neither is a
    /// crosshair, and the standard one is a better guess than either.
    pub fn is_plausible(&self) -> bool {
        self.reach >= 2.0
            && self.core > 0.0
            && self.core <= self.reach / 2.0
            && self.outline >= 0.0
            && self.outline <= self.reach / 2.0
    }

    /// Where a cross is centred for a point at `v` device pixels, along one
    /// axis: a core an odd number of pixels wide on a pixel's centre, an even
    /// one on the line between two, so either way its edges fall on pixel
    /// edges. `per_point` is pixels to the logical pixel.
    pub fn snap(&self, v: f64, per_point: f64) -> f64 {
        let core = (f64::from(self.core) * per_point).max(1.0);
        if (core.round() as i64) % 2 == 1 { v.floor() + 0.5 } else { v.round() }
    }

    /// The cross about a centre in device pixels, as four bars, each
    /// `[left, top, right, bottom]` with its colour: the outline across, the
    /// outline up, then the core across and the core up over them.
    ///
    /// The one construction both the crosses drawn on joined plots and the
    /// pointer's own picture ([`CrosshairLook::sprite`]) are made from, so a
    /// pointer and its twins cannot come out a half-pixel apart.
    pub fn bars(&self, centre: (f64, f64), per_point: f64) -> [([f64; 4], [u8; 4]); 4] {
        let pixels = |logical: f32| f64::from(logical) * per_point;
        let (reach, core, outline) =
            (pixels(self.reach), pixels(self.core).max(1.0), pixels(self.outline));
        let (cx, cy) = centre;
        let bar = |w: f64, h: f64| [cx - w, cy - h, cx + w, cy + h];
        let (long, wide) = (reach + outline, core / 2.0 + outline);
        [
            (bar(long, wide), self.outline_rgba),
            (bar(wide, long), self.outline_rgba),
            (bar(reach, core / 2.0), self.core_rgba),
            (bar(core / 2.0, reach), self.core_rgba),
        ]
    }

    /// The cross as a picture, for the pointer itself: square, its rows top to
    /// bottom, four bytes a pixel in **straight** (not premultiplied) alpha,
    /// at `per_point` pixels to the logical pixel.
    ///
    /// Painted from [`CrosshairLook::bars`] about the picture's middle, snapped
    /// as the crosses are, each bar covering a pixel by the share of it the bar
    /// covers; the hot spot is the pixel the cross is centred on (or, for an
    /// even core, the one below and right of the line it is centred on).
    pub fn sprite(&self, per_point: f64) -> Sprite {
        let pixels = |logical: f32| f64::from(logical) * per_point;
        let half = (pixels(self.reach) + pixels(self.outline)).ceil().max(1.0) as usize + 1;
        let odd = self.snap(0.25, per_point) == 0.5;
        let (size, middle) =
            if odd { (2 * half + 1, half as f64 + 0.5) } else { (2 * half, half as f64) };
        // Premultiplied while painting, so one bar over another is plain source-over.
        let mut paint = vec![[0.0f64; 4]; size * size];
        for ([left, top, right, bottom], rgba) in self.bars((middle, middle), per_point) {
            let alpha = f64::from(rgba[3]) / 255.0;
            let colour = [0, 1, 2].map(|i| f64::from(rgba[i]) / 255.0 * alpha);
            let rows = top.floor().max(0.0) as usize..(bottom.ceil() as usize).min(size);
            let columns = left.floor().max(0.0) as usize..(right.ceil() as usize).min(size);
            for y in rows {
                let down = (bottom.min(y as f64 + 1.0) - top.max(y as f64)).max(0.0);
                for x in columns.clone() {
                    let across = (right.min(x as f64 + 1.0) - left.max(x as f64)).max(0.0);
                    let cover = down * across;
                    let p = &mut paint[y * size + x];
                    for i in 0..3 {
                        p[i] = colour[i] * cover + p[i] * (1.0 - alpha * cover);
                    }
                    p[3] = alpha * cover + p[3] * (1.0 - alpha * cover);
                }
            }
        }
        let rgba = paint
            .iter()
            .flat_map(|p| {
                let a = p[3];
                let straight = |c: f64| {
                    if a > 0.0 { (c / a * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 }
                };
                [straight(p[0]), straight(p[1]), straight(p[2]), (a * 255.0).round() as u8]
            })
            .collect();
        Sprite { size, rgba, hotspot: (half, half) }
    }
}

/// A pointer drawn as a picture: a crosshair ([`CrosshairLook::sprite`]) or
/// a deck's arrow ([`crate::PointerLook::sprite`]).
#[derive(Clone, PartialEq, Debug)]
pub struct Sprite {
    /// Its width and height, in pixels.
    pub size: usize,
    /// Its pixels, rows top to bottom, red, green, blue and straight alpha.
    pub rgba: Vec<u8>,
    /// The pixel the pointer's position is: across, then down.
    pub hotspot: (usize, usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crosshair picture: a square of `size`, a core `core` pixels wide
    /// whose arms run from `from` to `to` along both axes, outlined by
    /// `outline` pixels all round.
    fn picture(
        size: usize,
        from: usize,
        to: usize,
        core: usize,
        outline: usize,
        ink: [u8; 4],
        edge: [u8; 4],
    ) -> Vec<u8> {
        let mut rgba = vec![0u8; size * size * 4];
        let centre = (from + to).div_ceil(2) - core / 2;
        let mut put = |x: usize, y: usize, c: [u8; 4]| {
            let at = (y * size + x) * 4;
            rgba[at..at + 4].copy_from_slice(&c);
        };
        for (lo, hi, colour, grow) in [(from, to, edge, outline), (from, to, ink, 0)] {
            for a in (lo - grow)..=(hi + grow) {
                for b in (centre - grow)..(centre + core + grow) {
                    put(a, b, colour);
                    put(b, a, colour);
                }
            }
        }
        rgba
    }

    #[test]
    fn a_pink_pointer_at_twice_the_size_is_read_as_it_is_drawn() {
        // What this machine's IDC_CROSS was at 200 %: 64 pixels square, hot
        // spot at 31, 31, a core two pixels wide from 15 to 48, outlined by
        // two pixels of black, in the pink the user chose for the pointer.
        let pink = [255, 0, 191, 255];
        let rgba = picture(64, 15, 48, 2, 2, pink, [0, 0, 0, 255]);
        let look = CrosshairLook::from_image(64, 64, &rgba, (31, 31), 2.0).expect("a crosshair");
        assert_eq!(look.reach, 8.5);
        assert_eq!(look.core, 1.0);
        assert_eq!(look.outline, 1.0);
        assert_eq!(look.core_rgba, pink);
        assert_eq!(look.outline_rgba, [0, 0, 0, 255]);
    }

    #[test]
    fn the_macs_crosshair_measures_as_its_constant_says() {
        // NSCursor's crosshair at one point to the pixel: 24 square, a one-
        // pixel core from 6 to 18, outlined in white.
        let ink = [35, 32, 32, 255];
        let rgba = picture(24, 6, 18, 1, 1, ink, [255, 255, 255, 255]);
        let look = CrosshairLook::from_image(24, 24, &rgba, (12, 12), 1.0).expect("a crosshair");
        assert_eq!(look, CrosshairLook::MAC);
    }

    #[test]
    fn a_picture_whose_transparency_was_lost_is_no_crosshair() {
        // The laptop's pink pointer at 60 pixels, as `GetDIBits` handed it back with no alpha and a mask calling
        // every pixel opaque: the transparent surround reads as opaque black, and the "outline" runs to the
        // picture's edge. Drawn, that was a black square at every joined plot.
        let pink = [255, 0, 191, 255];
        let mut rgba = picture(60, 14, 45, 2, 2, pink, [0, 0, 0, 255]);
        for p in rgba.chunks_mut(4) {
            p[3] = 255;
        }
        assert_eq!(CrosshairLook::from_image(60, 60, &rgba, (29, 29), 1.25), None);
    }

    #[test]
    fn only_a_crosshair_shaped_look_is_plausible() {
        let look = |reach, core, outline| CrosshairLook {
            reach,
            core,
            outline,
            ..CrosshairLook::default()
        };
        assert!(CrosshairLook::default().is_plausible());
        assert!(CrosshairLook::MAC.is_plausible());
        assert!(look(12.0, 1.6, 1.6).is_plausible(), "the laptop's pointer, read whole");
        assert!(!look(12.0, 1.6, 23.2).is_plausible(), "read with its transparency lost: a square");
        assert!(!look(1.0, 2.0, 13.0).is_plausible(), "read on an arm's edge: arms a pixel long");
    }

    #[test]
    fn a_sprite_is_the_cross_its_bars_say() {
        // The standard look at one pixel to the point: a black core one pixel wide reaching 8.5 from a pixel's
        // centre, a pixel of white round it. 23 square, centred on pixel 11.
        let sprite = CrosshairLook::default().sprite(1.0);
        assert_eq!((sprite.size, sprite.hotspot), (23, (11, 11)));
        let at = |x: usize, y: usize| {
            let i = (y * sprite.size + x) * 4;
            [sprite.rgba[i], sprite.rgba[i + 1], sprite.rgba[i + 2], sprite.rgba[i + 3]]
        };
        for (x, y) in [(11, 11), (19, 11), (3, 11), (11, 3), (11, 19)] {
            assert_eq!(at(x, y), [0, 0, 0, 255], "core at {x}, {y}");
        }
        for (x, y) in [(20, 11), (2, 11), (12, 10), (11, 20), (12, 12)] {
            assert_eq!(at(x, y), [255, 255, 255, 255], "outline at {x}, {y}");
        }
        assert_eq!(at(15, 15)[3], 0, "between the arms");
        assert_eq!(at(21, 11)[3], 0, "past the outline's end");
        assert_eq!(at(0, 0)[3], 0, "the corner");
    }

    #[test]
    fn a_sprite_at_twice_the_scale_has_an_even_core_and_straight_alpha() {
        // Two pixels to the point: the core is two pixels wide, so the cross is centred on a pixel edge; a
        // half-transparent core over nothing keeps its colour whole, as a cursor's straight alpha must.
        let look = CrosshairLook {
            core_rgba: [255, 0, 191, 128],
            outline_rgba: [0, 0, 0, 0],
            ..CrosshairLook::default()
        };
        let sprite = look.sprite(2.0);
        assert_eq!(sprite.size % 2, 0);
        // On an arm, away from where the two bars cross (there both cover the pixel, as on the drawn crosses).
        let (hx, hy) = sprite.hotspot;
        let i = (hy * sprite.size + hx + 6) * 4;
        assert_eq!(
            &sprite.rgba[i..i + 4],
            &[255, 0, 191, 128],
            "straight, not darkened by its alpha"
        );
        let above = ((hy - 1) * sprite.size + hx + 6) * 4;
        assert_eq!(sprite.rgba[above + 3], 128, "the other half of the two-pixel core");
        let below = ((hy + 1) * sprite.size + hx + 6) * 4;
        assert_eq!(sprite.rgba[below + 3], 0, "and nothing beyond it");
    }

    #[test]
    fn a_picture_with_nothing_at_its_hot_spot_is_no_crosshair() {
        let rgba = vec![0u8; 32 * 32 * 4];
        assert_eq!(CrosshairLook::from_image(32, 32, &rgba, (15, 15), 1.0), None);
        assert_eq!(
            CrosshairLook::from_image(32, 32, &rgba[..10], (15, 15), 1.0),
            None,
            "too short"
        );
    }
}
