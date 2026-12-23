//! How a slide is fitted to a window that is not its shape.
//!
//! A page is sixteen by nine and a window is whatever somebody dragged it to.
//! When the two agree there is nothing to decide. When they do not, one of the
//! page's dimensions has to give, and which one is a choice:
//!
//! ```text
//!   Width             Height            Page
//!   ┌────────────┐    ┌────────────┐    ┌────────────┐
//!   │▓▓▓▓▓▓▓▓▓▓▓▓│    │  ▓▓▓▓▓▓▓▓  │    │  ▓▓▓▓▓▓▓▓  │   a window wider
//!   │▓▓▓▓▓▓▓▓▓▓▓▓│    │  ▓▓▓▓▓▓▓▓  │    │  ▓▓▓▓▓▓▓▓  │   than the page
//!   └────────────┘    └────────────┘    └────────────┘
//!    the bottom is     all of it,        all of it,
//!    off the window    bars beside       bars beside
//! ```
//!
//! and the other way round for a window taller than the page, where `Width`
//! shows all of it and `Height` loses the sides. `Page` is whichever of the two
//! shows the whole slide, which is what a presenter with a window of an odd
//! shape almost always means.
//!
//! # Where this lives
//!
//! In the frame loop's device transform and nowhere else. A session's viewport
//! is still the page (§4.1: a window of any size shows the same logical page),
//! the camera still works in page units, and a fit is the last thing applied on
//! the way to pixels: a scale and an offset. So nothing a deck says, nothing a
//! step does and nothing `render` or `record` writes depends on it — it is a
//! fact about a window, like the window's size.
//!
//! The camera's reset (`zz`) is unchanged by it and is what the fit is *of*:
//! the reset frames the page, and the fit says how a framed page meets the
//! window.

use stage_core::{Abs, Size, Transform};

/// Which of a page's dimensions is matched to the window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fit {
    /// The page is as wide as the window, and starts at its top.
    ///
    /// The default, and what every presentation did before there was a choice:
    /// a window taller than the page has room under it, and one wider than the
    /// page loses the slide's bottom edge.
    #[default]
    Width,
    /// The page is as tall as the window, centred across it.
    Height,
    /// The whole page, as large as it goes, centred both ways.
    Page,
}

/// Where the page lands in a window: a scale and an offset, in device pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placement {
    /// Device pixels to one page unit.
    pub scale: f64,
    /// Where the page's top-left corner is, in device pixels.
    pub origin: (f64, f64),
}

impl Placement {
    /// The transform from page units to device pixels.
    #[must_use]
    pub fn device(&self) -> Transform {
        Transform::translate(Abs::pt(self.origin.0), Abs::pt(self.origin.1))
            .pre_concat(Transform::uniform_scale(self.scale))
    }
}

impl Fit {
    /// Every fit, in the order a key that cycles would walk them.
    pub const ALL: [Self; 3] = [Self::Width, Self::Height, Self::Page];

    /// The word for it on a command line.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Width => "width",
            Self::Height => "height",
            Self::Page => "page",
        }
    }

    /// What it does, as a presenter would be told.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::Width => "fit: the slide's width",
            Self::Height => "fit: the slide's height",
            Self::Page => "fit: the whole slide",
        }
    }

    /// Reads [`Fit::name`] back.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|fit| fit.name() == word)
    }

    /// Where a page lands in a window of `window` device pixels.
    ///
    /// A window or a page with no area gets a scale of one at the origin
    /// rather than a division by nothing: a minimised window reports zero by
    /// zero, and the frame after it must still be a frame (§34).
    #[must_use]
    pub fn place(self, window: (u32, u32), page: Size) -> Placement {
        let (width, height) = (f64::from(window.0), f64::from(window.1));
        let (across, down) = (page.width.to_pt(), page.height.to_pt());
        if !(width > 0.0 && height > 0.0 && across > 0.0 && down > 0.0) {
            // What the frame loop did before there was a fit, for the one
            // dimension that can still be trusted.
            let scale = if width > 0.0 && across > 0.0 { width / across } else { 1.0 };
            return Placement { scale, origin: (0.0, 0.0) };
        }
        let (by_width, by_height) = (width / across, height / down);
        match self {
            Self::Width => Placement { scale: by_width, origin: (0.0, 0.0) },
            Self::Height => {
                Placement { scale: by_height, origin: ((width - across * by_height) / 2.0, 0.0) }
            }
            Self::Page => {
                let scale = by_width.min(by_height);
                Placement {
                    scale,
                    origin: ((width - across * scale) / 2.0, (height - down * scale) / 2.0),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Size {
        Size::new(Abs::inches(16.0), Abs::inches(9.0))
    }

    /// The page's corners, in device pixels.
    fn corners(placement: Placement) -> ((f64, f64), (f64, f64)) {
        let (w, h) = (page().width.to_pt(), page().height.to_pt());
        (
            placement.origin,
            (placement.origin.0 + w * placement.scale, placement.origin.1 + h * placement.scale),
        )
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_window_the_shape_of_the_page_is_the_same_whatever_the_fit() {
        for fit in Fit::ALL {
            let ((left, top), (right, bottom)) = corners(fit.place((1920, 1080), page()));
            assert!(near(left, 0.0) && near(top, 0.0), "{fit:?}");
            assert!(near(right, 1920.0) && near(bottom, 1080.0), "{fit:?}");
        }
    }

    #[test]
    fn width_is_what_a_presentation_always_did() {
        // Top-left at the origin and the scale from the width alone, whatever
        // the height: the default must not move for anybody who did not ask.
        for height in [300, 1080, 2000] {
            let placement = Fit::Width.place((1920, height), page());
            assert_eq!(placement.origin, (0.0, 0.0));
            assert!(near(placement.scale, 1920.0 / page().width.to_pt()));
        }
    }

    #[test]
    fn in_a_wide_window_the_whole_page_is_shown_and_centred() {
        // Twice as wide as the page's shape: by width the bottom half of the
        // slide is off the window, which is the report this exists for.
        let (_, (_, bottom)) = corners(Fit::Width.place((1920, 540), page()));
        assert!(bottom > 540.0 + 1.0, "by width the bottom falls off: {bottom}");

        for fit in [Fit::Page, Fit::Height] {
            let ((left, top), (right, bottom)) = corners(fit.place((1920, 540), page()));
            assert!(near(top, 0.0) && near(bottom, 540.0), "{fit:?}: all of the height");
            assert!(near(left, 480.0) && near(right, 1440.0), "{fit:?}: centred, with bars");
        }
    }

    #[test]
    fn in_a_tall_window_the_whole_page_is_shown_and_centred() {
        let ((left, top), (right, bottom)) = corners(Fit::Page.place((960, 1080), page()));
        assert!(near(left, 0.0) && near(right, 960.0));
        assert!(near(top, 270.0) && near(bottom, 810.0));

        // By height it fills the window top to bottom and loses its sides.
        let ((left, top), (right, bottom)) = corners(Fit::Height.place((960, 1080), page()));
        assert!(near(top, 0.0) && near(bottom, 1080.0));
        assert!(left < -1.0 && right > 961.0, "{left} to {right}");
        assert!(near(left + right, 960.0), "and equally either side");
    }

    #[test]
    fn a_window_of_no_size_is_still_a_placement() {
        // A minimised window reports nothing by nothing.
        for fit in Fit::ALL {
            for window in [(0, 0), (1920, 0), (0, 1080)] {
                let placement = fit.place(window, page());
                assert!(placement.scale.is_finite() && placement.scale > 0.0, "{fit:?} {window:?}");
                assert!(placement.origin.0.is_finite() && placement.origin.1.is_finite());
            }
            let none = fit.place((1920, 1080), Size::new(Abs::ZERO, Abs::ZERO));
            assert!(none.scale.is_finite() && none.scale > 0.0);
        }
    }

    #[test]
    fn a_fit_is_read_back_from_the_word_it_is_written_as() {
        for fit in Fit::ALL {
            assert_eq!(Fit::parse(fit.name()), Some(fit));
        }
        assert_eq!(Fit::parse("both"), None);
        assert_eq!(Fit::default(), Fit::Width);
    }

    #[test]
    fn the_device_transform_puts_the_page_where_the_placement_says() {
        let placement = Fit::Page.place((1920, 540), page());
        let corner = placement.device().apply(stage_core::Point::new(page().width, page().height));
        assert!(near(corner.x.to_pt(), 1440.0) && near(corner.y.to_pt(), 540.0));
    }
}
