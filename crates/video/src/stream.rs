//! A video that can only be read forwards.
//!
//! [`Frames`](crate::Frames) can open any frame it likes: frame 400 is a file.
//! A compressed video cannot. Its pictures come out in order, each one decoded
//! from the ones before it, and the only way in anywhere else is a *seek*,
//! which lands on a key frame at or before the time asked for and reads forward
//! from there. [`Stream`] is the decoder for that shape of thing.
//!
//! What produces the pictures is a [`Source`], and this crate does not know
//! what it is. On Windows it is Media Foundation, reached through
//! `stage-platform` and joined to the trait by the runtime (ADR-0009); in the
//! tests below it is a list of colours. Everything here is about *when* a
//! picture is shown, which is the half of video this crate exists to own.
//!
//! # The source lives on a thread of its own
//!
//! Twice over. Decoding a 1080p picture is around twenty milliseconds and a
//! frame at 60 Hz is sixteen, so it cannot happen on the thread that draws —
//! the reason [`Frames`](crate::Frames) reads ahead, and the same answer. And a
//! platform decoder may belong to the thread that made it (COM's does), so it
//! is *opened* on that thread too: [`Stream::open`] takes a function that
//! builds the source rather than a source.
//!
//! # A few pictures ahead
//!
//! The stream always holds the picture that is showing and wants the one after
//! it, because the only way to know that the showing picture is still the
//! right one is to know when the next one starts. Behind those, [`AHEAD`] more
//! reads are in flight, and never more: memory is [`AHEAD`] + 2 pictures at
//! most, whatever the length of the film.
//!
//! It was one read, and that was a ceiling nobody had meant to build: a frame
//! could take at most the one picture that had arrived since the last frame,
//! so a film was never shown faster than the display drew. At four times its
//! speed a film of thirty pictures a second wants a hundred and twenty, and
//! got sixty — it fell behind the clock until it was [`LEAP`] behind and was
//! sought, so a clock drawn in the film crawled and then jumped. The decoder
//! was not the limit: a 1080p picture is nine milliseconds on the desktop this
//! was found on. With reads waiting, one frame takes every picture that is due.
//!
//! # Time is measured from the first picture
//!
//! An encoder often stamps its first picture a frame in — the two files this
//! was written against start at 1/30 s and 1/12 s — and a file whose pictures
//! run from 0.033 s to 28.033 s is, to anybody watching, a film that runs from
//! 0 to 28. So the first picture a source ever produces is where the stream's
//! clock starts, and every time is shifted by that: picture *n* of a film at a
//! steady rate is showing from *n* / rate, exactly as frame *n* of a directory
//! of frames is.
//!
//! # Only the pictures a beat will show are made
//!
//! A film on a beat (`stage_runtime::pace`) is looked at every so far
//! ([`Decoder::sample_every`]): every second picture at twice its speed,
//! every fourth at four times. Every picture still has to be decoded -- each
//! is made from the ones before it -- but only those the beat lands on have
//! to be made into pictures, and that was the larger half of what a 4K
//! picture cost. So the stream tells its source where the beat falls
//! ([`Source::read_wanted`]), and the rest are decoded and passed over.
//!
//! # Which picture comes out never depends on the clock
//!
//! By default a picture that has not arrived is waited for, so the answer to
//! `frame_at(t)` is a function of `t` and the file and nothing else. That is
//! what §59's byte-identical recording needs. [`Stream::hold_when_behind`] is
//! the other trade, for a room: hold what is showing and take the new picture
//! when it comes.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::time::Duration;

use crate::{Decoder, Error, Frame};

/// How far ahead a time may be before it is sought rather than read up to.
///
/// Reading forward costs a decode for every picture in between; a seek costs
/// one jump and then the pictures from the key frame it landed on. Two seconds
/// is past the distance between key frames in anything an encoder writes by
/// default, so beyond it the seek is the cheaper way to the same picture — and
/// it is the same picture either way, which a test holds.
const LEAP: Duration = Duration::from_secs(2);

/// How many reads may be asked for and not yet answered.
///
/// Enough that the worker is still decoding when a frame comes to take what it
/// has: two pictures of nine milliseconds each is a 60 Hz frame, and the third
/// is room for one that takes longer. More would only be memory — a picture of
/// a 1080p film is eight megabytes.
const AHEAD: usize = 3;

/// Pictures in order, from whatever decodes them.
pub trait Source {
    /// The next picture, or `None` at the end.
    ///
    /// The frame's `time` is when it starts being the picture that shows.
    fn read(&mut self) -> Result<Option<Frame>, Error>;

    /// Moves so that reading carries on from **at or before** `to`.
    ///
    /// At or before, not at: a compressed video can only be entered at a key
    /// frame. [`Stream`] reads forward from wherever this lands.
    fn seek(&mut self, to: Duration) -> Result<(), Error>;

    /// The next picture whose start `wanted` says yes to, the ones before it
    /// decoded and passed over without being made into pictures; `None` at
    /// the end.
    ///
    /// For a film on a beat, which shows one picture in so many: decoding is
    /// what the pictures between cannot be spared, and making a picture of
    /// one is what they can. A source that cannot tell the two apart reads
    /// the next picture, which is what this does unless it says otherwise --
    /// the stream then shows the picture due among those it is given.
    fn read_wanted(&mut self, wanted: &dyn Fn(Duration) -> bool) -> Result<Option<Frame>, Error> {
        let _ = wanted;
        self.read()
    }
}

/// A source, and what it knows before the first picture.
pub struct Opened {
    /// The picture's size, in pixels.
    pub size: (u32, u32),
    /// How long the whole video lasts.
    pub duration: Duration,
    /// How long one picture is shown for, when the file states a steady rate.
    ///
    /// Only for stepping a picture at a time: pictures carry their own times
    /// and are *shown* by those.
    pub interval: Option<Duration>,
    /// Where the pictures come from.
    pub source: Box<dyn Source>,
}

/// What the stream asks of the thread that owns the source.
enum Ask {
    /// The next picture.
    Next,
    /// Start again from at or before this time. The number is the stream's
    /// count of seeks, which comes back on every answer after it.
    Seek(Duration, u64),
    /// From now on make pictures only of those a beat lands on; `None`, of
    /// every one.
    Sample(Option<Beat>),
}

/// Where a beat lands, on the source's clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Beat {
    /// A moment the film is looked at.
    from: Duration,
    /// How far apart the moments are.
    every: Duration,
    /// How long one picture lasts.
    lasts: Duration,
}

impl Beat {
    /// Whether the picture starting at `start` is showing at one of the
    /// moments from [`Beat::from`] on.
    fn wants(&self, start: Duration) -> bool {
        let end = start.saturating_add(self.lasts);
        if end <= self.from || self.every.is_zero() {
            return end > self.from;
        }
        // The first moment at or after the picture's start.
        let past = start.saturating_sub(self.from).as_nanos();
        let every = self.every.as_nanos();
        let moment = self.from.as_nanos() + past.div_ceil(every) * every;
        moment < end.as_nanos()
    }
}

/// A picture, the end, or what went wrong — and which seek it follows.
type Told = (u64, Result<Option<Frame>, Error>);

/// What a wait for the next picture produced.
enum Arrival {
    /// A picture.
    Picture(Frame),
    /// The video has no more.
    End,
    /// Not yet. Only under [`Stream::hold_when_behind`].
    Later,
    /// The source could not produce one, or is gone.
    Failed(Error),
}

/// A video read forwards through a [`Source`].
pub struct Stream {
    size: (u32, u32),
    duration: Duration,
    /// What the file says one picture lasts, if it says.
    interval: Option<Duration>,
    ask: Sender<Ask>,
    told: Receiver<Told>,
    /// How many seeks there have been. An answer carrying an older number was
    /// read before the last one and is thrown away.
    seeks: u64,
    /// How many reads have been asked for, since the last seek, and not
    /// answered.
    asked: usize,
    /// The picture that is showing.
    current: Option<Frame>,
    /// The one after it, once it has arrived.
    next: Option<Frame>,
    /// Whether the source has said there are no more.
    ended: bool,
    /// Whether `current` has changed, or been asked for again, since it was
    /// last handed over.
    fresh: bool,
    /// Where the last seek was aimed.
    sought: Duration,
    /// Whether anything has been shown past the first picture since that seek.
    advanced: bool,
    /// Whether to hold the last picture rather than wait for the next.
    hold: bool,
    /// The most recent thing that went wrong.
    failure: Option<Error>,
    /// Whether the stream stopped because something went wrong, rather than
    /// because the video ran out. Unlike `failure` this is not kept: starting
    /// again clears it.
    faulted: bool,
    /// Whether whoever is driving has asked again since the stream stopped.
    ///
    /// A stream that has stopped stays stopped, so that a picture that will
    /// not decode is not read again sixty times a second. But "stopped" was
    /// also for ever: a seek that failed once -- or a first picture that did --
    /// left nothing showing and nothing coming, and the only way back to
    /// reading was a test on the picture showing, of which there was none. So
    /// a rewind could not bring the film back, and nor could leaving the slide
    /// and returning. [`Decoder::invalidate`] is what a rewind, a seek and a
    /// loop coming round all call, and is taken as the asking.
    again: bool,
    /// When the source's first picture starts, by the source's own clock.
    /// Every time this type takes or gives is measured from there.
    origin: Option<Duration>,
    /// How far apart the moments are that the film is looked at, when it is
    /// on a beat ([`Decoder::sample_every`]).
    every: Option<Duration>,
    /// The moment the beat was last placed from, on this stream's clock: the
    /// source has been told to make pictures only of those it lands on.
    placed: Option<Duration>,
}

impl Stream {
    /// Opens a source on a thread of its own and waits for it to say what it is.
    ///
    /// `open` runs on that thread, and the source never leaves it — which is
    /// what lets a source be something that must not.
    pub fn open(
        open: impl FnOnce() -> Result<Opened, Error> + Send + 'static,
    ) -> Result<Self, Error> {
        let (ask, asked) = channel::<Ask>();
        // Room for every read that may be asked for, so that what the worker
        // has decoded is waiting here when a frame comes for it. A worker
        // with more than that to tell -- answers to reads from before a seek
        // that nobody has taken -- waits here rather than decoding the rest of
        // the film into memory.
        let (tell, told) = sync_channel::<Told>(AHEAD);
        let (hello, greeted) =
            sync_channel::<Result<((u32, u32), Duration, Option<Duration>), Error>>(1);

        std::thread::spawn(move || {
            let mut source = match open() {
                Ok(opened) => {
                    if hello.send(Ok((opened.size, opened.duration, opened.interval))).is_err() {
                        return;
                    }
                    opened.source
                }
                Err(error) => {
                    let _ = hello.send(Err(error));
                    return;
                }
            };
            serve(source.as_mut(), &asked, &tell);
        });

        let (size, duration, interval) = greeted.recv().map_err(|_| {
            Error::Unreadable("the video's decoder stopped before it started".into())
        })??;
        let mut stream = Self {
            size,
            duration,
            interval,
            ask,
            told,
            seeks: 0,
            asked: 0,
            current: None,
            next: None,
            ended: false,
            fresh: false,
            sought: Duration::ZERO,
            advanced: false,
            hold: false,
            failure: None,
            faulted: false,
            again: false,
            origin: None,
            every: None,
            placed: None,
        };
        // The first picture is on its way before anybody wants it, because a
        // texture with nothing in it draws nothing.
        stream.request();
        Ok(stream)
    }

    /// Holds the previous picture rather than waiting for a late one.
    ///
    /// **For a presentation only**, and for the reason
    /// [`Frames::hold_when_behind`](crate::Frames::hold_when_behind) gives: a
    /// video a thirtieth of a second behind is invisible in a room and a frame
    /// loop waiting on a decoder is not — and what comes out then depends on a
    /// thread's timing, which a recording must never do.
    #[must_use]
    pub fn hold_when_behind(mut self) -> Self {
        self.hold = true;
        self
    }

    /// Asks for the next pictures, up to [`AHEAD`] of them.
    fn request(&mut self) {
        while self.asked < AHEAD && !self.ended && self.ask.send(Ask::Next).is_ok() {
            self.asked += 1;
        }
    }

    /// Tells the source where the beat lands from `time` on, if the film is
    /// on one and it has moved off where it was placed: the first moment, a
    /// seek, a skip. On the beat's own steps it stays where it is.
    fn place(&mut self, time: Duration) {
        let (Some(every), Some(origin), Some(lasts)) = (self.every, self.origin, self.interval)
        else {
            return;
        };
        let on_it = self.placed.is_some_and(|placed| {
            time >= placed && {
                let off = (time - placed).as_nanos() % every.as_nanos().max(1);
                off.min(every.as_nanos() - off) < 1_000_000
            }
        });
        if !on_it {
            self.placed = Some(time);
            let beat = Beat { from: time.saturating_add(origin), every, lasts };
            let _ = self.ask.send(Ask::Sample(Some(beat)));
        }
    }

    /// Starts again from at or before `to`.
    fn restart(&mut self, to: Duration) {
        self.seeks += 1;
        self.sought = to;
        self.advanced = false;
        self.asked = 0;
        self.ended = false;
        self.faulted = false;
        self.again = false;
        self.next = None;
        // Forgotten here, though it stays on the screen: a texture keeps what
        // it was last given, so under `hold_when_behind` the room goes on
        // looking at the old picture until the first new one arrives.
        self.current = None;
        // The source's clock, not this one's. The origin is known: nothing is
        // sought before something has been shown.
        let there = to.saturating_add(self.origin.unwrap_or_default());
        if self.ask.send(Ask::Seek(there, self.seeks)).is_err() {
            self.ended = true;
        }
    }

    /// The answer to the oldest read in flight.
    fn arrival(&mut self) -> Arrival {
        self.request();
        if self.asked == 0 {
            return Arrival::Failed(Error::Unreadable("the video's decoder has stopped".into()));
        }
        loop {
            let (seek, answer) = if self.hold {
                match self.told.try_recv() {
                    Ok(told) => told,
                    Err(TryRecvError::Empty) => return Arrival::Later,
                    Err(TryRecvError::Disconnected) => {
                        return Arrival::Failed(Error::Unreadable(
                            "the video's decoder has stopped".into(),
                        ));
                    }
                }
            } else {
                match self.told.recv() {
                    Ok(told) => told,
                    Err(_) => {
                        return Arrival::Failed(Error::Unreadable(
                            "the video's decoder has stopped".into(),
                        ));
                    }
                }
            };
            if seek != self.seeks {
                // Read before the last seek: a picture from somewhere this is
                // no longer looking.
                continue;
            }
            self.asked -= 1;
            return match answer {
                Ok(Some(mut frame)) => {
                    let origin = *self.origin.get_or_insert(frame.time);
                    frame.time = frame.time.saturating_sub(origin);
                    Arrival::Picture(frame)
                }
                Ok(None) => Arrival::End,
                Err(error) => Arrival::Failed(error),
            };
        }
    }
}

/// The worker: one source, answering until nobody is asking.
fn serve(source: &mut dyn Source, asked: &Receiver<Ask>, tell: &SyncSender<Told>) {
    // Where a beat lands, when the film is on one: only those pictures are
    // made. Taken as soon as it is said, ahead of the reads before it.
    let mut beat: Option<Beat> = None;
    let mut seek = 0u64;
    // A seek that failed is the answer to every read after it, until the next
    // seek: there is nobody to tell at the time, and reading on from the old
    // place would hand over pictures from somewhere that was not asked for.
    let mut failed: Option<Error> = None;
    let mut waiting = VecDeque::new();
    loop {
        // Everything asked so far, so that a seek is not kept waiting behind
        // reads from the place it leaves. Their answers would be thrown away,
        // and the stream stopped counting them when it sought.
        for ask in asked.try_iter() {
            match ask {
                Ask::Sample(placed) => beat = placed,
                ask => waiting.push_back(ask),
            }
        }
        if let Some(last) = waiting.iter().rposition(|ask| matches!(ask, Ask::Seek(..))) {
            waiting.drain(..last);
        }
        let ask = match waiting.pop_front() {
            Some(ask) => ask,
            // A dropped stream closes the channel, which is the only way this
            // ends.
            None => match asked.recv() {
                Ok(ask) => ask,
                Err(_) => return,
            },
        };
        match ask {
            Ask::Seek(to, number) => {
                seek = number;
                failed = source.seek(to).err();
            }
            Ask::Sample(placed) => beat = placed,
            Ask::Next => {
                let answer = match (&failed, beat) {
                    (Some(error), _) => Err(error.clone()),
                    (None, Some(beat)) => source.read_wanted(&|start| beat.wants(start)),
                    (None, None) => source.read(),
                };
                if tell.send((seek, answer)).is_err() {
                    return;
                }
            }
        }
    }
}

impl Decoder for Stream {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn duration(&self) -> Duration {
        self.duration
    }

    fn frame_at(&mut self, time: Duration) -> Option<Frame> {
        // Stopped, and asked again: start from where the asking points. Only
        // where there is something to recover from -- a fault, or nothing to
        // show at all -- because a film that simply reached its end and is
        // holding its last picture is where it should be.
        if self.again && self.ended && (self.faulted || self.current.is_none()) {
            self.restart(time);
        }
        self.again = false;
        self.place(time);

        // Back: a rewind, or a loop coming round.
        if let Some(current) = &self.current {
            // Back means *before the picture that is showing* — except that
            // the picture a seek lands on may start after the time that was
            // asked for, if a source's "at or before" is not quite kept, and
            // seeking again for the same time would land on it again, for
            // ever. So a seek is only repeated for a time earlier than the
            // last one aimed at.
            if time < current.time && (self.advanced || time < self.sought) {
                self.restart(time);
            }
        }

        loop {
            if self.current.is_none() {
                if self.ended {
                    // Nothing to show and nothing coming: an empty video, or
                    // one whose first picture would not decode. What went
                    // wrong is already in `failure`.
                    break;
                }
                match self.arrival() {
                    Arrival::Picture(frame) => {
                        self.current = Some(frame);
                        self.fresh = true;
                    }
                    Arrival::End => {
                        self.ended = true;
                        break;
                    }
                    Arrival::Later => break,
                    Arrival::Failed(error) => {
                        self.failure = Some(error);
                        self.faulted = true;
                        self.ended = true;
                        break;
                    }
                }
                continue;
            }
            if self.next.is_none() {
                if self.ended {
                    break;
                }
                match self.arrival() {
                    Arrival::Picture(frame) => self.next = Some(frame),
                    Arrival::End => {
                        self.ended = true;
                        break;
                    }
                    Arrival::Later => break,
                    Arrival::Failed(error) => {
                        // Kept, and the picture showing is held: one picture
                        // that will not decode costs the rest of this video
                        // and not the talk (§34).
                        self.failure = Some(error);
                        self.faulted = true;
                        self.ended = true;
                        break;
                    }
                }
            }
            match &self.next {
                Some(next) if next.time <= time => {
                    // Due — and if it is due by more than is worth reading up
                    // to, go there instead. Once per place: after a seek the
                    // pictures between its key frame and the time are read,
                    // however many there are, or a film of pictures that each
                    // last three seconds would be sought on every frame for
                    // the picture it already has.
                    if time.saturating_sub(next.time) > LEAP
                        && time.saturating_sub(self.sought) > LEAP
                    {
                        self.restart(time);
                        continue;
                    }
                    self.current = self.next.take();
                    self.advanced = true;
                    self.fresh = true;
                }
                _ => break,
            }
        }
        // The reads after these, started now so that they are done by the time
        // they are wanted.
        if self.current.is_some() {
            self.request();
        }

        if !self.fresh {
            return None;
        }
        let frame = self.current.as_ref()?;
        if (frame.width, frame.height) != self.size {
            // A file that changes size part way through would be drawn
            // stretched. Refused, and said, as a ragged sequence is.
            self.failure = Some(Error::Ragged {
                expected: self.size,
                found: (frame.width, frame.height),
                file: format!("the picture at {:.3} s", frame.time.as_secs_f64()),
            });
            self.fresh = false;
            return None;
        }
        self.fresh = false;
        Some(Frame { time, ..frame.clone() })
    }

    fn showing(&self) -> Option<Duration> {
        self.current.as_ref().map(|frame| frame.time)
    }

    fn sample_every(&mut self, step: Option<Duration>) {
        if step == self.every {
            return;
        }
        self.every = step;
        self.placed = None;
        if step.is_none() {
            let _ = self.ask.send(Ask::Sample(None));
        }
    }

    fn invalidate(&mut self) {
        // The pixels are still here, so asking again costs a copy and no
        // decode.
        self.fresh = self.current.is_some();
        // And if the stream had stopped, this is somebody wanting it back.
        self.again = self.ended;
    }

    fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }

    fn frame_interval(&self) -> Option<Duration> {
        // What the file says, or failing that what it does: the gap between
        // the picture showing and the one after it, which for a film at a
        // steady rate is the same number.
        self.interval.filter(|interval| !interval.is_zero()).or_else(|| {
            let (current, next) = (self.current.as_ref()?, self.next.as_ref()?);
            Some(next.time.saturating_sub(current.time)).filter(|gap| !gap.is_zero())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// What a scripted source was asked to do.
    #[derive(Default)]
    struct Log {
        reads: usize,
        seeks: Vec<Duration>,
        /// How many pictures were made, of those read: all of them, unless a
        /// beat said which were wanted.
        made: usize,
    }

    /// Pictures a tenth of a second apart whose red channel is their number,
    /// with a key frame every `key` pictures — so a seek lands where a real
    /// one does: at or before.
    struct Scripted {
        count: usize,
        key: usize,
        /// When the first picture starts.
        offset: Duration,
        at: usize,
        log: Arc<Mutex<Log>>,
        /// The picture that will not decode, if there is one.
        broken: Option<usize>,
        /// Reads wait for one of these each, when there is a gate at all.
        gate: Option<Receiver<()>>,
        /// How many of the next seeks are refused.
        refused: usize,
    }

    const STEP: Duration = Duration::from_millis(100);

    impl Source for Scripted {
        fn read(&mut self) -> Result<Option<Frame>, Error> {
            if let Some(gate) = &self.gate {
                let _ = gate.recv();
            }
            self.log.lock().expect("the log").reads += 1;
            if self.at >= self.count {
                return Ok(None);
            }
            let index = self.at;
            self.at += 1;
            if self.broken == Some(index) {
                return Err(Error::Undecodable(format!("picture {index}")));
            }
            self.log.lock().expect("the log").made += 1;
            Ok(Some(Frame {
                width: 2,
                height: 2,
                rgba: std::sync::Arc::new([index as u8, 0, 0, 255].repeat(4)),
                opaque: true,
                time: self.offset + STEP * index as u32,
            }))
        }

        fn seek(&mut self, to: Duration) -> Result<(), Error> {
            self.log.lock().expect("the log").seeks.push(to);
            if self.refused > 0 {
                self.refused -= 1;
                return Err(Error::Undecodable("a seek the source refused".into()));
            }
            let index = (to.saturating_sub(self.offset).as_millis() / STEP.as_millis()) as usize;
            self.at = index.min(self.count.saturating_sub(1)) / self.key * self.key;
            Ok(())
        }

        fn read_wanted(
            &mut self,
            wanted: &dyn Fn(Duration) -> bool,
        ) -> Result<Option<Frame>, Error> {
            loop {
                if let Some(gate) = &self.gate {
                    let _ = gate.recv();
                }
                self.log.lock().expect("the log").reads += 1;
                if self.at >= self.count {
                    return Ok(None);
                }
                let index = self.at;
                self.at += 1;
                let time = self.offset + STEP * index as u32;
                if !wanted(time) {
                    continue;
                }
                self.log.lock().expect("the log").made += 1;
                return Ok(Some(Frame {
                    width: 2,
                    height: 2,
                    rgba: std::sync::Arc::new([index as u8, 0, 0, 255].repeat(4)),
                    opaque: true,
                    time,
                }));
            }
        }
    }

    /// A stream that knows its pictures' rate, as a file says it.
    fn stream_at_rate(source: Scripted) -> Stream {
        let duration = source.offset + STEP * source.count as u32;
        Stream::open(move || {
            Ok(Opened { size: (2, 2), duration, interval: Some(STEP), source: Box::new(source) })
        })
        .expect("it opens")
    }

    #[test]
    fn a_beat_lands_on_the_picture_showing_at_each_of_its_moments() {
        let beat = Beat { from: millis(50), every: millis(300), lasts: STEP };
        let wanted: Vec<usize> = (0..12).filter(|&n| beat.wants(STEP * n as u32)).collect();
        assert_eq!(wanted, [0, 3, 6, 9], "showing at 50, 350, 650 and 950 ms");
        // Nothing before the first moment.
        let later = Beat { from: millis(450), every: millis(300), lasts: STEP };
        assert!(!later.wants(millis(300)));
        assert!(later.wants(millis(400)));
    }

    #[test]
    fn on_a_beat_only_the_pictures_it_shows_are_made() {
        // Every third picture shown, as at three times a film's speed: all of
        // them decoded, a third of them made into pictures, and the picture
        // due at every moment the one shown.
        let (source, log) = scripted(40, 40);
        let mut video = stream_at_rate(source);
        video.sample_every(Some(millis(300)));
        let first = wait_for(&mut video, millis(50));
        assert_eq!(number(&first), 0);
        for step in 1..=10u32 {
            let time = millis(50) + millis(300) * step;
            let shown = wait_for(&mut video, time);
            assert_eq!(u32::from(number(&shown)), 3 * step, "the picture due at {time:?}");
        }
        let log = log.lock().expect("the log");
        assert!(log.reads >= 31, "every picture to the last shown decoded: {}", log.reads);
        // The eleven shown, and those read before the beat was placed or
        // ahead of the last: never most of what was read.
        assert!(
            log.made <= 11 + 2 * AHEAD + 2 && 2 * log.made < log.reads,
            "only those shown made: {} of {}",
            log.made,
            log.reads
        );
        assert!(log.seeks.is_empty(), "and nothing sought");
    }

    fn scripted(count: usize, key: usize) -> (Scripted, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        let source = Scripted {
            count,
            key,
            offset: Duration::ZERO,
            at: 0,
            log: Arc::clone(&log),
            broken: None,
            gate: None,
            refused: 0,
        };
        (source, log)
    }

    fn stream(source: Scripted) -> Stream {
        let duration = source.offset + STEP * source.count as u32;
        Stream::open(move || {
            Ok(Opened { size: (2, 2), duration, interval: None, source: Box::new(source) })
        })
        .expect("it opens")
    }

    fn millis(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Which picture a frame is.
    fn number(frame: &Frame) -> u8 {
        frame.rgba[0]
    }

    #[test]
    fn a_picture_is_shown_from_its_own_time_until_the_next_ones() {
        let mut video = stream(scripted(5, 1).0);
        assert_eq!(number(&video.frame_at(Duration::ZERO).expect("the first")), 0);
        assert!(video.frame_at(millis(50)).is_none(), "still the first");
        assert!(video.frame_at(millis(99)).is_none(), "still the first");
        assert_eq!(number(&video.frame_at(millis(100)).expect("the second")), 1);
        // Several at once: only the one that should be showing comes out.
        assert_eq!(number(&video.frame_at(millis(350)).expect("the fourth")), 3);
    }

    #[test]
    fn asking_again_after_invalidating_gives_the_pixels_without_a_decode() {
        let (source, log) = scripted(5, 1);
        let mut video = stream(source);
        let first = video.frame_at(Duration::ZERO).expect("the first");
        // The two it holds, and the reads ahead of them.
        settle(&log, 2 + AHEAD);
        video.invalidate();
        let again = video.frame_at(Duration::ZERO).expect("the first, again");
        assert_eq!(first.rgba, again.rgba);
        settle(&log, 2 + AHEAD);
        assert_eq!(log.lock().expect("the log").reads, 2 + AHEAD, "nothing was decoded twice");
        assert!(log.lock().expect("the log").seeks.is_empty(), "and nothing was sought");
    }

    #[test]
    fn time_is_measured_from_the_first_picture() {
        // An encoder often stamps the first picture a frame in. To anybody
        // watching, the film still starts when its first picture does: the
        // second picture is due a step after the start, not a step and a bit,
        // and nothing is sought to find that out.
        let (mut source, log) = scripted(40, 1);
        source.offset = millis(33);
        let mut video = stream(source);
        assert_eq!(number(&video.frame_at(Duration::ZERO).expect("the first")), 0);
        for _ in 0..10 {
            assert!(video.frame_at(millis(99)).is_none());
        }
        assert_eq!(number(&video.frame_at(millis(100)).expect("the second")), 1);
        assert!(log.lock().expect("the log").seeks.is_empty());

        // A seek is the one place the source's own clock is needed again.
        assert_eq!(number(&video.frame_at(millis(3000)).expect("the thirty-first")), 30);
        assert_eq!(log.lock().expect("the log").seeks, [millis(3033)]);
        assert_eq!(number(&video.frame_at(millis(500)).expect("the sixth")), 5);
        assert_eq!(log.lock().expect("the log").seeks, [millis(3033), millis(533)]);
    }

    #[test]
    fn a_time_past_the_end_holds_the_last_picture() {
        let mut video = stream(scripted(3, 1).0);
        assert_eq!(number(&video.frame_at(Duration::from_secs(1)).expect("the last")), 2);
        assert!(video.frame_at(Duration::from_secs(1)).is_none());
        assert!(video.frame_at(millis(1500)).is_none(), "and goes on holding it");
        assert!(video.failure().is_none(), "the end is not a fault");
    }

    #[test]
    fn going_back_lands_on_the_right_picture_and_not_on_the_key_frame() {
        // Key frames every four pictures. A rewind to picture 5 enters at 4;
        // what comes out must be 5.
        let (source, log) = scripted(12, 4);
        let mut video = stream(source);
        assert_eq!(number(&video.frame_at(millis(900)).expect("the tenth")), 9);
        assert_eq!(number(&video.frame_at(millis(520)).expect("the sixth")), 5);
        assert_eq!(log.lock().expect("the log").seeks, [millis(520)]);
        // And on from there, in order.
        assert_eq!(number(&video.frame_at(millis(600)).expect("the seventh")), 6);
    }

    #[test]
    fn a_loop_coming_round_starts_again() {
        let mut video = stream(scripted(3, 1).0);
        assert_eq!(number(&video.frame_at(millis(250)).expect("the last")), 2);
        // What `Player` does at the end of a looping video.
        video.invalidate();
        assert_eq!(number(&video.frame_at(millis(20)).expect("the first again")), 0);
    }

    #[test]
    fn a_long_way_forward_is_sought_and_a_short_way_is_read() {
        let (source, log) = scripted(100, 10);
        let mut video = stream(source);
        video.frame_at(Duration::ZERO).expect("the first");
        // A second on: read up to.
        assert_eq!(number(&video.frame_at(Duration::from_secs(1)).expect("the eleventh")), 10);
        assert!(log.lock().expect("the log").seeks.is_empty());
        // Six seconds on: sought, and not sixty decodes.
        let before = log.lock().expect("the log").reads;
        assert_eq!(number(&video.frame_at(millis(7050)).expect("the seventy-first")), 70);
        assert_eq!(log.lock().expect("the log").seeks, [millis(7050)]);
        assert!(log.lock().expect("the log").reads - before < 10);
    }

    #[test]
    fn the_picture_is_the_same_however_it_was_reached() {
        // §59: what comes out is a function of the time and the file. Read up
        // to, sought forward, and come back to — one answer.
        let at = millis(4370);
        let mut walked = stream(scripted(100, 7).0);
        let mut last = None;
        for step in 0..=437 {
            if let Some(frame) = walked.frame_at(millis(step * 10)) {
                last = Some(number(&frame));
            }
        }
        let mut jumped = stream(scripted(100, 7).0);
        jumped.frame_at(Duration::ZERO).expect("the first");
        let jumped = number(&jumped.frame_at(at).expect("a picture"));
        let mut returned = stream(scripted(100, 7).0);
        returned.frame_at(millis(9000)).expect("a late picture");
        let returned = number(&returned.frame_at(at).expect("a picture"));
        assert_eq!((last, jumped, returned), (Some(43), 43, 43));
    }

    #[test]
    fn a_picture_that_will_not_decode_is_reported_and_the_last_one_held() {
        let (mut source, log) = scripted(6, 1);
        source.broken = Some(2);
        let mut video = stream(source);
        assert_eq!(number(&video.frame_at(millis(100)).expect("the second")), 1);
        assert!(video.frame_at(millis(300)).is_none(), "nothing new to show");
        assert!(matches!(video.failure(), Some(Error::Undecodable(_))), "and it says why");
        // Not read again sixty times a second for as long as the slide is up.
        // The reads already asked for are made -- the three answered and the
        // ones behind the broken picture -- and nothing after them.
        settle(&log, 2 + AHEAD);
        for _ in 0..20 {
            assert!(video.frame_at(millis(400)).is_none());
        }
        settle(&log, 2 + AHEAD);
        assert_eq!(log.lock().expect("the log").reads, 2 + AHEAD);
    }

    #[test]
    fn a_stream_whose_seek_failed_comes_back_when_it_is_asked_again() {
        // One refused seek used to be the end of the film for the rest of the
        // talk: nothing showing, nothing coming, and the only way back to
        // reading was a test on the picture showing.
        let (mut source, log) = scripted(12, 1);
        source.refused = 1;
        let mut video = stream(source);
        assert_eq!(number(&video.frame_at(millis(900)).expect("the tenth")), 9);
        assert!(video.frame_at(Duration::ZERO).is_none(), "the rewind's seek is refused");
        assert!(matches!(video.failure(), Some(Error::Undecodable(_))), "and it says so");

        // Left alone, it stays stopped: a broken source is not asked sixty
        // times a second.
        let seeks = log.lock().expect("the log").seeks.len();
        for _ in 0..20 {
            assert!(video.frame_at(Duration::ZERO).is_none());
        }
        assert_eq!(log.lock().expect("the log").seeks.len(), seeks);

        // What `Player` does for a rewind, a seek, and a loop coming round.
        video.invalidate();
        assert_eq!(number(&video.frame_at(Duration::ZERO).expect("the first again")), 0);
        assert_eq!(number(&video.frame_at(millis(100)).expect("and on from there")), 1);
    }

    #[test]
    fn a_film_that_reached_its_end_is_not_sought_for_being_asked_again() {
        // The other side of the same flag: holding the last picture is where a
        // finished film belongs, and asking for its pixels again -- which is
        // all `invalidate` is, most of the time -- must not go and fetch it.
        let (source, log) = scripted(3, 1);
        let mut video = stream(source);
        assert_eq!(number(&video.frame_at(Duration::from_secs(1)).expect("the last")), 2);
        video.invalidate();
        assert_eq!(number(&video.frame_at(Duration::from_secs(1)).expect("the last, again")), 2);
        assert!(log.lock().expect("the log").seeks.is_empty());
    }

    #[test]
    fn a_source_that_will_not_open_is_the_error_it_gave() {
        let opened = Stream::open(|| Err(Error::Unsupported("clip.mp4: no decoder".into())));
        assert!(matches!(opened, Err(Error::Unsupported(why)) if why.contains("no decoder")));
    }

    #[test]
    fn holding_when_behind_shows_the_last_picture_and_then_catches_up() {
        // The source reads only when the test lets it, so "the decoder is
        // late" is arranged rather than hoped for.
        let (mut source, _log) = scripted(3, 1);
        let (open, gate) = channel::<()>();
        source.gate = Some(gate);
        let mut video = stream(source).hold_when_behind();

        // Nothing has been decoded at all: there is nothing to show, and the
        // call comes back anyway.
        assert!(video.frame_at(Duration::ZERO).is_none());
        open.send(()).expect("the first read");
        let first = wait_for(&mut video, Duration::ZERO);
        assert_eq!(number(&first), 0);

        // Time moves on to the second picture, which is not decoded: the
        // first is held, and nothing waits.
        assert!(video.frame_at(millis(150)).is_none());
        open.send(()).expect("the second read");
        open.send(()).expect("the third read");
        assert_eq!(number(&wait_for(&mut video, millis(150))), 1);
    }

    #[test]
    fn a_held_film_says_which_picture_is_showing_and_a_pause_stops_there() {
        // The decoder is gated, so the clock runs ahead of the pictures: the
        // first is held while the clock is at 350 ms, and that picture -- not
        // the clock -- is what `showing` reports and where a pause stops.
        let (mut source, _log) = scripted(10, 1);
        let (open, gate) = channel::<()>();
        source.gate = Some(gate);
        let video = stream(source).hold_when_behind();
        let mut player = crate::Player::new(Box::new(video), crate::Playback::AUTOPLAY);
        open.send(()).expect("the first read");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while player.advance(Duration::ZERO).is_none() {
            assert!(std::time::Instant::now() < deadline, "the first picture never came");
            std::thread::yield_now();
        }
        assert!(player.advance(millis(350)).is_none(), "the next picture is not decoded");
        assert_eq!(player.at(), millis(350));
        player.pause();
        assert_eq!(player.at(), Duration::ZERO, "the pause stops at the picture on screen");
        drop(open);
    }

    #[test]
    fn a_frame_takes_every_picture_that_is_due_and_not_only_the_next_one() {
        // A film at four times its speed on a 60 Hz display has two or three
        // pictures fall due between one frame and the next. With one read in
        // flight a frame could take only the picture that had arrived since
        // the last one, so under `hold_when_behind` a film never ran faster
        // than the display drew: it fell behind the clock until it was sought,
        // and a clock drawn in it crawled and then jumped.
        let (source, log) = scripted(40, 1);
        let mut video = stream(source).hold_when_behind();
        assert_eq!(number(&wait_for(&mut video, Duration::ZERO)), 0);
        for frame in 1..=8u8 {
            let due = 3 * frame;
            // The decoder has had the time between frames: every picture up
            // to the one due has been read.
            settle(&log, usize::from(due) + 1);
            let shown = video.frame_at(STEP * u32::from(due)).expect("a picture is due");
            assert_eq!(number(&shown), due, "frame {frame}");
        }
        assert!(log.lock().expect("the log").seeks.is_empty(), "and nothing was sought");
    }

    /// Waits until the source has made `count` reads, and a moment more for
    /// the last of them to be handed over. Reads run ahead of what is shown on
    /// a thread of their own, so a count taken straight after a call may still
    /// be rising.
    fn settle(log: &Mutex<Log>, count: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while log.lock().expect("the log").reads < count {
            assert!(std::time::Instant::now() < deadline, "the source never made {count} reads");
            std::thread::yield_now();
        }
        std::thread::sleep(millis(20));
    }

    /// Asks until a picture comes, or fails rather than hang.
    fn wait_for(video: &mut Stream, time: Duration) -> Frame {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Some(frame) = video.frame_at(time) {
                return frame;
            }
            std::thread::yield_now();
        }
        panic!("the picture never arrived");
    }
}
