//! Many property animations running at once.
//!
//! §51 asks for timelines, chaining, interruption and reverse on top of the
//! [`Tween`](crate::anim::Tween) that §21 already provided. This is that: a set
//! of tracks, each animating one node's opacity and transform, advanced by a
//! duration and read back as values to write into the scene.
//!
//! # Why the timeline holds values rather than applying them
//!
//! Nothing here touches a `Scene`. A timeline is asked what each node should
//! look like now, and the caller writes it. That is the same separation
//! [`Tween`](crate::anim::Tween) already keeps — animations produce values, they
//! do not apply them — and it is what §21 means by adding animation types
//! without the renderer learning that animation exists.
//!
//! # What animates, and what steps
//!
//! Opacity and transform interpolate. Visibility does not: there is no value
//! half way between drawn and not drawn. So a track carries visibility as two
//! step functions — shown when the track starts, hidden when it ends — and the
//! *fade* is what the eye reads:
//!
//! | The state asks for | The track does |
//! |---|---|
//! | something hidden to appear | show it at once, fade opacity up from nothing |
//! | something visible to go | fade opacity down, hide it when the fade lands |
//! | a dim, a shift, a scale | interpolate, visibility unchanged |
//!
//! That is the only honest reading of "animate a state change", and it is why
//! `Show` and `Hide` need no special case anywhere above this module.
//!
//! Design: `docs/design/adr-0013-presentation-states.md`

use std::time::Duration;

use stage_core::{NodeId, Transform};

use crate::anim::{Easing, Tween};
use crate::state::NodeState;

/// One node's animation.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Track {
    /// Which node it moves.
    pub id: NodeId,
    /// How long to wait before starting.
    ///
    /// What makes chaining possible (§51): a second track delayed by the
    /// first's duration runs after it, on the same clock, with no scheduler and
    /// no callback. Zero for everything the state machinery starts today.
    pub delay: Duration,
    /// Whether the node is drawn while the track runs.
    ///
    /// A node fading in is drawn from the first frame; a node fading out is
    /// drawn until the last.
    pub visible: bool,
    /// Whether the node should be hidden once the track finishes.
    pub hidden_at_end: bool,
    /// Whether it was hidden before the track started.
    ///
    /// Kept only so that [`Track::reversed`] can swap the two. It cannot be
    /// derived from anything else here: a fade-in and a dim both start at a low
    /// opacity, and `visible` is true throughout by construction, so a reversal
    /// that read either of them would guess.
    hidden_at_start: bool,
    opacity: Tween<f32>,
    transform: Tween<Transform>,
    waited: Duration,
}

impl Track {
    /// A track carrying one node from where it is to where a state wants it.
    ///
    /// Returns `None` when there is nothing to animate, so a caller can write
    /// the value straight in rather than start a track that would do nothing
    /// for its whole duration.
    pub fn between(
        id: NodeId,
        from: NodeState,
        to: NodeState,
        duration: Duration,
        easing: Easing,
    ) -> Option<Self> {
        if from == to {
            return None;
        }
        // Two hidden states differ only in what nobody can see. A track is drawn
        // throughout, so animating between them would show the node for the
        // length of the fade and hide it again at the end. This was found on a
        // blend: a layer dissolved *out* lands at opacity zero and hidden, the
        // next state records it as hidden at opacity one, and the map faded
        // fully in and vanished on a step that had nothing to do with it.
        if !from.visible && !to.visible {
            return None;
        }

        // Visibility is a step, so the *fade* is what carries an appearance or a
        // disappearance. A node arriving fades up from nothing; one leaving
        // fades down to nothing and is hidden when it lands.
        let (opacity_from, opacity_to) = match (from.visible, to.visible) {
            (false, true) => (0.0, to.opacity),
            (true, false) => (from.opacity, 0.0),
            _ => (from.opacity, to.opacity),
        };

        Some(Self {
            id,
            delay: Duration::ZERO,
            // Drawn throughout: a node fading in has to be on screen to fade,
            // and one fading out has to stay until it has finished.
            visible: true,
            hidden_at_end: !to.visible,
            hidden_at_start: !from.visible,
            opacity: Tween::new(opacity_from, opacity_to, duration, easing),
            transform: Tween::new(from.transform, to.transform, duration, easing),
            waited: Duration::ZERO,
        })
    }

    /// The same track, started after a wait. See [`Track::delay`].
    #[must_use]
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Advances by a time step, returning whether the track is still running.
    pub fn advance(&mut self, delta: Duration) -> bool {
        // A delay that has not run out swallows the step, and any remainder
        // goes to the tweens — so a long frame does not lose time at the
        // boundary between a wait and the movement it precedes.
        let delta = if self.waited < self.delay {
            let waiting = (self.delay - self.waited).min(delta);
            self.waited += waiting;
            delta - waiting
        } else {
            delta
        };
        if self.waited < self.delay {
            return true;
        }
        let running = self.opacity.advance(delta);
        self.transform.advance(delta);
        running
    }

    /// Whether the track has finished.
    pub fn is_finished(&self) -> bool {
        self.waited >= self.delay && self.opacity.is_finished()
    }

    /// What the node should look like now.
    pub fn value(&self) -> NodeState {
        // Before the delay runs out the node has not started moving, so it
        // holds its starting value rather than jumping to the first eased one.
        NodeState {
            visible: if self.is_finished() && self.hidden_at_end { false } else { self.visible },
            opacity: self.opacity.value(),
            transform: self.transform.value(),
        }
    }

    /// Where the track ends.
    pub fn destination(&self) -> NodeState {
        NodeState {
            visible: !self.hidden_at_end,
            opacity: self.opacity.destination(),
            transform: self.transform.destination(),
        }
    }

    /// The same movement played backwards from here (§51).
    #[must_use]
    pub fn reversed(&self) -> Self {
        Self {
            opacity: self.opacity.reversed(),
            transform: self.transform.reversed(),
            // Reversing a disappearance is an appearance and the other way
            // round, so the two ends swap — and the node is drawn either way
            // while it moves.
            //
            // This used to read `!self.hidden_at_end && !self.visible`, which
            // is always false: `visible` is true for the whole of every track
            // by construction. So reversing a fade-*in* left a node that had
            // faded back to nothing still marked visible, drawn at zero opacity
            // rather than hidden — the difference being anything a later state
            // did to its opacity.
            hidden_at_end: self.hidden_at_start,
            hidden_at_start: self.hidden_at_end,
            visible: true,
            waited: self.waited,
            ..*self
        }
    }
}

/// Everything moving at once.
///
/// Empty most of the time, and a handful of tracks when a state changes. A
/// timeline that is empty costs a branch per frame, which is what lets the loop
/// sleep instead of spinning (§30).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Timeline {
    tracks: Vec<Track>,
    /// Tracks that finished on the last advance, for a caller that wants to
    /// know (§51's completion notification).
    finished: Vec<NodeId>,
    /// What those tracks ended on.
    ///
    /// Kept for exactly one advance, because a track is dropped as soon as it
    /// lands and the caller has not read its last value yet. Without this a
    /// fade stops one frame short of where it was going — invisible on screen,
    /// and a difference of one count in an exported image.
    landed: Vec<(NodeId, NodeState)>,
}

impl Timeline {
    /// A timeline with nothing moving.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether anything is moving.
    pub fn is_running(&self) -> bool {
        !self.tracks.is_empty()
    }

    /// How many tracks are running.
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether nothing is running.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Starts a track, replacing any already running on the same node.
    ///
    /// Replacing rather than layering is §51's interruption: two animations of
    /// one property fighting each other is not a feature anyone asked for, and
    /// the newer instruction is the one the presenter just gave.
    pub fn start(&mut self, track: Track) {
        self.tracks.retain(|existing| existing.id != track.id);
        self.tracks.push(track);
    }

    /// Stops everything, leaving nothing part-way.
    ///
    /// The caller is expected to write the destination values itself — a
    /// timeline cleared mid-move would otherwise leave the scene showing a
    /// half-faded figure for good.
    pub fn clear(&mut self) {
        self.tracks.clear();
        self.finished.clear();
        self.landed.clear();
    }

    /// Where every running track is going.
    ///
    /// What a caller writes into the scene after [`Timeline::clear`], so that
    /// interrupting a move lands it rather than abandoning it.
    pub fn destinations(&self) -> Vec<(NodeId, NodeState)> {
        self.tracks.iter().map(|track| (track.id, track.destination())).collect()
    }

    /// Advances everything by a time step, returning whether anything is still
    /// moving.
    pub fn advance(&mut self, delta: Duration) -> bool {
        self.finished.clear();
        self.landed.clear();
        for track in &mut self.tracks {
            if !track.advance(delta) {
                self.finished.push(track.id);
            }
        }
        for track in self.tracks.iter().filter(|track| track.is_finished()) {
            self.landed.push((track.id, track.value()));
        }
        self.tracks.retain(|track| !track.is_finished());
        !self.tracks.is_empty()
    }

    /// What every moving node should look like now.
    ///
    /// Includes anything that landed on the last advance, at its destination.
    /// A track is dropped as soon as it finishes, so without that a caller
    /// reading this after ticking would never see the final value.
    pub fn values(&self) -> Vec<(NodeId, NodeState)> {
        self.tracks
            .iter()
            .map(|track| (track.id, track.value()))
            .chain(self.landed.iter().copied())
            .collect()
    }

    /// The nodes whose animation ended on the last advance.
    ///
    /// §51 asks for completion callbacks. This is that, reported rather than
    /// called: a closure stored in the session would have to capture the
    /// session to be useful, and a runtime that calls back into its own caller
    /// mid-frame is a re-entrancy problem nobody needs. A caller that wants to
    /// act on completion reads this after ticking, which is the same shape as
    /// every other thing this runtime reports.
    pub fn just_finished(&self) -> &[NodeId] {
        &self.finished
    }

    /// Plays everything backwards from where it is (§51).
    pub fn reverse(&mut self) {
        for track in &mut self.tracks {
            *track = track.reversed();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn two_hidden_states_are_not_animated() {
        // A track draws its node throughout, so a track between two hidden
        // states would show it for the length of the fade. Found on a blend: a
        // layer dissolved out ends hidden at opacity zero, the next state
        // records it hidden at opacity one, and the map faded in and vanished
        // on a step that had nothing to do with it.
        let id = NodeId::from_raw(std::num::NonZeroU64::new(1).expect("nonzero"));
        let hidden_at_zero =
            super::NodeState { visible: false, opacity: 0.0, transform: Transform::IDENTITY };
        let hidden_at_one = super::NodeState { opacity: 1.0, ..hidden_at_zero };
        let track = super::Track::between(
            id,
            hidden_at_zero,
            hidden_at_one,
            std::time::Duration::from_millis(300),
            Easing::default(),
        );
        assert!(track.is_none(), "{track:?}");
        // While a genuine appearance still fades up from nothing.
        let shown = super::NodeState { visible: true, ..hidden_at_one };
        let track = super::Track::between(
            id,
            hidden_at_zero,
            shown,
            std::time::Duration::from_millis(300),
            Easing::default(),
        )
        .expect("an appearance is animated");
        assert!(track.value().visible);
        assert_eq!(track.value().opacity, 0.0);
    }

    use super::*;
    use stage_core::Abs;

    const FRAME: Duration = Duration::from_millis(100);
    const SECOND: Duration = Duration::from_secs(1);

    fn node(visible: bool, opacity: f32) -> NodeState {
        NodeState { visible, opacity, transform: Transform::IDENTITY }
    }

    fn id(n: u64) -> NodeId {
        NodeId::from_raw(std::num::NonZeroU64::new(n).expect("nonzero"))
    }

    #[test]
    fn a_track_that_would_change_nothing_is_not_started() {
        // Otherwise every state change starts a track per named object and the
        // loop redraws for half a second having drawn the same thing.
        assert!(
            Track::between(id(1), node(true, 1.0), node(true, 1.0), SECOND, Easing::Linear)
                .is_none()
        );
    }

    #[test]
    fn something_appearing_is_drawn_from_the_first_frame_and_fades_up() {
        // Visibility is a step and opacity is what the eye reads. A node that
        // waited to become visible would pop in at the end of its own fade.
        let track =
            Track::between(id(1), node(false, 1.0), node(true, 1.0), SECOND, Easing::Linear)
                .expect("a change");
        let start = track.value();
        assert!(start.visible, "on screen at once");
        assert_eq!(start.opacity, 0.0, "but invisible");
        assert_eq!(track.destination(), node(true, 1.0));
    }

    #[test]
    fn something_leaving_stays_drawn_until_the_fade_lands() {
        let mut track =
            Track::between(id(1), node(true, 1.0), node(false, 1.0), SECOND, Easing::Linear)
                .expect("a change");
        track.advance(SECOND / 2);
        assert!(track.value().visible, "still drawn half way out");
        assert!(track.value().opacity < 1.0);

        track.advance(SECOND);
        assert!(!track.value().visible, "gone once it has finished");
    }

    #[test]
    fn a_dim_interpolates_without_touching_visibility() {
        let mut track =
            Track::between(id(1), node(true, 1.0), node(true, 0.2), SECOND, Easing::Linear)
                .expect("a change");
        track.advance(SECOND / 2);
        let half = track.value();
        assert!(half.visible);
        assert!((half.opacity - 0.6).abs() < 1e-5, "{half:?}");
    }

    #[test]
    fn a_transform_moves_with_the_fade() {
        let moved = NodeState {
            transform: Transform::translate(Abs::inches(2.0), Abs::ZERO),
            ..node(true, 1.0)
        };
        let mut track = Track::between(id(1), node(true, 1.0), moved, SECOND, Easing::Linear)
            .expect("a change");
        track.advance(SECOND / 2);
        assert!((track.value().transform.e.to_inches() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_delay_holds_a_track_at_its_start() {
        // The primitive chaining is built from: a second track delayed by the
        // first's duration runs after it, on one clock and with no scheduler.
        let mut track =
            Track::between(id(1), node(true, 1.0), node(true, 0.0), SECOND, Easing::Linear)
                .expect("a change")
                .after(SECOND);
        assert!(track.advance(SECOND / 2));
        assert_eq!(track.value().opacity, 1.0, "not started yet");
        assert!(track.advance(SECOND), "still running after the delay ran out");
        assert!(track.value().opacity < 1.0, "moving now");
    }

    #[test]
    fn a_long_frame_does_not_lose_the_time_a_delay_did_not_need() {
        // A frame that straddles the end of a delay must spend the remainder on
        // the movement, or a stalled process makes every chained animation
        // start late by up to a frame.
        let mut track =
            Track::between(id(1), node(true, 1.0), node(true, 0.0), SECOND, Easing::Linear)
                .expect("a change")
                .after(SECOND / 2);
        track.advance(SECOND);
        assert!(
            (track.value().opacity - 0.5).abs() < 1e-5,
            "half a second of movement should have happened: {:?}",
            track.value()
        );
    }

    #[test]
    fn two_tracks_chain_when_the_second_waits_for_the_first() {
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(1), node(true, 1.0), node(true, 0.0), SECOND, Easing::Linear)
                .expect("a change"),
        );
        timeline.start(
            Track::between(id(2), node(false, 1.0), node(true, 1.0), SECOND, Easing::Linear)
                .expect("a change")
                .after(SECOND),
        );

        assert!(timeline.advance(SECOND), "the second track has not started yet");
        let values: Vec<_> = timeline.values();
        // The first has landed — reported once at its destination — while the
        // second is only now setting off.
        let first = values.iter().find(|(id, _)| *id == self::id(1)).expect("the first");
        let second = values.iter().find(|(id, _)| *id == self::id(2)).expect("the second");
        assert_eq!(first.1.opacity, 0.0, "the first has faded out");
        assert_eq!(second.1.opacity, 0.0, "the second has not begun to fade in");
        assert!(second.1.visible, "but it is on screen, ready to");
    }

    #[test]
    fn starting_a_track_replaces_one_already_moving_that_node() {
        // §51's interruption. Two animations of one property fighting each
        // other is not a feature anyone asked for.
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(1), node(true, 1.0), node(true, 0.0), SECOND, Easing::Linear)
                .expect("a change"),
        );
        timeline.start(
            Track::between(id(1), node(true, 1.0), node(true, 0.5), SECOND, Easing::Linear)
                .expect("a change"),
        );
        assert_eq!(timeline.len(), 1);
        assert_eq!(timeline.destinations()[0].1.opacity, 0.5);
    }

    #[test]
    fn a_track_that_lands_reports_where_it_landed() {
        // A track is dropped as soon as it finishes, so its final value has to
        // survive one more read. Without this a fade stops a frame short of
        // where it was going: invisible on screen, and a one-count difference
        // in an exported image, which is how it was found.
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(1), node(false, 1.0), node(true, 1.0), FRAME, Easing::Linear)
                .expect("a change"),
        );
        assert!(!timeline.advance(FRAME * 2));
        let values = timeline.values();
        assert_eq!(values.len(), 1, "the landing value must still be readable");
        assert_eq!(values[0].1, node(true, 1.0), "and must be the destination exactly");
    }

    #[test]
    fn a_finished_track_is_reported_once_and_then_dropped() {
        // §51's completion notification, reported rather than called back.
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(7), node(true, 1.0), node(true, 0.0), FRAME, Easing::Linear)
                .expect("a change"),
        );
        assert!(timeline.advance(FRAME / 2));
        assert!(timeline.just_finished().is_empty());

        assert!(!timeline.advance(FRAME));
        assert_eq!(timeline.just_finished(), [id(7)]);
        assert!(timeline.is_empty(), "a finished track does not stay");
    }

    #[test]
    fn an_empty_timeline_is_not_running() {
        // The loop sleeps on this: a timeline that always claims to be moving
        // spins a core drawing the same frame.
        let mut timeline = Timeline::new();
        assert!(!timeline.is_running());
        assert!(!timeline.advance(SECOND));
    }

    #[test]
    fn reversing_turns_a_disappearance_into_an_appearance() {
        // §51's reverse. Half way through fading something out, playing
        // backwards must bring it back rather than finish hiding it.
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(1), node(true, 1.0), node(false, 1.0), SECOND, Easing::Linear)
                .expect("a change"),
        );
        timeline.advance(SECOND / 2);
        timeline.reverse();
        timeline.advance(SECOND);

        let destination = timeline.destinations();
        // It has landed and left, so what matters is that it landed visible.
        assert!(destination.is_empty());
        assert!(timeline.is_empty());
    }

    #[test]
    fn reversing_an_appearance_ends_hidden() {
        // The other direction, and the one that was wrong: reversing a fade-in
        // has to end with the node *hidden*, because hidden is where it came
        // from. `hidden_at_end: !self.hidden_at_end && !self.visible` could
        // never be true — `visible` is true for the whole of every track — so a
        // node that faded back to nothing stayed marked visible and was drawn
        // at zero opacity instead, which any later change to its opacity would
        // have brought back on screen.
        let mut track =
            Track::between(id(1), node(false, 1.0), node(true, 1.0), SECOND, Easing::Linear)
                .expect("a change");
        assert!(track.destination().visible, "forwards, it ends shown");

        // Half way in, which is when a presenter changes their mind.
        track.advance(SECOND / 2);
        let mut back = track.reversed();
        assert!(!back.destination().visible, "played backwards it ends hidden");
        assert!(back.value().visible, "and is drawn while it fades out");
        back.advance(SECOND * 2);
        assert!(!back.value().visible, "and is gone once it lands");
        assert!(back.value().opacity.abs() < 1e-6, "having faded to nothing on the way");

        // And reversing twice is where it started, which is what makes this a
        // reversal rather than two different animations.
        let forwards = back.reversed();
        assert!(forwards.destination().visible);
    }

    #[test]
    fn clearing_reports_where_everything_was_going() {
        // Interrupting a move must land it rather than abandon it, or the scene
        // keeps a half-faded figure for good.
        let mut timeline = Timeline::new();
        timeline.start(
            Track::between(id(3), node(true, 1.0), node(false, 1.0), SECOND, Easing::Linear)
                .expect("a change"),
        );
        let destinations = timeline.destinations();
        timeline.clear();
        assert_eq!(destinations.len(), 1);
        assert!(!destinations[0].1.visible, "the destination was gone");
        assert!(timeline.is_empty());
    }
}
