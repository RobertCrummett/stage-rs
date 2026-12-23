//! Turning platform events into [`Action`]s.
//!
//! §22 says not to hard-code interaction in the rendering loop. The loop's
//! whole share of input becomes:
//!
//! ```text
//! for event in window.drain() { input.handle(event, &mut actions); }
//! ```
//!
//! Everything that varies — which key advances, which button drags, how far a
//! wheel notch zooms — lives in [`Bindings`], which is data. Rebinding is a
//! table edit, not a code change, which is what will let a presenter remote or
//! a recorded script drive the same runtime later.
//!
//! Two things live here that look like they belong to the caller but do not.
//!
//! **The device scale.** The platform reports physical pixels; actions carry
//! viewport units. Dividing once, here, is what keeps the rest of the runtime
//! resolution-independent (§32).
//!
//! **Drag state.** Whether a pointer movement is a hover or a pan depends on
//! what happened several events ago. That is a state machine, and leaving it in
//! the frame loop is how frame loops become unreadable.

use stage_core::{Abs, Point};
use stage_platform::event::{Key, Modifiers, MouseButton, PlatformEvent};

use crate::action::Action;

/// Which input produces which action.
///
/// Held separately from [`Input`] so a presentation, a test or a configuration
/// file can supply its own without reaching into the state machine.
#[derive(Clone, Debug)]
pub struct Bindings {
    keys: Vec<(Key, Modifiers, Action)>,
    /// Two-key sequences, vim's way: a prefix, then the key that completes it.
    ///
    /// `gg` and `zz` are not decoration. A presenter who has to be *told* the
    /// binding has already lost the argument, and the vim set is the one a
    /// certain kind of author already has in their fingers.
    chords: Vec<(Key, Key, Modifiers, Action)>,
    /// How much one wheel notch magnifies. 1.1 is a tenth closer per notch.
    pub zoom_per_notch: f64,
    /// Which button drags the camera.
    pub drag_button: MouseButton,
    /// Which button measures a distance instead of panning.
    pub measure_button: MouseButton,
    /// Which button pans and does nothing else, whatever is under it.
    ///
    /// The drag button pans too, until a slide is being arranged (§58b): there
    /// it takes hold of what it lands on, and a slide whose background is one
    /// full-bleed figure leaves it nowhere to land that is not a thing. So a
    /// second button pans, always, and it is the one every program that has a
    /// canvas uses for it.
    ///
    /// It used to be how a figure was moved, in any window not started with
    /// `--present`. Nothing moves outside the mode now.
    pub pan_button: MouseButton,
    /// How far the pointer may move during a click and still count as a click,
    /// in viewport units.
    ///
    /// Without slack, a click that shifts by one pixel becomes a one-pixel pan
    /// and the link under it never fires. Hardware and hands both jitter.
    pub click_slack: Abs,
    /// How far an arrow key pans the camera when a modifier selects panning.
    pub key_pan_step: Abs,
    /// How far an arrow key nudges the object the overlay is pointing at.
    ///
    /// A twentieth of an inch: small enough that holding the key is a smooth
    /// adjustment rather than a series of jumps, large enough that one press
    /// visibly moves something. Both it and [`Bindings::key_nudge_fine`] land
    /// on hundredths of an inch, which is what makes the number the overlay
    /// then reports one somebody would actually type.
    pub key_nudge_step: Abs,
    /// How far a nudge moves with shift held: the smallest step worth having.
    pub key_nudge_fine: Abs,
    /// Which modifier, held, hides the crosses that twin the pointer on joined
    /// plots (§25), leaving the pointer alone to say where: any of these, and
    /// [`Modifiers::NONE`] for none at all.
    ///
    /// **Alt** -- option on a Mac -- because it is the one modifier no pointer
    /// gesture reads, and a hand holding it is also moving the mouse and may
    /// well turn the wheel. Control-wheel zooms the slide and shift-wheel
    /// dissolves a blend, so either held would change what a brushed wheel
    /// does over the very plot being pointed at; a button carries no modifiers
    /// at all (`PlatformEvent::MouseInput`), so drags see none of the three;
    /// and the wheel never looks at alt. What alt does mean is with the
    /// arrows: a nudge while arranging, which is authoring and gone under
    /// `--present`. And Windows makes shift a poor thing to hold: five taps
    /// ask about sticky keys, eight seconds of the right one about filter
    /// keys. Alt is under the thumb of the hand not on the mouse. Its own
    /// trap on Windows -- a tap alone opens the window's menu, which held the
    /// frame loop -- is closed in the window procedure (`stage_platform`).
    pub hide_twins_with: Modifiers,
    /// Whether the authoring bindings have been taken out (`--present`).
    ///
    /// Kept here, with the table it describes, so that whatever lists the
    /// bindings can also leave out the gestures no table holds -- a nudge, a
    /// measuring drag, a grab -- which are refused in the same mode and by the
    /// same rule. See [`Bindings::keep_presenting_only`].
    presenting_only: bool,
}

impl Default for Bindings {
    /// The standard presentation bindings.
    ///
    /// Forward is bound four ways because presenters and remotes disagree about
    /// which key means it, and being wrong costs a visible stumble on stage.
    fn default() -> Self {
        let n = Modifiers::NONE;
        Self {
            keys: vec![
                // Forward and back through states, then slides (§20).
                (Key::Right, n, Action::Advance),
                (Key::Space, n, Action::Advance),
                (Key::PageDown, n, Action::Advance),
                (Key::Enter, n, Action::Advance),
                (Key::Left, n, Action::Retreat),
                (Key::PageUp, n, Action::Retreat),
                (Key::Backspace, n, Action::Retreat),
                // Whole slides, skipping any states.
                (Key::Down, n, Action::NextSlide),
                (Key::Up, n, Action::PreviousSlide),
                (Key::Home, n, Action::FirstSlide),
                (Key::End, n, Action::LastSlide),
                // Back from a link within the deck (§13). Ctrl-O is vim's way
                // back through the places it has jumped; the browser's alt-left
                // is taken here by nudging, and backspace already steps back.
                (Key::Letter('O'), Modifiers { ctrl: true, ..n }, Action::JumpBack),
                // Walk this slide's named objects (§19). Tab because it is the
                // universal "next thing", and a presenter's hand finds it
                // without looking.
                (Key::Tab, n, Action::FocusNext),
                (Key::Tab, Modifiers { shift: true, ..n }, Action::FocusPrevious),
                // Back to the whole slide. Escape is the reflex; 0 is the one
                // that survives being bound to leaving fullscreen.
                (Key::Escape, n, Action::ResetCamera),
                (Key::Digit(0), n, Action::ResetCamera),
                // Video (§26). `V` for the obvious reason, and `R` beside it,
                // both chosen so that a hand reaching for them does not land
                // on a navigation key.
                (Key::Letter('V'), n, Action::ToggleVideo),
                (Key::Letter('R'), n, Action::RewindVideo),
                // A frame at a time, on the two keys every video player has
                // agreed mean it; with shift they are `<` and `>`, and move a
                // second. Holding either walks.
                (Key::Comma, n, Action::StepVideo { frames: -1 }),
                (Key::Period, n, Action::StepVideo { frames: 1 }),
                (Key::Comma, Modifiers { shift: true, ..n }, Action::SkipVideo { seconds: -1.0 }),
                (Key::Period, Modifiers { shift: true, ..n }, Action::SkipVideo { seconds: 1.0 }),
                // Slower and faster, by halves and doubles so that the way
                // back is the other key the same number of times. The plus key
                // is bound with shift and without, because without is `=` on
                // the keyboards where `+` needs it.
                (Key::Minus, n, Action::ScaleVideoSpeed { factor: 0.5 }),
                (Key::Plus, n, Action::ScaleVideoSpeed { factor: 2.0 }),
                (
                    Key::Plus,
                    Modifiers { shift: true, ..n },
                    Action::ScaleVideoSpeed { factor: 2.0 },
                ),
                // Tenths of the way through, as a number row has meant since
                // video went online. 0 is taken -- it resets the view -- and
                // `r` is the start.
                (Key::Digit(1), n, Action::SeekVideo { fraction: 0.1 }),
                (Key::Digit(2), n, Action::SeekVideo { fraction: 0.2 }),
                (Key::Digit(3), n, Action::SeekVideo { fraction: 0.3 }),
                (Key::Digit(4), n, Action::SeekVideo { fraction: 0.4 }),
                (Key::Digit(5), n, Action::SeekVideo { fraction: 0.5 }),
                (Key::Digit(6), n, Action::SeekVideo { fraction: 0.6 }),
                (Key::Digit(7), n, Action::SeekVideo { fraction: 0.7 }),
                (Key::Digit(8), n, Action::SeekVideo { fraction: 0.8 }),
                (Key::Digit(9), n, Action::SeekVideo { fraction: 0.9 }),
                (Key::Letter('F'), n, Action::ToggleFullscreen),
                // `S` for the spotlight (§18b). The tool it is modelled on
                // uses `f`, for flashlight, which is fullscreen here and has
                // been for longer; `h` for highlight is back a step, in vim
                // and here. `S` is under the left hand's resting fingers, away
                // from every key that navigates, and is what the thing is
                // called by everything else that has one.
                (Key::Letter('S'), n, Action::ToggleSpotlight),
                // The keys themselves. F1 because every program agrees about
                // it. `?` is where a vim hand reaches and is not bound: it is
                // shift and the slash key, which Windows reports as an OEM
                // code whose meaning is the US layout's and nobody else's, so
                // it is not a key this table can name (see `Key::Comma`).
                (Key::Function(1), n, Action::ToggleHelp),
                // `y` yanks, as in vim: what is under the pointer, as a line
                // you can paste into the deck.
                (Key::Letter('Y'), n, Action::Yank),
                // Shift-Y for all of them, the way a capital means "more of
                // that" everywhere else in this table.
                (Key::Letter('Y'), Modifiers { shift: true, ..n }, Action::YankAll),
                // `i` inspects what is under the pointer.
                (Key::Letter('I'), n, Action::Inspect),
                // Ctrl-F, which every program agrees means find. A bare `/`
                // would be more vim, and arrives from Windows as an OEM
                // scan code rather than a character, so it is not a key this
                // table can name.
                (Key::Letter('F'), Modifiers { ctrl: true, ..n }, Action::OpenFinder),
                // Ctrl-E arranges the slide by hand, and again stops (§58b).
                // With control because this is the one mode in which the left
                // button moves things, and a bare letter is what a hand lands
                // on by accident; and `E` because it is the edit that it is.
                (Key::Letter('E'), Modifiers { ctrl: true, ..n }, Action::ToggleArrange),
                // `u` undoes, as in vim: the last thing a hand did to the
                // slide. Ctrl-Z as well, because that is the key the rest of
                // the machine has taught everybody.
                (Key::Letter('U'), n, Action::Undo),
                (Key::Letter('Z'), Modifiers { ctrl: true, ..n }, Action::Undo),
                // Shift-U for all of it, the way a capital means "more of that"
                // everywhere else in this table: everything moved goes back
                // where the deck put it.
                (Key::Letter('U'), Modifiers { shift: true, ..n }, Action::Release),
                (Key::Letter('D'), n, Action::ToggleDebug),
                // `B` for bounds, next to nothing that navigates.
                (Key::Letter('B'), n, Action::ToggleBounds),
                // Shift-B for the coordinate system the bounds are measured in.
                // Beside `B` in the key list, which is where it belongs.
                (Key::Letter('B'), Modifiers { shift: true, ..n }, Action::ToggleGrid),
                // Vim, for the fingers that already know it. `h`/`l` step
                // through states as `left`/`right` do; `j`/`k` move a whole
                // slide, matching `down`/`up`, which is also how a vim user
                // reads a document: sideways within a thing, up and down
                // between them.
                (Key::Letter('L'), n, Action::Advance),
                (Key::Letter('H'), n, Action::Retreat),
                (Key::Letter('J'), n, Action::NextSlide),
                (Key::Letter('K'), n, Action::PreviousSlide),
                // `G` is the last of a thing, in vim and here.
                (Key::Letter('G'), Modifiers { shift: true, ..n }, Action::LastSlide),
                (Key::Letter('Q'), Modifiers { ctrl: true, ..n }, Action::Quit),
            ],
            chords: [
                // `gg` to the beginning, as in vim.
                (Key::Letter('G'), Key::Letter('G'), n, Action::FirstSlide),
                // `zz` centres the view in vim, and here means the same thing:
                // back to where this step put the camera, and again for the
                // whole slide.
                (Key::Letter('Z'), Key::Letter('Z'), n, Action::ResetCamera),
                // `zi` and `zo` read as zoom in and out. A key has no pointer,
                // so they work on the middle of the viewport.
                (Key::Letter('Z'), Key::Letter('I'), n, Action::ZoomView { factor: 1.4 }),
                (Key::Letter('Z'), Key::Letter('O'), n, Action::ZoomView { factor: 1.0 / 1.4 }),
                // How the slide meets a window that is not its shape: by its
                // width, by its height, or all of it. Under `z` with the rest
                // of the view, and lettered for what they fit.
                (Key::Letter('Z'), Key::Letter('W'), n, Action::FitSlide(crate::fit::Fit::Width)),
                (Key::Letter('Z'), Key::Letter('H'), n, Action::FitSlide(crate::fit::Fit::Height)),
                (Key::Letter('Z'), Key::Letter('A'), n, Action::FitSlide(crate::fit::Fit::Page)),
                // `zk` frames each slide whole, and again keeps the view.
                (Key::Letter('Z'), Key::Letter('K'), n, Action::ToggleKeepView),
            ]
            .into_iter()
            // `g` and a digit opens a slide number (`g12` enter): vim's
            // `12G` with the count after the `g`, because the digits alone
            // are the video's. The rest of the number is the input layer's
            // (`Input::going`).
            .chain((0..=9u8).map(|d| {
                (Key::Letter('G'), Key::Digit(d), n, Action::GoToType(char::from(b'0' + d)))
            }))
            .collect(),
            zoom_per_notch: 1.1,
            drag_button: MouseButton::Left,
            measure_button: MouseButton::Right,
            pan_button: MouseButton::Middle,
            click_slack: Abs::pt(3.0),
            key_pan_step: Abs::pt(36.0),
            key_nudge_step: Abs::inches(0.05),
            key_nudge_fine: Abs::inches(0.01),
            hide_twins_with: Modifiers { alt: true, ..n },
            presenting_only: false,
        }
    }
}

impl Bindings {
    /// Bindings with nothing bound: no key, and no two-key sequence either.
    pub fn empty() -> Self {
        Self { keys: Vec::new(), chords: Vec::new(), ..Self::default() }
    }

    /// Binds a key combination, replacing any existing binding for it.
    pub fn bind(&mut self, key: Key, modifiers: Modifiers, action: Action) {
        self.keys.retain(|(k, m, _)| !(*k == key && *m == modifiers));
        self.keys.push((key, modifiers, action));
    }

    /// Keeps only the bindings that belong in front of an audience.
    ///
    /// See [`Action::is_authoring`] for what goes and why. Removing the
    /// *binding* rather than filtering the action does two things at once: the
    /// key stops doing anything, and the help overlay stops listing it — that
    /// list is built by walking these bindings, so it needs no separate rule
    /// and cannot fall out of step with this one.
    ///
    /// Not everything is reachable through a binding, though: a drag arrives
    /// from the mouse with no key involved. [`Input::present`] is the other
    /// half, and both defer to the same method.
    pub fn keep_presenting_only(&mut self) {
        self.keys.retain(|(_, _, action)| !action.is_authoring());
        self.chords.retain(|(_, _, _, action)| !action.is_authoring());
        self.presenting_only = true;
    }

    /// Whether only the bindings for giving a talk are left.
    ///
    /// What a help overlay asks before it lists the gestures that are not in
    /// the table at all: an alt-arrow nudge and the two authoring drags are
    /// refused in this mode, and a list that went on advertising them would be
    /// offering a presenter three things that do nothing.
    #[must_use]
    pub fn is_presenting_only(&self) -> bool {
        self.presenting_only
    }

    /// Removes a binding.
    pub fn unbind(&mut self, key: Key, modifiers: Modifiers) {
        self.keys.retain(|(k, m, _)| !(*k == key && *m == modifiers));
    }

    /// What a key combination does, if anything.
    pub fn action_for(&self, key: Key, modifiers: Modifiers) -> Option<&Action> {
        self.keys.iter().find(|(k, m, _)| *k == key && *m == modifiers).map(|(_, _, a)| a)
    }

    /// What a two-key sequence means, if it means anything.
    pub fn chord_for(&self, first: Key, second: Key, modifiers: Modifiers) -> Option<&Action> {
        self.chords
            .iter()
            .find(|(a, b, m, _)| *a == first && *b == second && *m == modifiers)
            .map(|(_, _, _, action)| action)
    }

    /// Whether a key could begin a sequence.
    pub fn starts_chord(&self, key: Key, modifiers: Modifiers) -> bool {
        self.chords.iter().any(|(first, _, m, _)| *first == key && *m == modifiers)
    }

    /// Every binding, for a help overlay or a diagnostic dump.
    pub fn iter(&self) -> impl Iterator<Item = (Key, Modifiers, &Action)> {
        self.keys.iter().map(|(k, m, a)| (*k, *m, a))
    }

    /// Every two-key sequence, likewise.
    pub fn chords(&self) -> impl Iterator<Item = (Key, Key, Modifiers, &Action)> {
        self.chords.iter().map(|(a, b, m, action)| (*a, *b, *m, action))
    }
}

/// The input state machine.
///
/// Feed it platform events; take actions out. It holds no reference to a
/// camera, a scene or a window, so it can be driven entirely from a test.
#[derive(Clone, Debug)]
pub struct Input {
    bindings: Bindings,
    scale: f64,
    /// Where the viewport starts in the window, in physical pixels.
    origin: (f64, f64),
    pointer: Point,
    drag: Option<Drag>,
    focused: bool,
    /// Whether the press that began the drag in progress offered the session
    /// something to take hold of, so that its end must be told as well.
    holding: bool,
    /// Whether the slide is being arranged by hand (§58b).
    ///
    /// The session's to decide and this layer's to be told, by
    /// [`Input::set_arranging`]: it changes which *gesture* a button is, and a
    /// gesture is made here.
    arranging: bool,
    /// Whether something is selected, while arranging.
    selected: bool,
    /// Whether keys are going into the finder rather than to the bindings.
    ///
    /// While this is on **every** ordinary binding is suppressed, which is the
    /// whole difficulty of having a text field in a program driven by single
    /// letters: without it, typing `ternary` would advance three slides, toggle
    /// the bounds and quit.
    typing: bool,
    /// Whether a slide number is being typed after `g` ([`Action::GoToType`]).
    ///
    /// Digits and `.` go to it rather than to the video they would otherwise
    /// seek; enter goes there; any other key, escape included, closes it.
    going: bool,
    /// What arrived recently, newest last, for §58's input diagnostics.
    ///
    /// Kept *here* rather than on the session because this is the only place
    /// that knows a key from an action: by the time a `Session` sees
    /// `Advance` it cannot say whether a presenter pressed the right arrow, a
    /// remote sent page-down, or `l` was typed — which is exactly the question
    /// when a remote misbehaves or a binding does not seem to fire.
    ///
    /// Repeats collapse into a count, or a single drag would fill it with sixty
    /// identical lines a second and push out everything worth reading.
    recent: Vec<(String, usize)>,
    /// Where a measuring drag began, if one is in progress.
    ///
    /// A separate button rather than a modifier, because a mouse event on
    /// Windows carries its own modifier bits and this runtime's
    /// `PlatformEvent::MouseInput` does not -- and adding them to reach one
    /// gesture would be a change to every platform for the sake of a ruler.
    /// The right button is otherwise unused.
    measuring: bool,
    /// A key that might be the first half of a sequence.
    ///
    /// Cleared by whatever comes next, whether or not it completed one: a `g`
    /// followed by something meaningless is a `g` that meant nothing, and
    /// leaving it pending would make the *next* `g` fire `gg`.
    ///
    /// And by nothing coming at all: see [`Input::elapse`].
    pending: Option<Key>,
    /// How long that key has been waiting for its second half, in seconds.
    waited: f64,
    /// Whether authoring actions are being refused (`--present`).
    ///
    /// See [`Input::set_presenting`], and [`Action::is_authoring`] for what
    /// counts.
    presenting: bool,
    /// Whether the key that hides the crosses on joined plots is held, as
    /// last told to the session ([`Action::HideTwins`]).
    ///
    /// Kept so that the session hears a change and only a change, and so that
    /// losing the keyboard -- whose key-up goes to another window -- can give
    /// the crosses back.
    hiding_twins: bool,
}

/// A button held down, and what has happened since.
#[derive(Clone, Copy, Debug)]
struct Drag {
    /// Which button, so that the other one coming up does not end it.
    button: MouseButton,
    /// Where the button went down, in viewport units.
    origin: Point,
    /// Where the pointer was at the last movement.
    last: Point,
    /// Whether movement has passed the slack and become a real drag.
    ///
    /// Once set it stays set: a drag that returns to its origin is still a
    /// drag, and releasing there should not fire the link underneath.
    moved: bool,
}

impl Default for Input {
    fn default() -> Self {
        Self::new(Bindings::default())
    }
}

impl Input {
    /// A state machine using the given bindings, at a scale of one device pixel
    /// per viewport unit until [`Input::set_scale`] says otherwise.
    pub fn new(bindings: Bindings) -> Self {
        Self {
            bindings,
            scale: 1.0,
            origin: (0.0, 0.0),
            pointer: Point::ZERO,
            drag: None,
            measuring: false,
            holding: false,
            arranging: false,
            selected: false,
            typing: false,
            going: false,
            recent: Vec::new(),
            focused: true,
            pending: None,
            waited: 0.0,
            presenting: false,
            hiding_twins: false,
        }
    }

    /// Refuses every authoring action from here on: `--present`.
    ///
    /// # Both halves, in one call, on purpose
    ///
    /// Two things have to happen and they must not drift apart. The bindings
    /// lose their authoring keys, so the key does nothing *and* the help
    /// overlay stops listing it. And the actions are filtered as well, because
    /// a drag, a measurement and a click each arrive from the pointer without
    /// consulting a binding — and a figure dragged out of place during a talk
    /// is the single worst thing this runtime can do to a presenter.
    ///
    /// This was briefly two methods, and a test proved that was a mistake:
    /// removing one of the two calls from the caller left every test passing,
    /// because they each did both themselves. One call cannot be half done.
    ///
    /// # And it does not come back
    ///
    /// There is no `set_presenting(false)`. Removed bindings are gone, which
    /// makes leaving present mode impossible from inside the presentation —
    /// which is the point. A key that re-enabled the authoring keys would be a
    /// key that could be hit by accident, and then so could all the others.
    /// Leaving present mode means closing the window and opening it again
    /// without the flag.
    ///
    /// Filtering happens *after* dispatch rather than instead of it, so the
    /// gesture state machine stays consistent with itself: a suppressed `Grab`
    /// must still leave `drag` in a state where the matching mouse-up strands
    /// nothing.
    pub fn present_only(&mut self) {
        self.bindings.keep_presenting_only();
        self.presenting = true;
    }

    /// Whether authoring actions are being refused. See [`Input::present_only`].
    #[must_use]
    pub fn is_presenting(&self) -> bool {
        self.presenting
    }

    /// Says whether the slide is being arranged by hand, and whether anything
    /// is selected (§58b).
    ///
    /// # What it changes
    ///
    /// **The drag button takes hold of things.** A press offers the session
    /// whatever is under it ([`Action::Grab`]) and the movement after it is
    /// sent both ways: as the pan it would otherwise have been, and as a drag
    /// of what was taken. The session acts on one of them -- the drag if the
    /// press landed on something, the pan if it landed on the background. This
    /// layer cannot know which, because it has no scene, and does not need to.
    ///
    /// **The bare arrows nudge what is selected.** That is what an arrow key
    /// does to a selection in every program that has one, and it is why the
    /// second argument exists: with nothing selected an arrow is still the way
    /// through the deck.
    ///
    /// # Why it is told rather than tracked
    ///
    /// This layer sees the key that turns the mode on, and could flip a flag of
    /// its own when it does. The finder does exactly that. But the session can
    /// refuse, a `resume:` line can turn the mode on with no key pressed, and
    /// the selection is made by a hit test this layer cannot make -- so a
    /// second copy here would be a copy free to be wrong, in the one mode where
    /// being wrong moves a figure. The frame loop passes the session's answer
    /// across after each batch of actions, as it passes the scale.
    pub fn set_arranging(&mut self, arranging: bool, selected: bool) {
        self.arranging = arranging && !self.presenting;
        self.selected = self.arranging && selected;
    }

    /// Sets how many physical pixels make one viewport unit.
    ///
    /// Ignores a non-positive or non-finite scale rather than propagating it
    /// into every subsequent coordinate; §34 forbids crashing, and a silently
    /// infinite pointer position is worse than a stale scale.
    pub fn set_scale(&mut self, pixels_per_unit: f64) {
        if pixels_per_unit.is_finite() && pixels_per_unit > 0.0 {
            self.scale = pixels_per_unit;
        }
    }

    /// Sets where the viewport's top-left corner is in the window, in physical
    /// pixels.
    ///
    /// Nought unless the slide is fitted to the window some way that leaves a
    /// bar before it ([`crate::fit`]). Without this a click lands a bar's
    /// width from where it was aimed: the link under the pointer is not the
    /// link that opens. Ignored when it is not a position, as a scale is.
    pub fn set_origin(&mut self, origin: (f64, f64)) {
        if origin.0.is_finite() && origin.1.is_finite() {
            self.origin = origin;
        }
    }

    /// How long the first key of a sequence waits for the second, in seconds.
    ///
    /// A sequence is two keys pressed *together*, near enough: `gg`, `zz`. A
    /// second is several times longer than anybody takes over one and far
    /// shorter than the gap between two unrelated keys in a talk.
    pub const CHORD_WITHIN: f64 = 1.0;

    /// Tells the state machine that time has passed.
    ///
    /// The one thing here that depends on *when*, and the frame loop is what
    /// knows. A prefix with no limit on it stayed armed for as long as nothing
    /// else was pressed: a `z` brushed by accident, and then minutes later `h`
    /// for "back" changed how the slide was fitted to the window instead, and
    /// `k` for "previous slide" switched keeping the view. The key a presenter
    /// pressed did something they had not asked for and did not do what they
    /// had. So the prefix expires, and a key after it means itself.
    ///
    /// Time arrives as an argument, as it does everywhere else in this runtime
    /// (§59), so a test says how long it has been rather than sleeping.
    pub fn elapse(&mut self, delta: std::time::Duration) {
        if self.pending.is_some() {
            self.waited += delta.as_secs_f64();
            if self.waited >= Self::CHORD_WITHIN {
                self.pending = None;
            }
        }
    }

    /// How many recent inputs to remember.
    ///
    /// Enough to see a chord's two halves, a drag's start and end, and what came
    /// before them; few enough to fit in a corner of the screen next to
    /// everything else the overlay says.
    const REMEMBERED: usize = 6;

    /// Notes that something arrived, collapsing a repeat into a count.
    fn note(&mut self, what: String) {
        match self.recent.last_mut() {
            Some((seen, times)) if *seen == what => *times += 1,
            _ => {
                self.recent.push((what, 1));
                if self.recent.len() > Self::REMEMBERED {
                    self.recent.remove(0);
                }
            }
        }
    }

    /// What arrived recently, oldest first: what produced it, and how many
    /// times in a row.
    pub fn recent(&self) -> &[(String, usize)] {
        &self.recent
    }

    /// Whether keys are going into the finder rather than to the bindings.
    pub fn is_typing(&self) -> bool {
        self.typing
    }

    /// The bindings in force.
    pub fn bindings(&self) -> &Bindings {
        &self.bindings
    }

    /// The bindings, mutably, for rebinding at runtime.
    pub fn bindings_mut(&mut self) -> &mut Bindings {
        &mut self.bindings
    }

    /// Where the pointer is, in viewport units.
    pub fn pointer(&self) -> Point {
        self.pointer
    }

    /// Whether a drag is in progress and has passed the slack.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some_and(|d| d.moved)
    }

    /// Translates one platform event, appending any actions it produces.
    ///
    /// Appends rather than returns because a single event can mean more than
    /// one thing — a drag release is both the end of a pan and, if it never
    /// moved, an activation — and because the caller wants one buffer per
    /// frame, not an allocation per event.
    pub fn handle(&mut self, event: PlatformEvent, out: &mut Vec<Action>) {
        // What produced whatever comes out, worked out *before* dispatching so
        // that the event is still here to look at (§58's input diagnostics).
        let source = describe(&event);
        // A modifier on its own is a line only when it did something: shift on
        // its way to shift-`Y` would otherwise push out the lines worth reading.
        let quiet = matches!(event, PlatformEvent::ModifiersChanged { .. });
        let before = out.len();
        self.dispatch(event, out);
        if self.presenting {
            // Whatever the gesture machine decided, the authoring half of it
            // does not leave here. The diagnostic below then reports the key as
            // having done nothing, which is exactly what it did.
            let kept: Vec<Action> =
                out.split_off(before).into_iter().filter(|a| !a.is_authoring()).collect();
            out.extend(kept);
        }

        if let Some(source) = source {
            if out.len() == before && !quiet {
                // A key that did nothing is the most useful line this can
                // print. "I pressed it and nothing happened" is otherwise a
                // question with no way to ask it.
                self.note(format!("{source}  --"));
            }
            let names: Vec<String> = out.iter().skip(before).map(short_name).collect();
            for name in names {
                self.note(format!("{source}  {name}"));
            }
        }
    }

    fn dispatch(&mut self, event: PlatformEvent, out: &mut Vec<Action>) {
        match event {
            // Typing takes every key, before the bindings see any of them.
            PlatformEvent::KeyDown { key, repeat, modifiers } if self.typing => {
                let _ = (repeat, modifiers);
                match key {
                    Key::Escape => {
                        self.typing = false;
                        out.push(Action::FinderCancel);
                    }
                    Key::Enter => {
                        self.typing = false;
                        out.push(Action::FinderAccept);
                    }
                    Key::Backspace => out.push(Action::FinderBackspace),
                    Key::Letter(c) => out.push(Action::FinderType(c)),
                    Key::Digit(d) => {
                        out.push(Action::FinderType(char::from(b'0' + (d % 10))));
                    }
                    _ => {}
                }
            }
            // A slide number after `g` takes its digits, its `.` and the keys
            // that end it before the bindings see them: the digits would seek
            // the video. Any other key closes it and does nothing else, so a
            // number started by mistake costs one key rather than two things.
            PlatformEvent::KeyDown { key, repeat, .. } if self.going => {
                if repeat {
                    return;
                }
                match key {
                    Key::Digit(d) => out.push(Action::GoToType(char::from(b'0' + (d % 10)))),
                    Key::Period => out.push(Action::GoToType('.')),
                    Key::Backspace => out.push(Action::GoToBackspace),
                    Key::Enter => {
                        self.going = false;
                        out.push(Action::GoToAccept);
                    }
                    _ => {
                        self.going = false;
                        out.push(Action::GoToCancel);
                    }
                }
            }
            PlatformEvent::KeyDown { key, repeat, modifiers } => {
                // A sequence in progress takes the key first. Auto-repeat never
                // completes one: holding `g` down should not walk to the first
                // slide over and over.
                // Not a sequence after all falls through: the key still means
                // whatever it means on its own.
                if let Some(first) = self.pending.take()
                    && !repeat
                    && let Some(action) = self.bindings.chord_for(first, key, modifiers)
                {
                    // `g` and a digit: the rest of the number is typed, too.
                    if matches!(action, Action::GoToType(_)) {
                        self.going = true;
                    }
                    out.push(action.clone());
                    return;
                }
                // Something is selected, so an arrow moves it (§58b). Before
                // the table, which says an arrow steps through the talk: with a
                // thing lit up and waiting, that is not what the key is being
                // pressed for. Control and alt keep what they mean.
                if self.selected
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && let Some(action) = self.nudge_by(key, modifiers.shift)
                {
                    out.push(action);
                    return;
                }
                if let Some(action) = self.bindings.action_for(key, modifiers) {
                    if !repeat || action.repeats_on_hold() {
                        if *action == Action::OpenFinder {
                            self.typing = true;
                        }
                        out.push(action.clone());
                    }
                } else if self.bindings.starts_chord(key, modifiers) {
                    if !repeat {
                        self.pending = Some(key);
                        self.waited = 0.0;
                    }
                } else if let Some(action) = self.arrow_nudge(key, modifiers) {
                    out.push(action);
                } else if let Some(action) = self.arrow_pan(key, modifiers) {
                    out.push(action);
                }
            }

            PlatformEvent::MouseMoved { x, y } => {
                let to = self.to_viewport(x, y);
                let previous = self.pointer;
                self.pointer = to;
                match &mut self.drag {
                    Some(drag) => {
                        if !drag.moved && far_enough(drag.origin, to, self.bindings.click_slack) {
                            drag.moved = true;
                        }
                        if drag.moved {
                            // The camera moves opposite the cursor, so that the
                            // world stays under the hand that is dragging it.
                            out.push(Action::PanBy {
                                dx: drag.last.x - to.x,
                                dy: drag.last.y - to.y,
                                // Where the hand is, so a drag inside a pane
                                // moves that pane (§19b).
                                at: Some(to),
                            });
                            // And, while arranging, the same movement as a
                            // drag of whatever the press took hold of. Both,
                            // because only the session knows whether it took
                            // anything: it moves the thing if it did and pans
                            // if it did not. After the pan, so that a session
                            // holding something has been told where the hand
                            // is before it is told to bring the thing there.
                            if self.holding {
                                out.push(Action::DragTo(to));
                            }
                        }
                        drag.last = to;
                    }
                    None => {
                        if to != previous {
                            if self.measuring {
                                out.push(Action::MeasureTo(to));
                            }
                            out.push(Action::Pointer(to));
                        }
                    }
                }
            }

            PlatformEvent::MouseInput { button, pressed, x, y } => {
                let at = self.to_viewport(x, y);
                self.pointer = at;
                // "Cleared by whatever comes next" includes the mouse: a `g`
                // followed by a click is a `g` that meant nothing, and leaving
                // it pending would make the next `g` fire `gg`.
                self.pending = None;
                if button == self.bindings.measure_button {
                    if pressed {
                        self.measuring = true;
                        out.push(Action::MeasureFrom(at));
                    } else {
                        // Released, and the measurement stays: reading a number
                        // off the screen and typing it takes longer than a
                        // mouse button can politely be held. The guides do not:
                        // they were an aid to the aiming.
                        self.measuring = false;
                        out.push(Action::ClearGuides);
                    }
                    return;
                }
                let drags = button == self.bindings.drag_button;
                if !drags && button != self.bindings.pan_button {
                    return;
                }

                if pressed {
                    // One drag at a time. A second button going down while the
                    // first is held is a hand shifting its grip, and starting
                    // again from there would jump whatever the first had.
                    if self.drag.is_some() {
                        return;
                    }
                    self.drag = Some(Drag { button, origin: at, last: at, moved: false });
                    // While arranging, the drag button offers the session what
                    // is under it. The other button never does: it is the way
                    // to pan across a slide that is all things.
                    if drags && self.arranging {
                        self.holding = true;
                        out.push(Action::Grab(at));
                    }
                } else if self.drag.is_some_and(|drag| drag.button == button)
                    && let Some(drag) = self.drag.take()
                {
                    // Let go before the click is told, so that a session about
                    // to decide what a click selects is no longer holding what
                    // the press took.
                    if std::mem::take(&mut self.holding) {
                        out.push(Action::Drop);
                    }
                    // A press that never travelled is a click, and a click is
                    // how a link is followed (§13) -- and, while arranging, how
                    // a thing is chosen. Only the drag button's: the other one
                    // pans and means nothing else.
                    if !drag.moved && drags {
                        out.push(Action::Activate(at));
                    }
                }
            }

            PlatformEvent::MouseWheel { delta, modifiers } => {
                // The wheel is something that comes next, as a click is.
                self.pending = None;
                let factor = self.bindings.zoom_per_notch.powf(f64::from(delta));
                if factor.is_finite() && factor > 0.0 {
                    let at = self.pointer;
                    // Control means "the slide, not what is under the pointer".
                    //
                    // This way round rather than the other because the common
                    // gesture must be the unmodified one: during a talk the
                    // wheel is over the data and the presenter wants to go
                    // closer to it, and pulling back to the whole slide is the
                    // occasional thing. Inverting it is one line here.
                    out.push(if modifiers.ctrl {
                        Action::ZoomSlideBy { factor, at }
                    } else if modifiers.shift {
                        // Shift scrubs a blend (§19c). Beside control rather
                        // than instead of it: the two are the two things that
                        // are not "closer to this", and control was here first,
                        // so control-shift keeps meaning what it meant.
                        Action::BlendBy { notches: f64::from(delta), at }
                    } else {
                        Action::ZoomBy { factor, at }
                    });
                }
            }

            // A tilt wheel pans sideways, by the same step an arrow key uses:
            // it is the same intention arriving on different hardware, and a
            // presenter who tilts twice should travel twice as far as one who
            // pressed the key once.
            PlatformEvent::MouseHWheel { delta } => {
                self.pending = None;
                let step = self.bindings.key_pan_step * f64::from(delta);
                if step.to_pt().is_finite() && step != Abs::ZERO {
                    // No position: like the arrow keys, this is a gesture about
                    // the slide rather than about the window under the hand.
                    out.push(Action::PanBy { dx: step, dy: Abs::ZERO, at: None });
                }
            }

            // The mouse was taken away mid-gesture, so no button-up is coming.
            // The same clearing focus loss does, and for the same reason: a drag
            // left held would pan the camera on the next movement with nothing
            // held down. Told to the session as well, because it is the session
            // that is holding an object.
            PlatformEvent::PointerLost => {
                self.drag = None;
                if self.holding {
                    self.holding = false;
                    out.push(Action::Drop);
                }
                if self.measuring {
                    self.measuring = false;
                    out.push(Action::ClearGuides);
                }
            }

            // The pointer has gone. Only without a drag: a drag that leaves the
            // window is still the drag, and the window keeps the mouse for it.
            PlatformEvent::PointerLeft => {
                if self.drag.is_none() {
                    out.push(Action::PointerLeft);
                }
            }

            PlatformEvent::FocusChanged { focused } => {
                self.focused = focused;
                // A drag whose release happened over another window would
                // otherwise stay held for ever, and the next movement of the
                // mouse would drag the camera with no button down.
                if !focused {
                    self.drag = None;
                    // Each of these is something the *session* is holding as
                    // well, so each is told, exactly as `PointerLost` tells
                    // it. Clearing them here in silence left the session's
                    // half standing: a search box still on the slide that
                    // Escape no longer closed, because the keys had stopped
                    // going to it; the lines a drag had snapped to; an object
                    // still in the hand. And whichever of this and the lost
                    // capture arrived second found the flags already down and
                    // said nothing either.
                    if std::mem::take(&mut self.measuring) {
                        out.push(Action::ClearGuides);
                    }
                    if std::mem::take(&mut self.holding) {
                        out.push(Action::Drop);
                    }
                    // Or the next key after coming back would vanish into a
                    // field nobody can see.
                    if std::mem::take(&mut self.typing) {
                        out.push(Action::FinderCancel);
                    }
                    // Likewise a slide number half typed.
                    if std::mem::take(&mut self.going) {
                        out.push(Action::GoToCancel);
                    }
                    // And half a sequence typed at a window that then went
                    // away is not waiting for its other half.
                    self.pending = None;
                    // Nor is a key held to hide the crosses still held, as far
                    // as this window will ever hear: alt-tab is alt, held, and
                    // its release goes to the window it chose.
                    if std::mem::take(&mut self.hiding_twins) {
                        out.push(Action::HideTwins(false));
                    }
                }
            }

            // A modifier alone (§25's crosses): holding the one that hides
            // them hides them, and letting go brings them back, whatever the
            // pointer is doing. Nothing else here reads a modifier until a key
            // or the wheel carries it, and a two-key sequence in progress is
            // left waiting -- a modifier is not the key that comes next.
            PlatformEvent::ModifiersChanged { modifiers } => {
                let hide = modifiers.any_of(self.bindings.hide_twins_with);
                if hide != self.hiding_twins {
                    self.hiding_twins = hide;
                    out.push(Action::HideTwins(hide));
                }
            }

            PlatformEvent::CloseRequested => out.push(Action::Quit),

            // Size and DPI change what a pixel means, but the caller owns the
            // viewport; it calls set_scale. Nothing semantic happens here.
            PlatformEvent::Resized { .. }
            | PlatformEvent::DpiChanged { .. }
            | PlatformEvent::KeyUp { .. } => {}
        }
    }

    /// Arrow keys with control held pan the camera.
    ///
    /// Not in the default table because the step is a length, and a table of
    /// key-to-action cannot carry one without every entry paying for it.
    /// Consulted only when the table has nothing to say.
    fn arrow_pan(&self, key: Key, modifiers: Modifiers) -> Option<Action> {
        if !modifiers.ctrl {
            return None;
        }
        let step = self.bindings.key_pan_step;
        let (dx, dy) = match key {
            Key::Left => (-step, Abs::ZERO),
            Key::Right => (step, Abs::ZERO),
            Key::Up => (Abs::ZERO, -step),
            Key::Down => (Abs::ZERO, step),
            _ => return None,
        };
        // No position: a key is not a hand, and a pan the keyboard asked for
        // moves the slide however the mouse happens to be resting (§19b).
        Some(Action::PanBy { dx, dy, at: None })
    }

    /// Arrow keys with alt held nudge whatever the overlay is pointing at.
    ///
    /// Alt rather than control, which already pans, and rather than the bare
    /// arrows, which advance the talk — a presenter reaching for the next slide
    /// must never move a figure instead.
    ///
    /// Not in the default table for the same reason panning is not: the step is
    /// a length, and a table of key-to-action cannot carry one without every
    /// entry paying for it. Consulted before panning, because alt and control
    /// are different keys and only one of them can be held by accident while
    /// the other is meant.
    fn arrow_nudge(&self, key: Key, modifiers: Modifiers) -> Option<Action> {
        if !modifiers.alt {
            return None;
        }
        self.nudge_by(key, modifiers.shift)
    }

    /// The nudge an arrow key is, by the fine step or the ordinary one.
    fn nudge_by(&self, key: Key, fine: bool) -> Option<Action> {
        let step = if fine { self.bindings.key_nudge_fine } else { self.bindings.key_nudge_step };
        let (dx, dy) = match key {
            Key::Left => (-step, Abs::ZERO),
            Key::Right => (step, Abs::ZERO),
            Key::Up => (Abs::ZERO, -step),
            Key::Down => (Abs::ZERO, step),
            _ => return None,
        };
        Some(Action::NudgeBy { dx, dy })
    }

    /// Physical pixels to viewport units.
    fn to_viewport(&self, x: i32, y: i32) -> Point {
        Point::new(
            Abs::pt((f64::from(x) - self.origin.0) / self.scale),
            Abs::pt((f64::from(y) - self.origin.1) / self.scale),
        )
    }
}

/// What to call an event in the input log, or `None` for one not worth logging.
///
/// Resizes and DPI changes are left out: they are the window's business rather
/// than the presenter's, they arrive in bursts while a window is dragged, and
/// nobody has ever wondered why one did not fire.
fn describe(event: &PlatformEvent) -> Option<String> {
    Some(match event {
        PlatformEvent::KeyDown { key, repeat, modifiers } => {
            let shift = if modifiers.shift { "shift-" } else { "" };
            let ctrl = if modifiers.ctrl { "ctrl-" } else { "" };
            // Alt too, or a nudge that went nowhere reads in the log as a bare
            // arrow that failed to advance the talk, which is a different and
            // much more alarming bug.
            let alt = if modifiers.alt { "alt-" } else { "" };
            let held = if *repeat { " (held)" } else { "" };
            format!("{ctrl}{alt}{shift}{key}{held}")
        }
        PlatformEvent::MouseInput { button, pressed, .. } => {
            // The variant's own name, lower-cased, so a new button needs no
            // second table here to be legible.
            format!(
                "{} {}",
                format!("{button:?}").to_lowercase(),
                if *pressed { "down" } else { "up" }
            )
        }
        PlatformEvent::MouseMoved { .. } => "mouse".to_string(),
        PlatformEvent::MouseWheel { modifiers, .. } => match (modifiers.ctrl, modifiers.shift) {
            (true, _) => "ctrl-wheel".to_string(),
            (false, true) => "shift-wheel".to_string(),
            (false, false) => "wheel".to_string(),
        },
        // Named for the gesture rather than the message: nobody tilting a
        // wheel thinks of it as a horizontal wheel event.
        PlatformEvent::MouseHWheel { .. } => "wheel sideways".to_string(),
        PlatformEvent::PointerLost => "mouse taken away".to_string(),
        PlatformEvent::PointerLeft => "mouse left the window".to_string(),
        PlatformEvent::CloseRequested => "window closed".to_string(),
        PlatformEvent::FocusChanged { focused } => {
            format!("focus {}", if *focused { "gained" } else { "lost" })
        }
        // Which are held after the change, which says which way it went.
        PlatformEvent::ModifiersChanged { modifiers } if modifiers.is_none() => {
            "modifiers let go".to_string()
        }
        PlatformEvent::ModifiersChanged { modifiers } => {
            let held: Vec<&str> =
                [(modifiers.ctrl, "ctrl"), (modifiers.alt, "alt"), (modifiers.shift, "shift")]
                    .into_iter()
                    .filter_map(|(on, name)| on.then_some(name))
                    .collect();
            format!("{} held", held.join("-"))
        }
        PlatformEvent::Resized { .. } | PlatformEvent::DpiChanged { .. } => return None,
        PlatformEvent::KeyUp { .. } => return None,
    })
}

/// An action's name without its fields.
///
/// From `Debug`, so it is the variant's own name and cannot drift from it the
/// way a hand-written table would. The fields are dropped because a log of
/// `PanBy { dx: Abs(1.7), dy: Abs(0.0) }` is a log nobody reads.
fn short_name(action: &Action) -> String {
    let full = format!("{action:?}");
    let end = full.find([' ', '(', '{']).unwrap_or(full.len());
    full[..end].to_string()
}

/// Whether two points are more than `slack` apart, measured on the longer axis.
fn far_enough(a: Point, b: Point, slack: Abs) -> bool {
    (b.x - a.x).abs() > slack || (b.y - a.y).abs() > slack
}
