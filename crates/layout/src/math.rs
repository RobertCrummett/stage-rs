//! Lowering a laid-out equation into scene nodes.
//!
//! `stage-math` decides *where* everything goes and stops there — §64 keeps a
//! `MathBox` free of any scene, so an equation can be measured in a test or
//! exported to PDF without one. This module is the other half: it turns those
//! coordinates into the retained nodes §16 makes the central object.
//!
//! It lives here rather than in `stage-math` because this crate is the one that
//! already depends on both. Pushing a scene dependency into the maths engine
//! would cost §64's guarantee for no gain.
//!
//! # Why named groups matter
//!
//! §17 wants stable identity and §19 wants `camera.zoom_to(<residual>)` to
//! frame *one term* of an equation rather than the whole line. A
//! `MathNode::Tagged` carries an author's name through layout, and this is
//! where it becomes a group the camera, an animation or a live update can find
//! by name.
//!
//! An untagged subformula gets no group. Wrapping every box would triple the
//! node count for nodes nothing can address, and §12 wants draw order to stay
//! obvious.

use stage_core::{Abs, Color, Name, Paint, Path, Point, Rect, Transform};
use stage_math::{Content, MathBox, Placed};
use stage_scene::{Scene, Shape};
use stage_text::Font;

/// What lowering produced, for diagnostics and for the caller's bookkeeping.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct LowerStats {
    /// Glyphs added to the scene.
    pub glyphs: usize,
    /// Rules added — fraction bars and radical overbars.
    pub rules: usize,
    /// Named groups created.
    pub groups: usize,
    /// Glyphs the font could not produce an outline for.
    ///
    /// A font problem, and the reason this is counted: a silent zero-ink
    /// equation is the kind of failure that surfaces on stage.
    ///
    /// **A space is not one of these.** See [`Self::blanks`].
    pub outlines_missing: usize,
    /// Glyphs that have no outline because they are not supposed to have one.
    ///
    /// A space is the whole of it in practice. Separated from
    /// [`Self::outlines_missing`] because the two want opposite treatment: one
    /// is worth a diagnostic and the other is worth nothing at all. Counting
    /// them together made an equation containing `"n terms"` report that a
    /// glyph "was left out of the slide" -- alarming, wrong, and about a space.
    ///
    /// Found by writing a deck rather than by any test, which is the argument
    /// for having decks that exercise the API (`examples/`).
    pub blanks: usize,
}

/// Whether a glyph is the font's rendering of a space.
///
/// The listed characters are the ones an equation can actually contain: a
/// literal space inside `"..."`, and the no-break space somebody may have
/// pasted in beside it. Named spaces -- `quad`, `thin` -- never reach here,
/// because the maths layout expresses them as room rather than as a glyph.
fn is_blank(font: &Font<'_>, glyph: stage_text::GlyphId) -> bool {
    [' ', '\u{00A0}'].into_iter().filter_map(|ch| font.glyph(ch)).any(|blank| blank == glyph)
}

/// What a lowered glyph needs in order to say what it is.
///
/// Without this an equation exports as outlines: a picture of mathematics that
/// cannot be selected, searched or copied, while the prose around it can be
/// (ADR-0008). With it, each glyph carries the character it draws and the font
/// that drew it, and the PDF exporter writes text.
///
/// Optional because it depends on being able to answer "which character is
/// this glyph?", which a font does not answer directly and which the caller
/// therefore has to have worked out.
#[derive(Clone, Copy)]
pub struct Speech<'a> {
    /// The maths font's index in the chain the scene was laid out with.
    pub font: u16,
    /// Which character each glyph draws, where that is known.
    pub says: &'a std::collections::HashMap<u16, char>,
}

/// The face an equation is set in, and what a cache knows it by.
///
/// A reference to font data is not an identity: two `&Font` values may point at
/// the same bytes, and the same pointer may mean a different font after a
/// reload. The caller knows where this font sits in its chain, so it supplies
/// the id rather than leaving a renderer to invent one.
#[derive(Copy, Clone)]
pub struct Face<'a> {
    /// The outlines and metrics.
    pub font: &'a Font<'a>,
    /// Identity for a renderer that caches rasterized glyphs. The same index
    /// [`Speech`] reports, so a glyph means the same font to both.
    pub id: u64,
}

/// Lowers a laid-out equation into `scene`, returning the group that holds it.
///
/// `origin` is where the equation's **baseline origin** goes in the parent's
/// coordinates — not its top-left. Everything a `MathBox` reports is relative
/// to that baseline, and converting here rather than at each leaf keeps the
/// single conversion §32 asks for.
///
/// `speech` is what lets each glyph say what character it draws, so an
/// exported equation is text rather than a picture of one. `None` draws the
/// same outlines and carries no such claim.
///
/// `font` carries the identity a cache keys on as well as the outlines; see
/// [`Face`]. `prose` is the text font quoted prose was laid out in
/// (`stage_math::Context::with_text_font`), whose `id` is its index in the
/// chain; `None` where there was none, and then the layout made no prose
/// glyphs to draw.
#[allow(clippy::too_many_arguments)]
pub fn lower(
    scene: &mut Scene,
    parent: Option<stage_core::NodeId>,
    laid: &MathBox,
    font: Face<'_>,
    prose: Option<Face<'_>>,
    origin: Point,
    color: Color,
    speech: Option<Speech<'_>>,
) -> (stage_core::NodeId, LowerStats) {
    let Face { font, id: font_id } = font;
    let root = scene.add_group(parent);
    scene.set_transform(root, Transform::translate(origin.x, origin.y));
    if let Some(name) = &laid.name {
        scene.set_name(root, name.clone());
    }

    let mut stats = LowerStats::default();
    if laid.name.is_some() {
        stats.groups += 1;
    }

    // Iterative, like every other traversal in the project: a deeply nested
    // formula must not overflow the stack mid-presentation (§34).
    //
    // Each entry is a box, its offset from the root, and the group it belongs
    // to. A named box opens a new group; everything else is emitted flat.
    let mut stack: Vec<(f64, f64, stage_core::NodeId, &MathBox)> = vec![(0.0, 0.0, root, laid)];
    while let Some((x, y, group, box_)) = stack.pop() {
        match &box_.content {
            Content::Row(children) => {
                for Placed { dx, dy, box_: child } in children.iter().rev() {
                    // A named child becomes its own group, positioned at the
                    // child's origin so the name refers to something with
                    // meaningful bounds rather than to the whole equation.
                    let (cx, cy, cgroup) = match &child.name {
                        Some(name) => {
                            let g = scene.add_group(Some(group));
                            scene.set_transform(
                                g,
                                Transform::translate(Abs::pt(x + dx), Abs::pt(y + dy)),
                            );
                            scene.set_name(g, name.clone());
                            stats.groups += 1;
                            (0.0, 0.0, g)
                        }
                        None => (x + dx, y + dy, group),
                    };
                    stack.push((cx, cy, cgroup, child));
                }
            }
            Content::Assembly(pieces) => {
                let mut whole = stage_core::PathBuilder::new();
                for Placed { dx, dy, box_: piece } in pieces {
                    let Content::Glyph { glyph, size } = &piece.content else { continue };
                    let Some(outline) = font.outline(*glyph) else {
                        stats.outlines_missing += 1;
                        continue;
                    };
                    let onto = Transform::translate(Abs::pt(x + dx), Abs::pt(y + dy))
                        .pre_concat(Transform::uniform_scale(font.scale(*size)));
                    whole.extend(&outline.transformed(onto));
                    stats.glyphs += 1;
                }
                scene.add_shape(Some(group), Shape::filled(whole.finish(), Paint::solid(color)));
            }
            Content::Glyph { glyph, size } => {
                match font.outline(*glyph) {
                    Some(path) => {
                        // A glyph that can say what it is gets a group of its
                        // own carrying that, with the outline inside it. The
                        // shape of the tree matches what prose produces --
                        // a translated group holding scaled outlines -- so the
                        // renderer and the exporter both already know what to
                        // do with it.
                        //
                        // One group per glyph rather than one per run: an
                        // equation's glyphs are placed individually by the
                        // maths layout, at sizes that change mid-expression,
                        // and there is no run to gather them into.
                        let said = speech.and_then(|speech| {
                            speech.says.get(&glyph.0).map(|ch| (speech.font, *ch))
                        });
                        let holder = match said {
                            Some(_) => {
                                let g = scene.add_group(Some(group));
                                scene
                                    .set_transform(g, Transform::translate(Abs::pt(x), Abs::pt(y)));
                                g
                            }
                            None => group,
                        };
                        let node = scene.add_shape(
                            Some(holder),
                            Shape::filled(path, Paint::solid(color)).from_glyph(font_id, glyph.0),
                        );
                        scene.set_transform(
                            node,
                            match said {
                                Some(_) => Transform::uniform_scale(font.scale(*size)),
                                None => Transform::translate(Abs::pt(x), Abs::pt(y))
                                    .pre_concat(Transform::uniform_scale(font.scale(*size))),
                            },
                        );
                        if let Some((index, ch)) = said {
                            scene.set_text(
                                holder,
                                stage_scene::TextRun {
                                    text: ch.to_string(),
                                    font: index,
                                    size: *size,
                                    fill: color,
                                    glyphs: vec![stage_scene::PlacedGlyph {
                                        glyph: glyph.0,
                                        x: 0.0,
                                        cluster: 0,
                                    }],
                                },
                            );
                        }
                        stats.glyphs += 1;
                    }
                    // A glyph with no outline is either a space -- which is
                    // *supposed* to have none -- or a font this project could
                    // not read a charstring out of. Only the second is worth
                    // telling anybody about.
                    //
                    // Asked of the font rather than of the character, because
                    // at this point there is a glyph id and not necessarily a
                    // character: `speech` is optional and only the export path
                    // supplies it.
                    None if is_blank(font, *glyph) => stats.blanks += 1,
                    None => stats.outlines_missing += 1,
                }
            }
            Content::Prose { glyph, size, ch } => {
                // A character of quoted prose, in the text's font: drawn as
                // the maths glyphs are, and saying what it is on the export
                // path in the same way, with the text font's own index.
                let Some(Face { font: face, id }) = prose else {
                    stats.outlines_missing += 1;
                    continue;
                };
                match face.outline(*glyph) {
                    Some(path) => {
                        let index = speech.and_then(|_| u16::try_from(id).ok());
                        let holder = match index {
                            Some(_) => {
                                let g = scene.add_group(Some(group));
                                scene
                                    .set_transform(g, Transform::translate(Abs::pt(x), Abs::pt(y)));
                                g
                            }
                            None => group,
                        };
                        let node = scene.add_shape(
                            Some(holder),
                            Shape::filled(path, Paint::solid(color)).from_glyph(id, glyph.0),
                        );
                        scene.set_transform(
                            node,
                            match index {
                                Some(_) => Transform::uniform_scale(face.scale(*size)),
                                None => Transform::translate(Abs::pt(x), Abs::pt(y))
                                    .pre_concat(Transform::uniform_scale(face.scale(*size))),
                            },
                        );
                        if let Some(index) = index {
                            scene.set_text(
                                holder,
                                stage_scene::TextRun {
                                    text: ch.to_string(),
                                    font: index,
                                    size: *size,
                                    fill: color,
                                    glyphs: vec![stage_scene::PlacedGlyph {
                                        glyph: glyph.0,
                                        x: 0.0,
                                        cluster: 0,
                                    }],
                                },
                            );
                        }
                        stats.glyphs += 1;
                    }
                    None if is_blank(face, *glyph) => stats.blanks += 1,
                    None => stats.outlines_missing += 1,
                }
            }
            Content::Rule => {
                // A rule spans its box's width and its full thickness, which
                // the layout expressed as ascent above and descent below.
                let rect = Rect::from_corners(
                    Point::new(Abs::pt(x), Abs::pt(y - box_.ascent)),
                    Point::new(Abs::pt(x + box_.width), Abs::pt(y + box_.descent)),
                );
                scene.add_shape(Some(group), Shape::filled(Path::rect(rect), Paint::solid(color)));
                stats.rules += 1;
            }
            Content::Empty => {}
        }
    }

    (root, stats)
}

/// The bounds of a named subformula within a laid-out equation, relative to its
/// baseline origin.
///
/// This is what §19's camera targeting needs before the scene exists — and what
/// a test needs to check that a name refers to the right thing. Returns `None`
/// when nothing carries that name.
pub fn bounds_of(laid: &MathBox, name: &Name) -> Option<Rect> {
    let mut stack: Vec<(f64, f64, &MathBox)> = vec![(0.0, 0.0, laid)];
    while let Some((x, y, box_)) = stack.pop() {
        if box_.name.as_ref() == Some(name) {
            return Some(Rect::from_corners(
                Point::new(Abs::pt(x), Abs::pt(y - box_.ascent)),
                Point::new(Abs::pt(x + box_.width), Abs::pt(y + box_.descent)),
            ));
        }
        if let Content::Row(children) | Content::Assembly(children) = &box_.content {
            for Placed { dx, dy, box_: child } in children {
                stack.push((x + dx, y + dy, child));
            }
        }
    }
    None
}

/// Every name in a laid-out equation, in traversal order.
///
/// For the scene inspector (§58) and for telling an author which names their
/// equation actually offers when one they asked for is missing.
pub fn names(laid: &MathBox) -> Vec<Name> {
    let mut found = Vec::new();
    let mut stack: Vec<&MathBox> = vec![laid];
    while let Some(box_) = stack.pop() {
        if let Some(name) = &box_.name {
            found.push(name.clone());
        }
        if let Content::Row(children) | Content::Assembly(children) = &box_.content {
            for Placed { box_: child, .. } in children.iter().rev() {
                stack.push(child);
            }
        }
    }
    found
}
