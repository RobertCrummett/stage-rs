//! Slide states, resolved against a laid-out slide.
//!
//! A deck writes steps that name objects (`stage_doc::Step`). This turns them
//! into what the session actually needs: for each state, the drawable
//! properties every affected node should have, and where the camera looks.
//!
//! # Absolute, not incremental
//!
//! Each state carries the *final* value of every node any step touches — not
//! the difference from the state before it. That is what makes moving between
//! states total and order-free: going from state four to state one is the same
//! operation as stepping forward, and no change has to be invertible. A step
//! that dims something twice needs no special handling, because nothing is ever
//! undone.
//!
//! The cost is a few entries per state per named object, which is nothing: the
//! reference decks name a handful of objects per slide.
//!
//! # Resolved once, applied many times
//!
//! Names are matched to nodes when the deck is compiled, so a name that does
//! not resolve is a diagnostic at compile time rather than a key press that
//! quietly does nothing (§17, §34). Applying a state is then a handful of
//! writes into the retained scene: nothing is measured, no glyph reshaped, no
//! image decoded (§24, §67).
//!
//! Design: `docs/design/adr-0013-presentation-states.md`

use std::collections::BTreeMap;

use stage_core::{Abs, Diagnostics, Name, NodeId, PlanePoint, Size, Span, Transform};
use stage_doc::{Change, Slide, Target};
use stage_scene::Scene;

/// What one node looks like in one state.
///
/// Exactly the properties the renderer already reads. A state cannot express
/// anything a node cannot hold, which is what keeps applying one cheap.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NodeState {
    /// Whether it is drawn.
    pub visible: bool,
    /// How opaque, where 1 is as laid out.
    pub opacity: f32,
    /// Where it sits, relative to its parent.
    pub transform: Transform,
}

/// One state of a slide.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// What the presenter would call it, for notes and diagnostics.
    pub label: Option<String>,
    /// How long a move between this state and the one before it takes, as
    /// its step said (`Step::taking`); `None` is the presentation's pace.
    pub taking: Option<std::time::Duration>,
    /// Every node any step touches, with the value it takes here.
    pub nodes: Vec<(NodeId, NodeState)>,
    /// The blends *this state's own step* named (§19c).
    ///
    /// Not "the blends whose layers appear in `nodes`", which is every blend on
    /// the slide in every state: a blend's layers are seeded into state zero so
    /// that stepping back to it restores them, and each state carries the final
    /// value of every node, so the layers are in all of them. Reading `nodes`
    /// to answer "did this step say anything about the blend?" therefore always
    /// answers yes — which is how a step that revealed a label came to snap a
    /// hand-scrubbed map back underneath it.
    ///
    /// Names rather than ids, because that is what [`crate::blends::Mixes`] is
    /// keyed by and because a name survives a live region being laid out again
    /// (§17).
    pub blends: Vec<Name>,
    /// What this state's own step tells each video to do (§26).
    ///
    /// The step's, and not accumulated: a cue is an instruction carried out on
    /// entering the state, and a state whose step said nothing about a video
    /// has nothing to carry out -- which is what lets a film keep running
    /// under a step that reveals a label. Names for the reason `blends` are.
    pub videos: Vec<(Name, stage_doc::Cue)>,
    /// Where the camera looks, resolved from the most recent `Look`.
    pub camera: Framing,
    /// Where the panes look, resolved from the most recent `look_on` (§19b).
    ///
    /// `None` is "every pane showing all of itself", which is where a slide
    /// starts and what `whole_slide` returns to. Resolved and carried on the
    /// state, like the camera, so stepping back lands where stepping forward
    /// did rather than wherever the presenter last spun the wheel.
    pub panes: Option<PlaneView>,
    /// What part of each plot is showing, for every plot any step names (§25).
    ///
    /// Total, like the nodes: a plot some later step zooms is in the first
    /// state too, as the whole of itself, so that stepping back to it draws
    /// the plot the deck drew rather than leaving the last zoom standing.
    pub plots: Vec<(Name, stage_doc::plot::View)>,
    /// The plots *this state's own step* named.
    ///
    /// A different question from which plots are in `plots`, and the one that
    /// decides whether a view a hand found is overruled: a step about the plot
    /// is, and a step that reveals a label beside it is not. The same line a
    /// blend draws, for the same reason (see `blends`).
    pub plots_said: Vec<Name>,
}

/// Where the panes on one coordinate plane look.
#[derive(Clone, PartialEq, Debug)]
pub struct PlaneView {
    /// Which plane, matching what a figure declared.
    pub plane: Name,
    /// Where on it to look.
    pub at: PlanePoint,
    /// How much ground to show, in plane units, or `None` to keep whatever
    /// magnification each pane already has.
    pub across: Option<f64>,
}

/// Where a state's camera sits.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum Framing {
    /// The whole slide. Where every slide starts.
    #[default]
    Whole,
    /// A named object, framed from its bounds (§19).
    ///
    /// Kept as a name rather than a rectangle because the bounds are read from
    /// the scene when the state is entered, and a step may have moved the
    /// object since it was laid out.
    Object(Name),
}

/// A slide's states, and the names the ids in them came from.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Resolved {
    /// The states, in order. Never empty.
    pub states: Vec<State>,
    /// Every name a step mentioned that resolved, with the node it resolved to.
    ///
    /// A [`NodeId`] is a *handle*, and a handle does not survive the subtree it
    /// points into being laid out again: a live update calls
    /// `Scene::clear_children`, which frees every node under the region and
    /// bumps its generation, so a state written before the update addresses
    /// nodes that no longer exist and every write it makes is silently
    /// discarded. The name is what survives (§17), so it is kept — see
    /// `Compiled::re_resolve`, which is what puts the states back in touch with
    /// the scene.
    pub named: Vec<(String, NodeId)>,
}

/// Turns a deck's steps into the states a session moves through.
///
/// Always produces at least one state, so a slide with no steps behaves exactly
/// as it did before states existed.
///
/// `page` resolves the relative part of a shift; a `%` in a step means a
/// fraction of the page, since a step is about the slide rather than about any
/// container within it. `text_size` resolves an `em` for the same reason.
pub fn resolve(
    slide: &Slide,
    scene: &Scene,
    page: Size,
    text_size: Abs,
    diagnostics: &mut Diagnostics,
) -> Resolved {
    // Every name a step mentions, matched to a node once.
    let mut nodes: BTreeMap<&str, NodeId> = BTreeMap::new();
    for wanted in slide.named() {
        match Name::new(wanted).and_then(|name| scene.find(&name)) {
            Some(id) => {
                nodes.insert(wanted, id);
            }
            // §34: an author error, and the exact one §17's stable identity
            // exists to catch — a tag renamed in the body and not in the steps.
            None => diagnostics.warning(
                Span::DETACHED,
                format!(
                    "a step changes \"{wanted}\", which is not on this slide; \
                     tag it in the slide body, or correct the name"
                ),
            ),
        }
    }

    // Where every touched node starts: as it was laid out, except that anything
    // some step *shows* must have been hidden, or showing it would do nothing.
    let hidden: Vec<&str> = slide.revealed().into_iter().map(|(name, _)| name).collect();
    let mut current: BTreeMap<NodeId, NodeState> = BTreeMap::new();
    for (wanted, id) in &nodes {
        let mut base = base_of(scene, *id);
        if hidden.contains(wanted) {
            base.visible = false;
        }
        current.insert(*id, base);
        // A blend's mix lives in its layers, so those are the nodes whose
        // starting values have to be remembered. Seeded here rather than when
        // the first `Change::Blend` is applied, because state 0 is built before
        // any step runs -- and without them in it, stepping back to the first
        // state would leave the presenter looking at whatever the last step
        // dissolved to.
        if let Some(node) = scene.get(*id)
            && node.blend.is_some()
        {
            for layer in &node.children {
                current.insert(*layer, base_of(scene, *layer));
            }
        }
    }

    // Every plot a step speaks about starts whole, and is in every state from
    // the first. A name that is on the slide and holds no plot is said once
    // here, where every other complaint about a step is made, and then left out
    // -- so each step that repeats it is not a fresh diagnostic.
    let mut views: BTreeMap<&str, stage_doc::plot::View> = BTreeMap::new();
    let mut not_plots: Vec<&str> = Vec::new();
    for step in &slide.steps {
        for change in &step.changes {
            let Change::Plot { name, .. } = change else { continue };
            let Some(&id) = nodes.get(name.as_str()) else { continue };
            if !crate::plots::plots_under(scene, id).is_empty() {
                views.entry(name.as_str()).or_insert(stage_doc::plot::View::WHOLE);
            } else if !not_plots.contains(&name.as_str()) {
                not_plots.push(name.as_str());
                diagnostics.warning(
                    Span::DETACHED,
                    format!(
                        "a step zooms \"{name}\", which is on this slide but is not a plot; \
                         name the plot itself with `.name(..)`, or put the tag round it"
                    ),
                );
            }
        }
    }
    let plots_of = |views: &BTreeMap<&str, stage_doc::plot::View>| -> Vec<_> {
        views.iter().filter_map(|(name, view)| Some((Name::new(*name)?, *view))).collect()
    };

    let mut framing = Framing::Whole;
    let mut panes: Option<PlaneView> = None;
    let mut states = vec![State {
        label: None,
        // Nothing comes before it: it is arrived at by a cut.
        taking: None,
        nodes: current.iter().map(|(id, state)| (*id, *state)).collect(),
        camera: framing.clone(),
        panes: panes.clone(),
        plots: plots_of(&views),
        // The slide as written says nothing about any plot: it is where one
        // *starts*, and a presenter who zoomed away from it has not been
        // overruled by it.
        plots_said: Vec::new(),
        // The slide as written names nothing: it is where a blend *starts*, and
        // a presenter who scrubbed away from it has not been overruled by it.
        blends: Vec::new(),
        // And tells no video anything: a slide opens with its videos as the
        // deck placed them, which `go_to` has just rewound them to.
        videos: Vec::new(),
    }];

    for step in &slide.steps {
        // Which blends this step speaks about, which is a different question
        // from which nodes it writes -- see `State::blends`. Collected from the
        // step's own changes, and only for names that resolved, so a typo is
        // the diagnostic `apply_blend` makes rather than a state claiming to
        // name something that is not here.
        let mut blends: Vec<Name> = Vec::new();
        for change in &step.changes {
            if let Change::Blend { name, .. } = change
                && nodes.contains_key(name.as_str())
                && let Some(name) = Name::new(name.as_str())
                && !blends.contains(&name)
            {
                blends.push(name);
            }
        }
        let videos = cues_of(step, &nodes, scene, diagnostics);
        let mut plots_said: Vec<Name> = Vec::new();
        for change in &step.changes {
            let Change::Plot { name, x, y } = change else { continue };
            let Some(view) = views.get_mut(name.as_str()) else { continue };
            // A range that is not one -- a NaN, an infinity, no width -- is
            // said and that axis left as it was, so a mistyped number costs
            // the one axis it was about (§34).
            let mut reach = |axis: &str, said: stage_doc::plot::Reach| match said {
                stage_doc::plot::Reach::Show(lo, hi)
                    if !(lo.is_finite() && hi.is_finite() && lo != hi) =>
                {
                    diagnostics.warning(
                        Span::DETACHED,
                        format!(
                            "a step zooms \"{name}\" from {lo} to {hi} along {axis}, which is \
                             not a range; that axis is left as it was"
                        ),
                    );
                    stage_doc::plot::Reach::Keep
                }
                other => other,
            };
            let (x, y) = (reach("x", *x), reach("y", *y));
            view.x = x.after(view.x);
            view.y = y.after(view.y);
            if let Some(name) = Name::new(name.as_str())
                && !plots_said.contains(&name)
            {
                plots_said.push(name);
            }
        }
        for change in &step.changes {
            apply_change(
                change,
                &nodes,
                scene,
                page,
                text_size,
                &mut current,
                &mut framing,
                &mut panes,
                diagnostics,
            );
        }
        states.push(State {
            label: step.label.clone(),
            taking: step
                .taking
                .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
                .filter(|taking| !taking.is_zero()),
            nodes: current.iter().map(|(id, state)| (*id, *state)).collect(),
            camera: framing.clone(),
            panes: panes.clone(),
            plots: plots_of(&views),
            plots_said,
            blends,
            videos,
        });
    }
    let named = nodes.into_iter().map(|(name, id)| (name.to_string(), id)).collect();
    Resolved { states, named }
}

/// What one step tells each video, checked and gathered by name (§26).
///
/// Checked here because this is where every other complaint about a step is
/// made (§34), and a step carries no diagnostics of its own: a name that is on
/// the slide and has no video in it, a time before the start, a speed that is
/// not one. Each is said and that part of the cue dropped, so a mistyped
/// number costs the one thing it was about.
fn cues_of(
    step: &stage_doc::Step,
    nodes: &BTreeMap<&str, NodeId>,
    scene: &Scene,
    diagnostics: &mut Diagnostics,
) -> Vec<(Name, stage_doc::Cue)> {
    let mut cues: Vec<(Name, stage_doc::Cue)> = Vec::new();
    for change in &step.changes {
        let Change::Video { name, cue } = change else { continue };
        // Not on the slide at all: `resolve` has already said so.
        let (Some(&id), Some(tag)) = (nodes.get(name.as_str()), Name::new(name.as_str())) else {
            continue;
        };
        if !holds_a_video(scene, id) {
            diagnostics.warning(
                Span::DETACHED,
                format!(
                    "a step plays \"{name}\", which is on this slide but is not a video; \
                     put the tag on the `video(..)` itself, or on something around it"
                ),
            );
            continue;
        }
        let mut cue = *cue;
        if cue.at.is_some_and(|at| !(at.is_finite() && at >= 0.0)) {
            diagnostics.warning(
                Span::DETACHED,
                format!(
                    "a step sends \"{name}\" to {} seconds, which is not a time in a video; \
                     it is left where it is",
                    cue.at.unwrap_or_default()
                ),
            );
            cue.at = None;
        }
        if cue.speed.is_some_and(|speed| !(speed.is_finite() && speed > 0.0)) {
            diagnostics.warning(
                Span::DETACHED,
                format!(
                    "a step runs \"{name}\" at a speed of {}, which is not a speed; its speed \
                     is left as it is. To stop a video, `pause` it",
                    cue.speed.unwrap_or_default()
                ),
            );
            cue.speed = None;
        }
        match cues.iter_mut().find(|(seen, _)| *seen == tag) {
            Some((_, said)) => said.and_then(cue),
            None => cues.push((tag, cue)),
        }
    }
    cues
}

/// Whether a node is a video, or has one somewhere under it.
///
/// Under it, because the tag an author writes goes round whatever they put it
/// round: `tag("film", video(..))`, and equally a tagged box with the video and
/// its caption inside.
fn holds_a_video(scene: &Scene, id: NodeId) -> bool {
    !videos_under(scene, id).is_empty()
}

/// Every video node at or below a node.
pub fn videos_under(scene: &Scene, id: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut pending = vec![id];
    while let Some(next) = pending.pop() {
        let Some(node) = scene.get(next) else { continue };
        if matches!(node.kind, stage_scene::NodeKind::Video(_)) {
            found.push(next);
        }
        pending.extend(node.children.iter().copied());
    }
    found
}

/// Folds a blend's mix into the running values (§19c).
///
/// Writes the *layers*, which is where a mix lives. Everything downstream —
/// entering a state, animating between two, exporting, recording — then treats
/// them as it treats any other node the deck asked to change, and knows nothing
/// about blends.
fn apply_blend(
    name: &str,
    id: NodeId,
    to: &stage_doc::Mix,
    scene: &Scene,
    current: &mut BTreeMap<NodeId, NodeState>,
    diagnostics: &mut Diagnostics,
) {
    let Some(stack) = crate::blends::stacks(scene).into_iter().find(|stack| stack.node == id)
    else {
        // The name resolved to something, and that something is not a blend.
        // Worth its own sentence: the generic "not on this slide" message would
        // be a lie, and the author is looking at an object with the right name.
        diagnostics.warning(
            Span::DETACHED,
            format!("a step blends \"{name}\", which is on this slide but is not a blend"),
        );
        return;
    };

    let Some(wanted) = stack.resolve(to) else {
        let stage_doc::Mix::Layer(layer) = to else { return };
        let known = stack.names.join(", ");
        diagnostics.warning(
            Span::DETACHED,
            format!(
                "a step blends \"{name}\" to \"{layer}\", which is not one of its layers; they are: {known}"
            ),
        );
        return;
    };

    // A number off the end of the stack: clamped rather than refused, so the
    // step still moves the blend as far as it can, and reported because it
    // otherwise looks like the wheel stopped working.
    let top = stack.top();
    if wanted < 0.0 || wanted > top {
        diagnostics.warning(
            Span::DETACHED,
            format!(
                "a step blends \"{name}\" to {wanted}, which is outside its {} layer(s); the mix runs from 0 to {top}",
                stack.len()
            ),
        );
    }

    for (layer, state) in stack.at(scene, wanted) {
        // The layer may already be in `current` from an earlier step, which is
        // the ordinary case: this replaces it, and each state carries the final
        // value, exactly as every other change does.
        current.insert(layer, state);
    }
}

/// Every coordinate plane the panes on a slide are on.
///
/// What a `look_on` is checked against. The equivalent of resolving a tag to a
/// node, for a thing that is not a node: a plane nothing on the slide is on is
/// the same author error as a step naming an object that is not there, and
/// deserves the same diagnostic rather than a step that quietly does nothing.
fn planes_on(scene: &Scene) -> Vec<Name> {
    crate::panes::windows(scene)
        .iter()
        .filter_map(|pane| crate::panes::linked(scene, pane).map(|linked| linked.plane))
        .collect()
}

/// A node's properties as laid out.
fn base_of(scene: &Scene, id: NodeId) -> NodeState {
    match scene.get(id) {
        Some(node) => {
            NodeState { visible: node.visible, opacity: node.opacity, transform: node.transform }
        }
        None => NodeState { visible: true, opacity: 1.0, transform: Transform::IDENTITY },
    }
}

/// Folds one change into the running values.
#[allow(clippy::too_many_arguments)]
fn apply_change(
    change: &Change,
    nodes: &BTreeMap<&str, NodeId>,
    scene: &Scene,
    page: Size,
    text_size: Abs,
    current: &mut BTreeMap<NodeId, NodeState>,
    framing: &mut Framing,
    panes: &mut Option<PlaneView>,
    diagnostics: &mut Diagnostics,
) {
    if let Change::LookOn { plane, at, across } = change {
        let Some(name) = Name::new(plane.as_str()) else {
            diagnostics.warning(
                Span::DETACHED,
                format!("a step looks on \"{plane}\", which is not a usable plane name"),
            );
            return;
        };
        let here = planes_on(scene);
        if !here.contains(&name) {
            // §34, and the same error a mistyped tag makes: the step would
            // otherwise do nothing at all, in silence.
            let known = here.iter().map(Name::as_str).collect::<Vec<_>>().join(", ");
            diagnostics.warning(
                Span::DETACHED,
                match known.is_empty() {
                    true => format!(
                        "a step looks on \"{plane}\", but no pane on this slide is on a plane"
                    ),
                    false => format!(
                        "a step looks on \"{plane}\", which no pane on this slide is on; \
                         the panes here are on: {known}"
                    ),
                },
            );
            return;
        }
        // `across` is an amount of ground (§19b), so zero and less are not a
        // zoom that can be shown; and a NaN would put both panes nowhere.
        // Diagnosed and dropped rather than refused whole, so the step still
        // centres the panes on the point it named. The check is here rather
        // than in the builder because a step carries no diagnostics of its
        // own; this is where every other `look_on` complaint is made.
        let across = match across {
            Some(ground) if !(ground.is_finite() && *ground > 0.0) => {
                diagnostics.warning(
                    Span::DETACHED,
                    format!(
                        "a step looks on \"{plane}\" across {ground} of ground, which is not a \
                         positive distance; the panes are centred and their zoom is left alone"
                    ),
                );
                None
            }
            other => *other,
        };
        *panes = Some(PlaneView { plane: name, at: *at, across });
        return;
    }
    if let Change::Look(target) = change {
        // Returning to the whole slide returns the panes with it: two windows
        // still zoomed into a corner is not the whole of anything.
        if matches!(target, Target::Whole) {
            *panes = None;
        }
        *framing = match target {
            Target::Whole => Framing::Whole,
            // A name that does not resolve was already reported; framing the
            // whole slide is the honest fallback, and the diagnostic is what
            // says why.
            Target::Object(name) => {
                Name::new(name.as_str()).map_or(Framing::Whole, Framing::Object)
            }
        };
        return;
    }

    let Some(name) = change.name() else { return };
    let Some(&id) = nodes.get(name) else { return };

    // A blend is the one change whose value is not a property of the node it
    // names: the mix lives in the *layers'* visibility and opacity, so this
    // writes several entries and never touches the blend node itself.
    if let Change::Blend { to, .. } = change {
        apply_blend(name, id, to, scene, current, diagnostics);
        return;
    }

    let Some(state) = current.get_mut(&id) else { return };

    match change {
        Change::Show(_) => state.visible = true,
        Change::Hide(_) => state.visible = false,
        Change::Dim { name, opacity } => {
            if opacity.is_finite() {
                state.opacity = *opacity as f32;
            } else {
                diagnostics.warning(
                    Span::DETACHED,
                    format!("a step dims \"{name}\" to {opacity}, which is not a number; it was left as it was"),
                );
            }
        }
        Change::Shift { name, dx, dy } => {
            let dx = dx.resolve_with(page.width, text_size);
            let dy = dy.resolve_with(page.height, text_size);
            if !(dx.is_finite() && dy.is_finite()) {
                diagnostics.warning(
                    Span::DETACHED,
                    format!("a step moves \"{name}\" by something that is not a number; it was left where it was"),
                );
                return;
            }
            let shift = Transform::translate(dx, dy);
            state.transform = in_page_space(scene, id, state.transform, shift);
        }
        Change::Scale { name, factor } => {
            // The builder clamps a factor that is not a scale -- zero, negative,
            // NaN -- to the smallest usable one, so that the transform keeps an
            // inverse and a later `shift` still moves the object. It cannot
            // say so, because a step carries no diagnostics; this is where
            // every other complaint about a step is made (§34).
            if *factor <= stage_doc::MIN_SCALE {
                diagnostics.warning(
                    Span::DETACHED,
                    format!(
                        "a step scales \"{name}\" by a factor that is not a positive number;                          the object is drawn at the smallest scale there is, which is invisible"
                    ),
                );
            }
            let centre = scene.world_bounds(id).center();
            let about = Transform::translate(centre.x, centre.y)
                .pre_concat(Transform::uniform_scale(*factor))
                .pre_concat(Transform::translate(-centre.x, -centre.y));
            state.transform = in_page_space(scene, id, state.transform, about);
        }
        // All three are handled above: the first two are not about an object
        // at all, and a blend is about its layers rather than about itself.
        //
        // And a video's cue is not a property at all: it is carried on the
        // state as an instruction (`cues_of`), and writes nothing here. Nor
        // does a plot's view, which is the ranges it is lowered over rather
        // than anything a node holds; `resolve` gathers those itself.
        Change::Look(_)
        | Change::LookOn { .. }
        | Change::Blend { .. }
        | Change::Plot { .. }
        | Change::Video { .. } => {}
    }
}

/// Applies a page-space transform to a node that lives somewhere in the tree.
///
/// A step says "move this an inch to the right", meaning an inch on the page —
/// not an inch in whatever rotated, scaled space the node's parents happen to
/// define. So the movement is conjugated into the node's own space, and applied
/// **over** whatever the state has already accumulated:
///
/// ```text
///     T' = P⁻¹ ∘ M ∘ P ∘ T,   P = W ∘ L⁻¹
/// ```
///
/// where `T` is the transform the changes so far have built, `M` the page-space
/// movement, `L` the node's transform as laid out and `W` its world transform.
/// `P` is therefore its parents' contribution alone, which is the part the
/// movement has to be carried through.
///
/// It matters that `M` goes on the **left** of `T` rather than the right. The
/// scene is not written until the fold is finished, so `W` is the *laid-out*
/// world transform on every change, and a version that post-multiplied would
/// compose the movements in the order they were written rather than applying
/// each to the result of the last: a step that scaled a node by two and then
/// shifted it an inch moved it two inches, because the shift went underneath
/// the scale.
fn in_page_space(scene: &Scene, id: NodeId, local: Transform, movement: Transform) -> Transform {
    let world = scene.world_transform(id);
    let base = scene.get(id).map_or(Transform::IDENTITY, |node| node.transform);
    // `P⁻¹ = L ∘ W⁻¹` and `P = W ∘ L⁻¹`, written out rather than inverting `P`
    // itself so there is one inversion of each and no third matrix to name.
    match (world.invert(), base.invert()) {
        (Some(from_world), Some(from_base)) => base
            .pre_concat(from_world)
            .pre_concat(movement)
            .pre_concat(world)
            .pre_concat(from_base)
            .pre_concat(local),
        // A degenerate transform — something scaled to nothing. Moving it
        // cannot mean anything, so leave it where it is rather than produce a
        // NaN.
        _ => local,
    }
}

/// Where a state's camera should sit, given the scene it is looking at.
///
/// Returns `None` when the state frames a named object that has no bounds —
/// which the compile-time diagnostic has already reported — so the caller can
/// leave the camera alone rather than snap it somewhere arbitrary.
pub fn framing_of(
    framing: &Framing,
    scene: &Scene,
    viewport: Size,
    padding: Abs,
) -> Option<crate::Camera> {
    match framing {
        Framing::Whole => Some(crate::Camera::framing(viewport)),
        Framing::Object(name) => {
            let id = scene.find(name)?;
            let bounds = scene.world_bounds(id);
            if bounds.width() > Abs::ZERO && bounds.height() > Abs::ZERO {
                Some(crate::Camera::focus(bounds, viewport, padding))
            } else {
                None
            }
        }
    }
}
