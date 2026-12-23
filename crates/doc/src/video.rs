//! What a deck says about a video.
//!
//! §26 asks for play, pause, seek, looping and current time, and for a video to
//! occupy an arbitrary rectangle rather than being a full-screen mode. All of
//! that except the rectangle is *behaviour*, which lives with the player in
//! `stage-video`; what the document carries is the three decisions a deck makes
//! before anything runs.

/// What a video does on its own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Playback {
    /// Whether it starts as soon as its slide does.
    ///
    /// Off by default. A video that starts itself the moment a slide appears
    /// takes the room's attention before the presenter has said a word about
    /// it, and a presenter who wants that says so.
    pub autoplay: bool,
    /// Whether it starts again at the end.
    pub looping: bool,
    /// How fast it runs: 1 is the video's own speed, 0.5 half of it.
    ///
    /// Where it *starts*; a presenter's hand changes it during the talk, and a
    /// rewind comes back here. A model that takes four seconds to converge in
    /// the file and wants forty on the slide is a decision about the talk, not
    /// a reason to encode the film again.
    pub speed: f64,
}

/// What a step tells a video to do (§20, §26).
///
/// Each part is said or not said, so that one step can do several at once --
/// "go to 1.4 seconds and stop there" -- and so that a part a step does not
/// mention is left exactly as it is, whether a deck or a hand put it there.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Cue {
    /// Run it, or stop it.
    pub playing: Option<bool>,
    /// Where to go, in seconds from the start.
    pub at: Option<f64>,
    /// How fast to run it, where 1 is the video's own speed.
    pub speed: Option<f64>,
}

impl Cue {
    /// Adds what a later cue in the same step says, which wins where both
    /// speak: `seek("film", 1.0).seek("film", 2.0)` goes to two seconds.
    pub fn and_then(&mut self, later: Self) {
        self.playing = later.playing.or(self.playing);
        self.at = later.at.or(self.at);
        self.speed = later.speed.or(self.speed);
    }
}

impl Default for Playback {
    fn default() -> Self {
        Self { autoplay: false, looping: false, speed: 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_waits_to_be_started() {
        assert!(!Playback::default().autoplay);
        assert!(!Playback::default().looping);
    }

    #[test]
    fn a_later_cue_wins_only_where_it_speaks() {
        let mut cue = Cue { playing: Some(true), at: Some(1.0), speed: None };
        cue.and_then(Cue { playing: None, at: Some(2.0), speed: Some(0.5) });
        assert_eq!(cue, Cue { playing: Some(true), at: Some(2.0), speed: Some(0.5) });
    }

    #[test]
    fn a_video_runs_at_its_own_speed_unless_told() {
        // Not the zero a derived default would give, which is a video that
        // never moves.
        assert_eq!(Playback::default().speed, 1.0);
    }
}
