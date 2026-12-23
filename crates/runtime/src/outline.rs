//! Where a named object is, and what put it there (§41, §58, §66).
//!
//! Turning on bounds draws a rectangle around every named object on the slide.
//! That answers *where*, which is the first question, and the name answers
//! *which*. This module answers the third and harder one: **why is it there?**
//!
//! A placement is arithmetic — an anchor, and an offset from it. Layout used to
//! add the two together and keep only the sum, so the scene knew the answer but
//! not the sum that produced it. [`stage_scene::Placement`] keeps both, and this
//! draws them: a mark at the anchor, then a thin arrow across for `dx` and one
//! down for `dy`, each labelled with its own length. The picture is the line of
//! source that made it, which is what makes nudging a figure a matter of
//! reading rather than of guessing and rebuilding.
//!
//! # Colour carries identity
//!
//! Every named object gets its own colour, chosen from a fixed palette by
//! hashing its name. So the same object is the same colour on every frame and
//! in every run — a colour that wandered would be worse than one colour for
//! everything — and a box, its label and its arrows are visibly one thing on a
//! slide that names six.
//!
//! # It reads, and never writes
//!
//! Like the developer overlay, nothing here can change what is on screen.

use stage_core::{Abs, Color, NodeId, Origin, Point, Rect, Transform};
use stage_scene::{Placement, Scene, Sizing};

/// A named object, and everything the overlay knows about it.
///
/// `PartialEq` because it is the overlay's cache key. Laying the labels out
/// costs about 0.9 ms per object and surveying costs 1 µs, so the frame loop
/// surveys every frame and re-lays-out only when the answer changed. That made
/// the *overlay* free while the pointer moved and left the slide under it being
/// redrawn regardless; `Session::pointer_changes_the_picture` closes the other
/// half, by comparing this against what was last drawn before marking a frame
/// dirty at all.
#[derive(Clone, PartialEq, Debug)]
pub struct Outlined {
    /// The name the author gave it.
    pub name: String,
    /// Where it is, in world coordinates.
    pub bounds: Rect,
    /// Whether a step has hidden it.
    ///
    /// Hidden objects are outlined too, and marked. "Why does my step reveal
    /// nothing?" is one of the questions this exists to answer, and the answer
    /// is usually that the object is somewhere unexpected — which cannot be
    /// seen at all if it is only drawn when it is visible.
    pub hidden: bool,
    /// The placement that put it there, in world coordinates, if one did.
    pub placement: Option<Placement>,
    /// A size the deck *stated* for it, if it stated one.
    ///
    /// Not the size it ended up: that is `bounds`, and the two answer different
    /// questions. `.width(inches(6.20))` is a number somebody can edit; a box
    /// that fits its contents has no width in the source at all.
    pub sizing: Option<Sizing>,
    /// Which line of the deck wrote it (§66).
    ///
    /// The answer to "which of these is the one I need to edit?", which is the
    /// question after "where is it". Present whenever the deck used `tag` or
    /// `place`, which is every deck that did not build its content by hand.
    pub origin: Option<Origin>,
    /// Its colour, from the palette.
    pub colour: Color,
    /// Whether this is the one being pointed at.
    ///
    /// When something is, everything else is drawn dimmer. Six named objects
    /// with six sets of arrows is a thicket, and the one under the hand is the
    /// one being asked about — but hiding the rest would lose the overview the
    /// overlay is *also* for, so they fade rather than go.
    pub focused: bool,
    /// Whether a press here would take hold of it (§58b).
    ///
    /// Only while a slide is being arranged, and only for something that is not
    /// already the subject. It is the answer to "which of these would I get?"
    /// given *before* the button goes down, which on a slide where things
    /// overlap is the only time it is any use.
    pub pointed: bool,
    /// Whether this is the one to say everything about: the line that would
    /// reproduce it, how big it came out, and which steps it lives through.
    ///
    /// One object at most. It was worked out again from the pointer by whatever
    /// drew the survey, which made the survey less than the whole of what its
    /// picture depends on; and while arranging it is not the thing under the
    /// pointer at all, but the thing selected.
    pub detail: bool,
    /// Which of the things under the last click this is, and of how many,
    /// counted from one -- when there is more than one.
    pub nth: Option<(usize, usize)>,
}

/// Colours a named object can be outlined in.
///
/// Bright and saturated, because an outline sits over a slide and has to be
/// legible against a black page (both reference decks) and a white one. None of
/// them is a colour either reference deck uses, so an outline is never mistaken
/// for part of the slide.
const PALETTE: [Color; 8] = [
    Color::rgb(255, 82, 184),  // pink
    Color::rgb(82, 214, 255),  // cyan
    Color::rgb(255, 190, 70),  // amber
    Color::rgb(120, 230, 140), // green
    Color::rgb(180, 140, 255), // violet
    Color::rgb(255, 130, 90),  // orange
    Color::rgb(200, 235, 90),  // lime
    Color::rgb(110, 160, 255), // blue
];

/// How opaque an outline is drawn, and a hidden object's.
const SOLID: f32 = 0.9;
const DIMMED: f32 = 0.41;

/// How much of its colour an object keeps when another one has the pointer.
///
/// Enough to still read as the same object and to keep answering "where is
/// everything"; little enough that the one being pointed at is obviously the
/// subject.
const ASIDE: f32 = 0.30;

/// How much of its colour the thing a press would take keeps, beside a
/// selection (§58b).
const POINTED: f32 = 0.62;

/// Dims everything except the object being pointed at.
///
/// Only when something *is* pointed at: with the hand over the background,
/// nothing is the subject and everything is drawn at full strength.
pub fn focus(objects: &mut [Outlined]) {
    if !objects.iter().any(|object| object.focused) {
        return;
    }
    for object in objects.iter_mut().filter(|object| !object.focused) {
        // What a press would take is quieter than what is selected and a good
        // deal louder than everything else: it is the next thing that will
        // happen.
        let keeps = if object.pointed { POINTED } else { ASIDE };
        object.colour = object.colour.with_alpha(object.colour.a * keeps);
    }
}

/// Gives every object in a list a colour no other one in it has.
///
/// [`colour_of`] hashes, which keeps a name's colour the same across frames and
/// runs — but eight colours and five objects collide more often than not, and
/// two things the same colour undoes the one thing the colours are for.
///
/// So the hash picks a *preference*, and anything already taken moves on to the
/// next free colour. A name's colour is then stable for as long as the set of
/// names on the slide is, which is as long as a slide exists: steps hide and
/// show things, they do not rename them. Beyond eight objects the palette runs
/// out and colours repeat, which is honest — there are only eight.
///
/// Order is the scene's arena order, which is deterministic, so the same slide
/// resolves the same way every time.
pub fn distinguish(objects: &mut [Outlined]) {
    let mut taken = [false; PALETTE.len()];
    for object in objects.iter_mut() {
        let preferred = preference(&object.name);
        let chosen = (preferred..preferred + PALETTE.len())
            .map(|n| n % PALETTE.len())
            .find(|n| !taken[*n])
            .unwrap_or(preferred);
        taken[chosen] = true;
        object.colour = PALETTE[chosen].with_alpha(if object.hidden { DIMMED } else { SOLID });
    }
}

/// Which colour a name would like, before collisions are settled.
fn preference(name: &str) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash % PALETTE.len() as u64) as usize
}

/// The colour for a name.
///
/// FNV-1a, because the requirement is that the same name always gets the same
/// colour rather than that the colours be unpredictable, and a hash written out
/// here cannot change under the project the way a library's could.
pub fn colour_of(name: &str, hidden: bool) -> Color {
    PALETTE[preference(name)].with_alpha(if hidden { DIMMED } else { SOLID })
}

/// Every named object on a slide, with the placement that put it there.
///
/// Objects with no area are skipped: a tag around nothing has no rectangle to
/// draw, and an empty one would say the object is at the origin rather than
/// that it is empty.
pub fn survey(slide: &Scene) -> Vec<Outlined> {
    slide
        .nodes()
        .iter()
        .filter_map(|node| {
            let name = node.name.as_ref()?.as_str().to_string();
            let bounds = slide.world_bounds(node.id);
            if bounds.width() <= Abs::ZERO || bounds.height() <= Abs::ZERO {
                return None;
            }
            let hidden = node.is_hidden();
            let placement = carrier_of(slide, node.id);
            Some(Outlined {
                colour: colour_of(&name, hidden),
                focused: false,
                pointed: false,
                detail: false,
                nth: None,
                sizing: sizing_under(slide, node.id),
                // The tag's own line if it has one, else the placement's: they
                // are almost always adjacent, and a name with no line at all is
                // the case worth avoiding.
                origin: node.origin.or_else(|| placement.and_then(|c| slide.get(c)?.origin)),
                placement: placement.and_then(|c| in_world(slide, c)),
                name,
                bounds,
                hidden,
            })
        })
        .collect()
}

/// The node carrying the placement that put a named node where it is.
///
/// A tag and a placement are separate items, and an author may write them in
/// either order: `tag("figure", place(..))` puts the placement below the name,
/// and `place(..).body(tag("figure", ..))` puts it above. Both mean the same
/// thing, so both are found.
///
/// A named group holding *several* placements is not attributed to any of them.
/// Picking the first would be a guess, and a wrong arrow is worse than none —
/// it would say an author wrote something they did not.
/// The placement that carries a named object, found by its name.
///
/// What a nudge needs: the keyboard knows only the name `Tab` last framed, and
/// moving a thing means moving the `place` that put it there rather than the
/// tag inside it. The pointer's route to the same answer is [`carrier_near`].
pub fn carrier_named(slide: &Scene, name: &str) -> Option<NodeId> {
    let name = stage_core::Name::new(name)?;
    carrier_of(slide, slide.find(&name)?)
}

fn carrier_of(slide: &Scene, id: NodeId) -> Option<NodeId> {
    if slide.get(id).is_some_and(|node| node.placement.is_some()) {
        return Some(id);
    }
    let children: Vec<NodeId> = slide
        .get(id)
        .into_iter()
        .flat_map(|node| node.children.iter().copied())
        .filter(|child| slide.get(*child).is_some_and(|n| n.placement.is_some()))
        .collect();
    match children.as_slice() {
        // And only if that placement accounts for the *whole* object. A tag
        // around a group of placements -- the labels on a pie chart, say --
        // has one of them as its first child, and adopting it said the whole
        // group had been put where that one label was: an arrow from the
        // chart's centre to a box spanning the slide.
        //
        // Compared by bounds because that is the claim being made. If the
        // placement's subtree is the named thing, they are the same rectangle.
        [only] if covers(slide, *only, id) => Some(*only),
        // Nothing below; the nearest one above, if the chain to the root has
        // one. `ancestors` is innermost-first.
        //
        // And only if that placement placed *this alone*. A `place` holding a
        // block of three named rows positioned the block, not any one row: the
        // row's own position is that offset plus however much flow is above it,
        // so there is no single offset that describes where it is. Claiming one
        // drew an arrow from the block's origin to a box five inches below it,
        // which is not a near miss but a false statement. No arrow is better.
        [] => slide
            .ancestors(id)
            .into_iter()
            .find(|a| slide.get(*a).is_some_and(|n| n.placement.is_some()))
            .filter(|a| sole_name_under(slide, *a)),
        // Several: no single placement put this here.
        _ => None,
    }
}

/// One carrier's placement, moved into world coordinates.
fn in_world(slide: &Scene, carrier: NodeId) -> Option<Placement> {
    let placement = **slide.get(carrier)?.placement.as_ref()?;
    // The anchor was recorded in the coordinates the placement group was laid
    // out *in* — its parent's — so that is the transform that takes it to the
    // world. Using the group's own is the same thing until the group has a
    // transform of its own, at which point it stops being: moving the content
    // must not move the point the offset was measured from, or dragging a
    // figure would drag its anchor along and the offset would never change.
    let to_world = slide
        .get(carrier)
        .and_then(|node| node.parent)
        .map_or_else(Transform::default, |parent| slide.world_transform(parent));
    let anchor = to_world.apply(placement.anchor);
    let tip = to_world.apply(Point::new(
        placement.anchor.x + placement.offset.0,
        placement.anchor.y + placement.offset.1,
    ));
    Some(Placement { anchor, offset: (tip.x - anchor.x, tip.y - anchor.y), from: placement.from })
}

/// How long a leg must be before it is worth an arrow.
///
/// Below this the arrowhead is larger than the arrow, and `place(top + left)`
/// with no offset at all would grow two stubs and two labels reading "0.00 in"
/// for no reason.
const WORTH_DRAWING: f64 = 6.0;

/// Half the arrowhead's opening, and how long its barbs are.
const HEAD: f64 = 5.0;

/// The path for one leg of an offset, arrowhead included.
///
/// An L rather than a diagonal, because `dx` and `dy` are two numbers an author
/// wrote separately and a diagonal would show neither. The horizontal leg runs
/// first, so the corner is where `dy` begins.
fn arrow(from: Point, to: Point) -> stage_core::Path {
    let horizontal = (to.y - from.y).to_pt().abs() < f64::EPSILON;
    // A unit vector back along the leg, and one across it. A leg only ever runs
    // along an axis, so this needs no trigonometry.
    let (bx, by) = match (horizontal, to.x > from.x, to.y > from.y) {
        (true, true, _) => (-1.0, 0.0),
        (true, false, _) => (1.0, 0.0),
        (false, _, true) => (0.0, -1.0),
        (false, _, false) => (0.0, 1.0),
    };
    let (px, py) = (-by, bx);
    let barb = |sign: f64| {
        Point::new(
            to.x + Abs::pt(bx * HEAD + px * HEAD * 0.55 * sign),
            to.y + Abs::pt(by * HEAD + py * HEAD * 0.55 * sign),
        )
    };

    let mut path = stage_core::Path::builder();
    path.move_to(from).line_to(to);
    path.move_to(barb(1.0)).line_to(to).line_to(barb(-1.0));
    path.finish()
}

/// A small cross at the point an offset is measured from.
///
/// The anchor is the one part of a placement with nothing at it — no ink, no
/// bounds, nothing to point at. `place(bottom + right)` anchors at the corner
/// of the page, and seeing that is most of understanding why a negative `dy`
/// moves a thing up.
pub fn anchor_mark(at: Point) -> stage_core::Path {
    let arm = Abs::pt(4.0);
    let mut path = stage_core::Path::builder();
    path.move_to(Point::new(at.x - arm, at.y)).line_to(Point::new(at.x + arm, at.y));
    path.move_to(Point::new(at.x, at.y - arm)).line_to(Point::new(at.x, at.y + arm));
    path.finish()
}

/// Roughly how much of the page one offset label covers.
///
/// A guess, and deliberately: the real width is not known until the label has
/// been through the layout engine, and the label's position has to be chosen
/// before it goes in. `dy +2.60 in` in sixteen-point Arial is about eighty
/// points wide, so this is that with a little room, and one line tall.
///
/// Being a guess is fine because it is only ever used to *prefer* one position
/// on a leg over another. Getting it wrong picks a slightly worse position, not
/// a wrong picture.
const LABEL: (f64, f64) = (92.0, 20.0);

/// Where along a leg to put its label, given what else is on the slide.
///
/// The midpoint is the natural place and is wrong often enough to matter: a
/// `dy` leg of two and a half inches has its midpoint an inch and a quarter
/// down, which on a slide with a heading is straight through the heading. The
/// label is then unreadable, the heading is unreadable, and the label is
/// nowhere near the object it belongs to.
///
/// So: the midpoint, unless something is there, and then the next position
/// along that is clear.
///
/// The candidates only ever move **towards the object**, never back towards the
/// anchor, and that is the part that was got wrong first. Stepping either way
/// finds a clear position more often, and on a crowded slide it finds one for
/// every label in the same narrow band of clear air — so the labels pile up,
/// `spread` pushes them apart, and what it pushes is whichever it reaches
/// last, which turned out to be the *names*. A name that has moved off its own
/// box is worse than an offset label in an awkward place: it says the wrong
/// object is there. Stepping one way only means a blocked leg usually finds
/// nothing and falls back to its midpoint, which is where it was anyway.
///
/// `avoiding` is the other objects' boxes — not this one's. A label sitting on
/// the thing it measures is attributable; a label sitting on something *else*
/// is what this is for.
fn along(from: Point, to: Point, avoiding: &[stage_core::Rect], beside: Abs) -> Point {
    let at =
        |t: f64| Point::new(from.x + (to.x - from.x) * t + beside, from.y + (to.y - from.y) * t);
    let clear = |point: Point| {
        let probe = stage_core::Rect::from_corners(
            point,
            Point::new(point.x + Abs::pt(LABEL.0), point.y + Abs::pt(LABEL.1)),
        );
        !avoiding.iter().any(|other| {
            probe.min.x < other.max.x
                && other.min.x < probe.max.x
                && probe.min.y < other.max.y
                && other.min.y < probe.max.y
        })
    };
    // Ordered by preference, not by position.
    [0.5, 0.62, 0.74, 0.86]
        .into_iter()
        .map(at)
        .find(|point| clear(*point))
        // Everything blocked means a crowded slide, where no position is good
        // and the midpoint is at least the expected one.
        .unwrap_or_else(|| at(0.5))
}

/// How a named object stands at one step of its slide.
///
/// Three values rather than an opacity, because that is how many a reader can
/// tell apart on a slide and how many the steps in either reference deck
/// actually use. The exact number is what `inspect` is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AtStep {
    /// Not drawn at all.
    Hidden,
    /// Drawn, but faded.
    Dim,
    /// Drawn as laid out.
    Shown,
}

/// What one node looks like at each step of its slide.
///
/// A state lists only the nodes some step *touches*, so anything absent from
/// the list is exactly as it was laid out. That default is the important half:
/// most objects on a slide with steps are never mentioned by one, and reading
/// their absence as "hidden" would say the opposite of the truth.
pub fn through_steps(states: &[crate::state::State], id: NodeId) -> Vec<AtStep> {
    states
        .iter()
        .map(|state| match state.nodes.iter().find(|(node, _)| *node == id) {
            Some((_, node)) if !node.visible => AtStep::Hidden,
            // A hair under one, so that a step which sets an opacity of exactly
            // 1 to *undo* a fade does not read as a fade itself.
            Some((_, node)) if node.opacity < 0.999 => AtStep::Dim,
            _ => AtStep::Shown,
        })
        .collect()
}

/// The steps an object lives through, in words.
///
/// `None` when there is nothing to say: one step, or the same appearance in
/// every step. An object that is simply there for the whole slide does not need
/// a line saying so, and printing one for every object would bury the ones that
/// change.
///
/// Words rather than a strip of little squares, which was the first shape this
/// took. A strip has to be drawn, so it lands outside the layout engine, misses
/// `spread`, and collides with the labels; and it needs glyphs or geometry to
/// say "dim" that a phrase gets for free. `hidden 1, shown 2, dim 3` is shorter
/// to read than a legend for the squares would have been.
pub fn steps_phrase(steps: &[AtStep]) -> Option<String> {
    if steps.len() < 2 || steps.iter().all(|step| *step == steps[0]) {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut run = 0usize;
    for (at, step) in steps.iter().enumerate() {
        if at + 1 < steps.len() && steps[at + 1] == *step {
            continue;
        }
        let word = match step {
            AtStep::Hidden => "hidden",
            AtStep::Dim => "dim",
            AtStep::Shown => "shown",
        };
        // One-based, because that is how the runtime counts steps everywhere a
        // presenter can see them.
        parts.push(if run == at {
            format!("{word} {}", at + 1)
        } else {
            format!("{word} {}-{}", run + 1, at + 1)
        });
        run = at + 1;
    }
    Some(format!("steps: {}", parts.join(", ")))
}

/// The legs of one placement's offset, each with where its label goes.
///
/// Returned rather than drawn so that a test can ask what would be drawn
/// without rasterising anything, and so that the labels — which go through the
/// layout engine — can be collected before the shapes are.
///
/// `avoiding` is the bounds of everything else the overlay is drawing, so that
/// a label can step along its own leg rather than land on another object. Pass
/// an empty slice to get the geometry alone; the paths do not depend on it.
pub fn legs(
    placement: &Placement,
    avoiding: &[stage_core::Rect],
) -> Vec<(stage_core::Path, Point, String)> {
    let mut out = Vec::new();
    let (dx, dy) = placement.offset;
    let corner = Point::new(placement.anchor.x + dx, placement.anchor.y);

    if dx.to_pt().abs() > WORTH_DRAWING {
        out.push((
            arrow(placement.anchor, corner),
            Point::new(
                // From the leg's left end, so the label reads along the leg and
                // never runs past the arrowhead into the thing being measured.
                // Centring it on the midpoint puts half of it beyond the tip
                // whenever the label is longer than half the leg, which for a
                // short offset is always.
                //
                // Not stepped along the way `dy` is: a horizontal leg is at
                // most the width of the page and the label is most of an inch,
                // so there is nowhere along it to step *to*. What saves it is
                // that a `dx` leg runs along its anchor's edge, where a slide
                // rarely puts anything.
                placement.anchor.x.min(corner.x),
                // *Below* the leg. Above is the obvious place and is wrong
                // twice over: a `top` anchor sits on the page edge, so the
                // label would be clipped away by the very placements it is
                // most needed for, and the name of the object is already above
                // its box, so the two would collide whenever the leg ran near
                // it.
                placement.anchor.y + Abs::pt(3.0),
            ),
            format!("dx {:+.2} in", shown(dx)),
        ));
    }
    if dy.to_pt().abs() > WORTH_DRAWING {
        let end = Point::new(corner.x, corner.y + dy);
        out.push((
            arrow(corner, end),
            // Beside the leg, clear of it, and clear of whatever else the leg
            // happens to run past.
            along(corner, end, avoiding, Abs::pt(5.0)),
            format!("dy {:+.2} in", shown(dy)),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_scene::Side;

    /// A leg's label steps aside rather than sitting on another object.
    ///
    /// The case is the one every deck with a heading has: a title at the top,
    /// and a block two and a half inches below it whose `dy` leg runs straight
    /// through the title. The midpoint of that leg is inside the heading, so
    /// the label went there and neither could be read.
    #[test]
    fn an_offset_label_steps_off_whatever_its_leg_runs_through() {
        let leg = (
            Point::new(Abs::inches(1.0), Abs::ZERO),
            Point::new(Abs::inches(1.0), Abs::inches(2.6)),
        );
        let midpoint = along(leg.0, leg.1, &[], Abs::ZERO);
        assert!(
            (midpoint.y.to_inches() - 1.3).abs() < 1e-9,
            "with nothing in the way the midpoint is still the place: {midpoint:?}"
        );

        // A heading across the top third, exactly where that midpoint lands.
        let heading = Rect::from_corners(
            Point::new(Abs::inches(1.0), Abs::inches(0.78)),
            Point::new(Abs::inches(8.0), Abs::inches(1.60)),
        );
        let stepped = along(leg.0, leg.1, &[heading], Abs::ZERO);
        assert!(
            stepped.y > heading.max.y || stepped.y + Abs::pt(LABEL.1) < heading.min.y,
            "the label is still inside the heading at {stepped:?}"
        );
        assert!(
            stepped.y > Abs::ZERO && stepped.y < Abs::inches(2.6),
            "and still on its own leg: {stepped:?}"
        );
    }

    /// A slide with no room anywhere still gets the expected position.
    ///
    /// Better a label in the place a reader would look for it than one shuffled
    /// to an arbitrary end of the leg because every candidate was blocked.
    #[test]
    fn a_crowded_slide_falls_back_to_the_midpoint() {
        let leg = (Point::new(Abs::ZERO, Abs::ZERO), Point::new(Abs::ZERO, Abs::inches(4.0)));
        let everywhere = Rect::from_corners(
            Point::new(Abs::inches(-9.0), Abs::inches(-9.0)),
            Point::new(Abs::inches(9.0), Abs::inches(9.0)),
        );
        let at = along(leg.0, leg.1, &[everywhere], Abs::ZERO);
        assert!((at.y.to_inches() - 2.0).abs() < 1e-9, "{at:?}");
    }

    #[test]
    fn steps_are_summarised_as_runs() {
        use AtStep::{Dim, Hidden, Shown};
        assert_eq!(
            steps_phrase(&[Hidden, Shown, Dim]).as_deref(),
            Some("steps: hidden 1, shown 2, dim 3")
        );
        assert_eq!(
            steps_phrase(&[Hidden, Hidden, Shown, Shown, Shown]).as_deref(),
            Some("steps: hidden 1-2, shown 3-5")
        );
        assert_eq!(
            steps_phrase(&[Shown, Dim, Shown]).as_deref(),
            Some("steps: shown 1, dim 2, shown 3")
        );
    }

    /// Nothing to say is said as nothing.
    ///
    /// An object simply there for the whole slide does not need a line saying
    /// so, and printing one for every object would bury the ones that change.
    #[test]
    fn an_object_that_never_changes_gets_no_phrase() {
        use AtStep::{Hidden, Shown};
        assert_eq!(steps_phrase(&[Shown, Shown, Shown]), None);
        assert_eq!(steps_phrase(&[Hidden, Hidden]), None);
        assert_eq!(steps_phrase(&[Shown]), None, "one step is not a sequence");
        assert_eq!(steps_phrase(&[]), None);
    }

    #[test]
    fn a_name_always_gets_the_same_colour() {
        assert_eq!(colour_of("figure", false), colour_of("figure", false));
        assert_ne!(
            colour_of("figure", false).a,
            colour_of("figure", true).a,
            "a hidden object is the same colour, dimmer"
        );
        let shown = colour_of("figure", false);
        let dim = colour_of("figure", true);
        assert_eq!((shown.r, shown.g, shown.b), (dim.r, dim.g, dim.b));
    }

    fn outlined(name: &str) -> Outlined {
        Outlined {
            name: name.to_string(),
            bounds: stage_core::Rect::nothing(),
            hidden: false,
            placement: None,
            sizing: None,
            origin: None,
            colour: colour_of(name, false),
            focused: false,
            pointed: false,
            detail: false,
            nth: None,
        }
    }

    #[test]
    fn no_two_objects_on_a_slide_share_a_colour() {
        // Eight colours and eight objects: every one different, which a hash
        // alone would not manage -- with five it collides more often than not.
        let mut objects: Vec<Outlined> =
            ["a", "b", "c", "d", "e", "f", "g", "h"].iter().map(|n| outlined(n)).collect();
        distinguish(&mut objects);
        let mut seen: Vec<(u32, u32, u32)> = objects
            .iter()
            .map(|o| (o.colour.r.to_bits(), o.colour.g.to_bits(), o.colour.b.to_bits()))
            .collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 8, "{seen:?}");
    }

    #[test]
    fn the_same_slide_resolves_the_same_way_every_time() {
        // A colour that wandered between frames would be worse than one colour
        // for everything.
        let names = ["ratio", "ternary", "caption", "edge"];
        let once: Vec<f32> = {
            let mut objects: Vec<Outlined> = names.iter().map(|n| outlined(n)).collect();
            distinguish(&mut objects);
            objects.iter().map(|o| o.colour.r).collect()
        };
        for _ in 0..5 {
            let mut objects: Vec<Outlined> = names.iter().map(|n| outlined(n)).collect();
            distinguish(&mut objects);
            let again: Vec<f32> = objects.iter().map(|o| o.colour.r).collect();
            assert_eq!(once, again);
        }
    }

    #[test]
    fn beyond_the_palette_colours_repeat_rather_than_running_out() {
        // Honest: there are eight colours. A ninth object gets one of them
        // again rather than black, or nothing, or a panic.
        let mut objects: Vec<Outlined> = (0..12).map(|n| outlined(&format!("o{n}"))).collect();
        distinguish(&mut objects);
        assert!(objects.iter().all(|o| o.colour.a > 0.0));
    }

    #[test]
    fn different_names_usually_get_different_colours() {
        // Not a guarantee -- eight colours and any number of names -- but a
        // slide that names a handful should not paint them all alike.
        let names = ["figure", "equation", "caption", "map", "legend"];
        let mut colours: Vec<(u32, u32, u32)> = names
            .iter()
            .map(|n| {
                let c = colour_of(n, false);
                (c.r.to_bits(), c.g.to_bits(), c.b.to_bits())
            })
            .collect();
        colours.sort_unstable();
        colours.dedup();
        assert!(colours.len() >= 4, "{colours:?}");
    }

    #[test]
    fn an_offset_of_nothing_draws_nothing() {
        let placement = Placement {
            anchor: Point::new(Abs::ZERO, Abs::ZERO),
            offset: (Abs::ZERO, Abs::ZERO),
            from: (Side::Start, Side::Start),
        };
        assert!(legs(&placement, &[]).is_empty(), "place(top + left) has no arithmetic to show");
    }

    #[test]
    fn both_offsets_draw_a_leg_each_and_say_their_length() {
        let placement = Placement {
            anchor: Point::new(Abs::inches(1.0), Abs::inches(2.0)),
            offset: (Abs::inches(3.0), Abs::inches(-1.5)),
            from: (Side::Start, Side::Start),
        };
        let legs = legs(&placement, &[]);
        assert_eq!(legs.len(), 2);
        assert!(legs[0].2.contains("dx +3.00 in"), "{:?}", legs[0].2);
        assert!(legs[1].2.contains("dy -1.50 in"), "{:?}", legs[1].2);
        // The horizontal leg runs from the anchor; the vertical from the corner.
        assert!(!legs[0].0.is_empty());
        assert!(!legs[1].0.is_empty());
    }

    #[test]
    fn one_offset_draws_one_leg() {
        let placement = Placement {
            anchor: Point::new(Abs::ZERO, Abs::ZERO),
            offset: (Abs::ZERO, Abs::inches(2.0)),
            from: (Side::Start, Side::Start),
        };
        let legs = legs(&placement, &[]);
        assert_eq!(legs.len(), 1);
        assert!(legs[0].2.starts_with("dy"), "{:?}", legs[0].2);
    }

    /// Two labels in the same place are pushed apart, downwards.
    #[test]
    fn overlapping_labels_are_nudged_apart() {
        use stage_scene::{Placement, Shape, Side};

        // Three identical rectangles, all at the same spot, each in its own
        // placement group -- which is what two labels landing together looks
        // like once layout has run.
        let mut scene = Scene::new();
        for _ in 0..3 {
            let group = scene.add_group(None);
            scene.set_placement(
                group,
                Placement {
                    anchor: Point::new(Abs::ZERO, Abs::ZERO),
                    offset: (Abs::ZERO, Abs::ZERO),
                    from: (Side::Start, Side::Start),
                },
            );
            scene.add_shape(
                Some(group),
                Shape::filled(
                    stage_core::Path::rect(stage_core::Rect::from_corners(
                        Point::new(Abs::inches(1.0), Abs::inches(1.0)),
                        Point::new(Abs::inches(3.0), Abs::inches(1.2)),
                    )),
                    stage_core::Paint::solid(Color::WHITE),
                ),
            );
        }
        let ids: Vec<_> =
            scene.nodes().iter().filter(|n| n.placement.is_some()).map(|n| n.id).collect();
        assert!(overlaps(&scene.world_bounds(ids[0]), &scene.world_bounds(ids[1])));

        spread(&mut scene, Abs::inches(9.0));

        // None of them overlaps any other any more...
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert!(
                    !overlaps(&scene.world_bounds(*a), &scene.world_bounds(*b)),
                    "{:?} still overlaps {:?}",
                    scene.world_bounds(*a),
                    scene.world_bounds(*b)
                );
            }
        }
        // ...and none moved sideways or upwards: a label belongs above the
        // thing it names, and it shares a left edge with its box.
        for id in &ids {
            let moved = scene.world_bounds(*id);
            assert_eq!(moved.min.x, Abs::inches(1.0));
            assert!(moved.min.y >= Abs::inches(1.0));
        }
    }

    #[test]
    fn labels_that_do_not_touch_are_left_alone() {
        use stage_scene::{Placement, Shape, Side};

        let mut scene = Scene::new();
        for n in 0..3 {
            let group = scene.add_group(None);
            scene.set_placement(
                group,
                Placement {
                    anchor: Point::new(Abs::ZERO, Abs::ZERO),
                    offset: (Abs::ZERO, Abs::ZERO),
                    from: (Side::Start, Side::Start),
                },
            );
            let y = Abs::inches(1.0 + f64::from(n));
            scene.add_shape(
                Some(group),
                Shape::filled(
                    stage_core::Path::rect(stage_core::Rect::from_corners(
                        Point::new(Abs::inches(1.0), y),
                        Point::new(Abs::inches(3.0), y + Abs::inches(0.2)),
                    )),
                    stage_core::Paint::solid(Color::WHITE),
                ),
            );
        }
        let before: Vec<_> = scene
            .nodes()
            .iter()
            .filter(|n| n.placement.is_some())
            .map(|n| scene.world_bounds(n.id))
            .collect();
        spread(&mut scene, Abs::inches(9.0));
        let after: Vec<_> = scene
            .nodes()
            .iter()
            .filter(|n| n.placement.is_some())
            .map(|n| scene.world_bounds(n.id))
            .collect();
        assert_eq!(before, after, "nothing overlapped, so nothing should have moved");
    }

    /// One placement holding several named things claims none of them.
    ///
    /// The radiometric deck writes a block of three named rows with one
    /// `place`. A row's position is that offset plus however much flow is above
    /// it, so no single offset describes it -- and the overlay drew an arrow
    /// from the block's origin to a box five inches below. Measured over the
    /// whole deck; it was the largest error in either.
    ///
    /// No arrow is better than an arrow that lies: the rows keep their boxes,
    /// their names and their lines.
    #[test]
    fn a_placement_holding_several_names_is_claimed_by_none_of_them() {
        use stage_doc::{Align, Content, HAlign, Item, Page, Relative, TextStyle, VAlign};

        let rows = Content::from(vec![Item::Placed {
            align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
            dx: Relative::from(Abs::inches(1.0)),
            dy: Relative::from(Abs::inches(2.0)),
            body: Content::from(vec![
                Item::Tagged {
                    name: "first".to_string(),
                    body: Content::from("one".to_string()),
                    origin: None,
                },
                Item::Linebreak,
                Item::Tagged {
                    name: "second".to_string(),
                    body: Content::from("two".to_string()),
                    origin: None,
                },
            ]),
            origin: None,
        }]);

        let page = Page {
            width: Abs::inches(16.0),
            height: Abs::inches(9.0),
            fill: None,
            margin: Abs::ZERO,
            text: TextStyle {
                size: Some(Abs::pt(40.0)),
                font: Some("Arial".into()),
                ..TextStyle::default()
            },
        };
        let compiled = crate::Compiled::compile_content(
            &rows,
            page,
            std::path::Path::new("."),
            &crate::FontRequest::default(),
        );
        let Some(scene) = compiled.slides.first() else { return };

        let found = survey(scene);
        assert_eq!(found.len(), 2, "both rows are still outlined: {found:?}");
        for object in &found {
            assert!(
                object.placement.is_none(),
                "`{}` claims an offset the placement did not give it: {:?}",
                object.name,
                object.placement,
            );
        }
    }

    #[test]
    fn a_cross_marks_the_anchor() {
        let path = anchor_mark(Point::new(Abs::inches(1.0), Abs::inches(1.0)));
        assert!(!path.is_empty());
    }
}

/// How close, in viewport points, a measurement snaps to something real.
///
/// A ruler that lands wherever the hand stopped gives numbers like 2.37 in,
/// which are not the numbers anyone wants to type. Snapping to what is already
/// on screen gives 2.40, and says which edge it took.
const SNAP: f64 = 7.0;

/// Which axis a guide constrains.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    /// A vertical line: it fixes an x and says nothing about y.
    X,
    /// A horizontal line: it fixes a y.
    Y,
}

/// A line worth snapping a measurement to, and what to call it.
///
/// A *line* rather than a point, and the two axes snap independently. Points
/// were the first attempt and were wrong for the commonest question there is —
/// "how far in from the left edge is this?" — because the answer wants the
/// page's left edge at whatever height the hand happens to be, and a corner is
/// only ever at the corner.
pub struct Guide {
    /// Which coordinate it fixes.
    pub axis: Axis,
    /// The value it fixes it to.
    pub at: Abs,
    /// What to say about it: `page left`, `figure top`, `ratio anchor`.
    pub what: String,
}

/// Every line on a slide worth snapping a measurement to.
///
/// The page's own edges and centre lines; then, for every named object, its
/// edges, its centre lines, and the anchor its placement measured from.
/// Deliberately not *every* node: a slide has hundreds, most of them
/// unaddressable, and a ruler that snapped to the bounding box of a stray glyph
/// would be worse than one that snapped to nothing.
pub fn guides(slide: &Scene, page: stage_core::Size) -> Vec<Guide> {
    with_grid(slide, page, None)
}

/// The same, plus the grid's own lines when the grid is showing.
///
/// The two tools compose: with the grid up, half an inch is a place you can
/// snap to, which is what a grid is *for* in every other program that has one.
/// When it is not up, its lines are not visible and snapping to them would be
/// snapping to something invisible.
///
/// The grid's lines come **after** the objects', and `snap` and `pull` both take
/// the first of an equal-distance run — so an object's edge wins a tie against a
/// grid line. That is the right way round: lining up with the figure above is a
/// stronger intention than landing on a round number, and the two coincide often
/// enough for it to matter.
pub fn with_grid(slide: &Scene, page: stage_core::Size, grid: Option<f64>) -> Vec<Guide> {
    let mut out = Vec::new();
    let mut add = |axis: Axis, at: Abs, what: String| out.push(Guide { axis, at, what });

    let half = |a: Abs, b: Abs| (a + b) / 2.0;
    add(Axis::X, Abs::ZERO, "page left".into());
    add(Axis::X, half(Abs::ZERO, page.width), "page centre".into());
    add(Axis::X, page.width, "page right".into());
    add(Axis::Y, Abs::ZERO, "page top".into());
    add(Axis::Y, half(Abs::ZERO, page.height), "page middle".into());
    add(Axis::Y, page.height, "page bottom".into());

    for object in survey(slide) {
        let b = object.bounds;
        let name = &object.name;
        add(Axis::X, b.min.x, format!("{name} left"));
        add(Axis::X, half(b.min.x, b.max.x), format!("{name} centre"));
        add(Axis::X, b.max.x, format!("{name} right"));
        add(Axis::Y, b.min.y, format!("{name} top"));
        add(Axis::Y, half(b.min.y, b.max.y), format!("{name} middle"));
        add(Axis::Y, b.max.y, format!("{name} bottom"));
        if let Some(placement) = object.placement {
            add(Axis::X, placement.anchor.x, format!("{name} anchor"));
            add(Axis::Y, placement.anchor.y, format!("{name} anchor"));
        }
    }

    if let Some(step) = grid.filter(|step| *step > 0.0) {
        let mut at = step;
        while at < page.width.to_inches() - 1e-9 {
            add(Axis::X, Abs::inches(at), format!("{at} in"));
            at += step;
        }
        let mut at = step;
        while at < page.height.to_inches() - 1e-9 {
            add(Axis::Y, Abs::inches(at), format!("{at} in"));
            at += step;
        }
    }
    out
}

/// A line a gesture snapped to: which axis, where, and what to call it.
///
/// A named type rather than a tuple, because it travels from `pull` through the
/// session to the overlay and a `(Axis, Abs, String)` at each stop says nothing
/// about which of the three is which.
pub type Snapped = (Axis, Abs, String);

/// The nearest guide on each axis, if either is within snapping distance.
///
/// `zoom` because [`SNAP`] is a distance on the *screen*: a ruler zoomed in
/// eight times should be eight times more precise, not eight times more
/// magnetic — otherwise zooming in to place something accurately makes the tool
/// worse exactly where it is most needed.
///
/// The axes snap independently, so a point can take its x from the page's left
/// edge and its y from a figure's top, which is a thing an author routinely
/// wants to know.
pub fn snap(guides: &[Guide], to: Point, zoom: f64) -> (Option<&Guide>, Option<&Guide>) {
    let reach = SNAP / zoom.max(1e-6);
    let nearest = |axis: Axis, value: Abs| {
        guides
            .iter()
            .filter(|guide| guide.axis == axis)
            .map(|guide| (guide, (guide.at - value).to_pt().abs()))
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(guide, _)| guide)
    };
    (nearest(Axis::X, to.x), nearest(Axis::Y, to.y))
}

/// The line of Rust that would put a thing where it is.
///
/// The whole idea, stated in one function: you point at something on the slide
/// and get back the expression that produced it, ready to paste. Not a
/// description of the placement — the placement.
///
/// ```text
/// place(Top + Left).at(inches(0.90), inches(2.00))
/// ```
///
/// # Where the words come from
///
/// From `stage_doc`'s own alignment enums, formatted with `Debug`, rather than
/// from string literals here. `Top`, `Horizon`, `Bottom`, `Left`, `Center`,
/// `Right` are the names an author types, and they are those enums' variants;
/// spelling them out here would be a second copy free to drift from the first.
/// `stage-runtime` cannot see `stage-deck`, where `place` itself lives, so the
/// call's *shape* is written out — and `crates/stage/tests/expression.rs`
/// checks it against what the builders actually produce.
///
/// One axis at a time, so a placement with only a vertical offset gets `.dy(..)`
/// rather than `.at(inches(0.00), ..)`, which is what an author would have
/// written and is shorter to read.
pub fn expression(placement: &Placement) -> String {
    // The two halves are in `arrange`, which says each on its own: what a
    // thing is anchored to does not change when it is moved, and the offset is
    // the whole of what does.
    format!(
        "{}{}",
        crate::arrange::anchored(placement.from),
        crate::arrange::offset_call(placement.offset)
    )
}

/// The placement group of the smallest named object containing a point.
///
/// Only objects a *placement* put somewhere: something laid out in flow has no
/// offset to change, and moving it would be a lie about what the deck says.
/// Smallest, for the reason the source expression uses the smallest — a caption
/// inside a figure is what you meant when you pointed at the caption.
pub fn carrier_under(slide: &Scene, world: Point) -> Option<NodeId> {
    carrier_near(slide, world, Abs::ZERO)
}

/// The same, allowing the point to sit `reach` outside an object's edge.
///
/// A resize handle lives *on* an edge, and `Rect::contains` is exclusive there:
/// pressing exactly on the right edge of a figure found nothing at all, so the
/// handle could not be grabbed from the one place it looks like it is. Reaching
/// a little outside is also how every resize handle anybody has used behaves.
pub fn carrier_near(slide: &Scene, world: Point, reach: Abs) -> Option<NodeId> {
    slide
        .nodes()
        .iter()
        .filter(|node| node.placement.is_some())
        .filter(|node| {
            let bounds = slide.world_bounds(node.id);
            bounds.width() > Abs::ZERO
                && bounds.height() > Abs::ZERO
                && world.x >= bounds.min.x - reach
                && world.x <= bounds.max.x + reach
                && world.y >= bounds.min.y - reach
                && world.y <= bounds.max.y + reach
        })
        .map(|node| node.id)
        .min_by(|a, b| {
            let area = |id: &NodeId| {
                let r = slide.world_bounds(*id);
                r.width().to_pt() * r.height().to_pt()
            };
            area(a).total_cmp(&area(b))
        })
}

/// The named node a placement belongs to: itself, a child, or an ancestor.
///
/// All three orders occur and mean the same thing. `tag(name, place(..))` puts
/// the name *above* the placement; `place(..).body(tag(name, ..))` puts it
/// *below*. Searching only upwards — which this did — silently found nothing
/// for the second form, which is the one every deck in this repository writes.
pub fn named_for(slide: &Scene, carrier: NodeId) -> Option<NodeId> {
    if slide.get(carrier).is_some_and(|node| node.name.is_some()) {
        return Some(carrier);
    }
    // Below, before looking up: the nearest name wins, and a tag inside a
    // placement is nearer than one wrapping the whole slide.
    //
    // Breadth-first rather than a look at the immediate children, because how
    // deep the name sits depends on what is inside the tag: a tag around a
    // figure is the placement's own child, and a tag around *text* has a line
    // group between them. A depth-1 search found the first and silently missed
    // the second.
    //
    // Nothing when two names tie at the same depth: the placement did not put
    // one of them there rather than the other, and picking would be a guess.
    let below = shallowest_named(slide, carrier);
    below.or_else(|| {
        slide
            .ancestors(carrier)
            .into_iter()
            .find(|id| slide.get(*id).is_some_and(|node| node.name.is_some()))
    })
}

/// What the deck calls the thing a placement put somewhere, when that thing
/// is the placement's alone.
///
/// Not the nearest name whatever it is on: a `place` inside a tagged group
/// that holds five others is not *called* what the group is, and a list of
/// changes that said it was would send somebody to move the wrong thing.
pub fn name_placed(slide: &Scene, carrier: NodeId) -> Option<String> {
    let named = named_for(slide, carrier).filter(|id| carrier_of(slide, *id) == Some(carrier))?;
    Some(slide.get(named)?.name.as_ref()?.as_str().to_string())
}

/// Every placement on a slide, named or not.
///
/// What a *still* wants. The window shows the named ones and whatever is under
/// the pointer, because on screen a box round everything is a thicket and the
/// pointer is how you say which one you mean. A picture written to a file has
/// no pointer, so that rule leaves nothing to look at — for the ergodic
/// reference deck, which names not one thing in forty-four slides, it leaves
/// literally nothing.
///
/// A still is for studying rather than for glancing at, and it can be zoomed
/// into. So it gets all of them.
///
/// Deduplicated by bounds, because a named object and the placement inside it
/// are one thing drawn twice.
pub fn everything(slide: &Scene) -> Vec<Outlined> {
    let mut out: Vec<Outlined> = survey(slide);
    for node in slide.nodes() {
        if node.placement.is_none() {
            continue;
        }
        let bounds = slide.world_bounds(node.id);
        if bounds.width() <= Abs::ZERO || bounds.height() <= Abs::ZERO {
            continue;
        }
        if out.iter().any(|already| already.bounds == bounds) {
            continue;
        }
        // A placement adopts a name only when the two really are one thing:
        // the name is the *only* one under it, and that name's own carrier is
        // this placement. Measuring found both ways for this to be false, and
        // both drew an arrow that missed its box by inches.
        //
        // One `place` holding three tags -- a block of three named rows -- took
        // the bounds of whichever row `named_for` reached first, five inches
        // below where the arrow pointed. And one tag *above* many placements --
        // a group of labels on a pie chart -- gave every one of them the whole
        // group's bounds.
        //
        // Where it is not one thing, the placement is drawn as itself. That is
        // what it is: an unnamed placement inside something named.
        let named = named_for(slide, node.id)
            .filter(|id| carrier_of(slide, *id) == Some(node.id))
            .filter(|_| sole_name_under(slide, node.id));
        let outlined = named.unwrap_or(node.id);
        let name = named
            .and_then(|id| slide.get(id))
            .and_then(|node| node.name.as_ref())
            .map_or_else(String::new, |name| name.as_str().to_string());
        let hidden = slide.get(outlined).is_some_and(stage_scene::Node::is_hidden);
        out.push(Outlined {
            colour: colour_of(&name, hidden),
            focused: false,
            pointed: false,
            detail: false,
            nth: None,
            sizing: sizing_under(slide, outlined).or_else(|| sizing_under(slide, node.id)),
            placement: in_world(slide, node.id),
            origin: slide.get(outlined).and_then(|n| n.origin).or(node.origin),
            name,
            bounds: slide.world_bounds(outlined),
            hidden,
        });
    }
    distinguish(&mut out);
    out
}

/// Whether one node's bounds are the same rectangle as another's.
///
/// Within a point, because the two are the same ink measured twice and floating
/// point is floating point.
fn covers(slide: &Scene, inner: NodeId, outer: NodeId) -> bool {
    let (a, b) = (slide.world_bounds(inner), slide.world_bounds(outer));
    let near = |x: Abs, y: Abs| (x - y).to_pt().abs() < 1.0;
    near(a.min.x, b.min.x)
        && near(a.min.y, b.min.y)
        && near(a.max.x, b.max.x)
        && near(a.max.y, b.max.y)
}

/// Whether exactly one named node sits at or below this one.
///
/// Zero is fine — the placement is simply unnamed. Several means the placement
/// is a container for named things rather than being one, and adopting any of
/// their names would be picking one of several arbitrarily.
fn sole_name_under(slide: &Scene, from: NodeId) -> bool {
    let mut found = 0usize;
    let mut stack = vec![from];
    while let Some(id) = stack.pop() {
        let Some(node) = slide.get(id) else { continue };
        if node.name.is_some() {
            found += 1;
            if found > 1 {
                return false;
            }
        }
        stack.extend(node.children.iter().copied());
    }
    found == 1
}

/// The nearest stated size at or below a node.
///
/// At or below, because the size is on the box or the image rather than on the
/// tag or the placement around it. Breadth-first and refusing a tie, for the
/// same reason [`named_for`] does: two sizes at one depth means the thing being
/// pointed at is not one sized object, and guessing which would show an author
/// a number they did not write.
pub fn sizing_under(slide: &Scene, from: NodeId) -> Option<Sizing> {
    if let Some(sizing) = slide.get(from).and_then(|node| node.sizing.as_ref()) {
        return Some(**sizing);
    }
    let mut level: Vec<NodeId> =
        slide.get(from).into_iter().flat_map(|node| node.children.iter().copied()).collect();
    while !level.is_empty() {
        let sized: Vec<Sizing> = level
            .iter()
            .filter_map(|id| slide.get(*id))
            .filter_map(|node| node.sizing.as_ref().map(|sizing| **sizing))
            .collect();
        match sized.as_slice() {
            [only] => return Some(*only),
            [] => {}
            _ => return None,
        }
        level = level
            .iter()
            .filter_map(|id| slide.get(*id))
            .flat_map(|node| node.children.iter().copied())
            .collect();
    }
    None
}

/// How a stated size reads in a deck: `.width(inches(6.20))`.
///
/// Empty when nothing was stated, so a caller can append it to a placement
/// expression unconditionally and get the right thing either way.
pub fn size_expression(sizing: Option<&Sizing>) -> String {
    let Some(sizing) = sizing else { return String::new() };
    let mut out = String::new();
    if let Some(width) = sizing.width {
        out.push_str(&format!(".width(inches({:.2}))", shown(width)));
    }
    if let Some(height) = sizing.height {
        out.push_str(&format!(".height(inches({:.2}))", shown(height)));
    }
    out
}

/// The nearest named node below a starting point, breadth-first.
///
/// `None` if there is none, or if two sit at the same depth.
fn shallowest_named(slide: &Scene, from: NodeId) -> Option<NodeId> {
    let mut level: Vec<NodeId> =
        slide.get(from).into_iter().flat_map(|node| node.children.iter().copied()).collect();
    while !level.is_empty() {
        let named: Vec<NodeId> = level
            .iter()
            .copied()
            .filter(|id| slide.get(*id).is_some_and(|node| node.name.is_some()))
            .collect();
        match named.as_slice() {
            [only] => return Some(*only),
            [] => {}
            _ => return None,
        }
        level = level
            .iter()
            .filter_map(|id| slide.get(*id))
            .flat_map(|node| node.children.iter().copied())
            .collect();
    }
    None
}

/// The placement under a point, described the way a named object is.
///
/// Named or not. Every `place(..)` leaves a placement in the scene, so there is
/// no reason the tool should only work on the handful of things a deck happened
/// to tag — a heading, a page number and a caption are exactly the things whose
/// offsets get fiddled with, and naming one first only to nudge it is a step
/// nobody should have to take.
///
/// Its `name` is the nearest name at or above it, or empty. Its colour is that
/// name's, so pointing at an object already outlined does not draw it twice in
/// two colours.
pub fn at_point(slide: &Scene, world: Point) -> Option<Outlined> {
    of_carrier(slide, carrier_under(slide, world)?)
}

/// One placement, described the way a named object is.
///
/// The half of [`at_point`] that does not depend on how the placement was
/// chosen. Under a pointer it is the smallest one there; while a slide is being
/// arranged it is whichever a hand took (§58b), which on a slide where things
/// overlap is often not the smallest.
pub fn of_carrier(slide: &Scene, carrier: NodeId) -> Option<Outlined> {
    slide.get(carrier)?.placement.as_ref()?;
    let named = named_for(slide, carrier);
    let name = named
        .and_then(|id| slide.get(id))
        .and_then(|node| node.name.as_ref())
        .map_or_else(String::new, |name| name.as_str().to_string());
    // The named group's bounds when there is one, so pointing at a tagged
    // figure outlines the figure rather than the placement inside the tag.
    let outlined = named.unwrap_or(carrier);
    let hidden = slide.get(outlined).is_some_and(stage_scene::Node::is_hidden);
    Some(Outlined {
        colour: colour_of(&name, hidden),
        focused: false,
        pointed: false,
        detail: false,
        nth: None,
        sizing: sizing_under(slide, outlined).or_else(|| sizing_under(slide, carrier)),
        placement: in_world(slide, carrier),
        origin: slide
            .get(outlined)
            .and_then(|node| node.origin)
            .or_else(|| slide.get(carrier).and_then(|node| node.origin)),
        name,
        bounds: slide.world_bounds(outlined),
        hidden,
    })
}

/// Every guide except those belonging to one object.
///
/// What a drag snaps to. Excluding the object being dragged, or its own edges
/// would hold it in place and it would never move at all.
pub fn guides_excluding(
    slide: &Scene,
    page: stage_core::Size,
    ignore: NodeId,
    grid: Option<f64>,
) -> Vec<Guide> {
    // A named object whose placement is the one being dragged, or which sits
    // *under* it: both move with the drag, so neither can hold it still.
    let mine: Vec<String> = slide
        .nodes()
        .iter()
        .filter(|node| node.name.is_some())
        .filter(|node| {
            carrier_of(slide, node.id) == Some(ignore)
                || node.id == ignore
                || slide.is_ancestor(ignore, node.id)
        })
        .filter_map(|node| node.name.as_ref().map(|n| n.as_str().to_string()))
        .collect();
    with_grid(slide, page, grid)
        .into_iter()
        .filter(|guide| !mine.iter().any(|name| guide.what.starts_with(&format!("{name} "))))
        .collect()
}

/// The smallest correction that puts one of a box's lines onto a guide.
///
/// `xs` and `ys` are the box's left, centre and right, and top, middle and
/// bottom, at the position it is being dragged to. Each axis is considered on
/// its own, so a box can snap horizontally to one thing and vertically to
/// another — which is what lining a figure up under a title actually is.
pub fn pull(guides: &[Guide], xs: &[Abs], ys: &[Abs], zoom: f64) -> ((Abs, Abs), Vec<Snapped>) {
    let reach = SNAP / zoom.max(1e-6);
    let best = |axis: Axis, lines: &[Abs]| {
        guides
            .iter()
            .filter(|guide| guide.axis == axis)
            .flat_map(|guide| lines.iter().map(move |line| (guide, guide.at - *line)))
            .map(|(guide, correction)| (guide, correction, correction.to_pt().abs()))
            .filter(|(_, _, distance)| *distance <= reach)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(guide, correction, _)| (correction, guide))
    };
    let x = best(Axis::X, xs);
    let y = best(Axis::Y, ys);
    // Which lines were taken, so the drag can *show* them: snapping was
    // invisible, and an object that stopped where a guide was looked like it
    // had jumped rather than lined up with something.
    let took = [x.as_ref(), y.as_ref()]
        .into_iter()
        .flatten()
        .map(|(_, guide)| (guide.axis, guide.at, guide.what.clone()))
        .collect();
    (
        (
            x.map_or(Abs::ZERO, |(correction, _)| correction),
            y.map_or(Abs::ZERO, |(correction, _)| correction),
        ),
        took,
    )
}

/// Nudges overlapping labels apart, downwards.
///
/// The overlay puts each label where it belongs — above its box, beside its
/// arrow — and two objects close together put two labels in the same place. A
/// name printed over another name is worse than either alone, and on a slide
/// that names several things it happened constantly.
///
/// Done **after** layout by translating the groups rather than by laying out
/// again with different offsets: a second layout pass costs as much as the
/// first (§68), and moving a group is a transform.
///
/// Downwards only. A label belongs above the thing it names, so pushing one up
/// would take it further from its subject, and pushing sideways would break the
/// left edge they share with their boxes.
///
/// `floor` is the lowest a label may be put. Nothing is pushed past it: a label
/// off the bottom of the page says nothing at all, which is worse than one
/// overlapping its neighbour.
pub fn spread(scene: &mut Scene, floor: Abs) {
    let mut placed: Vec<NodeId> =
        scene.nodes().iter().filter(|node| node.placement.is_some()).map(|node| node.id).collect();
    // Topmost first, so a label pushed down is only ever compared against ones
    // already settled and the pass converges in one sweep.
    placed.sort_by(|a, b| {
        scene.world_bounds(*a).min.y.to_pt().total_cmp(&scene.world_bounds(*b).min.y.to_pt())
    });

    let gap = GAP;
    let mut settled: Vec<stage_core::Rect> = Vec::new();
    for id in placed {
        let mut bounds = scene.world_bounds(id);
        if bounds.width() <= Abs::ZERO {
            continue;
        }
        let mut push = Abs::ZERO;
        // Repeated because moving clear of one label can land on the next.
        // Bounded by the number already settled, which is the most it can
        // possibly have to step past.
        for _ in 0..settled.len() + 1 {
            let Some(hit) = settled.iter().find(|other| overlaps(other, &bounds)) else {
                break;
            };
            let step = hit.max.y + gap - bounds.min.y;
            push += step;
            bounds = stage_core::Rect::from_corners(
                Point::new(bounds.min.x, bounds.min.y + step),
                Point::new(bounds.max.x, bounds.max.y + step),
            );
        }
        // Never past the bottom of the page. A label pushed off the edge is
        // worse than one overlapping its neighbour: an overlap is hard to read
        // and a label that is not there says nothing at all. This is how the
        // page number's label went missing -- it sits at the very bottom, so
        // the *first* push took it off.
        let push = push.min((floor - scene.world_bounds(id).min.y).max(Abs::ZERO));
        if push > Abs::ZERO {
            scene.set_transform(id, Transform::translate(Abs::ZERO, push));
        }
        settled.push(scene.world_bounds(id));
    }
    raise(scene, Abs::ZERO);
}

/// How much clear air to leave between two labels.
const GAP: Abs = Abs::pt(1.5);

/// A second sweep, from the bottom, pushing *up* whatever the first could not
/// push down.
///
/// The first sweep goes downwards and stops at the floor, so a cluster sitting
/// on the bottom edge cannot resolve: on nearly every slide of both reference
/// decks the page number's `dx` and `dy` labels ended up an eighth of an inch
/// apart and overlapping, which matters because a label's plate is opaque and
/// hides the text beneath it.
///
/// Going the other way settles exactly that cluster and nothing else: a label
/// with room below it was already moved, so it is not overlapping anything by
/// the time this runs.
fn raise(scene: &mut Scene, ceiling: Abs) {
    let mut placed: Vec<NodeId> =
        scene.nodes().iter().filter(|node| node.placement.is_some()).map(|node| node.id).collect();
    // Bottom-most first, mirroring the first sweep.
    placed.sort_by(|a, b| {
        scene.world_bounds(*b).max.y.to_pt().total_cmp(&scene.world_bounds(*a).max.y.to_pt())
    });

    let mut settled: Vec<stage_core::Rect> = Vec::new();
    for id in placed {
        let mut bounds = scene.world_bounds(id);
        if bounds.width() <= Abs::ZERO {
            continue;
        }
        let mut lift = Abs::ZERO;
        for _ in 0..settled.len() + 1 {
            let Some(hit) = settled.iter().find(|other| overlaps(other, &bounds)) else {
                break;
            };
            let step = bounds.max.y - hit.min.y + GAP;
            lift += step;
            bounds = stage_core::Rect::from_corners(
                Point::new(bounds.min.x, bounds.min.y - step),
                Point::new(bounds.max.x, bounds.max.y - step),
            );
        }
        // Not off the top, for the same reason the first sweep does not go off
        // the bottom.
        let room = (scene.world_bounds(id).min.y - ceiling).max(Abs::ZERO);
        let lift = lift.min(room);
        if lift > Abs::ZERO {
            let already = scene.get(id).map_or(Abs::ZERO, |node| node.transform.f);
            scene.set_transform(id, Transform::translate(Abs::ZERO, already - lift));
        }
        settled.push(scene.world_bounds(id));
    }
}

/// Whether two rectangles share any area.
fn overlaps(a: &stage_core::Rect, b: &stage_core::Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// A length in inches, rounded to hundredths, for showing to a person.
///
/// Rounds first and then normalises **negative zero**, which is a real thing a
/// reader sees: the radiometric deck has a figure whose top edge lands a
/// millionth of an inch above the page, and `names` reported it at
/// `(2.20, -0.00)`. That is not a number anybody would write, and a reader who
/// notices it wonders what it means rather than reading past it.
///
/// Hundredths because that is the precision every number this overlay shows is
/// quoted at, and rounding at the point of *display* rather than in each
/// `format!` means two places cannot disagree about it.
pub fn shown(value: Abs) -> f64 {
    let rounded = (value.to_inches() * 100.0).round() / 100.0;
    // `+ 0.0` turns -0.0 into 0.0 and leaves everything else alone.
    rounded + 0.0
}

#[cfg(test)]
mod shown_tests {
    use super::*;

    #[test]
    fn a_negative_zero_is_shown_as_zero() {
        // A figure a millionth of an inch above the page: `-0.00` is not a
        // number anybody would write.
        assert_eq!(format!("{:.2}", shown(Abs::inches(-0.000_001))), "0.00");
        assert_eq!(format!("{:+.2}", shown(Abs::inches(-0.000_001))), "+0.00");
    }

    #[test]
    fn real_negatives_keep_their_sign() {
        assert_eq!(format!("{:.2}", shown(Abs::inches(-0.9))), "-0.90");
        assert_eq!(format!("{:.2}", shown(Abs::inches(-0.006))), "-0.01");
    }

    #[test]
    fn ordinary_numbers_are_unchanged() {
        assert_eq!(format!("{:.2}", shown(Abs::inches(6.2))), "6.20");
        assert_eq!(format!("{:.2}", shown(Abs::inches(0.0))), "0.00");
    }
}
