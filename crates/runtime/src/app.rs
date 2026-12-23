//! The frame loop.
//!
//! §30 asks for this early and in this order:
//!
//! ```text
//! input -> update -> animation -> scene update -> render -> present
//! ```
//!
//! What the loop itself contains is almost nothing, and that is the point. It
//! drains events into [`Input`], hands the actions to [`Session`], asks the
//! renderer for a frame and presents it. Every decision about what a key means,
//! where the camera goes and which slide is showing lives somewhere that can be
//! tested without opening a window — and is.
//!
//! # Redrawing only when something changed
//!
//! A presentation is still most of the time. Rasterising an unchanged slide
//! sixty times a second heats the room and shortens the battery for nothing, so
//! the loop redraws when the session says it is dirty and sleeps otherwise.
//!
//! This is not an optimisation to revisit when animation arrives: an animation
//! marks itself dirty every frame, so the same rule produces a continuous
//! redraw exactly while something is moving. The alternative — always redraw —
//! cannot express "nothing is happening" at all.

use std::time::Duration;

use stage_core::{Abs, Color, Link, Point, Rect, Size, Transform};
use stage_platform::{PlatformEvent, Window, WindowConfig};
use stage_render::scene_render;

use crate::action::Action;
use crate::anim::{Easing, Tween};
use crate::backends::SoftwareRenderer;
use crate::camera::Camera;
use crate::control::{Applied, apply};
use crate::deck::Compiled;
use crate::input::Input;
use crate::motion::{Timeline, Track};
use crate::outline::Outlined;
use crate::renderer::{Drawn, Renderer};
use crate::state::NodeState;
use stage_live::host::{Child, Program};
use stage_live::{Message, Report};
use stage_video::{Decoder, Frames, Playback, Player};

/// How many bytes of decoded figures a presentation holds by default.
///
/// A number chosen from what it buys rather than from what sounds generous.
/// With the 4096-pixel storage cap a large figure costs about 90 MB, so a
/// gigabyte is roughly a dozen of them: enough that ordinary movement through a
/// talk — forward, back, back again — never waits, since the slides either side
/// of the presenter are fetched ahead anyway.
///
/// Measured against the alternative: the radiometric deck holds 3.2 GB with no
/// budget at all, which is fine on a workstation and is not fine on the laptop
/// a talk is actually given from.
///
/// A figure dropped is read again if it is wanted again, on a worker thread,
/// with the slide drawing without it in the meantime. So the cost of setting
/// this too low is softness for a moment, never a stall.
pub const DEFAULT_TEXTURE_BUDGET: usize = 1024 * 1024 * 1024;

/// The largest decoded figure worth keeping while it is being examined.
///
/// Above this the arithmetic turns over: holding the pixels costs more than
/// re-reading the file would, and the file is read on a worker thread with
/// something already on screen. 512 MB covers every figure in both reference
/// decks except `Sponsors.png`, which is 400 MB — so in practice it covers
/// everything, and exists to stop a pathological asset from taking the machine.
pub const MOST_EXAMINED_BYTES: usize = 512 * 1024 * 1024;

/// How far apart grid lines have to be on screen to be worth drawing, in
/// points.
///
/// Below this a grid stops being a grid and becomes hatching: the lines are
/// closer together than the thing being measured, and reading a position off
/// them is harder than not having them.
const FINEST: f64 = 46.0;

/// Whether a distance in inches falls on a whole inch.
///
/// The tolerance is a thousandth, because the steps are halves and quarters
/// accumulated by addition and exact equality on a float that has been added to
/// sixteen times is a coin toss.
fn is_whole(inches: f64) -> bool {
    (inches - inches.round()).abs() < 1e-3
}

/// The colour of an ordinary grid line.
///
/// Faint: a grid covers the whole page, and one competing with the slide would
/// make the slide unreadable to answer a question about where things are.
const GRID: Color = Color::rgba(255, 255, 255, 46);

/// The colour of every fourth grid line, the numbers, and the page edge.
const GRID_INK: Color = Color::rgba(255, 255, 255, 110);

/// The colour an alignment guide is drawn in.
///
/// Dimmer than the ruler and than any object's outline: a guide runs the width
/// of the page, and one as bright as the things it is aligning would be the
/// loudest thing on the slide.
///
/// A first attempt at 0.6 pt and 47% was *invisible* — the scene had the line
/// in it and the reference image showed nothing, which is the kind of thing
/// only looking catches. Discreet has to stop short of absent.
const GUIDE: Color = Color::rgba(255, 255, 255, 175);

/// The colour a measurement is drawn in.
///
/// Deliberately outside the palette a named object can be given, so a ruler is
/// never mistaken for one of the things it is measuring between. White, because
/// it is the one colour that is not saying "I am this object".
const RULER: Color = Color::rgba(255, 255, 255, 235);

/// A scene rebuilt only when what it says changes.
///
/// Every overlay in this loop is laid out by the same layout engine as a slide,
/// which is the right architecture (§58) and costs about a millisecond per
/// label. Rebuilding one every frame is therefore a frame's work for a picture
/// that usually has not changed — and the frames where it *has* not changed are
/// exactly the frames where something else is animating and the time is
/// wanted.
///
/// Measuring the bounds overlay found this the hard way: 27 ms a frame for
/// thirty named objects (§68, `crates/stage/tests/overlay_cost.rs`). Four other
/// overlays had the same shape, so it is a type rather than four copies of the
/// same three lines.
///
/// The key must be *everything* the picture depends on, and must compare equal
/// across calls when nothing has changed. A key that is unstable is not a cache:
/// it rebuilds every frame while looking cached.
struct Cached<K> {
    key: Option<K>,
    scene: Option<stage_scene::Scene>,
}

impl<K> Default for Cached<K> {
    fn default() -> Self {
        Self { key: None, scene: None }
    }
}

impl<K: PartialEq> Cached<K> {
    /// The scene for `key`, building it only if the key changed.
    fn get(
        &mut self,
        key: K,
        build: impl FnOnce(&K) -> Option<stage_scene::Scene>,
    ) -> Option<&stage_scene::Scene> {
        if self.key.as_ref() != Some(&key) {
            self.scene = build(&key);
            self.key = Some(key);
        }
        self.scene.as_ref()
    }
}

/// How far apart the grid's lines are, in inches, at a given zoom.
///
/// A free function because two things ask: the grid itself, and the numbers,
/// which must never be finer than the lines they are numbering.
fn line_step(zoom: f64) -> f64 {
    // An inch is 72 points on the page; the camera scales that.
    let on_screen = |step: f64| 72.0 * step * zoom;
    [0.25, 0.5].into_iter().find(|step| on_screen(*step) >= FINEST).unwrap_or(1.0)
}

/// How much room a number needs before another one will fit beside it.
///
/// An inch and a third of viewport, which is generous for four characters at
/// 11pt and deliberately so: the point of a numbered edge is to be readable at
/// a glance, and a row of numbers close enough to touch is a row nobody reads.
/// It also keeps the count bounded — at most a dozen across a screen — which is
/// what makes laying them out per camera movement cheap.
const LABEL_ROOM: f64 = 96.0;

/// How far apart the grid's *numbers* are, in inches, at a given zoom.
///
/// The finest of the same subdivisions the lines use that still leaves
/// [`LABEL_ROOM`] between one number and the next, and never finer than the
/// lines: numbering something that is not ruled would be labelling a place
/// rather than a line.
///
/// At rest that is every whole inch, which is what the page's edges were
/// numbered with before any of this followed the camera. Zoomed in it becomes
/// halves and then quarters, so that a screen showing an inch and a half of
/// slide still has a scale on it.
fn label_step(zoom: f64) -> f64 {
    let on_screen = |step: f64| 72.0 * step * zoom;
    let lines = line_step(zoom);
    [0.25, 0.5, 1.0]
        .into_iter()
        .filter(|step| *step >= lines - 1e-9)
        .find(|step| on_screen(*step) >= LABEL_ROOM)
        .unwrap_or(1.0)
}

/// How much room a number needs before it is worth drawing at all.
///
/// A number hanging from an edge with a point of space left is a number cut in
/// half by that edge, which reads as a rendering fault rather than as a label.
/// Four characters at 11pt is about twenty-six points across and eleven tall;
/// these are deliberately generous, and the only thing they decide is whether
/// the *outermost* number appears.
const NUMBER_WIDTH: f64 = 28.0;
/// See [`NUMBER_WIDTH`].
const NUMBER_HEIGHT: f64 = 14.0;

/// A position along the grid, written the way a deck would write it.
///
/// Whole inches have no decimal point, because most of them are whole and
/// `6.00` is noise. `6.5` and `6.25` keep exactly the digits they need, which
/// is what the subdivisions the ladder can reach require.
fn inch_label(inches: f64) -> String {
    let text = format!("{inches:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Everything on screen that is drawn *from* where the pointer is.
///
/// Compared whole, so that a movement which changes none of it costs a
/// comparison rather than a frame. The slide and the camera are in it because
/// both change what the pointer is over without the pointer moving — leaving
/// them out would let a stale comparison decide a frame did not need drawing,
/// which is the one mistake this must not make.
#[derive(Clone, PartialEq, Debug)]
struct PointerPicture {
    /// Which slide it was taken on.
    slide: usize,
    /// The camera it was taken through.
    camera: Camera,
    /// The outlines, when `B` is showing them.
    survey: Option<Vec<crate::outline::Outlined>>,
    /// The scene report, when `i` is showing one.
    report: Option<crate::debug::Lines>,
}

/// How near an object's edge a press has to land to mean "resize".
///
/// In viewport points, divided by zoom like every other reach in this module,
/// so that zooming in makes the handle *smaller on the page* rather than
/// stickier — the same reasoning as the ruler's snapping.
const HANDLE: f64 = 9.0;

/// What a drag on an object is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Doing {
    /// Moving it: the offset changes.
    Moving,
    /// Resizing it from the right edge: the width changes.
    Wider,
    /// From the bottom edge: the height changes.
    Taller,
}

/// An object taken hold of, and what is needed to move it.
struct Held {
    /// Whether this drag moves or resizes.
    doing: Doing,
    /// Which slide it is on. A `NodeId` only means anything with its scene.
    slide: usize,
    /// The group carrying the placement being changed.
    carrier: stage_core::NodeId,
    /// Where the pointer was, in world units, when it was taken hold of.
    from: Point,
    /// The offset it had when it was taken hold of, which the drag adds to.
    ///
    /// Not the offset the *deck* gave it: that is kept in `Session::moved` and
    /// is what shift-`u` restores. Using it here made a second drag of the same
    /// object measure from the deck's number and jump.
    original: (Abs, Abs),
    /// Where it was on the page when it was taken hold of.
    ///
    /// What a drag snaps: this box, carried as far as the hand has come. Kept
    /// from the start of the drag rather than read back from the scene on
    /// every movement, so that a drag is one movement measured from one place
    /// and not a hundred, each measured from wherever the last one landed.
    bounds: stage_core::Rect,
    /// Whether the hand has moved it yet.
    ///
    /// A press that never travels is a click, and a click changes nothing: it
    /// must not leave a step to undo or a line in the list of changes.
    dragged: bool,
}

/// One thing moved from where the deck put it (§58b).
#[derive(Clone, PartialEq, Debug)]
struct Moved {
    /// Which slide it is on. **Part of it**: a `NodeId` is a handle into one
    /// scene, so putting things back while standing on a different slide
    /// would look nodes up in the wrong one -- and generations make that a
    /// silent wrong answer rather than a miss.
    slide: usize,
    /// The group carrying the placement that was changed.
    carrier: stage_core::NodeId,
    /// The offset the deck gave it.
    was: (Abs, Abs),
    /// How many placements its line wrote, on its slide and in the deck.
    ///
    /// Counted once, when the thing is first moved, rather than each time the
    /// list is drawn: it is a walk of every slide, and it cannot change while
    /// the window is open.
    shares: (usize, usize),
    /// Which edges of the page it ran past where the deck put it.
    ///
    /// So that the list remarks only on an edge the *move* took it past. A
    /// figure that bleeds off the page by design is not news.
    past: Vec<&'static str>,
}

/// One gesture, as what would take it back.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Step {
    /// Which slide the thing is on.
    slide: usize,
    /// The thing.
    carrier: stage_core::NodeId,
    /// Where its offset was before the gesture.
    before: (Abs, Abs),
    /// Whether the gesture was a nudge, which the next nudge of the same thing
    /// is a continuation of: holding an arrow down is one act, and taking it
    /// back a hundredth of an inch at a time would not be undoing it.
    nudge: bool,
}

/// One end of a measurement.
///
/// Either a point the hand chose, or a landmark it snapped to — a page corner,
/// an object's edge, the anchor a placement measured from. `what` is what makes
/// a measurement quotable: "2.40 in from the page's left edge" is a number
/// somebody can type, and "2.37 in from wherever I stopped" is not.
#[derive(Clone, PartialEq, Debug)]
pub struct Anchored {
    /// Where it is, in world coordinates.
    pub at: Point,
    /// What it snapped to, if it snapped to anything.
    pub what: Option<String>,
}

/// What a presentation is doing right now.
///
/// Everything the loop needs to decide what to draw, and nothing that needs a
/// window to exist. A test drives this directly.
pub struct Session {
    /// The compiled presentation.
    pub deck: Compiled,
    /// Which slide is showing.
    slide: usize,
    /// Which state of that slide is showing (§20). Zero is the slide as
    /// written; each step the deck adds is one more.
    state: usize,
    /// Where the camera is.
    camera: Camera,
    /// The framing this slide returns to.
    home: Camera,
    /// Whether the next frame must be redrawn.
    dirty: bool,
    /// Whether the presentation should end.
    quitting: bool,
    /// The viewport, in page units.
    viewport: Size,
    /// An action that named something the current slide does not contain.
    unresolved: Option<Action>,
    /// A link the presenter clicked, waiting to be followed.
    ///
    /// Reported rather than opened here. Following a link launches a browser,
    /// which is an operating-system call, and the session is the part of the
    /// runtime that has no platform beneath it — a test drives it and nothing
    /// opens. The frame loop does the opening.
    activated: Option<String>,
    /// Where each link within the deck was followed from, the most recent
    /// last: the slide and the step, for [`Action::JumpBack`] to go back to
    /// (§13). A link out of the deck leaves the presentation where it is, so
    /// it puts nothing here.
    jumps: Vec<(usize, usize)>,
    /// A camera move in progress.
    moving: Option<Tween<Camera>>,
    /// Where a run of wheel notches is heading.
    ///
    /// A notch is a discrete event with no hand position to track, so the
    /// camera eases towards it rather than jumping — which is the difference
    /// between a wheel that feels like a zoom and one that feels like a
    /// staircase. Successive notches compound from *here* rather than from
    /// wherever the easing has got to, so spinning the wheel quickly arrives
    /// where spinning it slowly would.
    ///
    /// Cleared by anything else that moves the camera, because after a drag or
    /// a framing this no longer describes anywhere.
    zoom_goal: Option<Camera>,
    /// Object properties in motion: a figure fading in, a label sliding across
    /// (§21, §51).
    motion: Timeline,
    /// External programs feeding this presentation (§23).
    programs: Vec<Child>,
    /// How the slide meets a window that is not its shape ([`crate::fit`]).
    ///
    /// Here rather than in the frame loop, which is what applies it, so that a
    /// key can change it and a `resume:` line can carry it: it is where the
    /// presenter *is*, like the camera.
    fit: crate::fit::Fit,
    /// Whether a slide change leaves the camera where the presenter put it.
    /// On unless asked otherwise: Escape is the way home, and a slide change
    /// is not (see `go_to`).
    keep_view: bool,
    /// The videos on this deck, one player each (§26).
    ///
    /// Opened when the session starts rather than when a slide is reached: a
    /// video that begins decoding the moment a presenter arrives shows its
    /// first frame late, which is exactly when it is being looked at.
    videos: Vec<(usize, stage_core::ResourceId, Player)>,
    /// The step each slide's films were left on, for the slides with films the
    /// presenter has walked away from (§26). Coming back finds them as they
    /// were left: see `resume_at`. Taken out on arrival, so the slide being
    /// shown never has one, and a jump within it is still a jump.
    films_left: std::collections::BTreeMap<usize, usize>,
    /// What a hand left showing on each slide's plots, for the slides it has
    /// left (§25): each plot's key and the view it was showing. Coming back
    /// puts it back (`recall_plots`); only Escape forgets it. Plots joined to
    /// others are not here but in `linked_left`.
    plots_left: std::collections::BTreeMap<usize, Vec<(String, stage_doc::plot::View)>>,
    /// What a hand last left showing on each group of joined plots, by the
    /// name that joins them (`Plot::link`): what every plot of that name, on
    /// whichever slide, opens on. "One link, so the two slides' maps look into
    /// the same place." Escape on any slide the group is on forgets it.
    linked_left: std::collections::BTreeMap<String, stage_doc::plot::View>,
    /// What they have said, and what went wrong applying it.
    ///
    /// Collected rather than printed: this module owns no output stream, for
    /// the same reason it does not open a link itself.
    notes: Vec<String>,
    /// Which named object was framed last, for cycling.
    focused: Option<usize>,
    /// The name `Tab` last framed, if any.
    ///
    /// The overlay's focus was the *pointer's*, so a presenter driving from the
    /// keyboard got none of the detail: `Tab` flew the camera to a thing and
    /// then said nothing more about it than about anything else. This is the
    /// other way in, and the two mean the same thing to the overlay.
    attention: Option<String>,
    /// Whether the developer overlay is showing (§58).
    debug: bool,
    /// Whether named objects are outlined (§41).
    bounds: bool,
    /// Whether the list of keys is showing.
    help: bool,
    /// How much of the inch grid is showing.
    grid: Grid,
    /// A search for a named object, while one is being typed (§58).
    finder: Option<crate::finder::Finder>,
    /// A slide number, while one is being typed after `g` ([`Action::GoToType`]).
    going: Option<String>,
    /// Whether the scene report is showing for whatever is under the pointer.
    inspecting: bool,
    /// The guides a drag or a measurement is currently snapped to.
    ///
    /// Snapping was invisible: an object stopped moving where a guide was and
    /// nothing said which one, so the number it landed on looked arbitrary
    /// rather than chosen. Drawing the line it lined up with is the difference
    /// between "it jumped" and "it is aligned with the figure above".
    ///
    /// Held only while a hand is down. They are an aid to the gesture, and one
    /// left on screen afterwards would be a line nobody can get rid of.
    snapped: Vec<crate::outline::Snapped>,
    /// A size being chosen by eye, as a rectangle and the call that states it.
    ///
    /// **Nothing is resized.** A width is a layout input, and re-laying a slide
    /// out is a compile step this runtime does not have — so a figure that
    /// appeared to reflow here would be showing something a rebuild might not
    /// produce, which is the one thing this whole overlay must not do. What is
    /// drawn is a ghost outline of the size being chosen, and the number to go
    /// and type.
    proposed: Option<(stage_core::Rect, String)>,
    /// The object being dragged, and where the drag began.
    held: Option<Held>,
    /// Every object this session has moved, in the order they were moved.
    ///
    /// What the list of changes is made from, and what shift-`u` puts back. A
    /// `Vec` because a session moves two or three things in a sitting, not two
    /// or three hundred.
    moved: Vec<Moved>,
    /// Whether the slide is being arranged by hand (§58b).
    ///
    /// The switch every gesture that moves something is behind. Off, a press
    /// takes hold of nothing and an arrow nudges nothing; on, the window says
    /// so on every side for as long as it is.
    arranging: bool,
    /// The placement a hand has chosen, and the slide it is on.
    ///
    /// What an arrow nudges, what the overlay says everything about, and what
    /// a drag that begins inside it moves -- whatever else is drawn over it
    /// there, which is how the thing *under* another is moved at all.
    selected: Option<(usize, stage_core::NodeId)>,
    /// Where the last click landed, in viewport units.
    ///
    /// A second click in the same place means "not that one, the one beneath",
    /// and this is how the second is known from the first.
    clicked: Option<Point>,
    /// Which of the things under that click is selected, and of how many,
    /// counted from one -- when there was more than one.
    stacked: Option<(usize, usize)>,
    /// What each gesture changed, newest last, for `u` to take back.
    history: Vec<Step>,
    /// Whether the list of changes is on the left of the window.
    ///
    /// It is drawn over the slide it is about, so it is kept on whichever side
    /// the hand is not: see [`Session::list_on_left`].
    list_left: bool,
    /// Something to tell the presenter, and how long it has left on screen.
    ///
    /// A confirmation nobody can see is not a confirmation: `take_notes` goes
    /// to standard output, which is behind the window during a talk. Seconds
    /// rather than frames, because [`Session::tick`] is given the elapsed time
    /// rather than reading a clock (§59) — so a recording shows an
    /// announcement for as long as a presenter would have seen it.
    announcement: Option<(String, f64)>,
    /// A line of Rust waiting to be put on the clipboard.
    ///
    /// Reported rather than copied here, for the same reason a followed link is
    /// (see `activated`): the clipboard is an operating-system call, and the
    /// session is the part of the runtime with no platform beneath it. A test
    /// drives this and nothing is copied.
    yanked: Option<String>,
    /// How many times fullscreen has been asked for and not yet acted on.
    ///
    /// Reported rather than done, for the reason `yanked` and `activated` are:
    /// a window is an operating-system object and the session is the part of
    /// the runtime with no platform beneath it (§29). Counted rather than a
    /// flag so that two presses in one batch of events are two toggles and not
    /// one — which is what a presenter who pressed it twice meant.
    fullscreens: u32,
    /// Where the pointer last was, in viewport units.
    ///
    /// Kept so that the bounds overlay can say more about the one object being
    /// pointed at than it says about all of them. A slide that names six cannot
    /// carry six source expressions without becoming unreadable, and the one
    /// under the hand is the one being asked about.
    pointer: Option<Point>,
    /// Whether the pointer has left the window (`Action::PointerLeft`). The
    /// place it left from is kept in `pointer`, for the light to come back to;
    /// what is drawn *at* the pointer is not drawn while this is set.
    pointer_away: bool,
    /// The plot the pointer was last over and the crosses its partners drew
    /// (§25), so that a movement redraws only when they change.
    hovered: Option<crate::plots::Hover>,
    /// Whether the key that hides those crosses is held (`Action::HideTwins`),
    /// leaving the pointer alone to say where.
    twins_hidden: bool,
    /// Whether what is drawn over the slide from where the pointer is -- the
    /// crosses on joined plots, the light -- has changed since the last
    /// frame. A frame to draw, like `dirty`, but one that needs nothing under
    /// them drawn again: see [`Session::only_the_pointer_moved`].
    pointer_moved: bool,
    /// Whether anything but a film moved in the last tick: see
    /// [`Session::film_to_pace`].
    others_moving: bool,
    /// What the system's crosshair pointer looks like, for the crosses drawn
    /// to match it: the window's to say (`set_crosshair_look`), Windows'
    /// standard look until it has.
    crosshair_look: stage_platform::CrosshairLook,
    /// What the pointer was last drawing, and the state it was drawn against.
    ///
    /// The whole reason a pointer movement is allowed to be free. See
    /// [`Session::pointer_changes_the_picture`].
    pointing: Option<PointerPicture>,
    /// Where each pane on this slide is looking (§19b).
    ///
    /// Held here rather than in the scene because it is *session* state: the
    /// deck says where a pane is and what is in it, and the presenter says what
    /// part of it to look at. Cleared on leaving a slide, for the same reason
    /// the camera returns home.
    panes: crate::panes::Views,
    /// What part of each plot on this slide is showing (§25).
    ///
    /// Session state for the reason [`Session::panes`] is: the deck says what
    /// a plot is and what it covers, and the presenter says which part of it to
    /// look at. A plot nobody has zoomed is not in here at all.
    plots: crate::plots::Views,
    /// The drag in progress: where the hand last was, and the plot it is
    /// sliding, if it began over one.
    ///
    /// A drag belongs to whatever it started on. Without this it belonged to
    /// whatever the pointer was over at each moment, so sliding a curve past
    /// the edge of its own frame let go of the plot and took hold of the slide,
    /// and a pan of the slide that crossed a plot stopped and started sliding
    /// that instead.
    pan_run: Option<(Point, Option<(String, crate::plots::Part)>)>,
    /// Where each blend on this slide has been scrubbed to by hand (§19c).
    ///
    /// Session state for the same reason [`Session::panes`] is, and only the
    /// *hand-driven* half: a mix a step set lives in the state, and a mix
    /// nobody has touched lives in the scene where layout put it. What this
    /// holds is where a scrub is heading, so a run of wheel notches compounds
    /// rather than each one starting from wherever the last ease had reached.
    mixes: crate::blends::Mixes,
    /// The light on the pointer, on or off (§18b).
    ///
    /// Session state like the views above it, with one difference: it is not
    /// about any slide, so leaving one does not put it out. A presenter who
    /// turned it on to walk through three figures should not have to turn it
    /// on three times.
    spotlight: crate::spotlight::Spotlight,
    /// A measurement in progress or standing, in **world** coordinates.
    ///
    /// World rather than viewport, so a measurement stays on the thing it was
    /// taken from when the camera moves — the same reason the bounds outlines
    /// are in world space. Each end also remembers what it snapped to, which is
    /// the difference between "2.40 in" and "2.40 in from the page's left edge".
    ruler: Option<(Anchored, Anchored)>,
    /// Decoder threads, for sharpening figures the camera has zoomed into.
    ///
    /// Started with the session rather than on demand: the first zoom of a talk
    /// should not also pay for starting threads.
    sharpener: stage_render::Loader,
    /// Regions asked for and not yet arrived, so the same one is not asked for
    /// sixty times a second while it decodes.
    in_flight: std::collections::HashSet<stage_core::ResourceId>,
    /// The decoded pixels of the figure being examined closely.
    ///
    /// A figure the camera has moved into is asked for repeatedly — a pan slides
    /// the window off its edge, a further zoom wants it finer — and each of
    /// those cost a whole decode of the file, about 1.7 s for a 14-megapixel
    /// PNG. Keeping what the first window was cut from turns every one after it
    /// into a crop, which is milliseconds (ADR-0014).
    ///
    /// Exactly one, and only while the camera is close to it. Dropped as soon
    /// as attention moves, because these are the largest single things this
    /// program holds: `Sponsors.png` is 400 MB decoded.
    examined: Option<(stage_core::ResourceId, std::sync::Arc<stage_image::Image>)>,
    /// How long an animated camera move takes.
    pub move_duration: Duration,
    /// How an animated camera move is eased.
    pub move_easing: Easing,
    /// How long the camera takes to reach where a wheel notch sent it.
    ///
    /// Much shorter than [`Session::move_duration`], and for a different
    /// reason: a framing move is carrying the audience's attention somewhere
    /// and wants to be followed, while a wheel notch is the presenter's own
    /// hand and wants to feel immediate. Zero here restores the old behaviour
    /// of jumping.
    pub zoom_duration: Duration,
    /// How long an object takes to appear, leave, dim or move between states.
    ///
    /// Shorter than a camera move, and deliberately so: the camera is carrying
    /// attention somewhere and wants to be followed, while a figure appearing
    /// wants to be *there*. A fade long enough to watch is a fade long enough
    /// to be waiting for.
    pub fade_duration: Duration,
    /// How that change is eased.
    pub fade_easing: Easing,
    /// Whether a person is watching this session rather than a file receiving
    /// it. See [`Session::for_presenting`].
    presenting: bool,
    /// Every frame-decoding failure already reported, so a sticky one is said
    /// once. See [`Session::advance_videos`].
    video_faults: std::collections::HashSet<String>,
    /// The last few things each external program said, newest last (§58).
    ///
    /// One list per attached program, in the same order as `programs`, so the
    /// `D` overlay can show a child's own words under its own line. Bounded:
    /// a solver that prints once a frame would otherwise be a list that grows
    /// for the length of a talk, and the whole point of the overlay is that it
    /// fits on the slide.
    ///
    /// Beside `notes` rather than instead of it: `notes` is *taken* by the frame
    /// loop and printed, so by the time a presenter wants to know what a program
    /// said it has gone to a terminal behind the window.
    spoken: Vec<std::collections::VecDeque<String>>,
    /// Regions whose program has been told its pictures are a slow size.
    advised: std::collections::HashSet<String>,
    /// What the programs that follow the pointer were last told: the plane and
    /// where on it, the plane empty and the place `None` when the pointer was
    /// over no figure on one. `None` before anything has been told.
    ///
    /// Kept so that a program is told when the answer *changes* and not once a
    /// frame: one that blocks on its input then sleeps while the mouse is still.
    pointer_told: Option<(String, Option<[f64; 2]>, bool)>,
    /// The plane whose drag a program claimed (`Program::grabs`), while the drag
    /// lasts; and whether this drag's owner has been decided (by its first
    /// movement: a drag belongs to what it began on).
    grab: Option<String>,
    grab_decided: bool,
}

impl Session {
    /// Starts a session on a compiled deck.
    ///
    /// Deterministic: the same sequence of ticks produces the same frames,
    /// which is what §59's recording rests on. [`Session::for_presenting`] is
    /// the other one.
    pub fn new(deck: Compiled) -> Self {
        Self::build(deck, false)
    }

    /// The same, for a room rather than for a file.
    ///
    /// One difference, and it is the one §59 forbids a recording to have: a
    /// video frame the read-ahead worker has not finished is **dropped** rather
    /// than decoded on the frame thread (`Frames::hold_when_behind`). A video a
    /// thirtieth of a second behind is invisible in a room and a frame loop that
    /// stalls is not — but what comes out then depends on whether a worker
    /// thread had finished, which is a property of the machine and the day.
    ///
    /// So the *default* is the reproducible one, and the windowed path in `run`
    /// is the only thing that asks for this. Nothing about `record`, `render` or
    /// `pdf` has to know it exists.
    pub fn for_presenting(deck: Compiled) -> Self {
        Self::build(deck, true)
    }

    fn build(deck: Compiled, presenting: bool) -> Self {
        let viewport = Size::new(deck.page.width, deck.page.height);
        let home = Camera::framing(viewport);
        let mut session = Self {
            deck,
            slide: 0,
            state: 0,
            camera: home,
            home,
            dirty: true,
            quitting: false,
            viewport,
            unresolved: None,
            activated: None,
            jumps: Vec::new(),
            moving: None,
            zoom_goal: None,
            motion: Timeline::new(),
            programs: Vec::new(),
            fit: crate::fit::Fit::default(),
            keep_view: true,
            videos: Vec::new(),
            films_left: std::collections::BTreeMap::new(),
            plots_left: std::collections::BTreeMap::new(),
            linked_left: std::collections::BTreeMap::new(),
            notes: Vec::new(),
            focused: None,
            attention: None,
            debug: false,
            bounds: false,
            help: false,
            grid: Grid::Off,
            finder: None,
            going: None,
            inspecting: false,
            snapped: Vec::new(),
            proposed: None,
            held: None,
            moved: Vec::new(),
            arranging: false,
            selected: None,
            clicked: None,
            stacked: None,
            history: Vec::new(),
            list_left: false,
            announcement: None,
            yanked: None,
            fullscreens: 0,
            pointer: None,
            pointer_away: false,
            hovered: None,
            twins_hidden: false,
            pointer_moved: false,
            others_moving: false,
            crosshair_look: stage_platform::CrosshairLook::default(),
            pointing: None,
            panes: crate::panes::Views::new(),
            plots: crate::plots::Views::new(),
            pan_run: None,
            mixes: crate::blends::Mixes::new(),
            spotlight: crate::spotlight::Spotlight::new(viewport),
            ruler: None,
            sharpener: stage_render::Loader::new(2),
            in_flight: std::collections::HashSet::new(),
            examined: None,
            move_duration: Duration::from_millis(450),
            move_easing: Easing::default(),
            zoom_duration: Duration::from_millis(110),
            fade_duration: Duration::from_millis(240),
            fade_easing: Easing::default(),
            presenting,
            video_faults: std::collections::HashSet::new(),
            spoken: Vec::new(),
            advised: std::collections::HashSet::new(),
            pointer_told: None,
            grab: None,
            grab_decided: false,
        };
        // A presentation bounds what it holds; an export does not (ADR-0014).
        session.deck.set_texture_budget(DEFAULT_TEXTURE_BUDGET);
        // The first slide's first state is applied before the first frame, so
        // that a deck whose opening slide reveals things opens with them
        // hidden rather than showing everything for one frame.
        session.enter_state(0, false);
        session.open_videos();
        session
    }

    /// Which slide is showing, zero-based.
    pub fn slide(&self) -> usize {
        self.slide
    }

    /// Which state of the current slide is showing, zero-based.
    ///
    /// Zero is the slide as written. A slide with no steps only ever has this
    /// one, which is why a deck that does not use states never has to think
    /// about them.
    pub fn state(&self) -> usize {
        self.state
    }

    /// How many states the current slide has. At least one.
    pub fn states(&self) -> usize {
        self.deck.states(self.slide).len().max(1)
    }

    /// What the deck calls the current state, if it named it.
    pub fn state_label(&self) -> Option<&str> {
        self.deck.states(self.slide).get(self.state)?.label.as_deref()
    }

    /// Where the camera is.
    pub fn camera(&self) -> Camera {
        self.camera
    }

    /// Whether the next frame needs redrawing.
    pub fn is_dirty(&self) -> bool {
        self.dirty || self.pointer_moved
    }

    /// Whether the only thing to draw again is what is drawn over the slide
    /// from where the pointer is: the crosses on joined plots (§25) and the
    /// light (§18b).
    ///
    /// Then the slide and everything drawn with it are as the last frame left
    /// them, and the frame loop begins from that frame as the renderer kept it
    /// (`Renderer::keep`) rather than drawing it again. On a slide of a
    /// hundred thousand points that was the difference between a cross that
    /// kept up with the pointer and one that trailed it by a tenth of a
    /// second.
    pub fn only_the_pointer_moved(&self) -> bool {
        self.pointer_moved && !self.dirty
    }

    /// Whether anything is drawn over the slide from where the pointer is: a
    /// cross on a joined plot (the pointer is over one), or the light.
    ///
    /// The frame loop keeps the frame under them only then. Keeping costs a
    /// copy of the frame -- a resolve on the GPU, a copy of the bands in
    /// software -- worth paying when the next movement of the pointer will
    /// begin from it, and not on every frame of a slide nobody is pointing at.
    pub fn draws_from_the_pointer(&self) -> bool {
        self.hovered.is_some() || self.spotlight.is_lit()
    }

    /// Whether the presentation has been asked to end.
    pub fn is_quitting(&self) -> bool {
        self.quitting
    }

    /// Acts on one action.
    ///
    /// Navigation and camera are dispatched separately, and the split is the
    /// one [`Action::is_camera`] describes: moving the camera never changes the
    /// slide, and changing the slide never quietly moves the camera except to
    /// reset it, which is deliberate and tested.
    pub fn act(&mut self, action: &Action) {
        // Cycling is resolved here, where the slide is known, into the named
        // form that `control` understands.
        if let Some(resolved) = self.resolve_cycle(action) {
            self.act(&resolved);
            return;
        }

        // Not a camera action, and deliberately dispatched before them: a
        // shift-wheel moves nothing about the view, and routing it to a pane
        // would ask the wrong question — a blend is chosen by what it *is*
        // under, which is a different hit test from which window the hand is in.
        if let Action::BlendBy { notches, at } = action {
            if !self.scrub_blend(*notches, *at) {
                self.wheel_claimed(*notches, *at);
            }
            return;
        }

        // A drag is a run of pans from a hand, and anything else arriving ends
        // it: the button came up, or the hand did something that was not
        // dragging. See `pan_run`.
        if !matches!(action, Action::PanBy { at: Some(_), .. }) {
            self.pan_run = None;
            self.grab = None;
            self.grab_decided = false;
        }

        // Where the hand is, when it is a drag that says so. `Pointer` is sent
        // only with no button held, so without this a light on the pointer
        // (§18b) stayed where the drag began while the slide slid out from
        // under it -- and the thing a presenter was dragging into view was
        // dragged into shadow.
        if let Action::PanBy { at: Some(at), .. } = action
            && self.pointer != Some(*at)
        {
            self.pointer = Some(*at);
            self.pointer_away = false;
            self.clear_of_the_hand();
            if self.spotlight.is_lit() {
                self.dirty = true;
            }
            self.notice_the_hover();
        }

        // A drag that began on a figure whose plane a program claimed is the
        // program's: it is told where the hand is, held, and the slide stays
        // still (`tell_where_pointing`). Decided by the drag's first movement.
        if let Action::PanBy { dx, dy, at: Some(at) } = action {
            if !self.grab_decided {
                self.grab_decided = true;
                let before = Point::new(at.x + *dx, at.y + *dy);
                self.grab = self.claimed_plane_at(before);
            }
            if self.grab.is_some() {
                return;
            }
        }

        // While a hand is holding something, the drag is moving *it* (§58b).
        // The input layer sends the movement both ways, as the pan it would
        // otherwise be and as a drag of what was taken, because only this side
        // knows whether the press landed on anything: so here the pan is
        // dropped, and a press that landed on nothing leaves `held` empty and
        // pans as it always did.
        if self.held.is_some() && matches!(action, Action::PanBy { at: Some(_), .. }) {
            return;
        }

        // The spotlight is a layer over the view, and while it is on two
        // things that would otherwise be the view's are its own (§18b).
        if self.spotlight.is_on() {
            match action {
                // The bare wheel sizes the light. Before the plots and the
                // panes, which take the bare wheel when the pointer is over
                // them: with the light on a hand is pointing, not exploring,
                // and a wheel brushed while pointing at a curve must not
                // change what the curve's axes say. Control-wheel is still the
                // slide, as it is over a pane (§19b), so the zoom is held
                // rather than locked.
                Action::ZoomBy { factor, .. } => {
                    if self.spotlight.size_by(*factor) {
                        self.dirty = true;
                    }
                    return;
                }
                // Escape takes the top layer off and leaves what is under it.
                // The light is the last thing a presenter put on, so it is the
                // first thing the key that means "undo that" takes away; the
                // view they found is still there, and the key again resets it.
                Action::ResetCamera => {
                    self.spotlight.put_out();
                    self.dirty = true;
                    return;
                }
                _ => {}
            }
        }

        // Escape takes the top layer off and stops, as it does for the light
        // (§18b). A selection is the last thing a hand put on a slide being
        // arranged, so it goes first, and the view is still where it was.
        if self.arranging && matches!(action, Action::ResetCamera) && self.selection().is_some() {
            self.select(None);
            return;
        }

        if action.is_camera() {
            // A plot under the pointer takes the action first (§25): the wheel
            // there means "closer to this data", which for a plot is a narrower
            // range rather than a bigger picture. Before the panes, so a plot
            // inside a window is the innermost thing and wins.
            if let Some(applied) = self.act_on_plot(action) {
                if applied {
                    self.dirty = true;
                }
                return;
            }

            // A pane under the pointer takes the action instead of the session
            // camera (§19b), so zooming inside one window leaves the rest of
            // the slide where it is.
            //
            // Routed on the *pointer*, never on the pane's extent or on what is
            // inside it: with two windows on screen, "which one?" has to be
            // answered by where the hand is, and that answer stays the same
            // however far either has been zoomed.
            if let Some(applied) = self.act_on_pane(action) {
                if applied {
                    self.dirty = true;
                }
                return;
            }

            // Escape puts a hand-scrubbed blend back, with the camera and the
            // panes (§19c). The same argument the panes make: a stray
            // shift-wheel during a talk is otherwise a dissolve nobody can undo
            // without knowing which way to spin, and "undo my fiddling" is what
            // a presenter means by the key.
            //
            // Here rather than above `act_on_pane`, so that an Escape aimed at
            // one moved window stays about that window.
            if matches!(action, Action::ResetCamera) && !self.mixes.is_empty() {
                self.reset_blends();
            }
            // And every plot, on the same terms and for the same reason.
            if matches!(action, Action::ResetCamera) {
                self.reset_plots(true);
            }

            // A run of wheel notches compounds from where it is heading, not
            // from where the easing has reached, so that the same number of
            // notches lands in the same place however fast they arrive.
            //
            // Both wheel actions, not only the bare one: control-wheel is the
            // *same gesture* aimed at the slide (§19b), and taking the current
            // camera here would make it cancel a move in flight and land at
            // once, which is the staircase easing exists to prevent.
            let from = match action {
                Action::ZoomBy { .. } | Action::ZoomSlideBy { .. } => {
                    self.zoom_goal.unwrap_or(self.camera)
                }
                _ => {
                    self.zoom_goal = None;
                    self.camera
                }
            };
            // Reset is a toggle, and has to be: a step that frames a figure
            // makes that framing the resting view, which is what a presenter
            // who has zoomed in wants back -- but it would otherwise leave them
            // no way to see the whole slide at all. Pressing it again does
            // that, and pressing it twice is how anybody would find out.
            let home = match action {
                Action::ResetCamera if self.camera.close_to(&self.home, 1e-6) => {
                    Camera::framing(self.viewport)
                }
                _ => self.home,
            };
            let names = &self.deck;
            let (moved, applied) = apply(&from, action, self.viewport, &home, |name| {
                names.slide(self.slide).and_then(|scene| bounds_of(scene, name))
            });
            match applied {
                Applied::Moved => {
                    // Against where the camera is *heading*, not where it has
                    // reached. A notch in and a notch out in one batch of
                    // events net to nothing, and comparing with the current
                    // camera — which has barely moved yet — would read the
                    // second notch as a no-op and leave the first one gliding.
                    if !moved.close_to(&from, 1e-9) {
                        match action {
                            _ if animates(action) => self.glide_to(moved),
                            // A wheel notch is a discrete event with no hand
                            // position to follow, so it is eased. A tenth of a
                            // second: long enough that a run of notches reads
                            // as one continuous movement, short enough that the
                            // camera never feels like it is lagging the wheel.
                            Action::ZoomBy { .. } | Action::ZoomSlideBy { .. } => {
                                self.zoom_goal = Some(moved);
                                self.ease_to(moved, self.zoom_duration);
                            }
                            // A drag tracks the hand. Easing it would slide the
                            // content out from under the pointer, which feels
                            // like lag rather than like smoothing.
                            _ => {
                                self.moving = None;
                                self.camera = moved;
                            }
                        }
                        self.dirty = true;
                    }
                }
                Applied::Unresolved => {
                    // §34: an author error, not a silent no-op. It reaches the
                    // caller through the session rather than being printed
                    // here, because this module does not own an output stream.
                    self.unresolved = Some(action.clone());
                }
                Applied::Ignored => {}
            }
            return;
        }

        match action {
            // §20 treats a slide's states and the deck's slides as one
            // sequence, so the primary keys walk that sequence and a deck
            // decides where a slide ends.
            Action::Advance => {
                if self.state + 1 < self.states() {
                    self.enter_state(self.state + 1, true);
                } else {
                    self.go_to(self.slide.saturating_add(1), Edge::First);
                }
            }
            Action::Retreat => {
                if self.state > 0 {
                    self.enter_state(self.state - 1, true);
                } else if self.slide > 0 {
                    // Landing on the *last* state of the previous slide, so
                    // that back-then-forward returns where the presenter was
                    // rather than skipping everything that slide built up.
                    self.go_to(self.slide - 1, Edge::Last);
                }
            }
            Action::NextSlide => self.go_to(self.slide.saturating_add(1), Edge::First),
            Action::PreviousSlide => self.go_to(self.slide.saturating_sub(1), Edge::First),
            Action::FirstSlide => self.go_to(0, Edge::First),
            Action::LastSlide => self.go_to(self.deck.len().saturating_sub(1), Edge::First),
            Action::GoToSlide(index) => self.go_to(*index, Edge::First),
            Action::JumpBack => match self.jumps.pop() {
                Some((slide, state)) => {
                    // Asked before going, since going takes it: whether the
                    // films there were left, and on which step.
                    let left = self.films_left.get(&slide).copied();
                    self.go_to(slide, Edge::First);
                    // The step as well as the slide: a citation is usually
                    // followed from part way through a slide's steps, and
                    // coming back to its first would undo what had been built
                    // up. Landed as a jump lands, for the reason `go_to` gives,
                    // and with its films as they were left, like any return.
                    if state > 0 && state < self.states() && state != self.state {
                        self.land_motion();
                        match left {
                            Some(left) => self.resume_at(left, state),
                            None => self.arrive_at(state),
                        }
                    }
                }
                None => self.announce(
                    "no link has been followed, nor slide gone to, to go back from".to_string(),
                ),
            },
            Action::GoToType(c) => {
                // A page number already names the step, so a `.` is only for a
                // deck that numbers slides (`Compiled::numbers_pages`).
                let steps = !self.deck.numbers_pages();
                let typed = self.going.get_or_insert_with(String::new);
                // Digits, and one `.` before a step; eight characters is more
                // than any deck has slides. Anything else is not a number.
                let fits = typed.len() < 8
                    && (c.is_ascii_digit() || (*c == '.' && steps && !typed.contains('.')));
                if fits {
                    typed.push(*c);
                }
                self.dirty = true;
            }
            Action::GoToBackspace => {
                if let Some(typed) = &mut self.going
                    && typed.pop().is_some()
                {
                    self.dirty = true;
                }
            }
            Action::GoToCancel => {
                if self.going.take().is_some() {
                    self.dirty = true;
                }
            }
            Action::GoToAccept => self.go_to_typed(),
            Action::ToggleVideo => {
                for player in self.videos_on_this_slide() {
                    player.toggle();
                }
                self.dirty = true;
            }
            Action::RewindVideo => {
                for player in self.videos_on_this_slide() {
                    player.rewind();
                }
                self.dirty = true;
            }
            Action::StepVideo { frames } => {
                for player in self.videos_on_this_slide() {
                    player.step(i64::from(*frames));
                }
                self.dirty = true;
            }
            Action::SkipVideo { seconds } => {
                for player in self.videos_on_this_slide() {
                    player.skip(*seconds);
                }
                self.dirty = true;
            }
            Action::SeekVideo { fraction } => {
                for player in self.videos_on_this_slide() {
                    player.seek_fraction(*fraction);
                }
                self.dirty = true;
            }
            Action::ScaleVideoSpeed { factor } => {
                let mut now = None;
                for player in self.videos_on_this_slide() {
                    player.scale_rate(*factor);
                    now.get_or_insert(player.rate());
                }
                // Said, because nothing else can say it: a film at half speed
                // looks like a film, and a presenter who pressed the key twice
                // by accident has no other way to learn where they are. Not
                // said on a slide with no video, where the key did nothing.
                if let Some(rate) = now {
                    self.announce(format!("video at {}", crate::debug::speed(rate)));
                }
            }
            Action::FitSlide(fit) => {
                // Said either way: pressing the fit that is already on should
                // answer, or it looks like a key that does nothing.
                self.fit = *fit;
                self.announce(fit.describe().to_string());
            }
            Action::ToggleKeepView => {
                self.keep_view = !self.keep_view;
                self.announce(
                    if self.keep_view {
                        "the view is kept when the slide changes"
                    } else {
                        "each slide opens whole"
                    }
                    .to_string(),
                );
            }
            Action::ToggleSpotlight => {
                // Nothing is said: the screen going dark around the pointer is
                // the confirmation, and a line of words under it would be one
                // more thing for a room to read.
                self.spotlight.toggle();
                self.dirty = true;
            }
            Action::Quit => self.quitting = true,
            Action::Activate(at) if self.click_claimed(*at) => {
                // A click on a figure whose plane a program claimed is the program's: it
                // has been told (`click_claimed`), and nothing on the slide follows it.
            }
            Action::Activate(at) => {
                // A click dismisses a standing measurement. Otherwise the last
                // one hangs about over the slide, and there is no gesture for
                // "no thank you" that is not also a gesture for something else.
                // Not the *press*, because a press that turns into a pan should
                // keep it: a measurement is in world space and stays on what it
                // was taken across.
                if self.ruler.take().is_some() || self.proposed.take().is_some() {
                    self.dirty = true;
                }
                // While a slide is being arranged a click *chooses* (§58b),
                // and does not follow: a link under a figure somebody is
                // putting in place would otherwise open a browser every time
                // they picked the figure up and put it down where it was.
                if self.arranging {
                    self.click(*at);
                    return;
                }
                // The point is in viewport units; the scene is in world units,
                // and the camera is what relates them. Going through
                // `world_at` rather than assuming they are the same is what
                // makes a link clickable after zooming in on it.
                let world = self.camera.world_at(*at, self.viewport);
                let link =
                    self.deck.slide(self.slide).and_then(|scene| scene.link_at(world)).cloned();
                match link {
                    // Out of the deck: reported for the frame loop to open.
                    Some(Link::Url(url)) => self.activated = Some(url.into()),
                    // Within it: followed here, because it is only navigation.
                    Some(Link::Name(name)) => self.follow(&name),
                    None => {}
                }
            }
            // The developer overlay (§58). Kept here rather than in the frame
            // loop because what it reports is the *session's* — the camera, the
            // figures, the children — and the loop only draws what it is given.
            Action::ToggleDebug => {
                self.debug = !self.debug;
                self.dirty = true;
            }
            Action::ToggleBounds => {
                self.bounds = !self.bounds;
                self.dirty = true;
                // Nothing announced on a slide that names nothing. It used to
                // say "this slide names nothing -- point at anything placed",
                // for a first press on a deck with no tags, where the key could
                // look broken. On a talk that tags little that was nearly every
                // press, and it read as a complaint about the slide rather than
                // a note about the key; whoever uses `B` knows to point.
            }
            Action::ClearGuides => {
                if !self.snapped.is_empty() {
                    self.snapped.clear();
                    self.dirty = true;
                }
            }
            Action::MeasureFrom(at) => {
                let end = self.anchored(*at);
                self.ruler = Some((end.clone(), end));
                self.dirty = true;
            }
            Action::MeasureTo(at) => {
                let end = self.anchored(*at);
                if let Some((_, far)) = &mut self.ruler {
                    *far = end;
                    self.dirty = true;
                }
            }
            Action::ClearMeasure => {
                if self.ruler.take().is_some() {
                    self.dirty = true;
                }
            }
            Action::OpenFinder => {
                self.finder = Some(crate::finder::Finder::default());
                self.dirty = true;
            }
            Action::FinderType(c) => {
                if let Some(finder) = &mut self.finder
                    && finder.push(*c)
                {
                    self.dirty = true;
                }
            }
            Action::FinderBackspace => {
                if let Some(finder) = &mut self.finder
                    && finder.backspace()
                {
                    self.dirty = true;
                }
            }
            Action::FinderCancel => {
                if self.finder.take().is_some() {
                    self.dirty = true;
                }
            }
            Action::FinderAccept => self.go_to_found(),
            Action::Inspect => {
                self.inspecting = !self.inspecting;
                self.dirty = true;
                // Turning it on with the pointer over the background draws
                // nothing, because there is nothing to report on. Without this
                // the key is indistinguishable from a broken one -- the same
                // failure `B` had on a deck that names nothing.
                if self.inspecting && self.inspection().is_none() {
                    self.announce(
                        "nothing under the pointer -- move it over something placed".to_string(),
                    );
                }
            }
            Action::NudgeBy { dx, dy } => self.nudge(*dx, *dy),
            Action::Grab(at) => self.take_hold(*at),
            Action::DragTo(at) => self.drag_held(*at),
            Action::Drop => self.let_go(),
            Action::ToggleArrange => self.arrange(!self.arranging),
            Action::Undo => self.undo(),
            Action::Release => self.put_everything_back(),
            Action::YankAll => match self.everything_moved() {
                Some(lines) => {
                    let count = self.moved.len();
                    let things = if count == 1 { "change" } else { "changes" };
                    self.announce(format!("copied {count} {things}, each with its line"));
                    self.yanked = Some(lines);
                }
                None => self.announce("nothing has been moved".to_string()),
            },
            Action::Yank => {
                // A proposed size first: it is the most recent thing asked for,
                // and it is standing on screen waiting to be taken.
                match self
                    .proposed
                    .as_ref()
                    .map(|(_, call)| call.clone())
                    // What is selected before what is merely under the pointer:
                    // it is the thing lit up, and the pointer has usually gone
                    // off to the list of changes by the time the key is pressed.
                    .or_else(|| self.selected_expression())
                    .or_else(|| self.under_pointer_expression())
                    .or_else(|| self.measured_expression())
                {
                    Some(line) => {
                        self.announce(format!("copied  {line}"));
                        self.yanked = Some(line);
                    }
                    // Saying nothing would be indistinguishable from a key that
                    // does not work.
                    None => self.announce(
                        "nothing to copy: point at a named object, or right-drag to measure"
                            .to_string(),
                    ),
                }
            }
            Action::ToggleGrid => {
                self.grid = self.grid.next();
                self.dirty = true;
            }
            Action::ToggleHelp => {
                self.help = !self.help;
                self.dirty = true;
            }
            Action::Pointer(at) => {
                // Only worth a redraw while something on screen is drawn from
                // where the pointer is. A talk spends most of its life with the
                // mouse still and every overlay off, and marking each movement
                // dirty would redraw the slide sixty times a second for
                // nothing.
                if self.pointer == Some(*at) && !self.pointer_away {
                    return;
                }
                self.pointer = Some(*at);
                self.pointer_away = false;
                self.clear_of_the_hand();
                // The crosses on plots looked into together (§25): a redraw
                // only when they change, which is when the pointer crosses
                // into or out of such a plot's area, or moves inside one.
                self.notice_the_hover();
                if self.follows_the_pointer() && self.pointer_changes_the_picture() {
                    self.dirty = true;
                }
                // The light is drawn from where the pointer is, so with it on
                // every movement is a new picture. That is a frame per
                // movement for as long as it is on, which is the feature, and
                // is bounded by the key that turns it off. A frame of the
                // light alone: it is drawn over the slide, which has not moved.
                if self.spotlight.is_lit() {
                    self.pointer_moved = true;
                }
            }
            Action::PointerLeft => {
                self.pointer_away = true;
                self.notice_the_hover();
            }
            // The key that hides the crosses on joined plots went down, or
            // came up (§25). The pointer has not moved, and neither has the
            // slide: a frame of the crosses alone, begun from the one kept
            // under them, and only if there are crosses to take away or give
            // back. Over a plot joined to nothing, or away from every plot,
            // the key changes nothing on screen and asks for nothing.
            Action::HideTwins(hidden) => {
                if self.twins_hidden != *hidden {
                    self.twins_hidden = *hidden;
                    if self.hovered.as_ref().is_some_and(|hover| !hover.crosses.is_empty())
                        && !self.spotlight.is_on()
                    {
                        self.pointer_moved = true;
                    }
                }
            }
            // Recorded for the frame loop, which owns the window (§29). A
            // session with no window behind it — an export, a recording, a test
            // — simply never asks, which is why this is a count rather than
            // something that could fail here.
            Action::ToggleFullscreen => self.fullscreens += 1,
            _ => {}
        }
    }

    /// Moves to a slide, clamping to the deck.
    ///
    /// Clamps rather than wrapping. A presenter who reaches the end and presses
    /// forward again means "the talk is over", not "start again"; wrapping puts
    /// the title slide on screen during the questions.
    fn go_to(&mut self, index: usize, edge: Edge) {
        let last = self.deck.len().saturating_sub(1);
        let wanted = index;
        let index = index.min(last);
        if index == self.slide {
            // Naming the slide already showing still means something: `Home` on
            // the first slide, `End` on the last and a search that lands where
            // the presenter already is all mean "take me to the top of this
            // one", and all of them used to do nothing at all.
            //
            // Only the edge, though. Everything else in this function belongs
            // to *leaving* a slide — putting its panes and blends back, queueing
            // the figures either side of it, framing the new scene whole — and
            // none of that is happening. Its videos do go back, to wherever
            // the steps up to that edge leave them: a jump is not a step, and
            // `arrive_at` is what a jump lands through.
            //
            // And not when the index was clamped, which is `Advance` or
            // `NextSlide` past the end of the deck. There the presenter means
            // "the talk is over", and stepping back to the first state of the
            // last slide is wrapping by another name.
            if wanted != index {
                return;
            }
            let edge_state = match edge {
                Edge::First => 0,
                Edge::Last => self.states().saturating_sub(1),
            };
            if edge_state == self.state {
                return;
            }
            // A fade still in flight belongs to the state being left, and would
            // go on writing over the one being entered for the rest of its
            // duration. Landed rather than interrupted, because this is a jump
            // rather than a step: `enter_state` below cuts, and §51's
            // interruption is for the keys that glide.
            self.land_motion();
            self.arrive_at(edge_state);
            return;
        }
        // Before the slide changes, not after: the tracks belong to the slide
        // being left, and landing them once `self.slide` has moved writes them
        // into the wrong scene.
        self.land_motion();

        // The pane views belong to the slide being left. Leaving them behind
        // would mean a pane on the next slide with the same name inheriting a
        // zoom nobody asked for, and returning to this slide showing a window
        // half way into a figure — the same argument as framing a new slide
        // whole, below.
        if let Some(scene) = self.deck.slide_mut(self.slide) {
            self.panes.reset_all(scene, crate::panes::Move::Now);
        }

        // And the plots, drawn again as the deck drew them -- after what a
        // hand did to them is put by for coming back (`remember_plots`).
        // Coming back puts that back and then enters one of the slide's
        // states, which says what each plot a step has named should show.
        self.remember_plots();
        if !self.plots.is_empty() {
            for plot in crate::plots::windows(&self.deck, self.slide) {
                if self.plots.view(&plot).is_some() {
                    self.deck.replot(self.slide, plot.node, &stage_doc::plot::View::WHOLE);
                }
            }
        }
        self.plots.clear();
        self.pan_run = None;

        // And the blends, for the same reason and with one difference: a blend
        // is *content* rather than a view, so it is put back to what the deck
        // and the slide's states say rather than merely forgotten. Coming back
        // to a slide should show the map it opens on.
        for (name, remembered) in self.mixes.moved() {
            let Some(scene) = self.deck.slide(self.slide) else { break };
            let Some(stack) = crate::blends::find(scene, &name) else { continue };
            let home = self.blend_home(&stack, remembered);
            self.dissolve(&stack, home, false);
        }
        self.mixes.forget_all();

        // Where the films on the slide being left were left: coming back finds
        // them there (§26). A slide with no film has nothing to remember.
        if self.videos.iter().any(|(on, _, _)| *on == self.slide) {
            self.films_left.insert(self.slide, self.state);
        }

        self.slide = index;
        self.focused = None;
        self.attention = None;
        // What was chosen was chosen on the slide being left. What was *moved*
        // there stays moved, and stays on the list.
        self.held = None;
        self.selected = None;
        self.clicked = None;
        self.stacked = None;
        // This slide's figures ahead of everything still queued, and the ones
        // either side of it after: a presenter moving on should never be the
        // moment a figure starts decoding (ADR-0014).
        self.deck.want(index);
        if index < last {
            self.deck.want(index + 1);
        }
        if index > 0 {
            self.deck.want(index - 1);
        }
        // Where the presenter put the camera, it stays. This used to be the
        // other way round -- every slide framed whole, keeping asked for -- on
        // the argument that a zoom carried across a slide change shows the next
        // slide's corner at 4x, which looks like a bug. In a talk it was the
        // other thing that looked like one: drag the slide aside to point at
        // something, step on, and the slide jumps back to where it began.
        // Escape is the way home, and only Escape (26 October 2026: "We should
        // only restore to initial position when I press ESC"). Framing every
        // slide whole can still be asked for (`zk`, `--view reset`,
        // `Deck::reset_view`).
        //
        // The *presenter's* camera, though, not the state's. A step that framed
        // a figure left the camera on it, and that framing belongs to the slide
        // being left: carried, it would open the next slide on the old figure's
        // coordinates, a zoom nobody asked for there. So what is kept is a
        // camera resting, or heading, somewhere other than where the state being
        // left rests. A glide the state started is the state's; one a hand or a
        // key started (the wheel, `FocusOn`) is the presenter's, and is kept
        // where it *is*, not where it was heading on a slide that is gone.
        // Escape gliding home is heading where the state rests, so it is not
        // kept either: home is what was asked for.
        //
        // And a state that frames something still takes the camera there,
        // below: what a step says wins over where a hand was (§20).
        //
        // Cut rather than glide: the outgoing and incoming slides are different
        // scenes, so an animated move between their framings would show the new
        // slide sliding in from the old slide's zoom, which is a transition
        // nobody asked for. Animating *within* a slide is the feature, and §20's
        // states are where a smooth move between framings belongs.
        let heading = self.moving.as_ref().map_or(self.camera, Tween::destination);
        let presenters = !heading.close_to(&self.home, 1e-9);
        self.moving = None;
        self.zoom_goal = None;
        // Where the camera is, for the end of this function to put back.
        let kept = (self.keep_view && presenters).then_some(self.camera);
        self.camera = self.home;
        self.dirty = true;

        // The plots as a hand left them here, or left their group on another
        // slide (§25) -- before the state is entered, so that a step about a
        // plot still overrules a hand on it, as it does within the slide.
        self.recall_plots();

        // A film the presenter walked away from is where it was left, playing
        // or not, when they come back (§26): the step it was left on is
        // remembered, and only the steps between that one and the one landed
        // on say anything more to it. A slide not visited yet opens as the deck
        // placed it, and the steps up to this one move it. See `resume_at` and
        // `arrive_at`.
        let state = match edge {
            Edge::First => 0,
            Edge::Last => self.states().saturating_sub(1),
        };
        match self.films_left.remove(&index) {
            Some(left) => self.resume_at(left, state),
            None => self.arrive_at(state),
        }

        // A kept view, put back -- unless the state just entered frames
        // something of its own. Every state has a framing and most of them are
        // "the whole slide", which is the absence of an opinion rather than an
        // instruction: obeying it would make keeping the view do nothing at
        // all. One that names an object is an instruction, and stands.
        //
        // `home` is what entering the state left as its resting view, so the
        // comparison is with the thing the state actually said. And `home`
        // itself is left alone: Escape still goes to where this state rests,
        // which is the way out of a kept view.
        if let Some(kept) = kept
            && self.home.close_to(&Camera::framing(self.viewport), 1e-9)
        {
            self.camera = kept;
        }

        // What the pointer is over is on another slide now, under other plots
        // and maybe another camera: said again, so that whether a frame is kept
        // for the crosses (`draws_from_the_pointer`) is about this slide.
        self.hovered = self.hover();
    }

    /// Puts by what a hand did to the plots on the slide being left (§25).
    ///
    /// Each plot a hand moved -- a wheel, a drag, a `resume:` line -- and that
    /// is not showing the whole of itself: by its slide and key, or, for a plot
    /// joined to others (`Plot::link`), by the name that joins them, which is
    /// what every plot of that name on every slide opens on (`recall_plots`).
    /// A step's view is not kept: entering the step's state brings it back.
    /// Where it was heading rather than where an ease had reached, so that
    /// leaving in the middle of a notch keeps the notch.
    ///
    /// Everything this slide kept before is replaced, so a plot put back by
    /// Escape is forgotten here. A group is forgotten by Escape itself
    /// (`forget_linked`), because it lives on other slides too.
    fn remember_plots(&mut self) {
        let mut left = Vec::new();
        for plot in crate::plots::windows(&self.deck, self.slide) {
            if !self.plots.is_by_hand(&plot) {
                continue;
            }
            let (goal, whole) = self.plots.goal(&plot);
            if whole == (true, true) {
                continue;
            }
            let view = plot.view_of(goal, whole);
            match &plot.link {
                Some(link) => {
                    self.linked_left.insert(link.clone(), view);
                }
                None => left.push((plot.key.clone(), view)),
            }
        }
        if left.is_empty() {
            self.plots_left.remove(&self.slide);
        } else {
            self.plots_left.insert(self.slide, left);
        }
    }

    /// Puts back, on the slide just arrived at, what a hand left on its plots
    /// (`remember_plots`): a plot joined to others takes its group's view, from
    /// whichever slide a hand last moved the group on, and any other plot the
    /// view it had when this slide was left.
    ///
    /// In each plot's own units and at once, as a partner on one slide follows
    /// another (`follow_plot`): plots of one name on two slides drawn at two
    /// sizes show the same ground. And as the hand's, so that it travels on a
    /// `resume:` line and a step that says nothing about the plot leaves it.
    fn recall_plots(&mut self) {
        let left = self.plots_left.get(&self.slide).cloned().unwrap_or_default();
        if left.is_empty() && self.linked_left.is_empty() {
            return;
        }
        for plot in crate::plots::windows(&self.deck, self.slide) {
            let view = match &plot.link {
                Some(link) => self.linked_left.get(link).copied(),
                None => left.iter().find(|(key, _)| *key == plot.key).map(|(_, view)| *view),
            };
            let Some(view) = view else { continue };
            let whole = (view.x.is_none(), view.y.is_none());
            self.plots.moved_by_hand(&plot);
            if let Some(now) =
                self.plots.put(&plot, plot.span_of(&view), whole, crate::panes::Move::Now)
            {
                self.deck.replot(self.slide, plot.node, &now);
            }
        }
    }

    /// Forgets where a hand left a group of joined plots, because Escape has
    /// put one of them back: the group opens whole on every slide from now on,
    /// as it now is on this one.
    fn forget_linked(&mut self, plot: &crate::plots::Window) {
        if let Some(link) = &plot.link {
            self.linked_left.remove(link);
        }
    }

    /// Lands on a state of this slide other than by stepping onto it.
    ///
    /// Onto a slide whose films have not been left before; from a `resume:`
    /// line; from a key that jumps within the slide. Coming back to films that
    /// were left is `resume_at`, which finds them as they were. Everything a
    /// state says about *properties* is already total -- each state carries
    /// the final value of every node -- so for those it does not matter how
    /// the presenter got here. A video is the one thing that does not work
    /// that way (§26): a cue is an instruction,
    /// carried on the step that gave it, and a film is wherever the cues so
    /// far have left it.
    ///
    /// So arriving had to mean something for a film, and it meant "rewound,
    /// and then only this state's cue". Three steps -- play; go to 1.25 s and
    /// stop; show a label on that frame -- and coming back from the next slide
    /// showed the label over frame nought, because the step it landed on said
    /// nothing about the film and the two that did were never carried out.
    ///
    /// Now each video is left as stepping forward from the slide's first state
    /// would have left it: rewound to how the deck placed it, then every cue
    /// of every state up to this one, in order, **with no time passing between
    /// them**. No time, because none can be known -- how long a presenter
    /// would have waited on each step is not written anywhere. So a film a
    /// step set playing is playing from where the last cue put it, and one a
    /// step stopped on a frame is on that frame.
    fn arrive_at(&mut self, index: usize) {
        let slide = self.slide;
        for (on, _, player) in &mut self.videos {
            if *on == slide {
                player.rewind();
            }
        }
        let earlier: Vec<_> = self
            .deck
            .states(slide)
            .iter()
            .take(index)
            .map(|state| state.videos.clone())
            .filter(|cues| !cues.is_empty())
            .collect();
        for cues in &earlier {
            self.cue_videos(cues);
        }
        // The picture each film was just put on goes into its texture now, as
        // a cue's does and for the reason a cue's does: something drawn from
        // this state before any time passes -- a page of a handout, the frame
        // a jump lands on -- shows where the film *is*, not where it was.
        self.advance_videos(Duration::ZERO);
        self.enter_state(index, false);
    }

    /// Lands on a state of a slide whose films the presenter has been to and
    /// left, and finds them as they were left (§26): at the same place,
    /// playing or not, at the same speed.
    ///
    /// A film runs only while its slide is showing (`advance_videos`), so one
    /// walked away from has stood still, and there is nothing to put back --
    /// only nothing to undo. What `arrive_at` does on a first visit, rewinding
    /// and then carrying out every cue up to the step landed on, would throw
    /// away the place a presenter stopped at to go and look at something else.
    ///
    /// The steps *after* the one it was left on are another matter. Skip a
    /// slide's steps with the down arrow and come back with the left, and the
    /// landing is on its last step, which may be the one that stopped the film
    /// on the frame its label is about. So the cues of the steps between the
    /// one left and the one landed on are carried out, in order and with no
    /// time between them, as `arrive_at` carries out its own. Landing on an
    /// earlier step than the one left -- the top of the slide, from the slide
    /// before it -- undoes nothing. `r` is still the way back to the start.
    fn resume_at(&mut self, left: usize, index: usize) {
        let slide = self.slide;
        // The picture each film was left on, back in its texture: a slide far
        // enough away may have had it let go.
        for (on, resource, player) in &mut self.videos {
            if *on == slide
                && let Some(frame) = player.current()
            {
                let _ = self.deck.textures.insert_rgba8(
                    *resource,
                    frame.width,
                    frame.height,
                    &frame.rgba,
                );
            }
        }
        let skipped: Vec<_> = self
            .deck
            .states(slide)
            .iter()
            .enumerate()
            .filter(|(at, _)| *at > left && *at < index)
            .map(|(_, state)| state.videos.clone())
            .filter(|cues| !cues.is_empty())
            .collect();
        for cues in &skipped {
            self.cue_videos(cues);
        }
        self.advance_videos(Duration::ZERO);
        self.show_state(index, false, index > left);
    }

    /// Scrubs the blend a gesture points at (§19c).
    ///
    /// The presenter-driven half of blending: shift-wheel over two maps and one
    /// dissolves into the other under the hand, at whatever mix they stop at.
    /// A step can say the same thing, and says it reproducibly — this is for
    /// the sentence that is being spoken *now*, half way between two pictures.
    ///
    /// Eased, like a wheel notch anywhere else and for the same reason
    /// (`docs/architecture/panes.md`): a notch is a discrete event, and jumping
    /// between notches makes a staircase rather than a dissolve. Compounded
    /// from where the last notch was *heading* rather than from where it has
    /// reached, so a fast spin and a slow one land in the same place.
    ///
    /// Whether there was a blend there to take it: when there was not, the
    /// notches may be a program's ([`Session::wheel_claimed`]).
    fn scrub_blend(&mut self, notches: f64, at: Point) -> bool {
        let world = self.camera.world_at(at, self.viewport);
        let Some(scene) = self.deck.slide(self.slide) else { return false };
        let Some(stack) = crate::blends::under(scene, world) else { return false };
        // A blend of one layer has nowhere to go, and a blend of none is
        // already a diagnostic from layout. Either way the wheel should not
        // wake the frame loop up.
        if stack.len() < 2 {
            return true;
        }
        // Where it is *heading*, when nothing has scrubbed it yet: a notch
        // that lands during a step's own dissolve compounds from where the step
        // was taking it, as a second notch compounds from the first.
        let resting = self.blend_heading(&stack);
        let from = match self.mixes.holds(&stack.name) {
            true => self.mixes.goal(scene, &stack),
            false => resting,
        };
        let to = crate::blends::scrubbed(from, notches, stack.top());
        if (to - from).abs() < 1e-9 {
            return true;
        }
        self.mixes.aim_from(&stack, resting, to);
        self.dissolve(&stack, to, true);
        self.dirty = true;
        true
    }

    /// Where a blend is going: the end of a dissolve in flight, else what is
    /// on screen.
    ///
    /// What "where this blend was before the hand" has to mean. Read off the
    /// scene alone it is whatever fraction a fade had reached at the instant of
    /// the first notch -- 0.3 of the way to the map a step had just asked for,
    /// say -- and that became the mix Escape returned to.
    fn blend_heading(&self, stack: &crate::blends::Stack) -> f64 {
        let heading = self.motion.destinations();
        let scene = self.deck.slide(self.slide);
        stack.mix_of(|id| {
            heading
                .iter()
                .find(|(moving, _)| *moving == id)
                .map(|(_, to)| (to.visible, to.opacity))
                .or_else(|| scene?.get(id).map(|node| (node.visible, node.opacity)))
        })
    }

    /// Where a hand-scrubbed blend goes back to: what the state showing says.
    ///
    /// **The state's, asked now**, and not a number remembered from the first
    /// notch. A blend a step names has its layers in every state of the slide
    /// (`state::resolve` seeds them), so what it should be showing is always
    /// there to read -- and it changes when the state does. Remembering it
    /// went wrong exactly then: scrub on the state that says gravity, step
    /// back to one that says topography (the hand's mix is kept through a step
    /// that does not name the blend), press Escape, and the slide went to
    /// gravity on a state that had never asked for it.
    ///
    /// A blend no step names is in no state. Nothing but the hand ever moves
    /// it, so where it was before the hand is the one thing worth remembering,
    /// and that is what `fallback` is.
    fn blend_home(&self, stack: &crate::blends::Stack, fallback: f64) -> f64 {
        let Some(state) = self.deck.states(self.slide).get(self.state) else { return fallback };
        let said = |id: stage_core::NodeId| {
            state
                .nodes
                .iter()
                .find(|(node, _)| *node == id)
                .map(|(_, value)| (value.visible, value.opacity))
        };
        match stack.layers.iter().any(|layer| said(*layer).is_some()) {
            true => stack.mix_of(said),
            false => fallback,
        }
    }

    /// Puts every hand-scrubbed blend back where it was before the hand.
    fn reset_blends(&mut self) {
        for (name, remembered) in self.mixes.moved() {
            let Some(scene) = self.deck.slide(self.slide) else { return };
            let Some(stack) = crate::blends::find(scene, &name) else { continue };
            let home = self.blend_home(&stack, remembered);
            self.dissolve(&stack, home, true);
        }
        self.mixes.forget_all();
        self.dirty = true;
    }

    /// Takes a blend to a mix, easing there or arriving at once.
    ///
    /// Writes the layers, which is where a mix lives, through the same
    /// [`Track`]s a state change uses — so an interrupted dissolve continues
    /// from where it had reached rather than snapping, and a dissolve running
    /// when the slide is left is landed by [`Session::land_motion`] like any
    /// other animation. Nothing here knows that a blend is a blend once the
    /// node states are computed, which is the point.
    fn dissolve(&mut self, stack: &crate::blends::Stack, mix: f64, animate: bool) {
        let (duration, easing) = (self.fade_duration, self.fade_easing);
        let Some(scene) = self.deck.slide(self.slide) else { return };
        let targets = stack.at(scene, mix);
        let mut started = Vec::new();
        let Some(scene) = self.deck.slides.get_mut(self.slide) else { return };
        for (id, target) in targets {
            let current = scene.get(id).map_or(target, |node| NodeState {
                visible: node.visible,
                opacity: node.opacity,
                transform: node.transform,
            });
            let track = match animate {
                true => Track::between(id, current, target, duration, easing),
                false => None,
            };
            match track {
                Some(track) => {
                    let first = track.value();
                    scene.set_visible(id, first.visible);
                    scene.set_opacity(id, first.opacity);
                    started.push(track);
                }
                None => {
                    scene.set_visible(id, target.visible);
                    scene.set_opacity(id, target.opacity);
                }
            }
        }
        for track in started {
            self.motion.start(track);
        }
    }

    /// Finishes every property animation at once, writing its destination.
    ///
    /// Called when leaving a slide, so the slide being left keeps what its last
    /// state asked for. Clearing without this would leave a figure permanently
    /// half faded — the one thing an interrupted animation must never do — and
    /// the presenter would find it on the way back.
    ///
    /// Also called by the keys that *jump* within a slide, where the same
    /// argument applies for the same reason: a fade left running would carry on
    /// writing over the state being jumped to. The keys that step do not, which
    /// is §51's interruption.
    fn land_motion(&mut self) {
        if !self.motion.is_running() {
            return;
        }
        let destinations = self.motion.destinations();
        self.motion.clear();
        if let Some(scene) = self.deck.slides.get_mut(self.slide) {
            for (id, node) in destinations {
                scene.set_visible(id, node.visible);
                scene.set_opacity(id, node.opacity);
                scene.set_transform(id, node.transform);
            }
        }
    }

    /// Shows a state of the current slide.
    ///
    /// Writes each affected node's properties into the retained scene. Nothing
    /// is measured and no glyph is reshaped: every value here is one the
    /// renderer already reads, which is what §24 means by distinguishing a
    /// content change from a layout change.
    ///
    /// Because each state carries the *final* value of every node any step
    /// touches, this is total: it does not matter which state was showing
    /// before, and stepping back costs exactly what stepping forward costs.
    ///
    /// One exception, and it is the presenter's: a blend the hand has scrubbed
    /// keeps its mix through a step that says nothing about it (§19c). See
    /// `held` below.
    ///
    /// `animate` glides the camera rather than cutting to it. Within a slide
    /// that is the point (§21); arriving on a new slide it is not, because
    /// the scene either side of a cut is a different one.
    fn enter_state(&mut self, index: usize, animate: bool) {
        self.show_state(index, animate, true);
    }

    /// `enter_state`, saying whether the state's own video cues are carried
    /// out. They are not when coming back to films that were left on this
    /// state or one after it: those are where the presenter left them
    /// (`resume_at`).
    fn show_state(&mut self, index: usize, animate: bool, cue: bool) {
        if index >= self.deck.states(self.slide).len() {
            self.state = 0;
            return;
        }
        // How long the camera, the windows and the plots take to get here:
        // what the step between the two states says, whichever way it is
        // crossed, or the presentation's own pace. A jump of more than one
        // state takes the pace of the state it lands on.
        let left = self.state;
        let between = if index == left + 1 || left != index + 1 { index } else { left };
        let pace = self
            .deck
            .states(self.slide)
            .get(between)
            .and_then(|state| state.taking)
            .unwrap_or(self.move_duration);
        self.state = index;
        // A run of wheel notches was heading somewhere on the state being left,
        // and this state's own framing is where the camera is going now. Left
        // standing, the next notch would compound from a goal belonging to a
        // view nobody is looking at any more, and the camera would ease away
        // from what the step framed (§18).
        self.zoom_goal = None;
        // A page is what a reader turns, so a step advances it. See
        // `Compiled::number_pages`.
        self.deck.number_pages(self.slide, index);
        // Read *after* that, because numbering lays the counter out again and
        // a relayout gives new handles to whatever was under it: a copy of the
        // state taken first would be writing through the old ones. Everything
        // below writes the whole state, so what the relayout rebuilt needs no
        // separate settling.
        let Some(state) = self.deck.states(self.slide).get(index).cloned() else { return };
        self.deck.take_rebuilt();

        // What this step tells the videos (§26). Carried out on the way in,
        // from either direction, and only for the videos the step named --
        // unless they were left on this step or a later one, and are as left.
        if cue {
            self.cue_videos(&state.videos);
        }

        // The layers of every blend the hand has scrubbed that this step says
        // nothing about (§19c). Their values are in `state.nodes` like any other
        // node's -- a blend's layers are seeded into every state so that
        // stepping back restores them -- so writing the state blindly would
        // snap a hand-scrubbed map back underneath a step that only revealed a
        // label. `State::blends` is what distinguishes the two.
        let held: Vec<stage_core::NodeId> = match self.mixes.is_empty() {
            true => Vec::new(),
            false => self.deck.slide(self.slide).map_or_else(Vec::new, |scene| {
                crate::blends::stacks(scene)
                    .into_iter()
                    .filter(|stack| {
                        self.mixes.holds(&stack.name) && !state.blends.contains(&stack.name)
                    })
                    .flat_map(|stack| stack.layers)
                    .collect()
            }),
        };

        let (fade_duration, fade_easing) = (self.fade_duration, self.fade_easing);
        let mut started = Vec::new();
        if let Some(scene) = self.deck.slides.get_mut(self.slide) {
            for (id, target) in &state.nodes {
                if held.contains(id) {
                    continue;
                }
                // Where the node is *now*, which mid-animation is part way
                // through the last change rather than where that change was
                // going. Starting from there is what §51 calls interruption: a
                // presenter stepping quickly never sees anything snap back.
                let current = scene.get(*id).map_or(*target, |node| NodeState {
                    visible: node.visible,
                    opacity: node.opacity,
                    transform: node.transform,
                });
                let track = if animate {
                    Track::between(*id, current, *target, fade_duration, fade_easing)
                } else {
                    None
                };
                match track {
                    Some(track) => {
                        // The node is drawn throughout, so the first frame of a
                        // fade-in is written before it starts moving.
                        let first = track.value();
                        scene.set_visible(*id, first.visible);
                        scene.set_opacity(*id, first.opacity);
                        scene.set_transform(*id, first.transform);
                        started.push(track);
                    }
                    None => {
                        scene.set_visible(*id, target.visible);
                        scene.set_opacity(*id, target.opacity);
                        scene.set_transform(*id, target.transform);
                    }
                }
            }
        }
        for track in started {
            self.motion.start(track);
        }

        // A state that sets a blend's mix overrules the hand: the step said
        // gravity, so gravity is what Escape should now return to, not whatever
        // the slide happened to open on. A blend no step mentions keeps where
        // the presenter scrubbed it — stepping forward to reveal a label must
        // not snap the map back underneath it.
        //
        // Which blends the step named is a property of the *step*, carried on
        // the state. Asking `state.nodes` instead — which is what this did —
        // answers "yes" for every blend on the slide in every state, because
        // each state carries the final value of every node any step touches and
        // a blend's layers are seeded into all of them.
        for name in &state.blends {
            self.mixes.forget(name);
        }

        // A state that frames nothing rests on the whole slide; one that frames
        // an object rests there instead, which the branch below records.
        let resting_before = self.home;
        self.home = Camera::framing(self.viewport);

        // The camera is a property of the state, so it is set here rather than
        // left wherever the presenter dragged it. A state whose framing names
        // something with no bounds leaves the camera alone; the diagnostic
        // raised when the deck was compiled is what explains why.
        if let Some(scene) = self.deck.slide(self.slide)
            && let Some(destination) = crate::state::framing_of(
                &state.camera,
                scene,
                self.viewport,
                crate::control::FOCUS_PADDING,
            )
        {
            // And it is what the camera comes *back* to. §20 lets a state carry
            // its own resting view, and `control::apply` takes `home` as an
            // argument precisely so that it can be one -- but the session was
            // always handing it the whole slide. So a presenter who zoomed in
            // on a state that had already framed a figure could not get back to
            // that framing: Escape went to the whole slide, and the only way
            // back was to leave the slide and return, which re-runs this.
            self.home = destination;
            // A kept view holds through a step that says nothing new about the
            // camera, as it holds through a slide change: a presenter who has
            // zoomed in on a figure whose steps fade things in, or move a
            // window inside it, asked to stay where they are. A step that rests
            // where the state before it rested -- the whole slide, in most
            // decks -- is the absence of an opinion. One that frames something
            // else, or goes back to the whole slide from something framed,
            // still moves the camera (§20), and Escape still goes home. A move
            // already in flight is left to arrive: it is going where this state
            // rests, or it is the presenter's.
            let kept = self.keep_view && destination.close_to(&resting_before, 1e-9);
            if kept {
                // Where the presenter put it.
            } else if animate {
                // A move already in flight must be redirected even when the
                // camera has not yet left where it started: two states in quick
                // succession leave the first move running, and without this the
                // camera glides on to the state the presenter has already
                // stepped past.
                if self.moving.is_some() || !destination.close_to(&self.camera, 1e-9) {
                    self.glide_over(destination, pace);
                }
            } else {
                self.moving = None;
                self.camera = destination;
            }
        }

        // And where the panes look (§19b). Total, like everything else a state
        // carries: a state that says nothing about panes puts them back to
        // showing all of themselves, so stepping back lands where stepping
        // forward did rather than wherever the presenter last spun the wheel.
        let how = match animate {
            true => crate::panes::Move::Over(pace, self.move_easing),
            false => crate::panes::Move::Now,
        };
        let wanted = state.panes.clone();
        if let Some(scene) = self.deck.slides.get_mut(self.slide) {
            match wanted {
                Some(view) => {
                    crate::panes::look_on(
                        scene,
                        &mut self.panes,
                        &view.plane,
                        view.at,
                        view.across,
                        how,
                    );
                }
                None => {
                    self.panes.reset_all(scene, how);
                }
            }
        }

        // And what part of each plot shows (§25). A step that names a plot
        // overrules a hand; a step about something else leaves a plot a hand
        // has zoomed alone, as it leaves a scrubbed blend alone -- stepping
        // forward to reveal a note must not put the curve back under it.
        self.show_plots(&state.plots, &state.plots_said, how);
        self.dirty = true;
    }

    /// The view the state showing gives a plot, which is where Escape puts it.
    fn plot_home(&self, plot: &crate::plots::Window) -> stage_doc::plot::View {
        let whole = stage_doc::plot::View::WHOLE;
        let Some(scene) = self.deck.slide(self.slide) else { return whole };
        let Some(state) = self.deck.states(self.slide).get(self.state) else { return whole };
        state
            .plots
            .iter()
            .find(|(name, _)| {
                scene
                    .find(name)
                    .is_some_and(|id| crate::plots::plots_under(scene, id).contains(&plot.node))
            })
            .map_or(whole, |(_, view)| *view)
    }

    /// Sends one plot to a view, and draws it there if it arrives at once.
    ///
    /// Returns whether it had anywhere to go.
    fn send_plot(
        &mut self,
        plot: &crate::plots::Window,
        view: &stage_doc::plot::View,
        how: crate::panes::Move,
    ) -> bool {
        let to = plot.span_of(view);
        let whole = (view.x.is_none(), view.y.is_none());
        let (goal, heading_whole) = self.plots.goal(plot);
        // Already heading there: putting it there again would start an ease
        // from rest to rest, which draws nothing and keeps the frame loop awake
        // for its whole duration.
        if heading_whole == whole && goal.close_to(&to, 1e-12) {
            return false;
        }
        if let Some(now) = self.plots.put(plot, to, whole, how) {
            self.deck.replot(self.slide, plot.node, &now);
        }
        self.follow_plot(plot, how);
        self.dirty = true;
        true
    }

    /// Sends every plot linked with `plot` where `plot` is going (§25).
    ///
    /// The plots' own form of windows on one plane following each other
    /// (`panes::match_others`): three maps of one ground, each with its axes,
    /// looked into together so the audience compares like with like. In data
    /// units, so plots drawn at different sizes still show the same ground;
    /// the same way, eased or at once; and moved by whoever moved `plot`, so a
    /// hand's zoom travels on the `resume:` line for each of them and a step's
    /// comes back with the state.
    fn follow_plot(&mut self, plot: &crate::plots::Window, how: crate::panes::Move) {
        let Some(link) = &plot.link else { return };
        let (goal, whole) = self.plots.goal(plot);
        let view = plot.view_of(goal, whole);
        let by_hand = self.plots.is_by_hand(plot);
        let partners: Vec<_> = crate::plots::windows(&self.deck, self.slide)
            .into_iter()
            .filter(|other| other.node != plot.node && other.link.as_ref() == Some(link))
            .collect();
        for partner in partners {
            let to = partner.span_of(&view);
            if let Some(now) = self.plots.put(&partner, to, whole, how) {
                self.deck.replot(self.slide, partner.node, &now);
            }
            match by_hand {
                true => self.plots.moved_by_hand(&partner),
                false => self.plots.moved_by_a_step(&partner),
            }
        }
        self.dirty = true;
    }

    /// Puts each plot a state names where that state says (§25).
    fn show_plots(
        &mut self,
        wanted: &[(stage_core::Name, stage_doc::plot::View)],
        said: &[stage_core::Name],
        how: crate::panes::Move,
    ) {
        if wanted.is_empty() {
            return;
        }
        let plots = crate::plots::windows(&self.deck, self.slide);
        for (name, view) in wanted {
            let Some(scene) = self.deck.slide(self.slide) else { return };
            let Some(id) = scene.find(name) else { continue };
            let under = crate::plots::plots_under(scene, id);
            for plot in plots.iter().filter(|plot| under.contains(&plot.node)) {
                if self.plots.is_by_hand(plot) && !said.contains(name) {
                    continue;
                }
                self.plots.moved_by_a_step(plot);
                self.send_plot(plot, view, how);
            }
        }
    }

    /// Puts every plot back to what the state showing says.
    ///
    /// Escape's half of a plot: a stray wheel notch in front of a room is
    /// otherwise a zoom nobody can undo without knowing how far they went.
    /// Returns how many had anywhere to go.
    fn reset_plots(&mut self, animate: bool) -> usize {
        // Every group with a plot here goes back on every slide (§25): Escape
        // is about this slide, and these plots are its.
        if !self.linked_left.is_empty() {
            for plot in crate::plots::windows(&self.deck, self.slide) {
                self.forget_linked(&plot);
            }
        }
        if self.plots.is_empty() {
            return 0;
        }
        let how = match animate {
            true => crate::panes::Move::Over(self.move_duration, self.move_easing),
            false => crate::panes::Move::Now,
        };
        let mut moved = 0;
        for plot in crate::plots::windows(&self.deck, self.slide) {
            let home = self.plot_home(&plot);
            self.plots.moved_by_a_step(&plot);
            if self.send_plot(&plot, &home, how) {
                moved += 1;
            }
        }
        moved
    }

    /// Applies a camera action to the plot under the pointer, if there is one.
    ///
    /// `None` means "not a plot's business"; `Some(moved)` means the plot took
    /// it, and whether anything changed. The same contract as
    /// [`Session::act_on_pane`], and the same rule about what routes: only an
    /// action with a hand behind it, because a plot is chosen by where the hand
    /// is.
    fn act_on_plot(&mut self, action: &Action) -> Option<bool> {
        use crate::panes::Move;

        let pointed = matches!(
            action,
            Action::ZoomBy { .. } | Action::PanBy { at: Some(_), .. } | Action::ResetCamera
        );
        if !pointed {
            return None;
        }
        let plots = crate::plots::windows(&self.deck, self.slide);
        if plots.is_empty() {
            return None;
        }
        let scene = self.deck.slide(self.slide)?;
        let over =
            |at: Point| crate::plots::under(scene, &plots, self.camera.world_at(at, self.viewport));
        // The plot a plot boxes (`Plot::locates`), which every gesture over the
        // one that boxes it is about.
        let located = |plot: &crate::plots::Window| {
            let name = plot.locates.as_ref()?;
            plots.iter().find(|other| other.node != plot.node && &other.key == name).cloned()
        };

        match action {
            Action::ZoomBy { factor, at } => {
                let (plot, part, local) = over(*at)?;
                // Over the whole survey the wheel is about the box: the
                // close-up zooms about its own middle, so the box grows or
                // shrinks where it is rather than wandering to the pointer.
                let (plot, part, about) = match located(&plot) {
                    Some(target) => (target, crate::plots::Part::Data, (0.5, 0.5)),
                    None => {
                        let about = plot.fractions(local);
                        (plot, part, about)
                    }
                };
                // From where it is *heading*, so a run of notches compounds
                // the way one on the camera does.
                let (goal, whole) = self.plots.goal(&plot);
                let to = plot.zoom(goal, *factor, about, part);
                if to == goal {
                    // As far as a plot goes. Taken, and nothing moved: handing
                    // it to the slide instead would start zooming the page the
                    // moment a plot ran out of digits.
                    return Some(false);
                }
                let whole = (whole.0 && to.x == goal.x, whole.1 && to.y == goal.y);
                let how = Move::Over(self.zoom_duration, self.move_easing);
                self.plots.put(&plot, to, whole, how);
                self.plots.moved_by_hand(&plot);
                self.follow_plot(&plot, how);
                Some(true)
            }
            Action::PanBy { dx, dy, at: Some(at) } => {
                // Where the hand was before this movement, which for the first
                // of a drag is where it took hold.
                let before = Point::new(at.x + *dx, at.y + *dy);
                let carried = self.pan_run.as_ref().filter(|(last, _)| {
                    (last.x - before.x).to_pt().abs() < 1e-6
                        && (last.y - before.y).to_pt().abs() < 1e-6
                });
                let fresh = carried.is_none();
                let owner = match carried {
                    Some((_, owner)) => owner.clone(),
                    None => over(before).map(|(plot, part, _)| (plot.key, part)),
                };
                self.pan_run = Some((*at, owner.clone()));
                let (key, part) = owner?;
                let plot = plots.iter().find(|plot| plot.key == key)?.clone();
                let (dx, dy) =
                    crate::plots::local_delta(scene, &self.camera, self.viewport, &plot, *dx, *dy)?;
                let area = plot.drawn.area;
                if let Some(target) = located(&plot) {
                    // The box goes with the hand, which is the opposite of the
                    // view's movement the action carries; and where the hand
                    // took hold matters only on a drag's first movement.
                    let held = match fresh {
                        true => over(before).map(|(_, _, local)| plot.fractions(local)),
                        false => None,
                    };
                    let hand =
                        (-(dx.to_pt() / area.width().to_pt()), dy.to_pt() / area.height().to_pt());
                    let (goal, whole) = self.plots.goal(&target);
                    let to = plot.steer(&target, goal, held, hand);
                    if to == goal {
                        return Some(false);
                    }
                    let whole = (whole.0 && to.x == goal.x, whole.1 && to.y == goal.y);
                    let now = self.plots.put(&target, to, whole, Move::Now);
                    self.plots.moved_by_hand(&target);
                    if let Some(now) = now {
                        self.deck.replot(self.slide, target.node, &now);
                    }
                    self.follow_plot(&target, Move::Now);
                    return Some(true);
                }
                let (goal, whole) = self.plots.goal(&plot);
                // The action carries the *view's* movement, which is opposite
                // the hand's: moving it right shows what was further right, and
                // moving it down shows what was lower.
                let to = goal.slid(
                    dx.to_pt() / area.width().to_pt(),
                    -(dy.to_pt() / area.height().to_pt()),
                    part.axes(),
                    plot.home(),
                    plot.drawn.log,
                );
                if to == goal {
                    return Some(false);
                }
                let whole = (whole.0 && to.x == goal.x, whole.1 && to.y == goal.y);
                // At once: a drag tracks the hand, and easing would slide the
                // data out from under the pointer.
                let now = self.plots.put(&plot, to, whole, Move::Now);
                self.plots.moved_by_hand(&plot);
                if let Some(now) = now {
                    self.deck.replot(self.slide, plot.node, &now);
                }
                self.follow_plot(&plot, Move::Now);
                Some(true)
            }
            Action::ResetCamera => {
                // Over a plot that has been moved, Escape puts that plot back.
                // Over one that is already home it means the slide, exactly as
                // it does over a pane that is.
                let (plot, ..) = over(self.pointer?)?;
                // Over the whole survey, Escape is about the close-up: the box
                // goes home with it.
                let plot = located(&plot).unwrap_or(plot);
                // And its group, on every slide it is on (§25).
                self.forget_linked(&plot);
                let home = self.plot_home(&plot);
                self.plots.moved_by_a_step(&plot);
                let how = Move::Over(self.move_duration, self.move_easing);
                self.send_plot(&plot, &home, how).then_some(true)
            }
            _ => None,
        }
    }

    /// Draws again, zoomed, every plot a relayout has just drawn afresh.
    ///
    /// A live update lowers the region it owns from the deck's own model, which
    /// knows nothing of where a presenter was looking. So a plot inside one
    /// came back whole on every value a solver sent -- zoom into the tail of a
    /// converging misfit and it sprang back ten times a second. The view is
    /// the session's, and is put back here.
    fn settle_plots(&mut self) {
        let relaid = self.deck.take_relaid_plots();
        if relaid.is_empty() || self.plots.is_empty() {
            return;
        }
        let plots = crate::plots::windows(&self.deck, self.slide);
        for (slide, node) in relaid {
            if slide != self.slide {
                continue;
            }
            let Some(plot) = plots.iter().find(|plot| plot.node == node) else { continue };
            if let Some(view) = self.plots.view(plot) {
                self.deck.replot(self.slide, plot.node, &view);
                self.dirty = true;
            }
        }
    }

    /// Turns [`Action::FocusNext`] or [`Action::FocusPrevious`] into a
    /// [`Action::FocusOn`] naming an object on the current slide.
    ///
    /// Cycles in document order, which is the order the presenter wrote them
    /// and therefore the order they expect to walk. Returns `None` for any
    /// other action, and for a slide with nothing named — in which case the
    /// action falls through to `control`, which reports it unresolved rather
    /// than swallowing a keystroke that did nothing.
    fn resolve_cycle(&mut self, action: &Action) -> Option<Action> {
        let forward = match action {
            Action::FocusNext => true,
            Action::FocusPrevious => false,
            _ => return None,
        };
        let scene = self.deck.slide(self.slide)?;
        // In document order, which is the order the slide reads in and which
        // `Scene::named` already yields -- it walks the node list rather than
        // the name index for exactly this reason. Written out here rather than
        // called, so the ordering this depends on is visible where it matters:
        // a key whose sequence is not reproducible is one nobody can learn.
        let names: Vec<_> = scene.nodes().iter().filter_map(|node| node.name.clone()).collect();
        if names.is_empty() {
            return None;
        }
        let next = match (self.focused, forward) {
            // The first press frames the first target rather than the second,
            // however the deck was left.
            (None, true) => 0,
            (None, false) => names.len() - 1,
            (Some(current), true) => (current + 1) % names.len(),
            (Some(current), false) => (current + names.len() - 1) % names.len(),
        };
        self.focused = Some(next);
        self.attention = names.get(next).map(|name| name.as_str().to_string());
        self.dirty = true;
        names.get(next).cloned().map(Action::FocusOn)
    }

    /// Starts an animated move to a pose.
    ///
    /// Redirects an existing move rather than replacing it, so a second target
    /// chosen mid-flight continues from where the camera is instead of snapping
    /// back to where the first move began (§51).
    pub fn glide_to(&mut self, destination: Camera) {
        self.glide_over(destination, self.move_duration);
    }

    /// [`Session::glide_to`], taking a stated time: a step's own pace.
    fn glide_over(&mut self, destination: Camera, over: Duration) {
        let tween = match &self.moving {
            Some(active) => active.redirect(destination, over, self.move_easing),
            None => Tween::new(self.camera, destination, over, self.move_easing),
        };
        self.camera = tween.value();
        self.moving = Some(tween);
        self.dirty = true;
    }

    /// Moves the camera towards a pose over a given time.
    ///
    /// [`Session::glide_to`] with a duration of its own, for the wheel, whose
    /// easing is a tenth of what carrying attention to a figure wants.
    fn ease_to(&mut self, destination: Camera, over: Duration) {
        let tween = match &self.moving {
            Some(active) => active.redirect(destination, over, self.move_easing),
            None => Tween::new(self.camera, destination, over, self.move_easing),
        };
        self.camera = tween.value();
        self.moving = Some(tween);
    }

    /// Advances any animation by a time step.
    ///
    /// Returns whether something is still moving, which is what keeps the loop
    /// redrawing for exactly as long as the move lasts and no longer.
    ///
    /// Time arrives as an argument rather than from a clock so that the same
    /// sequence of steps always produces the same frames — the property §59's
    /// deterministic playback needs, and the reason this is testable at all.
    pub fn tick(&mut self, delta: Duration) -> bool {
        self.tick_paced(delta, None)
    }

    /// [`Session::tick`], with the films on the slide moved by `films` rather
    /// than by `delta` when it is given: a film on a beat kept to the display
    /// (`crate::pace`), which moves a whole step at a time, or not at all
    /// until its next step is due.
    pub fn tick_paced(&mut self, delta: Duration, films: Option<Duration>) -> bool {
        let mut moved = false;

        // An announcement is on a countdown rather than a deadline, so that it
        // lasts the same number of *seconds of the talk* whether the talk is
        // being given or recorded (§59).
        if let Some((_, left)) = &mut self.announcement {
            *left -= delta.as_secs_f64();
            if *left <= 0.0 {
                self.announcement = None;
                // Only on the frame it goes. The words do not change while it
                // is up and the overlay that draws them is cached, so reporting
                // movement every tick redrew the whole slide sixty times a
                // second for three seconds to show the same sentence (§68).
                // `announce` marks the frame it appears on.
                moved = true;
            }
        }

        // Read the external programs first, so a value that arrived this frame
        // is on screen this frame rather than next.
        self.poll_programs();
        // And anything a relayout rebuilt that did not come through here.
        self.settle_rebuilt();
        self.settle_plots();
        if self.advance_videos(films.unwrap_or(delta)) {
            moved = true;
        }
        // Whether anything but the films moves, which takes them off their beat
        // (`Session::film_to_pace`). The light, the camera, a pane, a plot or a
        // step's motion all move with the clock, and on a beat they would move
        // only as often as the film's pictures change.
        let mut others = false;
        // The light coming on, going, or reaching the size a notch asked for.
        if self.spotlight.advance(delta) {
            moved = true;
            others = true;
        }

        if let Some(tween) = &mut self.moving {
            let running = tween.advance(delta);
            self.camera = tween.value();
            if !running {
                self.moving = None;
                // The wheel has arrived; the next notch starts from here.
                self.zoom_goal = None;
            }
            moved = true;
            others = true;
        }

        if !self.panes.is_still()
            && let Some(scene) = self.deck.slides.get_mut(self.slide)
            && self.panes.advance(scene, delta)
        {
            moved = true;
            others = true;
        }

        // Every plot easing towards a view is drawn again where it has got to.
        // A lowering per plot per frame, which is what makes the ticks change
        // as the range narrows rather than once it has -- and is cheap for the
        // reason a live value is (§24, §68).
        if !self.plots.is_still() {
            let plots = crate::plots::windows(&self.deck, self.slide);
            for (key, view) in self.plots.advance(&plots, delta) {
                if let Some(plot) = plots.iter().find(|plot| plot.key == key) {
                    self.deck.replot(self.slide, plot.node, &view);
                }
            }
            moved = true;
            others = true;
        }

        if self.motion.is_running() {
            // A track that lands on this advance reports its final value before
            // it is dropped, so nothing is ever left part way.
            self.motion.advance(delta);
            let values = self.motion.values();
            if let Some(scene) = self.deck.slides.get_mut(self.slide) {
                for (id, node) in values {
                    scene.set_visible(id, node.visible);
                    scene.set_opacity(id, node.opacity);
                    scene.set_transform(id, node.transform);
                }
            }
            moved = true;
            others = true;
        }
        self.others_moving = others;

        if moved {
            self.dirty = true;
        }
        moved
    }

    /// The film to keep on a beat (`crate::pace`): its speed and how long a
    /// picture of it lasts, when one plays on this slide and nothing else on
    /// it moved in the last tick.
    #[must_use]
    pub fn film_to_pace(&self) -> Option<crate::pace::Film> {
        if self.others_moving {
            return None;
        }
        self.videos_here()
            .find(|film| film.is_playing() && !film.is_finished())
            .map(|film| crate::pace::Film { rate: film.rate(), interval: film.frame_interval() })
    }

    /// Tells the films on this slide the beat they are on, `step` of the
    /// clock at a time, or that they are on none (`Player::keep_to`).
    pub fn keep_films_to(&mut self, step: Option<Duration>) {
        for film in self.videos_on_this_slide() {
            film.keep_to(step.filter(|_| film.is_playing()));
        }
    }

    /// Opens every video the deck placed and shows its first frame.
    ///
    /// A texture that has nothing in it draws nothing, so the first frame goes
    /// in now rather than when the video is first advanced — otherwise a video
    /// that does not autoplay would be an empty rectangle until somebody
    /// pressed play.
    fn open_videos(&mut self) {
        let slots = self.deck.videos.clone();
        for slot in slots {
            let path = self.deck.root.join(&slot.path);
            // A directory is a sequence of numbered frames, read by this
            // project's own image decoders; a file is a compressed video, read
            // by the operating system's (ADR-0009). Nothing after this line
            // knows which it was.
            //
            // A late frame is dropped in a room and waited for everywhere
            // else, whichever it is: see `Session::for_presenting`.
            let presenting = self.presenting;
            let opened: Result<Box<dyn Decoder + Send>, stage_video::Error> = if path.is_file() {
                crate::movie::open(&path).map(|video| -> Box<dyn Decoder + Send> {
                    Box::new(if presenting { video.hold_when_behind() } else { video })
                })
            } else {
                Frames::open(&path, slot.fps).map(|video| -> Box<dyn Decoder + Send> {
                    Box::new(if presenting { video.hold_when_behind() } else { video })
                })
            };
            let decoder = match opened {
                Ok(decoder) => decoder,
                Err(e) => {
                    // §34. A video that cannot be opened leaves an empty
                    // rectangle and a diagnostic, never a presentation that
                    // will not start.
                    self.notes.push(format!("`{}`: {e}", slot.path));
                    continue;
                }
            };
            let playback =
                Playback { autoplay: slot.playback.autoplay, looping: slot.playback.looping };
            let mut player = Player::new(decoder, playback).at_speed(slot.playback.speed);
            if let Some(frame) = player.current() {
                let _ = self.deck.textures.insert_shared_rgba8(
                    slot.resource,
                    frame.width,
                    frame.height,
                    &frame.rgba,
                    frame.opaque,
                );
            }
            self.videos.push((slot.slide, slot.resource, player));
        }
    }

    /// How many figure decodes this session has given up on.
    ///
    /// Both pools: the deck's background loader, which reads figures for slides
    /// ahead of the one showing, and this session's sharpener, which reads one
    /// region of a figure again when the camera goes close (ADR-0014). Zero on
    /// every healthy run; nonzero is a fault here rather than in a deck, and the
    /// symptom -- a figure that never arrives -- is indistinguishable from one
    /// still on its way, which is why it belongs on the `D` overlay.
    #[must_use]
    pub fn lost_figures(&self) -> usize {
        self.deck.lost_figures() + self.sharpener.lost()
    }

    /// How many videos this deck has.
    pub fn videos(&self) -> usize {
        self.videos.len()
    }

    /// Whether a late video frame is dropped rather than waited for.
    ///
    /// True only for [`Session::for_presenting`]. Asked by a test, because the
    /// difference is otherwise invisible until a worker thread happens to be
    /// late -- which is exactly the thing a test cannot arrange.
    #[must_use]
    pub fn drops_late_video_frames(&self) -> bool {
        self.presenting
    }

    /// Advances every video on the current slide, returning whether any changed.
    ///
    /// Only the slide being shown: a deck with a video on every slide would
    /// otherwise decode all of them for the length of the talk, for nobody.
    pub fn advance_videos(&mut self, delta: Duration) -> bool {
        let slide = self.slide;
        let mut changed = false;
        let mut failed: Vec<String> = Vec::new();
        for (on, resource, player) in &mut self.videos {
            if *on != slide {
                continue;
            }
            if let Some(frame) = player.advance(delta) {
                // Over the decoder's own buffer when the picture is opaque, as
                // a film's are: a copy of a 4K picture was 18 to 52 ms of this
                // thread, which is more than a picture of the film lasts.
                let _ = self.deck.textures.insert_shared_rgba8(
                    *resource,
                    frame.width,
                    frame.height,
                    &frame.rgba,
                    frame.opaque,
                );
                changed = true;
            }
            // A frame that could not be decoded at all (§34). `advance`
            // answering `None` means "nothing new" far more often than it means
            // "something is wrong", so the decoder keeps the failure and this is
            // what asks -- otherwise one corrupt file in a five-hundred-frame
            // sequence is a video that stutters in silence.
            //
            // Sticky, so it would arrive sixty times a second: said once per
            // distinct sentence, which is per file and per kind of fault.
            if let Some(failure) = player.failure() {
                failed.push(failure.to_string());
            }
        }
        for failure in failed {
            // Against a set this session keeps rather than against `notes`,
            // which the frame loop empties every frame: a sticky failure checked
            // against an emptied list is printed sixty times a second.
            if self.video_faults.insert(failure.clone()) {
                self.notes.push(failure);
            }
        }
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Carries out what a state's step tells the videos on this slide (§26).
    ///
    /// The authored half of the keys: `play("film")` is `v` said by the deck,
    /// about one video rather than all of them. Speed first, then where, then
    /// whether it runs -- so "go to 1.4 s and play" starts from 1.4, and a
    /// finished video told to play starts over only if it was not also told
    /// where to go.
    ///
    /// By name, resolved now rather than when the deck was compiled: a tag
    /// goes round whatever the author put it round, so the video may be the
    /// named node or anywhere under it, and a live region laid out again has
    /// new nodes under the same name (§17).
    fn cue_videos(&mut self, cues: &[(stage_core::Name, stage_doc::Cue)]) {
        if cues.is_empty() {
            return;
        }
        let slide = self.slide;
        let Some(scene) = self.deck.slide(slide) else { return };
        // Which textures each cue is about. A player is known by the texture
        // it fills, which is what the slot layout left says about a node.
        let mut wanted: Vec<(stage_core::ResourceId, stage_doc::Cue)> = Vec::new();
        for (name, cue) in cues {
            let Some(id) = scene.find(name) else { continue };
            let under = crate::state::videos_under(scene, id);
            for slot in &self.deck.videos {
                if slot.slide == slide && under.contains(&slot.node) {
                    wanted.push((slot.resource, *cue));
                }
            }
        }
        for (resource, cue) in wanted {
            for (on, held, player) in &mut self.videos {
                if *on != slide || *held != resource {
                    continue;
                }
                if let Some(speed) = cue.speed {
                    player.set_rate(speed);
                }
                if let Some(at) = cue.at {
                    player.seek(Duration::try_from_secs_f64(at).unwrap_or(Duration::MAX));
                }
                match cue.playing {
                    Some(true) => player.play(),
                    Some(false) => player.pause(),
                    None => {}
                }
            }
        }
        // The picture a cue moved to is put in its texture now, so that a
        // state rendered to a page or a PNG without a tick in between shows
        // the frame the step asked for rather than the one before it.
        self.advance_videos(Duration::ZERO);
    }

    /// Plays, pauses, or rewinds every video on the current slide (§26).
    ///
    /// The whole slide rather than one video, because a key press cannot carry
    /// a name and a slide with two videos wants them together. A deck that
    /// needs finer control than that is asking for something §26 does not.
    pub fn videos_on_this_slide(&mut self) -> impl Iterator<Item = &mut Player> {
        let slide = self.slide;
        self.videos.iter_mut().filter(move |(on, _, _)| *on == slide).map(|(_, _, p)| p)
    }

    /// The videos on the current slide, to be asked about rather than driven:
    /// where each is, how fast, whether it is running.
    pub fn videos_here(&self) -> impl Iterator<Item = &Player> {
        let slide = self.slide;
        self.videos.iter().filter(move |(on, _, _)| *on == slide).map(|(_, _, p)| p)
    }

    /// Starts an external program and offers it this deck's live regions (§23).
    ///
    /// The inventory goes over immediately, so a client can check the protocol
    /// version and fail loudly on a name the deck does not have — rather than
    /// sending values into nothing for the length of a talk.
    pub fn attach(&mut self, program: Program) {
        // Under a process group, so that stopping the program stops whatever it
        // started: `py solver.py` is a launcher and a real interpreter, and the
        // interpreter holds this loop's pipes. A machine that will not give a
        // group is a limitation to report, not a reason to refuse the program.
        let mut child = match crate::supervise::group() {
            Ok(group) => Child::start_under(program, group),
            Err(why) => {
                self.notes.push(why);
                Child::start(program)
            }
        };
        if let Some(why) = child.supervision() {
            self.notes.push(why.to_string());
        }
        if let stage_live::Status::Stopped { reason } = child.status() {
            self.notes.push(reason.clone());
        }
        // `greet` rather than `send`, so a restarted child is told the same
        // thing: a replacement process is blocked in its opening read and
        // nothing the first one heard reaches it.
        child.greet(Message::Hello {
            version: stage_live::VERSION,
            targets: self.deck.live_targets(),
        });
        self.programs.push(child);
        self.spoken.push(std::collections::VecDeque::new());
    }

    /// Tells the programs that asked where the pointer is on a plane, when that
    /// has changed since they were last told ([`Message::Pointer`]).
    ///
    /// Asked once a frame, from [`Self::poll_programs`], rather than on each
    /// movement of the mouse: the answer also changes when the camera moves under
    /// a still pointer, or the slide changes, or a pane is zoomed, and one place
    /// that asks the scene covers all of them. The question is the inspector's
    /// (`plane_under`): the topmost figure under the pointer that declared a
    /// plane, and where on it.
    fn tell_where_pointing(&mut self) {
        if !self.programs.iter().any(|child| child.program().follows_pointer) {
            return;
        }
        let world = self.pointer.map(|at| self.camera.world_at(at, self.viewport));
        let scene = self.deck.slide(self.slide);
        let here = match (&self.grab, world, scene) {
            // held: on the claimed plane wherever the hand goes (an extent calibrates, it does not bound)
            (Some(plane), Some(world), Some(scene)) => plane_point(scene, world, plane)
                .map_or((String::new(), None, false), |at| {
                    (plane.clone(), Some([at.x, at.y]), true)
                }),
            _ => (!self.pointer_away)
                .then_some(world)
                .flatten()
                .zip(scene)
                .and_then(|(world, scene)| plane_under(scene, world))
                .map_or((String::new(), None, false), |(plane, at)| {
                    (plane, Some([at.x, at.y]), false)
                }),
        };
        if self.pointer_told.as_ref() == Some(&here) {
            return;
        }
        let message = Message::Pointer { plane: here.0.clone(), at: here.1, held: here.2 };
        for child in self.programs.iter_mut().filter(|child| child.program().follows_pointer) {
            child.send(&message);
        }
        self.pointer_told = Some(here);
    }

    /// Shift-wheel notches that no blend took, over a figure on a plane whose
    /// wheel a program claimed (`Program::wheels`): told to the programs that
    /// claimed it, with where the pointer is on the plane. Nothing otherwise.
    fn wheel_claimed(&mut self, notches: f64, at: Point) {
        let world = self.camera.world_at(at, self.viewport);
        let Some((plane, place)) =
            self.deck.slide(self.slide).and_then(|scene| plane_under(scene, world))
        else {
            return;
        };
        let message = Message::Wheel { plane: plane.clone(), at: [place.x, place.y], notches };
        for child in
            self.programs.iter_mut().filter(|child| child.program().wheels.contains(&plane))
        {
            child.send(&message);
        }
    }

    /// A click on a figure whose plane a program claimed (`Program::grabs`): the
    /// programs that follow the pointer are told the place with `held` set at
    /// once, and since `pointer_told` then says held, the next frame tells them
    /// the hand has let go -- a press and a release, as a drag's would be. False
    /// (and nobody told) for a click anywhere else.
    fn click_claimed(&mut self, at: Point) -> bool {
        let Some(plane) = self.claimed_plane_at(at) else { return false };
        let world = self.camera.world_at(at, self.viewport);
        let Some(place) =
            self.deck.slide(self.slide).and_then(|scene| plane_point(scene, world, &plane))
        else {
            return false;
        };
        let message =
            Message::Pointer { plane: plane.clone(), at: Some([place.x, place.y]), held: true };
        for child in self.programs.iter_mut().filter(|child| child.program().follows_pointer) {
            child.send(&message);
        }
        self.pointer_told = Some((plane, Some([place.x, place.y]), true));
        true
    }

    /// The plane under a viewport point whose drags a program has claimed.
    fn claimed_plane_at(&self, at: Point) -> Option<String> {
        let world = self.camera.world_at(at, self.viewport);
        let (plane, _) = plane_under(self.deck.slide(self.slide)?, world)?;
        self.programs.iter().any(|child| child.program().grabs.contains(&plane)).then_some(plane)
    }

    /// How many external programs are attached.
    pub fn programs(&self) -> usize {
        self.programs.len()
    }

    /// Those programs, for a diagnostic to read (§23, §58).
    ///
    /// Nothing here can start or stop one: the overlay reads and never writes.
    pub fn children(&self) -> &[Child] {
        &self.programs
    }

    /// Takes what the external programs have said since the last call.
    ///
    /// Reported rather than printed, like every other thing this module has to
    /// tell its caller.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// Reads whatever the external programs have sent and applies it.
    ///
    /// Never blocks and never waits for a slow one. Returns whether anything
    /// changed, so the loop knows to redraw.
    ///
    /// An update to a region on *another* slide still applies: a solver does
    /// not know which slide is showing, and a value that arrived while the
    /// presenter was elsewhere should be there when they arrive.
    ///
    /// Only the **last** value for each target is applied, though. See
    /// [`superseded`] for why a frame's worth of backlog is not a frame's worth
    /// of work.
    pub fn poll_programs(&mut self) -> bool {
        if self.programs.is_empty() {
            return false;
        }
        self.tell_where_pointing();

        // Which program said each thing, so the overlay can put a program's own
        // words under its own line (§58).
        let mut reports: Vec<(usize, Report)> = Vec::new();
        for (index, program) in self.programs.iter_mut().enumerate() {
            reports.extend(program.poll().into_iter().map(|report| (index, report)));
        }
        // Only the newest value per target is applied. `Child::poll` already
        // does this within one program; this catches two programs writing the
        // same region in one tick, which nothing below here can see.
        let targets: Vec<Option<&str>> = reports.iter().map(|(_, r)| target_of(r)).collect();
        let stale = superseded(&targets);

        let mut changed = false;
        let mut said: Vec<(usize, String)> = Vec::new();
        let mut failures: Vec<String> = Vec::new();
        for (n, (from, report)) in reports.into_iter().enumerate() {
            if stale[n] {
                continue;
            }
            match report {
                Report::Message(Message::Update { target, value }) => {
                    let advice = self.advice_on(&target, &value);
                    match self.send_live(&target, value) {
                        Ok(did) => {
                            changed |= did;
                            if let Some(advice) = advice {
                                self.advised.insert(target);
                                said.push((from, advice));
                            }
                        }
                        Err(problem) => said.push((from, problem)),
                    }
                }
                Report::Message(Message::Log(text)) => said.push((from, text)),
                Report::Message(Message::Failed(text)) => {
                    // On the slide as well as in the notes and the overlay. A
                    // program saying it has failed is the one thing here a
                    // presenter has to know *now*, and the terminal is behind
                    // the window.
                    failures.push(text.clone());
                    said.push((from, format!("the external program reports: {text}")));
                }
                Report::Stderr(line) => said.push((from, line)),
                Report::Malformed(error) => {
                    said.push((from, format!("a malformed message was skipped: {error}")));
                }
                Report::Exited { status, .. } => {
                    if let stage_live::Status::Stopped { reason } = status {
                        said.push((from, format!("the external program stopped: {reason}")));
                    }
                }
                // Anything a client sends that only the runtime sends.
                Report::Message(_) => {}
            }
        }
        for (from, text) in said {
            self.say(from, text);
        }
        for text in failures {
            self.announce(format!("the external program reports: {text}"));
        }
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Puts a new value into a live region, and keeps the state showing true.
    ///
    /// [`Compiled::set_live`] with the half it cannot do. Text and numbers lay
    /// the region out again, which replaces every node under it -- and a node
    /// that has just been built is as layout makes one: shown, opaque, where
    /// it was put. If a step is holding something inside the region hidden
    /// until it is revealed, the first value a solver sent revealed it, and it
    /// stayed revealed until some later state happened to write it again. A
    /// dim came back at full strength the same way.
    ///
    /// So what the state showing says about each rebuilt node is written
    /// again, at once. What a program sends is what this is for; anything that
    /// went to the deck directly is caught up with on the next
    /// [`Session::tick`].
    pub fn update_live(&mut self, target: &str, value: &stage_live::Value) -> Result<bool, String> {
        let changed = self.deck.set_live(target, value);
        self.settle_rebuilt();
        self.settle_plots();
        changed
    }

    /// What to tell whoever wrote a program about the size of the pictures it
    /// sends. Once for each region: a solver sends the same size every time.
    fn advice_on(&self, target: &str, value: &stage_live::Value) -> Option<String> {
        let stage_live::Value::Image { width, height, .. } = value else { return None };
        if self.advised.contains(target) {
            return None;
        }
        let advice = self.deck.size_advice((*width, *height))?;
        Some(format!("the picture for \"{target}\" {advice}"))
    }

    /// [`Session::update_live`] for what a program sent while a talk is going
    /// on: a large picture is made ready on another thread and lands on a later
    /// frame ([`Compiled::send_live`]).
    fn send_live(&mut self, target: &str, value: stage_live::Value) -> Result<bool, String> {
        let changed = self.deck.send_live(target, value);
        self.settle_rebuilt();
        self.settle_plots();
        changed
    }

    /// Writes the state showing onto every node a relayout has just rebuilt.
    ///
    /// Only this slide's. A node rebuilt on another slide is put right by
    /// arriving there, which writes the whole of the state arrived at. And
    /// without easing: the node being replaced was already as the state
    /// wanted it, so there is nothing to move from -- a fade here would be a
    /// hidden label flashing up and dying away on every value.
    fn settle_rebuilt(&mut self) {
        let rebuilt = self.deck.take_rebuilt();
        if rebuilt.is_empty() {
            return;
        }
        let Some(state) = self.deck.states(self.slide).get(self.state) else { return };
        let wanted: Vec<(stage_core::NodeId, NodeState)> = rebuilt
            .iter()
            .filter(|(slide, _)| *slide == self.slide)
            .filter_map(|(_, id)| state.nodes.iter().find(|(node, _)| node == id).copied())
            .collect();
        let Some(scene) = self.deck.slides.get_mut(self.slide) else { return };
        for (id, value) in wanted {
            scene.set_visible(id, value.visible);
            scene.set_opacity(id, value.opacity);
            scene.set_transform(id, value.transform);
            self.dirty = true;
        }
    }

    /// Records something a program said: for the caller, and for the overlay.
    ///
    /// Both, because they answer different questions at different times.
    /// `notes` is *taken* by the frame loop and printed, which during a talk
    /// goes to a terminal behind the window; the ring is what is still there
    /// when somebody presses `D` to ask why the curve stopped moving.
    fn say(&mut self, program: usize, text: String) {
        self.notes.push(text.clone());
        let Some(ring) = self.spoken.get_mut(program) else { return };
        while ring.len() >= SPOKEN_KEPT {
            ring.pop_front();
        }
        ring.push_back(text);
    }

    /// The last few things one attached program said, oldest first.
    ///
    /// Indexed like [`Session::children`]. Empty for a program that has said
    /// nothing, and for an index that names none.
    #[must_use]
    pub fn said_by(&self, program: usize) -> Vec<&str> {
        self.spoken
            .get(program)
            .map_or_else(Vec::new, |ring| ring.iter().map(String::as_str).collect())
    }

    /// Asks every external program to stop, and waits briefly: once for all
    /// of them, not once each.
    pub fn detach(&mut self, grace: Duration) {
        Child::shutdown_all(&mut self.programs, grace);
        self.programs.clear();
        // In step with `programs`, always: `said_by` indexes one by the other.
        self.spoken.clear();
    }

    /// Whether anything is mid-move: the camera, any object property, or a
    /// video that is playing.
    pub fn is_animating(&self) -> bool {
        self.moving.is_some()
            || self.motion.is_running()
            || self.videos.iter().any(|(on, _, p)| *on == self.slide && p.is_playing())
    }

    /// Whether the camera specifically is mid-move.
    ///
    /// Separate from [`Session::is_animating`] because the two answer different
    /// questions: one asks whether to keep drawing, the other whether a camera
    /// action would be interrupting something.
    pub fn is_camera_moving(&self) -> bool {
        self.moving.is_some()
    }

    /// Whether the *change into this state* is still happening.
    ///
    /// The third question, alongside [`Session::is_animating`] and
    /// [`Session::is_camera_moving`]: not "is anything moving" and not "is the
    /// camera moving", but "has the deck finished arriving where the last key
    /// press sent it". A playing video is excluded, because a looping one never
    /// finishes and would answer this forever.
    ///
    /// A recording needs exactly this to know when to stop drawing the
    /// transition and start holding on the state (§59). Asking `is_animating`
    /// instead made a slide with a video record twenty seconds of transition.
    pub fn is_transitioning(&self) -> bool {
        // A plot a step has sent somewhere is part of arriving at the state:
        // a recording that stopped drawing before it got there would hold on a
        // plot half way to where the deck said to look.
        self.moving.is_some() || self.motion.is_running() || !self.plots.is_still()
    }

    /// The objects whose animation ended on the last tick (§51).
    ///
    /// Reported rather than called back: a closure held here would have to
    /// capture the session to be useful, and a runtime that calls into its own
    /// caller mid-frame is a re-entrancy problem nobody needs.
    pub fn just_finished(&self) -> &[stage_core::NodeId] {
        self.motion.just_finished()
    }

    /// Marks the next frame as needing a redraw.
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    /// Records that a frame has been drawn.
    pub fn drawn(&mut self) {
        self.dirty = false;
        self.pointer_moved = false;
    }

    /// Tells the session how large the viewport is, in page units.
    ///
    /// The viewport is the *page*, not the window: a window of any size shows
    /// the same logical page, which is what §4.1 requires. Resizing therefore
    /// changes the device scale and not this.
    pub fn set_viewport(&mut self, viewport: Size) {
        if viewport != self.viewport {
            self.viewport = viewport;
            self.home = Camera::framing(viewport);
            self.spotlight.fit_page(viewport);
            self.dirty = true;
        }
    }

    /// Whether a detail window is still being decoded for this session.
    ///
    /// What a recording waits on (§59): `sharpen` reports what *arrived*, and
    /// a frame drawn while a window is in flight is a frame that will differ
    /// from the next run's. This is the other half of the answer.
    #[must_use]
    pub fn sharpening(&self) -> bool {
        !self.in_flight.is_empty()
    }

    /// Sharpens whatever the camera is looking closely at (ADR-0014).
    ///
    /// Called once a frame with the scale the window is actually drawing at,
    /// because that is the only place the number exists: the session knows the
    /// page and the camera, the window knows how many physical pixels the page
    /// is being drawn across, and the question "is this figure soft?" needs
    /// both.
    ///
    /// Two halves. Windows that have finished decoding are taken and put on
    /// their figures, which makes the frame dirty because the picture has
    /// genuinely improved. Then whatever is still soft is asked for — one
    /// figure at a time, never blocking, and never the same one twice while its
    /// window is in flight.
    ///
    /// Returns whether anything arrived, which is the caller's cue to redraw.
    pub fn sharpen(&mut self, device_scale: f64) -> bool {
        // Figures still arriving from the deck's own background load. A slide
        // reached before its figure has decoded draws without it and redraws
        // when it lands, which is the only behaviour that never stalls.
        let (landed, problems) = self.deck.pump();
        let mut arrived = landed > 0;
        for problem in problems {
            self.notes.push(problem);
            arrived = true;
        }
        for loaded in self.sharpener.drain() {
            self.in_flight.remove(&loaded.id);
            // The pixels the window was cut from, kept so the next window over
            // this figure is a crop. Only worth holding if it is not enormous:
            // above the limit the re-decode is cheaper than the resident cost.
            if let Some(source) = loaded.source.clone()
                && source.pixels.len() <= MOST_EXAMINED_BYTES
            {
                self.examined = Some((loaded.id, source));
            }
            // Cut from a file the figure stopped showing while this was under
            // way.
            if self.deck.is_given(loaded.id) {
                continue;
            }
            if self.deck.textures.absorb(loaded).is_ok() {
                arrived = true;
            }
        }
        if arrived {
            self.dirty = true;
        }
        // Whatever is over budget and not near the presenter (ADR-0014). Done
        // after taking what arrived, so a figure is never dropped in the same
        // breath as being received.
        self.forget_distant_figures();

        let Some(scene) = self.deck.slides.get(self.slide) else { return arrived };
        let viewport = Size::new(
            Abs::pt(self.viewport.width.to_pt() * device_scale),
            Abs::pt(self.viewport.height.to_pt() * device_scale),
        );
        let view = self.view(device_scale);
        let close = crate::detail::magnified(scene, view, viewport, &self.deck.textures);
        let requests = crate::detail::wanted(scene, view, viewport, &self.deck.textures);

        // A figure the camera has pulled back from does not need its window,
        // and the pixels it was cut from are dead weight. Released here rather
        // than when a request stops arriving: a figure that has just been
        // sharpened *stops* wanting anything, and dropping on that would throw
        // the work away in the frame that received it.
        if self.examined.as_ref().is_some_and(|(id, _)| !close.contains(id)) {
            self.examined = None;
        }
        let stale: Vec<_> = self
            .deck
            .textures
            .iter_ids()
            .filter(|id| !close.contains(id))
            .filter(|id| self.deck.textures.get(*id).is_some_and(|t| t.detail_region().is_some()))
            .collect();
        for id in stale {
            if let Some(texture) = self.deck.textures.get_mut(id) {
                texture.clear_detail();
            }
            arrived = true;
        }

        // One at a time. A second decoder thread working on the figure behind
        // the one being looked at is work that will usually be thrown away.
        // And never one a program feeds: the file it would be cut from is the
        // placeholder, and all there is of what it shows is already here.
        let request = requests.iter().find(|request| !self.deck.is_given(request.resource));
        let Some(request) = request.copied() else { return arrived };
        if !self.in_flight.is_empty() {
            return arrived;
        }
        if let Some(path) = self.deck.asset_path(request.resource) {
            let held = self
                .examined
                .as_ref()
                .filter(|(id, _)| *id == request.resource)
                .map(|(_, image)| std::sync::Arc::clone(image));
            // A different figure is being looked at now; the old one's pixels
            // are dead weight.
            if held.is_none() {
                self.examined = None;
            }
            self.in_flight.insert(request.resource);
            self.sharpener.request_detail(
                request.resource,
                path,
                request.region,
                request.across,
                held,
            );
        }
        arrived
    }

    /// Drops decoded figures that are over budget and far from the presenter
    /// (ADR-0014).
    ///
    /// Its own method because `sharpen` is not the only thing that needs it and
    /// was the only thing doing it. Walking a deck without a window --
    /// `<deck> render`, which ticks and advances through every state -- never
    /// called `sharpen`, so nothing was ever dropped: the radiometric deck
    /// peaked at **2088 MB** against a budget of 1024, which is twice over on
    /// exactly the machine the budget exists for.
    ///
    /// A figure dropped is read again if it is wanted again, on a worker
    /// thread, so the cost of calling this is softness for a moment and never
    /// a stall.
    pub fn forget_distant_figures(&mut self) {
        let last = self.deck.len().saturating_sub(1);
        let near = [self.slide.saturating_sub(1), self.slide, (self.slide + 1).min(last)];
        self.deck.evict(&near);
    }

    /// Puts the camera exactly where it is asked, without a move.
    ///
    /// For resuming a run rather than for presenting: `FocusOn` and the keys
    /// ease, because a camera that jumps during a talk is disorienting, and a
    /// camera that eases into place while a window is *opening* is a wobble
    /// nobody asked for.
    pub fn look_at(&mut self, camera: Camera) {
        self.camera = camera;
        self.moving = None;
        self.zoom_goal = None;
        self.dirty = true;
    }

    /// Opens on a given slide and step, both counted from zero.
    ///
    /// Clamped: a deck that lost a slide since the last build lands the
    /// presenter on its last one rather than refusing to open. Used by
    /// `present --at`, which is the half of §58's source reload that a deck
    /// being a program leaves to be done — the rebuild is `rustc`'s.
    pub fn open_at(&mut self, slide: usize, step: usize) {
        let last = self.deck.len().saturating_sub(1);
        self.go_to(slide.min(last), Edge::First);
        let steps = self.states().saturating_sub(1);
        // Arrived at rather than entered, so that a film is where the steps
        // before this one would have left it: a rebuild that comes back to
        // "the label, over the frame the film was stopped on" has to come back
        // to that frame.
        self.arrive_at(step.min(steps));
    }

    /// Where the presentation is, as a slide and a step counted from one.
    ///
    /// What `present` prints when it closes, so the next run can be told where
    /// to pick up.
    pub fn position(&self) -> (usize, usize) {
        (self.slide + 1, self.state + 1)
    }

    /// Every developer overlay that is showing.
    ///
    /// What a rebuild puts back. The individual questions below are what the
    /// frame loop asks; this is what the *reload* asks, and it exists so that
    /// adding an overlay cannot quietly leave it out of the answer.
    pub fn overlays(&self) -> Overlays {
        Overlays {
            bounds: self.bounds,
            grid: self.grid,
            debug: self.debug,
            keys: self.help,
            inspect: self.inspecting,
            arrange: self.arranging,
        }
    }

    /// Switches overlays on to match `wanted`, as if the keys had been pressed.
    ///
    /// Through [`Session::act`] rather than by assignment, so that whatever a
    /// key does besides setting a flag still happens — `B` on a deck that names
    /// nothing says so, and a restored `B` should say so too.
    ///
    /// Only ever switches *on*. A fresh session has every overlay off, and this
    /// runs once before the first frame; making it able to switch things off
    /// would be a second way to write state that nothing needs.
    pub fn show(&mut self, wanted: &Overlays) {
        // The grid is three states on one key, so the key is pressed until it
        // shows what was wanted -- twice at most, and never round to off.
        for _ in 0..2 {
            if self.grid == wanted.grid {
                break;
            }
            self.act(&Action::ToggleGrid);
        }
        for (on, action) in [
            (wanted.bounds, Action::ToggleBounds),
            (wanted.debug, Action::ToggleDebug),
            (wanted.keys, Action::ToggleHelp),
            (wanted.inspect, Action::Inspect),
            (wanted.arrange, Action::ToggleArrange),
        ] {
            if on {
                self.act(&action);
            }
        }
    }

    /// Whether the developer overlay is showing (§58).
    pub fn debugging(&self) -> bool {
        self.debug
    }

    /// Whether anything is being outlined: the named objects (§41), or what a
    /// hand has chosen and is about to choose while arranging (§58b).
    pub fn outlining(&self) -> bool {
        self.bounds || self.arranging
    }

    /// Whether the list of keys is showing.
    pub fn helping(&self) -> bool {
        self.help
    }

    /// Whether any of the inch grid is showing: its lines, or the page's edge
    /// alone.
    pub fn gridded(&self) -> bool {
        self.grid != Grid::Off
    }

    /// How much of the inch grid is showing.
    pub fn grid(&self) -> Grid {
        self.grid
    }

    /// The grid's spacing when its lines are showing, for snapping to.
    ///
    /// `None` when they are not -- the page's edge alone included: snapping to
    /// a line nobody can see would be a gesture stopping for no visible reason,
    /// which is what showing the guides was meant to end.
    fn grid_lines(&self) -> Option<f64> {
        (self.grid == Grid::Ruled).then(|| self.grid_step())
    }

    /// How far apart the grid's lines are, in inches, at the current zoom.
    ///
    /// A fixed inch is right at rest and wrong once the camera moves in: at six
    /// times, an inch is most of the screen and the grid stops answering "where
    /// is this edge" at the precision the zoom was for.
    ///
    /// So the finest subdivision whose lines stay far enough apart *on screen*
    /// to read as a grid rather than as hatching. Halves and quarters only —
    /// thirds of an inch are not a unit anybody writes.
    pub fn grid_step(&self) -> f64 {
        line_step(self.camera.zoom)
    }

    /// A scene drawing the page's coordinate system, an inch at a time.
    ///
    /// §4.2 makes absolute placement primary, and every offset in a deck is
    /// inches from an anchor. This is that system drawn: "about a third of the
    /// way across" becomes "six inches" without measuring anything.
    ///
    /// In **world** space, so the camera carries it — zoomed into a figure, the
    /// grid is what says where on the page you are, which is otherwise the
    /// first thing lost.
    ///
    /// Drawn *over* the slide rather than under it. Under is truer to what a
    /// grid is and much less use: content is mostly opaque, so a grid behind it
    /// would appear only in the gaps, and the gaps are not where the question
    /// is. Faint enough that it reads as ruled paper rather than as ink.
    ///
    /// `None` while the grid is off, and the page's edge without the lines
    /// under [`Grid::Edge`].
    pub fn grid_scene(&self) -> Option<stage_scene::Scene> {
        if self.grid == Grid::Off {
            return None;
        }
        let (width, height) = (self.deck.page.width, self.deck.page.height);

        // The numbers are *not* here. They are pinned to the visible edge
        // rather than to the page's, which makes them depend on the camera in a
        // way the lines do not — so they are their own scene, drawn with their
        // own transform (`grid_numbers_through`).
        let mut scene = stage_scene::Scene::new();
        let root = scene.add_group(None);
        // Two weights, and the distinction *means* something: heavy on the
        // whole inches, which is the unit a deck is written in, and fine on
        // whatever subdivision the zoom has room for. An earlier version made
        // every fourth line heavy, which was arbitrary -- it looked like a grid
        // and said nothing.
        let step = self.grid_step();
        let mut fine = stage_core::Path::builder();
        let mut heavy = stage_core::Path::builder();
        let mut rule = |whole: bool, from: Point, to: Point| {
            let into = if whole { &mut heavy } else { &mut fine };
            into.move_to(from);
            into.line_to(to);
        };
        let ruled = self.grid == Grid::Ruled;
        let mut at = step;
        while ruled && at < width.to_inches() - 1e-9 {
            let x = Abs::inches(at);
            rule(is_whole(at), Point::new(x, Abs::ZERO), Point::new(x, height));
            at += step;
        }
        let mut at = step;
        while ruled && at < height.to_inches() - 1e-9 {
            let y = Abs::inches(at);
            rule(is_whole(at), Point::new(Abs::ZERO, y), Point::new(width, y));
            at += step;
        }
        for (path, weight, ink) in [(fine.finish(), 0.5, GRID), (heavy.finish(), 0.9, GRID_INK)] {
            if path.is_empty() {
                continue;
            }
            scene.add_shape(
                Some(root),
                stage_scene::Shape::stroked(
                    path,
                    stage_core::stroke::Stroke::new(Abs::pt(weight)),
                    stage_core::paint::Paint::solid(ink),
                ),
            );
        }
        // And the page itself, which is the one edge that is not a grid line
        // and is the thing you most want to see when zoomed in past it.
        scene.add_shape(
            Some(root),
            stage_scene::Shape::stroked(
                stage_core::Path::rect(stage_core::Rect::from_corners(
                    Point::new(Abs::ZERO, Abs::ZERO),
                    Point::new(width, height),
                )),
                stage_core::stroke::Stroke::new(Abs::pt(1.2)),
                stage_core::paint::Paint::solid(GRID_INK),
            ),
        );
        Some(scene)
    }

    /// The grid's numbers, laid out where they can be read.
    ///
    /// Its own scene, and in **viewport** points rather than world points,
    /// which is the whole difference between this and the lines it belongs to.
    /// Both facts follow from one requirement: *zoom into a figure and the
    /// increments are still on screen*.
    ///
    /// - **Pinned to the visible edge.** A number sits at the page's top or
    ///   left edge while that edge is on screen, and at the screen's edge once
    ///   the camera has gone past it. So zooming into the middle of a slide
    ///   keeps the scale, which is exactly when "where on the page am I?" is
    ///   hardest to answer. Off the page altogether and there is nothing to
    ///   measure, so nothing is drawn.
    /// - **The same size at any zoom.** In world space an 11pt number becomes
    ///   66pt at six times, which is a label the size of the thing it labels.
    ///   Laid out in viewport points it reads the same however far in the
    ///   camera has gone.
    ///
    /// `camera` is the one the picture is being drawn through, and is a
    /// parameter rather than `self.camera` because not every picture uses that
    /// one: a still ignores the camera when it draws the slide (§59), so it
    /// passes the home camera and gets numbers on the page's own edges. Passing
    /// the wrong one would pin the numbers to an edge the picture does not
    /// have.
    ///
    /// # The cost this was once refused over
    ///
    /// This used to be part of `grid_scene`, at the page's edges, with a
    /// comment saying that following the camera would mean a layout pass per
    /// frame of a zoom (§68). The comment was right about the cost and wrong
    /// about it mattering. What is laid out is at most a dozen short numbers,
    /// and `Cached` keyed on the camera means it happens only on frames where
    /// the camera actually moved — which are frames already doing far more
    /// work. `crates/stage/tests/grid_numbers.rs` measures it.
    ///
    /// Rotation is not handled, in the same way and for the same reason
    /// `Camera::visible` does not: an edge of the screen is not a straight line
    /// in world space once the camera is turned, and nothing turns it.
    pub fn grid_numbers_through(&self, camera: &Camera) -> Option<stage_scene::Scene> {
        let whole = Rect::from_corners(
            Point::new(Abs::ZERO, Abs::ZERO),
            Point::new(self.viewport.width, self.viewport.height),
        );
        self.grid_numbers_within(camera, whole)
    }

    /// The grid's numbers, hung on the edges of what a *window* shows.
    ///
    /// `seen` is the window's rectangle in viewport points, which is the
    /// viewport itself only while the window is the page's shape and the slide
    /// is fitted by width. Fitted by height in a wide window the slide is
    /// centred with a bar either side, and "the screen's edge" was still being
    /// taken as the *viewport's*: pan the slide off to the left and its numbers
    /// stopped at the edge of where the slide would have been, an inch into the
    /// window with nothing beside them. Reported in those words.
    ///
    /// The scene comes back laid out from `seen`'s own corner, so it is drawn
    /// moved by that much: a page cannot hold something at a negative place.
    pub fn grid_numbers_within(&self, camera: &Camera, seen: Rect) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        // The numbers belong to the lines: the page's edge alone is asked for
        // precisely to be rid of them.
        if self.grid != Grid::Ruled {
            return None;
        }

        let (page_width, page_height) = (self.deck.page.width, self.deck.page.height);
        let view = camera.view(self.viewport);
        let near = view.apply(Point::new(Abs::ZERO, Abs::ZERO));
        let far = view.apply(Point::new(page_width, page_height));

        // Where a row of numbers hangs: the page's edge while it is on screen,
        // the screen's edge once the camera is past it, and never beyond the
        // page's far edge -- past that there is no slide to measure.
        let hang = |page_near: Abs, page_far: Abs, from: Abs, to: Abs, room: f64| {
            let at = page_near.max(from).min(page_far);
            (at >= from && at + Abs::pt(room) <= to).then_some(at)
        };
        let row = hang(near.y, far.y, seen.min.y, seen.max.y, NUMBER_HEIGHT);
        let column = hang(near.x, far.x, seen.min.x, seen.max.x, NUMBER_WIDTH);
        if row.is_none() && column.is_none() {
            return None;
        }

        let step = label_step(camera.zoom);
        let mut labels = Content::new();
        let mut number = |at: Point, text: String| {
            labels.push(Item::Placed {
                align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
                dx: Relative::from(at.x - seen.min.x),
                dy: Relative::from(at.y - seen.min.y),
                body: Content::from(vec![Item::Styled {
                    style: TextStyle {
                        size: Some(Abs::pt(11.0)),
                        fill: Some(GRID_INK),
                        bold: false,
                        italic: false,
                        ..self.deck.page.text.clone()
                    },
                    body: Content::from(vec![Item::Text { text, style: TextStyle::default() }]),
                }]),
                origin: None,
            });
        };

        // Along the top for the vertical lines, down the left for the
        // horizontal ones: where a reader looks for an axis, and where a slide
        // is least often busy.
        let mut at = step;
        while at < page_width.to_inches() - 1e-9 {
            let on_screen = view.apply(Point::new(Abs::inches(at), Abs::ZERO)).x;
            if let Some(y) = row
                && on_screen >= seen.min.x
                && on_screen + Abs::pt(NUMBER_WIDTH) <= seen.max.x
            {
                number(Point::new(on_screen + Abs::pt(2.0), y + Abs::pt(1.0)), inch_label(at));
            }
            at += step;
        }
        let mut at = step;
        while at < page_height.to_inches() - 1e-9 {
            let on_screen = view.apply(Point::new(Abs::ZERO, Abs::inches(at))).y;
            if let Some(x) = column
                && on_screen >= seen.min.y
                && on_screen + Abs::pt(NUMBER_HEIGHT) <= seen.max.y
            {
                number(Point::new(x + Abs::pt(2.0), on_screen + Abs::pt(1.0)), inch_label(at));
            }
            at += step;
        }
        if labels.items.is_empty() {
            return None;
        }

        // A page the size of what is seen, because these are placed in
        // viewport points: laying them out against the deck's page would clip
        // whatever fell outside it.
        let page = stage_doc::Page {
            fill: None,
            margin: Abs::ZERO,
            width: seen.max.x - seen.min.x,
            height: seen.max.y - seen.min.y,
            ..self.deck.page.clone()
        };
        self.deck.with_fonts(|fonts| {
            let mut assets = stage_layout::NoAssets;
            stage_layout::render(&labels, &page, fonts, &mut assets).slides.into_iter().next()
        })?
    }

    /// The grid's numbers, through this session's own camera.
    pub fn grid_numbers(&self) -> Option<stage_scene::Scene> {
        self.grid_numbers_through(&self.camera)
    }

    /// Everything [`Session::grid_numbers`] depends on, for a cache key.
    ///
    /// Bits rather than floats so that a key is compared exactly and the answer
    /// does not depend on how a comparison of two zooms is written.
    pub fn grid_numbers_key(&self) -> [u64; 5] {
        [
            self.camera.zoom.to_bits(),
            self.camera.centre.x.to_pt().to_bits(),
            self.camera.centre.y.to_pt().to_bits(),
            self.viewport.width.to_pt().to_bits(),
            self.viewport.height.to_pt().to_bits(),
        ]
    }

    /// The camera a slide starts at: the whole page, square on.
    ///
    /// What a still is drawn through, and what `0` returns the camera to.
    pub fn home(&self) -> Camera {
        self.home
    }

    /// How long an announcement stays up.
    ///
    /// Long enough to read a line of Rust and know it is the right one; short
    /// enough that a presenter who pressed a key by accident is not stuck with
    /// it during a point they are making.
    const ANNOUNCE_SECONDS: f64 = 3.0;

    /// Tells the presenter something, briefly, on the presentation.
    ///
    /// Also pushed to the notes, so a session run without a window still
    /// reports it.
    ///
    /// Public because the frame loop has things to say that the session cannot
    /// know — that the deck has been rebuilt, for one, which is a fact about a
    /// file on disk rather than about the presentation.
    pub fn announce(&mut self, text: String) {
        self.notes.push(text.clone());
        self.announcement = Some((text, Self::ANNOUNCE_SECONDS));
        self.dirty = true;
    }

    /// What to tell the presenter right now, if anything.
    pub fn announcement(&self) -> Option<&str> {
        self.announcement.as_ref().map(|(text, _)| text.as_str())
    }

    /// Begins arranging the slide by hand, or stops (§58b).
    ///
    /// Stopping lets go of whatever is held or chosen and **leaves what was
    /// moved where it is**: looking at the result without the frame and the
    /// list over it is half of why anybody stops, and the other half is done
    /// with shift-`u`. It says how many things are still out of place, because
    /// with the frame gone nothing else on the slide does.
    fn arrange(&mut self, on: bool) {
        if self.arranging == on {
            return;
        }
        self.arranging = on;
        self.held = None;
        self.snapped.clear();
        self.selected = None;
        self.clicked = None;
        self.stacked = None;
        self.dirty = true;
        if on {
            // The frame and the list are the confirmation; nothing is said.
            return;
        }
        match self.moved.len() {
            0 => {}
            1 => self.announce("1 thing is still moved -- shift-u puts it back".to_string()),
            n => self.announce(format!("{n} things are still moved -- shift-u puts them back")),
        }
    }

    /// Whether the slide is being arranged by hand.
    #[must_use]
    pub fn arranging(&self) -> bool {
        self.arranging
    }

    /// Moves the list of changes to the side of the window the hand is not on.
    ///
    /// With some give: it changes sides when the pointer is well into the
    /// list's own side and not before, so a hand working near the middle does
    /// not have it jumping from one corner to the other and back.
    fn clear_of_the_hand(&mut self) {
        let Some(at) = self.pointer else { return };
        let across = at.x.to_pt() / self.viewport.width.to_pt().max(1.0);
        let left = match across {
            across if across > 0.6 => true,
            across if across < 0.4 => false,
            _ => self.list_left,
        };
        if left != self.list_left {
            self.list_left = left;
            if self.arranging {
                self.dirty = true;
            }
        }
    }

    /// Whether the list of changes belongs in the top-left corner rather than
    /// the top-right.
    ///
    /// On the right unless the hand is there. It is a panel of words over the
    /// slide being arranged, and the thing it was covering the first time it
    /// was looked at in a window was the figure somebody would have gone to
    /// move next. Not while the developer overlay is up: that has the top-left
    /// corner, and two things in one place is two things nobody can read.
    #[must_use]
    pub fn list_on_left(&self) -> bool {
        self.arranging && self.list_left && !self.debug
    }

    /// The placement chosen on this slide, if one is and it is still there.
    ///
    /// Still there, because a live update (§24) lays a region out again and
    /// the group that was chosen may be one of the things it replaced.
    #[must_use]
    pub fn selection(&self) -> Option<stage_core::NodeId> {
        let (slide, carrier) = self.selected?;
        (slide == self.slide
            && self.deck.slide(slide)?.get(carrier).is_some_and(|node| node.placement.is_some()))
        .then_some(carrier)
    }

    /// Chooses a placement, or nothing.
    fn select(&mut self, carrier: Option<stage_core::NodeId>) {
        let chosen = carrier.map(|carrier| (self.slide, carrier));
        if self.selected != chosen {
            self.selected = chosen;
            self.clicked = None;
            self.stacked = None;
            self.dirty = true;
        }
    }

    /// What a press at a point would take hold of.
    ///
    /// **What is selected, if the point is on it** -- whatever else is drawn
    /// over it there. That is how the thing underneath is moved: it is chosen
    /// by clicking down to it, and from then on a drag that begins inside it
    /// is a drag of it. Without this rule a figure under a caption could be
    /// selected and never moved.
    ///
    /// Otherwise the first of [`crate::arrange::stack_at`]: what is drawn on
    /// top.
    fn press_target(&self, world: Point) -> Option<stage_core::NodeId> {
        let scene = self.deck.slide(self.slide)?;
        let stack = crate::arrange::stack_at(scene, world, self.reach());
        self.selection().filter(|chosen| stack.contains(chosen)).or_else(|| stack.first().copied())
    }

    /// How near a drawn line a point has to be to be on it, on the page.
    ///
    /// A distance on the *screen*, divided by the zoom like every other reach
    /// here: zooming in to pick a hairline out from beside another should make
    /// the pick finer, not leave it as coarse as it was.
    fn reach(&self) -> Abs {
        Abs::pt(4.0 / self.camera.zoom.max(1e-6))
    }

    /// Whether a point is on one of a placement's size handles, and which.
    ///
    /// Only where the deck states that size: an object that fits its contents
    /// has no width in the source, so there is no number to choose and its
    /// edge is not a handle.
    fn handle_at(&self, carrier: stage_core::NodeId, world: Point, reach: Abs) -> Option<Doing> {
        let scene = self.deck.slide(self.slide)?;
        let bounds = scene.world_bounds(carrier);
        let stated = crate::outline::sizing_under(scene, carrier)?;
        let near = |a: Abs, b: Abs| (a - b).to_pt().abs() <= reach.to_pt();
        let within =
            |value: Abs, low: Abs, high: Abs| value >= low - reach && value <= high + reach;
        if stated.width.is_some()
            && near(bounds.max.x, world.x)
            && within(world.y, bounds.min.y, bounds.max.y)
        {
            Some(Doing::Wider)
        } else if stated.height.is_some()
            && near(bounds.max.y, world.y)
            && within(world.x, bounds.min.x, bounds.max.x)
        {
            Some(Doing::Taller)
        } else {
            None
        }
    }

    /// Takes hold of whatever placed thing is under a point.
    ///
    /// Nothing under it is not a failure and is not remarked on: the press is
    /// then the beginning of a pan, which is what a press on the background
    /// has always been.
    fn take_hold(&mut self, at: Point) {
        if !self.arranging {
            // Said rather than ignored, because this used to work: a hand that
            // remembers moving a figure with a button should be told where
            // that went.
            self.announce("nothing moves until the slide is being arranged -- ctrl-e".to_string());
            return;
        }
        let world = self.camera.world_at(at, self.viewport);
        // A little beyond the edges, so a handle can be taken from the place
        // it looks like it is.
        let reach = Abs::pt(HANDLE / self.camera.zoom.max(1e-6));

        // The handles belong to what is selected, and to nothing else: they
        // are drawn only on it, and an edge that resized whatever it happened
        // to belong to would make every press near any edge a gamble.
        let (carrier, doing) = match self
            .selection()
            .and_then(|chosen| Some((chosen, self.handle_at(chosen, world, reach)?)))
        {
            Some(handle) => handle,
            None => match self.press_target(world) {
                Some(carrier) => (carrier, Doing::Moving),
                None => return,
            },
        };
        let Some(scene) = self.deck.slide(self.slide) else { return };
        let Some(placement) = scene.get(carrier).and_then(|n| n.placement.as_ref()).map(|p| **p)
        else {
            return;
        };
        let bounds = scene.world_bounds(carrier);
        self.select(Some(carrier));
        // Where it is *now*, so the drag adds to it. What the deck originally
        // said is kept separately, in `moved`, and is only needed to put it
        // back: conflating the two made a second drag measure from the deck's
        // number and jump.
        self.held = Some(Held {
            doing,
            slide: self.slide,
            carrier,
            from: world,
            original: placement.offset,
            bounds,
            dragged: false,
        });
    }

    /// How near the last click a click has to land to be the same click again.
    ///
    /// In viewport points. A hand asked to click twice in one place does not,
    /// quite.
    const SAME_PLACE: f64 = 5.0;

    /// Chooses what is under a click -- and, clicked again in the same place,
    /// what is beneath that.
    ///
    /// # Overlap
    ///
    /// The first click takes what is drawn on top, because that is what the
    /// eye is on. A slide is routinely a figure, a panel over part of it and
    /// words on the panel (§12), so "the thing I can see here" is not always
    /// the thing wanted; the second click in the same place takes the next
    /// one down, the third the one under that, and after the last it comes
    /// round to the top again. The list of changes says how many there are
    /// and which is held, so the way down is on screen rather than in a
    /// manual.
    ///
    /// A click somewhere else starts again from the top of whatever is there.
    ///
    /// # Nothing there
    ///
    /// A click on the background lets go of what was chosen. A click on
    /// something drawn that no `place` put there -- content laid out in flow --
    /// says so: it looks exactly like something that can be moved, and it has
    /// no offset to change.
    fn click(&mut self, at: Point) {
        let world = self.camera.world_at(at, self.viewport);
        let Some(scene) = self.deck.slide(self.slide) else { return };
        let stack = crate::arrange::stack_at(scene, world, self.reach());
        if stack.is_empty() {
            let page = Size::new(self.deck.page.width, self.deck.page.height);
            let flow = crate::arrange::flows_at(scene, world, self.reach(), page);
            self.select(None);
            if flow {
                self.announce(
                    "that is laid out in flow -- only what a `place` put somewhere can be moved"
                        .to_string(),
                );
            }
            return;
        }
        let again = self.clicked.is_some_and(|last| {
            (last.x - at.x).to_pt().abs() <= Self::SAME_PLACE
                && (last.y - at.y).to_pt().abs() <= Self::SAME_PLACE
        });
        let holding = self.selection().and_then(|chosen| stack.iter().position(|id| *id == chosen));
        let next = match (again, holding) {
            (true, Some(nth)) => (nth + 1) % stack.len(),
            _ => 0,
        };
        self.select(Some(stack[next]));
        // After `select`, which forgets both when the choice changes.
        self.clicked = Some(at);
        self.stacked = (stack.len() > 1).then_some((next + 1, stack.len()));
        self.dirty = true;
    }

    /// Notes that a thing is about to be moved from where the deck put it.
    ///
    /// The first time only. What is recorded is what the deck *said* -- the
    /// offset, how many things its line wrote, which edges of the page it
    /// already ran past -- and none of that changes with a second move.
    fn note_moved(&mut self, slide: usize, carrier: stage_core::NodeId) {
        if self.moved.iter().any(|moved| moved.slide == slide && moved.carrier == carrier) {
            return;
        }
        let Some(scene) = self.deck.slide(slide) else { return };
        let Some(node) = scene.get(carrier) else { return };
        let Some(placement) = node.placement.as_ref() else { return };
        let page = Size::new(self.deck.page.width, self.deck.page.height);
        self.moved.push(Moved {
            slide,
            carrier,
            was: placement.offset,
            shares: node.origin.map_or((1, 1), |origin| {
                crate::arrange::written_by(origin, scene, self.deck.slides.iter())
            }),
            past: crate::arrange::past_edges(scene.world_bounds(carrier), page),
        });
    }

    /// Takes a thing off the list if it is back where the deck put it.
    ///
    /// A figure dragged away and dragged home is not a change, and a list
    /// that went on saying `was .at(4.00, 2.80)`, now `.at(4.00, 2.80)` would
    /// be asking somebody to edit a line into itself. Put back *exactly*, and
    /// its transform with it, so that what is drawn is what layout drew and
    /// not that plus a rounding error.
    fn settle(&mut self, slide: usize, carrier: stage_core::NodeId) {
        let Some(at) =
            self.moved.iter().position(|moved| moved.slide == slide && moved.carrier == carrier)
        else {
            return;
        };
        let was = self.moved[at].was;
        let now = self
            .deck
            .slide(slide)
            .and_then(|scene| scene.get(carrier))
            .and_then(|node| node.placement.as_ref().map(|placement| placement.offset));
        // Half a hundredth of an inch: nearer than the numbers are written to.
        let home = |a: Abs, b: Abs| (a - b).to_inches().abs() < 0.005;
        if now.is_some_and(|now| home(now.0, was.0) && home(now.1, was.1)) {
            self.move_carrier(slide, carrier, was);
            if let Some(scene) = self.deck.slide_mut(slide) {
                scene.set_transform(carrier, Transform::IDENTITY);
            }
            self.moved.remove(at);
        }
    }

    /// What `u` would take back, noted before a gesture changes anything.
    ///
    /// A run of nudges of one thing is one step, however many presses it was.
    fn note_step(&mut self, slide: usize, carrier: stage_core::NodeId, nudge: bool) {
        let Some(before) = self
            .deck
            .slide(slide)
            .and_then(|scene| scene.get(carrier))
            .and_then(|node| node.placement.as_ref().map(|placement| placement.offset))
        else {
            return;
        };
        let continues = nudge
            && self
                .history
                .last()
                .is_some_and(|last| last.nudge && last.slide == slide && last.carrier == carrier);
        if !continues {
            self.history.push(Step { slide, carrier, before, nudge });
        }
    }

    /// Takes back the last thing a hand did to the slide.
    fn undo(&mut self) {
        self.held = None;
        self.snapped.clear();
        let Some(step) = self.history.pop() else {
            self.announce("nothing to undo".to_string());
            return;
        };
        self.move_carrier(step.slide, step.carrier, step.before);
        self.settle(step.slide, step.carrier);
        self.dirty = true;
        self.announce(match self.moved.len() {
            0 => "undone -- everything is where the deck put it".to_string(),
            1 => "undone -- 1 thing still moved".to_string(),
            n => format!("undone -- {n} things still moved"),
        });
    }

    /// Which steps of this slide a named object is shown, dimmed or hidden in.
    ///
    /// `None` for anything with nothing to say: an unnamed placement, a slide
    /// with one step, or an object no step ever touches — which is most of
    /// them, and printing "shown throughout" for each would bury the ones that
    /// actually change.
    fn steps_of(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        let scene = self.deck.slide(self.slide)?;
        let id = scene.find(&stage_core::Name::new(name)?)?;
        crate::outline::steps_phrase(&crate::outline::through_steps(
            self.deck.states(self.slide),
            id,
        ))
    }

    /// Moves what is selected by an exact step.
    ///
    /// What is selected, or failing that what is under the pointer, or failing
    /// that whatever `Tab` last framed: the thing the overlay is drawing
    /// brightest, so what moves is what is lit up.
    ///
    /// This is a drag by other means, and deliberately so. It lands in the
    /// same list of changes and `u` takes it back; it snaps the result to
    /// hundredths of an inch, because the number is going to be typed into a
    /// deck and `.at(inches(1.05), inches(2.60))` is a line somebody would
    /// write while `1.0499999` is not.
    ///
    /// It does **not** snap to guides. A drag does, because a hand cannot land
    /// on an edge and the guides are what make it possible; a nudge is the
    /// gesture for when snapping is exactly what you do not want, and having
    /// both jump to the same edge would leave no way to say "a hair off it".
    fn nudge(&mut self, dx: Abs, dy: Abs) {
        if !self.arranging {
            self.announce("nothing moves until the slide is being arranged -- ctrl-e".to_string());
            return;
        }
        let Some(scene) = self.deck.slide(self.slide) else { return };
        let carrier = self
            .selection()
            .or_else(|| {
                self.pointer.map(|at| self.camera.world_at(at, self.viewport)).and_then(|world| {
                    crate::arrange::stack_at(scene, world, self.reach()).first().copied()
                })
            })
            .or_else(|| {
                self.attention
                    .as_deref()
                    .and_then(|name| crate::outline::carrier_named(scene, name))
            });
        let Some(carrier) = carrier else {
            // Said rather than ignored. A key that does nothing and says
            // nothing is indistinguishable from a broken one, and the reason
            // here is always the same and always fixable.
            self.announce("nothing to nudge -- click something, or point at it".to_string());
            return;
        };
        let Some(placement) = scene.get(carrier).and_then(|n| n.placement.as_ref()).map(|p| **p)
        else {
            return;
        };

        // The step is a length *in the deck's numbers* and a direction *on the
        // page*. Inside something drawn at twice the size it still changes the
        // offset by a round hundredth, which is what makes the result a number
        // to type; inside something turned, right is still right.
        let (px, py) = crate::arrange::into_parent(scene, carrier, dx, dy);
        let (asked, came) = (dx.to_pt().hypot(dy.to_pt()), px.to_pt().hypot(py.to_pt()));
        let (px, py) =
            if came > 0.0 { (px * (asked / came), py * (asked / came)) } else { (dx, dy) };

        let round = |value: Abs| Abs::inches((value.to_inches() * 100.0).round() / 100.0);
        let offset = (round(placement.offset.0 + px), round(placement.offset.1 + py));
        self.note_step(self.slide, carrier, true);
        self.note_moved(self.slide, carrier);
        self.select(Some(carrier));
        self.move_carrier(self.slide, carrier, offset);
        self.settle(self.slide, carrier);
        // The number, every press. A nudge is an act of aiming at a number, and
        // one that showed nothing would mean counting key presses.
        self.announce(format!(
            "at(inches({:.2}), inches({:.2}))",
            crate::outline::shown(offset.0),
            crate::outline::shown(offset.1),
        ));
        self.dirty = true;
    }

    /// Moves whatever is held, snapping to what is already on the slide.
    fn drag_held(&mut self, at: Point) {
        let Some(held) = &self.held else { return };
        if held.doing != Doing::Moving {
            self.propose_size(at);
            return;
        }
        // A drag that outlives the slide it began on is not a drag any more.
        if held.slide != self.slide {
            self.held = None;
            return;
        }
        let (carrier, from, original, bounds, dragged) =
            (held.carrier, held.from, held.original, held.bounds, held.dragged);
        let world = self.camera.world_at(at, self.viewport);
        // How far the hand has come across the page since it took hold, and
        // how much further the box it is carrying has to go to line up with
        // something.
        let hand = (world.x - from.x, world.y - from.y);
        let (pull, guides) = self.pulled(carrier, bounds, hand);
        self.snapped = guides;

        let Some(scene) = self.deck.slide(self.slide) else { return };
        // Then that distance in the coordinates the offset is written in,
        // which are not the page's inside a window or anything turned.
        let (dx, dy) =
            crate::arrange::into_parent(scene, carrier, hand.0 + pull.0, hand.1 + pull.1);
        if !dragged {
            self.note_step(self.slide, carrier, false);
            self.note_moved(self.slide, carrier);
            if let Some(held) = &mut self.held {
                held.dragged = true;
            }
        }
        self.move_carrier(self.slide, carrier, (original.0 + dx, original.1 + dy));
        self.dirty = true;
    }

    /// Works out the size a resizing drag is choosing, and remembers it.
    ///
    /// Snapped to hundredths of an inch, because a width read off a screen is
    /// going to be typed and `.width(inches(6.35))` is a number somebody would
    /// write. `6.3471` is not.
    fn propose_size(&mut self, at: Point) {
        let Some(held) = &self.held else { return };
        let (doing, slide, carrier) = (held.doing, held.slide, held.carrier);
        let world = self.camera.world_at(at, self.viewport);

        let Some(scene) = self.deck.slide(slide) else { return };
        let bounds = scene.world_bounds(carrier);
        let stated = crate::outline::sizing_under(scene, carrier);

        let round = |value: Abs| Abs::inches((value.to_inches() * 100.0).round() / 100.0);
        let (ghost, call) = match doing {
            Doing::Wider => {
                let width = round((world.x - bounds.min.x).max(Abs::pt(1.0)));
                (
                    stage_core::Rect::from_corners(
                        bounds.min,
                        Point::new(bounds.min.x + width, bounds.max.y),
                    ),
                    format!(".width(inches({:.2}))", crate::outline::shown(width)),
                )
            }
            Doing::Taller => {
                let height = round((world.y - bounds.min.y).max(Abs::pt(1.0)));
                (
                    stage_core::Rect::from_corners(
                        bounds.min,
                        Point::new(bounds.max.x, bounds.min.y + height),
                    ),
                    format!(".height(inches({:.2}))", crate::outline::shown(height)),
                )
            }
            Doing::Moving => return,
        };
        // The other axis as the deck states it, so what is copied is the whole
        // call rather than half of one.
        let whole = match doing {
            Doing::Wider => match stated.and_then(|s| s.height) {
                Some(height) => {
                    format!("{call}.height(inches({:.2}))", crate::outline::shown(height))
                }
                None => call,
            },
            Doing::Taller => match stated.and_then(|s| s.width) {
                Some(width) => format!(".width(inches({:.2})){call}", crate::outline::shown(width)),
                None => call,
            },
            Doing::Moving => return,
        };
        self.proposed = Some((ghost, whole));
        self.dirty = true;
    }

    /// The guides a gesture is currently snapped to.
    pub fn snapped_guides(&self) -> &[crate::outline::Snapped] {
        &self.snapped
    }

    /// What `Tab` last framed, if anything.
    pub fn attention(&self) -> Option<&str> {
        self.attention.as_deref()
    }

    /// A size being chosen by eye, if one is.
    pub fn proposal(&self) -> Option<(stage_core::Rect, &str)> {
        self.proposed.as_ref().map(|(ghost, call)| (*ghost, call.as_str()))
    }

    /// Lets go, and says what the deck would have to say.
    fn let_go(&mut self) {
        // The guides go with the hand: they are an aid to the gesture, and one
        // left on screen afterwards would be a line nobody can get rid of.
        if !self.snapped.is_empty() {
            self.snapped.clear();
            self.dirty = true;
        }
        let Some(held) = self.held.take() else { return };
        if held.doing != Doing::Moving {
            // The number stays on screen after the hand comes off, because it
            // is the answer and `y` is how it leaves.
            if let Some((_, call)) = &self.proposed {
                self.announce(call.clone());
            }
            return;
        }
        // A press that never travelled moved nothing and has nothing to say.
        if !held.dragged {
            return;
        }
        self.settle(held.slide, held.carrier);
        self.dirty = true;
        // When the hand comes off, which is when somebody wants the answer.
        // During the drag it would be a number changing sixty times a second.
        match self.change_for(held.slide, held.carrier) {
            Some(change) => {
                // The whole account to the terminal, where it outlives the
                // window and its place is a link an editor can follow; and on
                // the slide the line `y` would copy now, stated size and all.
                // Announcing one thing and copying another is worse than
                // either.
                self.notes.push(crate::arrange::told(&change));
                let said = self.selected_expression().unwrap_or_else(|| change.line());
                self.announcement = Some((said, Self::ANNOUNCE_SECONDS));
            }
            None => self.announce("back where the deck put it".to_string()),
        }
    }

    /// How much further a box being dragged has to go to line up with
    /// something, and what it would be lining up with.
    ///
    /// Dragging a figure until its left edge lines up with another figure's is
    /// the thing this is for, and eyeballing that to within a point is exactly
    /// what the tool exists to replace.
    ///
    /// On the page throughout: `bounds` is where the box was when it was taken
    /// hold of and `hand` how far the hand has come since, so the box is being
    /// asked about where it *would* be, and the answer is a distance on the
    /// page for the caller to convert with the rest of the movement.
    fn pulled(
        &self,
        carrier: stage_core::NodeId,
        bounds: stage_core::Rect,
        hand: (Abs, Abs),
    ) -> ((Abs, Abs), Vec<crate::outline::Snapped>) {
        let nothing = ((Abs::ZERO, Abs::ZERO), Vec::new());
        let Some(scene) = self.deck.slide(self.slide) else { return nothing };
        if bounds.width() <= Abs::ZERO || bounds.height() <= Abs::ZERO {
            return nothing;
        }
        let page = Size::new(self.deck.page.width, self.deck.page.height);
        let guides = crate::outline::guides_excluding(scene, page, carrier, self.grid_lines());

        let mid = |a: Abs, b: Abs| (a + b) / 2.0;
        let xs = [
            bounds.min.x + hand.0,
            mid(bounds.min.x, bounds.max.x) + hand.0,
            bounds.max.x + hand.0,
        ];
        let ys = [
            bounds.min.y + hand.1,
            mid(bounds.min.y, bounds.max.y) + hand.1,
            bounds.max.y + hand.1,
        ];
        crate::outline::pull(&guides, &xs, &ys, self.camera.zoom)
    }

    /// Applies a camera action to the pane under the pointer, if there is one.
    ///
    /// `None` means "not a pane's business" and the session camera should have
    /// it; `Some(moved)` means the pane took it, and whether anything changed.
    ///
    /// Only the *pointed* actions route. A pane is chosen by where the hand is,
    /// so an action with no position — a keyboard zoom, a control-arrow pan,
    /// framing a named object — has nothing to choose with and belongs to the
    /// slide as a whole. `ResetCamera` is the exception that proves it: over a
    /// pane that has been moved it puts that pane back, and everywhere else —
    /// including over a pane that is *already* back — it puts the camera **and
    /// every pane** back, because a presenter pressing Escape means "undo my
    /// fiddling" and leaving a window zoomed in with no way out, or a slide
    /// zoomed in with no way back, would be a key that half worked.
    fn act_on_pane(&mut self, action: &Action) -> Option<bool> {
        use crate::panes::Move;

        // Where the action points, and how it should arrive. A drag tracks the
        // hand, so it must land at once; a wheel notch is discrete and eases,
        // exactly as it does for the session camera.
        let (anchored, how) = match action {
            Action::ZoomBy { at, .. } => {
                (Some(*at), Move::Over(self.zoom_duration, self.move_easing))
            }
            // A drag says where the hand is; a control-arrow pan does not, and
            // a pan with no position belongs to the slide (§19b). Falling back
            // to the last known pointer here would hand every keyboard pan to
            // whichever window the mouse happened to be resting over.
            Action::PanBy { at, .. } => (*at, Move::Now),
            Action::ResetCamera => (self.pointer, Move::Over(self.move_duration, self.move_easing)),
            // `ZoomSlideBy` is deliberately absent: control-wheel means the
            // slide, wherever the pointer is (§19b).
            _ => (None, Move::Now),
        };
        let scene = self.deck.slide(self.slide)?;
        let pane = anchored
            .map(|at| self.camera.world_at(at, self.viewport))
            .and_then(|world| crate::panes::under(scene, world));

        // Escape outside every pane resets them all, along with the camera —
        // which is the session camera's business, so this reports "not mine"
        // afterwards rather than swallowing the action.
        let Some(pane) = pane else {
            if matches!(action, Action::ResetCamera)
                && let Some(scene) = self.deck.slide_mut(self.slide)
            {
                self.panes.reset_all(scene, how);
            }
            return None;
        };

        let aim = crate::panes::Aim::new(scene, &self.camera, self.viewport, &pane)?;
        // From where the pane is *heading*, so a run of notches compounds the
        // way one on the session camera does.
        let view = self.panes.goal(&pane);
        let moved = match action {
            Action::ZoomBy { factor, at } => view.zoomed_at(*factor, aim.point(*at), pane.size),
            Action::PanBy { dx, dy, .. } => {
                // The hand's movement in the window's units, and then through
                // the view into its content's, which is what the view's centre
                // is in: the view is a camera, and divides a drag by its zoom
                // as the session camera does (`control::world_delta`). Taken
                // as content units directly, a window zoomed a hundred times
                // moved its map a hundred times as far as the hand.
                let (dx, dy) = aim.delta(*dx, *dy);
                let origin = view.world_at(Point::ZERO, pane.size);
                let moved = view.world_at(Point::new(dx, dy), pane.size);
                view.translated(moved.x - origin.x, moved.y - origin.y)
            }
            Action::ResetCamera => Camera::framing(pane.size),
            // `anchored` is `None` for everything else, so this is unreachable
            // through the match above; written out rather than `unreachable!`
            // because a new pointed action should route rather than panic.
            _ => return None,
        };
        if moved.close_to(&view, 1e-9) {
            // Escape over a pane that is *already* home is not a key that does
            // nothing: it means the slide. A split view can fill the screen,
            // leaving nowhere to put the pointer that is not a pane, so
            // swallowing it here would make the session camera unreachable from
            // the keyboard after a control-wheel zoom. The other panes go back
            // with it, exactly as they do when the pointer is outside them all.
            if matches!(action, Action::ResetCamera) {
                if let Some(scene) = self.deck.slide_mut(self.slide) {
                    self.panes.reset_all(scene, how);
                }
                return None;
            }
            return Some(false);
        }
        let scene = self.deck.slide_mut(self.slide)?;
        self.panes.put(scene, &pane, moved, how);
        // The hand's now, which is what puts it on a `resume:` line (§58) --
        // unless this was Escape putting it back, which is nobody's.
        match matches!(action, Action::ResetCamera) {
            true => self.panes.moved_by_a_step(&pane),
            false => self.panes.moved_by_hand(&pane),
        }
        // And every pane showing the same coordinate plane follows (§19b).
        // This is the feature: two grids of the same ground, side by side,
        // moving together so the audience compares like with like.
        crate::panes::match_others(scene, &mut self.panes, &pane, how);
        Some(true)
    }

    /// Puts a placement group at a new offset: the pixels and the arithmetic.
    ///
    /// The transform moves the content; the placement records what the offset
    /// now *is*, so the overlay's arrows and the yanked expression agree with
    /// where the thing actually sits. The anchor is read through the parent's
    /// transform, which is what keeps this from dragging the anchor along.
    fn move_carrier(&mut self, slide: usize, carrier: stage_core::NodeId, offset: (Abs, Abs)) {
        let Some(scene) = self.deck.slide_mut(slide) else { return };
        let Some(placement) = scene.get(carrier).and_then(|n| n.placement.as_ref()).map(|p| **p)
        else {
            return;
        };
        // *Added* to the transform it has, because `placement.offset` is where
        // it is now and not where layout drew it: the difference from there is
        // one more step, and every step before it is already in the transform.
        // Replacing the transform with the step kept only the last one. A real
        // drag is a hundred of these, so the figure sat a mouse-movement from
        // where it started while the number announced for it marched away, and
        // eight nudges moved it by one. One move in a row is the only case
        // where the two are the same, and it was the only case anything tried.
        let so_far = scene.get(carrier).map_or(Transform::IDENTITY, |node| node.transform);
        let step =
            Transform::translate(offset.0 - placement.offset.0, offset.1 - placement.offset.1);
        scene.set_transform(carrier, step.pre_concat(so_far));
        scene.set_placement(carrier, stage_scene::Placement { offset, ..placement });
    }

    /// Puts everything this session moved back where the deck put it.
    ///
    /// The deck is a Rust program and its text is the truth, so nothing here
    /// was ever permanent -- but somebody who has dragged five things and
    /// thought better of it should not have to restart to say so.
    fn put_everything_back(&mut self) {
        // A size being chosen goes with them: it is part of the same fiddling,
        // and leaving a ghost on screen after "put everything back" would be a
        // key that half did what it says.
        if self.proposed.take().is_some() {
            self.dirty = true;
        }
        if self.moved.is_empty() {
            self.announce("nothing has been moved".to_string());
            return;
        }
        self.held = None;
        // Nothing is left for `u` to take back either: every step in the
        // history is a step away from where things now are again.
        self.history.clear();
        let moved = std::mem::take(&mut self.moved);
        let count = moved.len();
        for Moved { slide, carrier, was, .. } in moved {
            self.move_carrier(slide, carrier, was);
            if let Some(scene) = self.deck.slide_mut(slide) {
                scene.set_transform(carrier, Transform::IDENTITY);
            }
        }
        self.dirty = true;
        let things = if count == 1 { "thing" } else { "things" };
        self.announce(format!("put {count} {things} back where the deck put them"));
    }

    /// Whether anything has been dragged out of the place the deck gave it.
    pub fn has_moved_anything(&self) -> bool {
        !self.moved.is_empty()
    }

    /// Everything moved from where the deck put it, as what the deck would
    /// have to say (§58b). In the order they were moved, because that is the
    /// order they were thought about.
    #[must_use]
    pub fn changes(&self) -> Vec<crate::arrange::Change> {
        self.moved.iter().filter_map(|moved| self.change_of(moved)).collect()
    }

    /// The change one moved thing amounts to, if it is still there to ask.
    fn change_of(&self, moved: &Moved) -> Option<crate::arrange::Change> {
        let scene = self.deck.slide(moved.slide)?;
        let node = scene.get(moved.carrier)?;
        let placement = **node.placement.as_ref()?;
        let page = Size::new(self.deck.page.width, self.deck.page.height);
        let named = crate::outline::named_for(scene, moved.carrier);
        Some(crate::arrange::Change {
            slide: moved.slide,
            // The placement's own line: that is where the number is. A tag's
            // only when the placement has none, which is content built without
            // the builders.
            origin: node
                .origin
                .or_else(|| named.and_then(|id| scene.get(id)).and_then(|node| node.origin)),
            name: crate::outline::name_placed(scene, moved.carrier).unwrap_or_default(),
            from: placement.from,
            was: moved.was,
            now: placement.offset,
            shares: moved.shares,
            past: crate::arrange::past_edges(scene.world_bounds(moved.carrier), page)
                .into_iter()
                .filter(|edge| !moved.past.contains(edge))
                .collect(),
        })
    }

    /// The change one placement amounts to, if it has been moved.
    fn change_for(
        &self,
        slide: usize,
        carrier: stage_core::NodeId,
    ) -> Option<crate::arrange::Change> {
        self.moved
            .iter()
            .find(|moved| moved.slide == slide && moved.carrier == carrier)
            .and_then(|moved| self.change_of(moved))
    }

    /// What the window says while the slide is being arranged: that it is,
    /// how to stop, and each change so far.
    #[must_use]
    pub fn arrangement(&self) -> Option<crate::debug::Lines> {
        self.arranging.then(|| {
            crate::arrange::ledger(
                &self.changes(),
                self.slide,
                self.stacked.filter(|_| self.selection().is_some()),
            )
        })
    }

    /// Everything that goes in the top-right corner: the list of changes, and
    /// under it the scene report if `i` has asked for one.
    ///
    /// One panel rather than two, because they want the same corner -- the one
    /// a slide is least likely to have put anything in -- and two things in
    /// one place is two things nobody can read.
    #[must_use]
    pub fn beside(&self) -> Option<crate::debug::Lines> {
        match (self.arrangement(), self.inspection()) {
            (Some(mut list), Some(report)) => {
                list.push(String::new());
                list.extend(report);
                Some(list)
            }
            (list, report) => list.or(report),
        }
    }

    /// Every move, in the form that outlives this window (§58).
    #[must_use]
    pub fn moved_looks(&self) -> Vec<crate::arrange::MovedLook> {
        self.moved
            .iter()
            .filter_map(|moved| {
                let scene = self.deck.slide(moved.slide)?;
                crate::arrange::MovedLook::of(scene, moved.slide, moved.carrier, |id, placement| {
                    // What the deck said of each: for a thing that has been
                    // moved that is on the list, and for everything else it is
                    // where it still is.
                    self.moved
                        .iter()
                        .find(|other| other.slide == moved.slide && other.carrier == id)
                        .map_or(placement.offset, |other| other.was)
                })
            })
            .collect()
    }

    /// Puts back the moves a previous window had made, wherever the deck still
    /// says what it said then. Returns how many.
    ///
    /// For a window that is replacing another under `stage watch`. A move the
    /// deck has since been edited to make matches nothing and is dropped --
    /// which is the point: see [`crate::arrange::MovedLook`].
    pub fn rearrange(&mut self, looks: &[crate::arrange::MovedLook]) -> usize {
        // All of them found first, against the deck as it was just laid out.
        // Putting one back changes what its slide's placements say, and the
        // next is counted against what they *said*.
        let found: Vec<(usize, stage_core::NodeId, (Abs, Abs))> = looks
            .iter()
            .filter_map(|look| {
                let slide = look.slide.checked_sub(1)?;
                let carrier = look.find(self.deck.slide(slide)?)?;
                Some((slide, carrier, (Abs::inches(look.to.0), Abs::inches(look.to.1))))
            })
            .collect();
        for (slide, carrier, to) in &found {
            self.note_step(*slide, *carrier, false);
            self.note_moved(*slide, *carrier);
            self.move_carrier(*slide, *carrier, *to);
            self.settle(*slide, *carrier);
        }
        if !found.is_empty() {
            self.dirty = true;
        }
        found.len()
    }

    /// How many times fullscreen was asked for since this was last asked.
    ///
    /// Taken, like [`Session::take_yanked`]: the frame loop does the
    /// operating-system call and this reports how many toggles to make.
    pub fn take_fullscreens(&mut self) -> u32 {
        std::mem::take(&mut self.fullscreens)
    }

    /// A line of Rust the presenter asked to copy, if they asked.
    ///
    /// Taken, like `take_activated`: the frame loop does the operating-system
    /// call and this reports what to make it with.
    pub fn take_yanked(&mut self) -> Option<String> {
        self.yanked.take()
    }

    /// The source expression of the named object under the pointer.
    ///
    /// The same one the bounds overlay draws, so what is copied is what was
    /// shown rather than a second answer computed a second way.
    fn under_pointer_expression(&self) -> Option<String> {
        let world = self.camera.world_at(self.pointer?, self.viewport);
        let scene = self.deck.slide(self.slide)?;
        let object = crate::outline::at_point(scene, world)?;
        Some(format!(
            "{}{}",
            crate::outline::expression(object.placement.as_ref()?),
            crate::outline::size_expression(object.sizing.as_ref()),
        ))
    }

    /// The source expression of what is selected, while arranging.
    fn selected_expression(&self) -> Option<String> {
        if !self.arranging {
            return None;
        }
        let scene = self.deck.slide(self.slide)?;
        let object = crate::outline::of_carrier(scene, self.selection()?)?;
        Some(format!(
            "{}{}",
            crate::outline::expression(object.placement.as_ref()?),
            crate::outline::size_expression(object.sizing.as_ref()),
        ))
    }

    /// Every change, with the line to make it on. See
    /// [`crate::arrange::report`].
    fn everything_moved(&self) -> Option<String> {
        let changes = self.changes();
        (!changes.is_empty()).then(|| crate::arrange::report(&changes))
    }

    /// A standing measurement as the offset it would be.
    ///
    /// `.at(inches(2.00), inches(-4.00))` rather than a sentence, because what
    /// a measurement is *for* is going into a placement, and the arithmetic
    /// from "dx +2.00, dy -4.00" to that is arithmetic somebody can get wrong.
    fn measured_expression(&self) -> Option<String> {
        let (from, to) = self.ruler.as_ref()?;
        let (dx, dy) = (to.at.x - from.at.x, to.at.y - from.at.y);
        Some(format!(
            ".at(inches({:.2}), inches({:.2}))",
            crate::outline::shown(dx),
            crate::outline::shown(dy)
        ))
    }

    /// Whether the deck names anything at all, anywhere.
    ///
    /// So the search can say *that* rather than answering each attempt with
    /// "nothing is called that" -- true of every search on such a deck, and
    /// missing the one fact worth knowing.
    pub fn deck_names_anything(&self) -> bool {
        self.deck.slides.iter().any(|scene| scene.named().next().is_some())
    }

    /// What is being searched for, and what it matches (§58).
    ///
    /// `None` unless a search is open. Recomputed rather than cached: a deck of
    /// forty slides is a few hundred names, the search runs once a keystroke
    /// rather than once a frame, and a cache is a thing that can be stale.
    pub fn finding(&self) -> Option<(&crate::finder::Finder, Vec<crate::finder::Found>)> {
        let finder = self.finder.as_ref()?;
        let matches = if finder.typed.is_empty() {
            Vec::new()
        } else {
            crate::finder::search(&self.deck, &finder.typed)
        };
        Some((finder, matches))
    }

    /// Follows a link within the deck (§13): to the first slide carrying
    /// `name`, at its first step, remembering where it was followed from.
    ///
    /// The whole slide rather than the named object framed, which is where the
    /// finder differs. A finder is asked *where is this?*, and the answer is
    /// the thing itself; a link is a citation or a cross-reference, and what a
    /// room should see on arriving is the page it leads to, as a reader of the
    /// handout does.
    fn follow(&mut self, name: &stage_core::Name) {
        let Some(slide) = self.deck.slides.iter().position(|scene| scene.find(name).is_some())
        else {
            // `check` says this before the talk. Said here as well, because a
            // click that does nothing and says nothing reads as a broken
            // presentation -- the reason a refused URL is reported, too.
            self.announce(format!(
                "this link leads to {name}, and nothing in the deck is called that"
            ));
            return;
        };
        self.jumps.push((self.slide, self.state));
        self.go_to(slide, Edge::First);
    }

    /// The slide number being typed after `g`, while one is.
    #[must_use]
    pub fn going_to(&self) -> Option<&str> {
        self.going.as_deref()
    }

    /// Goes to the slide, and the step if one was typed, that `g` and a number
    /// named, and closes the prompt.
    ///
    /// Remembered as a link within the deck is, so ctrl-O comes back to where
    /// it was: the jump is usually to a backup slide for a question, and the
    /// talk is where it was before it.
    ///
    /// A number past the end of the deck goes nowhere and says how many slides
    /// there are: in front of a room, a typo that lands on the last slide is
    /// worse than one that does nothing.
    fn go_to_typed(&mut self) {
        let Some(typed) = self.going.take() else { return };
        self.dirty = true;
        // The number a presenter knows is the one on the slide: a page, where
        // the deck prints them, and the slide's place in the deck where not.
        let at = if self.deck.numbers_pages() {
            let Some(page) = typed.parse::<usize>().ok().filter(|&n| n > 0) else {
                if !typed.is_empty() {
                    self.announce(format!("{typed} is not a page number"));
                }
                return;
            };
            let Some(at) = self.deck.page_at(page) else {
                let count = self.deck.page_count();
                self.announce(format!("there is no page {page}: the deck has {count}"));
                return;
            };
            at
        } else {
            let Some((slide, step)) = slide_and_step(&typed) else {
                if !typed.is_empty() {
                    self.announce(format!("{typed} is not a slide number"));
                }
                return;
            };
            let count = self.deck.len();
            if slide > count {
                self.announce(format!("there is no slide {slide}: the deck has {count}"));
                return;
            }
            (slide - 1, step.unwrap_or(1).saturating_sub(1))
        };
        let from = (self.slide, self.state);
        self.open_at(at.0, at.1);
        if (self.slide, self.state) != from {
            self.jumps.push(from);
        }
    }

    /// Goes to the first thing the search found, and frames it.
    ///
    /// The first is the earliest in the deck, which is what "go to it" should
    /// mean when several things share part of a name.
    fn go_to_found(&mut self) {
        let Some((_, matches)) = self.finding() else { return };
        let Some(found) = matches.first().cloned() else {
            // Typed something that matches nothing: say so and stay put rather
            // than closing on a keypress that did nothing.
            self.announce("nothing in the deck is called that".to_string());
            return;
        };
        self.finder = None;
        self.go_to(found.slide, Edge::First);
        // Framing is a separate step because the slide has to be the current
        // one before its scene can be asked where anything is.
        if let Some(name) = stage_core::Name::new(found.name.clone()) {
            self.act(&Action::FocusOn(name));
        }
        self.announce(format!("slide {}   {}", found.slide + 1, found.name));
    }

    /// Whether anything on screen is drawn from where the pointer is.
    ///
    /// The redraw condition for pointer movement, and a **list rather than
    /// `true`** on purpose: a presentation is not an editor, and a talk spends
    /// almost all of its time with the mouse still and every overlay off.
    /// Redrawing on every mouse event would cost a frame per event for nothing
    /// visible.
    ///
    /// It is a named question rather than an expression at the one call site
    /// because it was `self.bounds` alone, and that was wrong the moment a
    /// second overlay started following the pointer. `i` computed a fresh
    /// report from the live pointer every frame and the frame was never asked
    /// for, so the inspector held whatever was under the mouse when it was
    /// switched on while `B` tracked the mouse — two tools answering the same
    /// question, behaving differently. Anything new that reads
    /// [`Session::pointer`] belongs here, and the test below is what says so.
    #[must_use]
    pub fn follows_the_pointer(&self) -> bool {
        // Arranging outlines what a press would take, which is a thing drawn
        // from where the pointer is if anything ever was.
        self.bounds || self.inspecting || self.arranging
    }

    /// Whether moving the pointer to where it now is changed anything drawn.
    ///
    /// **Moving the mouse used to redraw the whole slide.** With `B` or `i`
    /// showing, every movement marked the session dirty, so a deck being
    /// authored redrew at twelve milliseconds a frame for the length of every
    /// gesture — and nearly all of those frames were identical, because the
    /// overlay only changes when the pointer crosses from one object to
    /// another. `outline.rs` already said that surveying every frame and
    /// re-laying-out only on a change "makes moving the pointer with the bounds
    /// showing cost nothing"; that was true of the *overlay* and not of the
    /// slide underneath it, which was redrawn regardless.
    ///
    /// So the question is asked properly: build what the pointer is drawing and
    /// compare it with what it was drawing. A survey is 30-75 µs
    /// (`overlay_cost.rs`) against a frame of twelve milliseconds, so the
    /// comparison pays for itself the first time it says no.
    ///
    /// Conservative by construction. The slide and the camera are part of the
    /// comparison, so anything that changes what is under the pointer without
    /// moving it counts as a change; the worst this can do is draw a frame that
    /// would have looked the same, and it can never skip one that would not.
    fn pointer_changes_the_picture(&mut self) -> bool {
        let now = PointerPicture {
            slide: self.slide,
            camera: self.camera,
            // Each half only when it is on screen. Computing an inspection
            // nobody is showing would be paying for the overlay that is off.
            survey: self.outlining().then(|| self.outline_survey()),
            report: self.inspecting.then(|| self.inspection()).flatten(),
        };
        let changed = self.pointing.as_ref() != Some(&now);
        self.pointing = Some(now);
        changed
    }

    /// The scene report for whatever is under the pointer, if `i` asked for it.
    ///
    /// The same text `<deck> inspect` prints, from the same function — one
    /// answer, two ways of asking for it. A second implementation for the
    /// window would be a second thing to keep true.
    ///
    /// `None` when nothing is under the pointer, rather than a report about
    /// nothing: an inspector that says "no node" every time the mouse is over
    /// the background is an inspector nobody leaves on.
    pub fn inspection(&self) -> Option<crate::debug::Lines> {
        if !self.inspecting {
            return None;
        }
        let world = self.camera.world_at(self.pointer?, self.viewport);
        let scene = self.deck.slide(self.slide)?;
        // The *named* group where there is one, because that is the thing an
        // author addresses; the placement group otherwise.
        let carrier = crate::outline::carrier_under(scene, world)?;
        let node = crate::outline::named_for(scene, carrier).unwrap_or(carrier);
        let mut lines: crate::debug::Lines =
            stage_scene::inspect::explain(scene, node).lines().map(str::to_string).collect();

        // The arithmetic that put it there, when the placement is not on this
        // node itself. It usually is not: a tag around text sits *inside* the
        // placement with a line group between them, so a report about the named
        // thing would say everything except the one number the question was
        // about.
        if node != carrier
            && let Some(placement) = scene.get(carrier).and_then(|n| n.placement.as_ref())
        {
            lines.push(format!("  placed by  {}", crate::outline::expression(placement)));
        }

        // Where the pointer is *on the plane*, when it is over a figure that
        // declared one (§19b). The one number in this report that is about the
        // pointer rather than about the node, and the reason is that it is the
        // question a presenter standing at a map actually has. `explain` says
        // which plane the figure is on and over what extent; only this can say
        // where the mouse is on it.
        if let Some((plane, at)) = plane_under(scene, world) {
            lines.push(format!("  pointer at {} on <{plane}>", place_on_plane(at)));
        }

        Some(crate::debug::name_fonts(&self.deck, &lines))
    }

    /// Where each pane on this slide is looking (§19b).
    ///
    /// For a caller that wants to read a window's view without a scene in hand
    /// — an overlay, a test, an eventual recorder.
    pub fn pane_views(&self) -> &crate::panes::Views {
        &self.panes
    }

    /// Every pane on this slide that has been moved by hand, as it travels
    /// on a `resume:` line (§19b, §58).
    ///
    /// Empty for a deck with no panes, and for one whose panes are all showing
    /// themselves whole — which is most decks and most of the time, and is what
    /// keeps the ordinary line short.
    #[must_use]
    pub fn pane_looks(&self) -> Vec<crate::panes::PaneLook> {
        match self.deck.slide(self.slide) {
            Some(scene) => self.panes.looks(scene),
            None => Vec::new(),
        }
    }

    /// Puts named panes back where a previous run left them (§19b, §58).
    ///
    /// Must run **after** [`Session::open_at`]: entering a state sets every
    /// pane on the slide — to the state's own view, or back to whole — and
    /// would overwrite these.
    ///
    /// Returns how many were put back, which is not necessarily how many were
    /// asked for: a pane renamed or deleted since the line was printed is
    /// skipped rather than reported. See [`crate::panes::Views::apply`].
    pub fn look_panes_at(&mut self, looks: &[crate::panes::PaneLook]) -> usize {
        if looks.is_empty() {
            return 0;
        }
        let Some(scene) = self.deck.slide_mut(self.slide) else { return 0 };
        let put = self.panes.apply(scene, looks);
        self.dirty = true;
        put
    }

    /// What part of each plot on this slide is showing (§25).
    pub fn plot_views(&self) -> &crate::plots::Views {
        &self.plots
    }

    /// Every plot on this slide, as the runtime sees it: where it is drawn and
    /// what it is showing.
    pub fn plots(&self) -> Vec<crate::plots::Window> {
        crate::plots::windows(&self.deck, self.slide)
    }

    /// Every plot on this slide a hand has zoomed or slid, as it travels on a
    /// `resume:` line (§25, §58).
    ///
    /// Empty for a deck with no plots and for one whose plots nobody has
    /// touched, which keeps the ordinary line short.
    #[must_use]
    pub fn plot_looks(&self) -> Vec<crate::plots::PlotLook> {
        if self.plots.is_empty() {
            return Vec::new();
        }
        self.plots.looks(&crate::plots::windows(&self.deck, self.slide))
    }

    /// The plot the pointer is over, if its plotting area shows the same
    /// ground as another plot's (`Plot::link`, `Plot::locates`), and the
    /// crosses the others draw at the same values (§25).
    ///
    /// The frame loop turns the pointer into a crosshair while this is
    /// something, and draws the crosses. Nothing while the pointer is away
    /// from the window, and nothing on a slide whose plots are none of them
    /// joined, which is found before any plot is looked at closely.
    pub fn hover(&self) -> Option<crate::plots::Hover> {
        if self.pointer_away {
            return None;
        }
        let at = self.pointer?;
        let plots = crate::plots::windows(&self.deck, self.slide);
        if !plots.iter().any(|plot| plot.link.is_some() || plot.locates.is_some()) {
            return None;
        }
        let scene = self.deck.slide(self.slide)?;
        let world = self.camera.world_at(at, self.viewport);
        crate::plots::hover(scene, &plots, world)
    }

    /// The crosses on plots joined to the one under the pointer (§25), to be
    /// drawn: none while they are hidden ([`Session::draws_twins`]).
    pub fn crosshairs(&self) -> Vec<crate::plots::Crosshair> {
        if !self.draws_twins() {
            return Vec::new();
        }
        self.hover().map(|hover| hover.crosses).unwrap_or_default()
    }

    /// Whether the crosses that twin the pointer are drawn.
    ///
    /// Not while the key that hides them is held (`Action::HideTwins`): the
    /// presenter wants one place on the screen, and the pointer is it. And not
    /// while the light is on (§18b), which hides the pointer itself -- the
    /// light is the pointing then, and twins of a pointer the room cannot see
    /// are crosses on the other plots with no cross for them to twin. Both are
    /// about what is drawn, never about where: the hover, and so the pointer's
    /// crosshair ([`Session::wants_crosshair`]), go on as they were, and the
    /// crosses are back the moment either ends.
    pub fn draws_twins(&self) -> bool {
        !self.twins_hidden && !self.spotlight.is_on()
    }

    /// Whether the pointer should be a crosshair: it is over the plotting area
    /// of a plot joined to another (§25). Whether or not its twins are drawn.
    pub fn wants_crosshair(&self) -> bool {
        self.hover().is_some()
    }

    /// Whether the system pointer should be hidden: under the light (§18b),
    /// which is the pointing then, or over the plotting area of a plot whose
    /// pointer the slide draws (`Plot::pointer_drawn`), where a live program
    /// marks the place its own way.
    pub fn hides_pointer(&self) -> bool {
        if self.spotlight.is_on() {
            return true;
        }
        if self.pointer_away {
            return false;
        }
        let Some(at) = self.pointer else { return false };
        let plots = crate::plots::windows(&self.deck, self.slide);
        if !plots.iter().any(|plot| plot.pointer_drawn) {
            return false;
        }
        let Some(scene) = self.deck.slide(self.slide) else { return false };
        crate::plots::over_drawn_pointer(scene, &plots, self.camera.world_at(at, self.viewport))
    }

    /// What the system's crosshair pointer looks like, as the window reads it
    /// (`stage_platform::Window::crosshair_look`): what the crosses copy.
    pub fn set_crosshair_look(&mut self, look: stage_platform::CrosshairLook) {
        if self.crosshair_look != look {
            self.crosshair_look = look;
            self.dirty = true;
        }
    }

    /// The crosses as a scene in device pixels, to be drawn with no transform
    /// ([`crate::plots::crosshair_scene`]): `onto` is the frame's transform from
    /// viewport units to pixels, and `per_point` the window's scale.
    pub fn crosshair_scene(
        &self,
        crosses: &[crate::plots::Crosshair],
        onto: Transform,
        per_point: f64,
    ) -> Option<stage_scene::Scene> {
        (!crosses.is_empty()).then(|| {
            crate::plots::crosshair_scene(
                crosses,
                self.view_onto(onto),
                &self.crosshair_look,
                per_point,
            )
        })
    }

    /// Asks for a frame if what the pointer is hovering has changed: one of
    /// the crosses alone, which are drawn over the slide
    /// ([`Session::only_the_pointer_moved`]).
    ///
    /// While the crosses are hidden a movement inside a joined plot changes
    /// nothing on screen and asks for nothing. Going into one or out of one
    /// still asks, so that the frame under the crosses is kept, or let go, as
    /// it would be with them showing (`Session::draws_from_the_pointer`):
    /// letting go of the key then gives them back over that frame.
    fn notice_the_hover(&mut self) {
        let now = self.hover();
        if now != self.hovered {
            let asks = self.draws_twins() || now.is_some() != self.hovered.is_some();
            self.hovered = now;
            if asks {
                self.pointer_moved = true;
            }
        }
    }

    /// The light on the pointer (§18b).
    pub fn spotlight(&self) -> &crate::spotlight::Spotlight {
        &self.spotlight
    }

    /// Where the light is: on the pointer, or in the middle of the page until
    /// a pointer has been seen.
    ///
    /// The middle rather than nowhere, because the key can be pressed before
    /// the mouse has ever moved over the window, and a key that darkened the
    /// whole screen with no light in it would look like a fault.
    fn spot(&self) -> Point {
        self.pointer
            .unwrap_or_else(|| Point::new(self.viewport.width * 0.5, self.viewport.height * 0.5))
    }

    /// The light as this frame should draw it over a window, if there is one.
    ///
    /// `over` is the window in viewport units -- what the frame loop calls
    /// `seen`. In **screen** space: drawn through the device transform and not
    /// through the camera, so it is as wide on screen at any zoom and stays
    /// under the hand when the camera moves.
    pub fn light(&self, over: Rect) -> Option<crate::spotlight::Light> {
        self.spotlight.light(self.spot(), over)
    }

    /// The light, if it is on, as a `resume:` line carries it (§58).
    pub fn spot_look(&self) -> Option<crate::spotlight::SpotLook> {
        let at = self.spot();
        self.spotlight.is_on().then(|| crate::spotlight::SpotLook {
            radius: self.spotlight.radius().to_inches(),
            at: (at.x.to_inches(), at.y.to_inches()),
        })
    }

    /// Puts the light on where a previous run left it (§58).
    ///
    /// At once, and where it was pointing: a rebuilt deck opens a window the
    /// mouse has not yet moved over.
    pub fn light_up(&mut self, look: &crate::spotlight::SpotLook) {
        self.spotlight.open_at(Abs::inches(look.radius));
        self.pointer = Some(Point::new(Abs::inches(look.at.0), Abs::inches(look.at.1)));
        self.dirty = true;
    }

    /// Puts plots back where a previous run left them (§25, §58).
    ///
    /// Must run **after** [`Session::open_at`], for the reason the panes' must:
    /// entering a state says what every plot a step has named should show, and
    /// would overwrite these.
    ///
    /// Returns how many were put back. A plot renamed or removed since the
    /// line was printed is skipped rather than reported, and so is a range the
    /// plot cannot show -- the line is being applied to a deck somebody has
    /// just edited, and a complaint on every save would be noise.
    pub fn look_plots_at(&mut self, looks: &[crate::plots::PlotLook]) -> usize {
        if looks.is_empty() {
            return 0;
        }
        let plots = crate::plots::windows(&self.deck, self.slide);
        let mut put = 0;
        for look in looks {
            let Some(view) = look.view() else { continue };
            let Some(plot) = plots.iter().find(|plot| plot.key == look.plot) else { continue };
            // A hand found it in the run that wrote the line, and it is still
            // the hand's in this one: the next rebuild has to carry it too.
            self.plots.moved_by_hand(plot);
            self.send_plot(plot, &view, crate::panes::Move::Now);
            put += 1;
        }
        put
    }

    /// Every blend on this slide the hand has scrubbed, as it travels on a
    /// `resume:` line (§19c, §58).
    ///
    /// Empty for a deck with no blends, and for one whose blends are where the
    /// deck and its steps put them — which is most decks and most of the time,
    /// and is what keeps the ordinary line short.
    #[must_use]
    pub fn blend_looks(&self) -> Vec<crate::blends::BlendLook> {
        match self.deck.slide(self.slide) {
            Some(scene) => self.mixes.looks(scene),
            None => Vec::new(),
        }
    }

    /// Puts named blends back where a previous run left them (§19c, §58).
    ///
    /// Must run **after** [`Session::open_at`], and for a sharper reason than
    /// the camera's: entering a state writes the layers of every blend a step
    /// names, so applying these first would be applying them to be thrown away.
    ///
    /// Returns how many were put back, which is not necessarily how many were
    /// asked for: a blend renamed or deleted since the line was printed is
    /// skipped rather than reported. See [`crate::blends::Mixes::apply`].
    pub fn blend_mixes_at(&mut self, looks: &[crate::blends::BlendLook]) -> usize {
        if looks.is_empty() {
            return 0;
        }
        let Some(scene) = self.deck.slide_mut(self.slide) else { return 0 };
        let put = self.mixes.apply(scene, looks);
        self.dirty = true;
        put
    }

    /// The measurement's two ends, as a value that can be compared.
    ///
    /// A cache key for the frame loop: the ruler's picture depends on exactly
    /// these two points and on nothing else.
    pub fn ruler_ends(&self) -> Option<(Anchored, Anchored)> {
        self.ruler.clone()
    }

    /// The measurement standing on the slide, if any.
    pub fn ruler(&self) -> Option<(&Anchored, &Anchored)> {
        self.ruler.as_ref().map(|(a, b)| (a, b))
    }

    /// A viewport point as a world point, snapped to whatever it is near.
    fn anchored(&mut self, at: Point) -> Anchored {
        // Recorded on the way past, so the lines a measurement lined up with
        // are drawn while the hand is still down.
        if let Some(scene) = self.deck.slide(self.slide) {
            let page = Size::new(self.deck.page.width, self.deck.page.height);
            let guides = crate::outline::with_grid(scene, page, self.grid_lines());
            let world = self.camera.world_at(at, self.viewport);
            let (x, y) = crate::outline::snap(&guides, world, self.camera.zoom);
            self.snapped = [x, y]
                .into_iter()
                .flatten()
                .map(|guide| (guide.axis, guide.at, guide.what.clone()))
                .collect();
        }
        Self::anchor_to(
            &self.deck,
            self.slide,
            self.camera.world_at(at, self.viewport),
            self.camera.zoom,
            Size::new(self.deck.page.width, self.deck.page.height),
        )
    }

    /// The same, without borrowing all of `self`.
    fn anchor_to(deck: &Compiled, slide: usize, world: Point, zoom: f64, page: Size) -> Anchored {
        let Some(scene) = deck.slide(slide) else {
            return Anchored { at: world, what: None };
        };
        let guides = crate::outline::guides(scene, page);
        let (x, y) = crate::outline::snap(&guides, world, zoom);
        Anchored {
            at: Point::new(x.map_or(world.x, |g| g.at), y.map_or(world.y, |g| g.at)),
            // Both when both snapped, because "page left, figure top" is two
            // facts and either alone would be a half-answer.
            what: match (x, y) {
                (Some(x), Some(y)) if x.what == y.what => Some(x.what.clone()),
                (Some(x), Some(y)) => Some(format!("{}, {}", x.what, y.what)),
                (Some(g), None) | (None, Some(g)) => Some(g.what.clone()),
                (None, None) => None,
            },
        }
    }

    /// A scene outlining every named object on the current slide.
    ///
    /// In **world** space, unlike the developer overlay: an outline belongs to
    /// the thing it is around, so it is carried by the camera rather than
    /// pinned to the screen. Drawn with `Session::view`, like the slide itself.
    ///
    /// §41 asks that a developer be able to ask "why is this object here?". A
    /// rectangle answers *where*; the name answers *which*, and a tag is
    /// otherwise invisible until something goes wrong with it — a step naming
    /// an object that turns out to be somewhere unexpected, or to be the whole
    /// slide because a `place` was left off.
    ///
    /// `None` when the slide names nothing, which is most slides: a deck only
    /// tags what a step or the camera addresses.
    pub fn outlines(&self) -> Option<stage_scene::Scene> {
        self.outline_scene(&self.outline_survey())
    }

    /// What the outline overlay would draw, without drawing it.
    ///
    /// The cheap half. Surveying a slide of ninety named objects takes about
    /// 70 µs; laying their labels out takes 80 ms, because every label is a box
    /// and a text run through the same layout engine as a slide. So the frame
    /// loop calls this every frame, compares, and calls
    /// [`Session::outline_scene`] only when the answer changed — which is what
    /// makes moving the pointer with the bounds showing free.
    pub fn outline_survey(&self) -> Vec<crate::outline::Outlined> {
        let Some(slide) = self.deck.slides.get(self.slide) else { return Vec::new() };
        if self.arranging {
            return self.arranging_survey(slide);
        }
        let mut named = crate::outline::survey(slide);

        // Whatever is under the pointer, even if the deck never named it. Every
        // `place(..)` leaves a placement in the scene, and a heading or a page
        // number is exactly the sort of thing whose offset gets fiddled with —
        // having to tag it first, rebuild, and only then be able to nudge it is
        // a step nobody should have to take.
        let under = self
            .pointer
            .map(|at| self.camera.world_at(at, self.viewport))
            .and_then(|world| crate::outline::at_point(slide, world));
        if let Some(under) = under {
            match named.iter_mut().find(|object| object.bounds == under.bounds) {
                Some(already) => already.focused = true,
                None => named.push(Outlined { focused: true, ..under }),
            }
        } else if let Some(name) = &self.attention {
            // Nothing under the pointer, so whatever `Tab` last framed is the
            // subject. The keyboard and the mouse mean the same thing here.
            if let Some(object) = named.iter_mut().find(|object| &object.name == name) {
                object.focused = true;
            }
        }
        // The one to say everything about: the smallest thing the pointer is
        // in. Worked out here, where the survey is made, so that the survey is
        // the whole of what its picture depends on.
        if let Some(world) = self.pointer.map(|at| self.camera.world_at(at, self.viewport)) {
            let area = |r: &stage_core::Rect| r.width().to_pt() * r.height().to_pt();
            if let Some(smallest) = named
                .iter_mut()
                .filter(|object| object.bounds.contains(world))
                .min_by(|a, b| area(&a.bounds).total_cmp(&area(&b.bounds)))
            {
                smallest.detail = true;
            }
        }
        // Settle collisions across the whole list, which is the only place the
        // whole list exists: a hash into eight colours gives two of five
        // objects the same one more often than not, and two things one colour
        // undoes what the colours are for.
        crate::outline::distinguish(&mut named);
        // Then fade everything that is not the subject, after the colours are
        // settled: dimming first and distinguishing after would compare faded
        // colours against bright ones and hand out duplicates.
        crate::outline::focus(&mut named);
        named
    }

    /// What is outlined while a slide is being arranged (§58b).
    ///
    /// Two things at most, and the named objects as well if `B` has asked for
    /// them. **What is selected**, drawn as the subject: its box, the anchor
    /// and offset that put it there, the line that would reproduce it, and its
    /// size handles. And **what a press would take**, where that is something
    /// else: a quieter box and the line that wrote it, which is the answer to
    /// "which of these would I get?" given before the button goes down.
    ///
    /// Not while something is held. The hand is on it; there is no second
    /// thing it might take.
    fn arranging_survey(&self, slide: &stage_scene::Scene) -> Vec<crate::outline::Outlined> {
        let mut found = if self.bounds { crate::outline::survey(slide) } else { Vec::new() };
        let mut add = |object: Outlined| match found
            .iter_mut()
            .find(|already| already.bounds == object.bounds)
        {
            Some(already) => {
                already.focused |= object.focused;
                already.pointed |= object.pointed;
                already.detail |= object.detail;
                already.nth = already.nth.or(object.nth);
            }
            None => found.push(object),
        };

        let chosen = self.selection();
        if let Some(object) = chosen.and_then(|carrier| crate::outline::of_carrier(slide, carrier))
        {
            // Everything about it, unless a size is being chosen for it: the
            // call that states the size goes under the box, which is where
            // the line that would reproduce it goes, and two lines of words in
            // one place is neither.
            let detail = self.proposed.is_none();
            add(Outlined { focused: true, detail, nth: self.stacked, ..object });
        }
        let pointed = match self.held {
            Some(_) => None,
            None => self
                .pointer
                .map(|at| self.camera.world_at(at, self.viewport))
                .and_then(|world| self.press_target(world))
                .filter(|carrier| Some(*carrier) != chosen),
        };
        if let Some(object) = pointed.and_then(|carrier| crate::outline::of_carrier(slide, carrier))
        {
            // With nothing selected the thing pointed at is the subject, as it
            // is with the bounds showing: point at a thing, get its line.
            add(Outlined { pointed: true, detail: chosen.is_none(), ..object });
        }
        crate::outline::distinguish(&mut found);
        crate::outline::focus(&mut found);
        found
    }

    /// Draws a survey. The expensive half; see [`Session::outline_survey`].
    pub fn outline_scene(&self, named: &[crate::outline::Outlined]) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        let named = named.to_vec();

        if named.is_empty() {
            return None;
        }

        // The labels go through the layout engine, so they are set in the
        // deck's own face and measured the way everything else is.
        //
        // One of them gets its source expression, and just that one: six
        // expressions on a slide that names six is a wall of text rather than
        // a tool. Which one is the survey's to say (`Outlined::detail`), so
        // that a survey is the whole cache key: two surveys that are equal
        // must draw the same picture.

        // A label is a line of sixteen-point type, so this much of the page has
        // to be left for it. Without the lower clamp, anything placed near the
        // bottom -- a page number, most often -- had its label cut off by the
        // page edge, which is where a deck puts the one thing on every slide.
        let room = Abs::pt(22.0);
        let floor = (self.deck.page.height - room).max(Abs::ZERO);

        // A placement lays its content out in the space from its origin to the
        // page edge, so a label starting near the right edge has almost no
        // width and **wraps**: the ergodic deck's page number reported
        // `dy` / `-0.30` / `in` down three lines, half of it off the page.
        // Anchoring to the right instead gives it the whole page to lay out in,
        // and puts it where the object it labels already is.
        let room = Abs::inches(2.5);
        let page_width = self.deck.page.width;

        let mut labels = Content::new();
        let mut label = |at: Point, colour: Color, text: String| {
            let cramped = page_width - at.x < room;
            // Roughly how wide this label will be. Sixteen-point Arial averages
            // about eight and a half points a character over the mixture of
            // letters, digits and punctuation these labels are made of; the
            // real number is not known until layout has run, and the position
            // has to be chosen before it goes in.
            //
            // Over-estimating slides a long label further left than it needed
            // to go. Under-estimating makes it **wrap**, which is the failure
            // being avoided, so the guess leans high.
            let wants = Abs::pt(8.5 * text.chars().count() as f64);
            labels.push(Item::Placed {
                align: Align {
                    x: Some(if cramped { HAlign::Right } else { HAlign::Left }),
                    y: Some(VAlign::Top),
                },
                // Never off the *left* either. The radiometric title slide has
                // triangles that deliberately bleed past the page edge, and a
                // label put at its subject's left edge went with it.
                //
                // And never so far right that it has no room to lay out in. A
                // placement lays its content out in the space from its origin to
                // the page edge, so the source expression -- by some way the
                // longest thing here, and the whole point of the overlay --
                // wrapped for any object placed past about a quarter of the way
                // across. It was drawn only for the object under the pointer,
                // which is why ninety slides of reference images never caught
                // it: none of those tests has a pointer.
                dx: Relative::from(if cramped {
                    Abs::ZERO
                } else {
                    at.x.clamp(Abs::ZERO, (page_width - wants).max(Abs::ZERO))
                }),
                dy: Relative::from(at.y.clamp(Abs::ZERO, floor)),
                // On a plate. Sixteen-point type in one colour over a satellite
                // image is not readable, and the labels are most needed exactly
                // where the slide is busiest. The plate is a box *in the
                // content* rather than a rectangle added to the scene
                // afterwards, because a box lays out under its own body in one
                // pass -- adding it later would mean measuring the label, then
                // getting the draw order right, for the same picture.
                body: Content::from(vec![Item::Box {
                    width: None,
                    height: None,
                    fill: Some(Color::new(0.0, 0.0, 0.0, 0.72)),
                    stroke: None,
                    radius: Abs::pt(2.0),
                    inset: Abs::pt(2.0),
                    clip: false,
                    body: Content::from(vec![Item::Styled {
                        style: TextStyle {
                            size: Some(Abs::pt(16.0)),
                            fill: Some(colour),
                            bold: false,
                            italic: false,
                            ..self.deck.page.text.clone()
                        },
                        body: Content::from(vec![Item::Text { text, style: TextStyle::default() }]),
                    }]),
                }]),
                // Overlay furniture, not deck source.
                origin: None,
            });
        };

        for object in &named {
            // Above the box, so it does not cover what it names.
            let above = Point::new(object.bounds.min.x, object.bounds.min.y - Abs::pt(19.0));
            // Name, then the line of the deck that wrote it. That second half is
            // the difference between "this is in the wrong place" and knowing
            // which line to edit — on a slide built from a helper called six
            // times, the name alone does not say which call made this one (§66).
            //
            // An unnamed placement has nothing to call it, so the line stands on
            // its own: it is still the answer to "which one is this?".
            let title = match (&object.origin, object.hidden, object.name.is_empty()) {
                (Some(origin), _, true) => origin.to_string(),
                (Some(origin), false, false) => format!("{}   {origin}", object.name),
                (Some(origin), true, false) => format!("{} (hidden)   {origin}", object.name),
                (None, _, true) => String::new(),
                (None, false, false) => object.name.clone(),
                (None, true, false) => format!("{} (hidden)", object.name),
            };
            // Which of the things under the last click this is (§58b). On the
            // thing itself as well as in the list, because the eye is here.
            let title = match object.nth {
                Some((nth, of)) if title.is_empty() => format!("{nth} of {of}"),
                Some((nth, of)) => format!("{title}   {nth} of {of}"),
                None => title,
            };
            if !title.is_empty() {
                label(above, object.colour, title);
            }
            // And the offsets, in smaller type beside their own arrows. Not
            // for something merely pointed at while another thing is the
            // subject: that one is a box and a name, saying "this is what you
            // would get", and its arithmetic is for when it has been got.
            if let Some(placement) = &object.placement
                && (!object.pointed || object.detail)
            {
                // Everything else on the slide, so a leg's label can step along
                // its own leg rather than land on another object. Its own box
                // is not in the list: a label sitting on the thing it measures
                // is attributable, and one sitting on something else is the
                // problem being solved.
                //
                // Each box **plus the strip above it** where its own name goes.
                // Without that strip an offset label lands in exactly the place
                // a name wants, `spread` pushes the *name* down to make room,
                // and a name that has moved off its box is worse than an offset
                // label in an awkward place: it says the wrong object is there.
                let elsewhere: Vec<stage_core::Rect> = named
                    .iter()
                    .filter(|other| other.bounds != object.bounds)
                    .map(|other| {
                        stage_core::Rect::from_corners(
                            Point::new(other.bounds.min.x, other.bounds.min.y - Abs::pt(21.0)),
                            other.bounds.max,
                        )
                    })
                    .collect();
                for (_, at, text) in crate::outline::legs(placement, &elsewhere) {
                    label(at, object.colour, text);
                }
                // The line that would reproduce it, for the *one* object being
                // pointed at. Every object would be six expressions on a slide
                // that names six, which is a wall of text rather than a tool;
                // the one under the hand is the one being asked about.
                if object.detail {
                    label(
                        Point::new(object.bounds.min.x, object.bounds.max.y + Abs::pt(4.0)),
                        object.colour,
                        // And how big it turned out. The overlay has always
                        // known -- it draws the box -- and never said, which
                        // left "how wide did that figure end up?" answerable
                        // only by exporting a PDF and measuring it. A figure
                        // that fits its contents has no width in the source at
                        // all, so this is the only place the number exists.
                        // The line, the size the deck *stated* if it stated
                        // one, and the size it actually came out. The last is
                        // in brackets because it is a measurement rather than
                        // something to edit: for anything that fits its
                        // contents it is the only size there is, and for a
                        // stated one it is the check that the number did what
                        // was meant.
                        format!(
                            "{}{}    ({:.2} x {:.2} in)",
                            crate::outline::expression(placement),
                            crate::outline::size_expression(object.sizing.as_ref()),
                            crate::outline::shown(object.bounds.width()),
                            crate::outline::shown(object.bounds.height()),
                        ),
                    );
                    // And *when* it is there. The overlay has only ever
                    // answered questions about the step showing now, and "which
                    // step does this appear at?" was left to stepping through
                    // and watching -- which is exactly the guess-and-look loop
                    // the rest of this replaces.
                    //
                    // Its own line rather than appended to that one. Together
                    // they run to about a hundred and thirty characters, which
                    // at sixteen points is fourteen inches: on a sixteen-inch
                    // page, anything not placed hard against the left edge
                    // **wraps**, and a wrapped label is the failure
                    // `no_label_wraps` exists for.
                    if let Some(phrase) = self.steps_of(&object.name) {
                        label(
                            Point::new(object.bounds.min.x, object.bounds.max.y + Abs::pt(26.0)),
                            object.colour,
                            phrase,
                        );
                    }
                }
            }
        }

        let page = stage_doc::Page { fill: None, ..self.deck.page.clone() };
        let mut scene = self.deck.with_fonts(|fonts| {
            let mut assets = stage_layout::NoAssets;
            stage_layout::render(&labels, &page, fonts, &mut assets).slides.into_iter().next()
        })??;

        // Labels first: they are laid out at their preferred positions, then
        // nudged apart where two landed in the same place.
        crate::outline::spread(&mut scene, floor);

        // Then the geometry, into the same scene: the box, and the arithmetic
        // that put it there. Stroked rather than filled, so what they are
        // around stays readable underneath.
        let root = scene.add_group(None);
        for object in &named {
            let paint = stage_core::paint::Paint::solid(object.colour);
            scene.add_shape(
                Some(root),
                stage_scene::Shape::stroked(
                    stage_core::Path::rect(object.bounds),
                    stage_core::stroke::Stroke::new(Abs::pt(1.5)),
                    paint,
                ),
            );
            // Where an edge can be grabbed to choose a size. Only on the
            // object being pointed at, and only where the deck states a size --
            // which is exactly when the drag would do something. A capability
            // nobody can see is one nobody uses, and marking every object's
            // edges would put ticks on things that cannot be resized.
            if object.focused
                && let Some(sizing) = &object.sizing
            {
                let middle = |a: Abs, b: Abs| (a + b) / 2.0;
                let arm = Abs::pt(7.0);
                let mut ticks = stage_core::Path::builder();
                if sizing.width.is_some() {
                    let y = middle(object.bounds.min.y, object.bounds.max.y);
                    ticks.move_to(Point::new(object.bounds.max.x, y - arm));
                    ticks.line_to(Point::new(object.bounds.max.x, y + arm));
                }
                if sizing.height.is_some() {
                    let x = middle(object.bounds.min.x, object.bounds.max.x);
                    ticks.move_to(Point::new(x - arm, object.bounds.max.y));
                    ticks.line_to(Point::new(x + arm, object.bounds.max.y));
                }
                let path = ticks.finish();
                if !path.is_empty() {
                    scene.add_shape(
                        Some(root),
                        stage_scene::Shape::stroked(
                            path,
                            // Thicker than the box it sits on: a handle is
                            // something to aim at.
                            stage_core::stroke::Stroke::new(Abs::pt(3.0)),
                            paint,
                        ),
                    );
                }
            }

            let Some(placement) = &object.placement else { continue };
            if object.pointed && !object.detail {
                continue;
            }
            // Thinner than the box: the arrows are annotation on the annotation,
            // and a slide that names six objects would otherwise be a thicket.
            let thin = stage_core::stroke::Stroke::new(Abs::pt(0.75));
            for (path, _, _) in crate::outline::legs(placement, &[]) {
                scene.add_shape(Some(root), stage_scene::Shape::stroked(path, thin, paint));
            }
            scene.add_shape(
                Some(root),
                stage_scene::Shape::stroked(
                    crate::outline::anchor_mark(placement.anchor),
                    thin,
                    paint,
                ),
            );
        }
        Some(scene)
    }

    /// A scene drawing the lines a gesture has snapped to.
    ///
    /// Thin, dimmer than the ruler, and spanning the page, because the point is
    /// to show *what is now aligned with what* — a line that stopped at the two
    /// objects would leave the reader working out which pair it meant.
    ///
    /// Named, because "aligned with something" is half an answer: `ratio left`
    /// is the whole one.
    pub fn guide_scene(&self) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        if self.snapped.is_empty() {
            return None;
        }
        let page = Size::new(self.deck.page.width, self.deck.page.height);

        let mut labels = Content::new();
        for (axis, at, what) in &self.snapped {
            // At the far end of the line, where there is least likely to be
            // anything: a guide runs through what it is aligning.
            let (x, y) = match axis {
                crate::outline::Axis::X => (*at + Abs::pt(3.0), page.height - Abs::pt(20.0)),
                crate::outline::Axis::Y => (Abs::pt(4.0), *at + Abs::pt(3.0)),
            };
            labels.push(Item::Placed {
                align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
                dx: Relative::from(x.max(Abs::ZERO)),
                dy: Relative::from(y.max(Abs::ZERO)),
                body: Content::from(vec![Item::Box {
                    width: None,
                    height: None,
                    fill: Some(Color::new(0.0, 0.0, 0.0, 0.72)),
                    stroke: None,
                    radius: Abs::pt(2.0),
                    inset: Abs::pt(2.0),
                    clip: false,
                    body: Content::from(vec![Item::Styled {
                        style: TextStyle {
                            size: Some(Abs::pt(14.0)),
                            fill: Some(GUIDE),
                            bold: false,
                            italic: false,
                            ..self.deck.page.text.clone()
                        },
                        body: Content::from(vec![Item::Text {
                            text: what.clone(),
                            style: TextStyle::default(),
                        }]),
                    }]),
                }]),
                origin: None,
            });
        }

        let blank = stage_doc::Page { fill: None, ..self.deck.page.clone() };
        let mut scene = self.deck.with_fonts(|fonts| {
            let mut assets = stage_layout::NoAssets;
            stage_layout::render(&labels, &blank, fonts, &mut assets).slides.into_iter().next()
        })??;

        let root = scene.add_group(None);
        let mut path = stage_core::Path::builder();
        for (axis, at, _) in &self.snapped {
            match axis {
                crate::outline::Axis::X => {
                    path.move_to(Point::new(*at, Abs::ZERO));
                    path.line_to(Point::new(*at, page.height));
                }
                crate::outline::Axis::Y => {
                    path.move_to(Point::new(Abs::ZERO, *at));
                    path.line_to(Point::new(page.width, *at));
                }
            }
        }
        scene.add_shape(
            Some(root),
            stage_scene::Shape::stroked(
                path.finish(),
                stage_core::stroke::Stroke::new(Abs::pt(1.0)),
                stage_core::paint::Paint::solid(GUIDE),
            ),
        );
        Some(scene)
    }

    /// A scene drawing a size being chosen by eye.
    ///
    /// A **dashed** outline, deliberately: a solid one would look like the
    /// object at its new size, and the object is not at its new size. A width
    /// is a layout input, re-laying a slide out is a compile step this runtime
    /// does not have, and a figure that appeared to reflow here would be
    /// showing something a rebuild might not produce.
    ///
    /// So it is a ghost and a number: this is the size you are choosing, and
    /// this is what to type.
    pub fn proposal_scene(&self) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        let (ghost, call) = self.proposed.as_ref()?;
        let labels = Content::from(vec![Item::Placed {
            align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
            dx: Relative::from(ghost.min.x),
            dy: Relative::from((ghost.max.y + Abs::pt(4.0)).max(Abs::ZERO)),
            body: Content::from(vec![Item::Box {
                width: None,
                height: None,
                fill: Some(Color::new(0.0, 0.0, 0.0, 0.72)),
                stroke: None,
                radius: Abs::pt(2.0),
                inset: Abs::pt(2.0),
                clip: false,
                body: Content::from(vec![Item::Styled {
                    style: TextStyle {
                        size: Some(Abs::pt(16.0)),
                        fill: Some(RULER),
                        bold: false,
                        italic: false,
                        ..self.deck.page.text.clone()
                    },
                    body: Content::from(vec![Item::Text {
                        text: call.clone(),
                        style: TextStyle::default(),
                    }]),
                }]),
            }]),
            origin: None,
        }]);

        let page = stage_doc::Page { fill: None, ..self.deck.page.clone() };
        let mut scene = self.deck.with_fonts(|fonts| {
            let mut assets = stage_layout::NoAssets;
            stage_layout::render(&labels, &page, fonts, &mut assets).slides.into_iter().next()
        })??;

        let root = scene.add_group(None);
        let paint = stage_core::paint::Paint::solid(RULER);
        // Dashes drawn as four separate runs along each edge, because a stroke
        // here has no dash pattern and inventing one in the renderer for a
        // developer tool would be the wrong place to put it.
        let mut path = stage_core::Path::builder();
        let dash = Abs::pt(6.0);
        let gap = Abs::pt(4.0);
        let mut along = |from: Point, to: Point| {
            let span = ((to.x - from.x).to_pt()).hypot((to.y - from.y).to_pt());
            if span <= 0.0 {
                return;
            }
            let (ux, uy) = ((to.x - from.x) / span, (to.y - from.y) / span);
            let mut at = 0.0;
            while at < span {
                let end = (at + dash.to_pt()).min(span);
                path.move_to(Point::new(from.x + ux * at, from.y + uy * at));
                path.line_to(Point::new(from.x + ux * end, from.y + uy * end));
                at = end + gap.to_pt();
            }
        };
        let (a, b) = (ghost.min, ghost.max);
        along(a, Point::new(b.x, a.y));
        along(Point::new(b.x, a.y), b);
        along(b, Point::new(a.x, b.y));
        along(Point::new(a.x, b.y), a);

        scene.add_shape(
            Some(root),
            stage_scene::Shape::stroked(
                path.finish(),
                stage_core::stroke::Stroke::new(Abs::pt(1.25)),
                paint,
            ),
        );
        Some(scene)
    }

    /// A scene drawing the standing measurement (§58).
    ///
    /// In **world** space, like the bounds outlines and for the same reason: a
    /// measurement belongs to the thing it was taken across, so it is carried
    /// by the camera rather than pinned to the screen.
    ///
    /// The same visual language as a placement's offset — an L, an arrow per
    /// axis, a label per axis — because it is the same quantity. What the
    /// bounds overlay shows is the offset an author *wrote*; this is the one
    /// they want, and the two should be legibly the same kind of thing.
    pub fn measurement(&self) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        let (from, to) = self.ruler.as_ref()?;
        let offset = (to.at.x - from.at.x, to.at.y - from.at.y);
        // A measurement of nothing is a click, not a measurement.
        if offset.0.to_pt().abs() < 1.0 && offset.1.to_pt().abs() < 1.0 {
            return None;
        }
        // A ruler is not a placement, so its sides are the ones that make its
        // arrows point the way the hand drew them.
        let placement = stage_scene::Placement {
            anchor: from.at,
            offset,
            from: (stage_scene::Side::Start, stage_scene::Side::Start),
        };
        let legs = crate::outline::legs(&placement, &[]);

        let mut labels = Content::new();
        let mut label = |at: Point, text: String| {
            labels.push(Item::Placed {
                align: Align { x: Some(HAlign::Left), y: Some(VAlign::Top) },
                dx: Relative::from(at.x),
                dy: Relative::from(at.y.max(Abs::ZERO)),
                body: Content::from(vec![Item::Box {
                    width: None,
                    height: None,
                    fill: Some(Color::new(0.0, 0.0, 0.0, 0.72)),
                    stroke: None,
                    radius: Abs::pt(2.0),
                    inset: Abs::pt(2.0),
                    clip: false,
                    body: Content::from(vec![Item::Styled {
                        style: TextStyle {
                            size: Some(Abs::pt(16.0)),
                            fill: Some(RULER),
                            bold: false,
                            italic: false,
                            ..self.deck.page.text.clone()
                        },
                        body: Content::from(vec![Item::Text { text, style: TextStyle::default() }]),
                    }]),
                }]),
                origin: None,
            });
        };

        for (_, at, text) in &legs {
            label(*at, text.clone());
        }
        // What each end is, when it snapped to something. Without this the
        // numbers are true and unquotable: an author needs to know a
        // measurement ran from the page's left edge rather than from near it.
        for (end, at) in [(from, from.at), (to, to.at)] {
            if let Some(what) = &end.what {
                label(Point::new(at.x + Abs::pt(6.0), at.y - Abs::pt(20.0)), what.clone());
            }
        }

        let page = stage_doc::Page { fill: None, ..self.deck.page.clone() };
        let mut scene = self.deck.with_fonts(|fonts| {
            let mut assets = stage_layout::NoAssets;
            stage_layout::render(&labels, &page, fonts, &mut assets).slides.into_iter().next()
        })??;

        let root = scene.add_group(None);
        let paint = stage_core::paint::Paint::solid(RULER);
        let thin = stage_core::stroke::Stroke::new(Abs::pt(0.75));
        for (path, _, _) in legs {
            scene.add_shape(Some(root), stage_scene::Shape::stroked(path, thin, paint));
        }
        for end in [from, to] {
            scene.add_shape(
                Some(root),
                stage_scene::Shape::stroked(crate::outline::anchor_mark(end.at), thin, paint),
            );
        }
        Some(scene)
    }

    /// The figure being examined closely, if any, and how large it is decoded.
    ///
    /// For a debug overlay (§58) and for a test: this is the largest single
    /// thing the runtime holds, and being able to ask whether it is held is how
    /// "the memory comes back when the camera pulls out" is checked rather than
    /// asserted.
    pub fn examining(&self) -> Option<(stage_core::ResourceId, usize)> {
        self.examined.as_ref().map(|(id, image)| (*id, image.pixels.len()))
    }

    /// The transform for drawing the current slide at a device scale.
    pub fn view(&self, device_scale: f64) -> Transform {
        Transform::uniform_scale(device_scale).pre_concat(self.camera.view(self.viewport))
    }

    /// The same, through a device transform that is more than a scale: where
    /// a fit has put the page in the window ([`crate::fit::Placement::device`]).
    pub fn view_onto(&self, device: Transform) -> Transform {
        device.pre_concat(self.camera.view(self.viewport))
    }

    /// How the slide is fitted to the window.
    #[must_use]
    pub fn fit(&self) -> crate::fit::Fit {
        self.fit
    }

    /// Sets how the slide is fitted to the window, saying nothing: for opening
    /// as a deck or a `resume:` line asked. A key goes through
    /// [`Action::FitSlide`], which announces it.
    pub fn set_fit(&mut self, fit: crate::fit::Fit) {
        if fit != self.fit {
            self.fit = fit;
            self.dirty = true;
        }
    }

    /// Whether a slide change leaves the camera where it was.
    #[must_use]
    pub fn keeps_view(&self) -> bool {
        self.keep_view
    }

    /// Sets whether a slide change leaves the camera where it was. As
    /// [`Session::set_fit`]: for opening, and silent.
    pub fn set_keep_view(&mut self, keep: bool) {
        self.keep_view = keep;
    }

    /// Takes the link the presenter clicked, if any.
    ///
    /// Taken rather than read, so one click follows one link.
    pub fn take_activated(&mut self) -> Option<String> {
        self.activated.take()
    }

    /// Whether a point in viewport units is over a link.
    ///
    /// For hover feedback, and for a test to ask what a click would do without
    /// opening anything.
    pub fn link_at(&self, at: Point) -> Option<&Link> {
        let world = self.camera.world_at(at, self.viewport);
        self.deck.slide(self.slide)?.link_at(world)
    }

    /// The most recent action that named something the slide does not contain.
    pub fn take_unresolved(&mut self) -> Option<Action> {
        self.unresolved.take()
    }
}

/// Which end of a slide's states to land on when arriving at it.
///
/// Going back from the first state of a slide lands on the *last* state of the
/// one before, so that back-then-forward returns the presenter where they were
/// instead of skipping everything that slide built up. Every other way of
/// reaching a slide starts at its first state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    /// The slide as written.
    First,
    /// The slide with every step applied.
    Last,
}

/// What colour to clear the frame to.
///
/// A document that says `set page(fill: ...)` means it; a document that says
/// nothing gets the caller's choice.
fn session_background(deck: &Compiled, options: &Options) -> Color {
    deck.page.fill.unwrap_or(options.background)
}

/// Whether a camera action should be eased rather than applied at once.
///
/// Zoom and pan come from a wheel or a hand and must track it: easing them puts
/// the camera behind the pointer, which reads as lag, not as smoothness.
/// Framing an object and returning to the whole slide are *destinations*, and
/// jumping to a destination loses the sense of where it sits relative to what
/// was on screen — which is the whole reason §19 exists.
fn animates(action: &Action) -> bool {
    matches!(
        action,
        Action::FocusOn(_) | Action::ResetCamera | Action::FocusNext | Action::FocusPrevious
    )
}

/// The bounds of a named object on a slide, for [`Action::FocusOn`].
///
/// §19's semantic targeting, resolved: the framing comes from the object's
/// bounds, so it follows the object when the object moves. Nothing about the
/// camera is written down in the source.
///
/// Returns `None` for a name the slide does not carry, which `control::apply`
/// turns into `Applied::Unresolved` rather than a silent no-op — a name that
/// used to exist and no longer does should say so (§34).
fn bounds_of(scene: &stage_scene::Scene, name: &stage_core::Name) -> Option<stage_core::Rect> {
    let id = scene.find(name)?;
    let bounds = scene.world_bounds(id);
    // A node with no extent — an empty group, a zero-width rule — would frame
    // as an infinite zoom. `Camera::focus` guards it too; refusing here means
    // the caller is told the target was unusable rather than silently framed
    // on nothing.
    if bounds.width() > stage_core::Abs::ZERO && bounds.height() > stage_core::Abs::ZERO {
        Some(bounds)
    } else {
        None
    }
}

/// How the presentation window should open.
#[derive(Clone, Debug)]
pub struct Options {
    /// The window title.
    pub title: String,
    /// The initial client size in logical pixels.
    pub size: (u32, u32),
    /// The colour behind the page.
    pub background: Color,
    /// External programs to run for the length of the presentation (§23).
    pub programs: Vec<Program>,
    /// Where to open, as a slide and a step, both counted from one.
    ///
    /// For the loop an author is actually in: change a line, rebuild, and come
    /// back to the slide being worked on rather than to the title. §58 calls
    /// this source reload; for a deck that is a *program* it is
    /// rebuild-and-replace, and this is the "open there" half (§15b).
    ///
    /// Out of range is clamped rather than refused: a slide deleted between one
    /// build and the next should land the presenter on the last slide, not on
    /// an error.
    pub at: Option<(usize, usize)>,
    /// Which developer overlays to start with showing.
    ///
    /// Part of resuming rather than a preference: an author rebuilding in the
    /// middle of nudging a figure had them on a second ago, and pressing the
    /// keys again after every build is exactly the friction the reopen exists
    /// to remove. All of them, not the one that happened to be implemented
    /// first — see [`Overlays`].
    pub overlays: Overlays,
    /// Whether a watcher is driving this run (§58).
    ///
    /// The other half of source reload, and the half that makes it feel like
    /// reload rather than like restarting. `stage watch` rebuilds in the
    /// background while the window is up, and with this on three things change:
    ///
    /// - the window is built **hidden** and appears only once it has a finished
    ///   frame in it, so a replacement can be assembled behind the one already
    ///   showing;
    /// - `ready` is printed when that happens, which is how the watcher knows
    ///   the new window is up and the old one can go;
    /// - orders are taken on standard input — `where?` and `quit`, see
    ///   [`crate::orders`].
    ///
    /// What an author does is save the file. Nothing closes, and nothing
    /// flashes.
    ///
    /// Off unless asked for, and asked for only by `watch`. A window that
    /// vanished by itself in the middle of a talk would be much worse than one
    /// that had to be closed — and a presentation that took instructions from
    /// whatever was typed at a terminal would be worse still.
    pub reload: bool,
    /// Present through the software rasterizer rather than through Direct3D.
    ///
    /// Off by default, which is the flip this field records: the GPU backend
    /// draws every state of both example decks with nothing declined, agrees
    /// with the software renderer within the multisample bound on every state
    /// and in ten camera poses, is roughly thirty times faster, presents
    /// through a swapchain, chooses its adapter (ADR-0016), and falls back by
    /// itself when a device is lost mid-talk. The condition the old default
    /// named — "when somebody has actually presented a talk on the other one"
    /// — has been met, so this is now the opt-*out*.
    ///
    /// The software renderer stays the correctness reference (§64) and is what
    /// every committed reference image is made with, which is why asking for it
    /// deliberately has to remain possible: comparing the two backends on a
    /// real deck is how a disagreement gets found.
    ///
    /// A machine that cannot make a GPU device falls back rather than refusing
    /// to open: a presenter ten minutes before a talk needs the deck, not a
    /// diagnosis. It says so on the way up — see [`crate::backends::InSoftware`]
    /// — because a renderer nobody chose and nobody announced is the failure
    /// ADR-0016 was written about.
    pub software: bool,
    /// Which graphics adapter to present on: an index, or part of a name.
    ///
    /// `None` takes the card the policy chooses, which is the one with the most
    /// memory of its own. This exists for the two cases the policy cannot know
    /// about -- a developer comparing what two cards draw, and a machine where
    /// the automatic choice is wrong for a reason outside this project.
    ///
    /// Naming a card that is not here is an error rather than a substitution,
    /// and falls back to the software renderer with a message saying what the
    /// machine does have. Presenting on a different card than the one asked for
    /// would be answering the question with a lie.
    ///
    /// Ignored under [`Options::software`]: the software renderer draws on the
    /// processor and has nothing to choose between.
    pub adapter: Option<String>,
    /// Give a talk rather than build one: refuse every authoring key (§22).
    ///
    /// Everything this runtime can do for an *author* — outline the named
    /// objects, drag one and read its offset back, measure, inspect, grid,
    /// search the deck, the developer overlay — is a hazard in front of an
    /// audience, and a hazard of a particular kind: a presenter who triggers
    /// one by accident cannot undo it while a room watches. A stray `b` labels
    /// every box on the slide; a mis-hit drag *moves a figure* and leaves it
    /// moved.
    ///
    /// With this set they are not merely ignored, they are **gone**: the
    /// bindings are removed, so the keys do nothing and the help overlay stops
    /// offering them, and the actions are refused as well, because a drag
    /// arrives from the mouse without passing a binding.
    ///
    /// Navigating, the camera, links, video, fullscreen, help and quit all
    /// stay. A talk is not made safer by being unable to zoom into a figure —
    /// that is what the camera is for (§18).
    pub present: bool,
    /// How the slide is fitted to the window when nothing says otherwise: what
    /// the *deck* asked for (`Deck::fit`), or the default.
    ///
    /// Kept apart from [`Options::fit_now`] because the `resume:` line needs
    /// both: it carries a fit only when the presenter has moved away from this
    /// one, which is the rule the camera follows against a state's own view.
    pub fit: crate::fit::Fit,
    /// How it is fitted *now*, when a `resume:` line or a flag said (`--fit`).
    pub fit_now: Option<crate::fit::Fit>,
    /// Whether a slide change keeps the camera, as the deck asked: yes
    /// unless it said `Deck::reset_view`. See [`Action::ToggleKeepView`].
    pub keep_view: bool,
    /// And as a `resume:` line or a flag said (`--view keep`, `--view reset`).
    pub keep_view_now: Option<bool>,
    /// Where to put the window, as `(x, y, width, height)` in screen pixels.
    ///
    /// Part of resuming, like `at` and `bounds`. A reload loop that reopened the
    /// window wherever Windows felt like putting it would make the eye find it
    /// again after every save, which is most of the reason a reload can feel
    /// worse than pressing a key.
    pub window: Option<(i32, i32, u32, u32)>,
    /// Where to put the camera, as zoom and centre in inches.
    ///
    /// Likewise. Rebuilding while zoomed into a figure and landing on the whole
    /// slide means finding it again every time.
    pub camera: Option<(f64, f64, f64)>,
    /// Where to point each named pane (§19b), in the pane's own coordinates.
    ///
    /// Likewise again, and the case the reload loop was missing: a pane driven
    /// by a *step* comes back because entering the state reapplies it, so only
    /// the views an author moved **by hand** were being lost — which is exactly
    /// the ones they had just spent a minute finding. Applied after the slide
    /// and step, because entering a state sets every pane and would otherwise
    /// overwrite what is being restored.
    pub panes: Vec<crate::panes::PaneLook>,
    /// Where to put each named blend's mix (§19c).
    ///
    /// Likewise, and the last thing the reload loop was losing: a blend a
    /// *step* dissolves comes back because entering the state reapplies it, so
    /// only the mixes an author scrubbed **by hand** were being lost. Applied
    /// after the slide and step, for the same reason the panes are.
    pub blends: Vec<crate::blends::BlendLook>,
    /// What part of each plot a hand left showing (§25). See
    /// [`crate::plots::PlotLook`].
    pub plots: Vec<crate::plots::PlotLook>,
    /// The light on the pointer, if the last run was left with it on (§18b).
    pub spotlight: Option<crate::spotlight::SpotLook>,
    /// What had been moved by hand when the last run was left (§58b).
    ///
    /// Put back wherever the deck still says what it said then, and never
    /// under `--present`: a talk shows the deck. See
    /// [`crate::arrange::MovedLook`].
    pub moved: Vec<crate::arrange::MovedLook>,
    /// Whether the window should take the keyboard when it opens.
    ///
    /// True for a window somebody asked for, which is nearly all of them: you
    /// typed a command, and the thing you typed it for should be in front of
    /// you.
    ///
    /// False for one half of a reload loop, and only when the deck being
    /// replaced did not have the keyboard either. An author writing a deck in
    /// an editor beside the presentation is **typing**, and a rebuilt deck that
    /// takes the focus on every save makes the editor unusable — the next
    /// keystroke lands in the presentation, and getting back means reaching for
    /// the mouse. Carried across the handover rather than assumed, because the
    /// other case is real too: somebody driving the deck with the arrow keys
    /// should still be driving it after a save.
    pub focused: bool,
    /// Whether the window opens covering its monitor.
    ///
    /// What `--fullscreen` on a `resume:` line asks for, and what `F` does
    /// during a talk. [`Options::window`] beside it is still the rectangle the
    /// window has when fullscreen is left.
    pub fullscreen: bool,
    /// The deck's own crosshair (`Deck::crosshair`): the pointer over joined
    /// plots, and its twins, drawn from this look instead of the system's
    /// pointer, on either system. `None` copies the system's.
    pub crosshair: Option<stage_platform::CrosshairLook>,
    /// The deck's own regular pointer (`Deck::pointer`): the arrow over the
    /// slide wherever the pointer is not hidden or a crosshair, drawn from this
    /// look instead of the system's, on either system. `None` is the system's.
    pub pointer: Option<stage_platform::PointerLook>,
}

/// How much of the inch grid is showing. `shift-B` steps through them in this
/// order and round again.
///
/// The page's edge alone is its own step because it answers a question of its
/// own: zoomed into a figure, *where does the slide end?* -- without the lines
/// and numbers that are for measuring, and that cover what is being looked at.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Grid {
    /// None of it.
    #[default]
    Off,
    /// The lines an inch apart, finer as the camera comes in, their numbers
    /// along the edges, and the page's edge.
    Ruled,
    /// The page's edge, and nothing else.
    Edge,
}

impl Grid {
    /// What the next press of `shift-B` shows.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Ruled,
            Self::Ruled => Self::Edge,
            Self::Edge => Self::Off,
        }
    }
}

/// Which developer overlays are showing.
///
/// One place, because there is only one question: *what was on screen that a
/// presenter would have to switch back on?* The first five of them were not
/// collected before, and the consequence was the bug this exists to fix — the
/// bounds outlines came back after a rebuild and the inch grid did not, for no
/// reason beyond `--bounds` having been the first one anybody wanted back.
///
/// It sits in three structures at once, which is the point:
///
/// - [`Options`], as what to switch on when a window opens,
/// - [`LeftAt`], as what was on when it closed,
/// - [`Resume`], as what a command line asked for.
///
/// So a sixth overlay is a field here, a line in [`Overlays::parse`], a line in
/// [`Overlays::arguments`] and a line in each of the two [`Session`] halves —
/// and nothing in the three structures above, none of their call sites, and
/// nothing in `watch`, which passes the line back without reading it.
///
/// Every field is off by default and absence means off, so a hand-written
/// `--at 7` disturbs nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Overlays {
    /// `B`: named objects outlined, with their anchors and offsets (§41).
    pub bounds: bool,
    /// `shift-B`: the inch grid over the page, or the page's edge alone.
    pub grid: Grid,
    /// `D`: the developer overlay — frame cost, camera, resources, input.
    pub debug: bool,
    /// `F1`: the list of keys.
    pub keys: bool,
    /// `i`: the scene report for whatever is under the pointer.
    pub inspect: bool,
    /// `ctrl-e`: the slide is being arranged by hand (§58b).
    ///
    /// The mode, not what was moved in it: that travels as `--moved`, and
    /// comes back whether or not the mode does.
    pub arrange: bool,
}

impl Overlays {
    /// Reads the flags off a command line.
    ///
    /// Anything else on the line is ignored rather than refused, for the reason
    /// [`Resume::parse`] gives: these arrive mixed in with a deck's own
    /// arguments.
    #[must_use]
    pub fn parse(arguments: &[String]) -> Self {
        let has = |flag: &str| arguments.iter().any(|argument| argument == flag);
        Self {
            bounds: has("--bounds"),
            grid: if has("--grid") {
                Grid::Ruled
            } else if has("--page-edge") {
                Grid::Edge
            } else {
                Grid::Off
            },
            debug: has("--debug"),
            keys: has("--keys"),
            inspect: has("--inspect"),
            arrange: has("--arrange"),
        }
    }

    /// The flags that would switch these on again, each with a leading space.
    ///
    /// Empty when nothing is showing, which is the ordinary case and keeps the
    /// resume line short enough to read.
    #[must_use]
    pub fn arguments(&self) -> String {
        let mut out = String::new();
        for (on, flag) in [
            (self.bounds, "--bounds"),
            (self.grid == Grid::Ruled, "--grid"),
            (self.grid == Grid::Edge, "--page-edge"),
            (self.debug, "--debug"),
            (self.keys, "--keys"),
            (self.inspect, "--inspect"),
            (self.arrange, "--arrange"),
        ] {
            if on {
                out.push(' ');
                out.push_str(flag);
            }
        }
        out
    }

    /// Whether any of them is showing.
    #[must_use]
    pub fn any(&self) -> bool {
        *self != Self::default()
    }

    /// These overlays, or none of them when the deck is being *presented*.
    ///
    /// Both can be on one command line: a reload loop passes the overlays back
    /// verbatim (§58) and somebody adds `--present` before walking to the
    /// podium. `--present` wins, because it is the one being asked for
    /// deliberately at that moment, and because it removes every authoring key
    /// — so an overlay that survived it would be stuck on in front of an
    /// audience with no way to take it down.
    ///
    /// A function rather than an `if` inside [`run`] so that the rule can be
    /// tested without a window, and so it is stated once for all of them rather
    /// than once for whichever one was implemented first.
    #[must_use]
    pub fn unless_presenting(&self, presenting: bool) -> Self {
        if presenting { Self::default() } else { *self }
    }
}

/// Where a run was when it ended, in the form that would resume it.
///
/// Returned rather than written anywhere: a file beside the executable would be
/// state this program does not otherwise keep, and a shell can read a line.
/// Not `Copy`: it carries the adapter's name, which is a `String`. Cloning one
/// happens twice per run at most.
#[derive(Clone, PartialEq, Debug)]
pub struct LeftAt {
    /// The slide, counted from one.
    pub slide: usize,
    /// The step within it, counted from one.
    pub step: usize,
    /// Which developer overlays were showing.
    pub overlays: Overlays,
    /// The camera, as zoom and centre in inches.
    pub camera: (f64, f64, f64),
    /// Where the camera rests on this state, in the same units.
    ///
    /// What [`LeftAt::arguments`] compares against to decide whether the camera
    /// is worth carrying. A comparison against zoom 1 was the first attempt and
    /// dropped a *pan* at 1x, which is a camera somebody had moved deliberately
    /// and had to move again after every save.
    pub home: (f64, f64, f64),
    /// Whether the run was drawing in software. See [`Options::software`].
    pub software: bool,
    /// Which adapter it was asked for, if one was named.
    ///
    /// ADR-0016: a card chosen on the command line has to survive a rebuild, or
    /// a reload loop quietly moves the talk onto the other one.
    pub adapter: Option<String>,
    /// Whether it was refusing the authoring keys. See [`Options::present`].
    pub present: bool,
    /// How the slide was fitted to the window, if not as the deck opens.
    pub fit: Option<crate::fit::Fit>,
    /// Whether a slide change kept the camera, if not as the deck opens.
    pub keep_view: Option<bool>,
    /// Where each moved pane was looking (§19b).
    ///
    /// Empty on a deck with no panes, and on one whose panes nobody touched —
    /// which is the common case, and keeps the common line short for the same
    /// reason the camera is left out at rest.
    pub panes: Vec<crate::panes::PaneLook>,
    /// Where each hand-scrubbed blend was left (§19c).
    pub blends: Vec<crate::blends::BlendLook>,
    /// What part of each plot a hand left showing (§25). See
    /// [`crate::plots::PlotLook`].
    pub plots: Vec<crate::plots::PlotLook>,
    /// The light on the pointer, if it was on (§18b).
    pub spotlight: Option<crate::spotlight::SpotLook>,
    /// Everything that had been moved by hand (§58b).
    pub moved: Vec<crate::arrange::MovedLook>,
    /// Where the window was, as `(x, y, width, height)` in screen pixels.
    ///
    /// For a window that was fullscreen, where it would have come *back* to.
    pub window: Option<(i32, i32, u32, u32)>,
    /// Whether the window was covering its monitor.
    ///
    /// Beside the rectangle rather than instead of it: the next run opens the
    /// window where it was and then makes it fullscreen, so leaving fullscreen
    /// there gives the same window back as leaving it here would have.
    pub fullscreen: bool,
    /// Whether the presentation had the keyboard.
    ///
    /// Part of where a run was, like the slide and the camera, and for the same
    /// reason: a handover that changed it would move the keyboard out from
    /// under whoever was using it. See [`Options::focused`].
    pub focused: bool,
    /// Whether it ended because a watcher said so, rather than because somebody
    /// closed the window.
    ///
    /// The distinction is what lets `watch` stop when the window is closed and
    /// carry on when it replaces the deck itself: from inside, both are the
    /// frame loop ending. The runtime does not act on it — starting a new
    /// process is not a thing a frame loop should be doing, and the whole point
    /// of reporting where it was left is that something else acts on it.
    pub reload: bool,
    /// Why the run ended, when it ended badly.
    ///
    /// `None` is a talk that finished the way talks finish: the window was
    /// closed, or a watcher asked for the deck to be replaced.
    ///
    /// # Why a failure comes back as a position and not as an error
    ///
    /// Because the position is still the answer. A renderer that has failed
    /// every frame for a second is a reason to stop, and a presenter or an
    /// author who has just lost their window wants the same two lines they get
    /// every other time -- `left at 7.3` and a `resume:` that would put them
    /// back there. Returning `Err` alone threw those away at exactly the moment
    /// they were most wanted, and made the failure the one way out of a talk
    /// that a rebuild could not recover from.
    ///
    /// The caller decides what it means. `driver::present` prints the position
    /// as usual and exits non-zero when this is set; the watch loop is not
    /// looking at it at all, and its deck simply comes back.
    pub failed: Option<String>,
}

/// Where a run was asked to start, read off a command line.
///
/// The other end of [`LeftAt::arguments`]. Together they are the reload loop:
/// a deck prints what would reopen it, something feeds that back, and this
/// turns it into where to open. They are a pair, so they are next to each
/// other and a test drives one into the other.
///
/// Every field is optional and every one is *ignored* when absent, so a partial
/// or hand-written line works. Somebody typing `--at 7` wants slide seven and
/// nothing else disturbed.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Resume {
    /// The slide and step to open at, both counted from one.
    pub at: Option<(usize, usize)>,
    /// Which developer overlays start showing.
    pub overlays: Overlays,
    /// The camera, as zoom and centre in inches.
    pub camera: Option<(f64, f64, f64)>,
    /// Where to put the window, as `(x, y, width, height)`.
    pub window: Option<(i32, i32, u32, u32)>,
    /// Whether to open covering the monitor. See [`Options::fullscreen`].
    pub fullscreen: bool,
    /// Whether to open without taking the keyboard. See [`Options::focused`].
    ///
    /// Stated the negative way round because the default has to be *taking* it:
    /// a line typed by hand, and the first window of a reload loop, are both
    /// windows somebody asked for.
    pub unfocused: bool,
    /// Whether a watcher is driving this run (§58).
    pub reload: bool,
    /// Draw in software rather than through Direct3D. See [`Options::software`].
    pub software: bool,
    /// Which adapter to present on. See [`Options::adapter`].
    pub adapter: Option<String>,
    /// Refuse every authoring key. See [`Options::present`].
    pub present: bool,
    /// How to fit the slide to the window, if said. See [`Options::fit_now`].
    pub fit: Option<crate::fit::Fit>,
    /// Whether a slide change keeps the camera, if said.
    pub keep_view: Option<bool>,
    /// Where to point each named pane (§19b). See [`crate::panes::PaneLook`].
    pub panes: Vec<crate::panes::PaneLook>,
    /// Where to put each named blend's mix (§19c). See
    /// [`crate::blends::BlendLook`].
    pub blends: Vec<crate::blends::BlendLook>,
    /// What part of each plot a hand left showing (§25). See
    /// [`crate::plots::PlotLook`].
    pub plots: Vec<crate::plots::PlotLook>,
    /// The light on the pointer, as `radius,x,y` in inches (§18b). See
    /// [`crate::spotlight::SpotLook`].
    pub spotlight: Option<crate::spotlight::SpotLook>,
    /// What was moved by hand (§58b), once per thing. See
    /// [`crate::arrange::MovedLook`].
    pub moved: Vec<crate::arrange::MovedLook>,
}

/// `--view keep` or `--view reset`: whether a slide change keeps the camera.
fn parse_view(value: &str) -> Option<bool> {
    match value {
        "keep" => Some(true),
        "reset" => Some(false),
        _ => None,
    }
}

impl Resume {
    /// Reads the arguments a `resume:` line is made of.
    ///
    /// Anything it does not recognise is left alone rather than refused: these
    /// arrive mixed in with a deck's own arguments, and a verb this does not
    /// know about is not an error here.
    pub fn parse(arguments: &[String]) -> Self {
        let after = |flag: &str| {
            arguments
                .iter()
                .position(|argument| argument == flag)
                .and_then(|n| arguments.get(n + 1))
        };
        // A flag's value, refusing the next *flag* as one. `--adapter --gpu`
        // and a trailing `--adapter` are both somebody who meant to name a card
        // and did not; taking `--gpu` as the name would look for a card called
        // that, find none, and fall back to the default one silently — which is
        // the failure ADR-0016 exists to prevent, arriving by a different door.
        let value_after = |flag: &str| {
            after(flag).filter(|value| !value.starts_with("--")).filter(|value| !value.is_empty())
        };
        // The same value written as one argument: `--adapter=9070`. What
        // `LeftAt::arguments` prints, because a `resume:` line is split on
        // whitespace by everything that reads one (`stage::toolchain`), and a
        // joined value is a single token whatever is inside it. The separate
        // form stays because it is what a person types.
        let joined = |flag: &str| {
            let prefix = format!("{flag}=");
            arguments
                .iter()
                .find_map(|argument| argument.strip_prefix(&prefix))
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        // Every occurrence of a flag, not the first: `--pane` and `--blend` are
        // the flags on the line that repeat, because a slide may have several
        // of each. A malformed one is dropped rather than refused, like every
        // other value here — these arrive mixed in with a deck's own arguments.
        let each = |flag: &str| -> Vec<&String> {
            arguments
                .iter()
                .enumerate()
                .filter(|(_, argument)| *argument == flag)
                .filter_map(|(n, _)| arguments.get(n + 1))
                .filter(|value| !value.starts_with("--"))
                .collect()
        };
        let panes: Vec<crate::panes::PaneLook> =
            each("--pane").into_iter().filter_map(|value| parse_pane_look(value)).collect();
        let blends: Vec<crate::blends::BlendLook> =
            each("--blend").into_iter().filter_map(|value| parse_blend_look(value)).collect();
        let plots: Vec<crate::plots::PlotLook> =
            each("--plot").into_iter().filter_map(|value| parse_plot_look(value)).collect();
        let moved: Vec<crate::arrange::MovedLook> = each("--moved")
            .into_iter()
            .filter_map(|value| crate::arrange::MovedLook::parse(value))
            .collect();
        Self {
            // `--at 3.2` or `--at 3`: the slide, and optionally the step within
            // it. A bare slide means its first step, which is what somebody
            // typing one by hand means.
            at: after("--at").and_then(|value| parse_at(value)),
            overlays: Overlays::parse(arguments),
            // Direct3D is the default, so this is the opt-*out*. `--gpu` is
            // still read — by being accepted and doing nothing, since it now
            // names the default — because stored `resume:` lines, the watch
            // loop, documentation and habits all carry it, and breaking them
            // buys nothing. Both together is `--software`: the opt-out is the
            // more specific request, and the startup line then says software,
            // so nothing about it is silent.
            software: arguments.iter().any(|argument| argument == "--software"),
            // `--adapter 1` or `--adapter 9070`. Deliberately does not imply
            // the GPU either way: "which card" is a separate decision from
            // "which renderer", and a line that named a card would be a strange
            // place to also cancel a `--software` beside it.
            adapter: joined("--adapter").or_else(|| value_after("--adapter").cloned()),
            present: arguments.iter().any(|argument| argument == "--present"),
            fit: value_after("--fit").and_then(|value| crate::fit::Fit::parse(value)),
            keep_view: value_after("--view").and_then(|value| parse_view(value)),
            panes,
            blends,
            plots,
            spotlight: value_after("--spotlight")
                .and_then(|value| crate::spotlight::SpotLook::parse(value)),
            moved,
            camera: value_after("--camera").and_then(|value| parse_camera(value)),
            window: after("--window").and_then(|value| parse_window(value)),
            fullscreen: arguments.iter().any(|argument| argument == "--fullscreen"),
            unfocused: arguments.iter().any(|argument| argument == "--unfocused"),
            reload: arguments.iter().any(|argument| argument == "--reload"),
        }
    }
}

impl Resume {
    /// Everything on the line that [`Resume::parse`] made nothing of, each as
    /// a sentence a person can act on.
    ///
    /// `parse` ignores what it cannot read, and rightly: a stale `resume:` line
    /// naming a camera that no longer parses should still open the deck. But
    /// ignoring is not the same as saying nothing. `--sofware` opened a talk on
    /// the GPU without a word, and `--camera nan` left the deck where it opens
    /// as if nothing had been asked — the same typo `render out 192o` refuses
    /// aloud, answered in silence by another door (§34). This is the seam the
    /// driver wanted and did not have: it reads the line once more with the
    /// same grammar and returns the arguments that had no effect, and the
    /// driver prints each as a `note:`. A note rather than a refusal, because
    /// everything here except `--at` is a restoration, and refusing to open a
    /// deck over a camera it cannot restore would be the worse answer.
    ///
    /// The two readings agree by construction: every value goes through the
    /// same free function `parse` uses, so a value this calls unreadable is one
    /// `parse` dropped. What this knows that `parse` does not is *where* each
    /// argument sits, which is how it tells a flag's value from a stray word.
    #[must_use]
    pub fn unread(arguments: &[String]) -> Vec<String> {
        // What a value is expected to look like, said once per flag, so the
        // note that names an unreadable one can say what would have read.
        const VALUED: [(&str, &str); 11] = [
            ("--fit", "`width`, `height` or `page`"),
            ("--view", "`keep` or `reset`"),
            ("--at", "a slide and optionally a step, as `3` or `3.2`"),
            ("--camera", "`zoom,x,y`"),
            ("--window", "`x,y,width,height`"),
            ("--pane", "`name,zoom,x,y`"),
            ("--blend", "`name,mix`"),
            ("--plot", "`name,x0,x1,y0,y1`"),
            ("--spotlight", "`radius,x,y` in inches"),
            ("--moved", "`slide,sides,x,y,nth,to-x,to-y`"),
            ("--adapter", "a card's name, or part of it, or its index"),
        ];
        const BARE: [&str; 13] = [
            "--fullscreen",
            "--bounds",
            "--grid",
            "--page-edge",
            "--debug",
            "--keys",
            "--inspect",
            "--arrange",
            "--software",
            "--gpu",
            "--present",
            "--unfocused",
            "--reload",
        ];
        let readable = |flag: &str, value: &str| -> bool {
            match flag {
                "--at" => parse_at(value).is_some(),
                "--camera" => parse_camera(value).is_some(),
                "--window" => parse_window(value).is_some(),
                "--pane" => parse_pane_look(value).is_some(),
                "--blend" => parse_blend_look(value).is_some(),
                "--plot" => parse_plot_look(value).is_some(),
                "--spotlight" => crate::spotlight::SpotLook::parse(value).is_some(),
                "--moved" => crate::arrange::MovedLook::parse(value).is_some(),
                "--fit" => crate::fit::Fit::parse(value).is_some(),
                "--view" => parse_view(value).is_some(),
                // Any non-empty word names a card, or fails to at device
                // creation, which says so itself.
                "--adapter" => !value.is_empty(),
                _ => false,
            }
        };
        let mut notes = Vec::new();
        // `parse` reads the *first* `--at`, `--camera` and `--window`; a second
        // is not an error to it and is not read either.
        let mut seen: Vec<&str> = Vec::new();
        let mut n = 0;
        while n < arguments.len() {
            let argument = arguments[n].as_str();
            n += 1;
            if BARE.contains(&argument) {
                continue;
            }
            // The joined form, `--adapter=9070`, which is what a resume line
            // carries. Only `--adapter` is written that way; any other flag
            // joined to a value is a flag `parse` will not find.
            if let Some((flag, value)) = argument.split_once('=')
                && flag.starts_with("--")
            {
                if flag == "--adapter" && !value.is_empty() {
                    continue;
                }
                notes.push(format!(
                    "`{argument}` was ignored: {}",
                    match VALUED.iter().find(|(known, _)| *known == flag) {
                        Some((_, shape)) => format!("`{flag}` takes {shape} as the next argument"),
                        None => "it is not a flag this deck reads".to_string(),
                    }
                ));
                continue;
            }
            let Some((flag, shape)) = VALUED.iter().find(|(known, _)| *known == argument) else {
                notes.push(match argument.starts_with("--") {
                    true => format!("`{argument}` was ignored: it is not a flag this deck reads"),
                    false => format!("`{argument}` was ignored: it follows no flag that takes it"),
                });
                continue;
            };
            let repeated = !matches!(*flag, "--pane" | "--blend" | "--plot" | "--moved")
                && seen.contains(flag);
            seen.push(flag);
            // The value, if the next argument is one: a following flag is not a
            // value, and `parse` does not take it as one either.
            let value = arguments.get(n).map(String::as_str).filter(|next| !next.starts_with("--"));
            match value {
                None => notes.push(format!(
                    "`{flag}` was ignored: it takes {shape}, and nothing followed it"
                )),
                Some(value) => {
                    n += 1;
                    if repeated {
                        notes.push(format!(
                            "`{flag} {value}` was ignored: `{flag}` was already given, and only the first is read"
                        ));
                    } else if !readable(flag, value) {
                        notes.push(format!("`{flag} {value}` was ignored: `{flag}` takes {shape}"));
                    }
                }
            }
        }
        notes
    }
}

/// `--at 3.2` or `--at 3`: the slide, and optionally the step within it, both
/// counted from one. A bare slide means its first step, which is what somebody
/// typing one by hand means.
fn parse_at(value: &str) -> Option<(usize, usize)> {
    let (slide, step) = value.split_once('.').unwrap_or((value, "1"));
    Some((slide.parse().ok()?, step.parse().ok()?))
}

/// `--camera zoom,x,y`, or `None` if it is not one.
///
/// `inf` and `NaN` parse as `f64` and are not cameras: an infinite zoom is
/// clamped to the maximum and a `NaN` centre makes every transform below it a
/// `NaN`, which draws an empty window with nothing to say why. Refused like any
/// other value this cannot use, leaving the deck where it opens.
fn parse_camera(value: &str) -> Option<(f64, f64, f64)> {
    let mut parts = value.split(',').map(str::parse::<f64>);
    let camera = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    if parts.next().is_some() {
        return None;
    }
    let (zoom, x, y) = camera;
    (zoom.is_finite() && x.is_finite() && y.is_finite()).then_some(camera)
}

/// `--window x,y,width,height`, or `None` if it is not one.
///
/// Four fields exactly, like a pane view: a fifth means somebody meant
/// something this does not do.
fn parse_window(value: &str) -> Option<(i32, i32, u32, u32)> {
    let mut parts = value.split(',');
    let window = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(window)
}

/// One `--pane <name>,<zoom>,<x>,<y>` value, or `None` if it is not one.
///
/// A free function rather than a closure inside [`Resume::parse`] so that the
/// grammar of a pane view is written once and can be tested on its own. A name
/// cannot contain a comma (`Name::new` allows only alphanumerics, `_` and `-`),
/// which is what makes splitting on commas unambiguous — and what makes the
/// name safe to put first, where a person reading the line finds it.
fn parse_pane_look(value: &str) -> Option<crate::panes::PaneLook> {
    let mut parts = value.split(',');
    let pane = parts.next()?;
    let (zoom, x, y) = (
        parts.next()?.parse::<f64>().ok()?,
        parts.next()?.parse::<f64>().ok()?,
        parts.next()?.parse::<f64>().ok()?,
    );
    // Four fields exactly. A fifth means somebody meant something this does not
    // do, and guessing at it is how a line comes to mean two things.
    if parts.next().is_some() {
        return None;
    }
    let look = crate::panes::PaneLook { pane: pane.to_string(), view: (zoom, x, y) };
    // A name no deck could have named, and `inf` or `NaN` — which parse as
    // `f64` and are not views any more than they are cameras. Both questions
    // are asked of `PaneLook` itself, so the line and the session agree on what
    // a pane view is.
    (look.name().is_some() && look.camera().is_some()).then_some(look)
}

/// A number in a plot's own units, as it is written on a `resume:` line.
///
/// Rounded to fifteen significant figures and then written the shortest way
/// that reads back as that: the arithmetic a wheel notch does leaves dust in
/// the sixteenth, and a line a person may have to read should not carry it.
fn plain_number(value: f64) -> String {
    match format!("{value:.14e}").parse::<f64>() {
        Ok(rounded) if rounded.is_finite() => format!("{rounded}"),
        _ => format!("{value}"),
    }
}

/// One `--plot <key>,<x0>,<x1>,<y0>,<y1>` value, or `None` if it is not one.
///
/// Five fields exactly, for the reason [`parse_pane_look`] insists on four. The
/// key is a plot's name or its place among its slide's plots, and the ranges
/// are in the plot's own units -- so they are checked for being ranges at all
/// and not for being ones this plot can show, which is a question about the
/// rebuilt deck and is asked where they are applied.
fn parse_plot_look(value: &str) -> Option<crate::plots::PlotLook> {
    let mut parts = value.split(',');
    let plot = parts.next()?;
    let mut number = || parts.next()?.parse::<f64>().ok();
    let (x0, x1, y0, y1) = (number()?, number()?, number()?, number()?);
    if parts.next().is_some() {
        return None;
    }
    let look = crate::plots::PlotLook { plot: plot.to_string(), x: (x0, x1), y: (y0, y1) };
    (look.is_addressable() && look.view().is_some()).then_some(look)
}

/// One `--blend <name>,<mix>` value, or `None` if it is not one.
///
/// Two fields exactly, for the reason [`parse_pane_look`] insists on four: a
/// third means somebody meant something this does not do, and guessing at it is
/// how a line comes to mean two things.
fn parse_blend_look(value: &str) -> Option<crate::blends::BlendLook> {
    let mut parts = value.split(',');
    let blend = parts.next()?;
    let mix = parts.next()?.parse::<f64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let look = crate::blends::BlendLook { blend: blend.to_string(), mix };
    // A name no deck could have named, and `inf` or `NaN` — which parse as
    // `f64` and are not mixes. Both questions are asked of `BlendLook` itself,
    // so the line and the session agree on what a mix is. A mix off the end of
    // the stack is *not* refused: how many layers there are is a question about
    // the rebuilt deck, and it is clamped where it is applied.
    (look.name().is_some() && look.amount().is_some()).then_some(look)
}

impl LeftAt {
    /// The command-line arguments that would open a deck here again.
    ///
    /// The deck printing its own resume line is what makes the loop composable:
    /// `watch-deck.sh` passes it back verbatim without knowing what is in it,
    /// so a new thing worth restoring is added here and nowhere else.
    ///
    /// The camera is left out when it is where a slide starts, because the
    /// common case should produce a short line somebody can read.
    pub fn arguments(&self) -> String {
        let mut out = format!("--at {}.{}", self.slide, self.step);
        out.push_str(&self.overlays.arguments());
        // How the run was drawing, which is not a thing the presenter chose
        // this second but is a thing they chose (ADR-0016). A reload that
        // dropped `--software` would move the talk onto the GPU on the next
        // save — and somebody running in software is usually running in
        // software *for a reason*, comparing the two backends being the first
        // of them. One that dropped `--present` would put the authoring keys
        // back in front of an audience.
        if self.software {
            out.push_str(" --software");
        }
        // Joined with `=` rather than separated by a space. Everything that
        // reads a `resume:` line splits it on whitespace -- the watch loop does
        // (`stage::toolchain`), and so does a shell -- so `--adapter 9070`
        // survives only because that value happens to have no space in it.
        // `--adapter=9070` is one token and cannot come apart.
        //
        // A name with a space in it cannot travel at all, and is left off
        // rather than truncated: half a name still *matches* -- `adapter::find`
        // takes any substring -- so writing "RX" for "RX 9070" would silently
        // resume on whichever card matched first, which is the one failure
        // ADR-0016 is about. Dropping it resumes on the chosen adapter instead,
        // and `run` says so on the way in, where somebody can do something
        // about it.
        if let Some(adapter) = &self.adapter
            && !adapter.contains(char::is_whitespace)
        {
            out.push_str(&format!(" --adapter={adapter}"));
        }
        if self.present {
            out.push_str(" --present");
        }
        // Only when a hand has moved them from what the deck opens with, as
        // the camera is only written when it has left where the state rests.
        if let Some(fit) = self.fit {
            out.push_str(&format!(" --fit {}", fit.name()));
        }
        if let Some(keep) = self.keep_view {
            out.push_str(if keep { " --view keep" } else { " --view reset" });
        }
        // Against where this state *rests*, not against zoom 1: a camera panned
        // sideways at 1x has been moved just as deliberately as a zoomed one,
        // and comparing with the magnification alone dropped it.
        let (zoom, x, y) = self.camera;
        let (hz, hx, hy) = self.home;
        if (zoom - hz).abs() > 1e-6 || (x - hx).abs() > 1e-6 || (y - hy).abs() > 1e-6 {
            out.push_str(&format!(" --camera {zoom:.3},{x:.3},{y:.3}"));
        }
        // Each pane somebody has zoomed or panned by hand (§19b), in the pane's
        // own coordinates and one flag each. Only the moved ones, so a deck
        // with no panes and a deck whose panes are untouched both add nothing —
        // the same rule the camera follows. Sorted by name upstream, so the
        // line a deck prints is the same line every time.
        for look in &self.panes {
            let (zoom, x, y) = look.view;
            out.push_str(&format!(" --pane {},{zoom:.3},{x:.3},{y:.3}", look.pane));
        }
        // And each blend somebody has scrubbed by hand (§19c), on the same
        // terms: one flag each, only the moved ones, sorted by name upstream.
        // A blend a step dissolves is not here — `--at` brings that back by
        // entering the state again.
        for look in &self.blends {
            out.push_str(&format!(" --blend {},{:.3}", look.blend, look.mix));
        }
        // And each plot somebody has zoomed or slid by hand (§25), on the same
        // terms again. Not to three places: the numbers are in the plot's own
        // units and nothing here knows whether those are kilometres or farads.
        // To fifteen significant figures instead, which is one short of all an
        // `f64` has -- enough to tell the ends of the narrowest range a plot
        // will show apart, and few enough that a range a hand found reads
        // `1.5` rather than `1.4999999999999998`.
        for look in &self.plots {
            let ((x0, x1), (y0, y1)) = (look.x, look.y);
            let said = [x0, x1, y0, y1].map(plain_number).join(",");
            out.push_str(&format!(" --plot {},{said}", look.plot));
        }
        // And the light on the pointer, while it is on (§18b): how wide, and
        // where it was pointing, since the window that replaces this one opens
        // before the mouse has moved over it.
        if let Some(look) = &self.spotlight {
            out.push_str(&format!(" --spotlight {}", look.argument()));
        }
        // And everything moved by hand (§58b), one flag each, so that a save
        // which changes one line does not put the other two things back where
        // they were and throw away the list of what was still to do. Whether
        // or not the slide is still being arranged: what was moved stays moved
        // when the mode is left, and should stay moved through a rebuild too.
        for look in &self.moved {
            out.push_str(&format!(" --moved {}", look.argument()));
        }
        // Always, when it is known: unlike the camera there is no "where a
        // slide starts" to compare against, and a window that moves on every
        // reload is exactly what this is for.
        if let Some((wx, wy, width, height)) = self.window {
            out.push_str(&format!(" --window {wx},{wy},{width},{height}"));
        }
        // After the rectangle it applies to. Without it a deck reloaded from
        // fullscreen came back as a window, and one whose rectangle was the
        // monitor's: a frame with the whole screen for a client area and its
        // title bar off the top.
        if self.fullscreen {
            out.push_str(" --fullscreen");
        }
        // Only when it is *not* focused, so the common line stays short and so
        // that a line somebody types by hand opens a window they can use.
        if !self.focused {
            out.push_str(" --unfocused");
        }
        out
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            title: "stage".into(),
            size: (1280, 720),
            background: Color::WHITE,
            programs: Vec::new(),
            at: None,
            overlays: Overlays::default(),
            reload: false,
            software: false,
            adapter: None,
            present: false,
            fit: crate::fit::Fit::default(),
            fit_now: None,
            keep_view: true,
            keep_view_now: None,
            window: None,
            camera: None,
            panes: Vec::new(),
            blends: Vec::new(),
            plots: Vec::new(),
            spotlight: None,
            moved: Vec::new(),
            focused: true,
            fullscreen: false,
            crosshair: None,
            pointer: None,
        }
    }
}

/// Runs a presentation until it is closed, and says where it was left.
///
/// The position is a slide and a step counted from one, which is what
/// `present --at` takes: change a line of the deck, rebuild, and come back to
/// what you were looking at rather than to the title (§58).
pub fn run(deck: Compiled, options: &Options) -> stage_platform::Result<LeftAt> {
    stage_platform::init_dpi_awareness();

    // Said here rather than swallowed by `LeftAt::arguments`, which is where it
    // is acted on: a `resume:` line is split on whitespace by everything that
    // reads one, so a card named in two words cannot be written down, and a
    // reload would quietly come back on a different adapter. One word matches
    // just as well -- `adapter::find` takes any substring -- so this costs
    // nothing to fix, which is why it is worth a line.
    if options.adapter.as_deref().is_some_and(|name| name.contains(char::is_whitespace)) {
        eprintln!(
            "note: the adapter name given has a space in it, so it cannot travel on a resume line; \
             name the card in one word to have a reload come back on it"
        );
    }

    // A remembered position is checked against the displays before it is
    // used, the way `--camera` is checked before it is used and for the same
    // reason: a `resume:` line outlives the display topology it was written
    // on. A rectangle off every monitor once wedged five decks in a row -- a
    // swapchain on a window no output contains, with a phantom virtual adapter
    // in the enumeration, and a thread that never came back from the driver.
    // The size is still honoured; only the position is let go of.
    let placed = options.window.filter(|&(x, y, width, height)| {
        let on_screen = stage_platform::on_a_display(x, y, width, height);
        if !on_screen {
            eprintln!(
                "note: the remembered window position {x},{y} ({width}x{height}) is off every display; opening at the default position instead"
            );
        }
        on_screen
    });
    let mut window = Window::new(&WindowConfig {
        title: options.title.clone(),
        width: options.window.map_or(options.size.0, |(_, _, width, _)| width),
        height: options.window.map_or(options.size.1, |(_, _, _, height)| height),
        at: placed.map(|(x, y, _, _)| (x, y)),
        // Under a watcher, this window is a *replacement* being built behind
        // one that is still on screen, and it appears below with a drawn frame
        // already in it. Everywhere else it opens the moment it exists, which
        // is what somebody who asked for a window means.
        visible: !options.reload,
    })?;

    // Fullscreen, if that is how the last run was left (§58). Before anything
    // is sized from the window, so the renderer is built for the size it will
    // be drawn at rather than built and then resized; and before the window is
    // shown, so a handover is one picture and not a window that then grows.
    if options.fullscreen && !window.set_fullscreen(true) {
        eprintln!("note: could not open fullscreen: the window would not say where it is");
    }

    // The document's own background wins. `Options::background` is what to
    // paint when the document does not say, and what surrounds the page.
    let background = session_background(&deck, options);

    let (mut width, mut height) = window.client_size();
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    // When a film's pictures went up and for how long: `crate::pace`.
    let mut film_log = crate::pace::FilmLog::from_env();
    // A playing film's beat, kept to the display's refresh: sixty a second
    // until the display says otherwise (`Pace::shown`).
    let mut pace = crate::pace::Pace::new(Duration::from_secs(1) / 60);
    // Declared after the window, so it is dropped before it: a GPU renderer
    // presents to the window, and the borrow checker enforces that ordering
    // rather than a comment asking for it.
    // Direct3D unless told otherwise (§30). The GPU backend draws both example
    // decks with nothing declined, agrees with the software renderer within the
    // multisample bound, and is roughly thirty times faster; the software
    // renderer remains the correctness reference and is one `--software` away.
    //
    // Behind a watchdog (`crate::guard`): every driver call is made on a thread
    // of its own and waited for with a deadline, so a driver that stops
    // answering -- which happened, and took the talk with it -- costs this loop
    // one hitch and the rest of the session in software, through the same
    // `surviving!` path a lost device takes below.
    let mut renderer: Box<dyn Renderer> = match options.software {
        // No Direct3D here: the software renderer is the renderer, said once
        // as the fact it is (`InSoftware::Only`), with nothing to fall back
        // from.
        _ if !cfg!(windows) => {
            println!("{}", crate::backends::InSoftware::Only.line());
            Box::new(SoftwareRenderer::new(&window, width, height, cores))
        }
        false => {
            match crate::guard::GuardedGpu::new(&window, width, height, options.adapter.as_deref())
            {
                Ok(mut gpu) => {
                    // The card's own clock on every frame, for the film log
                    // and only for it.
                    if film_log.is_some() && !gpu.time_frames() {
                        eprintln!("{}: the card will not time frames", crate::pace::FILM_LOG);
                    }
                    // Which card, out loud and once. A machine can have more than
                    // one, they are not equally fast, and for a long time this
                    // project measured the wrong one without knowing -- so the
                    // answer belongs somewhere a person sees without asking. The
                    // `D` overlay carries it during the talk (§58).
                    if let Some(on) = gpu.device() {
                        println!("presenting on {on}");
                    }
                    Box::new(gpu)
                }
                Err(error) => {
                    // Reported rather than fatal. A presenter who was going to have
                    // the GPU and cannot wants the talk, and wants to know why —
                    // and now that the GPU is the *default*, this is the case where
                    // saying nothing would leave a talk quietly on the renderer
                    // nobody chose. Carried into the renderer as well as printed,
                    // so the `D` overlay answers it for the rest of the session:
                    // the terminal is behind the presentation.
                    let note = crate::backends::InSoftware::Instead(error);
                    eprintln!("{}", note.line());
                    Box::new(
                        SoftwareRenderer::new(&window, width, height, cores)
                            .standing_in_for(note.line()),
                    )
                }
            }
        }
        true => {
            // A choice, so it reads as one: stdout, no "no GPU" in the
            // sentence, and nothing carried into the overlay beyond the
            // backend's own name, which is already the whole story.
            println!("{}", crate::backends::InSoftware::Asked.line());
            Box::new(SoftwareRenderer::new(&window, width, height, cores))
        }
    };

    // Set when the GPU renderer was given up on because the driver stopped
    // answering, as opposed to reporting a lost device. The difference matters
    // to the *next* run: a lost device is a moment, and the replacement should
    // try the GPU again; a driver that has stopped answering stayed that way
    // until a reboot on the machine it was seen on, so the replacement is told
    // to start in software rather than spend ten seconds finding out.
    let mut driver_silent = false;

    // The one path with a person in front of it, and so the one where a video
    // frame that is not ready is dropped rather than waited for. Everything
    // headless -- `render`, `pdf`, `record` -- takes `Session::new` and stays
    // reproducible (§59).
    let mut session = Session::for_presenting(deck);
    // The crosses on joined plots copy the crosshair pointer (§25): the deck's
    // own, which the window then draws as the pointer too, or the system's.
    if let Some(look) = options.crosshair {
        window.own_crosshair(look);
    }
    session.set_crosshair_look(window.crosshair_look());
    // The deck's own arrow, wherever the pointer is not hidden or a crosshair.
    if let Some(look) = options.pointer {
        window.own_pointer(look);
    }
    // What the line says, or else what the deck says.
    session.set_fit(options.fit_now.unwrap_or(options.fit));
    session.set_keep_view(options.keep_view_now.unwrap_or(options.keep_view));
    if let Some((slide, step)) = options.at {
        session.open_at(slide.saturating_sub(1), step.saturating_sub(1));
    }
    // The rest of where the last run was left. Applied *after* `open_at`,
    // because entering a state sets the camera to that state's framing and
    // would otherwise overwrite the one being restored.
    session.show(&options.overlays.unless_presenting(options.present));
    if let Some((zoom, x, y)) = options.camera {
        session.look_at(Camera::new(stage_core::Point::new(Abs::inches(x), Abs::inches(y)), zoom));
    }
    // And where each pane was looking (§19b). After `open_at` for the same
    // reason as the camera, and more sharply: entering a state sets *every*
    // pane on the slide, so applying these first would be applying them to be
    // thrown away.
    session.look_panes_at(&options.panes);
    // And where each blend was scrubbed to (§19c). Last of the three, and after
    // `open_at` for the sharpest version of the same reason: entering a state
    // writes the layers of every blend a step names.
    session.blend_mixes_at(&options.blends);
    // And what part of each plot was showing (§25), after `open_at` for the
    // panes' reason.
    session.look_plots_at(&options.plots);
    // And the light on the pointer (§18b). Under `--present` as well: unlike
    // the overlays it is for the room.
    if let Some(look) = &options.spotlight {
        session.light_up(look);
    }
    // And what had been moved by hand (§58b), wherever the deck still says
    // what it said. Not under `--present`, which the overlays above already
    // answer to: a talk shows the deck, and a figure out of place with no key
    // left to put it back is the thing the flag exists to rule out.
    if !options.present {
        session.rearrange(&options.moved);
    }
    for program in &options.programs {
        session.attach(program.clone());
    }
    let mut input = Input::default();
    if options.present {
        // One call, and it cannot be half done -- see `Input::present_only`.
        input.present_only();
    }
    let mut actions: Vec<Action> = Vec::new();
    let mut counter = stage_platform::FrameCounter::new();
    // One cache per overlay. Each is keyed on everything its picture depends
    // on, so a frame where nothing changed costs a comparison rather than a
    // layout pass (§68).
    let mut overlay: Cached<crate::debug::Lines> = Cached::default();
    let mut reported = crate::debug::Lines::new();
    let mut reporting = crate::debug::Refresh::default();
    let mut help: Cached<crate::debug::Lines> = Cached::default();
    let mut outlines: Cached<Vec<crate::outline::Outlined>> = Cached::default();
    let mut ruler: Cached<Option<(Anchored, Anchored)>> = Cached::default();
    let mut ghost: Cached<Option<(stage_core::Rect, String)>> = Cached::default();
    let mut aligned: Cached<Vec<crate::outline::Snapped>> = Cached::default();
    let mut grid: Cached<(Grid, u64)> = Cached::default();
    // Keyed on the camera rather than on the step, because unlike the lines
    // these follow it. So they are laid out on frames where the camera moved
    // and nowhere else, which is the answer to the cost this was once refused
    // over -- see `Session::grid_numbers_through`.
    let mut numbers: Cached<([u64; 5], [u64; 4])> = Cached::default();
    let mut report: Cached<(Option<crate::debug::Lines>, bool)> = Cached::default();
    let mut search: Cached<Option<crate::debug::Lines>> = Cached::default();
    let mut said: Cached<Option<String>> = Cached::default();
    // Keyed on the light itself -- where, how wide, how dark, over what --
    // which is four numbers and a rectangle, so a frame drawn again for some
    // other reason with the pointer still does not build it again.
    let mut shadow: Cached<crate::spotlight::Light> = Cached::default();
    // The crosses on plots looked into with the one under the pointer (§25),
    // keyed on the crosses and the camera they are drawn through.
    let mut crossed: Cached<(Vec<crate::plots::Crosshair>, Camera, Transform, u64)> =
        Cached::default();
    // What the draws under the crosses reported, the last time they were drawn
    // and the renderer kept the frame they made (`Renderer::keep`). A frame in
    // which only the pointer moved begins from that frame instead of drawing
    // them again.
    let mut kept: Option<Drawn> = None;
    // Whether keeping has failed and been said, so it is said once.
    let mut keeping_failed = false;
    // The frame that says a slide is being arranged, keyed on the window it
    // is round.
    let mut framed: Cached<[u64; 4]> = Cached::default();
    let mut clock = stage_platform::Clock::new();
    // Only when nobody is watching. Under `watch` the window is replaced rather
    // than told about it, so a deck announcing its own rebuild would be
    // announcing something that is already being dealt with.
    let mut rebuilt = (!options.reload).then(crate::rebuilt::Rebuilt::new);
    // The watcher's end of the reload loop, and `None` without one: a
    // presentation that took instructions from whatever was typed at a terminal
    // would be a hazard rather than a feature (§58).
    let orders = options.reload.then(crate::orders::Orders::on_stdin);
    // Whether the loop ended because the watcher said so rather than because
    // somebody closed the window. The caller decides what that means; this only
    // reports it.
    let mut reloading = false;
    // Whether the window has been put on screen. Already true unless it was
    // built hidden for a handover, in which case it appears below, with its
    // first finished frame in it.
    let mut shown = !options.reload;
    // Frames the renderer could not draw, in a row. See `Persisting`.
    let mut failures = Persisting::default();

    // A deck opened *into* arranging -- which is every rebuild under `stage
    // watch` while the mode is on -- has to have told the input layer before
    // the first event, not after the first batch of them: otherwise the first
    // press in a window that says it is being arranged pans instead (§58b).
    input.set_arranging(session.arranging(), session.selection().is_some());

    'frames: while !window.should_close() && !session.is_quitting() {
        // --- input ------------------------------------------------------
        actions.clear();
        for event in window.poll_events() {
            if let PlatformEvent::Resized { width: w, height: h } = event {
                (width, height) = (w, h);
            }
            input.handle(event, &mut actions);
        }

        // --- update -----------------------------------------------------
        for action in &actions {
            session.act(action);
        }
        // Which gesture a button is depends on whether the slide is being
        // arranged, and that is the session's to say (§58b).
        input.set_arranging(session.arranging(), session.selection().is_some());

        // Where the page is in the window: a scale that converts physical
        // pixels to page units, and -- when the slide is fitted some way that
        // leaves a bar beside it -- where its corner is (`crate::fit`). Told to
        // the input layer so that every action it emits is resolution-free.
        //
        // After the actions, because one of them may have been a key that
        // changes the fit, and the frame drawn below has to be the new one:
        // nothing else would mark it for drawing again.
        let page = Size::new(session.deck.page.width, session.deck.page.height);
        let placed = session.fit().place((width, height), page);
        let scale = placed.scale;
        let onto = placed.device();
        input.set_scale(scale);
        input.set_origin(placed.origin);

        // --- the watcher ------------------------------------------------
        // Answered here rather than by the caller because the questions are
        // about a *running* session: where it is now, and whether it should
        // stop now. `driver::present` cannot answer either -- by the time it
        // has the answer, the window is already gone, which is the whole thing
        // this replaces (§58).
        if let Some(orders) = &orders {
            while let Some(order) = orders.take() {
                match order {
                    crate::orders::Order::Where => {
                        let mut here = left_at(&session, &window, options, false);
                        // A driver that stopped answering is carried to the
                        // replacement as `--software`: see `driver_silent`.
                        here.software |= driver_silent;
                        println!("resume: {}", here.arguments());
                    }
                    crate::orders::Order::Quit => {
                        reloading = true;
                        break 'frames;
                    }
                }
            }
        }

        // --- the window -------------------------------------------------
        // Fullscreen is the window's business and the session cannot reach it
        // (§29), so the session counts the presses and this makes them. The
        // resize comes back as an ordinary `WM_SIZE`, so nothing below here —
        // and nothing in the renderer — learns that fullscreen exists.
        for _ in 0..session.take_fullscreens() {
            if !window.toggle_fullscreen() {
                // A key that did nothing has to say so: the symptom otherwise
                // is a presenter pressing `F` harder.
                eprintln!("cannot change to fullscreen: the window would not say where it is");
            }
        }
        // No arrow in the middle of the spotlight: the light is the pointing
        // (§18b). Everywhere else the arrow is, fullscreen or not. The window
        // acts only when this changes.
        // Nor over a plot whose pointer a live program draws.
        window.hide_pointer(session.hides_pointer());
        // A crosshair over a plot looked into with others, matched by a cross
        // on each of them (§25). Under the light the pointer is hidden anyway.
        window.crosshair_pointer(session.wants_crosshair() && !session.spotlight().is_on());

        // --- links ------------------------------------------------------
        // What the presenter asked to copy. The session works out *what*;
        // the clipboard is an operating-system call and belongs here.
        if let Some(line) = session.take_yanked()
            && let Err(e) = stage_platform::clipboard::put(&line, Some(&window))
        {
            eprintln!("cannot copy to the clipboard: {e}");
        }
        if let Some(url) = session.take_activated() {
            // A refusal is reported rather than swallowed: a click that does
            // nothing and says nothing reads as a broken presentation.
            if let Err(e) = stage_platform::open_url(&stage_core::link::encoded(url.trim())) {
                eprintln!("cannot open {url}: {e}");
            }
        }

        // --- animation --------------------------------------------------
        // The wall clock, as it is, for the one thing that is about a person's
        // hands: how long ago the first key of a sequence was pressed.
        let elapsed = clock.lap();
        input.elapse(elapsed);
        // And bounded, for everything the talk does with it. See `lived`.
        let delta = lived(elapsed);
        // A playing film moves a step of its beat when one is due, and nothing
        // until then (`crate::pace`); everything else moves with the clock.
        let films = pace.turn(session.film_to_pace(), std::time::Instant::now());
        // And its decoder is told where the beat lands, so that it makes only
        // the pictures the beat shows.
        session.keep_films_to(
            pace.beat().filter(|beat| beat.pictures.is_some()).map(|beat| beat.step),
        );
        let animating = session.tick_paced(delta, films);
        if let Some(news) = rebuilt.as_mut().and_then(|rebuilt| rebuilt.look(delta)) {
            session.announce(news);
        }

        // Anything an external program said. Printed here rather than in the
        // session, which owns no output stream — the same rule that keeps it
        // from opening a link itself.
        for note in session.take_notes() {
            println!("{}", for_the_terminal(&note));
        }

        // --- sharpening -------------------------------------------------
        // A figure the camera has moved close to is read again, one region at
        // a time, on a worker thread (ADR-0014). Nothing here waits: the coarse
        // image is on screen throughout, and a window that arrives simply makes
        // the next frame better than the last.
        let sharpened = session.sharpen(scale);

        // --- render and present -----------------------------------------
        // A renderer error is a dropped frame, with one exception: a GPU whose
        // device has been lost -- a driver update, a timeout-and-reset, a
        // hybrid laptop powering its card down. That is a fact about the
        // machine and not about the deck, and the software renderer needs no
        // device, so it takes over for the rest of the session and this frame
        // is drawn again. The decision is `backends::device_lost_note`, which
        // is pure and tested; this is only the swap. A macro rather than a
        // closure because the recovery is a `continue` of *this* loop, which
        // a closure cannot reach, and because every renderer call below has to
        // take the same path -- a `?` left behind on one of them would end
        // the talk from exactly the call it happened to be.
        macro_rules! surviving {
            ($call:expr) => {
                match $call {
                    Ok(value) => value,
                    Err(error) => {
                        let note = match crate::backends::device_lost_note(renderer.name(), &error) {
                            Some(note) => note,
                            // Not a lost device: a call that failed. Most of
                            // those are a moment in the life of the machine
                            // rather than a fact about it -- see `Persisting`
                            // -- so the frame is dropped and drawn again.
                            None => match failures.failed() {
                                Persist::Again { say } => {
                                    if say {
                                        eprintln!(
                                            "the {} renderer could not draw this frame: {error}",
                                            renderer.name()
                                        );
                                        session.announce(format!(
                                            "a frame could not be drawn: {error}"
                                        ));
                                    }
                                    session.touch();
                                    std::thread::sleep(AFTER_A_FAILURE);
                                    continue;
                                }
                                // A run long enough to give up on this
                                // renderer, which is not giving up on the talk:
                                // the software renderer needs no device and
                                // takes over, as it does for a lost one.
                                Persist::GiveUp => match crate::backends::gave_up_note(
                                    renderer.name(),
                                    FAILING_FRAMES,
                                    &error,
                                ) {
                                    Some(note) => {
                                        failures = Persisting::default();
                                        note
                                    }
                                    // The software renderer, with nothing below
                                    // it. Closing the window would be the worst
                                    // thing there is, so it stays up with its
                                    // last frame and the frame is tried again,
                                    // slowly, until the machine lets it draw --
                                    // a lock screen gone, a display awake -- or
                                    // the presenter closes it.
                                    None => {
                                        if failures.run == FAILING_FRAMES {
                                            eprintln!(
                                                "the software renderer could not draw {FAILING_FRAMES} \
                                                 frames in a row ({error}); the window stays up and \
                                                 it keeps trying"
                                            );
                                            session.announce(format!(
                                                "frames cannot be drawn ({error}); still trying"
                                            ));
                                        }
                                        session.touch();
                                        std::thread::sleep(STILL_TRYING);
                                        continue;
                                    }
                                },
                            },
                        };
                        eprintln!("{note} -- {error}");
                        driver_silent |= error.call == crate::guard::NO_ANSWER;
                        // Dropping the GPU renderer destroys the child window
                        // its swapchain was bound to, which is what lets the
                        // software renderer's painting of *this* window be
                        // seen (`stage_platform::GpuSurface`).
                        renderer = Box::new(
                            SoftwareRenderer::new(&window, width, height, cores)
                                .standing_in_for(note.clone()),
                        );
                        // Said on the slide for a few seconds, kept in the
                        // notes, and carried on the `D` overlay for the rest
                        // of the session through `Renderer::device`.
                        session.announce(note);
                        session.touch();
                        continue;
                    }
                }
            };
        }
        if renderer.size() != (width.max(1), height.max(1)) {
            surviving!(renderer.resize(width, height));
            session.touch();
        }

        // What the developer overlay last said is out of date, and nothing else
        // is about to draw over it.
        if session.debugging() && reporting.is_owed(std::time::Instant::now()) {
            session.touch();
        }

        if session.is_dirty() {
            let drawing = std::time::Instant::now();
            let frame = scene_render::Frame::new(&session.deck.textures);
            // The screen being the *window*: what of the viewport's plane it
            // shows, which under a fit that leaves bars is more than the page.
            let seen = Rect::from_corners(
                Point::new(Abs::pt(-placed.origin.0 / scale), Abs::pt(-placed.origin.1 / scale)),
                Point::new(
                    Abs::pt((f64::from(width) - placed.origin.0) / scale),
                    Abs::pt((f64::from(height) - placed.origin.1) / scale),
                ),
            );
            let seen_key =
                [seen.min.x, seen.min.y, seen.max.x, seen.max.y].map(|v| v.to_pt().to_bits());
            // Only what is drawn over the slide from where the pointer is has
            // changed -- a cross, the light -- and the renderer kept the frame
            // under it: begin from that. Drawing a slide of a hundred thousand
            // points again for each movement of the mouse is what made the
            // cross on a joined plot trail the pointer (§25). What the kept
            // frame's draws reported comes with it, so a frame that declined
            // something still declines, and is still not presented.
            let resumed = match kept {
                // One that fails falls through to drawing the whole frame,
                // which begins by clearing whatever it left; a device that has
                // been lost says so there.
                Some(under) if session.only_the_pointer_moved() => {
                    matches!(renderer.resume(), Ok(true)).then_some(under)
                }
                _ => None,
            };
            let mut drawn = match resumed {
                Some(under) => under,
                None => {
                    renderer.begin(background);
                    let mut drawn = Drawn::default();
                    if let Some(scene) = session.deck.slide(session.slide()) {
                        // Each backend decides how: the software renderer sights
                        // glyphs and draws across the cores, the GPU records and
                        // executes. The loop asks for a scene through a camera and does
                        // not care which (ADR-0011).
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    // Outlines and the ruler are in **world** space: they belong to
                    // the things they are about, so the camera carries them. Everything
                    // else below is pinned to the screen.
                    if session.outlining()
                        && let Some(scene) = outlines
                            .get(session.outline_survey(), |survey| session.outline_scene(survey))
                    {
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    // A measurement is drawn whenever there is one, not only under a
                    // toggle: it exists because somebody just asked for it, and would
                    // be gone before they could turn anything on.
                    // The coordinate system, *over* the slide and very faint. Under it
                    // would be truer to what a grid is and much less use: content is
                    // mostly opaque, so a grid behind it would appear only in the gaps
                    // -- and the gaps are not where the question is. Seeing the inch
                    // lines cross a figure is how you read where its edges fall.
                    // Keyed on how much of it is showing and on the spacing, which are
                    // the only things about the grid that change: the page cannot, and
                    // the zoom only matters through the step it chooses.
                    if session.gridded()
                        && let Some(scene) = grid
                            .get((session.grid(), session.grid_step().to_bits()), |_| {
                                session.grid_scene()
                            })
                    {
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    // And its numbers, which are pinned to the *screen* rather than to
                    // the page: zoomed into a figure, the edge of the window is where
                    // the scale has to be, and a number carried by the camera would be
                    // both off screen and six times too large.
                    if session.grid() == Grid::Ruled
                        && let Some(scene) = numbers
                            .get((session.grid_numbers_key(), seen_key), |_| {
                                session.grid_numbers_within(&session.camera(), seen)
                            })
                    {
                        let from = Transform::translate(seen.min.x, seen.min.y);
                        drawn.add(&surviving!(renderer.draw(scene, onto.pre_concat(from), &frame)));
                    }
                    // The lines a gesture has snapped to, under everything else it is
                    // helping with.
                    if let Some(scene) =
                        aligned.get(session.snapped_guides().to_vec(), |_| session.guide_scene())
                    {
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    // The size being chosen by eye, in world space beside the ruler.
                    if let Some(scene) = ghost.get(
                        session.proposal().map(|(rect, call)| (rect, call.to_string())),
                        |_| session.proposal_scene(),
                    ) {
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    if let Some(scene) = ruler.get(session.ruler_ends(), |_| session.measurement())
                    {
                        drawn.add(&surviving!(renderer.draw(
                            scene,
                            session.view_onto(onto),
                            &frame
                        )));
                    }
                    // Everything under the crosses is drawn: kept, for the
                    // frames in which only the pointer moves, while something
                    // is drawn from it. Otherwise whatever the renderer kept
                    // before is under a different frame, and must not be
                    // begun from.
                    //
                    // A keep that fails costs only the saving: the frame is
                    // whole, and the next one draws everything as every frame
                    // once did. So it is not one of `surviving!`'s failures,
                    // which a run of would end the talk; a device that has
                    // been lost says so at the present.
                    kept = None;
                    if session.draws_from_the_pointer() {
                        match renderer.keep() {
                            Ok(()) => kept = Some(drawn),
                            Err(error) if !keeping_failed => {
                                keeping_failed = true;
                                eprintln!(
                                    "the {} renderer could not keep a frame to draw the crosses over ({error}); each movement draws the whole slide",
                                    renderer.name()
                                );
                            }
                            Err(_) => {}
                        }
                    }
                    drawn
                }
            };
            // The crosses on plots looked into with the one under the pointer
            // (§25): the pointer's own figure at the pointer's own size, in
            // device pixels, so each is the same at any zoom. None while alt
            // is held or the light is on, which hides the pointer they twin
            // (`Session::draws_twins`); under the light as it goes out.
            let crosses = session.crosshairs();
            let per_point = window.scale_factor();
            if let Some(scene) = crossed
                .get((crosses, session.camera(), onto, per_point.to_bits()), |(crosses, ..)| {
                    session.crosshair_scene(crosses, onto, per_point)
                })
            {
                drawn.add(&surviving!(renderer.draw(scene, Transform::IDENTITY, &frame)));
            }
            // The light on the pointer (§18b): over the slide and everything
            // that belongs to it, and under everything that is words for the
            // person at the keyboard -- a help card or an announcement has to
            // stay readable through it. In **screen** space, over the whole
            // window: the bars beside a fitted slide go dark with the rest.
            if let Some(light) = session.light(seen)
                && let Some(scene) = shadow.get(light, |light| Some(light.scene()))
            {
                drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
            }
            // A frame round the window while the slide is being arranged
            // (§58b): what is on screen is not what the deck says, and that
            // has to be visible from every side of it. Over the light, with
            // the words, because it is for the person at the keyboard.
            if session.arranging()
                && let Some(scene) = framed.get(seen_key, |_| Some(crate::arrange::frame(seen)))
            {
                drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
            }
            // The list of changes and the scene report, over on the right so
            // they do not fight the developer overlay for the top-left corner.
            // On whichever side of the window the hand is not, while arranging.
            if let Some(scene) =
                report.get((session.beside(), session.list_on_left()), |(lines, left)| {
                    let lines = lines.as_ref()?;
                    if *left { session.overlay_of(lines) } else { session.overlay_right(lines) }
                })
            {
                drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
            }
            // The search, low on the slide: it is a thing being typed into, so
            // it belongs where the eye already is rather than in a corner with
            // the diagnostics.
            // And a slide number being typed after `g`, in the same place for
            // the same reason; it and a search never show at once.
            let searching = session
                .finding()
                .map(|(finder, matches)| {
                    crate::finder::lines(finder, &matches, session.deck_names_anything())
                })
                .or_else(|| session.going_to().map(|typed| going_lines(typed, &session.deck)));
            if let Some(scene) =
                search.get(searching.clone(), |lines| session.overlay_below(lines.as_ref()?))
            {
                drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
            }
            // Suppressed while a search is open, because they share the
            // bottom-left corner and two things in one place is two things
            // nobody can read. It is still in the notes.
            let announced =
                if searching.is_some() { None } else { session.announcement().map(str::to_string) };
            if let Some(scene) = said.get(announced, |text| session.overlay_below(&[text.clone()?]))
            {
                drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
            }
            if session.helping() {
                let lines = crate::debug::keys(input.bindings());
                if let Some(scene) = help.get(lines, |lines| session.overlay_of(lines)) {
                    drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
                }
            }
            if session.debugging() {
                // The input log comes from `input` rather than the session,
                // because a key is only a key here: by the time the session
                // sees `Advance` it cannot say which of the nine ways to send
                // it was used (§58).
                let keys = crate::debug::input(&input);
                // A few times a second, and at once for what a hand did or
                // what went wrong. Its numbers differ on every frame, and one
                // laid out on every frame would be measuring its own cost.
                let at_once = (
                    session.position(),
                    keys.clone(),
                    renderer.name(),
                    (drawn.declined, drawn.stats.failed_bands),
                );
                if reporting.is_due(at_once, std::time::Instant::now()) {
                    // Held in a local because the overlay borrows it: the
                    // adapter's name is built on the way out of the backend
                    // rather than stored as a `&'static str`, since it comes
                    // from the driver.
                    let device = renderer.device();
                    reported = crate::debug::report(
                        &session,
                        counter.fps(),
                        counter.worst_frame_time(),
                        crate::debug::Backend {
                            name: renderer.name(),
                            device: device.as_deref(),
                            declined: drawn.declined,
                            failed_bands: drawn.stats.failed_bands,
                            uploaded: renderer.uploaded(),
                        },
                    );
                    if !keys.is_empty() {
                        reported.push(String::new());
                        reported.extend(keys);
                    }
                }
                if let Some(scene) =
                    overlay.get(reported.clone(), |lines| session.overlay_of(lines))
                {
                    // In *screen* space: the overlay reports on the camera and
                    // must not be carried around by it.
                    drawn.add(&surviving!(renderer.draw(scene, onto, &frame)));
                }
            }
            // Straight into the window's own buffer, in its own channel order,
            // across the cores. Quantising a frame the simple way was 25.8 ms
            // at 1920x1080 -- more than drawing it -- and swizzling it into the
            // surface afterwards was a second full pass over the same two
            // million pixels.
            // Held on screen for the film's beat, and for one refresh when
            // there is none.
            renderer.pace(pace.refreshes());
            let presenting = std::time::Instant::now();
            let presented = surviving!(crate::renderer::present(&mut *renderer, &drawn));
            if let Some(shown) = renderer.presented().and_then(|presented| presented.shown) {
                pace.shown(shown.sampled, stage_platform::Clock::counter_seconds(shown.counter));
            }
            if let Some(log) = &mut film_log {
                log.frame(&session, &*renderer, drawing, presenting, pace.refreshes());
            }
            if !presented {
                // A backend that could not draw the whole frame must not show
                // it: a partial frame is a wrong picture, not a slow one. The
                // software renderer never declines, so this is the GPU meeting
                // something it cannot draw exactly -- and saying so beats
                // presenting a slide with a hole in it.
                eprintln!(
                    "the {} renderer declined {} of this frame; it was not presented",
                    renderer.name(),
                    drawn.declined
                );
            }
            // A band whose thread did not finish leaves its rows blank. That
            // is the renderer's own fault rather than a deck's, and it is the
            // one kind of wrong picture a presenter cannot diagnose by looking:
            // a stripe of page colour across a slide reads as a slide with a
            // stripe on it. Said once per frame it happens, and carried on the
            // `D` overlay, which is what §58 asks for.
            if drawn.stats.failed_bands > 0 {
                eprintln!(
                    "the {} renderer lost {} band(s) of this frame; those rows are blank",
                    renderer.name(),
                    drawn.stats.failed_bands
                );
            }
            session.drawn();
            counter.tick();
            // A whole frame drawn and handed over ends whatever run of failures
            // came before it.
            failures.drew();
        } else if !animating && !sharpened {
            // Nothing changed and nothing is moving. Yielding rather than
            // spinning is the difference between an idle presentation costing
            // nothing and costing a core -- and a film on a beat wakes for its
            // next step rather than a few milliseconds after it.
            std::thread::sleep(pace.idle(std::time::Instant::now()));
        }

        // A window built for a handover is revealed *here*, once the frame it
        // is going to show has been handed to it. It was built shown and
        // cloaked, so the drawing above landed in a real surface and this is
        // one composited frame with no interval in it -- see
        // `WindowConfig::visible`, and the 7.07 ms that used to be here.
        //
        // Then said once, which is the watcher's signal that this window is up
        // and the one it replaces can go.
        if !shown {
            put_on_screen(&mut window, options);
            shown = true;
            if options.reload {
                println!("ready");
            }
        }
    }

    // Before closing it, or there is nothing to ask.
    let mut left = left_at(&session, &window, options, reloading);
    left.software |= driver_silent;
    // A renderer that fails no longer ends the talk (`gave_up_note`, and
    // `STILL_TRYING` for the software renderer), so nothing here sets
    // `LeftAt::failed` any more; a run that ends now ends because somebody
    // closed the window or a watcher said so.
    window.close();
    // Together, and with the window already gone. Left to be dropped, each
    // would be asked, waited for and ended before the next was asked.
    session.detach(Duration::from_millis(100));
    Ok(left)
}

/// A slide number as typed after `g`: the slide, and the step if one follows a
/// `.`, both counted from one as a presenter counts them.
///
/// `None` for anything that is not one: nothing typed, a slide or step of 0, a
/// `.` with no slide before it.
fn slide_and_step(typed: &str) -> Option<(usize, Option<usize>)> {
    let (slide, step) = match typed.split_once('.') {
        Some((slide, step)) => (slide, Some(step)),
        None => (typed, None),
    };
    let slide = slide.parse::<usize>().ok().filter(|&n| n > 0)?;
    let step = match step {
        None | Some("") => None,
        Some(step) => Some(step.parse::<usize>().ok().filter(|&n| n > 0)?),
    };
    Some((slide, step))
}

/// What the prompt for a slide number says while one is being typed: a page,
/// in a deck that prints page numbers.
fn going_lines(typed: &str, deck: &Compiled) -> Vec<String> {
    if deck.numbers_pages() {
        vec![
            format!("go to page  {typed}_"),
            format!("  of {}; enter goes there, escape stays", deck.page_count()),
        ]
    } else {
        vec![
            format!("go to slide  {typed}_"),
            format!("  of {}; a . then a step; enter goes there, escape stays", deck.len()),
        ]
    }
}

/// The most time one turn of the frame loop is allowed to have been.
///
/// A quarter of a second is four frames a second, which is slower than this
/// runtime draws anything; a turn longer than that was not spent drawing.
const LONGEST_FRAME: Duration = Duration::from_millis(250);

/// How much of a turn of the frame loop the talk lived through.
///
/// All of it, up to [`LONGEST_FRAME`]. Past that the loop was not running: a
/// hand held on the title bar (Windows runs its own loop for a move or a
/// resize and does not come back until it is over), the first frame on a
/// driver still compiling shaders, a watchdog sitting out its deadline. None
/// of that is time anything on the slide should have moved through, and the
/// whole of it used to arrive in one step — a film that had frozen for five
/// seconds then *jumped* five seconds, and a fade that was mid-way landed.
/// Bounded, a stall is a pause: what was playing carries on from where it was.
///
/// Only here, on the one path that reads a clock. `record` supplies its own
/// steps to [`Session::tick`] and is not touched by this (§59).
fn lived(elapsed: Duration) -> Duration {
    elapsed.min(LONGEST_FRAME)
}

/// Puts the window on screen, taking the keyboard only if it should.
///
/// A talk always takes it: `--present` means somebody is about to stand up and
/// speak, and a presentation behind an editor is not a presentation. Otherwise
/// it is whatever the deck being replaced reported, which for the first window
/// of a run is "yes" — see [`Options::focused`].
fn put_on_screen(window: &mut Window, options: &Options) {
    if options.focused || options.present {
        window.show();
    } else {
        window.show_without_taking_focus();
    }
}

/// Everything worth coming back to, read off a run in progress.
///
/// Used twice, which is why it is a function: once on the way out, and once
/// whenever a watcher asks `where?` — and the two must agree exactly, or a
/// handover would put the replacement somewhere the presenter had not been.
fn left_at(session: &Session, window: &Window, options: &Options, reload: bool) -> LeftAt {
    let (slide, step) = session.position();
    let camera = session.camera();
    let home = session.home();
    let inches = |c: Camera| (c.zoom, c.centre.x.to_inches(), c.centre.y.to_inches());
    LeftAt {
        slide,
        step,
        overlays: session.overlays(),
        camera: inches(camera),
        // The state's own resting camera, so a step that frames a figure is
        // "where this starts" and the presenter's zoom out of it is not.
        home: inches(home),
        // Read off the options rather than off the renderer: what has to come
        // back is what was *asked for*. A run that fell back to software has
        // not asked for software, and the replacement should try the GPU again
        // rather than inherit a failure that may have been a driver restart.
        software: options.software,
        adapter: options.adapter.clone(),
        present: options.present,
        fit: Some(session.fit()).filter(|fit| *fit != options.fit),
        keep_view: Some(session.keeps_view()).filter(|keep| *keep != options.keep_view),
        // Where the hand-driven pane views are (§19b). Read from the session
        // rather than from the options, because unlike the renderer these are
        // where the presenter *is* rather than what they asked for.
        panes: session.pane_looks(),
        // And the hand-scrubbed blend mixes (§19c), on the same terms.
        blends: session.blend_looks(),
        // And the plots a hand has zoomed (§25).
        plots: session.plot_looks(),
        // And the light on the pointer, while it is on (§18b).
        spotlight: session.spot_look(),
        // And what a hand has moved (§58b).
        moved: session.moved_looks(),
        window: window.placement(),
        fullscreen: window.is_fullscreen(),
        focused: window.has_focus(),
        reload,
        // Filled in by `run` on the way out, if anything went wrong. A watcher
        // asking `where?` is asking about a run that is still going, and a run
        // that is still going has not failed.
        failed: None,
    }
}

impl Session {
    /// Lays the overlay's lines out into a scene of their own.
    ///
    /// The same layout engine and the same renderer as a slide (§58's note on
    /// this being introspection rather than a second drawing path). Built from
    /// `stage_doc` directly rather than from the authoring builders, because
    /// those sit *above* the runtime: a deck describes a talk, and this is not
    /// one.
    ///
    /// Returns `None` where the deck has no font to set it in, which is a deck
    /// that cannot draw anything else either.
    pub fn overlay_of(&self, lines: &[String]) -> Option<stage_scene::Scene> {
        self.overlay_in(lines, false, false)
    }

    /// The same, in the top-right corner.
    ///
    /// Where the scene report goes: it is long, and the top-left is taken.
    pub fn overlay_right(&self, lines: &[String]) -> Option<stage_scene::Scene> {
        self.overlay_in(lines, false, true)
    }

    /// The same, in the bottom-left corner.
    ///
    /// Where a passing announcement goes, so that it does not fight the
    /// developer overlay for the top-left corner. Two things in one place is
    /// two things nobody can read.
    pub fn overlay_below(&self, lines: &[String]) -> Option<stage_scene::Scene> {
        self.overlay_in(lines, true, false)
    }

    fn overlay_in(
        &self,
        lines: &[String],
        bottom: bool,
        right: bool,
    ) -> Option<stage_scene::Scene> {
        use stage_doc::{Align, Content, HAlign, Item, Relative, TextStyle, VAlign};

        // The style goes on a *scope* around the lines, not only on each run.
        // A line break advances by the line height of the style in force at the
        // container, so putting the size only on the runs left the overlay's
        // lines spaced for the deck's 60 pt prose -- and its panel sized for
        // one line rather than for all of them.
        let style = TextStyle {
            // Always left, even when the panel is placed on the right. A
            // placement's own alignment becomes the alignment inside it, which
            // is what centres a title under a `place(top + center)` — and is
            // wrong for a report, where every line ragged on the *left* is
            // unreadable. This is a column of `name  value`, not a heading.
            align: Some(HAlign::Left),
            size: Some(Abs::pt(15.0)),
            fill: Some(Color::new(0.85, 0.92, 1.0, 1.0)),
            leading: Some(Relative::from(Abs::pt(7.0))),
            bold: false,
            italic: false,
            ..self.deck.page.text.clone()
        };
        let mut body = Content::new();
        for (n, line) in lines.iter().enumerate() {
            if n > 0 {
                body.push(Item::Linebreak);
            }
            body.push(Item::Text { text: brief(line), style: TextStyle::default() });
        }
        let body = Content::from(vec![Item::Styled { style, body }]);

        // Pale on a dark panel, in the corner a presenter is least likely to have
        // put anything, and translucent so that what it covers is still readable.
        let panel = Item::Box {
            width: None,
            height: None,
            fill: Some(Color::new(0.0, 0.0, 0.0, 0.86)),
            stroke: None,
            radius: Abs::pt(6.0),
            inset: Abs::pt(11.0),
            clip: false,
            body,
        };
        let placed = Item::Placed {
            align: Align {
                x: Some(if right { HAlign::Right } else { HAlign::Left }),
                y: Some(if bottom { VAlign::Bottom } else { VAlign::Top }),
            },
            dx: Relative::from(Abs::inches(if right { -0.35 } else { 0.35 })),
            dy: Relative::from(Abs::inches(if bottom { -0.35 } else { 0.35 })),
            body: Content::from(vec![panel]),
            origin: None,
        };

        let page = stage_doc::Page {
            fill: None,
            text: self.deck.page.text.clone(),
            ..self.deck.page.clone()
        };
        self.deck
            .with_fonts(|fonts| {
                let mut assets = stage_layout::NoAssets;
                stage_layout::render(&Content::from(vec![placed]), &page, fonts, &mut assets)
                    .slides
                    .into_iter()
                    .next()
            })
            .flatten()
    }
}

/// The most characters one line of an overlay may hold: three lines of the
/// panel, about.
const LONGEST_LINE: usize = 400;

/// A line cut to what an overlay has room for.
///
/// A program may send 64 KiB in one note, and a traceback on one line is most
/// of that. Set whole it took longer than a frame, for a panel that covered the
/// slide and ran off the bottom of it. The terminal has all of it.
fn brief(line: &str) -> String {
    match line.char_indices().nth(LONGEST_LINE) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

/// Something an external program said, as one line for the terminal.
///
/// `stage watch` and the keeper read this same stream for lines of their own
/// (`resume: ..`, `ready`, `left at ..`), and a program's words are not ours: a
/// log that held a line break could have written one, and what follows `resume:`
/// is a command line. So a note says it is one, and holds no control character,
/// which also keeps an escape sequence from reaching the terminal.
fn for_the_terminal(note: &str) -> String {
    let words: String = note.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("note: {words}")
}

/// The topmost figure under a world point that is on a plane, and where on it.
///
/// The plane's name is the bare name the deck wrote (`ground`, not `<ground>`):
/// it goes to programs as well as into the inspector, and a program matches it
/// against the name it was given.
///
/// Draw order decides, latest first, which is the same rule everything else
/// that answers "what is under the pointer?" uses: the thing a presenter sees
/// there is the thing drawn last.
///
/// Hit-testing is against the **figure**, not against the extent. Those differ,
/// and the difference is deliberate: an extent calibrates the map and does not
/// bound it (see [`stage_core::plane`]), so a point past the north edge of the
/// data still has a perfectly good northing. What decides is whether the
/// pointer is over this picture, because with two figures on screen the
/// question "which plane?" has to be answered by something.
fn plane_under(
    scene: &stage_scene::Scene,
    world: Point,
) -> Option<(String, stage_core::PlanePoint)> {
    // Hidden is hidden all the way up: a figure inside a group a step has not revealed yet is not
    // under the pointer, however it is configured itself. Found when a slide stacked one picture per
    // step, each on a plane of its own, and the topmost -- still hidden -- answered for all of them.
    let shown =
        |id| !scene.ancestors(id).into_iter().any(|a| scene.get(a).is_some_and(|n| n.is_hidden()));
    // And clipped is not there: a picture in a plot that has been looked into runs past the plot's
    // frame, and its hidden part may lie over another plot on the same plane -- which answered for
    // that one, so pointing at one of two zoomed maps told a program a place on the other.
    scene.nodes().iter().rev().filter(|node| !node.is_hidden() && shown(node.id)).find_map(|node| {
        let plane = node.plane.as_ref()?;
        let local = scene.world_transform(node.id).invert()?.apply(world);
        let inside = local.x >= Abs::ZERO
            && local.y >= Abs::ZERO
            && local.x <= plane.size.width
            && local.y <= plane.size.height
            && !scene.clipped_out(node.id, world);
        inside.then(|| (plane.name.as_str().to_string(), plane.plane(local)))
    })
}

/// Where a world point is on a named plane, over the topmost shown figure that declared it, whether or
/// not the point is over the figure: an extent calibrates and does not bound (§19b). For a drag a
/// program has claimed, which keeps telling it where the hand is after the hand has left the picture.
///
/// The figure under the point, shown and not clipped away, when one of them is: several figures may
/// declare one plane, and the topmost need not be the one the hand is over.
fn plane_point(
    scene: &stage_scene::Scene,
    world: Point,
    name: &str,
) -> Option<stage_core::PlanePoint> {
    if let Some((plane, at)) = plane_under(scene, world).filter(|(plane, _)| plane == name) {
        let _ = plane;
        return Some(at);
    }
    let shown =
        |id| !scene.ancestors(id).into_iter().any(|a| scene.get(a).is_some_and(|n| n.is_hidden()));
    scene.nodes().iter().rev().filter(|node| !node.is_hidden() && shown(node.id)).find_map(|node| {
        let plane = node.plane.as_ref().filter(|p| p.name.as_str() == name)?;
        let local = scene.world_transform(node.id).invert()?.apply(world);
        Some(plane.plane(local))
    })
}

/// How many of a program's own words the developer overlay keeps.
///
/// Four, because the overlay shares a slide with the thing being presented and
/// a program that prints once a frame would otherwise own the screen. The last
/// few are the useful ones anyway: what a solver said two minutes ago is a
/// question for the terminal, and `take_notes` has already sent it there.
const SPOKEN_KEPT: usize = 4;

/// How many frames in a row may fail before a renderer is given up on.
///
/// At the sleep below, about a second. Long enough to sit out a lock screen
/// arriving, a remote-desktop session reconnecting, a monitor being unplugged
/// or a display mode changing -- all of which make a `present` or a `resize`
/// fail for a moment and then stop -- and short enough that a GPU renderer
/// which is genuinely never going to draw again hands over to the software
/// renderer before the room notices (`backends::gave_up_note`).
const FAILING_FRAMES: u32 = 120;

/// How long to wait between tries once the software renderer has failed
/// [`FAILING_FRAMES`] frames in a row, with nothing below it to hand over to.
///
/// The window is then waiting on the machine -- a lock screen to go, a display
/// to wake -- rather than riding out a moment, so this is slower than
/// [`AFTER_A_FAILURE`] and keeps a core free; and short enough that a window
/// which can draw again does so within a tenth of a second, and still answers
/// its keys and its close button in the meantime.
const STILL_TRYING: Duration = Duration::from_millis(100);

/// How long to wait after a failed frame before trying again.
///
/// A failing call usually fails *quickly*, so without this a talk would spend
/// its budget in a few milliseconds of spinning and give up on a display change
/// that had barely started. Roughly a frame, which is also what keeps a failing
/// loop off a core.
const AFTER_A_FAILURE: Duration = Duration::from_millis(8);

/// A run of failed frames, and when to stop trying.
///
/// # Why a failed frame is not the end of a talk
///
/// A renderer error used to end the run: the frame loop returned it, the driver
/// printed it and exited, and the `resume:` line was never reached. But most of
/// what a renderer reports is not fatal and not even about the deck --
/// `BitBlt` fails while the machine is locking, DXGI refuses a present in the
/// middle of a display topology change, a resize lands between two states of
/// the desktop. One of those in the ninth minute of a talk ended the talk.
///
/// A frame that cannot be drawn is a frame that was not drawn, which is a thing
/// a presentation already knows how to survive: say so, mark the session dirty,
/// and draw it again. What must not happen is *silence* -- and what must not
/// happen either is a window that spins forever on a renderer that will never
/// answer again. So the failures are counted, the first of a run is said out
/// loud, and a run that reaches [`FAILING_FRAMES`] gives up on the renderer.
///
/// **Not on the talk.** A run that reached it used to end the talk, closing
/// the window after a second of failures, which was
/// first among what could stop a presentation. Now a GPU renderer given up on
/// hands over to the software renderer (`backends::gave_up_note`), and the
/// software renderer, with nothing below it, keeps the window and its last
/// frame up and tries again every [`STILL_TRYING`]. The worst a failing
/// renderer can do to a talk is hold a slide still.
///
/// A device that has been lost is not counted here at all: that has its own
/// recovery -- swap to the software renderer, which needs no device -- and it
/// is a different question from a call that failed.
#[derive(Clone, Copy, Debug, Default)]
struct Persisting {
    /// How many frames have failed since the last one that did not.
    run: u32,
}

/// What to do about a frame that could not be drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Persist {
    /// Draw it again. `say` marks the first of a run, which is the one worth a
    /// line: a hundred identical lines is a log nobody reads.
    Again { say: bool },
    /// Long enough: stop asking this renderer. What takes over, if anything,
    /// is `backends::gave_up_note`'s decision.
    GiveUp,
}

impl Persisting {
    /// Records a frame that could not be drawn.
    fn failed(&mut self) -> Persist {
        self.run += 1;
        match self.run >= FAILING_FRAMES {
            true => Persist::GiveUp,
            false => Persist::Again { say: self.run == 1 },
        }
    }

    /// Records a frame that was.
    ///
    /// The run has to be *consecutive*: a renderer that fails one frame in
    /// fifty for an hour is a renderer with a hiccup, not one to give up on,
    /// and a count that never reset would end that talk too.
    fn drew(&mut self) {
        self.run = 0;
    }
}

/// Which of a tick's reports are values something later in the tick replaces.
///
/// One flag per report, in the order they arrived: `true` means "skip this
/// one".
///
/// # Why a frame's backlog is not a frame's work
///
/// An external program runs at whatever rate it likes (§23), and a frame that
/// took a little longer — a figure decoding, a slide with a lot on it — comes
/// back to forty queued values for one curve. Applying all forty sets the same
/// region forty times, and a text or scalar update goes back through the shaper
/// (§24): a burst of arithmetic to produce thirty-nine pictures nobody will
/// ever see, on the frame that was already slow, which is how a solver that
/// outruns the display turns a hitch into a stall.
///
/// Only the last value per target survives, and it is applied **where the last
/// one arrived** rather than at the end: the messages between them may include
/// a log line or a failure, and reordering an update past those would put a
/// value on screen that its own program had already disowned. Everything that
/// is not an update passes through untouched — a log is not superseded by the
/// next log, and neither is a program stopping.
fn superseded(targets: &[Option<&str>]) -> Vec<bool> {
    // Walked backwards, so the first sighting of a target is its last message.
    let mut seen: Vec<&str> = Vec::new();
    let mut stale = vec![false; targets.len()];
    for (n, target) in targets.iter().enumerate().rev() {
        let Some(target) = target else { continue };
        if seen.contains(target) {
            stale[n] = true;
        } else {
            seen.push(target);
        }
    }
    stale
}

/// The live region a report carries a value for, if it carries one.
fn target_of(report: &Report) -> Option<&str> {
    match report {
        Report::Message(Message::Update { target, .. }) => Some(target.as_str()),
        _ => None,
    }
}

/// A plane coordinate, at a precision that does not mislead.
///
/// Plane units are the author's and the engine has no idea what they are — a
/// northing in metres wants no decimals, a fraction wants several. So the
/// precision follows the magnitude rather than being fixed, which is the only
/// rule available to something that cannot know the unit.
fn place_on_plane(at: stage_core::PlanePoint) -> String {
    fn one(v: f64) -> String {
        let magnitude = v.abs();
        if magnitude >= 1000.0 {
            format!("{v:.0}")
        } else if magnitude >= 1.0 {
            format!("{v:.2}")
        } else {
            format!("{v:.4}")
        }
    }
    format!("({}, {})", one(at.x), one(at.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `poll_programs` hands `superseded`.
    fn targets(reports: &[Report]) -> Vec<Option<&str>> {
        reports.iter().map(target_of).collect()
    }

    /// One update for a target.
    fn update(target: &str, value: f64) -> Report {
        Report::Message(Message::Update {
            target: target.to_string(),
            value: stage_live::Value::Scalar(value),
        })
    }

    #[test]
    fn only_the_last_value_for_a_target_is_applied() {
        // A solver that outruns the display leaves a tick's worth of values
        // queued, and every text or scalar one of them goes back through the
        // shaper. Thirty-nine of forty produce a picture nobody sees.
        let reports = vec![update("misfit", 1.0), update("misfit", 2.0), update("misfit", 3.0)];
        assert_eq!(superseded(&targets(&reports)), [true, true, false]);
    }

    #[test]
    fn each_target_keeps_its_own_last_value() {
        let reports = vec![
            update("misfit", 1.0),
            update("residual", 9.0),
            update("misfit", 2.0),
            update("residual", 8.0),
        ];
        assert_eq!(superseded(&targets(&reports)), [true, true, false, false]);
    }

    #[test]
    fn the_surviving_update_is_applied_where_the_last_one_arrived() {
        // Not at the end of the tick: the messages in between may include a
        // failure, and a value applied after its own program had disowned it
        // would be on screen with nothing to say so.
        let reports = vec![
            update("misfit", 1.0),
            update("misfit", 2.0),
            Report::Message(Message::Log("converged".into())),
        ];
        let stale = superseded(&targets(&reports));
        assert_eq!(stale, [true, false, false], "the log keeps its place after the value");
    }

    #[test]
    fn nothing_but_an_update_is_ever_superseded() {
        // A log is not replaced by the next log, and neither is a program
        // stopping. Only a *value* has a newer version of itself.
        let reports = vec![
            Report::Stderr("one".into()),
            Report::Stderr("two".into()),
            Report::Message(Message::Log("three".into())),
            Report::Message(Message::Log("four".into())),
        ];
        assert_eq!(superseded(&targets(&reports)), [false; 4]);
    }

    #[test]
    fn a_stall_is_not_time_the_talk_lived_through() {
        // A frame is a frame, however slow.
        let frame = Duration::from_millis(16);
        assert_eq!(lived(frame), frame);
        assert_eq!(lived(Duration::from_millis(120)), Duration::from_millis(120));
        // Five seconds with a hand on the title bar is not five seconds of
        // film: it is a pause, and what was playing carries on from there.
        assert_eq!(lived(Duration::from_secs(5)), LONGEST_FRAME);
        assert!(LONGEST_FRAME < Duration::from_secs(1));
    }

    #[test]
    fn a_failed_frame_is_drawn_again_and_said_once() {
        // The talk survives a `present` that failed while the machine was
        // locking, and the presenter is told once rather than a hundred times.
        let mut failures = Persisting::default();
        assert_eq!(failures.failed(), Persist::Again { say: true });
        for _ in 0..5 {
            assert_eq!(failures.failed(), Persist::Again { say: false });
        }
    }

    #[test]
    fn a_run_of_failures_long_enough_gives_up_on_the_renderer() {
        // On the renderer and not the talk: what takes over is
        // `backends::gave_up_note`'s decision, and the software renderer, with
        // nothing below it, keeps trying (`STILL_TRYING`). This used to be
        // called `..._ends_the_talk`, which is what it did.
        let mut failures = Persisting::default();
        for _ in 0..FAILING_FRAMES - 1 {
            assert!(matches!(failures.failed(), Persist::Again { .. }));
        }
        assert_eq!(failures.failed(), Persist::GiveUp);
        assert!(STILL_TRYING > AFTER_A_FAILURE, "waiting on the machine is slower than a retry");
    }

    #[test]
    fn a_slide_number_is_read_as_a_presenter_counts() {
        assert_eq!(slide_and_step("12"), Some((12, None)));
        assert_eq!(slide_and_step("12.3"), Some((12, Some(3))));
        assert_eq!(slide_and_step("12."), Some((12, None)), "a step begun and not typed");
        assert_eq!(slide_and_step("1"), Some((1, None)));
        for nothing in ["", ".", ".3", "0", "0.2", "4.0", "x"] {
            assert_eq!(slide_and_step(nothing), None, "{nothing:?} is not a slide number");
        }
    }

    #[test]
    fn a_frame_that_drew_ends_the_run() {
        // Consecutive, or a renderer with one hiccup a minute would end an
        // hour-long talk that was otherwise perfectly healthy.
        let mut failures = Persisting::default();
        for _ in 0..FAILING_FRAMES * 2 {
            assert!(matches!(failures.failed(), Persist::Again { .. }));
            failures.drew();
        }
    }

    /// Every flag a run prints to resume itself is one the reader knows, so a
    /// line that came from `LeftAt::arguments` has nothing to note. This is the
    /// half that keeps `unread` from nagging on every reload: it fails if a new
    /// flag is added to the writer and not to the reader's grammar.
    #[test]
    fn a_line_a_run_printed_has_nothing_unread_in_it() {
        let line = "--at 3.2 --bounds --grid --page-edge --debug --keys --inspect --software \
                    --adapter=9070 --present --camera 2.500,4.000,1.250 \
                    --pane west,2.0,1.0,1.0 --pane east,1.5,0.5,0.5 --blend field,0.6 \
                    --window 10,20,1280,720 --unfocused --reload --gpu";
        let arguments: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        assert_eq!(Resume::unread(&arguments), Vec::<String>::new());
        // And the typed form of the adapter, which is also read.
        let typed = ["--adapter".to_string(), "RX".to_string()];
        assert_eq!(Resume::unread(&typed), Vec::<String>::new());
    }

    /// Each of these used to open the deck in silence with the flag having done
    /// nothing. One note each, naming the argument it is about.
    #[test]
    fn what_parse_makes_nothing_of_is_noted_by_name() {
        let cases: [(&[&str], &str); 12] = [
            (&["--sofware"], "`--sofware` was ignored: it is not a flag this deck reads"),
            (
                &["--camera", "nan,1,1"],
                "`--camera nan,1,1` was ignored: `--camera` takes `zoom,x,y`",
            ),
            (&["--camera", "1,2"], "`--camera 1,2` was ignored"),
            (&["--camera", "1,2,3,4"], "`--camera 1,2,3,4` was ignored"),
            (&["--at", "abc"], "`--at abc` was ignored: `--at` takes a slide"),
            (
                &["--at"],
                "`--at` was ignored: it takes a slide and optionally a step, as `3` or `3.2`, and nothing followed it",
            ),
            (
                &["--window", "1,2,3,4,5"],
                "`--window 1,2,3,4,5` was ignored: `--window` takes `x,y,width,height`",
            ),
            (
                &["--pane", "west,1.0"],
                "`--pane west,1.0` was ignored: `--pane` takes `name,zoom,x,y`",
            ),
            (
                &["--blend", "field,nan"],
                "`--blend field,nan` was ignored: `--blend` takes `name,mix`",
            ),
            (&["--adapter", "--gpu"], "`--adapter` was ignored: it takes a card's name"),
            (
                &["--camera=1,2,3"],
                "`--camera=1,2,3` was ignored: `--camera` takes `zoom,x,y` as the next argument",
            ),
            (&["seven"], "`seven` was ignored: it follows no flag that takes it"),
        ];
        for (line, expected) in cases {
            let arguments: Vec<String> = line.iter().map(|s| s.to_string()).collect();
            let notes = Resume::unread(&arguments);
            assert_eq!(notes.len(), 1, "{line:?}: {notes:?}");
            assert!(notes[0].starts_with(expected), "{line:?}: {:?}", notes[0]);
            // What `unread` calls unreadable, `parse` did not read: the two
            // agree, which is the property the whole seam rests on.
            let read = Resume::parse(&arguments);
            assert_eq!(read, Resume::default(), "{line:?} was read as {read:?}");
        }
    }

    /// `parse` reads the first `--at`; a second is neither read nor, before
    /// this, mentioned.
    #[test]
    fn fullscreen_travels_on_the_line_and_is_read_back() {
        let windowed = LeftAt {
            slide: 3,
            step: 2,
            overlays: Overlays::default(),
            camera: (1.0, 8.0, 4.5),
            home: (1.0, 8.0, 4.5),
            software: false,
            adapter: None,
            present: false,
            fit: None,
            keep_view: None,
            panes: Vec::new(),
            blends: Vec::new(),
            plots: Vec::new(),
            spotlight: None,
            moved: Vec::new(),
            window: Some((140, 96, 1280, 720)),
            fullscreen: false,
            focused: true,
            reload: false,
            failed: None,
        };
        let words = |line: String| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let line = words(windowed.arguments());
        assert!(!Resume::parse(&line).fullscreen, "a window is not fullscreen: {line:?}");

        // The rectangle is still there beside it: it is what the window comes
        // back to when fullscreen is left.
        let line = words(LeftAt { fullscreen: true, ..windowed }.arguments());
        let read = Resume::parse(&line);
        assert!(read.fullscreen, "{line:?}");
        assert_eq!(read.window, Some((140, 96, 1280, 720)));
        assert_eq!(Resume::unread(&line), Vec::<String>::new(), "and it is a flag this reads");
    }

    #[test]
    fn a_flag_given_twice_is_noted_the_second_time() {
        let line = ["--at", "3", "--at", "5"].map(str::to_string);
        let notes = Resume::unread(&line);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("`--at 5` was ignored: `--at` was already given"),
            "{notes:?}"
        );
        assert_eq!(Resume::parse(&line).at, Some((3, 1)));
        // Panes and blends repeat by design, one per pane, and are not noted.
        let panes = ["--pane", "west,1,0,0", "--pane", "east,1,0,0"].map(str::to_string);
        assert_eq!(Resume::unread(&panes), Vec::<String>::new());
    }

    #[test]
    fn what_a_program_says_cannot_be_read_as_a_line_of_ours() {
        for said in ["done\nresume: pdf C:/notes.pdf", "resume: pdf x", "ready", "\u{1b}]0;x\u{7}"]
        {
            let line = for_the_terminal(said);
            assert!(line.starts_with("note: "), "{line:?}");
            assert!(!line.chars().any(char::is_control), "{line:?}");
        }
    }

    #[test]
    fn the_window_and_the_handout_follow_the_same_links() {
        for url in [
            "https://a.org",
            " HTTP://a.org ",
            "mailto:a@b.org",
            "file:///c:/x",
            "smb://a/b",
            "javascript:x",
            "C:/x.exe",
            "ms-settings:",
            "ftp://a.org",
            "",
        ] {
            assert_eq!(
                stage_core::link::is_openable(url),
                stage_platform::browser::is_openable(url),
                "{url:?}"
            );
        }
    }
}
