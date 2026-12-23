//! Taking orders from a watcher, on standard input (§58).
//!
//! # What this is for
//!
//! A deck is a Rust program, so reloading one after an edit means running a
//! *new* program. The window belongs to a process, and the process is what has
//! to be replaced — so for a long time the loop was: notice the rebuild, close
//! the window, start again, reopen where it was.
//!
//! That works and it reads badly. The window vanishes, the desktop appears
//! behind it for the second the new process takes to compile fonts and lay out
//! a slide, and then a window arrives in the same place. Nothing is lost and
//! the eye is thrown every time, which for somebody adjusting a figure by
//! saving a file is the whole experience.
//!
//! Reverse it and the flash goes away. Build the replacement *behind* the
//! window that is already up, hidden until it has a finished frame in it, and
//! only then take the old one down. What that needs, and the reason this module
//! exists, is a way to ask a running deck two questions:
//!
//! - **`where?`** — where are you? Answered with the same `resume:` line the
//!   deck prints when it closes, so the replacement can open exactly there.
//!   Asked while the deck is still on screen, which is the point: the answer is
//!   current rather than a second old.
//! - **`quit`** — you have been replaced; go. Cleanly, so external programs
//!   (§23) are shut down rather than orphaned, which is what killing the
//!   process would do.
//!
//! # Why standard input
//!
//! It is already there. The watcher spawns the deck and can hold its input the
//! same way it already holds its output, so this needs no socket, no pipe name,
//! no port, and nothing about it can fail to connect. A deck that is not being
//! watched has a stdin nobody writes to, and this is not created at all.
//!
//! The protocol is one word per line in each direction, which is the same
//! decision as the `resume:` line itself: something a person can read in a
//! terminal and type by hand when they want to know what a deck thinks its
//! state is.
//!
//! # Why a thread
//!
//! Reading a line blocks, and a presentation cannot block: it has a frame to
//! draw in sixteen milliseconds whether or not anybody has typed anything. So a
//! thread does the blocking and the frame loop asks a channel, which never
//! waits. The thread ends when standard input does — which is what happens when
//! the watcher goes away, and is the one thing that must not leave a deck stuck
//! waiting to be told something.

use std::sync::mpsc::Receiver;

/// Something a watcher can ask a running deck to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    /// Say where you are, as a `resume:` line.
    Where,
    /// Close the window and end, cleanly.
    Quit,
}

impl Order {
    /// Reads one line of the protocol.
    ///
    /// `None` for anything else, which is deliberate rather than an error: a
    /// deck's standard input is a place a person may well type something, and a
    /// presentation that ended because somebody pressed return in the wrong
    /// terminal would be a poor way to find that out.
    pub fn parse(line: &str) -> Option<Self> {
        match line.trim() {
            "where?" => Some(Self::Where),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }
}

/// Orders arriving from a watcher, if there is one.
pub struct Orders {
    /// Filled by a thread doing the blocking read.
    ///
    /// Disconnects when standard input ends, which the frame loop treats as
    /// "nothing more will be asked" rather than as a reason to stop.
    incoming: Receiver<Order>,
}

impl Orders {
    /// Starts listening on standard input.
    ///
    /// The thread is deliberately never joined. It is parked in a read on a
    /// handle the process is about to close anyway, and waiting for it on the
    /// way out would mean a deck that could not exit until somebody typed
    /// something.
    pub fn on_stdin() -> Self {
        let (sender, incoming) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead as _;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Some(order) = Order::parse(&line)
                    && sender.send(order).is_err()
                {
                    // The presentation has ended and nobody is listening.
                    break;
                }
            }
        });
        Self { incoming }
    }

    /// The next order, if one has arrived. Never waits.
    ///
    /// A watcher that has gone away reads the same as one with nothing to say,
    /// deliberately: a presentation whose window stopped responding because the
    /// process supervising it had exited would be the worst failure this could
    /// have.
    pub fn take(&self) -> Option<Order> {
        self.incoming.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_words_are_read_and_nothing_else_is() {
        assert_eq!(Order::parse("where?"), Some(Order::Where));
        assert_eq!(Order::parse("quit"), Some(Order::Quit));
        // Written by a program, so trailing whitespace and line endings are
        // whatever the other side's writer produced.
        assert_eq!(Order::parse("quit\r\n"), Some(Order::Quit));
        assert_eq!(Order::parse("  where?  "), Some(Order::Where));
    }

    /// Anything unrecognised is ignored rather than refused.
    ///
    /// A deck's standard input is a terminal somebody may type into. A
    /// presentation that closed because of a stray keystroke, or that printed a
    /// complaint over the top of a slide, would be a worse answer than silence.
    #[test]
    fn anything_else_is_not_an_order() {
        for line in ["", "\n", "q", "QUIT", "quit now", "where", "resume: --at 1.1", "?"] {
            assert_eq!(Order::parse(line), None, "{line:?} should not be an order");
        }
    }

    /// A watcher that goes away leaves the deck running, not stuck.
    ///
    /// The failure this guards against is a deck whose window will not respond
    /// because its frame loop is waiting to be told something by a process that
    /// has exited.
    #[test]
    fn no_orders_is_not_a_wait() {
        let (sender, incoming) = std::sync::mpsc::channel();
        let orders = Orders { incoming };
        assert_eq!(orders.take(), None, "an empty channel answers immediately");
        drop(sender);
        assert_eq!(orders.take(), None, "and so does a closed one");
    }

    #[test]
    fn orders_arrive_in_the_order_they_were_given() {
        let (sender, incoming) = std::sync::mpsc::channel();
        let orders = Orders { incoming };
        sender.send(Order::Where).expect("send");
        sender.send(Order::Quit).expect("send");
        assert_eq!(orders.take(), Some(Order::Where));
        assert_eq!(orders.take(), Some(Order::Quit));
        assert_eq!(orders.take(), None);
    }
}
