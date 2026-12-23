//! Things about a deck that are not errors and are almost certainly mistakes
//! (§34, §58).
//!
//! `check` already reports what went *wrong*: a figure that would not load, a
//! font that was substituted, an equation that would not parse. This is the
//! other half — a deck where nothing went wrong and something is still not what
//! the author meant, and where the symptom on screen is an absence rather than
//! a message.
//!
//! # The bar for being in here
//!
//! **Silent, and unambiguous.** A warning that fires on correct work is worse
//! than no warning, because it teaches people to ignore the ones that matter.
//!
//! That bar threw out the first thing tried here. "Content reaching past the
//! page edge" sounded obviously wrong and found eight objects in the
//! radiometric deck — every one of them a triangle on the title slide,
//! deliberately bleeding off the edges, which is a design and not a defect.
//! Content *entirely* off the page is the version that survives: nothing about
//! it can be seen, so nothing about it can be meant.
//!
//! Everything here is silent on all three decks in this repository, which is
//! the evidence that they are about mistakes rather than about taste.
//!
//! # Two candidates measured and rejected
//!
//! Both sounded obviously right and both failed against a real deck, which is
//! why the measuring comes before the building.
//!
//! **Content reaching past the page edge** found eight objects in the
//! radiometric deck — every one a triangle on the title slide, deliberately
//! bleeding off the edges. Narrowed to *entirely* off the page, which survives
//! and is the version above.
//!
//! **Placements that are almost-but-not-quite aligned across slides** — a title
//! at 0.80 inches on forty-one slides and 0.85 on one — sounded like the
//! commonest invisible mistake there is. Grouping every placement by the line
//! that wrote it and looking for offsets that nearly agree found two lines in
//! the radiometric deck, and both were **parameterised on purpose**:
//! `at(inches(2.25), inches(bar_dy))` and `at(right, dy)`. Two out of two false
//! positives on the only real deck available is not a check, and there is no
//! narrower version: a helper taking an offset as an argument is the normal way
//! to write a deck, and this cannot tell that apart from a typo.

use stage_core::{Abs, Link, Origin, Size};
use stage_scene::Scene;

/// Something worth telling an author about.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    /// Which slide, counting from zero.
    pub slide: usize,
    /// What is wrong, in words an author can act on.
    pub message: String,
    /// Which line wrote it, when the builders were used (§66).
    pub origin: Option<Origin>,
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "slide {}: {}", self.slide + 1, self.message)?;
        if let Some(origin) = self.origin {
            write!(f, " ({origin})")?;
        }
        Ok(())
    }
}

/// Everything worth saying about a compiled deck.
pub fn look(slides: &[Scene], page: Size) -> Vec<Note> {
    let mut notes = Vec::new();
    for (index, scene) in slides.iter().enumerate() {
        off_the_page(scene, page, index, &mut notes);
        named_but_empty(scene, index, &mut notes);
        links_that_will_not_open(scene, index, &mut notes);
    }
    links_that_lead_nowhere(slides, &mut notes);
    notes
}

/// Placements that put their content entirely outside the page.
///
/// Partly outside is a *bleed* and is how the radiometric title slide is
/// designed. Entirely outside cannot be seen at all, so it cannot be what
/// anybody meant — and it is invisible in every other way: no error, no missing
/// asset, just a slide with less on it than the source says.
///
/// The usual cause is an offset with the wrong sign, which is exactly the
/// mistake the bounds overlay's arrows exist to make visible while presenting.
/// This is the same fact, said before the talk.
fn off_the_page(scene: &Scene, page: Size, slide: usize, notes: &mut Vec<Note>) {
    for node in scene.nodes() {
        if node.placement.is_none() {
            continue;
        }
        let bounds = scene.world_bounds(node.id);
        if bounds.width() <= Abs::ZERO || bounds.height() <= Abs::ZERO {
            continue;
        }
        let gone = bounds.max.x <= Abs::ZERO
            || bounds.max.y <= Abs::ZERO
            || bounds.min.x >= page.width
            || bounds.min.y >= page.height;
        if !gone {
            continue;
        }
        // Which way it went, because "off the page" leaves an author checking
        // all four edges and the sign of two numbers.
        let which = if bounds.max.x <= Abs::ZERO {
            "off the left edge"
        } else if bounds.max.y <= Abs::ZERO {
            "off the top"
        } else if bounds.min.x >= page.width {
            "off the right edge"
        } else {
            "off the bottom"
        };
        notes.push(Note {
            slide,
            message: format!(
                "something is placed entirely {which}, at ({:.2}, {:.2}) in — nothing of it \
                 is on the page",
                bounds.min.x.to_inches(),
                bounds.min.y.to_inches(),
            ),
            origin: node.origin,
        });
    }
}

/// Named objects with no area at all.
///
/// A name is how a step hides something, how the camera frames it and how a
/// live program updates it (§17). A name on nothing answers all three with
/// nothing: the step reveals no change, the camera flies to a point, and the
/// update lands somewhere invisible. None of that reports anything.
///
/// Usually `tag` around content that turned out empty — a figure that failed to
/// load leaves its own error, but a `text("")` or an empty `content![]` does
/// not.
fn named_but_empty(scene: &Scene, slide: usize, notes: &mut Vec<Note>) {
    for node in scene.nodes() {
        let Some(name) = &node.name else { continue };
        let bounds = scene.world_bounds(node.id);
        if bounds.width() > Abs::ZERO && bounds.height() > Abs::ZERO {
            continue;
        }
        notes.push(Note {
            slide,
            message: format!(
                "`{}` names something with no area — a step cannot reveal it and the camera \
                 cannot frame it",
                name.as_str()
            ),
            origin: node.origin,
        });
    }
}

/// What a link that will not open is told, after the URL.
const FOLLOWED: &str =
    "only http, https and mailto links are followed, so clicking it will do nothing";

/// Links the runtime will refuse to follow.
///
/// ADR-0011 allows only `http`, `https` and `mailto`, because `ShellExecuteW`
/// will happily run a `file:` URL or anything with a registered handler and a
/// presentation is a document rather than a program launcher. That refusal is
/// right and it is *silent to the author*: the deck compiles, the link is
/// underlined, the presenter clicks it during the talk and nothing happens.
///
/// Asked of [`stage_platform::browser::is_openable`] rather than of a list
/// written out here, so the audit and the runtime can never disagree about what
/// will open — which is the only way this check is worth having.
fn links_that_will_not_open(scene: &Scene, slide: usize, notes: &mut Vec<Note>) {
    for node in scene.nodes() {
        let Some(url) = node.link.as_deref().and_then(Link::url) else { continue };
        if stage_platform::browser::is_openable(url) {
            continue;
        }
        notes.push(Note {
            slide,
            // One line rather than a continuation: `cargo fmt` reflows a `\`
            // continuation onto one line and keeps the indentation as spaces,
            // which put a gap in the middle of the sentence.
            message: format!("`{url}` will not open: {FOLLOWED}"),
            origin: node.origin,
        });
    }
}

/// Links within the deck to a name that nothing in the deck carries (§13).
///
/// The same silence as a URL that will not open, from the other side: the deck
/// compiles, the citation is underlined, and clicking it in front of the room
/// does nothing but say so. Usually a name spelled one way in `link_to` and
/// another in `tag`, or an entry taken out of the references while a citation
/// to it stayed in.
///
/// Asked of the whole deck at once, which is why it is not in the loop above:
/// a link on the second slide to an entry on the ninth is the ordinary case.
fn links_that_lead_nowhere(slides: &[Scene], notes: &mut Vec<Note>) {
    for (slide, scene) in slides.iter().enumerate() {
        for node in scene.nodes() {
            let Some(name) = node.link.as_deref().and_then(Link::name) else { continue };
            if slides.iter().any(|other| other.find(name).is_some()) {
                continue;
            }
            notes.push(Note {
                slide,
                message: format!(
                    "a link leads to {name}, and nothing in the deck is called that -- tag \
                     what it should lead to with `tag(\"{}\", ..)`",
                    name.as_str()
                ),
                origin: node.origin,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::Point;
    use stage_scene::{Placement, Shape, Side};

    fn page() -> Size {
        Size::new(Abs::inches(16.0), Abs::inches(9.0))
    }

    /// A scene with one placed rectangle at a given spot.
    fn placed_at(x: f64, y: f64, w: f64, h: f64) -> Scene {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_placement(
            group,
            Placement {
                anchor: Point::new(Abs::ZERO, Abs::ZERO),
                offset: (Abs::inches(x), Abs::inches(y)),
                from: (Side::Start, Side::Start),
            },
        );
        let rect = stage_core::Rect::from_corners(
            Point::new(Abs::inches(x), Abs::inches(y)),
            Point::new(Abs::inches(x + w), Abs::inches(y + h)),
        );
        scene.add_shape(
            Some(group),
            Shape::filled(stage_core::Path::rect(rect), stage_core::Paint::solid(Color::WHITE)),
        );
        scene
    }

    use stage_core::Color;

    #[test]
    fn something_on_the_page_is_not_reported() {
        assert!(look(&[placed_at(1.0, 1.0, 4.0, 3.0)], page()).is_empty());
    }

    /// The case that threw out the first version of this check.
    #[test]
    fn a_deliberate_bleed_is_not_reported() {
        // Half off the left edge, like the title slide's triangles. A design,
        // not a defect: a warning here would fire on correct work.
        let notes = look(&[placed_at(-1.0, 1.0, 2.0, 2.0)], page());
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn something_entirely_off_the_page_is_reported_with_which_edge() {
        for (x, y, edge) in [
            (-5.0, 1.0, "off the left edge"),
            (1.0, -5.0, "off the top"),
            (20.0, 1.0, "off the right edge"),
            (1.0, 12.0, "off the bottom"),
        ] {
            let notes = look(&[placed_at(x, y, 2.0, 2.0)], page());
            assert_eq!(notes.len(), 1, "{x} {y}: {notes:?}");
            assert!(notes[0].message.contains(edge), "{}", notes[0].message);
        }
    }

    #[test]
    fn a_name_on_nothing_is_reported() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_name(group, stage_core::Name::new("figure").expect("a name"));

        let notes = look(&[scene], page());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].message.contains("`figure`"), "{}", notes[0].message);
        assert!(notes[0].message.contains("no area"), "{}", notes[0].message);
    }

    #[test]
    fn a_link_the_runtime_would_refuse_is_reported() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_link(group, "file:///etc/passwd");
        scene.add_shape(
            Some(group),
            Shape::filled(
                stage_core::Path::rect(stage_core::Rect::from_corners(
                    Point::new(Abs::inches(1.0), Abs::inches(1.0)),
                    Point::new(Abs::inches(2.0), Abs::inches(2.0)),
                )),
                stage_core::Paint::solid(Color::WHITE),
            ),
        );

        let notes = look(&[scene], page());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].message.contains("will not open"), "{}", notes[0].message);
        assert!(notes[0].message.contains("file:///etc/passwd"), "{}", notes[0].message);
    }

    #[test]
    fn an_ordinary_link_is_not_reported() {
        for url in ["https://example.org", "http://example.org", "mailto:a@example.org"] {
            let mut scene = Scene::new();
            let group = scene.add_group(None);
            scene.set_link(group, url);
            scene.add_shape(
                Some(group),
                Shape::filled(
                    stage_core::Path::rect(stage_core::Rect::from_corners(
                        Point::new(Abs::inches(1.0), Abs::inches(1.0)),
                        Point::new(Abs::inches(2.0), Abs::inches(2.0)),
                    )),
                    stage_core::Paint::solid(Color::WHITE),
                ),
            );
            assert!(look(&[scene], page()).is_empty(), "{url}");
        }
    }

    /// A slide whose one square leads to `name`, and a slide whose one square
    /// is called `carried`.
    fn citing_and_cited(name: &str, carried: &str) -> [Scene; 2] {
        let mut citing = placed_at(1.0, 1.0, 2.0, 1.0);
        let square = citing.roots()[0];
        citing.set_link(square, stage_core::Name::new(name).expect("a name"));
        let mut cited = placed_at(1.0, 1.0, 2.0, 1.0);
        let square = cited.roots()[0];
        cited.set_name(square, stage_core::Name::new(carried).expect("a name"));
        [citing, cited]
    }

    #[test]
    fn a_link_to_a_name_on_another_slide_is_not_reported() {
        // The ordinary case: a citation on one slide, its entry on another.
        // Checking each slide alone would call every one of them a mistake.
        let notes = look(&citing_and_cited("references", "references"), page());
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_link_to_a_name_nothing_carries_is_reported() {
        let notes = look(&citing_and_cited("refernces", "references"), page());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].slide, 0, "the slide the link is on: {notes:?}");
        assert!(notes[0].message.contains("<refernces>"), "{}", notes[0].message);
        assert!(notes[0].message.contains("nothing in the deck"), "{}", notes[0].message);
    }

    #[test]
    fn a_note_says_which_slide_and_reads_as_a_line() {
        let note = Note { slide: 4, message: "something happened".to_string(), origin: None };
        assert_eq!(note.to_string(), "slide 5: something happened");
    }
}
