//! Blends: co-registered layers dissolved into one another (§19c).
//!
//! A blend is a named group with one group per layer under it, and the mix —
//! which layer is showing, and how far into the next — *is* those groups'
//! visibility and opacity. There is no second copy of the state anywhere, which
//! is what makes a blend export, record, inspect and zoom without any consumer
//! below this module learning what one is.
//!
//! This module is three things:
//!
//! - **finding** a blend, by name or under the presenter's pointer;
//! - **turning a mix into node properties**, which is [`stage_doc::mixture`]
//!   plus the node ids to write them to;
//! - **the mix a session is holding**, in [`Mixes`], for the half a presenter
//!   drives by hand.
//!
//! # Why the hand-driven mix is session state and the authored one is not
//!
//! A step's mix is resolved into the state's node properties when the deck is
//! compiled, exactly like every other [`stage_doc::Change`]: entering a state
//! writes them, so stepping back lands on the mix the earlier state named
//! however far the presenter had scrubbed in between. Nothing needs to be
//! remembered for that.
//!
//! Scrubbing does need remembering, for the same reason a pane's hand-driven
//! view does: the next notch has to compound from where the last one was
//! *heading* rather than from wherever the ease has reached, or spinning the
//! wheel quickly arrives somewhere spinning it slowly would not. [`Mixes`] is
//! that, keyed by name and cleared on leaving the slide — the same shape, and
//! the same lifetime, as [`crate::panes::Views`].
//!
//! Design: `docs/architecture/blend.md`.

use std::collections::HashMap;

use stage_core::{Name, NodeId, Point, Transform};
use stage_doc::Mix;
use stage_scene::Scene;

use crate::state::NodeState;

/// A blend on a slide, as the runtime needs to see it.
#[derive(Clone, Debug)]
pub struct Stack {
    /// The named group that *is* the blend.
    pub node: NodeId,
    /// What the deck called it.
    pub name: Name,
    /// The layer groups, bottom first.
    pub layers: Vec<NodeId>,
    /// What the deck called each layer, in the same order.
    pub names: Vec<String>,
}

impl Stack {
    /// How many layers it has.
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// Whether it has none, which layout has already complained about.
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// The highest mix that means anything here.
    #[allow(clippy::cast_precision_loss)]
    pub fn top(&self) -> f64 {
        self.layers.len().saturating_sub(1) as f64
    }

    /// Where a [`Mix`] puts this blend, or `None` if it names no layer of it.
    ///
    /// A number passes through unresolved — including one off the end of the
    /// stack, which the caller clamps and reports. A *name* that is not here is
    /// the case worth refusing: it is a typo or a renamed layer, and silently
    /// treating it as zero would dissolve to the wrong map.
    pub fn resolve(&self, to: &Mix) -> Option<f64> {
        match to {
            Mix::At(position) => Some(*position),
            #[allow(clippy::cast_precision_loss)]
            Mix::Layer(name) => {
                self.names.iter().position(|layer| layer == name).map(|index| index as f64)
            }
        }
    }

    /// What each layer looks like at a mix, as the state machinery wants it.
    ///
    /// The transform is the layer group's own, which a blend never touches — it
    /// is carried through so that a [`NodeState`] written from here is complete
    /// and cannot quietly reset a layer some other change had moved.
    pub fn at(&self, scene: &Scene, mix: f64) -> Vec<(NodeId, NodeState)> {
        self.layers
            .iter()
            .zip(stage_doc::mixture(self.layers.len(), mix))
            .map(|(&id, (visible, opacity))| {
                let transform = scene.get(id).map_or(Transform::IDENTITY, |node| node.transform);
                (id, NodeState { visible, opacity, transform })
            })
            .collect()
    }

    /// Writes a mix straight into the scene, with nothing eased.
    pub fn put(&self, scene: &mut Scene, mix: f64) {
        for (id, state) in self.at(scene, mix) {
            scene.set_visible(id, state.visible);
            scene.set_opacity(id, state.opacity);
        }
    }

    /// The mix the scene is showing, read back from the layers themselves.
    ///
    /// The inverse of [`Stack::put`], and the reason a blend keeps no copy of
    /// its own mix: the answer is always available from the thing that is
    /// actually drawn, so nothing can hold a stale one. Mid-dissolve it reports
    /// the fraction currently on screen, which is what a presenter scrubbing by
    /// hand is compounding from when no scrub is already in flight.
    pub fn mix(&self, scene: &Scene) -> f64 {
        self.mix_of(|id| scene.get(id).map(|node| (node.visible, node.opacity)))
    }

    /// The mix a set of layer values amounts to, wherever they are read from.
    ///
    /// [`Stack::mix`] asks the scene, which is what is on screen. The other
    /// two places a layer's value lives are a *state*, which is what the deck
    /// says, and the end of a dissolve in flight, which is where the scene is
    /// going -- and "where does this blend belong?" is a question about those
    /// rather than about a frame part way between them. `look` answers with a
    /// layer's visibility and opacity, or `None` for a layer it knows nothing
    /// about, which is skipped.
    pub fn mix_of(&self, look: impl Fn(NodeId) -> Option<(bool, f32)>) -> f64 {
        let mut top: Option<(usize, f32)> = None;
        for (index, &id) in self.layers.iter().enumerate() {
            let Some((visible, opacity)) = look(id) else { continue };
            if visible {
                top = Some((index, opacity));
            }
        }
        #[allow(clippy::cast_precision_loss)]
        match top {
            // Nothing drawn at all is the bottom of the stack, which is where
            // an empty blend and a blend somebody hid entirely both sit.
            None => 0.0,
            Some((index, opacity)) if opacity >= 1.0 => index as f64,
            // A partly-drawn layer is that far into the dissolve towards it.
            Some((index, opacity)) => (index as f64 - 1.0 + f64::from(opacity)).max(0.0),
        }
    }
}

/// Every blend on a slide, in draw order.
pub fn stacks(scene: &Scene) -> Vec<Stack> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| {
            let blend = node.blend.as_ref()?;
            Some(Stack {
                node: node.id,
                name: node.name.clone()?,
                layers: node.children.clone(),
                names: blend.layers.clone(),
            })
        })
        .collect()
}

/// The blend of a given name, if the slide has one.
pub fn find(scene: &Scene, name: &Name) -> Option<Stack> {
    stacks(scene).into_iter().find(|stack| &stack.name == name)
}

/// Which blend a gesture at a world point is about.
///
/// The topmost one the point falls inside, and — failing that — the only one on
/// the slide.
///
/// # Why "the only one" is a case at all
///
/// A wheel gesture carries a position, so pointing is the natural way to choose
/// between two blends and is what a presenter expects. But the pointer is
/// wherever the hand left it, and a presenter reaching for the wheel to dissolve
/// the one map on the slide should not have to aim first. Falling back to the
/// only blend costs nothing when there is one and is refused the moment there
/// are two, where pointing is the only thing that could have been meant.
///
/// Bounds rather than the pane-style local hit test, because a blend has no size
/// of its own: it is as big as its layers, wherever they ended up. Those bounds
/// come through [`Scene::world_bounds`], so a blend inside a pane is tested
/// where it is actually drawn — under that pane's view — rather than where it
/// was laid out.
pub fn under(scene: &Scene, world: Point) -> Option<Stack> {
    let here = stacks(scene);
    if let Some(hit) =
        here.iter().rev().find(|stack| scene.world_bounds(stack.node).contains(world))
    {
        return Some(hit.clone());
    }
    match here.len() {
        1 => here.into_iter().next(),
        _ => None,
    }
}

/// One blend's mix, in the form that travels on a `resume:` line (§58).
///
/// The blend's name and where it has been scrubbed to: `--blend <name>,<mix>`,
/// once per blend the hand has moved. The name goes first, where a person
/// reading the line finds it, and a name cannot contain a comma — [`Name`]
/// allows only alphanumerics, `_` and `-` — so the two fields are unambiguous.
///
/// # Why a mix rather than the layer names either side of it
///
/// A mix is one number and is already what the feature is about; the layer
/// names would be two strings that reconstruct it only when the rebuilt deck
/// still has both. A blend whose middle layer was deleted a second ago would
/// then carry a line naming something that is gone, where a number simply lands
/// somewhere sensible and is clamped.
///
/// What that costs is the same thing `--pane` costs and is worth writing down:
/// **the number means something different if the layers are reordered between
/// builds**. Insert a map above the first and `0.6` points at a different
/// dissolve. That is bounded by how far the stack moved, and the alternative
/// gives up whole categories of view — see `docs/architecture/blend.md`.
#[derive(Clone, PartialEq, Debug)]
pub struct BlendLook {
    /// The blend's name, as the deck wrote it.
    pub blend: String,
    /// Where it has been scrubbed to, on the stack.
    pub mix: f64,
}

impl BlendLook {
    /// A blend's name and mix, as they travel.
    #[must_use]
    pub fn of(blend: &Name, mix: f64) -> Self {
        Self { blend: blend.as_str().to_string(), mix }
    }

    /// The mix again, or `None` if the number is not one.
    ///
    /// Refuses `inf` and `NaN` for the reason `--camera` and `--pane` do: both
    /// parse as `f64` and neither is a place. A mix off the end of the stack is
    /// *not* refused here — how many layers there are is a question about the
    /// rebuilt deck, which this value has never seen — and is clamped where it
    /// is applied.
    #[must_use]
    pub fn amount(&self) -> Option<f64> {
        self.mix.is_finite().then_some(self.mix)
    }

    /// The name as a [`Name`], or `None` if no deck could have named it.
    #[must_use]
    pub fn name(&self) -> Option<Name> {
        Name::new(self.blend.as_str())
    }
}

/// The mixes a session is holding, by blend name.
///
/// Only the hand-driven half: a blend nobody has scrubbed is not in here, and
/// what it is showing is whatever the deck and the current state put there.
/// Keyed by name rather than by [`NodeId`] for the reason
/// [`crate::panes::Views`] is: a name survives a recompilation and a node handle
/// does not (§17).
#[derive(Clone, Default, Debug)]
pub struct Mixes {
    /// Where each scrubbed blend is heading.
    ///
    /// The *destination* rather than the current value, which is the whole
    /// reason this exists: a second wheel notch must compound from where the
    /// first was going, or a fast spin lands short of a slow one. The current
    /// value is never stored, because it is already in the scene — see
    /// [`Stack::mix`].
    goals: HashMap<Name, f64>,
    /// What each scrubbed blend was showing before the hand first touched it.
    ///
    /// What Escape puts back **for a blend no step names**. Recorded on the
    /// first scrub rather than when the slide opens, so a blend nobody has
    /// touched costs nothing.
    ///
    /// A blend a step does name is not put back to this: what it should be
    /// showing is in the state, which can change underneath a held mix, so the
    /// session reads it from there at the moment it is wanted
    /// (`Session::blend_home`). This is what is left for the blend that is in
    /// no state at all.
    homes: HashMap<Name, f64>,
}

impl Mixes {
    /// Nothing scrubbed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether any blend has been moved by hand.
    pub fn is_empty(&self) -> bool {
        self.goals.is_empty()
    }

    /// How many have.
    pub fn len(&self) -> usize {
        self.goals.len()
    }

    /// Where a blend is heading: where the hand last sent it, else where it is.
    pub fn goal(&self, scene: &Scene, stack: &Stack) -> f64 {
        self.goals.get(&stack.name).copied().unwrap_or_else(|| stack.mix(scene))
    }

    /// Records where a scrub is sending a blend, remembering where it came
    /// from the first time.
    ///
    /// Where it came from is read off the scene, which is right only while
    /// nothing is dissolving: see [`Mixes::aim_from`], which is what a session
    /// uses.
    pub fn aim(&mut self, scene: &Scene, stack: &Stack, mix: f64) {
        self.aim_from(stack, stack.mix(scene), mix);
    }

    /// Records where a scrub is sending a blend, and -- the first time -- the
    /// mix it is being taken away from.
    ///
    /// `home` is given rather than read, because the scene is the wrong place
    /// to read it from in the one case that matters: a blend mid-dissolve is
    /// showing a fraction nobody asked for, and a home recorded then is a mix
    /// Escape would return to for the rest of the slide. The caller knows where
    /// the dissolve is *going*.
    pub fn aim_from(&mut self, stack: &Stack, home: f64, mix: f64) {
        self.homes.entry(stack.name.clone()).or_insert(home);
        self.goals.insert(stack.name.clone(), mix);
    }

    /// Where a blend was before the hand touched it, if it has been touched.
    pub fn home(&self, name: &Name) -> Option<f64> {
        self.homes.get(name).copied()
    }

    /// Whether the hand has moved this blend and not yet been overruled.
    ///
    /// What entering a state asks before it writes a blend's layers: a mix this
    /// is holding belongs to the presenter until a step says otherwise, and a
    /// step about something else must leave it alone (§19c).
    pub fn holds(&self, name: &Name) -> bool {
        self.goals.contains_key(name)
    }

    /// Every blend the hand has moved, with the mix to put it back to.
    pub fn moved(&self) -> Vec<(Name, f64)> {
        let mut out: Vec<(Name, f64)> = self
            .goals
            .keys()
            .filter_map(|name| Some((name.clone(), self.homes.get(name).copied()?)))
            .collect();
        // Sorted, so that what a reset does is the same on every run: a
        // `HashMap` iterates in whatever order it likes, and a test comparing
        // rendered frames would otherwise be flaky for no reason anyone could
        // see.
        out.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        out
    }

    /// Forgets one blend's hand-driven mix.
    ///
    /// Called when a state sets that blend itself: a step saying
    /// `blend_to("field", "gravity")` means gravity, whatever the presenter had
    /// scrubbed a moment before, and Escape afterwards should return to what
    /// the step said rather than to what the slide opened on.
    pub fn forget(&mut self, name: &Name) {
        self.goals.remove(name);
        self.homes.remove(name);
    }

    /// Forgets every blend's hand-driven mix, on the way out of a slide.
    pub fn forget_all(&mut self) {
        self.goals.clear();
        self.homes.clear();
    }

    /// Every blend the hand has moved, as it travels on a `resume:` line
    /// (§19c, §58).
    ///
    /// Only the hand-driven ones. A blend a *step* set comes back because
    /// entering the state reapplies it, and one nobody has touched is where
    /// the deck put it — so both add nothing to the line, which is what keeps
    /// the ordinary one short. The same rule the camera and the panes follow.
    ///
    /// Reads each blend's **destination** rather than where its dissolve has
    /// reached, for the reason [`Mixes::goal`] exists: a rebuild that caught a
    /// blend half way through would otherwise resume at a mix nobody asked for.
    ///
    /// Sorted by name, because a `HashMap` iterates in whatever order it likes
    /// and a `resume:` line has to be the same line every time.
    #[must_use]
    pub fn looks(&self, scene: &Scene) -> Vec<BlendLook> {
        let mut out: Vec<BlendLook> = stacks(scene)
            .iter()
            .filter(|stack| self.goals.contains_key(&stack.name))
            .map(|stack| BlendLook::of(&stack.name, self.goal(scene, stack)))
            .collect();
        out.sort_by(|a, b| a.blend.cmp(&b.blend));
        out
    }

    /// Puts named blends back at mixes a previous run left them at (§58).
    ///
    /// At once rather than dissolved: this runs before the first frame, and a
    /// map fading in while a window is opening is a wobble nobody asked for —
    /// the same argument [`crate::panes::Views::apply`] makes.
    ///
    /// What each blend was showing *before* this is recorded as its home, so
    /// Escape afterwards returns to the deck's own mix rather than to the one
    /// being restored. That is the behaviour panes already have, arrived at
    /// from the other direction: `Views::moved` compares against the identity
    /// view, so a restored pane is still a moved one.
    ///
    /// A name that matches no blend on this slide is skipped in silence. The
    /// line is being applied to a **rebuilt** deck, and a blend renamed,
    /// deleted or moved to another slide is something the author did on purpose
    /// a second ago; a complaint on every save would be noise on the one window
    /// they are watching.
    ///
    /// Returns how many were put back.
    pub fn apply(&mut self, scene: &mut Scene, looks: &[BlendLook]) -> usize {
        let here = stacks(scene);
        let mut put = 0;
        for look in looks {
            let (Some(name), Some(mix)) = (look.name(), look.amount()) else { continue };
            let Some(stack) = here.iter().find(|stack| stack.name == name) else { continue };
            // Clamped to the rebuilt deck's stack, which may have lost a layer
            // since the line was printed. `mixture` clamps too, so this is
            // about what gets *recorded* -- a goal off the end would leave the
            // next wheel notch apparently dead until it wound back inside.
            let mix = mix.clamp(0.0, stack.top());
            self.homes.entry(name.clone()).or_insert_with(|| stack.mix(scene));
            self.goals.insert(name, mix);
            stack.put(scene, mix);
            put += 1;
        }
        put
    }
}

/// The extra pages a slide's blends need in a handout (§19c, §27).
///
/// Given every state of one slide, in order, this returns the pages that would
/// otherwise be *missing*: one for each layer of each blend that no state of the
/// slide ever shows whole. Each is the slide's last state with that one blend
/// moved, so the page is the finished slide showing the other map.
///
/// # Why a slide needs this at all
///
/// A blend is the one thing on a slide whose content a **presenter** changes
/// rather than a step. A deck can put both maps in front of an audience without
/// writing a single `blend_to` — that is the point of scrubbing by hand — and
/// the handout would then contain the topography and no trace of the gravity.
/// Half of the slide, silently dropped.
///
/// # Why not simply two pages per state
///
/// Because a deck that *does* drive the blend from steps already visits both
/// end members, and expanding every state would double a handout that was
/// already complete — six pages of this project's own blend example become
/// twelve, ten of them duplicates. Asking which layers the states actually
/// reach answers both cases with one rule and adds nothing when nothing is
/// missing.
///
/// A state that rests part way between two layers stays as it is. It is a
/// muddy page, and it is a page the deck asked for: some step said
/// `blend_to(.., 0.5)` and meant it.
pub fn missing_layers(states: &[Scene]) -> Vec<Scene> {
    let Some(last) = states.last() else { return Vec::new() };
    let here = stacks(last);
    let mut out = Vec::new();
    for stack in &here {
        // Which layers some state shows whole. A mix resting exactly on a layer
        // is that layer; anything between two is neither.
        let shown: Vec<usize> = states
            .iter()
            .filter_map(|scene| find(scene, &stack.name).map(|there| there.mix(scene)))
            .filter(|mix| (mix - mix.round()).abs() < 1e-9)
            .map(|mix| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let index = mix.round().max(0.0) as usize;
                index
            })
            .collect();
        for index in 0..stack.len() {
            if shown.contains(&index) {
                continue;
            }
            let mut page = last.clone();
            #[allow(clippy::cast_precision_loss)]
            stack.put(&mut page, index as f64);
            out.push(page);
        }
    }
    out
}

/// Where a scrub of `notches` from `from` lands, kept inside the stack.
///
/// A notch is a fifth of a layer, so five of them cross one dissolve. That is
/// slow enough to stop part way deliberately — which is the whole point of
/// scrubbing rather than stepping — and quick enough that crossing a two-layer
/// blend is one flick of the wrist.
pub const PER_NOTCH: f64 = 0.2;

/// Applies a scrub, clamped to the stack.
pub fn scrubbed(from: f64, notches: f64, top: f64) -> f64 {
    let to = from + notches * PER_NOTCH;
    if to.is_finite() { to.clamp(0.0, top.max(0.0)) } else { from }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scrub_is_a_fifth_of_a_layer_per_notch() {
        assert!((scrubbed(0.0, 1.0, 1.0) - 0.2).abs() < 1e-12);
        assert!((scrubbed(0.4, 2.0, 1.0) - 0.8).abs() < 1e-12);
    }

    #[test]
    fn a_scrub_stops_at_either_end() {
        // Rather than running off into a mix no layer answers to, which would
        // leave the wheel apparently dead for the next four notches back.
        assert!((scrubbed(0.9, 5.0, 1.0) - 1.0).abs() < 1e-12);
        assert!((scrubbed(0.1, -5.0, 1.0)).abs() < 1e-12);
    }

    #[test]
    fn a_blend_with_one_layer_cannot_be_scrubbed_anywhere() {
        assert_eq!(scrubbed(0.0, 3.0, 0.0), 0.0);
    }

    #[test]
    fn a_non_finite_scrub_leaves_the_mix_alone() {
        assert_eq!(scrubbed(0.5, f64::INFINITY, 2.0), 0.5);
    }
}
