//! What the user asked the presentation to do, independent of how they asked.
//!
//! §22 requires that input be mapped to semantic actions rather than handled
//! inside the frame loop. This module is the vocabulary; [`crate::input`] is
//! the mapping and [`crate::control`] applies the camera half of it.
//!
//! Two properties are deliberate.
//!
//! **Actions carry viewport coordinates, never pixels.** A wheel notch over the
//! same part of the slide means the same thing on a 1080p laptop and a 4K
//! projector, so the device scale is divided out once, at the edge, rather than
//! being threaded through everything downstream (§32).
//!
//! **Nothing here names a key, a button or a window.** The same action can
//! arrive from the keyboard, the mouse, a presenter remote, a script or a test,
//! and none of the code that acts on it can tell which.

use stage_core::{Abs, Name, Point};

/// A semantic presentation command.
///
/// Not `Copy`: [`Action::FocusOn`] carries a [`Name`]. A camera target is named
/// rather than held as a `NodeId` on purpose. A `NodeId` is valid only within
/// one compilation, so a binding or a script that targeted one would silently
/// point at a different object after a reload, which §17 exists to prevent.
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    /// Move forward one step: the next state of this slide, or the next slide
    /// if this one has no more states.
    ///
    /// This is the primary navigation action, and the one a presenter's remote
    /// sends. §20 treats a slide's states and the deck's slides as one
    /// sequence, so the caller decides where a slide ends, not the binding.
    Advance,
    /// Move back one step, the mirror of [`Action::Advance`].
    Retreat,
    /// Skip to the start of the next slide, whatever states remain here.
    NextSlide,
    /// Skip back to the start of the previous slide.
    PreviousSlide,
    /// Jump to the first slide.
    FirstSlide,
    /// Jump to the last slide.
    LastSlide,
    /// Jump to a slide by its zero-based index.
    GoToSlide(usize),
    /// Go back to where the last link within the deck was followed from: the
    /// same slide, at the same step (§13).
    ///
    /// The other half of a link that leads within the deck. A citation followed
    /// to the references at the end of a talk is a detour, and without a way
    /// back it costs the presenter every slide in between, pressed through in
    /// front of the room. Links followed one after another come back one at a
    /// time, most recent first, as a browser's back button does.
    JumpBack,
    /// A digit, or the `.` before a step, of a slide number typed after `g`:
    /// `g12` then enter goes to slide 12, `g12.3` to its third step. The first
    /// one opens the prompt, which shows the number as it is typed.
    ///
    /// vim's `12G`, but with the count after the `g`: the digits on their own
    /// are the video's (`SeekVideo`), and taking them back would be a key a
    /// presenter already knows doing something else (the user, 18 Nov 2026:
    /// "I often know exactly what slide I want to go to, but I end up having
    /// to click my way through a dozen to get there").
    GoToType(char),
    /// Takes the last character of the number back; with none left, closes
    /// the prompt.
    GoToBackspace,
    /// Goes to the slide and step typed, remembering where it came from so
    /// that [`Action::JumpBack`] (ctrl-O) comes back, and closes the prompt.
    GoToAccept,
    /// Closes the prompt and stays.
    GoToCancel,

    /// Magnify by a factor about a point in viewport coordinates.
    ///
    /// The world point under `at` stays under `at`, which is what makes wheel
    /// zoom feel attached to the cursor rather than to the window.
    ZoomBy {
        /// The magnification to apply; above 1 moves closer.
        factor: f64,
        /// The viewport point to hold fixed.
        at: Point,
    },
    /// Magnify the **slide** about a point, ignoring any pane under it.
    ///
    /// [`Action::ZoomBy`] goes to whatever is under the pointer, which for a
    /// deck whose panes fill the screen (§19b) is always a pane — leaving no
    /// way to pull back and see the slide. This is that way, and it is a
    /// separate *action* rather than a flag because the two are different
    /// intentions: "closer to this data" and "show me the whole slide" are the
    /// questions a presenter is asking, and §22 asks input to be mapped to what
    /// was meant rather than to which button produced it.
    ZoomSlideBy {
        /// The magnification to apply; above 1 moves closer.
        factor: f64,
        /// The viewport point to hold fixed.
        at: Point,
    },
    /// Scrub a blend's mix by a number of wheel notches (§19c).
    ///
    /// Not a camera action: nothing about it moves the view, and it is not
    /// routed to a pane. It goes to the blend under `at`, or — failing that —
    /// to the only blend on the slide, so a presenter reaching for the wheel to
    /// dissolve the one map in front of them need not aim first.
    ///
    /// Notches rather than a mix, for the reason [`Action::ZoomBy`] carries a
    /// factor rather than a zoom: the gesture says *how much more*, and what
    /// that lands on depends on where the blend already is — which the binding
    /// does not know and must not have to.
    BlendBy {
        /// How many notches, forward through the stack when positive.
        notches: f64,
        /// The viewport point the hand is over.
        at: Point,
    },
    /// Magnify about the middle of the viewport.
    ///
    /// Separate from [`Action::ZoomBy`] because a key has no pointer to zoom
    /// toward. The middle is the only place a keyboard can mean, and it is
    /// where a presenter is looking.
    ZoomView {
        /// The magnification to apply; above 1 moves closer.
        factor: f64,
    },
    /// Move the camera by a delta in viewport coordinates.
    ///
    /// This is the *camera's* movement, not the cursor's. A drag that pulls the
    /// content rightwards moves the camera left, so the input layer negates the
    /// cursor delta before emitting this.
    PanBy {
        /// Horizontal movement of the camera.
        dx: Abs,
        /// Vertical movement of the camera.
        dy: Abs,
        /// Where the hand was, if a hand produced it.
        ///
        /// A pane is chosen by where the pointer is (§19b), so an action with
        /// no position has nothing to choose with and belongs to the slide as
        /// a whole. A drag carries the point it is dragging from; a
        /// control-arrow pan carries `None`, and must, or a presenter whose
        /// mouse happens to be resting over a window would pan that window
        /// from the keyboard instead of the slide.
        at: Option<Point>,
    },
    /// Return to viewing the whole slide.
    ResetCamera,
    /// Frame a named object, letting the engine derive the transform (§19).
    FocusOn(Name),
    /// Frame the next named object on this slide, in document order.
    ///
    /// The presenter-facing form of [`Action::FocusOn`]: a key binding cannot
    /// carry a name, and a talk should not need one binding per figure. Which
    /// name this resolves to depends on the slide, so it is resolved where the
    /// slide is known rather than in the binding table.
    FocusNext,
    /// Frame the previous named object on this slide.
    FocusPrevious,

    /// The pointer moved to a viewport point, with no button held.
    ///
    /// Emitted so that hover feedback and link hit testing can happen without
    /// the frame loop reading the mouse itself.
    Pointer(Point),
    /// The pointer left the window with no button held.
    ///
    /// What is drawn from where the pointer is -- the crosses on plots looked
    /// into together (§25) -- goes with it. The last place it was is kept, for
    /// the light (§18b) to come back to.
    PointerLeft,
    /// The crosses that twin the pointer on plots joined to the one under it
    /// (§25) are hidden (`true`) or drawn again (`false`).
    ///
    /// Sent when the key that hides them goes down and when it comes up
    /// (`Bindings::hide_twins_with`, alt): a presenter who wants the room to
    /// see one place, not four, holds it and points. The pointer itself is
    /// untouched -- still the system's crosshair over the plot, so the one
    /// cross left is the precise one -- and so is every gesture.
    HideTwins(bool),
    /// The user clicked at a viewport point without dragging.
    Activate(Point),

    /// Begin arranging the slide by hand, or stop (§58b).
    ///
    /// The switch every gesture below is behind. Nothing on a slide can be
    /// moved until this has been asked for, which is the reverse of how it
    /// was: taking hold of a figure used to be possible in any window that had
    /// not been started with `--present`, and a talk given without the flag
    /// was a talk in which a stray button moved a figure. A mode has to be
    /// entered, it says that it is on for as long as it is, and it is what
    /// makes it safe for the *left* button -- the one a hand reaches for -- to
    /// mean "move this" at all.
    ToggleArrange,
    /// Take hold of the placed thing at a point, in viewport units.
    ///
    /// Direct manipulation, and the reason the rest of the overlay exists:
    /// finding the right offset by typing a number, rebuilding and looking is
    /// slow enough that people stop doing it and settle for nearly right. Drag
    /// the thing instead, and read the number off.
    ///
    /// The deck is *not* edited — it is a Rust program and its text is the
    /// truth. What moves is the scene, until the deck is rebuilt, and what
    /// comes out is the list of lines to change.
    ///
    /// Does nothing but say so unless the slide is being arranged.
    Grab(Point),
    /// Move whatever is held to a point, in viewport units.
    DragTo(Point),
    /// Let go.
    Drop,
    /// Take back the last thing a hand did to the slide: one drag, or one run
    /// of nudges on one thing.
    ///
    /// The step back that [`Action::Release`] is not. Putting *everything*
    /// back was the only way to recover from a drag that went wrong, which
    /// made the third move of a sitting cost the first two.
    Undo,
    /// Put every moved object back where the deck put it.
    Release,
    /// Start looking for a named object anywhere in the deck.
    ///
    /// §58's console, shaped by what only a console can do. Every other key
    /// works on the slide in front of you; this answers *where is `ternary`?*
    /// across forty slides, which is a question whose answer is a list.
    OpenFinder,
    /// A character typed into the finder.
    FinderType(char),
    /// Rub out the last character typed.
    FinderBackspace,
    /// Go to the first thing found.
    FinderAccept,
    /// Give up looking.
    FinderCancel,
    /// Move whatever the overlay is pointing at by a small, exact step.
    ///
    /// The complement to dragging. A drag chooses a position with a hand, which
    /// is right for "somewhere over there" and hopeless for "a tenth of an inch
    /// left" — and a tenth of an inch is most of what moving a thing on a slide
    /// actually is. Same machinery underneath: it lands in the same list of
    /// moves that `y` reports and `u` takes back, so a nudge and a drag are one
    /// gesture as far as everything downstream is concerned.
    NudgeBy {
        /// How far to the right, negative for left.
        dx: Abs,
        /// How far down, negative for up.
        dy: Abs,
    },
    /// Show or hide the inch grid.
    ///
    /// §4.2 makes absolute placement a primary feature rather than an escape
    /// hatch, and every offset in a deck is written in inches from an anchor.
    /// The grid is that coordinate system, drawn: it turns "about a third of
    /// the way across" into "six inches", without measuring anything.
    ToggleGrid,
    /// Show or hide the full scene report for whatever is under the pointer.
    ///
    /// §58 asks for a scene inspector. `<deck> inspect` has answered the same
    /// questions from a shell for a while, but not while the thing is on
    /// screen and not about the object being *looked at* — which is when the
    /// question "why is this here?" is actually asked (§41).
    Inspect,
    /// Copy every object moved this session, with the line that wrote each.
    ///
    /// Nudging one thing and rebuilding is the small loop; nudging three and
    /// then rebuilding once is the loop people are actually in, and copying
    /// them one at a time means going back to the window twice more.
    YankAll,
    /// Copy what is under the pointer, as a line of Rust.
    ///
    /// The last step of the overlay's job. Being *shown*
    /// `place(Top + Right).at(inches(-0.90), inches(2.00))` is most of the way
    /// there, but a number read off a screen and retyped is a number that can
    /// be retyped wrong — and the whole point of showing the expression is that
    /// it is exact.
    Yank,
    /// Begin measuring from a point in viewport units.
    ///
    /// The other half of what the bounds overlay does. The arrows there say
    /// what offset an author *wrote*; this says what offset they *want*, which
    /// is otherwise a matter of guessing a number, rebuilding, and looking
    /// again.
    MeasureFrom(Point),
    /// Move the far end of a measurement, in viewport units.
    MeasureTo(Point),
    /// Forget the measurement.
    ClearMeasure,
    /// Take down the alignment guides a gesture was showing.
    ///
    /// Sent when a measuring drag ends, the way [`Action::Drop`] ends a move:
    /// the guides belong to the hand, and one left on screen afterwards would
    /// be a line nobody can get rid of.
    ClearGuides,
    /// Show or hide the list of keys.
    ///
    /// The one binding worth having even if nothing else is discoverable, and
    /// the reason it exists: a presenter who does not know the reset key cannot
    /// use it, and reading the source is not an answer.
    ToggleHelp,
    /// Show or hide the developer overlay (§58).
    ToggleDebug,
    /// Outline every named object on the slide, with its name (§41, §58).
    ///
    /// An authoring aid rather than a presenting one. §41 asks that a developer
    /// be able to ask "why is this object here?"; the first half of that answer
    /// is *where* it is, and a tag is invisible until something goes wrong with
    /// it.
    ToggleBounds,
    /// Enter or leave fullscreen.
    ToggleFullscreen,
    /// Play a paused video on this slide, or pause a playing one (§26).
    ///
    /// The whole slide rather than one video: a key press cannot carry a name,
    /// and a slide with two clips wants them together.
    ToggleVideo,
    /// Send every video on this slide back to its first frame, and to the
    /// speed the deck gave it.
    RewindVideo,
    /// Move every video on this slide by whole frames, and stop it there.
    ///
    /// Negative is backwards. A scientific film is something a presenter stops
    /// and points at, and the frame they want is rarely the one playback
    /// happened to pause on.
    StepVideo {
        /// How many frames, forwards if positive.
        frames: i32,
    },
    /// Jump every video on this slide by an amount of time, playing or not.
    SkipVideo {
        /// How many seconds, forwards if positive.
        seconds: f64,
    },
    /// Jump every video on this slide to a fraction of the way through.
    ///
    /// A fraction rather than a time because a key press cannot carry a time,
    /// and "about two thirds in" is how a presenter remembers where the
    /// interesting part is.
    SeekVideo {
        /// 0 is the start and 1 the end.
        fraction: f64,
    },
    /// Run every video on this slide faster or slower.
    ScaleVideoSpeed {
        /// What to multiply the speed by.
        factor: f64,
    },
    /// Choose which of the slide's dimensions is matched to the window.
    ///
    /// See [`crate::fit`]: a fact about the window rather than about the
    /// camera, so it is not a camera action and a reset does not undo it.
    FitSlide(crate::fit::Fit),
    /// Keep the camera where it is when the slide changes, or stop doing so.
    ///
    /// On, which is how a talk opens unless the deck says otherwise, a slide
    /// opens where the presenter left the last one: dragged aside or zoomed
    /// into, it stays so until Escape, and slides that are the same figure in
    /// different states compare corner for corner. Off, every slide opens
    /// framed whole.
    ToggleKeepView,
    /// Put the screen in shadow around the pointer, or take the shadow away.
    ///
    /// The camera says where a room is looking; this says which part of it is
    /// meant (§18b). A layer over the view rather than a kind of zoom: nothing
    /// about the camera changes, and while the light is on the bare wheel
    /// stops being the view's and sizes the light instead -- so the zoom a
    /// presenter has found is the one thing a hand cannot knock.
    ///
    /// For giving a talk, not for building one, which is why it is not with
    /// the overlays in [`Action::is_authoring`]: this is the one thing drawn
    /// over a slide that is *meant* for the audience.
    ToggleSpotlight,
    /// Leave the presentation.
    Quit,
}

impl Action {
    /// Whether this action is for building a deck rather than for giving a
    /// talk.
    ///
    /// # Why this distinction is worth a method
    ///
    /// Most of what this runtime can do exists for the person *writing* the
    /// deck: outline the named objects, drag one and read its offset back,
    /// measure between two points, inspect what is under the pointer, ask where
    /// `ternary` is across forty slides. Every one of them earns its key while
    /// the deck is being made.
    ///
    /// In front of an audience they are all hazards, and they are hazards in
    /// the same specific way: **nothing about them is undoable by a presenter
    /// who did not mean to do it.** A stray `b` puts labelled boxes over the
    /// slide; a stray `g` rules it with a grid; a mis-hit drag *moves a figure*
    /// and leaves it moved. Somebody standing in front of a room does not
    /// debug this. They lose their place, and everyone watches them do it.
    ///
    /// So `present` mode (§22's action abstraction, which is what makes this a
    /// filter rather than a scatter of `if`s) removes them, in two places that
    /// must agree — the bindings, so the key does nothing and the help list
    /// stops mentioning it, and the actions themselves, because a drag arrives
    /// from the mouse without passing a binding. This method is the one place
    /// that decides, so those two cannot drift.
    ///
    /// **Navigating, the camera, links, video, fullscreen, help and quitting
    /// are not authoring** and stay. A talk is not safer for being unable to
    /// zoom into a figure; it is the reason the camera exists (§18). Help stays
    /// for the reason it was added: a presenter who does not know the reset key
    /// cannot use it.
    #[must_use]
    pub fn is_authoring(&self) -> bool {
        match self {
            // Direct manipulation. The worst of them, because it changes the
            // slide and the change persists until the deck is reopened -- and
            // the mode that all of it is behind, which must not be reachable
            // from in front of a room either.
            Self::ToggleArrange
            | Self::Undo
            | Self::Grab(_)
            | Self::DragTo(_)
            | Self::Drop
            | Self::Release
            | Self::NudgeBy { .. }
            // Reading numbers back out, which is the other half of moving.
            | Self::Yank
            | Self::YankAll
            | Self::MeasureFrom(_)
            | Self::MeasureTo(_)
            | Self::ClearMeasure
            | Self::ClearGuides
            // Asking the runtime about itself.
            | Self::Inspect
            | Self::ToggleDebug
            | Self::ToggleBounds
            | Self::ToggleGrid
            // Typing a query at a machine while a room waits.
            | Self::OpenFinder
            | Self::FinderType(_)
            | Self::FinderBackspace
            | Self::FinderAccept
            | Self::FinderCancel => true,

            // Listed rather than caught by a wildcard, so that adding an action
            // is a decision about this and not an accident of where it landed
            // in the enum.
            Self::Advance
            | Self::Retreat
            | Self::NextSlide
            | Self::PreviousSlide
            | Self::FirstSlide
            | Self::LastSlide
            | Self::GoToSlide(_)
            | Self::JumpBack
            // A slide number typed in front of a room is navigation, which is
            // exactly what a talk is for -- unlike the finder's names.
            | Self::GoToType(_)
            | Self::GoToBackspace
            | Self::GoToAccept
            | Self::GoToCancel
            | Self::ZoomBy { .. }
                | Self::ZoomSlideBy { .. }
            | Self::ZoomView { .. }
            | Self::BlendBy { .. }
            | Self::PanBy { .. }
            | Self::ResetCamera
            | Self::FocusOn(_)
            | Self::FocusNext
            | Self::FocusPrevious
            | Self::Pointer(_)
            | Self::PointerLeft
            | Self::HideTwins(_)
            | Self::Activate(_)
            | Self::ToggleHelp
            | Self::ToggleFullscreen
            | Self::ToggleVideo
            | Self::RewindVideo
            | Self::StepVideo { .. }
            | Self::SkipVideo { .. }
            | Self::SeekVideo { .. }
            | Self::ScaleVideoSpeed { .. }
            | Self::FitSlide(_)
            | Self::ToggleKeepView
            | Self::ToggleSpotlight
            | Self::Quit => false,
        }
    }

    /// Whether holding the key down should repeat this action.
    ///
    /// Navigation should: a presenter holding the right arrow expects to move
    /// through the deck. Anything that toggles should not, because auto-repeat
    /// would flicker it dozens of times a second. Camera moves from the
    /// keyboard repeat, which is how held-arrow panning works at all.
    pub fn repeats_on_hold(&self) -> bool {
        !matches!(
            self,
            Self::ToggleGrid
                | Self::OpenFinder
                | Self::FinderType(_)
                | Self::FinderBackspace
                | Self::FinderAccept
                | Self::FinderCancel
                | Self::Inspect
                | Self::ToggleArrange
                | Self::Grab(_)
                | Self::DragTo(_)
                | Self::Drop
                | Self::Release
                | Self::Yank
                | Self::MeasureFrom(_)
                | Self::MeasureTo(_)
                | Self::ClearMeasure
                | Self::ClearGuides
                | Self::ToggleHelp
                | Self::ToggleDebug
                | Self::ToggleBounds
                | Self::ToggleFullscreen
                | Self::Quit
                | Self::Activate(_)
                // One press, one detour undone: held, it would run back
                // through every link followed this talk.
                | Self::JumpBack
                // A held digit is not a number anybody meant, and a held enter
                // would go there again and again.
                | Self::GoToType(_)
                | Self::GoToBackspace
                | Self::GoToAccept
                | Self::GoToCancel
                | Self::ToggleVideo
                | Self::RewindVideo
                // Stepping and skipping repeat -- holding the key walks
                // through the film -- but a held key must not run the speed
                // to its limit, or land on the same tenth thirty times.
                | Self::SeekVideo { .. }
                | Self::ScaleVideoSpeed { .. }
                | Self::FitSlide(_)
                | Self::ToggleKeepView
                | Self::ToggleSpotlight
        )
    }

    /// Whether this action asks the camera to move rather than the deck.
    ///
    /// [`Action::FocusNext`] and [`Action::FocusPrevious`] count, even though
    /// `control::apply` cannot serve them: resolving "next" needs the slide,
    /// which `control` deliberately does not have. The session turns them into
    /// a [`Action::FocusOn`] first.
    ///
    /// The two are dispatched separately: a camera action never changes which
    /// slide is showing, and a navigation action never quietly moves the
    /// camera. Keeping the split explicit is what allows a state to carry its
    /// own camera (§20) without the two fighting each other.
    pub fn is_camera(&self) -> bool {
        matches!(
            self,
            Self::ZoomBy { .. }
                | Self::ZoomSlideBy { .. }
                | Self::ZoomView { .. }
                | Self::PanBy { .. }
                | Self::ResetCamera
                | Self::FocusOn(_)
                | Self::FocusNext
                | Self::FocusPrevious
        )
    }
}
