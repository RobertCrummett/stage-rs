//! Platform events, and the pure translation from raw window messages.
//!
//! AGENTS.md §22 says input must map to *semantic* presentation actions and
//! that interaction behaviour must not be hard-coded into the rendering loop.
//! This module is the first half of that: raw messages become a
//! platform-neutral [`PlatformEvent`], and nothing here knows what a slide is.
//! Mapping events onto actions like "next slide" happens above, in
//! `stage-runtime`.
//!
//! # Why translation is a free function
//!
//! [`translate`] takes the four integers a window procedure receives and
//! returns an event. It touches no operating-system state and creates no
//! window, so **the entire message-translation layer is unit-testable
//! headlessly** — which matters because this is the first crate permitted
//! `unsafe`, and the fewer decisions made inside the `unsafe` boundary the
//! better.
//!
//! # Coordinates
//!
//! Every position here is in **physical pixels**, not logical units. ADR-0002
//! requires the conversion to logical space to happen exactly once, in the
//! camera/viewport transform, so the platform layer deliberately does not
//! depend on `Abs`.

use crate::sys;

/// A keyboard key, identified by role rather than by scancode.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    /// The left arrow.
    Left,
    /// The right arrow.
    Right,
    /// The up arrow.
    Up,
    /// The down arrow.
    Down,
    /// The space bar.
    Space,
    /// The return/enter key.
    Enter,
    /// The escape key.
    Escape,
    /// The tab key.
    Tab,
    /// The backspace key.
    Backspace,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// The home key.
    Home,
    /// The end key.
    End,
    /// A letter key, stored as an uppercase ASCII character.
    Letter(char),
    /// A digit key, 0 through 9.
    Digit(u8),
    /// A function key, 1 through 24.
    Function(u8),
    /// The comma key, which is also `<`.
    ///
    /// These four are the punctuation Windows gives a code that means the
    /// same key on every keyboard layout (`VK_OEM_COMMA` and its neighbours:
    /// "for any country/region"), which the bracket and slash keys are not --
    /// those are `VK_OEM_1` to `8`, whose meaning is the US layout's and
    /// nobody else's. So these can be named, and bound, and those stay
    /// [`Key::Other`].
    Comma,
    /// The full stop key, which is also `>`.
    Period,
    /// The minus key.
    Minus,
    /// The plus key, which on a US keyboard is `=` without shift.
    Plus,
    /// Any other key, carrying the raw platform virtual-key code.
    Other(u32),
}

impl std::fmt::Display for Key {
    /// The name a person would call it, for a help overlay.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Left => f.write_str("left"),
            Self::Right => f.write_str("right"),
            Self::Up => f.write_str("up"),
            Self::Down => f.write_str("down"),
            Self::Space => f.write_str("space"),
            Self::Enter => f.write_str("enter"),
            Self::Escape => f.write_str("esc"),
            Self::Tab => f.write_str("tab"),
            Self::Backspace => f.write_str("backspace"),
            Self::PageUp => f.write_str("page up"),
            Self::PageDown => f.write_str("page down"),
            Self::Home => f.write_str("home"),
            Self::End => f.write_str("end"),
            // Lower case, because that is what is printed on the key and what a
            // reader will look for; a binding that wants the capital says so
            // through its modifiers.
            Self::Letter(c) => write!(f, "{}", c.to_ascii_lowercase()),
            Self::Digit(d) => write!(f, "{d}"),
            Self::Function(n) => write!(f, "F{n}"),
            Self::Comma => f.write_str(","),
            Self::Period => f.write_str("."),
            Self::Minus => f.write_str("-"),
            Self::Plus => f.write_str("+"),
            Self::Other(code) => write!(f, "key {code}"),
        }
    }
}

impl Key {
    /// Maps a Win32 virtual-key code onto a semantic key.
    pub fn from_virtual_key(vk: u32) -> Self {
        match vk {
            sys::VK_LEFT => Self::Left,
            sys::VK_RIGHT => Self::Right,
            sys::VK_UP => Self::Up,
            sys::VK_DOWN => Self::Down,
            sys::VK_SPACE => Self::Space,
            sys::VK_RETURN => Self::Enter,
            sys::VK_ESCAPE => Self::Escape,
            sys::VK_TAB => Self::Tab,
            sys::VK_BACK => Self::Backspace,
            sys::VK_PRIOR => Self::PageUp,
            sys::VK_NEXT => Self::PageDown,
            sys::VK_HOME => Self::Home,
            sys::VK_END => Self::End,
            // Win32 uses ASCII codes directly for letters and digits.
            0x30..=0x39 => Self::Digit((vk - 0x30) as u8),
            0x41..=0x5A => Self::Letter(vk as u8 as char),
            0x70..=0x87 => Self::Function((vk - 0x6F) as u8),
            // `VK_OEM_PLUS`, `_COMMA`, `_MINUS`, `_PERIOD`.
            // And the number pad's own plus and minus (`VK_ADD`,
            // `VK_SUBTRACT`), which are the same idea on a different key --
            // and what a presenter's remote or a script sends for `+`.
            0xBB | 0x6B => Self::Plus,
            0xBC => Self::Comma,
            0xBD | 0x6D => Self::Minus,
            0xBE => Self::Period,
            other => Self::Other(other),
        }
    }
}

/// A mouse button.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MouseButton {
    /// The left button.
    Left,
    /// The middle button, usually the wheel.
    Middle,
    /// The right button.
    Right,
}

/// Which modifier keys are held.
///
/// Tracked from key events rather than queried from the OS, so that
/// [`translate`] stays a pure function. The exception is the wheel, whose
/// message carries its own shift and control bits — see [`wheel_modifiers`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct Modifiers {
    /// Whether shift is held.
    pub shift: bool,
    /// Whether control is held.
    pub ctrl: bool,
    /// Whether alt is held.
    pub alt: bool,
}

impl Modifiers {
    /// No modifiers held.
    pub const NONE: Self = Self { shift: false, ctrl: false, alt: false };

    /// Whether no modifier is held.
    #[inline]
    pub fn is_none(self) -> bool {
        self == Self::NONE
    }

    /// Whether any of `these` is held: never, when `these` is none.
    #[inline]
    pub fn any_of(self, these: Self) -> bool {
        (self.shift && these.shift) || (self.ctrl && these.ctrl) || (self.alt && these.alt)
    }

    /// Updates the state from a key transition, returning whether the key was
    /// itself a modifier.
    fn update(&mut self, vk: u32, pressed: bool) -> bool {
        match vk {
            sys::VK_SHIFT | sys::VK_LSHIFT | sys::VK_RSHIFT => self.shift = pressed,
            sys::VK_CONTROL | sys::VK_LCONTROL | sys::VK_RCONTROL => self.ctrl = pressed,
            sys::VK_MENU | sys::VK_LMENU | sys::VK_RMENU => self.alt = pressed,
            _ => return false,
        }
        true
    }
}

/// Something the operating system reported.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlatformEvent {
    /// The client area changed size, in physical pixels.
    Resized {
        /// The new client width in physical pixels.
        width: u32,
        /// The new client height in physical pixels.
        height: u32,
    },
    /// The user asked to close the window. The runtime decides whether to
    /// honour it, which is why this is a request rather than a notification.
    CloseRequested,
    /// A key went down. `repeat` is set for auto-repeat, which presentation
    /// navigation usually wants to honour and animation triggers usually do not.
    KeyDown {
        /// Which key.
        key: Key,
        /// Whether this is an auto-repeat rather than a fresh press.
        repeat: bool,
        /// Modifiers held at the time.
        modifiers: Modifiers,
    },
    /// A key came up.
    KeyUp {
        /// Which key.
        key: Key,
        /// Modifiers held at the time.
        modifiers: Modifiers,
    },
    /// A modifier went down or came up, alone: which are held now.
    ///
    /// Not a [`PlatformEvent::KeyDown`], because a modifier is not a key that
    /// does anything by itself, and the bindings and sequences that look at
    /// every key-down must not see one between `g` and `g`. But holding one
    /// is a gesture -- alt held hides the crosses on joined plots, for as long
    /// as it is held -- and that has to be known when the hold starts and
    /// when it ends, not at the next key. Said only when the set changes, so a
    /// held key's auto-repeat says nothing.
    ModifiersChanged {
        /// Every modifier held now.
        modifiers: Modifiers,
    },
    /// The mouse moved, in physical pixels relative to the client area.
    MouseMoved {
        /// The horizontal position.
        x: i32,
        /// The vertical position.
        y: i32,
    },
    /// A mouse button changed state.
    MouseInput {
        /// Which button.
        button: MouseButton,
        /// Whether it went down.
        pressed: bool,
        /// The horizontal position.
        x: i32,
        /// The vertical position.
        y: i32,
    },
    /// The wheel turned, in notches. Positive is away from the user.
    MouseWheel {
        /// How far, where 1.0 is one detent.
        delta: f32,
        /// Modifiers held at the time.
        ///
        /// Carried here, unlike on `MouseInput`, because a modified wheel is a
        /// *different gesture* rather than a variation on one: control-wheel
        /// zooms the slide where a bare wheel zooms what is under the pointer
        /// (§19b). The state is already tracked in this loop, so this costs a
        /// field rather than a mechanism.
        modifiers: Modifiers,
    },
    /// The wheel was tilted sideways, in notches. Positive is to the right.
    ///
    /// A separate event rather than a sign on [`PlatformEvent::MouseWheel`]:
    /// the two are different gestures on different hardware, and a runtime that
    /// mapped a sideways tilt onto the zoom gesture would zoom when somebody
    /// meant to look left.
    MouseHWheel {
        /// How far, where 1.0 is one detent.
        delta: f32,
    },
    /// The window moved to a display with a different scale factor.
    DpiChanged {
        /// The new dots per inch.
        dpi: u32,
    },
    /// The window gained or lost keyboard focus.
    FocusChanged {
        /// Whether the window now has focus.
        focused: bool,
    },
    /// The mouse was taken away mid-gesture.
    ///
    /// Sent when the window loses the capture it takes on a button press —
    /// another window grabbing it, a system gesture, the desktop being locked.
    /// The matching button-up will never arrive, so anything being held has to
    /// be let go here or the next movement of the mouse drags with no button
    /// down.
    PointerLost,
    /// The pointer left the window, with no button held.
    ///
    /// Whatever is drawn from where the pointer is -- the crosses on plots
    /// looked into together -- has nothing to be drawn from any more. Without
    /// it the last movement inside the window is the last word, and a hand
    /// that left quickly from the middle of a plot left a cross on it.
    PointerLeft,
}

/// Extracts the low 16 bits of an `LPARAM` as a signed coordinate.
///
/// Mouse coordinates arrive packed two-per-`LPARAM` and **must** be read as
/// signed: a drag that leaves the window to the left produces negative values,
/// which read as ~65000 if treated as unsigned.
#[inline]
fn loword_signed(lparam: isize) -> i32 {
    i32::from((lparam & 0xFFFF) as u16 as i16)
}

/// Extracts the high 16 bits of an `LPARAM` as a signed coordinate.
#[inline]
fn hiword_signed(lparam: isize) -> i32 {
    i32::from(((lparam >> 16) & 0xFFFF) as u16 as i16)
}

/// Translates a raw window message into a platform event.
///
/// Returns `None` for messages that carry no semantic meaning for the runtime,
/// which the caller should hand to `DefWindowProc`.
///
/// `modifiers` is updated in place from key transitions. A modifier key itself
/// is no key-down or key-up: it changes the state, and a change is reported as
/// [`PlatformEvent::ModifiersChanged`] (an auto-repeat, which changes nothing,
/// as nothing).
pub fn translate(
    msg: u32,
    wparam: usize,
    lparam: isize,
    modifiers: &mut Modifiers,
) -> Option<PlatformEvent> {
    match msg {
        sys::WM_CLOSE => Some(PlatformEvent::CloseRequested),

        // A minimised window reports a client area of 0x0, which is true and
        // useless: nothing can be drawn at that size and nobody is looking.
        // Every consumer clamps it to 1x1, so nothing ever crashed on it — but
        // the GPU backend takes a resize at its word, throws away the
        // full-size render target and multisampled buffers, and builds them
        // again from one pixel when the window comes back. Minimising during a
        // talk should cost nothing, so the event is simply not reported and the
        // last real size stands until the window is restored (which sends
        // another `WM_SIZE`, with the size it had).
        sys::WM_SIZE if wparam == sys::SIZE_MINIMIZED => None,

        sys::WM_SIZE => Some(PlatformEvent::Resized {
            width: (lparam & 0xFFFF) as u32,
            height: ((lparam >> 16) & 0xFFFF) as u32,
        }),

        sys::WM_SETFOCUS => Some(PlatformEvent::FocusChanged { focused: true }),
        sys::WM_KILLFOCUS => {
            // Modifiers held when focus is lost would otherwise stay latched
            // forever, because the matching key-up goes to another window.
            *modifiers = Modifiers::NONE;
            Some(PlatformEvent::FocusChanged { focused: false })
        }

        sys::WM_KEYDOWN | sys::WM_SYSKEYDOWN => {
            let vk = wparam as u32;
            let before = *modifiers;
            if modifiers.update(vk, true) {
                return changed(before, *modifiers);
            }
            Some(PlatformEvent::KeyDown {
                key: Key::from_virtual_key(vk),
                // Bit 30 of lParam is set when the key was already down.
                repeat: lparam & (1 << 30) != 0,
                modifiers: *modifiers,
            })
        }

        sys::WM_KEYUP | sys::WM_SYSKEYUP => {
            let vk = wparam as u32;
            let before = *modifiers;
            if modifiers.update(vk, false) {
                return changed(before, *modifiers);
            }
            Some(PlatformEvent::KeyUp { key: Key::from_virtual_key(vk), modifiers: *modifiers })
        }

        sys::WM_MOUSEMOVE => {
            Some(PlatformEvent::MouseMoved { x: loword_signed(lparam), y: hiword_signed(lparam) })
        }

        sys::WM_LBUTTONDOWN | sys::WM_LBUTTONUP => Some(mouse(MouseButton::Left, msg, lparam)),
        sys::WM_RBUTTONDOWN | sys::WM_RBUTTONUP => Some(mouse(MouseButton::Right, msg, lparam)),
        sys::WM_MBUTTONDOWN | sys::WM_MBUTTONUP => Some(mouse(MouseButton::Middle, msg, lparam)),

        sys::WM_MOUSEWHEEL => {
            // The delta is in the high word of wParam, signed, in units of 120.
            let raw = ((wparam >> 16) & 0xFFFF) as u16 as i16;
            Some(PlatformEvent::MouseWheel {
                delta: f32::from(raw) / 120.0,
                modifiers: wheel_modifiers(wparam, *modifiers),
            })
        }

        // A tilt wheel, which is a pan and not a zoom. Ignoring it entirely was
        // the older behaviour; mapping it onto the vertical wheel would be
        // worse than either, since the gesture people make sideways is "look
        // left", not "come closer".
        sys::WM_MOUSEHWHEEL => {
            let raw = ((wparam >> 16) & 0xFFFF) as u16 as i16;
            Some(PlatformEvent::MouseHWheel { delta: f32::from(raw) / 120.0 })
        }

        // The capture taken on a button press has gone, so the button-up will
        // never arrive. See `PlatformEvent::PointerLost`.
        sys::WM_CAPTURECHANGED => Some(PlatformEvent::PointerLost),

        // The pointer has gone: `TrackMouseEvent`, asked on the first movement
        // in, says so once (`Window` asks again on the next movement).
        sys::WM_MOUSELEAVE => Some(PlatformEvent::PointerLeft),

        // The new DPI arrives in both words of wParam; they are equal for the
        // per-monitor-v2 awareness context this project uses (ADR-0002).
        sys::WM_DPICHANGED => Some(PlatformEvent::DpiChanged { dpi: (wparam & 0xFFFF) as u32 }),

        _ => None,
    }
}

/// The modifiers a wheel message carries, rather than the ones this loop saw.
///
/// `WM_MOUSEWHEEL` puts the shift and control state in the low word of
/// `wParam`, and it is the *authoritative* answer: a wheel message is delivered
/// to the window under the pointer whether or not that window has the keyboard,
/// so a presenter holding control while an editor has the focus produces a
/// control-wheel that this loop never saw the control key for. Reading the
/// tracked state instead made control-wheel work only when the presentation was
/// in front, which is exactly when a presenter does not need it (§19b).
///
/// Alt has no `MK_` bit, so it keeps coming from the tracked state — which is
/// right, since nothing binds a modified wheel to it.
#[inline]
fn wheel_modifiers(wparam: usize, tracked: Modifiers) -> Modifiers {
    Modifiers {
        shift: wparam & (sys::MK_SHIFT as usize) != 0,
        ctrl: wparam & (sys::MK_CONTROL as usize) != 0,
        alt: tracked.alt,
    }
}

/// The event a modifier key's transition is: one if it changed what is held,
/// and none for an auto-repeat, which a held modifier sends as a key does.
#[inline]
fn changed(before: Modifiers, after: Modifiers) -> Option<PlatformEvent> {
    (before != after).then_some(PlatformEvent::ModifiersChanged { modifiers: after })
}

/// Builds a mouse button event, deriving the pressed state from the message.
#[inline]
fn mouse(button: MouseButton, msg: u32, lparam: isize) -> PlatformEvent {
    let pressed = matches!(msg, sys::WM_LBUTTONDOWN | sys::WM_RBUTTONDOWN | sys::WM_MBUTTONDOWN);
    PlatformEvent::MouseInput {
        button,
        pressed,
        x: loword_signed(lparam),
        y: hiword_signed(lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs two coordinates the way Win32 packs them into an `LPARAM`.
    fn pack(x: i32, y: i32) -> isize {
        ((x as u16 as isize) & 0xFFFF) | (((y as u16 as isize) & 0xFFFF) << 16)
    }

    fn translate_alone(msg: u32, wparam: usize, lparam: isize) -> Option<PlatformEvent> {
        // A local, not `&mut Modifiers::NONE` -- that borrows a temporary copy
        // of the constant, so any state change would be silently discarded.
        let mut modifiers = Modifiers::NONE;
        translate(msg, wparam, lparam, &mut modifiers)
    }

    #[test]
    fn navigation_keys_map_to_roles() {
        assert_eq!(Key::from_virtual_key(sys::VK_LEFT), Key::Left);
        assert_eq!(Key::from_virtual_key(sys::VK_RIGHT), Key::Right);
        assert_eq!(Key::from_virtual_key(sys::VK_SPACE), Key::Space);
        assert_eq!(Key::from_virtual_key(sys::VK_ESCAPE), Key::Escape);
        assert_eq!(Key::from_virtual_key(sys::VK_PRIOR), Key::PageUp);
        assert_eq!(Key::from_virtual_key(sys::VK_NEXT), Key::PageDown);
    }

    #[test]
    fn letters_digits_and_function_keys_map_by_range() {
        assert_eq!(Key::from_virtual_key(0x41), Key::Letter('A'));
        assert_eq!(Key::from_virtual_key(0x5A), Key::Letter('Z'));
        assert_eq!(Key::from_virtual_key(0x30), Key::Digit(0));
        assert_eq!(Key::from_virtual_key(0x39), Key::Digit(9));
        assert_eq!(Key::from_virtual_key(0x70), Key::Function(1));
        assert_eq!(Key::from_virtual_key(0x7B), Key::Function(12));
    }

    #[test]
    fn the_punctuation_that_is_the_same_on_every_layout_has_names() {
        assert_eq!(Key::from_virtual_key(0xBC), Key::Comma);
        assert_eq!(Key::from_virtual_key(0xBE), Key::Period);
        assert_eq!(Key::from_virtual_key(0xBD), Key::Minus);
        assert_eq!(Key::from_virtual_key(0xBB), Key::Plus);
        assert_eq!(Key::from_virtual_key(0x6B), Key::Plus, "the number pad's");
        assert_eq!(Key::from_virtual_key(0x6D), Key::Minus);
        // A bracket is the US layout's and stays a code.
        assert_eq!(Key::from_virtual_key(0xDB), Key::Other(0xDB));
        assert_eq!(Key::Period.to_string(), ".");
    }

    #[test]
    fn unknown_keys_keep_their_raw_code() {
        // Losing the code would make diagnosing an unmapped key impossible.
        assert_eq!(Key::from_virtual_key(0xFF), Key::Other(0xFF));
    }

    #[test]
    fn close_and_focus_translate() {
        assert_eq!(translate_alone(sys::WM_CLOSE, 0, 0), Some(PlatformEvent::CloseRequested));
        assert_eq!(
            translate_alone(sys::WM_SETFOCUS, 0, 0),
            Some(PlatformEvent::FocusChanged { focused: true })
        );
    }

    #[test]
    fn resize_reads_client_size_from_lparam() {
        let event = translate_alone(sys::WM_SIZE, 0, pack(1920, 1200));
        assert_eq!(event, Some(PlatformEvent::Resized { width: 1920, height: 1200 }));
    }

    #[test]
    fn minimising_is_not_a_resize() {
        // The 0x0 a minimise reports is true and nobody can use it: the GPU
        // backend would throw away its full-size targets and rebuild them from
        // one pixel when the window came back.
        assert_eq!(translate_alone(sys::WM_SIZE, sys::SIZE_MINIMIZED, pack(0, 0)), None);
        // And a restore, which carries the size the window had, still is one.
        assert_eq!(
            translate_alone(sys::WM_SIZE, 0, pack(1280, 720)),
            Some(PlatformEvent::Resized { width: 1280, height: 720 }),
        );
    }

    #[test]
    fn mouse_position_is_signed() {
        // A drag leaving the window to the left gives negative coordinates.
        // Reading these as unsigned yields ~65500 and sends the camera flying.
        let event = translate_alone(sys::WM_MOUSEMOVE, 0, pack(-5, -12));
        assert_eq!(event, Some(PlatformEvent::MouseMoved { x: -5, y: -12 }));
    }

    #[test]
    fn mouse_buttons_carry_press_state_and_position() {
        let down = translate_alone(sys::WM_LBUTTONDOWN, 0, pack(100, 200));
        assert_eq!(
            down,
            Some(PlatformEvent::MouseInput {
                button: MouseButton::Left,
                pressed: true,
                x: 100,
                y: 200
            })
        );
        let up = translate_alone(sys::WM_RBUTTONUP, 0, pack(3, 4));
        assert_eq!(
            up,
            Some(PlatformEvent::MouseInput {
                button: MouseButton::Right,
                pressed: false,
                x: 3,
                y: 4
            })
        );
    }

    #[test]
    fn wheel_delta_is_signed_and_normalised_to_detents() {
        let none = Modifiers::NONE;
        let up = translate_alone(sys::WM_MOUSEWHEEL, 120 << 16, 0);
        assert_eq!(up, Some(PlatformEvent::MouseWheel { delta: 1.0, modifiers: none }));
        // Scrolling towards the user is negative; unsigned would read as +546.
        let down = translate_alone(sys::WM_MOUSEWHEEL, ((-120i32) as u16 as usize) << 16, 0);
        assert_eq!(down, Some(PlatformEvent::MouseWheel { delta: -1.0, modifiers: none }));
    }

    #[test]
    fn a_wheel_notch_carries_the_modifiers_the_message_says() {
        // What control-wheel is built on (§19b), and it comes from the message
        // rather than from the keys this loop has seen. A wheel message goes to
        // the window under the *pointer* whether or not it has the keyboard, so
        // a presenter holding control while their editor has the focus produces
        // a control-wheel this loop never saw a control key for — and used to
        // read as a bare wheel, zooming the pane instead of the slide.
        let notch = 120usize << 16;
        let mut modifiers = Modifiers::NONE;
        let held =
            translate(sys::WM_MOUSEWHEEL, notch | sys::MK_CONTROL as usize, 0, &mut modifiers);
        assert!(
            matches!(held, Some(PlatformEvent::MouseWheel { modifiers, .. }) if modifiers.ctrl),
            "the message said control and nothing else had to: {held:?}",
        );
        assert!(!modifiers.ctrl, "and the tracked state is left alone");

        let shifted =
            translate(sys::WM_MOUSEWHEEL, notch | sys::MK_SHIFT as usize, 0, &mut modifiers);
        assert!(matches!(shifted, Some(PlatformEvent::MouseWheel { modifiers, .. })
                if modifiers.shift && !modifiers.ctrl),);

        // And the other way round: a control key this loop saw does not make a
        // wheel message that says otherwise into a control-wheel.
        translate(sys::WM_KEYDOWN, sys::VK_CONTROL as usize, 0, &mut modifiers);
        assert!(modifiers.ctrl, "control is down as far as the keyboard goes");
        let bare = translate(sys::WM_MOUSEWHEEL, notch, 0, &mut modifiers);
        assert!(
            matches!(bare, Some(PlatformEvent::MouseWheel { modifiers, .. }) if !modifiers.ctrl),
            "the message is the authority: {bare:?}",
        );
    }

    #[test]
    fn a_sideways_wheel_is_its_own_event() {
        // Not a `MouseWheel` with a sign, which would zoom on a sideways tilt.
        let right = translate_alone(sys::WM_MOUSEHWHEEL, 120 << 16, 0);
        assert_eq!(right, Some(PlatformEvent::MouseHWheel { delta: 1.0 }));
        let left = translate_alone(sys::WM_MOUSEHWHEEL, ((-120i32) as u16 as usize) << 16, 0);
        assert_eq!(left, Some(PlatformEvent::MouseHWheel { delta: -1.0 }));
    }

    #[test]
    fn losing_the_capture_is_reported() {
        // The button-up that will never arrive, announced so the runtime can
        // let go of whatever it was holding.
        assert_eq!(translate_alone(sys::WM_CAPTURECHANGED, 0, 0), Some(PlatformEvent::PointerLost));
        assert_eq!(translate_alone(sys::WM_MOUSELEAVE, 0, 0), Some(PlatformEvent::PointerLeft));
    }

    #[test]
    fn key_repeat_is_reported() {
        let fresh = translate_alone(sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 0);
        assert!(matches!(fresh, Some(PlatformEvent::KeyDown { repeat: false, .. })));
        let repeated = translate_alone(sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 1 << 30);
        assert!(matches!(repeated, Some(PlatformEvent::KeyDown { repeat: true, .. })));
    }

    #[test]
    fn a_modifier_is_a_change_in_what_is_held_and_never_a_key() {
        // Never a `KeyDown`: the bindings and the two-key sequences look at
        // every one of those, and a shift between `g` and `g` is not a key.
        // But a change, said, because holding one is a gesture of its own.
        let mut mods = Modifiers::NONE;
        let shift = Modifiers { shift: true, ..Modifiers::NONE };
        assert_eq!(
            translate(sys::WM_KEYDOWN, sys::VK_SHIFT as usize, 0, &mut mods),
            Some(PlatformEvent::ModifiersChanged { modifiers: shift }),
        );
        assert!(mods.shift);
        // Held, it repeats as a key does, and that changes nothing.
        assert_eq!(translate(sys::WM_KEYDOWN, sys::VK_SHIFT as usize, 1 << 30, &mut mods), None);

        let event = translate(sys::WM_KEYDOWN, sys::VK_RIGHT as usize, 0, &mut mods);
        assert!(matches!(
            event,
            Some(PlatformEvent::KeyDown {
                key: Key::Right,
                modifiers: Modifiers { shift: true, .. },
                ..
            })
        ));

        assert_eq!(
            translate(sys::WM_KEYUP, sys::VK_SHIFT as usize, 0, &mut mods),
            Some(PlatformEvent::ModifiersChanged { modifiers: Modifiers::NONE }),
        );
        assert!(!mods.shift);
        // A key that is not a modifier changes nothing held.
        assert!(matches!(
            translate(sys::WM_KEYUP, sys::VK_RIGHT as usize, 0, &mut mods),
            Some(PlatformEvent::KeyUp { key: Key::Right, .. })
        ));
    }

    #[test]
    fn alt_held_and_let_go_is_said_both_times_and_its_repeats_are_not() {
        // The gesture that hides the crosses on joined plots: alt arrives as a
        // system key, repeats while it is held, and has to be heard coming up
        // with nothing pressed between, or the crosses would stay hidden.
        let mut mods = Modifiers::NONE;
        let alt = Modifiers { alt: true, ..Modifiers::NONE };
        let down = translate(sys::WM_SYSKEYDOWN, sys::VK_MENU as usize, 1 << 29, &mut mods);
        assert_eq!(down, Some(PlatformEvent::ModifiersChanged { modifiers: alt }));
        for _ in 0..3 {
            let again = translate(
                sys::WM_SYSKEYDOWN,
                sys::VK_MENU as usize,
                (1 << 29) | (1 << 30),
                &mut mods,
            );
            assert_eq!(again, None, "a held alt repeating");
        }
        let up = translate(sys::WM_SYSKEYUP, sys::VK_MENU as usize, 0, &mut mods);
        assert_eq!(up, Some(PlatformEvent::ModifiersChanged { modifiers: Modifiers::NONE }));
        // And with control held too, the change says both.
        translate(sys::WM_KEYDOWN, sys::VK_CONTROL as usize, 0, &mut mods);
        let both = translate(sys::WM_SYSKEYDOWN, sys::VK_MENU as usize, 1 << 29, &mut mods);
        assert_eq!(
            both,
            Some(PlatformEvent::ModifiersChanged {
                modifiers: Modifiers { ctrl: true, alt: true, shift: false }
            })
        );
    }

    #[test]
    fn left_and_right_modifiers_are_equivalent() {
        let mut mods = Modifiers::NONE;
        translate(sys::WM_KEYDOWN, sys::VK_LCONTROL as usize, 0, &mut mods);
        assert!(mods.ctrl);
        translate(sys::WM_KEYUP, sys::VK_RCONTROL as usize, 0, &mut mods);
        assert!(!mods.ctrl);
    }

    #[test]
    fn alt_arrives_as_a_system_key() {
        // Alt combinations come through WM_SYSKEYDOWN, not WM_KEYDOWN. Handling
        // only WM_KEYDOWN would silently drop every alt shortcut.
        let mut mods = Modifiers::NONE;
        translate(sys::WM_SYSKEYDOWN, sys::VK_MENU as usize, 0, &mut mods);
        assert!(mods.alt);
        let event = translate(sys::WM_SYSKEYDOWN, sys::VK_LEFT as usize, 0, &mut mods);
        assert!(matches!(
            event,
            Some(PlatformEvent::KeyDown {
                key: Key::Left,
                modifiers: Modifiers { alt: true, .. },
                ..
            })
        ));
    }

    #[test]
    fn losing_focus_clears_latched_modifiers() {
        // The key-up for a held modifier goes to whichever window took focus,
        // so without this the modifier stays stuck down forever.
        let mut mods = Modifiers::NONE;
        translate(sys::WM_KEYDOWN, sys::VK_SHIFT as usize, 0, &mut mods);
        assert!(mods.shift);
        translate(sys::WM_KILLFOCUS, 0, 0, &mut mods);
        assert!(mods.is_none());
    }

    #[test]
    fn dpi_change_reports_the_new_scale() {
        // 120 DPI is the measured native scale of the development machine.
        let event = translate_alone(sys::WM_DPICHANGED, 120 | (120 << 16), 0);
        assert_eq!(event, Some(PlatformEvent::DpiChanged { dpi: 120 }));
    }

    #[test]
    fn unhandled_messages_are_passed_through() {
        assert_eq!(translate_alone(0xFFFF, 0, 0), None);
    }
}
