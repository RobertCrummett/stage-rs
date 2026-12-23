//! Noticing that the deck has been rebuilt while it is running (§58, §67).
//!
//! A deck is a Rust *program* (§15b), so a rebuild produces a new executable
//! and the running one goes on being the old one. Nothing about the window says
//! so: a deck that is out of date looks exactly like a deck that is current,
//! which is how somebody comes to spend a minute pressing keys and wondering
//! why an edit did nothing.
//!
//! This says so, once, and then leaves it alone. Closing and reopening is how
//! you get the new one.
//!
//! # Not under `stage watch`
//!
//! Under a watcher this is switched off, and the reason is that there would be
//! nothing to tell anybody. `watch` builds the replacement behind the window
//! that is up, hands over when it has a frame to show, and takes the old one
//! down itself (`crate::orders`) — so by the time a message about a rebuild
//! could be read, the rebuild is already on screen.
//!
//! What is left is the case this was written for and then stopped serving: a
//! deck run directly, from an editor or a shell, while somebody rebuilds it in
//! another window.
//!
//! # Why the modification time and not the contents
//!
//! Reading a five-megabyte executable once a second to hash it, to answer a
//! question that a timestamp answers, would be work done for its own sake. A
//! timestamp that goes *backwards* — a rebuild from a stale cache, a file
//! restored — is still a change and is still reported, which is why this
//! compares for inequality rather than for "newer".

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// Watches the running executable for a rebuild.
pub struct Rebuilt {
    /// The file to watch, and when it was last written.
    ///
    /// `None` when the executable cannot be found or has no modification time,
    /// which is not worth reporting: it means this is running somewhere that
    /// does not work the way a development machine does, and nothing here is
    /// load-bearing.
    watching: Option<(PathBuf, SystemTime)>,
    /// Time until the next look.
    until: f64,
    /// Whether the change has already been announced.
    ///
    /// Once, not every second: a rebuild is news the first time and nagging
    /// after that, and the presenter has already decided what to do about it.
    told: bool,
}

/// How often to look, in seconds.
///
/// A rebuild takes seconds, so looking more often than this buys nothing; a
/// `stat` is microseconds, so looking this often costs nothing either. The
/// number is chosen to be *invisible in both directions*.
const EVERY: f64 = 1.0;

impl Default for Rebuilt {
    fn default() -> Self {
        Self::new()
    }
}

impl Rebuilt {
    /// Starts watching whatever executable is running.
    pub fn new() -> Self {
        let watching =
            std::env::current_exe().ok().and_then(|path| modified(&path).map(|when| (path, when)));
        Self { watching, until: EVERY, told: false }
    }

    /// Advances the timer and reports the first time the file changes.
    ///
    /// Returns what to tell the presenter, once. Takes the elapsed time rather
    /// than reading a clock, like everything else the runtime advances (§59):
    /// a recording then behaves the same as a talk instead of noticing a
    /// rebuild in the middle of it.
    pub fn look(&mut self, elapsed: Duration) -> Option<String> {
        // Once said, this is finished with, and the timer is not touched again:
        // subtracting from it for the rest of a talk walks `until` off towards
        // negative infinity to answer a question nobody is asking any more.
        if self.told {
            return None;
        }
        self.until -= elapsed.as_secs_f64();
        if self.until > 0.0 {
            return None;
        }
        self.until = EVERY;

        let (path, known) = self.watching.as_mut()?;
        let now = modified(path)?;
        if now == *known {
            return None;
        }
        *known = now;
        self.told = true;
        Some("this deck has been rebuilt -- close and reopen to see it".to_string())
    }
}

/// When a file was last written, if it can be asked.
fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that has not changed says nothing, however long it is watched.
    #[test]
    fn an_unchanged_file_is_never_reported() {
        let mut watch = Rebuilt::new();
        for _ in 0..50 {
            assert_eq!(watch.look(Duration::from_millis(500)), None);
        }
    }

    /// It looks at most once a second, not once a frame.
    #[test]
    fn it_does_not_look_every_frame() {
        let mut watch = Rebuilt { watching: None, until: EVERY, told: false };
        // Sixty frames of sixteen milliseconds is under a second.
        for _ in 0..59 {
            assert!(watch.until > 0.0);
            let _ = watch.look(Duration::from_millis(16));
        }
        assert!(watch.until > 0.0, "under a second should not have reset the timer");
    }

    /// A changed timestamp is reported once and then not again.
    #[test]
    fn a_change_is_reported_once() {
        let path = std::env::temp_dir().join("stage-rebuilt-test");
        std::fs::write(&path, b"one").expect("a temporary file");
        let when = modified(&path).expect("a timestamp");
        let mut watch = Rebuilt { watching: Some((path.clone(), when)), until: 0.0, told: false };

        // Nothing has changed yet.
        assert_eq!(watch.look(Duration::from_secs(2)), None);

        // A different timestamp, without waiting for the filesystem clock:
        // what is under test is the comparison, not whether writing twice in a
        // millisecond changes the time.
        watch.watching = Some((path.clone(), when - Duration::from_secs(60)));
        watch.until = 0.0;
        let said = watch.look(Duration::from_secs(2)).expect("a rebuild should be reported");
        assert!(said.contains("rebuilt"), "{said}");

        // And not again: news once, nagging after that.
        watch.watching = Some((path.clone(), when - Duration::from_secs(120)));
        watch.until = 0.0;
        assert_eq!(watch.look(Duration::from_secs(2)), None);

        let _ = std::fs::remove_file(&path);
    }

    /// A timestamp that goes backwards is still a change.
    ///
    /// A rebuild from a stale cache or a restored file writes an older time,
    /// and the executable is a different one either way — which is why this
    /// compares for inequality rather than asking whether it is newer.
    #[test]
    fn an_older_timestamp_counts_as_a_change() {
        let path = std::env::temp_dir().join("stage-rebuilt-older");
        std::fs::write(&path, b"one").expect("a temporary file");
        let when = modified(&path).expect("a timestamp");
        let mut watch = Rebuilt {
            watching: Some((path.clone(), when + Duration::from_secs(600))),
            until: 0.0,
            told: false,
        };
        assert!(watch.look(Duration::from_secs(2)).is_some());
        let _ = std::fs::remove_file(&path);
    }

    /// Once it has spoken, the timer is left alone.
    ///
    /// It was still being decremented on every frame of the rest of the talk —
    /// an hour of subtracting from a number nothing would read again, walking
    /// off towards negative infinity.
    #[test]
    fn the_timer_stops_once_the_news_has_been_given() {
        let mut watch = Rebuilt { watching: None, until: EVERY, told: true };
        for _ in 0..1000 {
            assert_eq!(watch.look(Duration::from_millis(16)), None);
        }
        assert_eq!(watch.until, EVERY, "the timer was still running after the news");
    }

    /// Nothing to watch is not an error.
    #[test]
    fn a_missing_executable_says_nothing() {
        let mut watch = Rebuilt { watching: None, until: 0.0, told: false };
        assert_eq!(watch.look(Duration::from_secs(2)), None);
    }
}
