//! Arranging a slide by hand, and saying what the deck would have to say
//! (AGENTS.md §58b).
//!
//! Getting a figure into the right place by typing a number, rebuilding and
//! looking is slow enough that people stop doing it and settle for nearly
//! right. So: take hold of the thing, put it where it should be, and be told
//! which line of the deck to change and what it should now say.
//!
//! **The deck is not edited.** It is a Rust program and the text is the truth;
//! this is a way of *finding the number*, not a second place a slide can be
//! written. What moves is the scene, until the deck is rebuilt, and everything
//! here is in service of the list of changes that comes out.
//!
//! # What lives here
//!
//! The parts of it that are not the session's:
//!
//! - **which thing a hand is on**, when several are under it ([`stack_at`]);
//! - **how far it moved**, in the coordinates its offset is written in, which
//!   are not the page's when it sits inside something turned or zoomed
//!   ([`into_parent`]);
//! - **what the deck would have to say** ([`Change`]), and the list of those
//!   ([`ledger`], [`report`]);
//! - **how a move outlives a rebuild** ([`MovedLook`]).
//!
//! The session holds the state and calls these. Nothing here can change a
//! scene.

use stage_core::{Abs, Color, FillRule, NodeId, Origin, Point, Rect, Size};
use stage_scene::{NodeKind, Placement, Scene, Side};

use crate::outline::shown;

/// Everything placed under a point, the one a press takes first.
///
/// # The order
///
/// **What is drawn on top comes first.** A hand takes hold of what the eye is
/// on, and the eye is on whatever was drawn last at that point (§12). So the
/// ink under the pointer is asked for, top first, and each piece of it names
/// the placement that put it there. A caption drawn over a figure is the
/// caption; a panel drawn over a figure is the panel, however much smaller the
/// figure is.
///
/// **Then its containers, innermost first.** A `place` inside the body of
/// another is the more particular of the two, and a second press reaches the
/// one around it.
///
/// **Then what is behind**, in the same way, down through the slide.
///
/// **Then the placements whose box is under the point though none of their
/// ink is**, smallest first. The hollow of a stroked box, the leading between
/// two lines of a paragraph, the margin inside a panel: the pointer is over
/// the thing as far as anybody holding a mouse is concerned, and with nothing
/// else to go on the smallest box is the likeliest meaning -- which is the
/// rule this replaces, kept for the one case it was right about.
///
/// # What is not in it
///
/// Anything a step has hidden, anything faded to nothing, and anything a
/// window has clipped out of sight. A thing that cannot be seen cannot be
/// aimed at, and one moved by accident could not be seen to have moved.
///
/// `reach` is how near a drawn *line* the point has to be to be on it: a rule
/// half a point wide is something a hand can see and cannot hit.
pub fn stack_at(scene: &Scene, world: Point, reach: Abs) -> Vec<NodeId> {
    let placed = scene.placed_showing();
    let is_placed = |id: NodeId| placed.iter().any(|(carrier, _)| *carrier == id);

    let mut out: Vec<NodeId> = Vec::new();
    for ink in scene.drawn_at(world).into_iter().rev().filter(|id| inked(scene, *id, world, reach))
    {
        for id in std::iter::once(ink).chain(scene.ancestors(ink)) {
            if is_placed(id) && !out.contains(&id) {
                out.push(id);
            }
        }
    }

    // Topmost first before the sort, and the sort is stable: two boxes of one
    // size are taken in the order they are drawn over each other.
    let mut boxes: Vec<(NodeId, f64)> = placed
        .iter()
        .rev()
        .filter(|(id, showing)| showing.contains(world) && !out.contains(id))
        .map(|(id, showing)| (*id, showing.width().to_pt() * showing.height().to_pt()))
        .collect();
    boxes.sort_by(|a, b| a.1.total_cmp(&b.1));
    out.extend(boxes.into_iter().map(|(id, _)| id));
    out
}

/// How finely a curve is cut up to ask whether a point is inside it, in page
/// points. A hand is not aiming to a tenth of a point.
const FLATNESS: f64 = 0.25;

/// Whether something the scene says is under a point has *ink* there.
///
/// [`Scene::drawn_at`] answers by bounding box, which is right for a picture
/// and for a run of text and is wrong for a shape: the box round an outlined
/// rectangle is the whole of its inside, so a border drawn round three figures
/// was "on top of" all three, and the box round a diagonal rule is most of a
/// slide. A shape is asked properly here -- inside its fill by its own fill
/// rule, or within reach of its stroke.
///
/// A glyph is left to its box. It sits under a run of text that has already
/// answered for the whole word, and where it does not -- a layer of a colour
/// glyph -- the box of one letter is as fine as anybody points.
fn inked(scene: &Scene, id: NodeId, world: Point, reach: Abs) -> bool {
    let Some(node) = scene.get(id) else { return false };
    let NodeKind::Shape(shape) = &node.kind else { return true };
    if node.text.is_some() || shape.glyph.is_some() {
        return true;
    }
    let to_world = scene.world_transform(id);
    let contours = shape.path.flatten(to_world, FLATNESS);
    let (x, y) = (world.x.to_pt(), world.y.to_pt());

    if let Some(fill) = &shape.fill {
        // The winding number and the crossing count in one pass, with every
        // contour closed, which is how a fill treats them.
        let (mut winding, mut crossings) = (0i32, 0u32);
        for contour in &contours {
            let points = &contour.points;
            for (n, a) in points.iter().enumerate() {
                let b = points[(n + 1) % points.len()];
                let left = (b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1]);
                if a[1] <= y && b[1] > y && left > 0.0 {
                    winding += 1;
                    crossings += 1;
                } else if a[1] > y && b[1] <= y && left < 0.0 {
                    winding -= 1;
                    crossings += 1;
                }
            }
        }
        let inside = match fill.fill_rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => crossings % 2 == 1,
        };
        if inside {
            return true;
        }
    }

    let Some(style) = &shape.stroke else { return false };
    // Half the stroke as it is drawn on the page, and the reach beyond it.
    let near = style.stroke.width.to_pt() * to_world.scale_factor() / 2.0 + reach.to_pt();
    contours.iter().any(|contour| {
        let points = &contour.points;
        let segments = if contour.closed { points.len() } else { points.len().saturating_sub(1) };
        (0..segments).any(|n| {
            let (a, b) = (points[n], points[(n + 1) % points.len()]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let along = match dx * dx + dy * dy {
                length if length > 0.0 => {
                    (((x - a[0]) * dx + (y - a[1]) * dy) / length).clamp(0.0, 1.0)
                }
                _ => 0.0,
            };
            (x - (a[0] + dx * along)).hypot(y - (a[1] + dy * along)) <= near
        })
    })
}

/// Whether a point is on something drawn that no placement put there.
///
/// Content laid out in flow, which looks exactly like something that can be
/// moved and has no offset to change. Asked when a click lands on nothing
/// placed, so that it can say why nothing was picked up.
///
/// The page's own fill is not such a thing. It is drawn under every point of
/// every slide that has a background, and counting it made a click on bare
/// background explain itself as a click on flowing content.
pub fn flows_at(scene: &Scene, world: Point, reach: Abs, page: Size) -> bool {
    let whole = Rect::from_origin_size(Point::ZERO, page);
    let is_page = |id: NodeId| {
        scene.get(id).is_some_and(|node| {
            let NodeKind::Shape(shape) = &node.kind else { return false };
            let bounds = shape.path.control_bounds();
            node.parent.is_none()
                && bounds.min.approx_eq(whole.min, Abs::pt(0.5))
                && bounds.max.approx_eq(whole.max, Abs::pt(0.5))
        })
    };
    scene.drawn_at(world).into_iter().any(|id| !is_page(id) && inked(scene, id, world, reach))
}

/// A movement across the page, as a movement in the coordinates a placement's
/// offset is written in.
///
/// An offset is measured in the placement's *parent's* coordinates. For a
/// `place` straight on a slide those are the page's and there is nothing to
/// do. Inside a window that has been zoomed to twice (§19b) an inch on the
/// page is half an inch of offset; inside something turned a quarter of the
/// way round, a drag to the right is an offset *down*. Adding the page's
/// movement to the offset unconverted moved such a thing the wrong distance or
/// the wrong way, and announced a number that was not the one to type.
///
/// A parent that cannot be inverted -- scaled to nothing -- leaves the
/// movement as it is: there is no right answer, and not moving is worse than
/// moving plausibly.
pub fn into_parent(scene: &Scene, carrier: NodeId, dx: Abs, dy: Abs) -> (Abs, Abs) {
    let Some(parent) = scene.get(carrier).and_then(|node| node.parent) else {
        return (dx, dy);
    };
    let Some(back) = scene.world_transform(parent).invert() else {
        return (dx, dy);
    };
    let moved = back.apply_vector(Point::new(dx, dy));
    (moved.x, moved.y)
}

/// Every placement on a slide, hidden or not, in the order the deck wrote them.
///
/// The tree rather than the arena, for the reason [`Scene::named`] gives: an
/// arena slot is used again after a live update, so its order stops being the
/// deck's the first time a solver speaks.
pub fn placements(scene: &Scene) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack: Vec<NodeId> = scene.roots().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(node) = scene.get(id) else { continue };
        if node.placement.is_some() {
            found.push(id);
        }
        stack.extend(node.children.iter().rev().copied());
    }
    found
}

/// How many placements one line of a deck wrote: on one slide, and in all of
/// them.
///
/// One means the line is that object's own. More means a helper that is not
/// `#[track_caller]`, or a loop: the line holds an *expression* that came out
/// differently each time, and there is no number on it to replace.
pub fn written_by<'a>(
    origin: Origin,
    here: &Scene,
    deck: impl Iterator<Item = &'a Scene>,
) -> (usize, usize) {
    let count = |scene: &Scene| {
        scene
            .nodes()
            .iter()
            .filter(|node| node.placement.is_some() && node.origin == Some(origin))
            .count()
    };
    (count(here), deck.map(count).sum())
}

/// One thing moved from where the deck put it, and what the deck would have to
/// say to put it there.
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    /// The slide it is on, counted from nought.
    pub slide: usize,
    /// The `place(..)` to change, if the builders wrote it.
    ///
    /// The placement's own line and not the line of a `tag` around it: a tag
    /// is nearer to what an author recognises, and it is not where the number
    /// is.
    pub origin: Option<Origin>,
    /// What the deck calls it, or nothing.
    pub name: String,
    /// The sides it is anchored to, across and then down.
    pub from: (Side, Side),
    /// The offset the deck gives it.
    pub was: (Abs, Abs),
    /// The offset it has now.
    pub now: (Abs, Abs),
    /// How many placements its line wrote, here and in the whole deck.
    pub shares: (usize, usize),
    /// Which edges of the page it now runs past, if it ran past none before.
    pub past: Vec<&'static str>,
}

impl Change {
    /// What the line should now say.
    ///
    /// The `place(..)` and nothing after it. A size the deck states is on the
    /// box or the figure *inside* the placement, which is another call and
    /// usually another line, and has not changed: printing it here made a line
    /// no deck could contain, `place(..).at(..).width(..)`, and made the list
    /// half as wide as the slide it is drawn over.
    pub fn line(&self) -> String {
        format!("{}{}", anchored(self.from), offset_call(self.now))
    }

    /// The offset it has in the deck, as the deck would have written it.
    pub fn was_call(&self) -> String {
        match offset_call(self.was) {
            call if call.is_empty() => "no offset".to_string(),
            call => call,
        }
    }

    /// How far it has come, an axis at a time, leaving out an axis it has not
    /// moved along.
    ///
    /// The half of the answer that is still true when the line holds an
    /// expression rather than a number: `inches(1.0 + 2.0 * n)` has no 4.00 on
    /// it to replace with 4.40, and "0.40 further" is something to do to it.
    pub fn delta(&self) -> String {
        let (dx, dy) = (shown(self.now.0 - self.was.0), shown(self.now.1 - self.was.1));
        match (dx != 0.0, dy != 0.0) {
            (true, true) => format!("dx {dx:+.2}  dy {dy:+.2}"),
            (true, false) => format!("dx {dx:+.2}"),
            (false, true) => format!("dy {dy:+.2}"),
            (false, false) => "back where it was".to_string(),
        }
    }

    /// Where the line is, as an overlay has room to say it.
    pub fn place(&self) -> String {
        self.origin.map_or_else(|| format!("slide {}", self.slide + 1), |origin| origin.to_string())
    }

    /// Where the line is, as a terminal or an editor can open it.
    ///
    /// The whole path, the line and the column, which is the form `rustc`
    /// writes and so the form every editor's terminal already turns into a
    /// link.
    pub fn place_in_full(&self) -> String {
        self.origin.map_or_else(
            || format!("slide {}", self.slide + 1),
            |origin| format!("{}:{}:{}", origin.file, origin.line, origin.column),
        )
    }

    /// What somebody about to edit that line should know first.
    pub fn cautions(&self) -> Vec<String> {
        let mut out = Vec::new();
        let (here, everywhere) = self.shares;
        if everywhere > 1 {
            // Said as a count of what else moves, because that is the
            // consequence: a number changed in a helper is changed for every
            // call of it.
            let scope = if everywhere > here {
                format!("{everywhere} things across the deck")
            } else {
                format!("{here} things on this slide")
            };
            out.push(format!(
                "that line places {scope}: a change there moves them all by {}",
                self.delta()
            ));
        }
        if !self.past.is_empty() {
            out.push(format!(
                "it now runs past the page's {} edge, where a rebuild may set it differently",
                self.past.join(" and ")
            ));
        }
        out
    }
}

/// `place(Top + Left)`, in the words a deck writes.
///
/// From `stage_doc`'s own alignment enums, formatted with `Debug`, rather than
/// from string literals here: see [`crate::outline::expression`], which this is
/// the first half of.
pub fn anchored(from: (Side, Side)) -> String {
    use stage_doc::{HAlign, VAlign};

    let horizontal = match from.0 {
        Side::Start => HAlign::Left,
        Side::Middle => HAlign::Center,
        Side::End => HAlign::Right,
    };
    let vertical = match from.1 {
        Side::Start => VAlign::Top,
        Side::Middle => VAlign::Horizon,
        Side::End => VAlign::Bottom,
    };
    // Vertical first: `place(Top + Left)` is the order every deck writes.
    format!("place({vertical:?} + {horizontal:?})")
}

/// An offset as the call that states it: `.at(..)`, `.dx(..)`, `.dy(..)` or
/// nothing.
///
/// One axis at a time, so a placement with only a vertical offset gets
/// `.dy(..)` rather than `.at(inches(0.00), ..)`, which is what an author
/// would have written and is shorter to read.
pub fn offset_call(offset: (Abs, Abs)) -> String {
    let (dx, dy) = offset;
    let some = |value: Abs| value.to_pt().abs() > 0.05;
    match (some(dx), some(dy)) {
        (true, true) => format!(".at(inches({:.2}), inches({:.2}))", shown(dx), shown(dy)),
        (true, false) => format!(".dx(inches({:.2}))", shown(dx)),
        (false, true) => format!(".dy(inches({:.2}))", shown(dy)),
        (false, false) => String::new(),
    }
}

/// Which edges of a page a box runs past.
///
/// What a moved thing is checked against, before and after: a placement lays
/// its content out in the room between its origin and the page's far edge
/// (`stage_layout`), so one dragged up against that edge has less room on a
/// rebuild than it had when it was laid out, and text in it wraps where it did
/// not. The window cannot show that -- it moves pixels and lays nothing out
/// again -- so it says so instead.
pub fn past_edges(bounds: Rect, page: Size) -> Vec<&'static str> {
    // A point of slack: a thing set flush against an edge is not past it, and
    // floating point is floating point.
    let slack = Abs::pt(1.0);
    let mut out = Vec::new();
    if bounds.max.x > page.width + slack {
        out.push("right");
    }
    if bounds.max.y > page.height + slack {
        out.push("bottom");
    }
    out
}

/// How many changes the window lists in full before it summarises.
///
/// The list is over the slide it is about, and a slide with seven things moved
/// on it is one whose list is hiding more of it than the moves are worth
/// seeing. Everything is in what `Y` copies.
const LISTED: usize = 4;

/// What the window says while a slide is being arranged.
///
/// A heading that says the mode is on and how to leave it -- the thing a
/// person who got here by accident needs first -- then what a hand can do,
/// then each change on the slide showing: where, what it should say, what it
/// said, and how far that is.
///
/// `stacked` is how many things are under the last click and which of them is
/// held, when there is more than one: the way down through an overlap is a
/// second click, and nothing else on screen says so.
///
/// Kept short, and the frame loop keeps it on the side of the window the hand
/// is not on (`Session::list_on_left`): it is drawn over the slide it is
/// about, and the first time it was seen in a window it was sitting on the
/// figure in the corner.
pub fn ledger(changes: &[Change], here: usize, stacked: Option<(usize, usize)>) -> Vec<String> {
    let moved = match changes.len() {
        0 => "nothing moved".to_string(),
        n => format!("{n} moved"),
    };
    let mut lines = vec![format!("ARRANGING   {moved}   ctrl-e leaves")];
    // What a hand can do, and only the part of it that is of use yet. Before
    // anything has moved that is how to move something; after, it is how to
    // take it back and how to get the list out. All of it at once was four
    // lines over a slide somebody is trying to see, and `F1` has all of it.
    if changes.is_empty() {
        lines.push("drag a thing to move it, the background to pan".to_string());
        lines.push("arrows nudge what is selected, shift for a hundredth".to_string());
    } else {
        lines.push("u undoes, shift-u puts all back, shift-y copies".to_string());
    }
    if let Some((nth, of)) = stacked {
        // The last of them has nothing beneath it: the next click comes round.
        let next = if nth < of { "the one beneath" } else { "the top one" };
        lines.push(format!("{nth} of {of} here: click again for {next}"));
    }

    let on_this: Vec<&Change> = changes.iter().filter(|change| change.slide == here).collect();
    for change in on_this.iter().take(LISTED) {
        lines.push(String::new());
        lines.push(match change.name.is_empty() {
            true => change.place(),
            false => format!("{}   {}", change.place(), change.name),
        });
        lines.push(format!("  {}", change.line()));
        lines.push(format!("  was {}   {}", change.was_call(), change.delta()));
        for caution in change.cautions() {
            lines.push(format!("  ! {caution}"));
        }
    }
    let unlisted = on_this.len().saturating_sub(LISTED);
    let elsewhere = changes.len() - on_this.len();
    if unlisted + elsewhere > 0 {
        lines.push(String::new());
    }
    if unlisted > 0 {
        lines.push(format!("and {unlisted} more on this slide"));
    }
    if elsewhere > 0 {
        lines.push(format!("and {elsewhere} on other slides"));
    }
    lines
}

/// Every change, as something to work down with the deck open beside it.
///
/// What `Y` copies and what is printed when the window closes. A *report*
/// rather than something to paste whole: each entry names a place in the
/// source and what it should now say, which is what somebody with the file
/// open in the other window needs. Pasting it into a deck would not compile,
/// and pretending otherwise would waste the reader's time finding that out.
///
/// The places are written in full, so a terminal or an editor makes each one a
/// link to its line.
pub fn report(changes: &[Change]) -> String {
    let mut out = String::new();
    for change in changes {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&change.place_in_full());
        if !change.name.is_empty() {
            out.push_str("   ");
            out.push_str(&change.name);
        }
        out.push_str(&format!("\n    {}", change.line()));
        out.push_str(&format!("\n    was {}   {}", change.was_call(), change.delta()));
        for caution in change.cautions() {
            out.push_str(&format!("\n    ! {caution}"));
        }
    }
    out
}

/// One change, on one line, for a terminal.
///
/// Printed as each thing is let go of, so the terminal beside the editor keeps
/// a running account that outlives the window.
pub fn told(change: &Change) -> String {
    format!(
        "moved  {}  {}   (was {}, {})",
        change.place_in_full(),
        change.line(),
        change.was_call(),
        change.delta()
    )
}

/// The colour the mode is drawn in: the frame round the window, and nothing a
/// slide is likely to be.
pub const MARK: Color = Color::rgb(255, 176, 46);

/// How wide the frame round the window is.
const FRAME: Abs = Abs::pt(4.0);

/// A frame round the whole window, which is what says the mode is on.
///
/// A slide being arranged is not the slide the deck describes, and the person
/// looking at it must not have to remember that. The list of changes says so
/// in words, in a corner; this says it at the edge of the eye, on every side,
/// whatever the list is covering and however small the window is.
///
/// In **screen** space, over the window rather than the page, for the reason
/// the spotlight is (§18b): it is a fact about the session and not about the
/// slide, and zooming into a figure must not carry it off the screen.
pub fn frame(over: Rect) -> Scene {
    let mut scene = Scene::new();
    // Inset by half its own width, so the whole stroke is inside the window
    // rather than half of it.
    let inner = over.inflate(-(FRAME / 2.0));
    scene.add_shape(
        None,
        stage_scene::Shape::stroked(
            stage_core::Path::rect(inner),
            stage_core::stroke::Stroke::new(FRAME),
            stage_core::paint::Paint::solid(MARK.with_alpha(0.9)),
        ),
    );
    scene
}

/// A move, in the form that outlives the window it was made in (§58).
///
/// `stage watch` replaces the window on every save, and the loop this exists
/// for is *move three things, change one line, save*. Without this the other
/// two went back where the deck had them and the list of what was still to do
/// went with the window.
///
/// # Known by what the deck says, not by where it says it
///
/// A moved thing is found again as *the nth placement on this slide anchored
/// to these sides with this offset*. Not by its line: the edit that is being
/// made moves every line below it. And not by a name, which most placements do
/// not have.
///
/// That key has the property the loop needs. A move that has been **written
/// into the deck** no longer matches anything -- the deck does not say the old
/// offset any more -- so it drops off the list by itself. A move that has
/// *not* been written still matches, wherever its line has got to, and is put
/// back. The list shrinks as the edits are made, which is what a list of
/// things to do should do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MovedLook {
    /// The slide, counted from one.
    pub slide: usize,
    /// The sides it is anchored to, across and then down.
    pub from: (Side, Side),
    /// The offset the deck gave it, in inches.
    pub was: (f64, f64),
    /// Which of the slide's placements with those sides and that offset,
    /// counted from nought.
    pub nth: usize,
    /// The offset it was moved to, in inches.
    pub to: (f64, f64),
}

impl MovedLook {
    /// How close two offsets must be to be the same offset: half of the last
    /// digit this is written with.
    const SAME: f64 = 0.000_5;

    /// Reads `<slide>,<sides>,<x>,<y>,<nth>,<to x>,<to y>`.
    ///
    /// `None` for anything that is not seven fields of the right kinds, or
    /// whose numbers are not finite: a value like that arrives from a stale
    /// line or a typing hand, and is said aloud by [`crate::Resume::unread`]
    /// rather than half applied.
    pub fn parse(value: &str) -> Option<Self> {
        let fields: Vec<&str> = value.split(',').map(str::trim).collect();
        let [slide, sides, x, y, nth, to_x, to_y] = fields.as_slice() else { return None };
        let number = |field: &str| field.parse::<f64>().ok().filter(|value| value.is_finite());
        let slide = slide.parse::<usize>().ok().filter(|slide| *slide >= 1)?;
        let mut letters = sides.chars();
        let down = match letters.next()? {
            't' => Side::Start,
            'h' => Side::Middle,
            'b' => Side::End,
            _ => return None,
        };
        let across = match letters.next()? {
            'l' => Side::Start,
            'c' => Side::Middle,
            'r' => Side::End,
            _ => return None,
        };
        if letters.next().is_some() {
            return None;
        }
        Some(Self {
            slide,
            from: (across, down),
            was: (number(x)?, number(y)?),
            nth: nth.parse().ok()?,
            to: (number(to_x)?, number(to_y)?),
        })
    }

    /// The value [`MovedLook::parse`] reads.
    ///
    /// The sides are two letters in the order a deck writes them -- `tl` for
    /// `Top + Left`, `hc` for `Horizon + Center`, `br` for `Bottom + Right` --
    /// so a line somebody is reading says something to them.
    pub fn argument(&self) -> String {
        let down = match self.from.1 {
            Side::Start => 't',
            Side::Middle => 'h',
            Side::End => 'b',
        };
        let across = match self.from.0 {
            Side::Start => 'l',
            Side::Middle => 'c',
            Side::End => 'r',
        };
        format!(
            "{},{down}{across},{:.3},{:.3},{},{:.3},{:.3}",
            self.slide, self.was.0, self.was.1, self.nth, self.to.0, self.to.1
        )
    }

    /// Whether a placement is one this could be about.
    fn matches(&self, placement: &Placement, deck_offset: (Abs, Abs)) -> bool {
        placement.from == self.from
            && (deck_offset.0.to_inches() - self.was.0).abs() < Self::SAME
            && (deck_offset.1.to_inches() - self.was.1).abs() < Self::SAME
    }

    /// The placement this is about, on a slide as the deck has just laid it
    /// out.
    ///
    /// `None` when the deck no longer says what it said, which is the ordinary
    /// way for one of these to end: the change was made.
    pub fn find(&self, scene: &Scene) -> Option<NodeId> {
        placements(scene)
            .into_iter()
            .filter(|id| {
                scene
                    .get(*id)
                    .and_then(|node| node.placement.as_ref())
                    .is_some_and(|placement| self.matches(placement, placement.offset))
            })
            .nth(self.nth)
    }

    /// The look for a moved placement, given what the deck said of each
    /// placement on its slide.
    ///
    /// `deck_offset` answers for every placement, moved or not: the offset the
    /// deck gave it. The count has to be taken against those and not against
    /// where things are now, because the replacement window will count them
    /// before anything has been moved in it.
    pub fn of(
        scene: &Scene,
        slide: usize,
        carrier: NodeId,
        deck_offset: impl Fn(NodeId, &Placement) -> (Abs, Abs),
    ) -> Option<Self> {
        let placement = **scene.get(carrier)?.placement.as_ref()?;
        let was = deck_offset(carrier, &placement);
        let mut look = Self {
            slide: slide + 1,
            from: placement.from,
            was: (was.0.to_inches(), was.1.to_inches()),
            nth: 0,
            to: (placement.offset.0.to_inches(), placement.offset.1.to_inches()),
        };
        // Rounded the way it will be written, so that what is counted here is
        // what will be counted when it is read back.
        look = Self::parse(&look.argument())?;
        look.nth = placements(scene)
            .into_iter()
            .take_while(|id| *id != carrier)
            .filter(|id| {
                scene
                    .get(*id)
                    .and_then(|node| node.placement.as_ref())
                    .is_some_and(|other| look.matches(other, deck_offset(*id, other)))
            })
            .count();
        Some(look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{Paint, Path, Transform};
    use stage_scene::Shape;

    fn inches(x: f64, y: f64) -> Point {
        Point::new(Abs::inches(x), Abs::inches(y))
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_corners(inches(x, y), inches(x + w, y + h))
    }

    /// A placement holding one filled rectangle.
    fn block(scene: &mut Scene, parent: Option<NodeId>, at: Rect) -> NodeId {
        let group = scene.add_group(parent);
        scene.set_placement(
            group,
            Placement {
                anchor: Point::ZERO,
                offset: (at.min.x, at.min.y),
                from: (Side::Start, Side::Start),
            },
        );
        scene.add_shape(Some(group), Shape::filled(Path::rect(at), Paint::solid(Color::WHITE)));
        group
    }

    /// A placement holding only the outline of a rectangle: a box with nothing
    /// in the middle of it, which is what `boxed().stroke(..)` draws.
    fn hollow(scene: &mut Scene, at: Rect) -> NodeId {
        let group = scene.add_group(None);
        scene.set_placement(
            group,
            Placement {
                anchor: Point::ZERO,
                offset: (at.min.x, at.min.y),
                from: (Side::Start, Side::Start),
            },
        );
        scene.add_shape(
            Some(group),
            Shape::stroked(
                Path::rect(at),
                stage_core::stroke::Stroke::new(Abs::pt(1.0)),
                Paint::solid(Color::WHITE),
            ),
        );
        group
    }

    /// What is under a point, with the reach a hand at rest is given.
    fn stack_at(scene: &Scene, world: Point) -> Vec<NodeId> {
        super::stack_at(scene, world, Abs::pt(4.0))
    }

    #[test]
    fn a_border_is_on_top_only_where_its_line_is() {
        // A border drawn round a figure, after it. By its bounding box the
        // border is over every point of the figure; by its ink it is a line
        // round the outside.
        let mut scene = Scene::new();
        let figure = block(&mut scene, None, rect(2.0, 2.0, 3.0, 2.0));
        let border = hollow(&mut scene, rect(1.5, 1.5, 4.0, 3.0));
        assert_eq!(stack_at(&scene, inches(3.0, 3.0)), vec![figure, border]);
        // On the line itself, and a hand's width either side of it, the border.
        assert_eq!(stack_at(&scene, inches(1.5, 3.0)), vec![border]);
        assert_eq!(stack_at(&scene, inches(1.5 + 3.0 / 72.0, 3.0)), vec![border]);
        // Inside the border and off the figure there is no ink at all, and the
        // border is what the pointer is in.
        assert_eq!(stack_at(&scene, inches(1.75, 3.0)), vec![border]);
    }

    #[test]
    fn a_shape_is_where_its_fill_is_and_not_where_its_box_is() {
        // A triangle in the top-left half of its box, drawn over a figure
        // that fills the box. In the other half the figure is what is seen.
        let mut scene = Scene::new();
        let figure = block(&mut scene, None, rect(1.0, 1.0, 4.0, 4.0));
        let corner = scene.add_group(None);
        scene.set_placement(
            corner,
            Placement {
                anchor: Point::ZERO,
                offset: (Abs::inches(1.0), Abs::inches(1.0)),
                from: (Side::Start, Side::Start),
            },
        );
        let mut path = Path::builder();
        path.move_to(inches(1.0, 1.0)).line_to(inches(5.0, 1.0)).line_to(inches(1.0, 5.0)).close();
        scene.add_shape(Some(corner), Shape::filled(path.finish(), Paint::solid(Color::WHITE)));
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![corner, figure], "in the triangle");
        assert_eq!(stack_at(&scene, inches(4.5, 4.5)), vec![figure, corner], "beside it");
    }

    #[test]
    fn what_is_drawn_on_top_is_taken_first() {
        // A big panel drawn *over* a small figure. The rule this replaces took
        // the smaller box, which is the one that cannot be seen.
        let mut scene = Scene::new();
        let figure = block(&mut scene, None, rect(2.0, 2.0, 1.0, 1.0));
        let panel = block(&mut scene, None, rect(1.0, 1.0, 6.0, 4.0));
        assert_eq!(stack_at(&scene, inches(2.5, 2.5)), vec![panel, figure]);
        // And the other way up, the figure.
        let mut scene = Scene::new();
        let panel = block(&mut scene, None, rect(1.0, 1.0, 6.0, 4.0));
        let figure = block(&mut scene, None, rect(2.0, 2.0, 1.0, 1.0));
        assert_eq!(stack_at(&scene, inches(2.5, 2.5)), vec![figure, panel]);
        // Where only the panel is, only the panel.
        assert_eq!(stack_at(&scene, inches(5.0, 4.0)), vec![panel]);
        // And where nothing is, nothing.
        assert!(stack_at(&scene, inches(9.0, 8.0)).is_empty());
    }

    #[test]
    fn two_things_exactly_alike_are_taken_top_first() {
        // Two figures stacked exactly: the same box, the same ink. Arena
        // order would take the first made, which is the one underneath.
        let mut scene = Scene::new();
        let under = block(&mut scene, None, rect(1.0, 1.0, 3.0, 2.0));
        let over = block(&mut scene, None, rect(1.0, 1.0, 3.0, 2.0));
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![over, under]);
    }

    #[test]
    fn a_placement_inside_another_comes_before_the_one_around_it() {
        let mut scene = Scene::new();
        let behind = block(&mut scene, None, rect(0.5, 0.5, 9.0, 6.0));
        let outer = block(&mut scene, None, rect(1.0, 1.0, 6.0, 4.0));
        let inner = block(&mut scene, Some(outer), rect(2.0, 2.0, 1.0, 1.0));
        assert_eq!(
            stack_at(&scene, inches(2.5, 2.5)),
            vec![inner, outer, behind],
            "the particular thing, then what holds it, then what is behind"
        );
    }

    #[test]
    fn a_step_has_hidden_it_so_a_hand_cannot_take_it() {
        let mut scene = Scene::new();
        let shown = block(&mut scene, None, rect(1.0, 1.0, 4.0, 3.0));
        let hidden = block(&mut scene, None, rect(1.0, 1.0, 4.0, 3.0));
        scene.set_visible(hidden, false);
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![shown]);
        // Faded to nothing is hidden by another name.
        scene.set_visible(hidden, true);
        scene.set_opacity(hidden, 0.0);
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![shown]);
        // Faded part of the way is still there to be moved.
        scene.set_opacity(hidden, 0.4);
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![hidden, shown]);
    }

    #[test]
    fn what_a_window_has_clipped_away_is_not_there() {
        // A figure six inches wide in a window two inches wide. The four
        // inches outside the window are not on screen to be taken hold of.
        let mut scene = Scene::new();
        let window = scene.add_group(None);
        scene.set_clip(window, Path::rect(rect(1.0, 1.0, 2.0, 2.0)));
        let figure = block(&mut scene, Some(window), rect(1.0, 1.0, 6.0, 2.0));
        assert_eq!(stack_at(&scene, inches(2.0, 2.0)), vec![figure]);
        assert!(stack_at(&scene, inches(5.0, 2.0)).is_empty());
    }

    #[test]
    fn inside_a_box_with_no_ink_there_the_box_is_still_taken() {
        // The hollow of an outlined box. Nothing is drawn under the pointer
        // and the pointer is, to anybody holding a mouse, on the box.
        let mut scene = Scene::new();
        let frame = hollow(&mut scene, rect(1.0, 1.0, 6.0, 4.0));
        assert_eq!(stack_at(&scene, inches(4.0, 3.0)), vec![frame]);
    }

    #[test]
    fn ink_beats_an_empty_box_drawn_over_it() {
        // A wide, mostly empty box drawn after a figure and reaching over it.
        // The eye is on the figure, so the figure is first; the box is still
        // reachable, second.
        let mut scene = Scene::new();
        let figure = block(&mut scene, None, rect(2.0, 2.0, 2.0, 2.0));
        let frame = hollow(&mut scene, rect(1.0, 1.0, 9.0, 5.0));
        assert_eq!(stack_at(&scene, inches(3.0, 3.0)), vec![figure, frame]);
    }

    #[test]
    fn of_two_empty_boxes_the_smaller_is_the_likelier() {
        let mut scene = Scene::new();
        let small = hollow(&mut scene, rect(2.0, 2.0, 2.0, 2.0));
        let large = hollow(&mut scene, rect(1.0, 1.0, 9.0, 5.0));
        assert_eq!(stack_at(&scene, inches(3.0, 3.0)), vec![small, large]);
    }

    #[test]
    fn a_movement_on_the_page_is_halved_inside_something_drawn_at_twice() {
        let mut scene = Scene::new();
        let zoomed = scene.add_group(None);
        scene.set_transform(zoomed, Transform::uniform_scale(2.0));
        let inside = block(&mut scene, Some(zoomed), rect(1.0, 1.0, 1.0, 1.0));
        let (dx, dy) = into_parent(&scene, inside, Abs::inches(1.0), Abs::inches(-0.5));
        assert!((dx.to_inches() - 0.5).abs() < 1e-9, "{dx:?}");
        assert!((dy.to_inches() + 0.25).abs() < 1e-9, "{dy:?}");

        // Straight on the slide there is nothing to convert.
        let plain = block(&mut scene, None, rect(4.0, 4.0, 1.0, 1.0));
        let same = into_parent(&scene, plain, Abs::inches(1.0), Abs::inches(-0.5));
        assert_eq!(same, (Abs::inches(1.0), Abs::inches(-0.5)));
    }

    #[test]
    fn a_movement_to_the_right_is_downwards_inside_something_turned() {
        // Turned a quarter of the way round, anticlockwise as the page sees
        // it: the parent's own "down" now points right across the page.
        let mut scene = Scene::new();
        let turned = scene.add_group(None);
        scene.set_transform(turned, Transform::rotate(stage_core::Angle::deg(-90.0)));
        let inside = block(&mut scene, Some(turned), rect(0.0, 0.0, 1.0, 1.0));
        let (dx, dy) = into_parent(&scene, inside, Abs::inches(1.0), Abs::ZERO);
        // Whichever way round the turn is written, a movement along the page's
        // x has become one along the parent's y and none along its x.
        assert!(dx.to_inches().abs() < 1e-9, "{dx:?}");
        assert!((dy.to_inches().abs() - 1.0).abs() < 1e-9, "{dy:?}");
        // And carrying it back through the parent lands on what was asked.
        let back = scene.world_transform(turned).apply_vector(Point::new(dx, dy));
        assert!((back.x.to_inches() - 1.0).abs() < 1e-9 && back.y.to_inches().abs() < 1e-9);
    }

    fn change() -> Change {
        Change {
            slide: 2,
            origin: Some(Origin { file: "decks/talk.rs", line: 99, column: 13 }),
            name: "figure".to_string(),
            from: (Side::Start, Side::Start),
            was: (Abs::inches(4.0), Abs::inches(2.8)),
            now: (Abs::inches(4.4), Abs::inches(2.6)),
            shares: (1, 1),
            past: Vec::new(),
        }
    }

    #[test]
    fn a_change_says_the_line_what_it_said_and_how_far() {
        let change = change();
        assert_eq!(change.line(), "place(Top + Left).at(inches(4.40), inches(2.60))");
        assert_eq!(change.was_call(), ".at(inches(4.00), inches(2.80))");
        assert_eq!(change.delta(), "dx +0.40  dy -0.20");
        assert_eq!(change.place(), "talk.rs:99");
        assert_eq!(change.place_in_full(), "decks/talk.rs:99:13");
        assert!(change.cautions().is_empty());
    }

    #[test]
    fn an_axis_not_moved_along_is_left_out() {
        let across = Change { now: (Abs::inches(4.4), Abs::inches(2.8)), ..change() };
        assert_eq!(across.delta(), "dx +0.40");
        // And a thing with no offset in the deck says so, rather than nothing.
        let unset = Change { was: (Abs::ZERO, Abs::ZERO), ..change() };
        assert_eq!(unset.was_call(), "no offset");
        // One axis of offset is the one-axis call an author would have written.
        let down = Change { now: (Abs::ZERO, Abs::inches(1.5)), ..change() };
        assert_eq!(down.line(), "place(Top + Left).dy(inches(1.50))");
    }

    #[test]
    fn a_line_that_places_several_things_says_what_else_moves() {
        // A helper called on every slide: the number is in one place and
        // twelve things come out of it.
        let helper = Change { shares: (1, 12), ..change() };
        let said = helper.cautions().join(" ");
        assert!(said.contains("12 things across the deck"), "{said}");
        assert!(said.contains("dx +0.40  dy -0.20"), "the amount is what to apply: {said}");
        // A loop on one slide.
        let looped = Change { shares: (3, 3), ..change() };
        assert!(looped.cautions().join(" ").contains("3 things on this slide"));
    }

    #[test]
    fn running_past_the_page_is_said() {
        let page = Size::new(Abs::inches(16.0), Abs::inches(9.0));
        assert!(past_edges(rect(1.0, 1.0, 4.0, 2.0), page).is_empty());
        assert!(past_edges(rect(12.0, 1.0, 4.0, 2.0), page).is_empty(), "flush is not past");
        assert_eq!(past_edges(rect(13.0, 1.0, 4.0, 2.0), page), vec!["right"]);
        assert_eq!(past_edges(rect(13.0, 8.0, 4.0, 2.0), page), vec!["right", "bottom"]);
        let over = Change { past: vec!["right"], ..change() };
        assert!(over.cautions().join(" ").contains("past the page's right edge"));
    }

    #[test]
    fn the_list_says_how_to_leave_before_anything_else() {
        let lines = ledger(&[], 0, None);
        assert!(lines[0].starts_with("ARRANGING"), "{lines:?}");
        assert!(lines[0].contains("ctrl-e leaves"), "{lines:?}");
        assert!(lines[0].contains("nothing moved"), "{lines:?}");
        // Then how to move something, and nothing yet about taking it back.
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[1].contains("drag a thing"), "{lines:?}");
        assert!(!lines.join(" ").contains("undoes"), "{lines:?}");
    }

    #[test]
    fn once_something_has_moved_the_list_says_how_to_take_it_back() {
        let lines = ledger(&[change()], 2, None);
        assert_eq!(lines[1], "u undoes, shift-u puts all back, shift-y copies");
        assert!(!lines.join(" ").contains("drag a thing"), "that has been found out: {lines:?}");
    }

    #[test]
    fn the_list_is_the_slide_showing_and_counts_the_rest() {
        let here = change();
        let there = Change { slide: 5, ..change() };
        let lines = ledger(&[here, there], 2, None).join("\n");
        assert!(lines.contains("2 moved"), "{lines}");
        assert!(lines.contains("talk.rs:99   figure"), "{lines}");
        assert!(lines.contains("place(Top + Left).at(inches(4.40), inches(2.60))"), "{lines}");
        assert!(lines.contains("was .at(inches(4.00), inches(2.80))   dx +0.40  dy -0.20"));
        assert!(lines.contains("and 1 on other slides"), "{lines}");
        // Seven on one slide: four in full and a count.
        let many: Vec<Change> = (0..7).map(|_| change()).collect();
        let lines = ledger(&many, 2, None).join("\n");
        assert_eq!(lines.matches("talk.rs:99").count(), LISTED, "{lines}");
        assert!(lines.contains("and 3 more on this slide"), "{lines}");
    }

    #[test]
    fn an_overlap_says_there_is_a_way_down_through_it() {
        let lines = ledger(&[], 0, Some((1, 3))).join("\n");
        assert!(lines.contains("1 of 3 here: click again for the one beneath"), "{lines}");
        // Under the last there is nothing, and it does not say there is.
        let last = ledger(&[], 0, Some((3, 3))).join(" | ");
        assert!(last.contains("3 of 3 here: click again for the top one"), "{last}");
    }

    #[test]
    fn the_report_writes_each_place_so_an_editor_can_open_it() {
        let text = report(&[change(), Change { name: String::new(), ..change() }]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "decks/talk.rs:99:13   figure");
        assert_eq!(lines[1], "    place(Top + Left).at(inches(4.40), inches(2.60))");
        assert_eq!(lines[2], "    was .at(inches(4.00), inches(2.80))   dx +0.40  dy -0.20");
        assert_eq!(lines[3], "decks/talk.rs:99:13");
    }

    #[test]
    fn a_look_goes_out_and_comes_back() {
        let look = MovedLook {
            slide: 3,
            from: (Side::End, Side::Start),
            was: (-0.9, 2.0),
            nth: 1,
            to: (-1.25, 2.4),
        };
        assert_eq!(look.argument(), "3,tr,-0.900,2.000,1,-1.250,2.400");
        assert_eq!(MovedLook::parse(&look.argument()), Some(look));
    }

    #[test]
    fn a_look_that_is_not_one_is_refused() {
        for bad in [
            "",
            "3,tl,1,2,0,3",
            "0,tl,1,2,0,3,4",
            "3,xx,1,2,0,3,4",
            "3,tlc,1,2,0,3,4",
            "3,tl,nan,2,0,3,4",
            "3,tl,1,2,-1,3,4",
            "3,tl,1,2,0,inf,4",
        ] {
            assert_eq!(MovedLook::parse(bad), None, "{bad:?}");
        }
    }

    /// Three placements, two of them saying exactly the same thing.
    fn three() -> (Scene, [NodeId; 3]) {
        let mut scene = Scene::new();
        let a = block(&mut scene, None, rect(1.0, 1.0, 2.0, 1.0));
        let b = block(&mut scene, None, rect(4.0, 2.0, 2.0, 1.0));
        let c = block(&mut scene, None, rect(1.0, 1.0, 2.0, 1.0));
        (scene, [a, b, c])
    }

    #[test]
    fn a_move_is_found_again_by_what_the_deck_says() {
        let (mut scene, [a, b, c]) = three();
        let deck = |_: NodeId, placement: &Placement| placement.offset;
        // The second of two that say the same is the second.
        let look = MovedLook::of(&scene, 0, c, deck).unwrap();
        assert_eq!((look.slide, look.nth), (1, 1));
        assert_eq!(look.find(&scene), Some(c));
        assert_eq!(MovedLook::of(&scene, 0, a, deck).unwrap().find(&scene), Some(a));
        assert_eq!(MovedLook::of(&scene, 0, b, deck).unwrap().find(&scene), Some(b));

        // Moved, it is known by what the deck *said* -- which the caller
        // supplies, since the scene now says where it is.
        let was = scene.get(b).unwrap().placement.as_ref().unwrap().offset;
        let moved = Placement {
            offset: (Abs::inches(5.5), Abs::inches(2.5)),
            ..**scene.get(b).unwrap().placement.as_ref().unwrap()
        };
        scene.set_placement(b, moved);
        let look = MovedLook::of(
            &scene,
            0,
            b,
            |id, placement| {
                if id == b { was } else { placement.offset }
            },
        )
        .unwrap();
        assert_eq!(look.was, (4.0, 2.0));
        assert_eq!(look.to, (5.5, 2.5));
    }

    #[test]
    fn a_move_written_into_the_deck_matches_nothing() {
        // The deck as it was: the look is taken.
        let (scene, [_, b, _]) = three();
        let look = MovedLook {
            to: (5.5, 2.5),
            ..MovedLook::of(&scene, 0, b, |_, placement| placement.offset).unwrap()
        };
        assert_eq!(look.find(&scene), Some(b), "not written yet, so it is put back");

        // The deck rebuilt with that line changed: nothing says (4, 2) now.
        let mut rebuilt = Scene::new();
        block(&mut rebuilt, None, rect(1.0, 1.0, 2.0, 1.0));
        block(&mut rebuilt, None, rect(5.5, 2.5, 2.0, 1.0));
        block(&mut rebuilt, None, rect(1.0, 1.0, 2.0, 1.0));
        assert_eq!(look.find(&rebuilt), None, "the change was made, so it is off the list");
    }

    #[test]
    fn every_placement_is_listed_in_the_order_the_deck_wrote_it() {
        let mut scene = Scene::new();
        let first = block(&mut scene, None, rect(1.0, 1.0, 1.0, 1.0));
        let outer = block(&mut scene, None, rect(3.0, 1.0, 4.0, 4.0));
        let inner = block(&mut scene, Some(outer), rect(4.0, 2.0, 1.0, 1.0));
        let last = block(&mut scene, None, rect(9.0, 1.0, 1.0, 1.0));
        scene.set_visible(inner, false);
        assert_eq!(placements(&scene), vec![first, outer, inner, last], "hidden ones included");
    }

    #[test]
    fn a_line_is_counted_by_how_many_placements_it_wrote() {
        let helper = Origin { file: "talk.rs", line: 40, column: 5 };
        let own = Origin { file: "talk.rs", line: 90, column: 9 };
        let slide = |own_too: bool| {
            let mut scene = Scene::new();
            let number = block(&mut scene, None, rect(15.0, 8.0, 0.5, 0.5));
            scene.set_origin(number, helper);
            if own_too {
                let figure = block(&mut scene, None, rect(1.0, 1.0, 4.0, 3.0));
                scene.set_origin(figure, own);
            }
            scene
        };
        let deck = [slide(true), slide(false), slide(false)];
        assert_eq!(written_by(helper, &deck[0], deck.iter()), (1, 3));
        assert_eq!(written_by(own, &deck[0], deck.iter()), (1, 1));
    }

    #[test]
    fn the_frame_is_inside_the_window_it_is_round() {
        // Its line is centred half its own width in from each edge, so the
        // whole of it is on screen and none of it is cut off by the window.
        let over = rect(0.0, 0.0, 16.0, 9.0);
        let scene = frame(over);
        let [node] = scene.nodes() else { panic!("one shape: {:?}", scene.nodes().len()) };
        let NodeKind::Shape(shape) = &node.kind else { panic!("a shape") };
        let line = shape.path.control_bounds();
        let half = FRAME / 2.0;
        assert_eq!((line.min.x, line.min.y), (over.min.x + half, over.min.y + half));
        assert_eq!((line.max.x, line.max.y), (over.max.x - half, over.max.y - half));
        assert_eq!(shape.stroke.map(|style| style.stroke.width), Some(FRAME));
    }
}
