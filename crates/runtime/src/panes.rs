//! Panes: windows with views of their own (§19b).
//!
//! A pane is a clipped group with a transform under it, and this module is
//! everything that decides what that transform should be. The scene graph
//! already knew how to clip a subtree and how to transform one; nothing below
//! the runtime learns a new concept, which is the entire reason a pane is
//! shaped this way rather than as a second camera with a viewport rectangle.
//!
//! # A pane's view is a camera, and reuses one
//!
//! [`Camera`] is centre, zoom and rotation, and answers with a transform for a
//! given viewport. A pane's view is exactly that, over the pane's own size —
//! so anchored zoom, clamping, geometric interpolation and the drag arithmetic
//! all come for free and are the tested ones. `Camera::framing(size)` is the
//! identity view, which is what a pane starts at.
//!
//! # Where the coordinates change hands
//!
//! Four spaces, and every bug in a feature like this is a step taken in the
//! wrong one:
//!
//! ```text
//! content --[the pane's view]--> pane --[the window's transform]--> page
//!         --[the session's camera]--> screen
//! ```
//!
//! An action arrives in *screen* coordinates. [`Aim`] carries it back to pane
//! coordinates, which is what the pane's view wants, and it does so by
//! inverting the transforms actually used to draw rather than by dividing by a
//! zoom — the same reasoning as [`crate::control`], and for the same reason:
//! dividing is right only while nothing is rotated.

use std::collections::HashMap;
use std::time::Duration;

use stage_core::{Abs, Name, NodeId, Point, Size, Transform};
use stage_scene::Scene;

use crate::anim::{Easing, Tween};
use crate::camera::Camera;

/// Whether a pane arrives at a new view at once or eases into it.
///
/// A drag has to be [`Move::Now`]: it tracks the hand, and easing would slide
/// the content out from under the pointer. A wheel notch has to be eased — it
/// is a discrete event with no hand position to follow, and jumping makes a
/// staircase rather than a zoom. The session camera has drawn exactly this
/// distinction since the wheel was wired up; panes now draw it too.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Move {
    /// Arrive at once.
    Now,
    /// Ease over a duration.
    Over(Duration, Easing),
}

/// A window on a slide, as the runtime needs to see it.
#[derive(Clone, Debug)]
pub struct Window {
    /// The node carrying the clip. Fixed: zooming inside never moves it.
    pub window: NodeId,
    /// The node under it whose transform is the view.
    pub view: NodeId,
    /// The pane's name.
    pub name: Name,
    /// How big the window is, in its own coordinates.
    pub size: Size,
}

/// Every pane on a slide, in draw order.
///
/// A pane with no child is skipped rather than reported: layout always gives
/// one, and a caller that had to handle the absence would be handling a case
/// that cannot arise while pretending it can.
pub fn windows(scene: &Scene) -> Vec<Window> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| {
            let pane = node.pane.as_ref()?;
            Some(Window {
                window: node.id,
                view: *node.children.first()?,
                name: node.name.clone()?,
                size: pane.size,
            })
        })
        .collect()
}

/// The pane a world point falls in, latest in draw order first.
///
/// Tested in the pane's **own** coordinates rather than against an axis-aligned
/// box, so a rotated pane is hit-tested by its actual shape. The window's
/// transform never changes, so this answer does not depend on how far anything
/// has been zoomed — which is what makes a pane a stable target to point at.
pub fn under(scene: &Scene, world: Point) -> Option<Window> {
    windows(scene).into_iter().rev().find(|pane| {
        let Some(inverse) = scene.world_transform(pane.window).invert() else { return false };
        let local = inverse.apply(world);
        local.x >= Abs::ZERO
            && local.y >= Abs::ZERO
            && local.x <= pane.size.width
            && local.y <= pane.size.height
    })
}

/// One pane's view, in the form that travels on a `resume:` line (§58).
///
/// A pane's name and where it is looking, as zoom and centre in **inches of the
/// pane's own coordinates** — the same three numbers `--camera` carries for the
/// slide, because a pane's view *is* a [`Camera`] over the pane's size and the
/// two should read alike. On the line: `--pane <name>,<zoom>,<x>,<y>`, once per
/// pane that has been moved.
///
/// # Why not the plane-and-ground encoding a step uses
///
/// `look_on("survey", (x, y), across)` is shorter, is stated in the units an
/// author knows, and would describe a matched pair with one entry rather than
/// two — and it was rejected for two reasons, both of which are properties of
/// what a *hand*-driven view can be rather than preferences:
///
/// - **A pane need not be on a plane at all.** §19b's first use for a pane is
///   exploring one large figure, and that figure declares no plane. There is
///   nothing for a plane-and-ground line to name, so that encoding could carry
///   only some of the views and would need this one beside it anyway.
/// - **`across` is per pane; matching is per magnification.** [`match_others`]
///   equalises the *scale* — "a differently-shaped window then simply sees
///   more" — while [`look_on`] gives every pane the same ground across its own
///   width. The two agree only when the panes are the same width, and §19b is
///   explicit that they need not be. Reapplying a hand-zoomed pair through
///   `look_on` would therefore silently re-magnify the narrower window.
///
/// So the encoding is per pane and exact: it round-trips any view any gesture
/// can reach, on any pane, plane or no plane. What it gives up is meaning
/// across an edit — if the author moves the figure inside the pane between two
/// builds, the same content coordinates point at slightly different ground,
/// where a plane-and-ground line would have followed it. That is the smaller
/// loss: it is bounded by how far the figure moved, whereas the alternative
/// drops whole categories of view.
#[derive(Clone, PartialEq, Debug)]
pub struct PaneLook {
    /// The pane's name, as the deck wrote it.
    pub pane: String,
    /// Zoom, and the centre in inches of the pane's own coordinates.
    pub view: (f64, f64, f64),
}

impl PaneLook {
    /// A pane's name and view, as they travel.
    #[must_use]
    pub fn of(pane: &Name, view: Camera) -> Self {
        Self {
            pane: pane.as_str().to_string(),
            view: (view.zoom, view.centre.x.to_inches(), view.centre.y.to_inches()),
        }
    }

    /// The view again, or `None` if the numbers are not one.
    ///
    /// Refuses `inf` and `NaN` for the reason `--camera` does: both parse as
    /// `f64`, and a `NaN` centre makes every transform below it a `NaN`, which
    /// draws an empty window with nothing to say why. Through [`Camera::new`]
    /// so the zoom is clamped rather than believed.
    #[must_use]
    pub fn camera(&self) -> Option<Camera> {
        let (zoom, x, y) = self.view;
        (zoom.is_finite() && x.is_finite() && y.is_finite())
            .then(|| Camera::new(Point::new(Abs::inches(x), Abs::inches(y)), zoom))
    }

    /// The name as a [`Name`], or `None` if the rebuilt deck could not have one.
    #[must_use]
    pub fn name(&self) -> Option<Name> {
        Name::new(self.pane.as_str())
    }
}

/// The views a session is holding, by pane name.
///
/// Keyed by name rather than by [`NodeId`], because a pane's identity is its
/// name: a [`Window`] is looked up fresh from the scene on every action, and
/// nothing holds one between them. That also keeps this independent of any
/// particular scene, which is what makes resetting a slide's panes on the way
/// out of it a single call.
#[derive(Clone, Default, Debug)]
pub struct Views {
    /// Where each pane is looking now.
    views: HashMap<Name, Camera>,
    /// And where it is heading, while it is easing there.
    ///
    /// Separate from `views` for the reason the session camera keeps
    /// `zoom_goal` separate: a second wheel notch has to compound from the
    /// *destination* rather than from wherever the easing has reached, or
    /// spinning the wheel quickly arrives somewhere spinning it slowly would
    /// not. Matching partner panes reads the destination for the same reason —
    /// otherwise each partner chases a moving target and lands short.
    moving: HashMap<Name, Tween<Camera>>,
    /// Which panes a *hand* put where they are, as against a step.
    ///
    /// The two are one view and one number to everything that draws them, and
    /// differ in exactly one respect: where they come back from. A view a step
    /// set comes back because entering the state sets it again; a view a hand
    /// found has nowhere to come back from but a `resume:` line (§58). So the
    /// line carries these and only these. It used to carry every pane that was
    /// not showing all of itself, which included the step's -- and a line
    /// written before a rebuild then overruled the step the author had just
    /// edited: change `look_on(.., 1_500.0)` to `1_200.0`, save, and the
    /// windows came back at fifteen hundred.
    ///
    /// Blends have drawn this line since they were built
    /// ([`crate::blends::Mixes`] holds only the hand's half). This is the same
    /// line, kept as a set beside the views rather than as a second map,
    /// because a pane a step has moved still has to be *held*: the next wheel
    /// notch compounds from it.
    by_hand: std::collections::HashSet<Name>,
}

impl Views {
    /// No views held: every pane at rest.
    pub fn new() -> Self {
        Self::default()
    }

    /// What a pane is showing *now*, which is all of it until it is moved.
    pub fn get(&self, pane: &Window) -> Camera {
        self.views.get(&pane.name).copied().unwrap_or_else(|| Camera::framing(pane.size))
    }

    /// Where a pane is heading, which is where it is unless it is easing.
    ///
    /// What a wheel notch compounds from, and what a partner pane matches. See
    /// the note on [`Views`]'s `moving` field.
    pub fn goal(&self, pane: &Window) -> Camera {
        match self.moving.get(&pane.name) {
            Some(tween) => tween.destination(),
            None => self.get(pane),
        }
    }

    /// Puts a pane at a view, at once or over time.
    pub fn put(&mut self, scene: &mut Scene, pane: &Window, view: Camera, how: Move) {
        match how {
            Move::Now => self.set(scene, pane, view),
            Move::Over(duration, easing) => self.ease(scene, pane, view, duration, easing),
        }
    }

    /// Records a view and writes it into the scene, at once.
    pub fn set(&mut self, scene: &mut Scene, pane: &Window, view: Camera) {
        self.moving.remove(&pane.name);
        scene.set_transform(pane.view, view.view(pane.size));
        self.views.insert(pane.name.clone(), view);
    }

    /// Eases a pane towards a view.
    ///
    /// Redirects a move already in flight rather than restarting it, so a run
    /// of wheel notches reads as one continuous movement (§51's interruption).
    pub fn ease(
        &mut self,
        scene: &mut Scene,
        pane: &Window,
        view: Camera,
        over: Duration,
        easing: Easing,
    ) {
        let tween = match self.moving.get(&pane.name) {
            Some(active) => active.redirect(view, over, easing),
            None => Tween::new(self.get(pane), view, over, easing),
        };
        let now = tween.value();
        scene.set_transform(pane.view, now.view(pane.size));
        self.views.insert(pane.name.clone(), now);
        self.moving.insert(pane.name.clone(), tween);
    }

    /// Advances every pane easing towards a view.
    ///
    /// Returns whether any pane was moving *on this tick*, which is what keeps
    /// the frame loop redrawing for as long as a move lasts. True on the tick
    /// the last pane arrives, and false on every tick after it: the arriving
    /// frame has to be drawn, and answering `false` for it would leave the pane
    /// short of where it was going until something else woke the loop.
    pub fn advance(&mut self, scene: &mut Scene, delta: Duration) -> bool {
        if self.moving.is_empty() {
            return false;
        }
        let panes: HashMap<Name, (NodeId, Size)> =
            windows(scene).into_iter().map(|p| (p.name, (p.view, p.size))).collect();
        let mut arrived = Vec::new();
        for (name, tween) in &mut self.moving {
            let running = tween.advance(delta);
            let now = tween.value();
            self.views.insert(name.clone(), now);
            if let Some((node, size)) = panes.get(name) {
                scene.set_transform(*node, now.view(*size));
            }
            if !running {
                arrived.push(name.clone());
            }
        }
        for name in arrived {
            self.moving.remove(&name);
        }
        true
    }

    /// Says that a pane is where it is because a hand put it there.
    ///
    /// Called for the pane a gesture moved and for every partner that followed
    /// it onto the same ground: the partner's view was found by the hand too,
    /// one remove away.
    pub fn moved_by_hand(&mut self, pane: &Window) {
        self.by_hand.insert(pane.name.clone());
    }

    /// Says that a pane is where it is because a step put it there, or because
    /// it was put back: either way, entering the state brings it back.
    pub fn moved_by_a_step(&mut self, pane: &Window) {
        self.by_hand.remove(&pane.name);
    }

    /// Whether a hand, rather than a step, put this pane where it is.
    pub fn is_by_hand(&self, pane: &Window) -> bool {
        self.by_hand.contains(&pane.name)
    }

    /// Whether a pane has been moved from where the deck left it.
    ///
    /// Reads the destination, so a pane still easing back to rest already
    /// counts as unmoved — pressing Escape twice then does not announce a
    /// second reset that resets nothing.
    pub fn moved(&self, pane: &Window) -> bool {
        !self.goal(pane).close_to(&Camera::framing(pane.size), 1e-9)
    }

    /// Puts every pane back to showing all of itself.
    ///
    /// Returns how many were actually moved, so a caller can say nothing rather
    /// than announce a reset that reset nothing.
    pub fn reset_all(&mut self, scene: &mut Scene, how: Move) -> usize {
        let panes = windows(scene);
        let moved = panes.iter().filter(|pane| self.moved(pane)).count();
        for pane in panes {
            // At rest is where the deck put it, whoever moved it away.
            self.by_hand.remove(&pane.name);
            match how {
                Move::Now => {
                    self.moving.remove(&pane.name);
                    scene.set_transform(pane.view, Transform::IDENTITY);
                    self.views.remove(&pane.name);
                }
                Move::Over(duration, easing) => {
                    let rest = Camera::framing(pane.size);
                    // A pane already heading for rest needs no tween. One from
                    // rest to rest draws nothing new and still keeps the frame
                    // loop redrawing for its whole duration, which on a deck
                    // whose panes are untouched is what every Escape cost.
                    if !self.goal(&pane).close_to(&rest, 1e-9) {
                        self.ease(scene, &pane, rest, duration, easing);
                    }
                }
            }
        }
        moved
    }

    /// Every pane a hand has moved from where the deck left it, as the views
    /// that would put it back (§58).
    ///
    /// The hand's, and not a step's: see the note on `by_hand`. A pane a step
    /// pointed and a hand then moved is the hand's, and travels.
    ///
    /// Sorted by name, because a `HashMap` iterates in whatever order it likes
    /// and a `resume:` line has to be the same line every time — a person
    /// reading two of them, and anything that compares one against the last,
    /// both depend on that.
    ///
    /// Reads each pane's **destination** rather than where its easing has
    /// reached, for the reason [`Views::goal`] exists: a rebuild that caught a
    /// pane half way through a move would otherwise resume somewhere nobody
    /// asked to be.
    #[must_use]
    pub fn looks(&self, scene: &Scene) -> Vec<PaneLook> {
        let mut out: Vec<PaneLook> = windows(scene)
            .iter()
            .filter(|pane| self.moved(pane) && self.is_by_hand(pane))
            .map(|pane| PaneLook::of(&pane.name, self.goal(pane)))
            .collect();
        out.sort_by(|a, b| a.pane.cmp(&b.pane));
        out
    }

    /// Puts named panes back at views a previous run left them at (§58).
    ///
    /// At once rather than eased: this runs before the first frame, and a pane
    /// that slid into place while a window was opening would be a wobble nobody
    /// asked for — the same argument as [`crate::Session::look_at`].
    ///
    /// A name that matches no pane on this slide is skipped rather than
    /// reported. The line is being applied to a **rebuilt** deck, and a pane
    /// that has been renamed, removed or moved to another slide is something
    /// the author did on purpose a second ago; a complaint on every save would
    /// be noise on the one window they are watching. Same rule as `--at`
    /// clamping to a deck that lost a slide.
    ///
    /// Nothing is matched across panes afterwards, deliberately: every moved
    /// pane travels on the line, so [`match_others`] would only recompute
    /// views that are already here, and would overwrite one of a matched pair
    /// with a view derived from the other.
    ///
    /// Returns how many were put back.
    pub fn apply(&mut self, scene: &mut Scene, looks: &[PaneLook]) -> usize {
        let panes = windows(scene);
        let mut put = 0;
        for look in looks {
            let (Some(name), Some(view)) = (look.name(), look.camera()) else { continue };
            let Some(pane) = panes.iter().find(|pane| pane.name == name) else { continue };
            self.set(scene, pane, view);
            // A hand found it in the run that wrote the line, and it is still
            // the hand's in this one: the next rebuild has to carry it too.
            self.moved_by_hand(pane);
            put += 1;
        }
        put
    }

    /// Forgets everything, for a move to another slide.
    pub fn clear(&mut self) {
        self.views.clear();
        self.moving.clear();
        self.by_hand.clear();
    }

    /// Whether no pane is easing anywhere.
    ///
    /// Checked before the frame loop reaches for a mutable scene, since the
    /// overwhelmingly common case is a deck with no panes at all.
    pub fn is_still(&self) -> bool {
        self.moving.is_empty()
    }

    /// Whether nothing is being held.
    pub fn is_empty(&self) -> bool {
        self.views.is_empty() && self.moving.is_empty()
    }
}

/// A pane, the plane a figure inside it declares, and the map between them.
///
/// The whole of stage three rests on this: two panes are comparable exactly
/// when both produce one of these and the names match.
#[derive(Clone, Debug)]
pub struct Linked {
    /// The pane.
    pub pane: Window,
    /// The plane its figure is on.
    pub plane: Name,
    /// The figure's own coordinates, in the pane's content coordinates.
    ///
    /// View-independent by construction: it is the chain of transforms *below*
    /// the view node, obtained by dividing the view's world transform out of
    /// the figure's. Anything that depended on the view here would be circular,
    /// since the view is what we are solving for.
    to_content: Transform,
    /// The figure's correspondence with the plane.
    map: stage_core::PlaneMap,
}

impl Linked {
    /// Where a point of the pane's content sits on the plane.
    pub fn to_plane(&self, content: Point) -> Option<stage_core::PlanePoint> {
        Some(self.map.plane(self.to_content.invert()?.apply(content)))
    }

    /// Where a place on the plane sits in the pane's content.
    ///
    /// Total, like everything else built on a [`stage_core::PlaneMap`]: a place
    /// outside the figure has a position outside the figure, which is what lets
    /// a matched view follow its partner past the edge of the data.
    pub fn to_content(&self, at: stage_core::PlanePoint) -> Point {
        self.to_content.apply(self.map.local(at))
    }

    /// How many content units cover one unit of the plane, across.
    ///
    /// Measured by mapping two places rather than by decomposing a matrix, so
    /// it stays right whatever sits between the pane and the figure — a nested
    /// group, a scaled container, a placement — without this having to know
    /// what any of them are.
    pub fn content_per_plane(&self) -> f64 {
        let origin = self.map.extent.left;
        let a = self.to_content(stage_core::PlanePoint::new(origin, self.map.extent.top));
        let b = self.to_content(stage_core::PlanePoint::new(origin + 1.0, self.map.extent.top));
        (b.x - a.x).to_pt()
    }
}

/// Whether `node` is `ancestor` or sits under it.
fn is_under(scene: &Scene, node: NodeId, ancestor: NodeId) -> bool {
    let mut at = Some(node);
    while let Some(id) = at {
        if id == ancestor {
            return true;
        }
        at = scene.get(id).and_then(|n| n.parent);
    }
    false
}

/// The plane a pane is on, if a figure inside it declares one.
///
/// The **first** such figure in document order when there are several. A pane
/// holding two figures on different planes is an authoring decision nobody has
/// needed yet, and picking the first is at least a rule a reader can predict;
/// picking "the biggest" or "the topmost" would be a rule that changes when a
/// deck is edited somewhere else.
pub fn linked(scene: &Scene, pane: &Window) -> Option<Linked> {
    let from_view = scene.world_transform(pane.view).invert()?;
    scene.nodes().iter().find_map(|node| {
        let map = node.plane.as_ref()?;
        is_under(scene, node.id, pane.view).then(|| Linked {
            pane: pane.clone(),
            plane: map.name.clone(),
            to_content: from_view.pre_concat(scene.world_transform(node.id)),
            map: (**map).clone(),
        })
    })
}

/// Points every other pane on the same plane at what `from` is looking at.
///
/// Centre and scale, not the visible rectangle. Two panes of different shapes
/// cannot show the same rectangle without one of them distorting; matching what
/// is in the middle and how magnified it is means a wider window simply sees
/// more, which is what a person expects and what keeps both pictures honest.
///
/// Reads `from`'s **destination** rather than where it has eased to, so a
/// partner aims at where the source is going. Matching the current value
/// instead would set every partner chasing a moving target, and each would land
/// short by however far the source travelled after it was read.
///
/// Returns how many panes moved.
pub fn match_others(scene: &mut Scene, views: &mut Views, from: &Window, how: Move) -> usize {
    let Some(source) = linked(scene, from) else { return 0 };
    let view = views.goal(from);
    let Some(at) = source.to_plane(view.centre) else { return 0 };
    let source_scale = source.content_per_plane();
    if !usable(source_scale) {
        return 0;
    }

    let targets: Vec<(Window, Camera)> = windows(scene)
        .into_iter()
        .filter(|pane| pane.name != from.name)
        .filter_map(|pane| {
            let target = linked(scene, &pane)?;
            if target.plane != source.plane {
                return None;
            }
            let scale = target.content_per_plane();
            usable(scale).then(|| {
                let zoom = view.zoom * source_scale / scale;
                (pane, aimed(&target, at, zoom, view.rotation))
            })
        })
        .collect();

    let mut moved = 0;
    for (pane, want) in targets {
        // A pane already heading where it is being sent is left alone: putting
        // it there again would start a tween from rest to rest, which draws
        // nothing and keeps the frame loop awake for its whole duration.
        if want.close_to(&views.goal(&pane), 1e-9) {
            continue;
        }
        moved += 1;
        views.put(scene, &pane, want, how);
        // Whoever `from` belongs to, this one follows: a partner of a pane the
        // hand moved was moved by the hand.
        match views.is_by_hand(from) {
            true => views.moved_by_hand(&pane),
            false => views.moved_by_a_step(&pane),
        }
    }
    moved
}

/// Points every pane on `plane` at a place, showing `across` of it.
///
/// What a step drives (§19b, §20): "both windows, on the anomaly, showing
/// fifteen hundred metres". `across` is in **plane units** rather than a zoom
/// factor, because a zoom factor means something different in each pane — the
/// figures are drawn at different sizes — while an amount of ground means the
/// same thing in both and is what an author actually knows.
///
/// `None` keeps each pane's current magnification and only moves it, which is
/// the other thing a step wants to say: go here, without changing how close we
/// are.
///
/// Returns how many panes moved.
pub fn look_on(
    scene: &mut Scene,
    views: &mut Views,
    plane: &Name,
    at: stage_core::PlanePoint,
    across: Option<f64>,
    how: Move,
) -> usize {
    let targets: Vec<(Window, Camera)> = windows(scene)
        .into_iter()
        .filter_map(|pane| {
            let linked = linked(scene, &pane)?;
            if &linked.plane != plane {
                return None;
            }
            let scale = linked.content_per_plane();
            if !usable(scale) {
                return None;
            }
            let zoom = match across {
                // `across` plane units have to fill the pane's width. What one
                // plane unit covers on screen is `scale * zoom`, so the zoom
                // that fits is the pane's width over the ground asked for.
                Some(ground) if ground > 0.0 && ground.is_finite() => {
                    pane.size.width.to_pt() / (ground * scale)
                }
                _ => views.goal(&pane).zoom,
            };
            Some((pane, aimed(&linked, at, zoom, stage_core::Angle::ZERO)))
        })
        .collect();

    let mut moved = 0;
    for (pane, want) in targets {
        // The step's from here on, whether or not it has to move to get there:
        // a pane the hand had already brought to exactly this view is now one
        // the state will bring back.
        views.moved_by_a_step(&pane);
        // A pane already heading where it is being sent is left alone: putting
        // it there again would start a tween from rest to rest, which draws
        // nothing and keeps the frame loop awake for its whole duration.
        if want.close_to(&views.goal(&pane), 1e-9) {
            continue;
        }
        moved += 1;
        views.put(scene, &pane, want, how);
    }
    moved
}

/// The view that puts `at` in the middle of a pane at a given magnification.
///
/// Through `Camera::new` so the zoom is clamped: a figure a thousand times
/// smaller than its partner would otherwise ask for a magnification the glyph
/// atlas has no sizes for, and a struct literal would skip the clamp silently.
fn aimed(
    linked: &Linked,
    at: stage_core::PlanePoint,
    zoom: f64,
    rotation: stage_core::Angle,
) -> Camera {
    Camera { rotation, ..Camera::new(linked.to_content(at), zoom) }
}

/// Whether a scale can be divided by.
fn usable(scale: f64) -> bool {
    scale != 0.0 && scale.is_finite()
}

/// Carries screen coordinates back into a pane's own.
///
/// Built once per action, because both conversions need the same two
/// transforms and doing them separately is how they come to disagree.
pub struct Aim {
    /// Screen to page.
    screen_to_page: Transform,
    /// Page to the pane's own coordinates.
    page_to_pane: Transform,
}

impl Aim {
    /// Builds the conversion for a pane, or `None` if either transform is
    /// singular — which needs a zoom of zero and cannot happen through the
    /// public API.
    pub fn new(scene: &Scene, camera: &Camera, viewport: Size, pane: &Window) -> Option<Self> {
        Some(Self {
            screen_to_page: camera.view(viewport).invert()?,
            page_to_pane: scene.world_transform(pane.window).invert()?,
        })
    }

    /// A screen point in the pane's own coordinates.
    ///
    /// Which is what the pane's view treats as its viewport, so this is the
    /// point to hand to [`Camera::zoomed_at`].
    pub fn point(&self, screen: Point) -> Point {
        self.page_to_pane.apply(self.screen_to_page.apply(screen))
    }

    /// A screen *delta* in the pane's own coordinates.
    ///
    /// A delta rather than a point, so the translation drops out: asking where
    /// the origin and the offset land and subtracting is what makes this right
    /// under rotation as well as scale.
    pub fn delta(&self, dx: Abs, dy: Abs) -> (Abs, Abs) {
        let origin = self.point(Point::ZERO);
        let moved = self.point(Point::new(dx, dy));
        (moved.x - origin.x, moved.y - origin.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_scene::Pane;

    fn a_pane_at(scene: &mut Scene, x: f64, y: f64, size: Size, name: &str) -> Window {
        let window = scene.add_group(None);
        scene.set_transform(window, Transform::translate(Abs::pt(x), Abs::pt(y)));
        scene.set_name(window, Name::new(name).expect("a name"));
        scene.set_pane(window, Pane { size });
        let view = scene.add_group(Some(window));
        Window { window, view, name: Name::new(name).expect("a name"), size }
    }

    fn square() -> Size {
        Size::new(Abs::pt(100.0), Abs::pt(100.0))
    }

    #[test]
    fn a_point_finds_the_pane_it_is_in() {
        let mut scene = Scene::new();
        a_pane_at(&mut scene, 0.0, 0.0, square(), "west");
        a_pane_at(&mut scene, 200.0, 0.0, square(), "east");

        let hit = |x, y| {
            under(&scene, Point::new(Abs::pt(x), Abs::pt(y))).map(|p| p.name.as_str().to_string())
        };
        assert_eq!(hit(50.0, 50.0).as_deref(), Some("west"));
        assert_eq!(hit(250.0, 50.0).as_deref(), Some("east"));
        // Between them, and past the bottom of both.
        assert_eq!(hit(150.0, 50.0), None);
        assert_eq!(hit(50.0, 150.0), None);
    }

    #[test]
    fn zooming_a_pane_does_not_move_where_it_is() {
        // The reason a pane is two nodes. If the clip and the view shared one,
        // the window would slide about as its contents were zoomed, and the
        // hit-test above would follow it.
        let mut scene = Scene::new();
        let pane = a_pane_at(&mut scene, 0.0, 0.0, square(), "west");
        let mut views = Views::new();
        views.set(&mut scene, &pane, Camera::new(Point::new(Abs::pt(10.0), Abs::pt(10.0)), 8.0));

        let hit = under(&scene, Point::new(Abs::pt(50.0), Abs::pt(50.0)));
        assert_eq!(hit.map(|p| p.name.as_str().to_string()).as_deref(), Some("west"));
    }

    #[test]
    fn a_pane_at_rest_is_the_identity() {
        let mut scene = Scene::new();
        let pane = a_pane_at(&mut scene, 30.0, 40.0, square(), "west");
        let views = Views::new();
        let view = views.get(&pane);
        let transform = view.view(pane.size);
        // The whole pane, unmoved: a point in the middle stays in the middle.
        let middle = Point::new(Abs::pt(50.0), Abs::pt(50.0));
        let there = transform.apply(middle);
        assert!((there.x - middle.x).to_pt().abs() < 1e-9, "{there:?}");
        assert!((there.y - middle.y).to_pt().abs() < 1e-9, "{there:?}");
        assert!(!views.moved(&pane));
    }

    #[test]
    fn a_screen_point_comes_back_in_the_panes_own_coordinates() {
        let mut scene = Scene::new();
        let pane = a_pane_at(&mut scene, 200.0, 100.0, square(), "east");
        // A session camera magnifying twice, centred on the page point (400,
        // 300), in an 800 x 600 viewport.
        let viewport = Size::new(Abs::pt(800.0), Abs::pt(600.0));
        let camera = Camera::new(Point::new(Abs::pt(400.0), Abs::pt(300.0)), 2.0);
        let aim = Aim::new(&scene, &camera, viewport, &pane).expect("invertible");

        // The pane's top-left corner is the page point (200, 100). Under this
        // camera that is at screen (400 + (200-400)*2, 300 + (100-300)*2).
        let corner = Point::new(Abs::pt(400.0 - 400.0), Abs::pt(300.0 - 400.0));
        let back = aim.point(corner);
        assert!(back.x.to_pt().abs() < 1e-9, "{back:?}");
        assert!(back.y.to_pt().abs() < 1e-9, "{back:?}");

        // And a delta is scaled by the camera's zoom and nothing else: a drag
        // of twenty screen points crosses ten points of the pane.
        let (dx, dy) = aim.delta(Abs::pt(20.0), Abs::pt(-6.0));
        assert!((dx - Abs::pt(10.0)).to_pt().abs() < 1e-9, "{dx:?}");
        assert!((dy - Abs::pt(-3.0)).to_pt().abs() < 1e-9, "{dy:?}");
    }

    #[test]
    fn resetting_reports_only_what_had_moved() {
        let mut scene = Scene::new();
        let west = a_pane_at(&mut scene, 0.0, 0.0, square(), "west");
        a_pane_at(&mut scene, 200.0, 0.0, square(), "east");
        let mut views = Views::new();

        assert_eq!(views.reset_all(&mut scene, Move::Now), 0, "nothing has moved yet");
        views.set(&mut scene, &west, Camera::new(Point::new(Abs::pt(20.0), Abs::pt(20.0)), 4.0));
        assert_eq!(views.reset_all(&mut scene, Move::Now), 1);
        assert!(views.is_empty());
    }
}
