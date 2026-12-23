//! What an SVG file describes, in this project's own terms.
//!
//! §9 requires that SVG be parsed into the project's representation rather than
//! handed to an outside renderer. This is that representation: a tree of groups
//! and shapes built from `stage_core`'s [`Path`], [`Paint`] and [`Stroke`], with
//! no reference to a scene, a canvas or a GPU.
//!
//! Keeping it separate from `stage_scene` follows the shape the maths engine
//! already has — `MathBox` is pure geometry and `stage-layout` lowers it — and
//! for the same reason: a figure can be parsed, measured and compared in a test
//! that never builds a scene.

use std::sync::Arc;

use stage_core::{FillRule, Paint, Path, Rect, Size, Stroke, Transform};

/// A parsed SVG figure.
#[derive(Clone, PartialEq, Debug)]
pub struct Document {
    /// The intrinsic size, in the file's own user units.
    ///
    /// From `width`/`height` if present, otherwise from the `viewBox`. A figure
    /// with neither is one user unit square, which is what the specification
    /// says and is at least visible.
    pub size: Size,
    /// The tree.
    pub root: Group,
}

impl Document {
    /// The transform that maps this figure into a box of the given size.
    ///
    /// Uniform, and centred: a figure squeezed to fit a box of a different
    /// aspect ratio is a figure with wrong angles in it, and a scientific
    /// diagram with wrong angles is worse than one with margins.
    pub fn fit(&self, into: Size) -> Transform {
        let (w, h) = (self.size.width.to_pt(), self.size.height.to_pt());
        if w <= 0.0 || h <= 0.0 {
            return Transform::IDENTITY;
        }
        let scale = (into.width.to_pt() / w).min(into.height.to_pt() / h);
        let dx = (into.width.to_pt() - w * scale) / 2.0;
        let dy = (into.height.to_pt() - h * scale) / 2.0;
        Transform::translate(stage_core::Abs::pt(dx), stage_core::Abs::pt(dy))
            .pre_concat(Transform::uniform_scale(scale))
    }
}

/// A group of nodes sharing a transform, an opacity and a clip.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Group {
    /// Placement relative to the parent.
    pub transform: Transform,
    /// Opacity applied to the whole subtree, 0..=1.
    pub opacity: f32,
    /// A clip region in this group's own coordinates.
    pub clip: Option<Path>,
    /// Which side of [`Group::clip`] is inside, from `clip-rule`.
    ///
    /// A `clipPath` of two same-wound circles is a disc under the non-zero rule
    /// and a ring under the even-odd one, and the two are routinely drawn the
    /// same way round by an exporter that expects `clip-rule="evenodd"` to be
    /// read. Meaningless without a clip, and left at SVG's own default.
    pub clip_rule: FillRule,
    /// Children, in draw order.
    pub children: Vec<Node>,
}

impl Group {
    /// An empty group that changes nothing.
    pub fn new() -> Self {
        Self {
            transform: Transform::IDENTITY,
            opacity: 1.0,
            clip: None,
            clip_rule: FillRule::NonZero,
            children: Vec::new(),
        }
    }
}

/// One drawable thing.
#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    /// A nested group.
    Group(Group),
    /// A filled and/or stroked path.
    Shape(Shape),
    /// A raster image embedded in the file.
    Image(Image),
}

/// A path with its paint.
///
/// Fill is drawn before stroke, which is the order SVG and PDF both define and
/// the reason a stroked wedge shows its outline over its own fill.
#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    /// The geometry.
    pub path: Path,
    /// How to fill it, if at all.
    pub fill: Option<Paint>,
    /// How to stroke it, if at all.
    pub stroke: Option<(Stroke, Paint)>,
}

/// A raster image and where it goes.
///
/// Holds the encoded bytes rather than pixels: decoding belongs to the image
/// crate and the texture cache, and a figure should be parseable without either
/// (§64).
#[derive(Clone, PartialEq, Debug)]
pub struct Image {
    /// The file, as embedded. Shared by every `<use>` of the one element.
    pub data: Arc<[u8]>,
    /// Where it is drawn, in the enclosing group's coordinates.
    pub rect: Rect,
}

/// How a shape's interior is decided, and its opacity.
///
/// Carried separately from [`Paint`] while parsing because SVG sets the three
/// on different attributes — `fill`, `fill-opacity`, `fill-rule` — each of
/// which inherits on its own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FillStyle {
    /// The paint, or `None` for `fill="none"`.
    pub paint: Option<Paint>,
    /// Which regions count as inside.
    pub rule: FillRule,
}

impl Default for FillStyle {
    /// SVG's initial fill is opaque black, non-zero.
    ///
    /// Not transparent. A `<rect>` with no `fill` attribute is a **black**
    /// rectangle, and the reference decks have one behind each pie chart — on a
    /// black page it is the difference between a figure and a hole.
    fn default() -> Self {
        Self { paint: Some(Paint::solid(stage_core::Color::BLACK)), rule: FillRule::NonZero }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Abs;

    fn document(w: f64, h: f64) -> Document {
        Document { size: Size::new(Abs::pt(w), Abs::pt(h)), root: Group::new() }
    }

    #[test]
    fn the_initial_fill_is_black_rather_than_nothing() {
        // A `<rect>` with no fill is a black rectangle. The decks put one
        // behind each pie chart, and on a black page treating it as
        // transparent and treating it as black look identical — until the
        // figure is placed on something else.
        let fill = FillStyle::default();
        assert_eq!(fill.paint.map(|p| p.color), Some(stage_core::Color::BLACK));
        assert_eq!(fill.rule, FillRule::NonZero);
    }

    #[test]
    fn fitting_preserves_the_aspect_ratio() {
        // A square figure in a wide box is centred, not stretched. A scientific
        // diagram with wrong angles is worse than one with margins.
        let square = document(100.0, 100.0);
        let into = Size::new(Abs::pt(400.0), Abs::pt(200.0));
        let t = square.fit(into);
        let origin = t.apply(stage_core::Point::ZERO);
        let corner = t.apply(stage_core::Point::new(Abs::pt(100.0), Abs::pt(100.0)));
        assert!((corner.x - origin.x).to_pt() - 200.0 < 1e-9);
        assert!((corner.y - origin.y).to_pt() - 200.0 < 1e-9);
        // Centred horizontally, flush vertically.
        assert!((origin.x.to_pt() - 100.0).abs() < 1e-9, "{origin:?}");
        assert!(origin.y.to_pt().abs() < 1e-9, "{origin:?}");
    }

    #[test]
    fn a_degenerate_size_fits_to_the_identity_rather_than_dividing_by_zero() {
        assert_eq!(
            document(0.0, 10.0).fit(Size::new(Abs::pt(5.0), Abs::pt(5.0))),
            Transform::IDENTITY
        );
    }
}
