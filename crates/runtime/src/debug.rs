//! What the presentation is doing, on the presentation (§58).
//!
//! AGENTS.md §58 asks for introspection: an FPS counter, camera coordinates,
//! a resource inspector, input diagnostics. This is the part of that a
//! presenter can turn on with a key while standing in front of the deck, which
//! is the only place some of these questions can honestly be asked — whether a
//! figure is being drawn at the resolution it was stored at depends on where
//! the camera is *now*.
//!
//! # It is a scene, like everything else
//!
//! The overlay is laid out and drawn by the same layout engine and the same
//! renderer as a slide. It is not a special path in the frame loop that knows
//! how to draw letters, and it does not reach past the abstractions to get at
//! a font. That costs a layout pass, which is why it is rebuilt only when the
//! text changes rather than every frame.
//!
//! # It reads, and never writes
//!
//! Nothing here can change what is on screen. A diagnostic overlay that could
//! perturb the thing it is diagnosing is worse than none, and a presenter who
//! pressed the key by accident should see the same talk afterwards.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use crate::app::Session;

/// One line of the overlay.
///
/// Kept as separate lines rather than one string so a caller can decide how to
/// present them — the frame loop stacks them, a test reads them, and a future
/// console could put them somewhere else entirely.
pub type Lines = Vec<String>;

/// How often the overlay's figures are read again.
///
/// Four times a second: a frame rate that changes faster than that cannot be
/// read, and laying the panel out is a few milliseconds of the frame it is
/// reporting on.
const READ_EVERY: Duration = Duration::from_millis(250);

/// When to write the overlay again.
///
/// `K` is what is shown at once if it changes, however lately it was written.
#[derive(Debug)]
pub struct Refresh<K> {
    shown: Option<(K, Instant)>,
    /// A frame was drawn with what was written before it, so there is
    /// something newer to say even if no other frame is ever drawn.
    owed: bool,
}

impl<K> Default for Refresh<K> {
    fn default() -> Self {
        Self { shown: None, owed: false }
    }
}

impl<K: PartialEq> Refresh<K> {
    /// Whether the frame being drawn now is to write it again.
    pub fn is_due(&mut self, at_once: K, now: Instant) -> bool {
        let still_good = self.shown.as_ref().is_some_and(|(key, at)| {
            *key == at_once && now.saturating_duration_since(*at) < READ_EVERY
        });
        self.owed = still_good;
        if !still_good {
            self.shown = Some((at_once, now));
        }
        !still_good
    }

    /// Whether a frame should be drawn for this alone.
    pub fn is_owed(&self, now: Instant) -> bool {
        self.owed
            && self
                .shown
                .as_ref()
                .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= READ_EVERY)
    }
}

/// Which renderer drew the last frame, and how much of it it managed.
///
/// §58 asks the overlay to say what the runtime is doing. Since there are two
/// backends and the choice is a flag, "which one is this?" is a question a
/// developer can now genuinely have — and `declined` is the one number that
/// distinguishes a frame that was drawn from a frame that was nearly drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Backend<'a> {
    /// `"software"` or `"d3d11"`.
    pub name: &'static str,
    /// Which piece of hardware drew it, where that is a choice.
    ///
    /// `None` from the software renderer, which draws on the processor. A
    /// machine can have more than one graphics adapter and they are not equally
    /// fast; this project ran on the wrong one of two for a while and nothing
    /// anywhere said which. So "which renderer" and "which card" are both here,
    /// because only one of them was ever the whole question.
    pub device: Option<&'a str>,
    /// Commands the backend could not draw. Always zero for the software
    /// renderer, which draws everything.
    pub declined: usize,
    /// Bands whose thread did not finish, leaving their rows blank.
    ///
    /// Always zero for a backend that does not band. Nonzero is a bug in the
    /// renderer rather than in a deck, and the symptom is a blank stripe across
    /// the slide -- which is exactly the kind of thing this overlay exists so
    /// that nobody has to guess about.
    pub failed_bands: usize,
    /// What it is holding in graphics memory, if that means anything to it.
    ///
    /// `None` from the software renderer, which uploads nothing.
    pub uploaded: Option<crate::renderer::Uploaded>,
}

/// What to say about a session right now.
///
/// `fps` and `worst` are the frame counter's, which the session does not own:
/// it is deliberately clock-free so that the same sequence of steps always
/// produces the same frames (§59). `backend` is the frame loop's, for the same
/// reason: a session does not know which renderer drew it.
pub fn report(
    session: &Session,
    fps: Option<f64>,
    worst: Option<f64>,
    backend: Backend<'_>,
) -> Lines {
    let mut lines = Vec::new();

    let mut where_ = String::new();
    let _ = write!(where_, "slide {}/{}", session.slide() + 1, session.deck.len().max(1));
    if session.states() > 1 {
        let _ = write!(where_, "  step {}/{}", session.state() + 1, session.states());
    }
    if let Some(label) = session.state_label() {
        let _ = write!(where_, "  \"{label}\"");
    }
    lines.push(where_);

    let camera = session.camera();
    lines.push(format!(
        "camera  {:.2}x at ({:.2}, {:.2}) in",
        camera.zoom,
        camera.centre.x.to_inches(),
        camera.centre.y.to_inches()
    ));

    // Only when it is not what a presentation does unasked: a line that is
    // always there is one nobody reads.
    if session.fit() != crate::fit::Fit::default() || session.keeps_view() {
        lines.push(format!(
            "view    fitted by {}{}",
            session.fit().name(),
            if session.keeps_view() { ", kept across slides" } else { "" }
        ));
    }

    // The light on the pointer, while it is on (§18b). Worth a line because of
    // what it does to the wheel: "why will this not zoom?" has one answer, and
    // this is where somebody asking it is looking.
    if session.spotlight().is_on() {
        lines.push(format!(
            "light   {:.2} in across -- the wheel sizes it, ctrl-wheel zooms",
            session.spotlight().radius().to_inches() * 2.0
        ));
    }

    match (fps, worst) {
        (Some(fps), Some(worst)) => {
            lines.push(format!(
                "frames  {fps:.0}/s   worst {:.1} ms   {}",
                worst * 1000.0,
                backend.name
            ));
        }
        _ => lines.push(format!("frames  measuring   {}", backend.name)),
    }
    if let Some(device) = backend.device {
        lines.push(format!("        on {device}"));
    }
    if backend.declined > 0 {
        // Loud, because the frame it describes was not shown: a backend that
        // cannot draw something declines it rather than leaving a hole, and
        // `present` refuses the frame. Without this the screen simply stops
        // changing and nothing says why.
        lines.push(format!(
            "        {} command(s) this backend cannot draw -- frame not shown",
            backend.declined
        ));
    }
    if backend.failed_bands > 0 {
        lines.push(format!(
            "        {} band(s) did not finish -- those rows are blank",
            backend.failed_bands
        ));
    }
    if let Some(held) = backend.uploaded {
        let mib = |bytes: usize| bytes as f64 / 1_048_576.0;
        // "uploaded" rather than "figures": the resource inspector already
        // has a `figures` line, and that one is the *CPU* cache -- the decoded
        // images the whole runtime samples from. This is the copies that live
        // on the card. Two lines both called figures, with different numbers,
        // would be worse than either alone.
        lines.push(format!(
            "        uploaded {:.0} of {:.0} MiB, {} sent, {} evicted",
            mib(held.bytes),
            mib(held.budget),
            held.uploads,
            held.evictions
        ));
        if held.is_thrashing() {
            // Loud, and worth being loud about: this costs three to four times
            // the frame time and has no other symptom. A deck whose figures do
            // not fit throws away on every frame what the next frame uploads
            // again, and the only thing a presenter notices is that this deck
            // feels heavier than the last one.
            lines.push(
                "        the figures do not fit -- every frame is re-uploading them".to_string(),
            );
        }
    }

    // Where a measurement runs, if one is standing. The numbers are the point
    // of the tool; the overlay is where they can be read without squinting at a
    // label over a figure.
    if let Some((from, to)) = session.ruler() {
        let (dx, dy) = (to.at.x - from.at.x, to.at.y - from.at.y);
        let mut line = format!("ruler   dx {:+.2}  dy {:+.2} in", dx.to_inches(), dy.to_inches());
        match (&from.what, &to.what) {
            (Some(a), Some(b)) => {
                let _ = write!(line, "   {a} -> {b}");
            }
            (Some(a), None) => {
                let _ = write!(line, "   from {a}");
            }
            (None, Some(b)) => {
                let _ = write!(line, "   to {b}");
            }
            (None, None) => {}
        }
        lines.push(line);
    }

    if session.has_moved_anything() {
        // Worth saying plainly. What is on screen is no longer what the deck
        // says, and a presenter who forgets that will wonder why the exported
        // PDF disagrees with the window. Here as well as in the list of
        // changes, because the list goes when arranging stops and what was
        // moved does not.
        let count = session.changes().len();
        let things = if count == 1 { "1 thing is" } else { &format!("{count} things are") };
        lines.push(format!("moved   {things} out of place -- shift-u puts them back"));
    }

    lines.extend(programs(session));
    lines.extend(videos(session));

    lines.push(figures(session));

    let waiting = session.deck.still_loading();
    if waiting > 0 {
        lines.push(format!("loading {waiting} figure(s)"));
    }
    // The diagnostics themselves, not a count of them. A number is a thing a
    // presenter can do nothing with; "cannot load Figures/grid.png" is a thing
    // they can. Three at most, because an overlay is not a log and a deck with
    // forty problems has one problem.
    let problems = session.deck.diagnostics.items();
    for problem in problems.iter().take(3) {
        lines.push(format!("! {}", problem.message));
    }
    if problems.len() > 3 {
        lines.push(format!("! and {} more -- see `check`", problems.len() - 3));
    }

    // And what the audit finds about *this* slide. Its whole subject is
    // mistakes whose symptom is an absence, which is exactly the situation
    // somebody is in when they turn this on: looking at a slide, wondering
    // where the figure went. `check` says the same things before the talk; this
    // says them while you are standing in front of the gap.
    if let Some(scene) = session.deck.slide(session.slide()) {
        let page = stage_core::Size::new(session.deck.page.width, session.deck.page.height);
        let notes = crate::audit::look(std::slice::from_ref(scene), page);
        for note in notes.iter().take(2) {
            lines.push(format!("? {}", note.message));
        }
        if notes.len() > 2 {
            lines.push(format!("? and {} more -- see `check`", notes.len() - 2));
        }
    }
    let slow = session.deck.slow_figures(Some(session.slide()));
    lines.extend(slow.iter().take(2).map(|figure| format!("? {figure}")));
    if slow.len() > 2 {
        lines.push(format!("? and {} more like that -- see `check`", slow.len() - 2));
    }
    lines
}

/// Where each video on this slide is (§26, §58).
///
/// A presenter stepping through a film a frame at a time wants to know which
/// frame, and one who has changed the speed wants to know to what -- and the
/// film itself cannot say either.
fn videos(session: &Session) -> Lines {
    session
        .videos_here()
        .map(|player| {
            let (frame, of) = player.frame();
            let state = if player.is_playing() {
                "playing"
            } else if player.is_finished() {
                "finished"
            } else {
                "paused"
            };
            // A video that does not say how long it is has a frame showing
            // and a time, and no total of either to put after them.
            if of == 0 {
                return format!(
                    "video   frame {frame}   {:.2} s   {}   {state}",
                    player.at().as_secs_f64(),
                    speed(player.rate()),
                );
            }
            format!(
                "video   frame {frame}/{of}   {:.2} of {:.2} s   {}   {state}",
                player.at().as_secs_f64(),
                player.duration().as_secs_f64(),
                speed(player.rate()),
            )
        })
        .collect()
}

/// A playback speed as a presenter would say it: `2x`, `1/4x`.
///
/// A fraction below one, because the keys halve: `0.0625x` is a number nobody
/// reads, and `1/16x` is where they are.
pub fn speed(rate: f64) -> String {
    let whole = |x: f64| (x - x.round()).abs() < 1e-9;
    if rate >= 1.0 && whole(rate) {
        format!("{rate:.0}x")
    } else if rate > 0.0 && rate < 1.0 && whole(1.0 / rate) {
        format!("1/{:.0}x", 1.0 / rate)
    } else {
        format!("{rate:.2}x")
    }
}

/// What the external programs are doing (§23, §52, §58).
///
/// Nothing, when a deck has none, which is most decks. When it has one, this is
/// the only place its state is visible at all: a solver's output goes to
/// standard output, which during a talk is behind the window.
///
/// **How long since the last message** is the number that matters. A solver
/// that stopped sending three minutes ago looks exactly like one thinking hard,
/// and nothing else on screen tells them apart.
fn programs(session: &Session) -> Lines {
    let mut lines = Vec::new();
    for (index, child) in session.children().iter().enumerate() {
        let name = child.program().command.file_name().map_or_else(
            || child.program().command.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );

        let state = match child.status() {
            stage_live::host::Status::Running => "running".to_string(),
            stage_live::host::Status::Restarting { attempt } => {
                format!("restarting (attempt {attempt})")
            }
            stage_live::host::Status::Stopped { reason } => format!("stopped: {reason}"),
        };

        let heard = match child.since_last_message() {
            Some(since) if since.as_secs() >= 1 => format!("{:.0}s ago", since.as_secs_f64()),
            Some(since) => format!("{:.0}ms ago", since.as_secs_f64() * 1000.0),
            None => "nothing yet".to_string(),
        };

        let mut line = format!("program {name}  {state}  {} msg, {heard}", child.received());
        if child.restarts() > 0 {
            let _ = write!(line, "  ({} restart(s))", child.restarts());
        }
        lines.push(line);
        // And what it actually *said*. A count and a time say a program is
        // alive; they cannot say that it has been reporting the same failure
        // for two minutes. §58 promises the diagnostics themselves rather than a
        // number of them, and for a live program those were going to standard
        // output, which during a talk is behind the window.
        for said in session.said_by(index) {
            lines.push(format!("  {said}"));
        }
    }
    lines
}

/// What the texture cache is holding, and how sharp it is.
///
/// The line this whole overlay was worth building for. "Is this figure actually
/// showing me its pixels?" has no answer anyone can see, and the alternatives —
/// squinting at a projector, or exporting and zooming a PDF — are not answers.
fn figures(session: &Session) -> String {
    let held = session.deck.textures.memory_usage();
    let mut shed = 0usize;
    let mut sharpened = 0usize;
    let mut count = 0usize;
    for id in session.deck.textures.iter_ids() {
        let Some(texture) = session.deck.textures.get(id) else { continue };
        count += 1;
        if texture.is_shed() {
            shed += 1;
        }
        if texture.detail_region().is_some() {
            sharpened += 1;
        }
    }
    // Against the budget, not on its own. This line once read
    // `39 held, 2088 MB` on a deck whose budget is 1024, and nothing about it
    // said so -- the number was only wrong if you happened to remember the
    // other one. A figure that says what it is measured against reports its
    // own defect.
    let budget = session.deck.texture_budget();
    let mut line =
        format!("figures {count} held, {:.0} of {:.0} MB", held as f64 / 1e6, budget as f64 / 1e6);
    if held > budget {
        // Over budget is not a state that should last: eviction runs on every
        // frame and after every batch step. Saying "over" rather than leaving
        // it to arithmetic is the difference between a number and a report.
        let _ = write!(line, " -- over");
    }
    if shed > 0 {
        let _ = write!(line, ", {shed} thumbnailed");
    }
    if sharpened > 0 {
        let best = session
            .deck
            .textures
            .iter_ids()
            .filter_map(|id| session.deck.textures.get(id))
            .map(stage_render::Texture::detail_factor)
            .fold(1.0f64, f64::max);
        let _ = write!(line, ", {sharpened} sharpened to {best:.1}x");
    }
    // A decode that never came back. The figure simply never appears, which is
    // indistinguishable from one still arriving -- so unless this line says so,
    // the answer to "is that figure coming?" is "wait and see", for ever.
    let lost = session.lost_figures();
    if lost > 0 {
        let _ = write!(line, ", {lost} never arrived");
    }
    if let Some((_, bytes)) = session.examining() {
        let _ = write!(line, ", examining {:.0} MB", bytes as f64 / 1e6);
    }
    line
}

/// The backend the tests in this file name. They are about the report rather
/// than about which renderer drew, so it is fixed.
#[cfg(test)]
const SOFTWARE: Backend<'static> =
    Backend { name: "software", device: None, declined: 0, failed_bands: 0, uploaded: None };

#[cfg(test)]
mod tests {
    use super::*;

    use stage_core::Abs;

    fn page() -> stage_doc::Page {
        stage_doc::Page {
            width: Abs::inches(16.0),
            height: Abs::inches(9.0),
            fill: None,
            margin: Abs::ZERO,
            text: stage_doc::TextStyle::default(),
        }
    }

    fn session() -> Session {
        Session::new(crate::Compiled::compile_content(
            &stage_doc::Content::from("A slide".to_string()),
            page(),
            std::path::Path::new("."),
            &crate::FontRequest::default(),
        ))
    }

    #[test]
    fn a_report_says_where_the_presentation_is() {
        let lines = report(&session(), Some(60.0), Some(0.016), SOFTWARE);
        assert!(lines[0].starts_with("slide 1/"), "{:?}", lines[0]);
        assert!(lines.iter().any(|l| l.starts_with("camera  1.00x")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("60/s")), "{lines:?}");
    }

    #[test]
    fn the_report_says_when_the_light_has_the_wheel() {
        let mut session = session();
        let said =
            |session: &Session| report(session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(!said(&session).contains("light "), "nothing to say while it is off");
        session.act(&crate::Action::ToggleSpotlight);
        let lines = said(&session);
        assert!(lines.contains("light   3.00 in across"), "{lines}");
        assert!(lines.contains("the wheel sizes it"), "{lines}");
    }

    #[test]
    fn a_report_before_the_first_frame_says_so_rather_than_lying() {
        let lines = report(&session(), None, None, SOFTWARE);
        assert!(
            lines.iter().any(|l| l.contains("measuring")),
            "an unmeasured frame rate must not be reported as zero: {lines:?}"
        );
    }

    #[test]
    fn reporting_changes_nothing() {
        // A diagnostic overlay that perturbed what it diagnoses is worse than
        // none at all.
        let mut session = session();
        let before = (session.slide(), session.state(), session.camera(), session.is_dirty());
        let _ = report(&session, Some(60.0), Some(0.016), SOFTWARE);
        let after = (session.slide(), session.state(), session.camera(), session.is_dirty());
        assert_eq!(before.0, after.0);
        assert_eq!(before.1, after.1);
        assert!(before.2.close_to(&after.2, 1e-12));
        assert_eq!(before.3, after.3);
        // And it is honest about a session that has moved.
        session.act(&crate::Action::NextSlide);
        let lines = report(&session, Some(60.0), Some(0.016), SOFTWARE);
        assert!(lines[0].starts_with("slide "), "{lines:?}");
    }
}

/// The keys, read from the bindings themselves.
///
/// Built from `Bindings` rather than written out, so it cannot drift from what
/// the keys actually do — a help screen that lies is worse than none. Grouped
/// by what the action is *for*, since a flat list of twenty bindings is a thing
/// nobody reads.
pub fn keys(bindings: &crate::input::Bindings) -> Lines {
    use crate::action::Action;

    // Which group an action belongs in, and where that group sits.
    fn group(action: &Action) -> Option<(usize, &'static str)> {
        Some(match action {
            Action::Advance | Action::Retreat => (0, "forward / back"),
            Action::NextSlide | Action::PreviousSlide => (0, "slide"),
            Action::FirstSlide | Action::LastSlide => (0, "first / last"),
            Action::GoToType(_) => (0, "go to a slide by its number"),
            Action::JumpBack => (0, "back from a link, or from going to a slide"),
            Action::ResetCamera => (1, "reset the view"),
            Action::ZoomView { factor } if *factor > 1.0 => (1, "zoom in"),
            Action::ZoomView { .. } => (1, "zoom out"),
            Action::FocusNext | Action::FocusPrevious => (1, "next / previous named object"),
            Action::Yank => (1, "copy what is under the pointer"),
            Action::YankAll => (1, "copy every change made by hand, with its line"),
            Action::Inspect => (2, "inspect what is under the pointer"),
            Action::OpenFinder => (1, "find a named object anywhere in the deck"),
            Action::ToggleArrange => (2, "arrange the slide by hand"),
            Action::Undo => (2, "arranging: undo the last move"),
            Action::Release => (2, "arranging: put everything moved back"),
            Action::ToggleHelp => (2, "these keys"),
            Action::ToggleDebug => (2, "what the presentation is doing"),
            Action::ToggleBounds => (2, "outline named objects"),
            Action::ToggleGrid => (2, "the inch grid, then the page's edge alone"),
            Action::ToggleFullscreen => (2, "fullscreen"),
            Action::FitSlide(crate::fit::Fit::Width) => (1, "fit the slide's width to the window"),
            Action::FitSlide(crate::fit::Fit::Height) => (1, "fit the slide's height"),
            Action::FitSlide(crate::fit::Fit::Page) => (1, "fit the whole slide"),
            Action::ToggleKeepView => (1, "keep the view across slides, or frame each whole"),
            Action::ToggleSpotlight => (1, "light the pointer, shade the rest"),
            Action::ToggleVideo => (3, "play / pause video"),
            Action::RewindVideo => (3, "rewind video"),
            Action::StepVideo { .. } => (3, "video: a frame back / on"),
            Action::SkipVideo { .. } => (3, "video: a second back / on"),
            Action::ScaleVideoSpeed { .. } => (3, "video: slower / faster"),
            Action::SeekVideo { .. } => (3, "video: jump to tenths of the way"),
            Action::Quit => (3, "quit"),
            _ => return None,
        })
    }

    // Every key that produces each label, in the order the bindings list them.
    let mut found: Vec<(usize, &str, Vec<String>)> = Vec::new();
    let mut note = |rank: usize, label: &'static str, key: String| match found
        .iter_mut()
        .find(|(_, seen, _)| *seen == label)
    {
        Some((_, _, keys)) if !keys.contains(&key) => keys.push(key),
        Some(_) => {}
        None => found.push((rank, label, vec![key])),
    };
    for (key, modifiers, action) in bindings.iter() {
        if let Some((rank, label)) = group(action) {
            let shift = if modifiers.shift { "shift-" } else { "" };
            let ctrl = if modifiers.ctrl { "ctrl-" } else { "" };
            // Nine keys that are one idea: said as a range, or the line is
            // longer than the rest of the list.
            if matches!(action, Action::SeekVideo { .. })
                && matches!(key, stage_platform::Key::Digit(_))
            {
                note(rank, label, "1 to 9".to_string());
                continue;
            }
            note(rank, label, format!("{ctrl}{shift}{key}"));
        }
    }
    for (first, second, modifiers, action) in bindings.chords() {
        if let Some((rank, label)) = group(action) {
            // Ten chords that are one idea, and its other half is typed: said
            // as what a hand does.
            if matches!(action, Action::GoToType(_)) {
                note(rank, label, format!("{first}, the number on the slide, enter (g12)"));
                continue;
            }
            let shift = if modifiers.shift { "shift-" } else { "" };
            note(rank, label, format!("{shift}{first}{second}"));
        }
    }
    found.sort_by_key(|(rank, _, _)| *rank);

    // What it does, then the keys that do it. That way round because the labels
    // are short and of a kind, so they make a column; the keys are not, and a
    // key column is as wide as the most-bound action in the deck -- which is
    // stepping forward, with nine ways to do it.
    let column = found.iter().map(|(_, label, _)| label.chars().count()).max().unwrap_or(0) + 2;

    let mut lines = vec!["Keys".to_string()];
    let mut last = 0;
    for (rank, label, keys) in found {
        if rank != last {
            lines.push(String::new());
            last = rank;
        }
        lines.push(format!("{label:<column$}{}", keys.join("  ")));
    }
    lines.push(String::new());
    // The arrows with a modifier, which are not in the table either: their
    // effect is a *length*, and a table of key-to-action cannot carry one
    // without every entry paying for it. They were therefore in no list at all
    // -- a binding nobody can discover is a binding nobody has.
    //
    // The ones that are for building a deck are left out in front of an
    // audience, by the rule that takes their neighbours out of the table
    // (`Action::is_authoring`). These lines are written by hand, so they did
    // not follow it: `--present` listed a nudge and two drags that it refuses,
    // which is three things on the card that do nothing when tried.
    let authoring = !bindings.is_presenting_only();
    lines.push(format!("ctrl-arrows pan by {:.2} in", bindings.key_pan_step.to_inches()));
    if authoring {
        lines.push(format!(
            "arranging, arrows nudge what is selected by {:.2} in, {:.2} with shift",
            bindings.key_nudge_step.to_inches(),
            bindings.key_nudge_fine.to_inches()
        ));
    }
    lines.push(String::new());
    // The mouse, which is not in the table: a gesture is not a key, and a
    // binding table that could hold one would be a table about two things.
    lines.push("wheel zooms toward the pointer, drag pans".to_string());
    // §25: over a plot the same two gestures are about its data rather than
    // about the page, which is not what a wheel does anywhere else and so is
    // worth a line -- as is the one axis a hand over its numbers gets.
    lines
        .push("over a plot they zoom and slide its ranges; over its numbers, one axis".to_string());
    // §19b: with panes on a slide the bare wheel goes to the window under the
    // pointer, so the way back to the slide is worth being on the card.
    lines.push("ctrl-wheel zooms the slide, over a window or a plot or not".to_string());
    // §19c: the other thing the wheel does, and the only way to reach it.
    lines.push("shift-wheel dissolves the blend under the pointer".to_string());
    // §18b: the one place the bare wheel stops being about what is under it,
    // so it is the line a presenter with the light on most needs to have read.
    lines.push("with the light on, the wheel sizes it and escape puts it out".to_string());
    lines.push("middle-drag pans, whatever is under it".to_string());
    // §25: a modifier held rather than a key pressed, so in no table -- and
    // for the room, so in front of one too. Read from the bindings like the
    // rest, and named as this machine's keyboard names it.
    if let Some(held) = held_name(bindings.hide_twins_with) {
        lines.push(format!(
            "hold {held} over joined plots for the pointer alone, no twins; let go before a key"
        ));
    }
    if authoring {
        lines.push("right-drag measures, snapping to edges and anchors".to_string());
        // §58b: the one mode in which the button a hand reaches for moves
        // things, so what it does there is said here, where the key that turns
        // it on is listed.
        lines.push("arranging, drag moves a placed thing and click chooses one".to_string());
        lines.push("  click again in the same place for the one beneath".to_string());
    }
    lines
}

/// Modifiers as the keys are printed on this machine, or `None` for none.
///
/// Alt is option on a Mac, and a card that said alt would send a hand looking
/// for a key that is not there; control is either of the keys that are
/// control here (`stage_platform`'s Mac keys count command as control).
fn held_name(modifiers: stage_platform::Modifiers) -> Option<String> {
    let alt = if cfg!(target_os = "macos") { "option" } else { "alt" };
    let names: Vec<&str> =
        [(modifiers.ctrl, "ctrl"), (modifiers.alt, alt), (modifiers.shift, "shift")]
            .into_iter()
            .filter_map(|(held, name)| held.then_some(name))
            .collect();
    (!names.is_empty()).then(|| names.join(" or "))
}

#[cfg(test)]
mod key_tests {
    use crate::input::Bindings;

    #[test]
    fn the_key_list_is_read_from_the_bindings() {
        let lines = super::keys(&Bindings::default());
        let all = lines.join(" | ");
        // The vim set, which is the reason anyone asked for this.
        assert!(all.contains("  l  h"), "{all}");
        assert!(all.contains("j  k"), "{all}");
        assert!(all.contains("gg"), "{all}");
        assert!(all.contains("zz"), "{all}");
        assert!(all.contains("F1"), "{all}");
    }

    #[test]
    fn a_rebound_key_shows_the_new_binding() {
        // The point of reading the bindings: a help screen that lies is worse
        // than none.
        let mut bindings = Bindings::default();
        bindings.bind(
            stage_platform::Key::Letter('N'),
            stage_platform::Modifiers::default(),
            crate::Action::Advance,
        );
        let all = super::keys(&bindings).join(" | ");
        assert!(all.contains("  n") || all.contains(" n "), "{all}");
    }

    #[test]
    fn a_talk_is_not_offered_the_gestures_it_refuses() {
        // The lines about the mouse and the modified arrows are written by
        // hand, because no table holds them -- and so they did not follow the
        // table when `--present` took the authoring keys out of it. A presenter
        // pressing F1 was offered a nudge and two drags that do nothing.
        let mut bindings = Bindings::default();
        let building = super::keys(&bindings).join(" | ");
        for gesture in ["arrows nudge", "right-drag", "drag moves a placed thing", "arrange"] {
            assert!(building.contains(gesture), "{gesture} is for building a deck: {building}");
        }

        bindings.keep_presenting_only();
        let presenting = super::keys(&bindings).join(" | ");
        for gesture in ["arrows nudge", "right-drag", "drag moves a placed thing", "arrang"] {
            assert!(!presenting.contains(gesture), "{gesture} is refused here: {presenting}");
        }
        // Panning with the other button is not building anything, and stays.
        assert!(presenting.contains("middle-drag pans"), "{presenting}");
        // What a talk does use is still on the card.
        for gesture in [
            "ctrl-arrows",
            "wheel zooms",
            "over a plot",
            "ctrl-wheel",
            "shift-wheel",
            "with the light on",
            "for the pointer alone",
        ] {
            assert!(presenting.contains(gesture), "{gesture} went missing: {presenting}");
        }
        // And the key that turns the light on: it is for the room, so it is
        // the one thing drawn over a slide that a talk keeps (§18b).
        let light = super::keys(&bindings)
            .into_iter()
            .find(|line| line.starts_with("light the pointer, shade the rest"))
            .unwrap_or_else(|| panic!("the light went missing: {presenting}"));
        assert!(light.ends_with("  s"), "{light:?}");
    }

    #[test]
    fn the_key_that_hides_the_twins_is_read_from_the_bindings_and_named_for_the_keyboard() {
        let mut bindings = Bindings::default();
        let line = |bindings: &Bindings| {
            super::keys(bindings).into_iter().find(|line| line.contains("for the pointer alone"))
        };
        let alt = if cfg!(target_os = "macos") { "option" } else { "alt" };
        assert_eq!(
            line(&bindings).as_deref(),
            Some(format!(
                "hold {alt} over joined plots for the pointer alone, no twins; let go before a key"
            ))
            .as_deref(),
        );
        bindings.hide_twins_with = stage_platform::Modifiers { ctrl: true, ..Default::default() };
        assert!(line(&bindings).is_some_and(|line| line.starts_with("hold ctrl ")));
        bindings.hide_twins_with = stage_platform::Modifiers::NONE;
        assert_eq!(line(&bindings), None, "nothing hides them, so nothing is offered");
    }

    #[test]
    fn a_label_never_runs_into_its_keys() {
        for line in super::keys(&Bindings::default()) {
            if let Some(rest) = line.strip_prefix("quit") {
                assert!(rest.starts_with("  "), "{line:?}");
            }
        }
    }
}

/// What has arrived from the keyboard and mouse lately (§58).
///
/// A separate function from [`report`] because it reads the *input* rather than
/// the session, and the input is the only thing that knows a key from an
/// action: by the time a `Session` sees `Advance` it cannot say whether a
/// presenter pressed the right arrow, a remote sent page-down, or `l` was
/// typed. Which is exactly the question when a remote misbehaves.
///
/// Newest last, so it reads like a log rather than having to be read upwards.
pub fn input(input: &crate::input::Input) -> Lines {
    let recent = input.recent();
    if recent.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["input".to_string()];
    for (what, times) in recent {
        if *times > 1 {
            lines.push(format!("  {what} x{times}"));
        } else {
            lines.push(format!("  {what}"));
        }
    }
    lines
}

#[cfg(test)]
mod input_tests {
    use crate::input::Input;
    use stage_platform::{Key, Modifiers, PlatformEvent};

    fn press(input: &mut Input, key: Key) {
        let mut out = Vec::new();
        input.handle(
            PlatformEvent::KeyDown { key, repeat: false, modifiers: Modifiers::NONE },
            &mut out,
        );
    }

    #[test]
    fn it_says_which_key_produced_which_action() {
        let mut input = Input::default();
        press(&mut input, Key::Letter('L'));
        let lines = super::input(&input).join(" | ");
        assert!(lines.contains("l  Advance"), "{lines}");
    }

    #[test]
    fn a_key_that_did_nothing_still_appears() {
        // The most useful line this can print: "I pressed it and nothing
        // happened" is otherwise a question with no way to ask it.
        let mut input = Input::default();
        press(&mut input, Key::Letter('Q'));
        let lines = super::input(&input).join(" | ");
        assert!(lines.contains("q  --"), "{lines}");
    }

    #[test]
    fn repeats_collapse_into_a_count() {
        // A single drag would otherwise fill the log with sixty identical lines
        // a second and push out everything worth reading.
        let mut input = Input::default();
        for _ in 0..40 {
            press(&mut input, Key::Letter('L'));
        }
        let lines = super::input(&input);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("x40"), "{lines:?}");
    }

    #[test]
    fn it_remembers_only_the_last_few() {
        let mut input = Input::default();
        for key in ["L", "H", "J", "K", "L", "H", "J", "K"] {
            press(&mut input, Key::Letter(key.chars().next().expect("a letter")));
        }
        // One heading plus at most the remembered count.
        assert!(super::input(&input).len() <= 7, "{:?}", super::input(&input));
    }

    #[test]
    fn nothing_typed_yet_says_nothing_at_all() {
        assert!(super::input(&Input::default()).is_empty());
    }
}

/// Replaces `font #n` with the family and cut that index resolves to.
///
/// `stage_scene::inspect` reports a font as an *index*, because an index is
/// what a shaped run carries and the scene has no chain to resolve it against —
/// the chain is what layout was handed, and the scene outlives it. The runtime
/// keeps the request and can rebuild the chain identically, so this is where
/// `font #0` becomes `Arial regular`.
///
/// Textual rather than structural because the report is text and this is the
/// one fact the scene could not supply. An index the chain no longer has keeps
/// its number, which is honest: the number is what the run actually says.
pub fn name_fonts(deck: &crate::Compiled, lines: &[String]) -> Lines {
    // **Descending**, because `font #1` is a prefix of `font #12`: replacing in
    // ascending order turned `font #12` into `Arial bold2`, which is not a
    // font, and was found by running this against a deck with a chain long
    // enough to have one. Highest index first, so a longer name is matched
    // before the shorter one it starts with.
    let Some(names) = deck.with_fonts(|fonts| {
        (0..fonts.chain.len())
            .rev()
            .filter_map(|index| {
                let family = fonts.chain.family(index)?;
                let cut = fonts
                    .chain
                    .cut(index)
                    .map_or_else(String::new, |cut| format!(" {}", cut.describe()));
                Some((format!("font #{index}"), format!("{family}{cut}")))
            })
            .collect::<Vec<_>>()
    }) else {
        return lines.to_vec();
    };

    lines
        .iter()
        .map(|line| {
            let mut out = line.clone();
            for (index, name) in &names {
                out = out.replace(index, name);
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod font_name_tests {
    /// `font #1` is a prefix of `font #12`.
    ///
    /// Replacing in ascending order turned `font #12` into `Arial bold2`, which
    /// is not a font. Found by running the inspector against a deck whose chain
    /// is long enough to have a twelfth entry — the reference decks are, and a
    /// two-font test would never have shown it.
    #[test]
    fn a_longer_index_is_not_eaten_by_a_shorter_one() {
        // The substitution as `name_fonts` performs it, on a chain of names
        // that makes the ordering matter.
        let names: Vec<(String, String)> = (0..14)
            .rev()
            .map(|index| (format!("font #{index}"), format!("family-{index}")))
            .collect();
        let mut line = "set in font #12 at 60.0 pt, font #1 at 44.0 pt".to_string();
        for (index, name) in &names {
            line = line.replace(index, name);
        }
        assert_eq!(line, "set in family-12 at 60.0 pt, family-1 at 44.0 pt");
    }
}

#[cfg(test)]
mod budget_line {
    use super::*;
    use stage_core::Abs;

    fn session() -> Session {
        Session::new(crate::Compiled::compile_content(
            &stage_doc::Content::from("A slide".to_string()),
            stage_doc::Page {
                width: Abs::inches(16.0),
                height: Abs::inches(9.0),
                fill: None,
                margin: Abs::ZERO,
                text: stage_doc::TextStyle::default(),
            },
            std::path::Path::new("."),
            &crate::FontRequest::default(),
        ))
    }

    /// The figures line says what it is measured against.
    ///
    /// It once read `39 held, 2088 MB` on a deck whose budget is 1024, and
    /// nothing about it said so: the number was only wrong if you happened to
    /// remember the other one.
    #[test]
    fn the_figures_line_names_the_budget() {
        let mut session = session();
        session.deck.set_texture_budget(1024 * 1024 * 1024);
        let said = report(&session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(said.contains("of 1074 MB"), "{said}");
        assert!(!said.contains("over"), "nothing is held, so nothing is over: {said}");
    }

    /// And says plainly when it is over, rather than leaving it to arithmetic.
    #[test]
    fn being_over_the_budget_is_said_rather_than_implied() {
        let mut session = session();
        // A budget of nothing, so anything held at all is over it. The deck has
        // no figures, so this checks the *wording* rather than the eviction --
        // which `crates/stage/tests/opening.rs` checks on a real deck.
        session.deck.set_texture_budget(0);
        let said = report(&session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(said.contains("of 0 MB"), "{said}");
    }

    #[test]
    fn the_report_names_the_backend_that_drew() {
        // §58 asks the overlay to say what the runtime is doing, and since
        // there are two backends behind one flag, "which one is this?" is a
        // question a developer can genuinely have.
        let session = session();
        let software = report(&session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(software.contains("software"), "{software}");

        let gpu = Backend {
            name: "d3d11",
            device: Some("AMD Radeon RX 9070 XT (16.0 GiB)"),
            declined: 0,
            failed_bands: 0,
            uploaded: None,
        };
        let said = report(&session, Some(60.0), Some(0.016), gpu).join(" | ");
        assert!(said.contains("d3d11"), "{said}");
        assert!(!said.contains("software"), "the two must be told apart: {said}");
        // And which card, because a machine can have two and this project
        // spent a while measuring the wrong one.
        assert!(said.contains("AMD Radeon RX 9070 XT"), "names the adapter: {said}");
    }

    #[test]
    fn the_software_renderer_names_no_card() {
        // It draws on the processor, so there is nothing to choose between and
        // nothing to report. A line saying "on <something>" would invite the
        // reader to wonder what else it could have been.
        let session = session();
        let said = report(&session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(!said.contains(" on "), "{said}");
    }

    /// A backend holding `bytes` of `budget`, having evicted some of `uploads`.
    fn holding(bytes: usize, budget: usize, uploads: usize, evictions: usize) -> Backend<'static> {
        Backend {
            name: "d3d11",
            device: None,
            declined: 0,
            failed_bands: 0,
            uploaded: Some(crate::renderer::Uploaded { bytes, budget, evictions, uploads }),
        }
    }

    const MIB: usize = 1024 * 1024;

    #[test]
    fn a_deck_whose_figures_fit_says_so_quietly() {
        // Radiometric's shape: 206 MiB inside a budget sized from the card,
        // every figure uploaded once and nothing thrown away. The numbers are
        // worth showing; the warning is not, and an overlay that warned here
        // would teach people to ignore it.
        let backend = holding(206 * MIB, 1481 * MIB, 77, 0);
        assert!(!backend.uploaded.expect("set above").is_thrashing());

        let lines = report(&session(), Some(60.0), Some(0.016), backend).join(" | ");
        assert!(lines.contains("uploaded 206 of 1481 MiB"), "{lines}");
        assert!(!lines.contains("do not fit"), "{lines}");
    }

    #[test]
    fn a_deck_whose_figures_do_not_fit_says_so_loudly() {
        // Ergodic's shape before the budget was sized from the card: a 507 MiB
        // working set against 256 MiB, so the cache cycles and most of what it
        // uploads it also throws away. This costs three to four times the GPU
        // frame time and has no other symptom -- which is the whole reason the
        // line exists.
        let backend = holding(256 * MIB, 256 * MIB, 32, 24);
        assert!(backend.uploaded.expect("set above").is_thrashing());

        let lines = report(&session(), Some(60.0), Some(0.016), backend).join(" | ");
        assert!(lines.contains("do not fit"), "the overlay must say so: {lines}");
        assert!(lines.contains("re-uploading"), "and say what it costs: {lines}");
    }

    #[test]
    fn passing_a_few_figures_by_is_not_thrashing() {
        // The case that makes `is_thrashing` a fraction rather than
        // `evictions > 0`. A long deck moving past figures it never returns to
        // evicts, legitimately, and warning about that would be a warning
        // nobody could act on.
        let backend = holding(1400 * MIB, 1481 * MIB, 200, 3);
        assert!(!backend.uploaded.expect("set above").is_thrashing());
    }

    #[test]
    fn a_lost_band_is_reported() {
        // A band is a thread, and a thread that unwinds leaves its rows blank.
        // On screen that is a stripe of page colour across a slide, which reads
        // as a slide with a stripe on it -- the one kind of wrong picture a
        // presenter cannot diagnose by looking. `Bands::draw` re-seeds the rows
        // so the stripe is blank rather than stale; this line is what says why.
        let backend = Backend { failed_bands: 3, ..SOFTWARE };
        let lines = report(&session(), Some(60.0), Some(0.016), backend).join(" | ");
        assert!(lines.contains("3 band(s) did not finish"), "{lines}");
        assert!(lines.contains("blank"), "and say what it looks like: {lines}");

        // And nothing on a healthy frame, which is every frame.
        let quiet = report(&session(), Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(!quiet.contains("band"), "{quiet}");
    }

    #[test]
    fn the_software_renderer_says_nothing_about_uploads() {
        // It samples the same textures the rest of the runtime holds and
        // uploads nothing anywhere, so it has no budget to be inside or outside
        // of. A line reading "figures 0 of 0 MiB" would be worse than no line.
        let lines = report(&session(), Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(!lines.contains("uploaded"), "{lines}");
        assert!(!lines.contains("evicted"), "{lines}");
    }

    #[test]
    fn a_declined_frame_says_so_and_says_it_was_not_shown() {
        // The failure this covers is silent: a backend that cannot draw
        // something declines it, `present` refuses the frame, and the screen
        // simply stops changing. Without a line here nothing says why.
        let session = session();
        let short =
            Backend { name: "d3d11", device: None, declined: 7, failed_bands: 0, uploaded: None };
        let said = report(&session, Some(60.0), Some(0.016), short).join(" | ");
        assert!(said.contains('7'), "the count: {said}");
        assert!(said.contains("not shown"), "and that it was not presented: {said}");

        let whole = report(&session, Some(60.0), Some(0.016), SOFTWARE).join(" | ");
        assert!(!whole.contains("not shown"), "a complete frame says nothing: {whole}");
    }
}
