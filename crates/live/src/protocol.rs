//! The wire format an external program speaks.
//!
//! ADR-0010 fixes it: length-prefixed binary frames over the child's
//! stdin/stdout, addressed by the stable object names §17 gives scene objects.
//!
//! ```text
//! frame := u32_le body_len | u8 kind | u32_le name_len | name_utf8 | payload
//! ```
//!
//! `body_len` counts everything after itself, so a reader can skip a frame it
//! does not understand without understanding it — which is what keeps one bad
//! message from desynchronising the stream for the rest of the talk.
//!
//! # Why this and not JSON
//!
//! §23 requires the protocol be language-independent, and §24's point is
//! shipping *arrays*. JSON would turn a megapixel image into eight megabytes of
//! decimal digits and require this project to own a JSON parser to read it back.
//! Length-prefixed binary needs no escaping, no parser, and — this is the part
//! that matters for §23 — no library in the client: a Python script needs
//! `struct.pack` and `sys.stdout.buffer.write`, and MATLAB needs `fwrite`.
//!
//! # Nothing here does any I/O
//!
//! Encoding and decoding are pure functions over bytes. The process that reads
//! and writes them is [`crate::host`]'s business, and this module can be tested
//! without spawning anything (§29).

/// The protocol version, sent in [`Message::Hello`].
///
/// A client that does not recognise it should say so and exit rather than
/// guess: a misread array is worse than a missing one.
pub const VERSION: u32 = 1;

/// The largest frame that will be accepted, in bytes.
///
/// A hostile or merely broken child can put any 32-bit number in a length
/// prefix, and allocating what it asks for would end the talk. 64 MiB is past
/// any real payload — a 4K RGBA frame is 33 MiB — and far short of a problem.
pub const MAX_FRAME: usize = 64 << 20;

/// The largest string a child may send, in bytes of UTF-8.
///
/// [`MAX_FRAME`] is the bound for *pixels*, and pixels are cheap: they are
/// memcpy'd into a texture and nothing measures them. A string is not. Every
/// one of these becomes glyphs — a [`Value::Text`] is set in the region's font
/// on the frame loop's own thread (§24), and a [`Message::Log`] or
/// [`Message::Failed`] is shaped into the presenter's overlay — so 64 MiB of it
/// is not a large allocation but a shaping pass that would stop the talk for
/// minutes. 64 KiB is a thousand lines of status and nothing a slide could
/// show.
pub const MAX_TEXT: usize = 64 << 10;

/// The longest name of an object or a plane, in bytes of UTF-8.
///
/// A name is looked up and, when nothing answers to it, *quoted*: in a note, in
/// the terminal, on the overlay. Nothing an author would tag an object with is
/// near this.
pub const MAX_NAME: usize = 1 << 10;

/// What an update carries.
///
/// §52's list, with a curve and a point set sharing one representation because
/// they differ in how they are *drawn*, not in what arrives.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    /// A single number: a readout, a residual, an iteration count.
    Scalar(f64),
    /// A string: a label, a status line, a formatted result.
    Text(String),
    /// Points, in the object's own data coordinates.
    Series(Vec<[f64; 2]>),
    /// Pixels, 8-bit straight RGBA, row-major from the top.
    Image {
        /// Pixels across.
        width: u32,
        /// Pixels down.
        height: u32,
        /// `width * height * 4` bytes.
        rgba: Vec<u8>,
    },
}

impl Value {
    /// A short name for diagnostics.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Scalar(_) => "scalar",
            Self::Text(_) => "text",
            Self::Series(_) => "series",
            Self::Image { .. } => "image",
        }
    }
}

// There was a `Value::changes_layout` here, and it is gone rather than
// corrected. It answered §24's question — does this need layout, or only a
// redraw — and it answered it *wrong*: it said a `Series` did not, when
// `Compiled::set_live` in the runtime lowers a series again inside its region
// exactly as it sets text again. Nothing ever called it, so the mistake sat
// under a passing unit test for as long as it existed.
//
// The deeper reason it is not simply fixed is that the question is not the
// value's to answer. What an update costs depends on what the *deck* put in the
// region — a scalar goes into a text template, a series into a plot — and that
// is knowledge the runtime has and this crate deliberately does not (§29). So
// the decision lives where the knowledge is, in `set_live`, and the protocol
// delivers a name and a value.

/// One message in either direction.
#[derive(Clone, PartialEq, Debug)]
pub enum Message {
    /// New data for a named object. Child to runtime.
    Update {
        /// The object's name, as the deck tagged it (§17).
        target: String,
        /// What it becomes.
        value: Value,
    },
    /// Something the child wants said. Child to runtime.
    ///
    /// Separate from stderr, which stays a free-for-all: scientific code prints,
    /// and a `Log` is the channel for what the *presenter* should see.
    Log(String),
    /// Something went wrong in the child. Child to runtime.
    Failed(String),
    /// Sent once when the child starts: the protocol version and every object
    /// the deck has offered it.
    ///
    /// So a client can check it recognises the version, and can fail loudly on
    /// a name the deck no longer has rather than sending into nothing.
    Hello {
        /// [`VERSION`].
        version: u32,
        /// Names the child may update.
        targets: Vec<String>,
    },
    /// Wall-clock time since the child started, in seconds. Runtime to child.
    ///
    /// **Reserved, and sent by nothing.** The frame type byte is spoken for so
    /// that a later version can use it without being a protocol version, and
    /// [`encode`] and the decoder handle it so that the two ends agree about
    /// what it would mean — but no part of this runtime has ever sent one, and
    /// a client that waits for one waits for ever. It is listed here rather
    /// than deleted because the byte cannot be reused, and it is not sent
    /// because nothing has wanted it: a solver that runs free is the shape
    /// every live example takes, and one that wants to be driven has `Hello`
    /// to start on and `Shutdown` to stop on.
    Tick(f64),
    /// Stop. Runtime to child.
    Shutdown,
    /// Where the pointer is on a plane (§19b). Runtime to child, and only to a
    /// program that asked for it ([`crate::Program::follows_pointer`]).
    ///
    /// Sent when the answer changes -- the pointer moved, the camera moved under
    /// a still pointer, the slide changed -- and not otherwise, so a program can
    /// block on its input and wake only when there is something to do. `at` is in
    /// the plane's own units, from the topmost figure under the pointer that
    /// declared one, which is the same question the inspector answers. `None`
    /// means it is over no such figure any more, and `plane` is then empty.
    /// `held` is true while a drag that began on a figure whose plane the
    /// program claimed ([`crate::Program::grabs`]) is in progress: the hand is
    /// holding the picture, and the slide is not panned under it.
    ///
    /// Opt-in rather than a protocol version: a program that did not ask is
    /// never sent one, so every client written for version 1 is unaffected. The
    /// frame type byte is new and the ones before it are unchanged.
    Pointer {
        /// The plane's name, as the deck wrote it.
        plane: String,
        /// Where on it, or `None` when the pointer has left every figure on one.
        at: Option<[f64; 2]>,
        /// Whether a drag the program claimed is holding it.
        held: bool,
    },
    /// **Runtime → child.** Shift-wheel notches over a figure on a plane whose
    /// wheel the program claimed ([`crate::Program::wheels`]), where nothing on
    /// the slide wanted them (a blend under the pointer still takes them, §19c):
    /// for a setting a presenter turns by hand over a live picture -- the size
    /// of a window, a threshold. Positive away from the presenter, as the
    /// wheel's own. Opt-in, like [`Message::Pointer`].
    Wheel {
        /// The plane's name, as the deck wrote it.
        plane: String,
        /// Where the pointer is on it.
        at: [f64; 2],
        /// How many notches; a touchpad's are fractions.
        notches: f64,
    },
}

/// Frame type bytes. Stable: a change here is a protocol version.
mod kind {
    pub(super) const UPDATE_SCALAR: u8 = 1;
    pub(super) const UPDATE_TEXT: u8 = 2;
    pub(super) const UPDATE_SERIES: u8 = 3;
    pub(super) const UPDATE_IMAGE: u8 = 4;
    pub(super) const LOG: u8 = 5;
    pub(super) const FAILED: u8 = 6;
    pub(super) const HELLO: u8 = 7;
    pub(super) const TICK: u8 = 8;
    pub(super) const SHUTDOWN: u8 = 9;
    pub(super) const POINTER: u8 = 10;
    pub(super) const WHEEL: u8 = 11;
}

/// What can be wrong with a frame.
///
/// Every one names what was expected, because the reader of these is somebody
/// debugging a client in another language with no debugger attached to ours.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The length prefix asked for more than [`MAX_FRAME`].
    TooLarge(usize),
    /// The frame type byte is not one this version knows.
    UnknownKind(u8),
    /// An image header described more pixels than any frame could carry.
    ///
    /// Its own variant rather than a [`Self::Short`], because the size a
    /// `Short` would have to report cannot be computed: `width * height * 4`
    /// for a header claiming `u32::MAX` square overflows a `usize`, which
    /// panics in a build with overflow checks on and wraps to a small number
    /// without them — and a wrapped length would read the following bytes as
    /// pixels and the rest of the stream as nothing in particular.
    ImageTooLarge {
        /// The width the header claimed.
        width: u32,
        /// The height the header claimed.
        height: u32,
    },
    /// A string was longer than [`MAX_TEXT`].
    ///
    /// Its own variant rather than a [`Self::TooLarge`], because the frame was
    /// a perfectly legal size and it is the *string* that is refused — and
    /// because the two have different remedies. A frame past `MAX_FRAME` means
    /// a client has miscounted its bytes; a string past `MAX_TEXT` means a
    /// client is sending a log file down a channel meant for a status line.
    TextTooLong {
        /// How many bytes the string claimed.
        claimed: usize,
    },
    /// An object's name was longer than [`MAX_NAME`].
    NameTooLong {
        /// How many bytes the name claimed.
        claimed: usize,
    },
    /// A name or string was not valid UTF-8.
    NotText,
    /// The payload ended before the fields it promised.
    Short {
        /// What was being read.
        what: &'static str,
        /// How many bytes were needed.
        needed: usize,
        /// How many were there.
        had: usize,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(n) => write!(
                f,
                "a frame claimed {n} bytes, past the {MAX_FRAME}-byte limit; \
                 the length prefix is little-endian and counts the bytes after itself"
            ),
            Self::UnknownKind(k) => {
                write!(f, "frame type {k} is not one this protocol version knows")
            }
            Self::ImageTooLarge { width, height } => write!(
                f,
                "an image claimed {width}x{height} pixels, which is past the \
                 {MAX_FRAME}-byte frame limit at four bytes a pixel; width and \
                 height are little-endian and come before the pixels"
            ),
            Self::TextTooLong { claimed } => write!(
                f,
                "a string claimed {claimed} bytes, past the {MAX_TEXT}-byte limit; \
                 text is set in a font when it arrives, so this channel carries a \
                 status line rather than a log file"
            ),
            Self::NameTooLong { claimed } => write!(
                f,
                "a name claimed {claimed} bytes, past the {MAX_NAME}-byte limit; it is the \
                 name the deck tagged the object with"
            ),
            Self::NotText => write!(f, "a name or string was not valid UTF-8"),
            Self::Short { what, needed, had } => {
                write!(f, "reading {what}: needed {needed} bytes, the frame had {had}")
            }
        }
    }
}

impl std::error::Error for Error {}

// --- writing -----------------------------------------------------------------

/// Serialises a message as one frame.
pub fn encode(message: &Message) -> Vec<u8> {
    let mut body = Vec::new();
    match message {
        Message::Update { target, value } => {
            match value {
                Value::Scalar(_) => body.push(kind::UPDATE_SCALAR),
                Value::Text(_) => body.push(kind::UPDATE_TEXT),
                Value::Series(_) => body.push(kind::UPDATE_SERIES),
                Value::Image { .. } => body.push(kind::UPDATE_IMAGE),
            }
            put_str(&mut body, target);
            match value {
                Value::Scalar(x) => body.extend_from_slice(&x.to_le_bytes()),
                Value::Text(text) => put_str(&mut body, text),
                Value::Series(points) => {
                    put_u32(&mut body, points.len() as u32);
                    for [x, y] in points {
                        body.extend_from_slice(&x.to_le_bytes());
                        body.extend_from_slice(&y.to_le_bytes());
                    }
                }
                Value::Image { width, height, rgba } => {
                    put_u32(&mut body, *width);
                    put_u32(&mut body, *height);
                    body.extend_from_slice(rgba);
                }
            }
        }
        Message::Log(text) => {
            body.push(kind::LOG);
            put_str(&mut body, "");
            put_str(&mut body, text);
        }
        Message::Failed(text) => {
            body.push(kind::FAILED);
            put_str(&mut body, "");
            put_str(&mut body, text);
        }
        Message::Hello { version, targets } => {
            body.push(kind::HELLO);
            put_str(&mut body, "");
            put_u32(&mut body, *version);
            put_u32(&mut body, targets.len() as u32);
            for target in targets {
                put_str(&mut body, target);
            }
        }
        Message::Tick(seconds) => {
            body.push(kind::TICK);
            put_str(&mut body, "");
            body.extend_from_slice(&seconds.to_le_bytes());
        }
        Message::Shutdown => {
            body.push(kind::SHUTDOWN);
            put_str(&mut body, "");
        }
        Message::Pointer { plane, at, held } => {
            body.push(kind::POINTER);
            put_str(&mut body, plane);
            body.push(u8::from(at.is_some()) | (u8::from(*held) << 1));
            let [x, y] = at.unwrap_or([0.0, 0.0]);
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
        Message::Wheel { plane, at, notches } => {
            body.push(kind::WHEEL);
            put_str(&mut body, plane);
            for v in [at[0], at[1], *notches] {
                body.extend_from_slice(&v.to_le_bytes());
            }
        }
    }

    let mut out = Vec::with_capacity(body.len() + 4);
    put_u32(&mut out, body.len() as u32);
    out.extend_from_slice(&body);
    out
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    put_u32(out, text.len() as u32);
    out.extend_from_slice(text.as_bytes());
}

// --- reading -----------------------------------------------------------------

/// Reassembles frames from a byte stream that arrives in arbitrary pieces.
///
/// A pipe hands over whatever happened to be buffered, which is never the same
/// as a message boundary. Feeding bytes in and pulling messages out separates
/// those two rhythms, and lets the whole thing be tested a byte at a time.
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    /// How far into the buffer has been consumed.
    at: usize,
    /// How much of a refused frame's body has yet to arrive, and be dropped.
    skipping: usize,
}

impl Decoder {
    /// A decoder with nothing buffered.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds bytes as they arrive.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.compact();
        self.buffer.extend_from_slice(bytes);
    }

    /// Adds bytes the caller no longer wants, moving them rather than copying.
    ///
    /// The ordinary case on the reading path: a pipe hands over a chunk, the
    /// chunk contains a whole number of frames, and everything buffered has
    /// already been consumed — so there is nothing to append to and the chunk
    /// can simply *become* the buffer. That removes one copy of every byte a
    /// child sends, which for a megapixel image is four megabytes of memmove
    /// per update. Where the buffer still holds half a frame this falls back to
    /// [`Self::feed`], because a partial frame at the front has to stay in
    /// front of what follows it.
    pub fn take(&mut self, bytes: Vec<u8>) {
        if self.at == self.buffer.len() {
            self.buffer = bytes;
            self.at = 0;
        } else {
            self.feed(&bytes);
        }
    }

    /// Drops what has been consumed, when that is worth doing.
    ///
    /// Compacting here rather than draining on every read: a stream of small
    /// frames would otherwise memmove the tail once per message.
    fn compact(&mut self) {
        if self.at > 0 && self.at == self.buffer.len() {
            self.buffer.clear();
            self.at = 0;
        } else if self.at > 4096 {
            self.buffer.drain(..self.at);
            self.at = 0;
        }
    }

    /// How many bytes are buffered but not yet a whole frame.
    pub fn pending(&self) -> usize {
        self.buffer.len() - self.at
    }

    /// The next complete message, if one has arrived.
    ///
    /// A frame that cannot be understood yields an error and is **skipped
    /// whole**, because its length was readable even when its contents were
    /// not. That is the property that stops one bad message from desynchronising
    /// the stream for the rest of the talk.
    ///
    /// A frame past [`MAX_FRAME`] is skipped the same way, by its length, as
    /// its body arrives: one error, nothing kept, and the frame after it is
    /// read. Dropping only what had arrived so far left the rest of the body to
    /// be read as frames, which was millions of errors from one large image.
    pub fn next_message(&mut self) -> Option<Result<Message, Error>> {
        let skipped = self.skipping.min(self.pending());
        self.at += skipped;
        self.skipping -= skipped;
        if self.skipping > 0 {
            return None;
        }
        let available = &self.buffer[self.at..];
        if available.len() < 4 {
            return None;
        }
        let len =
            u32::from_le_bytes([available[0], available[1], available[2], available[3]]) as usize;
        if len > MAX_FRAME {
            // Believed about where the next frame starts, though not about how
            // much to hold. If it is not a length at all -- a stray `print` on
            // the protocol's own channel -- the stream was lost either way, and
            // going quiet after one note beats reading noise for the whole talk.
            self.at += 4;
            self.skipping = len;
            return Some(Err(Error::TooLarge(len)));
        }
        if available.len() < 4 + len {
            return None;
        }
        // Decoded in place. This used to copy the body out of the buffer first
        // — a second full copy of every payload, so eight megabytes of memmove
        // for a megapixel image that had already been copied twice getting
        // here. Nothing borrowed from the buffer outlives the call, because
        // `decode_body` returns an owned `Message`, so the cursor can be
        // advanced immediately afterwards.
        let start = self.at + 4;
        let message = decode_body(&self.buffer[start..start + len]);
        self.at = start + len;
        Some(message)
    }
}

/// Parses a frame body: the type byte, the name, and the payload.
fn decode_body(body: &[u8]) -> Result<Message, Error> {
    let mut reader = Reader { bytes: body, at: 0 };
    let kind = reader.u8("the frame type")?;
    let target = reader.string("the object name")?;

    match kind {
        kind::UPDATE_SCALAR => {
            Ok(Message::Update { target, value: Value::Scalar(reader.f64("a scalar")?) })
        }
        kind::UPDATE_TEXT => {
            let text = reader.bounded_string("the text")?;
            Ok(Message::Update { target, value: Value::Text(text) })
        }
        kind::UPDATE_SERIES => {
            let count = reader.u32("the point count")? as usize;
            // Reserved against what is actually left rather than against what
            // was claimed. A count is four bytes a child chooses, and a short
            // frame saying `u32::MAX` asked for sixty-four gigabytes before a
            // single point had been read. A point is sixteen bytes, so the
            // bytes remaining are an upper bound on how many there can be —
            // and the loop below still fails with a `Short` naming what was
            // missing, which is the diagnosis rather than a silent truncation.
            let room = reader.remaining() / 16;
            let mut points = Vec::with_capacity(count.min(room));
            for _ in 0..count {
                let x = reader.f64("a point")?;
                let y = reader.f64("a point")?;
                points.push([x, y]);
            }
            Ok(Message::Update { target, value: Value::Series(points) })
        }
        kind::UPDATE_IMAGE => {
            let width = reader.u32("the image width")?;
            let height = reader.u32("the image height")?;
            // Checked, and checked against the frame limit before anything is
            // sized from it. A child can put any two 32-bit numbers here, and
            // multiplying them out first is arithmetic on hostile input: with
            // overflow checks on it panics and takes the talk with it, and
            // without them it wraps to a small number that would be read as a
            // plausible image and desynchronise nothing visibly.
            let needed = (width as usize)
                .checked_mul(height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .filter(|needed| *needed <= MAX_FRAME)
                .ok_or(Error::ImageTooLarge { width, height })?;
            let rgba = reader.bytes(needed, "the image pixels")?.to_vec();
            Ok(Message::Update { target, value: Value::Image { width, height, rgba } })
        }
        kind::LOG => Ok(Message::Log(reader.bounded_string("the message")?)),
        kind::FAILED => Ok(Message::Failed(reader.bounded_string("the message")?)),
        kind::HELLO => {
            let version = reader.u32("the protocol version")?;
            let count = reader.u32("the target count")? as usize;
            // As for a series: bounded by the bytes there are rather than by
            // the number claimed. A name is at least its own four-byte length
            // prefix, so that is the divisor.
            let room = reader.remaining() / 4;
            let mut targets = Vec::with_capacity(count.min(room));
            for _ in 0..count {
                targets.push(reader.string("a target name")?);
            }
            Ok(Message::Hello { version, targets })
        }
        kind::TICK => Ok(Message::Tick(reader.f64("the time")?)),
        kind::SHUTDOWN => Ok(Message::Shutdown),
        kind::POINTER => {
            let flags = reader.u8("whether the pointer is on the plane")?;
            let x = reader.f64("the pointer's x")?;
            let y = reader.f64("the pointer's y")?;
            Ok(Message::Pointer {
                plane: target,
                at: (flags & 1 != 0).then_some([x, y]),
                held: flags & 2 != 0,
            })
        }
        kind::WHEEL => {
            let x = reader.f64("the pointer's x")?;
            let y = reader.f64("the pointer's y")?;
            let notches = reader.f64("the notches")?;
            Ok(Message::Wheel { plane: target, at: [x, y], notches })
        }
        other => Err(Error::UnknownKind(other)),
    }
}

/// A cursor over a frame body.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// How many bytes of the body have not been read.
    ///
    /// An upper bound on anything the body can still contain, which is what
    /// makes a claimed count safe to reserve against.
    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn bytes(&mut self, count: usize, what: &'static str) -> Result<&'a [u8], Error> {
        let left = self.bytes.len() - self.at;
        if left < count {
            return Err(Error::Short { what, needed: count, had: left });
        }
        let out = &self.bytes[self.at..self.at + count];
        self.at += count;
        Ok(out)
    }

    fn u8(&mut self, what: &'static str) -> Result<u8, Error> {
        Ok(self.bytes(1, what)?[0])
    }

    fn u32(&mut self, what: &'static str) -> Result<u32, Error> {
        let b = self.bytes(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64(&mut self, what: &'static str) -> Result<f64, Error> {
        let b = self.bytes(8, what)?;
        Ok(f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    /// A name, refused past [`MAX_NAME`].
    fn string(&mut self, what: &'static str) -> Result<String, Error> {
        let len = self.u32(what)? as usize;
        if len > MAX_NAME {
            return Err(Error::NameTooLong { claimed: len });
        }
        let bytes = self.bytes(len, what)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| Error::NotText)
    }

    /// A string a child chose the length of, refused past [`MAX_TEXT`].
    ///
    /// The three strings that become *type* on a slide — a text update, a log
    /// line, a failure — as opposed to the object name, which is a lookup key
    /// and has a bound of its own, [`MAX_NAME`]. The length is checked
    /// before the bytes are read, so nothing the size of the claim is ever
    /// allocated, and the frame is still skipped whole on its length.
    fn bounded_string(&mut self, what: &'static str) -> Result<String, Error> {
        let len = self.u32(what)? as usize;
        if len > MAX_TEXT {
            return Err(Error::TextTooLong { claimed: len });
        }
        let bytes = self.bytes(len, what)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| Error::NotText)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodes, decodes, and asserts the message survived.
    fn round_trip(message: &Message) {
        let mut decoder = Decoder::new();
        decoder.feed(&encode(message));
        let back = decoder.next_message().expect("a whole frame").expect("a valid frame");
        assert_eq!(&back, message);
        assert!(decoder.next_message().is_none(), "exactly one frame");
    }

    #[test]
    fn every_message_survives_a_round_trip() {
        round_trip(&Message::Update { target: "residual".into(), value: Value::Scalar(2.31) });
        round_trip(&Message::Update {
            target: "status".into(),
            value: Value::Text("converged in 42 iterations".into()),
        });
        round_trip(&Message::Update {
            target: "curve".into(),
            value: Value::Series(vec![[0.0, 1.0], [1.0, 4.0], [2.0, 9.0]]),
        });
        round_trip(&Message::Update {
            target: "model".into(),
            value: Value::Image { width: 2, height: 1, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] },
        });
        round_trip(&Message::Log("solving".into()));
        round_trip(&Message::Failed("the matrix is singular".into()));
        round_trip(&Message::Hello {
            version: VERSION,
            targets: vec!["curve".into(), "residual".into()],
        });
        round_trip(&Message::Tick(1.5));
        round_trip(&Message::Shutdown);
        round_trip(&Message::Pointer {
            plane: "south".into(),
            at: Some([409.25, 3074.5]),
            held: false,
        });
        round_trip(&Message::Pointer { plane: "spin-1".into(), at: Some([0.25, 0.5]), held: true });
        round_trip(&Message::Pointer { plane: String::new(), at: None, held: false });
        round_trip(&Message::Wheel { plane: "ground".into(), at: [409.25, 3074.5], notches: -1.0 });
        round_trip(&Message::Wheel { plane: "ground".into(), at: [0.0, 0.0], notches: 0.375 });
    }

    #[test]
    fn a_pointer_off_every_plane_carries_no_place() {
        // The flag, not the coordinates, says whether there is a place: zeros
        // are a perfectly good place on a plane whose origin is on the map.
        let on = encode(&Message::Pointer { plane: "p".into(), at: Some([0.0, 0.0]), held: false });
        let mut decoder = Decoder::new();
        decoder.feed(&on);
        assert_eq!(
            decoder.next_message(),
            Some(Ok(Message::Pointer { plane: "p".into(), at: Some([0.0, 0.0]), held: false }))
        );
        let off = encode(&Message::Pointer { plane: String::new(), at: None, held: false });
        decoder.feed(&off);
        assert_eq!(
            decoder.next_message(),
            Some(Ok(Message::Pointer { plane: String::new(), at: None, held: false }))
        );
    }

    #[test]
    fn a_frame_split_across_reads_is_reassembled() {
        // What a pipe actually does: hands over whatever was buffered, which is
        // never a message boundary. Fed one byte at a time, which is the worst
        // case and the one that finds an off-by-one.
        let message =
            Message::Update { target: "curve".into(), value: Value::Series(vec![[1.0, 2.0]; 40]) };
        let bytes = encode(&message);
        let mut decoder = Decoder::new();
        for (index, byte) in bytes.iter().enumerate() {
            decoder.feed(&[*byte]);
            if index + 1 < bytes.len() {
                assert!(decoder.next_message().is_none(), "not a whole frame yet at byte {index}");
            }
        }
        assert_eq!(decoder.next_message().expect("a frame").expect("valid"), message);
    }

    #[test]
    fn several_frames_in_one_read_all_arrive() {
        let mut bytes = Vec::new();
        for n in 0..5 {
            bytes.extend_from_slice(&encode(&Message::Update {
                target: format!("v{n}"),
                value: Value::Scalar(f64::from(n)),
            }));
        }
        let mut decoder = Decoder::new();
        decoder.feed(&bytes);
        for n in 0..5 {
            let message = decoder.next_message().expect("a frame").expect("valid");
            assert_eq!(
                message,
                Message::Update { target: format!("v{n}"), value: Value::Scalar(f64::from(n)) }
            );
        }
        assert!(decoder.next_message().is_none());
    }

    #[test]
    fn a_bad_frame_is_skipped_and_the_next_one_still_arrives() {
        // The property the whole framing exists for. A client that sends one
        // malformed message must not take out the rest of the talk.
        let mut bytes = encode(&Message::Log("fine".into()));
        // A frame whose type byte means nothing.
        bytes.extend_from_slice(&[5, 0, 0, 0, 200, 0, 0, 0, 0]);
        bytes.extend_from_slice(&encode(&Message::Log("also fine".into())));

        let mut decoder = Decoder::new();
        decoder.feed(&bytes);
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("fine".into())
        );
        assert_eq!(decoder.next_message().expect("a frame"), Err(Error::UnknownKind(200)));
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("also fine".into())
        );
    }

    #[test]
    fn a_truncated_payload_names_what_was_missing() {
        // Because the reader of this is somebody debugging a client in another
        // language, with no debugger attached to ours.
        let mut body = vec![kind::UPDATE_SCALAR];
        body.extend_from_slice(&3u32.to_le_bytes());
        body.extend_from_slice(b"abc");
        // and then no number at all.
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&body);

        let mut decoder = Decoder::new();
        decoder.feed(&frame);
        let error = decoder.next_message().expect("a frame").expect_err("a diagnosis");
        assert_eq!(error, Error::Short { what: "a scalar", needed: 8, had: 0 });
        assert!(error.to_string().contains("a scalar"));
    }

    #[test]
    fn an_impossible_length_is_refused_rather_than_allocated() {
        // A broken client can put any 32-bit number in a length prefix, and
        // allocating what it asks for would end the talk.
        let mut decoder = Decoder::new();
        decoder.feed(&u32::MAX.to_le_bytes());
        assert_eq!(
            decoder.next_message().expect("a verdict"),
            Err(Error::TooLarge(u32::MAX as usize))
        );
        assert_eq!(decoder.pending(), 0, "nothing salvageable is kept");
    }

    #[test]
    fn a_frame_past_the_limit_costs_one_error_and_not_the_channel() {
        // A 4096 x 4096 image is exactly the limit in pixels, and its header
        // takes the frame twenty-odd bytes past it. The body used to be read as
        // frames, one error for every few bytes.
        let len = MAX_FRAME + 20;
        let next = Message::Log("still here".to_string());
        let mut decoder = Decoder::new();
        decoder.feed(&(len as u32).to_le_bytes());
        let mut answers = Vec::new();
        let chunk = vec![1u8; 1 << 20];
        let mut left = len;
        while left > 0 {
            let n = left.min(chunk.len());
            decoder.take(chunk[..n].to_vec());
            left -= n;
            // The last piece of the body and the next frame arrive together.
            if left == 0 {
                decoder.feed(&encode(&next));
            }
            while let Some(answer) = decoder.next_message() {
                answers.push(answer);
            }
            assert!(decoder.pending() <= chunk.len(), "none of the body is kept");
        }
        assert_eq!(answers, [Err(Error::TooLarge(len)), Ok(next)]);
    }

    #[test]
    fn a_name_nobody_would_write_is_refused() {
        let update = |name: String| {
            let mut decoder = Decoder::new();
            decoder.feed(&encode(&Message::Update { target: name, value: Value::Scalar(1.0) }));
            decoder.next_message().expect("a verdict")
        };
        assert!(update("n".repeat(MAX_NAME)).is_ok());
        assert_eq!(
            update("n".repeat(MAX_NAME + 1)),
            Err(Error::NameTooLong { claimed: MAX_NAME + 1 })
        );
    }

    #[test]
    fn an_image_size_that_would_overflow_is_refused_rather_than_multiplied() {
        // `width * height * 4` on numbers a child chose. Before this was
        // checked the multiplication itself was the bug: with overflow checks
        // on it panicked, which ends the talk from inside a frame decode.
        let image_header = |width: u32, height: u32| {
            let mut body = vec![kind::UPDATE_IMAGE];
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(&width.to_le_bytes());
            body.extend_from_slice(&height.to_le_bytes());
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            frame
        };

        let mut decoder = Decoder::new();
        decoder.feed(&image_header(u32::MAX, u32::MAX));
        assert_eq!(
            decoder.next_message().expect("a verdict"),
            Err(Error::ImageTooLarge { width: u32::MAX, height: u32::MAX })
        );

        // And a size that multiplies out perfectly well but could never have
        // fitted in a frame is the same diagnosis rather than a reserve of four
        // gigabytes.
        decoder.feed(&image_header(65_535, 65_535));
        let error = decoder.next_message().expect("a verdict").expect_err("a diagnosis");
        assert_eq!(error, Error::ImageTooLarge { width: 65_535, height: 65_535 });
        assert!(error.to_string().contains("65535x65535"), "{error}");

        // The stream is not desynchronised by either: the frame was skipped
        // whole, on its length, exactly like any other bad frame.
        decoder.feed(&encode(&Message::Log("still here".into())));
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("still here".into())
        );
    }

    #[test]
    fn a_name_that_is_not_text_is_reported_rather_than_guessed() {
        let mut body = vec![kind::LOG];
        body.extend_from_slice(&1u32.to_le_bytes());
        body.push(0xFF);
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&body);

        let mut decoder = Decoder::new();
        decoder.feed(&frame);
        assert_eq!(decoder.next_message().expect("a frame"), Err(Error::NotText));
    }

    #[test]
    fn a_string_past_the_limit_is_refused_before_it_is_read() {
        // Not an allocation argument: a `Value::Text` is set in a font on the
        // frame loop's own thread, so 64 MiB of it is a shaping pass that stops
        // the talk for minutes rather than a large `String`.
        let oversized = |kind: u8| {
            let mut body = vec![kind];
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(&((MAX_TEXT + 1) as u32).to_le_bytes());
            // And deliberately *without* the bytes it claims: the length is
            // checked first, so nothing the size of the claim is ever read.
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            frame
        };

        let mut decoder = Decoder::new();
        for kind in [kind::UPDATE_TEXT, kind::LOG, kind::FAILED] {
            decoder.feed(&oversized(kind));
            let error = decoder.next_message().expect("a verdict").expect_err("a diagnosis");
            assert_eq!(error, Error::TextTooLong { claimed: MAX_TEXT + 1 }, "kind {kind}");
            assert!(error.to_string().contains("status line"), "{error}");
        }

        // A string of exactly the limit is fine, and the stream is undisturbed.
        round_trip(&Message::Log("x".repeat(MAX_TEXT)));
    }

    #[test]
    fn a_claimed_count_is_not_allocated_before_the_bytes_are_there() {
        // A four-byte count is a number a child chooses. Reserving what it
        // claims meant sixty-four gigabytes for a series, and a quarter of a
        // terabyte of `String` headers for a hello, from a frame nine bytes
        // long. The bytes actually remaining are the bound.
        let claiming = |kind: u8, extra: &[u8]| {
            let mut body = vec![kind];
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(extra);
            body.extend_from_slice(&u32::MAX.to_le_bytes());
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            frame
        };

        let mut decoder = Decoder::new();
        decoder.feed(&claiming(kind::UPDATE_SERIES, &[]));
        assert_eq!(
            decoder.next_message().expect("a verdict"),
            Err(Error::Short { what: "a point", needed: 8, had: 0 })
        );

        decoder.feed(&claiming(kind::HELLO, &VERSION.to_le_bytes()));
        assert_eq!(
            decoder.next_message().expect("a verdict"),
            Err(Error::Short { what: "a target name", needed: 4, had: 0 })
        );

        // And the stream carries on, because each was skipped whole on its
        // length like any other bad frame.
        decoder.feed(&encode(&Message::Log("still here".into())));
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("still here".into())
        );
    }

    #[test]
    fn bytes_handed_over_whole_are_moved_rather_than_copied() {
        // `take` is the reading path's ordinary case: a chunk that holds a
        // whole number of frames, arriving when everything before it has been
        // consumed. What matters is that it is indistinguishable from `feed`,
        // including where it cannot move — half a frame buffered in front of
        // it.
        let one = encode(&Message::Log("first".into()));
        let two = encode(&Message::Log("second".into()));

        let mut decoder = Decoder::new();
        decoder.take(one.clone());
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("first".into())
        );
        decoder.take(two.clone());
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("second".into())
        );

        // Half a frame, then the rest of it plus another, taken.
        let (head, tail) = one.split_at(3);
        let mut decoder = Decoder::new();
        decoder.feed(head);
        let mut rest = tail.to_vec();
        rest.extend_from_slice(&two);
        decoder.take(rest);
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("first".into())
        );
        assert_eq!(
            decoder.next_message().expect("a frame").expect("valid"),
            Message::Log("second".into())
        );
        assert_eq!(decoder.pending(), 0);
    }

    #[test]
    fn an_empty_series_is_a_legitimate_update() {
        // Clearing a curve is a thing a solver does when it restarts.
        round_trip(&Message::Update { target: "curve".into(), value: Value::Series(Vec::new()) });
    }

    #[test]
    fn a_series_of_ten_thousand_points_is_one_frame() {
        // The reason this is binary. As JSON the same message would be several
        // hundred kilobytes of decimal digits.
        let points: Vec<[f64; 2]> =
            (0..10_000).map(|n| [f64::from(n), f64::from(n) * 0.5]).collect();
        let bytes = encode(&Message::Update {
            target: "curve".into(),
            value: Value::Series(points.clone()),
        });
        assert_eq!(bytes.len(), 4 + 1 + 4 + 5 + 4 + 10_000 * 16);

        let mut decoder = Decoder::new();
        decoder.feed(&bytes);
        let Message::Update { value: Value::Series(back), .. } =
            decoder.next_message().expect("a frame").expect("valid")
        else {
            panic!("expected a series")
        };
        assert_eq!(back, points);
    }
}
