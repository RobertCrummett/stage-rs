//! Turning a program's large pictures into textures off the thread that draws.
//!
//! A picture from an external program (§23) arrives as straight RGBA and is
//! drawn from premultiplied levels, each half the one above. Making them costs
//! 4 ms at 512 pixels square, 100 at 4096 and a second at 4095, whose halves
//! are not whole. On the thread that draws, that is a talk standing still every
//! time a solver sends its model.
//!
//! So a large one is made here, on one worker, and put on the slide by a later
//! frame; until then the slide shows the picture before it. A small one is not
//! worth the frame it would arrive late by, and is made where it always was.
//!
//! # Only the newest, and never backwards
//!
//! One picture per figure waits. A newer one takes its place there, so a solver
//! faster than this thread costs one conversion at a time rather than a queue
//! that grows for the length of a talk -- and because the one *being* made is
//! finished and shown, it also never starves the slide. A picture put in
//! directly while an older one is still being made cancels it
//! ([`Pictures::forget`]): what lands must be newer than what is there.

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};

use stage_core::ResourceId;
use stage_render::Texture;

/// The most pixels a picture may have and still be made on the spot.
const SMALL: usize = 256 * 256;

/// Whether a picture is worth another thread's time, and is one at all.
///
/// One whose bytes do not match its size goes the direct way, which is the way
/// that says so.
pub(crate) fn is_large(width: u32, height: u32, rgba: &[u8]) -> bool {
    let pixels = (width as usize).saturating_mul(height as usize);
    pixels > SMALL && pixels.checked_mul(4) == Some(rgba.len())
}

/// A picture as a program sent it.
struct Raw {
    id: ResourceId,
    /// Which picture for this figure it is; see [`Shared::newest`].
    turn: u64,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    max_dimension: u32,
}

/// A picture ready to be drawn, or `None` if making it failed.
pub(crate) struct Made {
    pub id: ResourceId,
    pub texture: Option<Texture>,
}

#[derive(Default)]
struct Shared {
    waiting: VecDeque<Raw>,
    made: Vec<(u64, Made)>,
    /// The number of the last picture shown or asked for, by figure. A made
    /// one is let through only if nothing has been put in directly since.
    floor: HashMap<ResourceId, u64>,
    turns: u64,
    /// The worker has one in hand.
    busy: bool,
    closed: bool,
}

#[derive(Default)]
struct Bench {
    shared: Mutex<Shared>,
    /// Told of everything: work arriving, work finishing, and the end.
    changed: Condvar,
}

impl Bench {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The pictures being made, and the thread making them.
#[derive(Default)]
pub(crate) struct Pictures {
    bench: Arc<Bench>,
    /// Started by the first large picture: most decks never have one.
    started: bool,
}

impl Pictures {
    /// Asks for a picture to be made. Never blocks.
    ///
    /// Hands the pixels back if there is no thread to make it on, for the
    /// caller to do it the slow way.
    pub(crate) fn make(
        &mut self,
        id: ResourceId,
        (width, height): (u32, u32),
        rgba: Vec<u8>,
        max_dimension: u32,
    ) -> Result<(), Vec<u8>> {
        if !self.started {
            let bench = Arc::clone(&self.bench);
            let spawned = std::thread::Builder::new()
                .name("stage-pictures".into())
                .spawn(move || work(&bench));
            if spawned.is_err() {
                return Err(rgba);
            }
            self.started = true;
        }
        let mut shared = self.bench.lock();
        shared.turns += 1;
        let raw = Raw { id, turn: shared.turns, width, height, rgba, max_dimension };
        // In the older one's place in the queue rather than at the back, or two
        // figures fed quickly could keep a third waiting for ever.
        let replaced = match shared.waiting.iter_mut().find(|waiting| waiting.id == id) {
            Some(waiting) => Some(std::mem::replace(waiting, raw)),
            None => {
                shared.waiting.push_back(raw);
                None
            }
        };
        drop(shared);
        self.bench.changed.notify_all();
        // Freed with the lock let go.
        drop(replaced);
        Ok(())
    }

    /// Drops whatever is on its way for a figure: something newer is there.
    pub(crate) fn forget(&mut self, id: ResourceId) {
        if !self.started {
            return;
        }
        let mut shared = self.bench.lock();
        shared.turns += 1;
        let now = shared.turns;
        shared.floor.insert(id, now);
        shared.waiting.retain(|waiting| waiting.id != id);
    }

    /// What has been made since this was last asked. Never blocks on the work.
    pub(crate) fn take(&mut self) -> Vec<Made> {
        if !self.started {
            return Vec::new();
        }
        let mut shared = self.bench.lock();
        let made = std::mem::take(&mut shared.made);
        made.into_iter()
            .filter(|(turn, made)| shared.floor.get(&made.id).is_none_or(|floor| turn > floor))
            .map(|(_, made)| made)
            .collect()
    }

    /// Waits until everything asked for has been made, and takes it.
    pub(crate) fn wait(&mut self) -> Vec<Made> {
        if self.started {
            let mut shared = self.bench.lock();
            while shared.busy || !shared.waiting.is_empty() {
                shared = self.bench.changed.wait(shared).unwrap_or_else(|e| e.into_inner());
            }
        }
        self.take()
    }
}

impl Drop for Pictures {
    /// Tells the worker to stop, and does not wait for it: a deck being closed
    /// has no use for the second a large picture may still take.
    fn drop(&mut self) {
        let mut shared = self.bench.lock();
        shared.closed = true;
        shared.waiting.clear();
        drop(shared);
        self.bench.changed.notify_all();
    }
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pictures").field("started", &self.started).finish_non_exhaustive()
    }
}

fn work(bench: &Bench) {
    loop {
        let raw = {
            let mut shared = bench.lock();
            loop {
                if shared.closed {
                    return;
                }
                if let Some(raw) = shared.waiting.pop_front() {
                    shared.busy = true;
                    break raw;
                }
                shared = bench.changed.wait(shared).unwrap_or_else(|e| e.into_inner());
            }
        };
        let (id, turn) = (raw.id, raw.turn);
        // Caught, so that a fault in here is a picture that did not arrive,
        // which is said, and not every later one as well, which would not be.
        // Every level now, rather than when first drawn as a film's are: the
        // first draw is on the thread this is keeping clear.
        let texture = catch_unwind(AssertUnwindSafe(move || {
            Texture::from_rgba8_capped(raw.width, raw.height, &raw.rgba, raw.max_dimension)
        }))
        .unwrap_or(None);
        let mut shared = bench.lock();
        // One finished and not yet collected is older than this one.
        let older: Vec<_> = {
            let (older, kept) =
                std::mem::take(&mut shared.made).into_iter().partition(|(_, made)| made.id == id);
            shared.made = kept;
            older
        };
        shared.made.push((turn, Made { id, texture }));
        shared.busy = false;
        drop(shared);
        bench.changed.notify_all();
        drop(older);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(side: u32, level: u8) -> Vec<u8> {
        [level, level, level, 255].repeat((side * side) as usize)
    }

    fn id(n: u32) -> ResourceId {
        ResourceId::from_raw(std::num::NonZeroU32::new(n + 1).expect("not zero"))
    }

    fn shade(made: &Made) -> u8 {
        made.texture.as_ref().expect("made").base_rgba8().2[0]
    }

    #[test]
    fn what_is_made_is_what_would_have_been_made_on_the_spot() {
        let mut pictures = Pictures::default();
        let (side, pixels) = (301, [200u8, 100, 50, 128].repeat(301 * 301));
        pictures.make(id(0), (side, side), pixels.clone(), 4096).expect("a thread");
        let made = pictures.wait();
        assert_eq!(made.len(), 1);
        let made = made[0].texture.as_ref().expect("made");
        let direct = Texture::from_rgba8_deferred(side, side, &pixels, 4096).expect("a texture");
        assert_eq!(made.level_count(), direct.level_count());
        for level in 0..made.level_count() {
            assert_eq!(made.level_premultiplied(level), direct.level_premultiplied(level));
        }
    }

    #[test]
    fn only_the_newest_of_a_burst_is_left_and_every_figure_gets_its_own() {
        let mut pictures = Pictures::default();
        let (a, b) = (id(0), id(1));
        assert_ne!(a, b);
        for n in 0..20u8 {
            pictures.make(a, (300, 300), solid(300, n), 4096).expect("a thread");
            pictures.make(b, (300, 300), solid(300, 100 + n), 4096).expect("a thread");
        }
        let made = pictures.wait();
        assert_eq!(made.len(), 2, "one each");
        for made in &made {
            assert_eq!(shade(made), if made.id == a { 19 } else { 119 });
        }
    }

    #[test]
    fn a_picture_overtaken_by_a_direct_one_never_lands() {
        let mut pictures = Pictures::default();
        let a = id(0);
        // Waiting or in hand when it is overtaken: whichever the thread has
        // got to, and either way it must not come out.
        pictures.make(a, (600, 600), solid(600, 1), 4096).expect("a thread");
        pictures.forget(a);
        assert!(pictures.wait().is_empty());
        // Finished but not collected.
        pictures.make(a, (300, 300), solid(300, 2), 4096).expect("a thread");
        {
            let mut shared = pictures.bench.lock();
            while shared.busy || !shared.waiting.is_empty() {
                shared = pictures.bench.changed.wait(shared).expect("a lock");
            }
        }
        pictures.forget(a);
        assert!(pictures.take().is_empty());
        // And one sent afterwards does.
        pictures.make(a, (300, 300), solid(300, 3), 4096).expect("a thread");
        assert_eq!(shade(&pictures.wait()[0]), 3);
    }

    #[test]
    fn a_picture_that_is_not_the_size_it_says_is_not_taken() {
        assert!(is_large(300, 300, &solid(300, 0)));
        assert!(!is_large(300, 300, &[0; 4]));
        assert!(!is_large(256, 256, &solid(256, 0)));
        assert!(!is_large(u32::MAX, u32::MAX, &[]));
    }
}
