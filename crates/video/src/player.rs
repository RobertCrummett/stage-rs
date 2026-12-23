//! Play, pause, seek, loop, and where in the video we are.
//!
//! §26's list, and the part of video that is about presentation rather than
//! about codecs. A [`Player`] wraps any [`Decoder`] and owns the clock.
//!
//! # A hand on it
//!
//! Play and pause are what a film needs. A *scientific* film — a wavefield, a
//! model iterating, a day of weather — is something a presenter stops and
//! points at, so the player also steps a frame at a time in either direction,
//! runs faster or slower, and jumps: by an amount of time, or to a fraction of
//! the whole. All of it is arithmetic on the one clock, which is why it works
//! the same over a directory of frames and a compressed file, and why none of
//! it is anything a decoder has to know about.
//!
//! # Time arrives as an argument
//!
//! Nothing here reads a wall clock. The runtime advances a player by the same
//! duration it advances an animation by, so a video moves in lockstep with
//! everything else — and, more to the point, so that §59's deterministic
//! recording can step the clock rather than read it and get the same frames
//! every time.

use std::time::Duration;

use crate::{Decoder, Frame};

/// How a video behaves when it reaches the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Playback {
    /// Whether it starts as soon as its slide does.
    ///
    /// Off by default: a video that starts itself the moment a slide appears
    /// takes the room's attention before the presenter has said anything about
    /// it.
    pub autoplay: bool,
    /// Whether it starts again at the end.
    pub looping: bool,
}

impl Playback {
    /// Starts with the slide and runs once.
    pub const AUTOPLAY: Self = Self { autoplay: true, looping: false };
    /// Starts with the slide and never stops.
    pub const LOOP: Self = Self { autoplay: true, looping: true };
}

/// A decoder, a clock, and what to do at the end.
pub struct Player {
    decoder: Box<dyn Decoder + Send>,
    playback: Playback,
    at: Duration,
    playing: bool,
    /// Whether the end has been reached and not looped past.
    finished: bool,
    /// How fast it runs: 1 is the video's own speed.
    rate: f64,
    /// The speed it was given to begin with, which a rewind returns to.
    natural: f64,
    /// Whether the clock has been moved since a picture was last asked for: a
    /// seek, which the picture on screen does not know about yet. A pause then
    /// stays where the seek put it (see [`Player::pause`]).
    moved: bool,
    /// How far the film's own clock moves a step, when it is on a beat
    /// ([`Player::keep_to`]).
    beat: Option<Duration>,
}

/// The step when a decoder cannot say how long a frame lasts.
const A_FRAME: Duration = Duration::from_nanos(1_000_000_000 / 30);

impl Player {
    /// Wraps a decoder.
    pub fn new(decoder: Box<dyn Decoder + Send>, playback: Playback) -> Self {
        Self {
            decoder,
            playback,
            at: Duration::ZERO,
            playing: playback.autoplay,
            finished: false,
            rate: 1.0,
            natural: 1.0,
            moved: false,
            beat: None,
        }
    }

    /// Puts the film on a beat that moves it `step` of the clock at a time --
    /// `step` times its speed of its own time -- or, `None`, takes it off.
    ///
    /// Going on, the clock is moved to the middle of the picture showing, a
    /// fraction of a picture: a beat that steps whole pictures then lands in
    /// the middle of every picture it shows, never on the boundary between
    /// two, where which of them is showing is a question of rounding. And
    /// the decoder is told where the beat falls ([`Decoder::sample_every`]),
    /// so that it need make only those pictures.
    pub fn keep_to(&mut self, step: Option<Duration>) {
        let beat = step.map(|step| step.mul_f64(self.rate));
        if beat == self.beat {
            return;
        }
        if self.beat.is_none() && beat.is_some() && self.playing {
            let interval = self.frame_interval();
            let picture = (self.at.as_secs_f64() / interval.as_secs_f64()).floor();
            if let Ok(start) = Duration::try_from_secs_f64(picture * interval.as_secs_f64()) {
                self.at = start + interval / 2;
            }
        }
        self.beat = beat;
        self.decoder.sample_every(beat);
    }

    /// The slowest and the fastest a video runs.
    ///
    /// A sixteenth is slow enough to watch one frame of a sixty-a-second film
    /// arrive; sixteen times is past where anything but the passing of time
    /// can be seen. Outside these the keys that halve and double would walk a
    /// presenter somewhere there is no visible way back from.
    pub const SPEEDS: (f64, f64) = (1.0 / 16.0, 16.0);

    /// Sets the speed it runs at from the start, and returns to on a rewind.
    ///
    /// What a deck says (`video(..).speed(0.5)`), as against what a hand does
    /// during the talk, which is [`Player::set_rate`].
    #[must_use]
    pub fn at_speed(mut self, rate: f64) -> Self {
        self.set_rate(rate);
        self.natural = self.rate;
        self
    }

    /// How fast it is running: 1 is the video's own speed.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Sets how fast it runs, kept inside [`Player::SPEEDS`].
    ///
    /// Something that is not a speed at all -- `NaN`, zero, a negative -- is
    /// ignored rather than clamped: there is no nearest sensible speed to
    /// nothing, and a video that silently stops is worse than one that carries
    /// on as it was.
    pub fn set_rate(&mut self, rate: f64) {
        if rate.is_finite() && rate > 0.0 {
            self.rate = rate.clamp(Self::SPEEDS.0, Self::SPEEDS.1);
        }
    }

    /// Multiplies the speed: 2 for twice as fast, a half for half.
    pub fn scale_rate(&mut self, factor: f64) {
        self.set_rate(self.rate * factor);
    }

    /// How long one frame lasts.
    pub fn frame_interval(&self) -> Duration {
        self.decoder.frame_interval().filter(|interval| !interval.is_zero()).unwrap_or(A_FRAME)
    }

    /// Which frame is showing and how many there are, both counted from one.
    ///
    /// For telling a presenter where they are. By the steady rate the decoder
    /// states, so for a file whose pictures are unevenly spaced it is the
    /// nearest honest answer rather than an exact one.
    ///
    /// The count is **nought** for a video that does not say how long it is:
    /// there is a frame showing, and no number of them to give.
    pub fn frame(&self) -> (u64, u64) {
        let (index, count) = self.frame_index();
        (index + 1, count.unwrap_or(0))
    }

    /// How long the video lasts, when it says.
    ///
    /// A decoder with no length to give answers zero -- a stream with a broken
    /// index, a capture -- and zero is *unknown*, not "lasts no time": its
    /// pictures still come. Everything that clamps to the end of the video
    /// asks this rather than [`Player::duration`], because clamping to an end
    /// that is not known is clamping to the start. That is what it did: a
    /// frame on, a second on and every tenth all went back to the first
    /// picture.
    fn known_duration(&self) -> Option<Duration> {
        Some(self.duration()).filter(|duration| !duration.is_zero())
    }

    /// Which frame `at` falls in, counted from nought, and how many there are
    /// when that is known.
    fn frame_index(&self) -> (u64, Option<u64>) {
        let interval = self.frame_interval().as_secs_f64();
        let count = self
            .known_duration()
            .map(|duration| ((duration.as_secs_f64() / interval).round() as u64).max(1));
        let index = (self.at.as_secs_f64() / interval).floor() as u64;
        (count.map_or(index, |count| index.min(count - 1)), count)
    }

    /// Moves by whole frames, forwards or back, and stops there.
    ///
    /// Stops, because stepping is looking: a video that carried on playing
    /// from the frame it was stepped to would have left it before anybody
    /// could point. It stays inside the video -- stepping back from the first
    /// frame, or on from the last, shows that frame again rather than wrapping
    /// round, since the frame after the last one is not the first.
    ///
    /// Lands in the *middle* of the frame rather than on its first instant. A
    /// frame's start is a boundary, and whether a time that is exactly on one
    /// belongs to this frame or the one before is a rounding question that a
    /// compressed file and a directory of frames need not answer alike. The
    /// middle is the same frame to everybody.
    pub fn step(&mut self, frames: i64) {
        let interval = self.frame_interval();
        let (index, count) = self.frame_index();
        let target = index.saturating_add_signed(frames);
        let target = count.map_or(target, |count| target.min(count - 1));
        let start = interval.as_secs_f64() * target as f64;
        self.playing = false;
        // Checked, because with no end to stop at the frame asked for is
        // whatever a held key has counted up to.
        let start = Duration::try_from_secs_f64(start).unwrap_or(Duration::MAX);
        self.seek(start.saturating_add(interval / 2));
    }

    /// Jumps by an amount of time, forwards or back, clamped to the video.
    ///
    /// Playing or paused, it stays as it was: this is "skip the next second",
    /// not "stop and look".
    pub fn skip(&mut self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let to = (self.at.as_secs_f64() + seconds).max(0.0);
        self.seek(Duration::try_from_secs_f64(to).unwrap_or(Duration::MAX));
    }

    /// Jumps to a fraction of the way through: 0 is the start, 0.5 the middle.
    ///
    /// To the frame that fraction falls in, and the middle of it, for the
    /// reason [`Player::step`] gives: half way through six frames is the
    /// instant the fourth begins, and a time on a boundary is one two decoders
    /// may round to different frames.
    ///
    /// Does nothing for a video that does not say how long it is: there is no
    /// whole for it to be a fraction of.
    pub fn seek_fraction(&mut self, fraction: f64) {
        if !fraction.is_finite() {
            return;
        }
        let interval = self.frame_interval();
        let (_, Some(count)) = self.frame_index() else { return };
        // The nudge is for a product that should be whole and is not quite:
        // six tenths of ten frames is 5.999...
        let target = ((fraction.clamp(0.0, 1.0) * count as f64 + 1e-9) as u64).min(count - 1);
        let start = interval.as_secs_f64() * target as f64;
        self.seek(Duration::from_secs_f64(start) + interval / 2);
    }

    /// The frame size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.decoder.size()
    }

    /// How long the whole video lasts.
    pub fn duration(&self) -> Duration {
        self.decoder.duration()
    }

    /// Where in the video it is (§26's "current time").
    pub fn at(&self) -> Duration {
        self.at
    }

    /// When the picture on screen belongs: [`Player::at`], unless the
    /// decoder is holding an earlier picture while a late one decodes
    /// (`Decoder::showing`).
    pub fn showing(&self) -> Duration {
        self.decoder.showing().unwrap_or(self.at)
    }

    /// The most recent frame the decoder could not produce, if any.
    ///
    /// A skipped frame is invisible — the picture before it is simply held a
    /// little longer — so this is the only way anything above can report that a
    /// file in the sequence is broken rather than that the simulation is slow.
    pub fn failure(&self) -> Option<&crate::Error> {
        self.decoder.failure()
    }

    /// Whether it is running.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether it has run to the end and stopped there.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Starts, or resumes.
    ///
    /// Playing a finished video starts it again, which is what a presenter
    /// pressing the key a second time means.
    pub fn play(&mut self) {
        if self.finished {
            self.seek(Duration::ZERO);
        }
        self.playing = true;
    }

    /// Stops where it is -- where the *picture* is.
    ///
    /// A film decoded too slowly for its rate shows a picture behind its clock
    /// (`Decoder::showing`), and stopping the clock alone let it run on, a
    /// second at worst on a 4K film, until it had caught up: the key seemed
    /// not to have taken, and a second press set it going again. So the clock
    /// is brought back to the picture on screen, and a play goes on from there.
    ///
    /// Only when the picture is *behind* -- older than one picture's length.
    /// A picture on time began a little before the clock too, and taking the
    /// clock back to that moved every step that counts from it. And never just
    /// after a seek: the picture on screen is then from before it, and a step
    /// that says "go to 1.25 s and hold" would hold whatever had been showing.
    pub fn pause(&mut self) {
        let one = self.decoder.frame_interval().unwrap_or(Duration::from_secs_f64(1.0 / 30.0));
        if self.playing
            && !self.moved
            && let Some(showing) = self.decoder.showing()
            && self.at.saturating_sub(showing) > one
        {
            self.at = showing;
        }
        self.playing = false;
    }

    /// Plays if paused, pauses if playing.
    pub fn toggle(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Jumps to a time, clamped to the video when it says how long it is.
    ///
    /// The decoder is invalidated, because a seek may land on the frame already
    /// showing and the caller still needs its pixels — a texture that was never
    /// filled has nothing in it.
    pub fn seek(&mut self, to: Duration) {
        self.at = self.known_duration().map_or(to, |duration| to.min(duration));
        self.finished = false;
        self.moved = true;
        self.decoder.invalidate();
    }

    /// Goes back to the start, and to how it began: playing if the deck said
    /// so, at the speed the deck gave it.
    ///
    /// The speed too, because a rewind is the one key a presenter reaches for
    /// when a video has got away from them, and "from the start, but still at
    /// eight times" is not the start.
    pub fn rewind(&mut self) {
        self.seek(Duration::ZERO);
        self.playing = self.playback.autoplay;
        self.rate = self.natural;
    }

    /// Advances by a time step and returns a frame if one is due.
    ///
    /// Returns `None` when nothing has changed, which at sixty frames a second
    /// over a ten-frames-a-second video is five times out of six.
    pub fn advance(&mut self, delta: Duration) -> Option<Frame> {
        if self.playing && !self.finished {
            // The one place speed is: everything else works on `at`.
            self.at = self.at.saturating_add(delta.mul_f64(self.rate));
            let duration = self.duration();
            if self.at >= duration && duration > Duration::ZERO {
                if self.playback.looping {
                    // Modulo rather than reset, so a long frame does not lose
                    // the overshoot and drift the loop earlier each time.
                    let over = self.at.as_secs_f64() % duration.as_secs_f64();
                    self.at = Duration::from_secs_f64(over);
                    self.decoder.invalidate();
                } else {
                    self.at = duration;
                    self.playing = false;
                    self.finished = true;
                }
            }
        }
        self.moved = false;
        self.decoder.frame_at(self.at)
    }

    /// The frame that should be showing now, whether or not time has moved.
    ///
    /// For filling a texture that has nothing in it yet: arriving at a slide,
    /// or exporting a page.
    pub fn current(&mut self) -> Option<Frame> {
        self.decoder.invalidate();
        self.moved = false;
        self.decoder.frame_at(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Generated;

    fn video(playback: Playback) -> Player {
        // Six frames at ten a second: six tenths of a second in all.
        let colours = (0..6).map(|n| [n * 40, 0, 0, 255]).collect();
        let frames = Generated::solid(2, 2, colours, 10.0).expect("ten a second is a rate");
        Player::new(Box::new(frames), playback)
    }

    /// A decoder that has fallen behind: the picture it shows is from a second
    /// before whatever time it was last asked for.
    struct Behind {
        asked: Duration,
    }

    impl Decoder for Behind {
        fn size(&self) -> (u32, u32) {
            (2, 2)
        }
        fn duration(&self) -> Duration {
            Duration::from_secs(10)
        }
        fn frame_at(&mut self, time: Duration) -> Option<Frame> {
            self.asked = time;
            None
        }
        fn invalidate(&mut self) {}
        fn showing(&self) -> Option<Duration> {
            Some(self.asked.saturating_sub(Duration::from_secs(1)))
        }
    }

    #[test]
    fn a_pause_stops_where_the_picture_is_not_where_the_clock_is() {
        let mut player =
            Player::new(Box::new(Behind { asked: Duration::ZERO }), Playback::AUTOPLAY);
        player.advance(Duration::from_secs(3));
        player.pause();
        assert_eq!(player.at(), Duration::from_secs(2), "the picture on screen, a second behind");
        // Paused, nothing moves, and a play goes on from the picture.
        player.advance(Duration::from_secs(1));
        assert_eq!(player.at(), Duration::from_secs(2));
        player.play();
        player.advance(Duration::from_millis(500));
        assert_eq!(player.at(), Duration::from_millis(2500));
        // Just after a seek the picture on screen is from before it, and the
        // pause stays where the seek put it.
        let mut sought =
            Player::new(Box::new(Behind { asked: Duration::ZERO }), Playback::AUTOPLAY);
        sought.advance(Duration::from_secs(3));
        sought.seek(Duration::from_millis(1250));
        sought.pause();
        assert_eq!(sought.at(), Duration::from_millis(1250), "where the seek put it");
        // A decoder that keeps up says nothing, and a pause is where the clock is.
        let mut kept = video(Playback::AUTOPLAY);
        kept.advance(Duration::from_millis(300));
        kept.pause();
        assert_eq!(kept.at(), Duration::from_millis(300));
    }

    #[test]
    fn a_video_does_not_start_itself_unless_asked() {
        // A video that starts the moment a slide appears takes the room's
        // attention before the presenter has said anything about it.
        let player = video(Playback::default());
        assert!(!player.is_playing());
        assert_eq!(player.at(), Duration::ZERO);
    }

    #[test]
    fn autoplay_starts_with_the_slide() {
        assert!(video(Playback::AUTOPLAY).is_playing());
    }

    #[test]
    fn a_paused_video_does_not_advance() {
        let mut player = video(Playback::default());
        player.advance(Duration::from_millis(500));
        assert_eq!(player.at(), Duration::ZERO);
    }

    #[test]
    fn playing_advances_and_stops_at_the_end() {
        let mut player = video(Playback::AUTOPLAY);
        player.advance(Duration::from_millis(300));
        assert_eq!(player.at(), Duration::from_millis(300));
        assert!(player.is_playing());

        player.advance(Duration::from_millis(500));
        assert_eq!(player.at(), player.duration(), "it stops at the end, not past it");
        assert!(!player.is_playing());
        assert!(player.is_finished());
    }

    #[test]
    fn a_looping_video_carries_the_overshoot_rather_than_resetting() {
        // Resetting to zero loses whatever the frame overran by, and a video
        // looped a hundred times would drift noticeably earlier.
        let mut player = video(Playback::LOOP);
        player.advance(Duration::from_millis(700));
        assert_eq!(player.at(), Duration::from_millis(100), "600 in, 100 over");
        assert!(player.is_playing());
        assert!(!player.is_finished());
    }

    #[test]
    fn playing_a_finished_video_starts_it_again() {
        // What a presenter pressing the key a second time means.
        let mut player = video(Playback::AUTOPLAY);
        player.advance(Duration::from_secs(1));
        assert!(player.is_finished());

        player.play();
        assert_eq!(player.at(), Duration::ZERO);
        assert!(player.is_playing());
        assert!(!player.is_finished());
    }

    #[test]
    fn a_seek_lands_where_it_was_asked_and_is_clamped() {
        let mut player = video(Playback::default());
        player.seek(Duration::from_millis(250));
        assert_eq!(player.at(), Duration::from_millis(250));
        player.seek(Duration::from_secs(99));
        assert_eq!(player.at(), player.duration());
    }

    #[test]
    fn a_seek_produces_a_frame_even_onto_the_one_already_showing() {
        // A texture that was never filled has nothing in it, so "no change"
        // would leave the video blank.
        let mut player = video(Playback::default());
        assert!(player.advance(Duration::ZERO).is_some());
        assert!(player.advance(Duration::ZERO).is_none());
        player.seek(Duration::ZERO);
        assert!(player.advance(Duration::ZERO).is_some());
    }

    #[test]
    fn advancing_between_frames_produces_nothing() {
        // Sixty frames a second over a ten-frames-a-second video: five calls
        // out of six should upload no texture.
        let mut player = video(Playback::AUTOPLAY);
        assert!(player.advance(Duration::ZERO).is_some());
        let mut produced = 0;
        // Seven sixteen-millisecond frames is 112ms: past one frame boundary
        // and nowhere near the next.
        for _ in 0..7 {
            if player.advance(Duration::from_millis(16)).is_some() {
                produced += 1;
            }
        }
        assert_eq!(produced, 1, "one frame boundary crossed in seven draws");
    }

    #[test]
    fn toggling_alternates() {
        let mut player = video(Playback::default());
        player.toggle();
        assert!(player.is_playing());
        player.toggle();
        assert!(!player.is_playing());
    }

    #[test]
    fn rewinding_returns_to_the_start_and_to_how_it_began() {
        let mut player = video(Playback::LOOP);
        player.advance(Duration::from_millis(250));
        player.rewind();
        assert_eq!(player.at(), Duration::ZERO);
        assert!(player.is_playing(), "a looping video was playing to begin with");

        let mut manual = video(Playback::default());
        manual.play();
        manual.advance(Duration::from_millis(250));
        manual.rewind();
        assert!(!manual.is_playing(), "and one that was not, is not");
    }

    #[test]
    fn the_current_frame_can_be_asked_for_without_time_moving() {
        // For arriving at a slide, or exporting a page.
        let mut player = video(Playback::default());
        player.seek(Duration::from_millis(250));
        let frame = player.current().expect("a frame");
        assert_eq!(frame.time, Duration::from_millis(250));
        assert_eq!(player.at(), Duration::from_millis(250), "asking did not advance it");
    }

    #[test]
    fn stepping_moves_one_frame_and_stops() {
        let mut player = video(Playback::AUTOPLAY);
        player.advance(Duration::from_millis(250));
        assert_eq!(player.frame(), (3, 6));
        player.step(1);
        assert!(!player.is_playing(), "stepping is looking, and looking is stopped");
        assert_eq!(player.frame(), (4, 6));
        assert_eq!(player.advance(Duration::from_millis(500)).expect("the frame").rgba[0], 120);
        assert_eq!(player.frame(), (4, 6), "and time passing does not move it");
        player.step(-1);
        assert_eq!(player.current().expect("the frame").rgba[0], 80);
        player.step(-3);
        assert_eq!(player.current().expect("the frame").rgba[0], 0);
    }

    #[test]
    fn stepping_stays_inside_the_video() {
        // The frame after the last is not the first.
        let mut player = video(Playback::default());
        player.step(-1);
        assert_eq!(player.frame(), (1, 6));
        player.step(99);
        assert_eq!(player.frame(), (6, 6));
        assert_eq!(player.current().expect("the last").rgba[0], 200);
        player.step(1);
        assert_eq!(player.frame(), (6, 6));
        assert!(!player.is_finished(), "a frame being looked at is not the end being reached");
    }

    #[test]
    fn stepping_from_the_end_of_a_finished_video_goes_back_one() {
        let mut player = video(Playback::AUTOPLAY);
        player.advance(Duration::from_secs(1));
        assert!(player.is_finished());
        assert_eq!(player.frame(), (6, 6));
        player.step(-1);
        assert_eq!(player.frame(), (5, 6));
    }

    #[test]
    fn every_frame_can_be_stepped_to_in_both_directions() {
        // Thirty a second is a third of a nanosecond short of exact, which is
        // what a boundary error would be made of.
        let colours = (0..90).map(|n| [n, 0, 0, 255]).collect();
        let frames = Generated::solid(2, 2, colours, 30.0).expect("a rate");
        let mut player = Player::new(Box::new(frames), Playback::default());
        for n in 1..90u8 {
            player.step(1);
            assert_eq!(player.current().expect("a frame").rgba[0], n);
        }
        for n in (0..89u8).rev() {
            player.step(-1);
            assert_eq!(player.current().expect("a frame").rgba[0], n);
        }
    }

    #[test]
    fn speed_scales_the_clock_and_nothing_else() {
        let mut player = video(Playback::AUTOPLAY);
        player.scale_rate(2.0);
        player.advance(Duration::from_millis(100));
        assert_eq!(player.at(), Duration::from_millis(200));
        player.scale_rate(0.25);
        assert_eq!(player.rate(), 0.5);
        player.advance(Duration::from_millis(100));
        assert_eq!(player.at(), Duration::from_millis(250));
    }

    #[test]
    fn speed_has_a_floor_and_a_ceiling_and_ignores_what_is_not_a_speed() {
        let mut player = video(Playback::default());
        for _ in 0..20 {
            player.scale_rate(2.0);
        }
        assert_eq!(player.rate(), Player::SPEEDS.1);
        for _ in 0..20 {
            player.scale_rate(0.5);
        }
        assert_eq!(player.rate(), Player::SPEEDS.0);
        player.set_rate(1.0);
        for nonsense in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            player.set_rate(nonsense);
            assert_eq!(player.rate(), 1.0, "{nonsense} is not a speed");
        }
    }

    #[test]
    fn a_rewind_returns_to_the_speed_the_deck_gave() {
        let mut player = video(Playback::LOOP).at_speed(0.5);
        player.scale_rate(8.0);
        assert_eq!(player.rate(), 4.0);
        player.rewind();
        assert_eq!(player.rate(), 0.5);
    }

    #[test]
    fn a_fast_looping_video_still_carries_its_overshoot() {
        let mut player = video(Playback::LOOP);
        player.set_rate(4.0);
        player.advance(Duration::from_millis(175));
        assert_eq!(player.at(), Duration::from_millis(100), "700 in, 100 over");
    }

    #[test]
    fn skipping_moves_by_time_and_leaves_it_playing_or_not() {
        let mut player = video(Playback::AUTOPLAY);
        player.skip(0.3);
        assert_eq!(player.at(), Duration::from_millis(300));
        assert!(player.is_playing());
        player.skip(-5.0);
        assert_eq!(player.at(), Duration::ZERO, "clamped at the start");
        player.pause();
        player.skip(99.0);
        assert_eq!(player.at(), player.duration(), "and at the end");
        assert!(!player.is_playing());
        player.skip(f64::NAN);
        assert_eq!(player.at(), player.duration());
    }

    /// Pictures a tenth of a second apart that never say how many there are:
    /// what a compressed file with no length in it looks like to a player.
    struct Endless {
        showing: Option<u64>,
    }

    impl Decoder for Endless {
        fn size(&self) -> (u32, u32) {
            (2, 2)
        }

        fn duration(&self) -> Duration {
            Duration::ZERO
        }

        fn frame_at(&mut self, time: Duration) -> Option<Frame> {
            let index = (time.as_millis() / 100) as u64;
            if self.showing == Some(index) {
                return None;
            }
            self.showing = Some(index);
            Some(Frame {
                width: 2,
                height: 2,
                rgba: std::sync::Arc::new([index as u8, 0, 0, 255].repeat(4)),
                opaque: true,
                time,
            })
        }

        fn invalidate(&mut self) {
            self.showing = None;
        }

        fn frame_interval(&self) -> Option<Duration> {
            Some(Duration::from_millis(100))
        }
    }

    #[test]
    fn a_video_of_unknown_length_can_still_be_stepped_and_sought() {
        // No length is not a length of nothing. Clamping every seek to the
        // "end" made each of these keys a rewind: a frame on went to the first
        // picture, and so did a second on.
        let mut player = Player::new(Box::new(Endless { showing: None }), Playback::default());
        player.skip(0.35);
        assert_eq!(player.at(), Duration::from_millis(350), "a skip is not clamped to nothing");
        player.step(1);
        assert_eq!(player.current().expect("a frame").rgba[0], 4, "the frame after the fourth");
        player.step(-2);
        assert_eq!(player.current().expect("a frame").rgba[0], 2);
        player.seek(Duration::from_secs(2));
        assert_eq!(player.at(), Duration::from_secs(2));
        assert_eq!(player.frame(), (21, 0), "a frame, and no number of them to give");

        // A fraction needs a whole, and is left alone rather than guessed at.
        player.seek_fraction(0.5);
        assert_eq!(player.at(), Duration::from_secs(2));

        // And it plays on rather than finishing at an end it does not have.
        player.play();
        player.advance(Duration::from_secs(1));
        assert!(player.is_playing() && !player.is_finished());
        assert_eq!(player.at(), Duration::from_secs(3));
    }

    #[test]
    fn a_fraction_is_a_place_in_the_whole() {
        let mut player = video(Playback::default());
        player.seek_fraction(0.5);
        assert_eq!(player.frame(), (4, 6), "half way through six is where the fourth begins");
        assert_eq!(player.current().expect("the frame").rgba[0], 120);
        player.seek_fraction(0.6);
        assert_eq!(player.frame(), (4, 6));
        player.seek_fraction(7.0);
        assert_eq!(player.frame(), (6, 6));
        player.seek_fraction(-1.0);
        assert_eq!(player.frame(), (1, 6));
        player.seek_fraction(f64::NAN);
        assert_eq!(player.frame(), (1, 6));
    }
}
