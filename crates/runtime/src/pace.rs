//! A film's pictures on the screen: when they went up, and how long they
//! stayed.
//!
//! What a presenter sees of a film is not what the decoder made or what the
//! frame loop handed over, but which picture was on the display at each
//! refresh. A picture handed over on time can still go up a refresh late, or
//! stay up for three where it should have had two, and a film whose pictures
//! do that unevenly is the stutter a room notices.
//!
//! # The log
//!
//! `STAGE_FILM_LOG=<file>` writes a line for every frame presented while a
//! film is on the slide: when it was handed over, how long it took to draw
//! and to present, the film's clock and the picture in its texture, and what
//! the display said it last showed (`Renderer::presented`). Nothing is
//! measured otherwise. `docs/architecture/video.md` says how the lines are
//! read.

use std::io::Write as _;
use std::time::{Duration, Instant};

use crate::app::Session;
use crate::renderer::Renderer;

/// The variable that names the log, and turns it on.
pub const FILM_LOG: &str = "STAGE_FILM_LOG";

/// A line a presented frame, while a film is on the slide.
pub struct FilmLog {
    out: std::io::BufWriter<std::fs::File>,
}

impl FilmLog {
    /// The log [`FILM_LOG`] names, if it names one that can be written.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(FILM_LOG)?;
        let file = match std::fs::File::create(&path) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("{FILM_LOG}: cannot write {}: {error}", path.to_string_lossy());
                return None;
            }
        };
        let mut out = std::io::BufWriter::new(file);
        let _ = writeln!(
            out,
            "counter_s,draw_ms,present_ms,card_ms,refreshes,film_s,picture_s,interval_s,rate,\
             playing,present,shown_present,shown_refresh,shown_sampled,shown_counter_s"
        );
        Some(Self { out })
    }

    /// Writes the frame just presented: begun drawing at `drawing`, handed to
    /// the display at `presenting`. Nothing when no film is on the slide.
    pub fn frame(
        &mut self,
        session: &Session,
        renderer: &dyn Renderer,
        drawing: Instant,
        presenting: Instant,
        refreshes: u32,
    ) {
        let Some(film) = session.videos_here().next() else { return };
        let presented = renderer.presented().unwrap_or_default();
        let shown = presented.shown.unwrap_or_default();
        let blank = |value: Option<String>| value.unwrap_or_default();
        let _ = writeln!(
            self.out,
            "{:.6},{:.3},{:.3},{},{refreshes},{:.6},{:.6},{:.6},{},{},{},{},{},{},{:.6}",
            stage_platform::Clock::counter_now(),
            presenting.duration_since(drawing).as_secs_f64() * 1e3,
            presenting.elapsed().as_secs_f64() * 1e3,
            blank(presented.card_ms.map(|ms| format!("{ms:.3}"))),
            film.at().as_secs_f64(),
            film.showing().as_secs_f64(),
            film.frame_interval().as_secs_f64(),
            film.rate(),
            u8::from(film.is_playing()),
            blank(presented.present.map(|n| n.to_string())),
            shown.present,
            shown.refresh,
            shown.sampled,
            stage_platform::Clock::counter_seconds(shown.counter),
        );
    }
}

impl Drop for FilmLog {
    fn drop(&mut self) {
        let _ = self.out.flush();
    }
}

/// How long a turn of the frame loop may sleep while a film waits for its
/// next picture to be due: what it slept before films were paced.
pub const IDLE: Duration = Duration::from_millis(4);

/// A film's beat, kept to the display.
///
/// # Why the film is moved by the display and not by the clock
///
/// A film used to be advanced by the wall clock, like everything else, and
/// shown with whichever picture was due when the frame loop came round, at
/// the next refresh after it was drawn. When drawing a frame took longer
/// than a refresh -- a 4K film on an integrated card -- each picture went up
/// one, two or three refreshes after the last as the work happened to fall,
/// and the film stepped one, two or three pictures at a time to make up the
/// difference: the right speed on average, and an uneven stutter to look at.
/// Faster than the display could show, the pictures shown were whichever the
/// decoder had reached.
///
/// So while a film plays and nothing else on the slide moves, it goes on a
/// beat. A new picture goes up every [`Beat::refreshes`] refreshes and never
/// sooner -- the display holds each frame that long (`Renderer::pace`) -- and
/// the film moves the same [`Beat::step`] for each, a whole number of
/// pictures wherever the two rates allow. What the room sees is the same
/// step at the same interval for as long as the film plays: every picture of
/// a film of thirty a second for two refreshes each at 60 Hz; every second
/// picture, a refresh each, at twice its speed; every fourth at four times;
/// and on a machine that cannot draw that fast, every second picture for
/// four refreshes rather than whichever it managed.
///
/// # When a frame is late
///
/// The film does not catch up. A frame that took longer than its beat stays
/// up a refresh longer and the film goes on from where it was, a refresh
/// behind the clock -- a pause nobody sees, where catching up is the leap
/// everybody does. Four late steps in sixteen and the beat slows to one the
/// machine can keep: more refreshes a picture, and as many more pictures a
/// step. After a couple of seconds on time it tries the faster beat again,
/// and waits longer each time that does not hold. The first two seconds of a
/// film, or of a new speed, are not held against it.
pub struct Pace {
    /// How long one refresh of the display is.
    refresh: Duration,
    /// The beat in force, if a film is on one.
    beat: Option<Beat>,
    /// What the beat was chosen for: the film's rate and picture interval.
    chosen_for: Option<(f64, Duration)>,
    /// The fewest refreshes a picture this machine has kept up with lately.
    able: u32,
    /// When the last step of the film was taken, on the beat.
    stepped: Option<Instant>,
    /// Whether each recent step was late, oldest first.
    record: std::collections::VecDeque<bool>,
    /// Since when every step has been on time.
    calm_since: Option<Instant>,
    /// How long to stay on time before trying a faster beat.
    patience: Duration,
    /// When the beat in force began.
    began: Option<Instant>,
    /// The first vertical blank the display reported, and when it was, by the
    /// performance counter: what the refresh is measured from.
    measured_from: Option<(u32, f64)>,
}

/// A playing film, as a beat is chosen for it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Film {
    /// Its speed: 1 is its own.
    pub rate: f64,
    /// How long one picture lasts.
    ///
    /// Whether the decoder kept up is not asked. Every picture has to be
    /// decoded at any beat, so a slower one does not help a decoder that is
    /// behind -- it only shows fewer of the pictures it does make; measured
    /// at four times the day film's speed, it showed a third as many.
    pub interval: Duration,
}

/// How a playing film is stepped: every so many refreshes, so far.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Beat {
    /// Refreshes each picture stays up: 1 to 4, which is what a swapchain
    /// can be asked to hold a frame for.
    pub refreshes: u32,
    /// Pictures the film moves a step, when that is a whole number -- which
    /// it is for a film of thirty a second on a display of sixty, at every
    /// speed `+` reaches. `None` where the two rates do not divide (a 50 Hz
    /// projector): the film then moves by the refreshes' own time and shows
    /// the picture due, a regular pattern of steps rather than one step.
    pub pictures: Option<u32>,
    /// How far the film's clock moves a step, before its speed is applied
    /// (`Player::advance` applies it).
    pub step: Duration,
}

/// Steps in the record that a late one stays in.
const REMEMBERED: usize = 16;
/// How many late steps in the record slow the beat.
const TOO_LATE: usize = 4;
/// How long a new beat runs before a step of it can be late.
const WARMING: Duration = Duration::from_secs(2);
/// How long to stay on time before trying a faster beat, at first.
const PATIENCE: Duration = Duration::from_secs(2);
/// The longest wait before trying a faster beat again.
const MOST_PATIENCE: Duration = Duration::from_secs(48);

impl Pace {
    /// A pace for a display refreshing every `refresh`.
    #[must_use]
    pub fn new(refresh: Duration) -> Self {
        Self {
            refresh: refresh.max(Duration::from_millis(1)),
            beat: None,
            chosen_for: None,
            able: 1,
            stepped: None,
            record: std::collections::VecDeque::new(),
            calm_since: None,
            patience: PATIENCE,
            began: None,
            measured_from: None,
        }
    }

    /// What the display said after a present: the vertical blank its figures
    /// were sampled at and the performance counter then, in seconds. Over a
    /// second or more of them, that is how long a refresh really is -- 16.683
    /// ms at 59.94 Hz, where sixty a second is 16.667 and the difference is a
    /// step a thousand that comes a refresh early.
    pub fn shown(&mut self, sampled: u32, at: f64) {
        let Some((first, then)) = self.measured_from else {
            self.measured_from = Some((sampled, at));
            return;
        };
        let refreshes = sampled.wrapping_sub(first);
        if refreshes == 0 || refreshes > 1 << 20 || at <= then {
            // The count went backwards or jumped: another display, or a mode
            // change. Measured again from here.
            self.measured_from = Some((sampled, at));
            return;
        }
        if refreshes < 60 {
            return;
        }
        let refresh = (at - then) / f64::from(refreshes);
        if (0.004..=0.05).contains(&refresh) {
            let refresh = Duration::from_secs_f64(refresh);
            // Kept unless it has moved by more than a thousandth, so that the
            // beat is not chosen afresh for every rounding of the measurement.
            let moved = (refresh.as_secs_f64() / self.refresh.as_secs_f64() - 1.0).abs();
            if moved > 1e-3 {
                self.refresh = refresh;
                self.beat = None;
            }
        } else {
            self.measured_from = Some((sampled, at));
        }
    }

    /// How long one refresh is.
    #[must_use]
    pub fn refresh(&self) -> Duration {
        self.refresh
    }

    /// The display's refresh changed: the window moved to another one.
    pub fn set_refresh(&mut self, refresh: Duration) {
        let refresh = refresh.max(Duration::from_millis(1));
        if refresh != self.refresh {
            self.refresh = refresh;
            self.leave();
        }
    }

    /// The beat in force, if any.
    #[must_use]
    pub fn beat(&self) -> Option<Beat> {
        self.beat
    }

    /// How many refreshes the frame about to be presented should stay up
    /// for at least: the beat's, or one.
    #[must_use]
    pub fn refreshes(&self) -> u32 {
        self.beat.map_or(1, |beat| beat.refreshes)
    }

    /// Off the beat: no film playing, or something else moving.
    fn leave(&mut self) {
        self.beat = None;
        self.chosen_for = None;
        self.stepped = None;
        self.record.clear();
        self.calm_since = None;
    }

    /// The beat for a film of `interval` a picture played at `rate`, on a
    /// machine that keeps up with no fewer than `able` refreshes a picture.
    ///
    /// `None` when even four refreshes is less than a picture lasts -- a film
    /// played slowly -- which needs no beat: its pictures change seldom
    /// enough to go up when they are due.
    #[must_use]
    pub fn beat_for(&self, rate: f64, interval: Duration, able: u32) -> Option<Beat> {
        if !(rate.is_finite() && rate > 0.0) || interval.is_zero() {
            return None;
        }
        // How many pictures pass in one refresh.
        let per_refresh = rate * self.refresh.as_secs_f64() / interval.as_secs_f64();
        // At least one new picture a step, or a step shows nothing new.
        let fewest = (1..=4u32).find(|&n| f64::from(n) * per_refresh >= 1.0 - 1e-3)?;
        let from = fewest.max(able).min(4);
        // Rounded to whole pictures where that is within two percent: at
        // 59.94 Hz two refreshes are a thousandth more than a picture of a
        // film of thirty a second, and stepping whole pictures plays it a
        // thousandth slow where stepping the refreshes' time would skip a
        // picture every thousand.
        let whole = |n: u32| {
            let pictures = f64::from(n) * per_refresh;
            let nearest = pictures.round();
            (nearest >= 1.0 && (pictures - nearest).abs() <= 0.02 * nearest)
                .then_some(nearest as u32)
        };
        // A beat that steps whole pictures if there is one from there, so
        // that every step is the same; otherwise the first.
        let refreshes = (from..=4).find(|&n| whole(n).is_some()).unwrap_or(from);
        let pictures = whole(refreshes);
        let step = match pictures {
            Some(pictures) => interval.mul_f64(f64::from(pictures) / rate),
            None => self.refresh * refreshes,
        };
        Some(Beat { refreshes, pictures, step })
    }

    /// One turn of the frame loop: how far to move the playing film, if it
    /// is on a beat.
    ///
    /// `film` is the playing film's rate and picture interval, `None` when
    /// none is playing or something else on the slide is moving -- then
    /// there is no beat, and the film moves with the clock as everything else
    /// does. `Some(step)` moves it a step; `Some(Duration::ZERO)` holds it,
    /// because its next step is not due.
    pub fn turn(&mut self, film: Option<Film>, now: Instant) -> Option<Duration> {
        let Some(Film { rate, interval }) = film else {
            self.leave();
            return None;
        };
        if self.chosen_for != Some((rate, interval)) || self.beat.is_none() {
            let Some(beat) = self.beat_for(rate, interval, self.able) else {
                self.leave();
                return None;
            };
            if self.beat.map(|old| old.refreshes) != Some(beat.refreshes)
                || self.chosen_for != Some((rate, interval))
            {
                self.record.clear();
                self.calm_since = Some(now);
            }
            // Warming up after a start or a new speed only: a beat slowed for
            // being late is judged from its first step, or a machine that
            // cannot keep up would take seconds to find the beat it can.
            if self.chosen_for != Some((rate, interval)) {
                self.began = Some(now);
            }
            self.beat = Some(beat);
            self.chosen_for = Some((rate, interval));
        }
        let beat = self.beat?;
        let period = self.refresh * beat.refreshes;
        let slack = self.refresh / 2;
        match self.stepped {
            Some(last) if now + slack < last + period => Some(Duration::ZERO),
            Some(last) => {
                // Late if the step comes half a refresh or more after it was
                // due: the frame before it stayed up longer than its beat.
                let overdue = now > last + period + slack;
                self.remember(overdue, now);
                // On time -- up to half a refresh early or late -- the beat
                // goes on from where it should be, whatever the decoder did;
                // overdue, from now. Never catching up, and never early: a
                // step taken a little soon does not bring the next one
                // sooner.
                self.stepped = Some(if overdue { now } else { last + period });
                Some(beat.step)
            }
            None => {
                self.stepped = Some(now);
                Some(beat.step)
            }
        }
    }

    /// How long the loop may sleep before the next step is due, at most
    /// [`IDLE`].
    #[must_use]
    pub fn idle(&self, now: Instant) -> Duration {
        match (self.beat, self.stepped) {
            (Some(beat), Some(last)) => {
                let due = last + self.refresh * beat.refreshes;
                due.saturating_duration_since(now).min(IDLE)
            }
            _ => IDLE,
        }
    }

    /// Records whether a step was late, and slows or quickens the beat on it.
    fn remember(&mut self, late: bool, now: Instant) {
        // The first steps of a beat are not held against it: a film just
        // started, or a speed just changed, is the decoder finding its feet.
        let late = late && self.began.is_none_or(|began| now.duration_since(began) >= WARMING);
        self.record.push_back(late);
        if self.record.len() > REMEMBERED {
            self.record.pop_front();
        }
        let Some(beat) = self.beat else { return };
        if late {
            self.calm_since = Some(now);
            let lates = self.record.iter().filter(|&&late| late).count();
            if lates >= TOO_LATE && beat.refreshes < 4 {
                // A beat this machine does not keep: one refresh more a
                // picture, and longer before the faster one is tried again
                // if it was tried and failed.
                if self.able < beat.refreshes {
                    self.patience = (self.patience * 2).min(MOST_PATIENCE);
                }
                self.able = beat.refreshes + 1;
                self.beat = None;
            }
            return;
        }
        let calm = self.calm_since.is_some_and(|since| now.duration_since(since) >= self.patience);
        if calm && self.able > 1 && self.record.len() >= REMEMBERED {
            // On time for a while: try the next faster beat -- the next one
            // that steps whole pictures, which at a film's own speed is two
            // refreshes from four rather than three.
            if let Some((rate, interval)) = self.chosen_for {
                let mut able = self.able;
                while able > 1
                    && self
                        .beat_for(rate, interval, able - 1)
                        .is_some_and(|faster| faster.refreshes >= beat.refreshes)
                {
                    able -= 1;
                }
                self.able = (able - 1).max(1);
            }
            self.beat = None;
            self.calm_since = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIXTY: Duration = Duration::from_nanos(16_683_350);
    const THIRTY: Duration = Duration::from_nanos(33_333_333);

    #[test]
    fn a_film_of_thirty_a_second_steps_whole_pictures_at_every_speed() {
        let pace = Pace::new(SIXTY);
        let beat = |rate| pace.beat_for(rate, THIRTY, 1).expect("a beat");
        assert_eq!((beat(1.0).refreshes, beat(1.0).pictures), (2, Some(1)));
        assert_eq!((beat(2.0).refreshes, beat(2.0).pictures), (1, Some(1)));
        assert_eq!((beat(4.0).refreshes, beat(4.0).pictures), (1, Some(2)));
        assert_eq!((beat(16.0).refreshes, beat(16.0).pictures), (1, Some(8)));
        // Exactly the pictures' own time, so the film steps whole pictures.
        assert_eq!(beat(1.0).step, THIRTY);
        assert_eq!(beat(4.0).step, THIRTY.mul_f64(0.5));
    }

    #[test]
    fn a_machine_that_cannot_keep_up_gets_a_slower_beat_of_whole_steps() {
        let pace = Pace::new(SIXTY);
        // Able to keep three refreshes a picture: at its own speed three would
        // step a picture and a half, so four, stepping two.
        let beat = pace.beat_for(1.0, THIRTY, 3).expect("a beat");
        assert_eq!((beat.refreshes, beat.pictures), (4, Some(2)));
        let beat = pace.beat_for(2.0, THIRTY, 3).expect("a beat");
        assert_eq!((beat.refreshes, beat.pictures), (3, Some(3)));
    }

    #[test]
    fn a_slow_film_has_no_beat_and_a_display_that_does_not_divide_has_no_whole_step() {
        let pace = Pace::new(SIXTY);
        assert!(pace.beat_for(0.25, THIRTY, 1).is_none(), "a picture lasts eight refreshes");
        let fifty = Pace::new(Duration::from_millis(20));
        let beat = fifty.beat_for(1.0, THIRTY, 1).expect("a beat");
        assert_eq!(beat.refreshes, 2);
        assert_eq!(beat.pictures, None, "two refreshes at 50 Hz are 1.2 pictures");
        assert_eq!(beat.step, Duration::from_millis(40));
    }

    #[test]
    fn a_step_is_taken_once_a_beat_and_never_to_catch_up() {
        let mut pace = Pace::new(SIXTY);
        let start = Instant::now();
        let film = Some(Film { rate: 1.0, interval: THIRTY });
        assert_eq!(pace.turn(film, start), Some(THIRTY), "the first step at once");
        // A turn a few milliseconds later: not due.
        assert_eq!(pace.turn(film, start + Duration::from_millis(4)), Some(Duration::ZERO));
        // Two refreshes on: due.
        let next = start + SIXTY * 2;
        assert_eq!(pace.turn(film, next), Some(THIRTY));
        // A frame that stayed up three refreshes too long: one step, not four.
        let late = next + SIXTY * 5;
        assert_eq!(pace.turn(film, late), Some(THIRTY));
        assert_eq!(pace.turn(film, late + Duration::from_millis(1)), Some(Duration::ZERO));
    }

    #[test]
    fn a_loop_turning_freely_steps_the_film_no_faster_than_its_beat() {
        // Nothing drawn -- the decoder behind, or a renderer that does not
        // wait for the display -- and the loop comes round every millisecond.
        // Half a refresh's grace each step must not add up to a film running
        // at one and a half times its speed.
        let mut pace = Pace::new(SIXTY);
        let start = Instant::now();
        let film = Some(Film { rate: 1.0, interval: THIRTY });
        let mut steps = 0;
        let mut now = start;
        while now < start + Duration::from_secs(2) {
            if pace.turn(film, now).is_some_and(|step| !step.is_zero()) {
                steps += 1;
            }
            now += Duration::from_millis(1);
        }
        // Two seconds of a beat of two refreshes at 59.94 Hz, whatever beat
        // the decoder's lateness slowed it to: never more steps than that.
        assert!(steps <= 61, "{steps} steps in two seconds");
        assert!(steps >= 29, "{steps} steps in two seconds");
    }

    #[test]
    fn late_steps_slow_the_beat_and_a_calm_spell_quickens_it_again() {
        let mut pace = Pace::new(SIXTY);
        let film = Some(Film { rate: 1.0, interval: THIRTY });
        let mut now = Instant::now();
        pace.turn(film, now);
        // The first seconds of a beat, on time or not, are its warming up.
        for _ in 0..80 {
            now += SIXTY * 2;
            pace.turn(film, now);
        }
        assert_eq!(pace.beat().map(|beat| beat.refreshes), Some(2));
        // A late step now and then is a hitch, and the beat holds.
        for _ in 0..TOO_LATE - 1 {
            now += SIXTY * 3;
            pace.turn(film, now);
            for _ in 0..REMEMBERED {
                now += SIXTY * 2;
                pace.turn(film, now);
            }
        }
        assert_eq!(
            pace.beat().map(|beat| beat.refreshes),
            Some(2),
            "hitches are not a slow machine"
        );
        // Then every step three refreshes apart where the beat is two.
        for _ in 0..TOO_LATE + 1 {
            now += SIXTY * 3;
            pace.turn(film, now);
        }
        pace.turn(film, now);
        assert_eq!(pace.beat().map(|beat| beat.refreshes), Some(4), "two pictures a step");
        // On time at four for long enough: back to two.
        for _ in 0..400 {
            now += SIXTY * 4;
            pace.turn(film, now);
            if pace.beat().is_some_and(|beat| beat.refreshes == 2) {
                break;
            }
        }
        assert_eq!(pace.beat().map(|beat| beat.refreshes), Some(2));
    }

    #[test]
    fn something_else_moving_takes_the_film_off_the_beat() {
        let mut pace = Pace::new(SIXTY);
        let now = Instant::now();
        assert!(pace.turn(Some(Film { rate: 1.0, interval: THIRTY }), now).is_some());
        assert_eq!(pace.turn(None, now + SIXTY), None);
        assert_eq!(pace.refreshes(), 1);
    }
}
