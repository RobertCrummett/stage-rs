//! What to do with a compiled presentation.
//!
//! Show it, check it, write it out. These are operations on a [`Compiled`],
//! deliberately not on a source file: a deck written in Rust and a document
//! read from disk arrive here as the same thing, and get the same treatment.
//! Before this module existed the command-line tool owned all of it, which
//! meant a Rust deck could only have had a second copy that drifted.
//!
//! Each returns a process exit code rather than printing and exiting, so a
//! test can call one.

use std::path::PathBuf;

use stage_core::{Color, Severity, Transform};
use stage_export_pdf::{Bitmap, Font as PdfFont, PageSetup};
use stage_render::{Canvas, scene_render};
use stage_runtime::outline::shown;
use stage_runtime::{Action, Compiled, Fonts, Program, Session};

/// How many device pixels one point becomes, and how tall the image is.
///
/// **A page with no width makes an infinite scale**, and nothing downstream
/// notices: `f64::from(1920) / 0.0` is `inf`, the height comes out as
/// `inf.round() as u32`, which saturates to `u32::MAX`, and `Canvas::filled`
/// is then asked for a hundred and thirty-two terabytes. The process dies with
/// an allocation failure and no message, which is the one outcome §34 forbids
/// for anything a sentence could cover.
///
/// The page comes from the deck rather than the command line, so this is not a
/// mistyped argument the way a width is: the right place to catch it is
/// `Deck::compile`, which could say it once with the rest of the diagnostics.
/// Until it does, every verb that turns a page into pixels asks here, because a
/// guard that is missing from one of them is a guard nobody can rely on.
fn framing(page: stage_core::Size, width: u32) -> Result<(f64, u32), String> {
    let (w, h) = (page.width.to_pt(), page.height.to_pt());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(format!(
            "the page is {w} x {h} pt, which cannot be drawn: give the deck a \
             `.size(inches(..), inches(..))` with something in it"
        ));
    }
    let scale = f64::from(width) / w;
    let height = (h * scale).round().max(1.0);
    // The page is sane and the width is bounded by the command line, so this
    // cannot overflow; belt and braces rather than an `as` cast that saturates
    // silently if either of those ever stops being true.
    let height = if height <= f64::from(u32::MAX) { height as u32 } else { u32::MAX };
    Ok((scale, height))
}

/// Prints a deck's diagnostics, returning `1` if any were errors.
///
/// `name` is what the diagnostics point at — a file name, or the deck's title
/// when there is no file. `source` is the text they quote from, which is empty
/// for a deck written in Rust: its diagnostics come from layout and resources,
/// which have no line to show, and the ones that would have had a line were
/// caught by `rustc` before this ran.
pub fn report(compiled: &Compiled, name: &str, source: &str) -> i32 {
    let mut errors = 0;
    for diagnostic in compiled.diagnostics.items() {
        println!("{}", diagnostic.render(name, source));
        if diagnostic.severity == Severity::Error {
            errors += 1;
        }
    }
    i32::from(errors > 0)
}

/// Opens the presentation in a window.
pub fn present(
    compiled: Compiled,
    title: &str,
    programs: &[Program],
    // How the deck asked to open: its fit, and whether slides keep the view.
    // What the line says overrules both, and the two are kept apart all the
    // way down so that the `resume:` line carries only what a hand changed.
    // Then its own crosshair and its own pointer, which no line overrules.
    opening: (
        stage_runtime::Fit,
        bool,
        Option<stage_platform::CrosshairLook>,
        Option<stage_platform::PointerLook>,
    ),
    resume: &stage_runtime::Resume,
    code: i32,
) -> i32 {
    if compiled.is_empty() {
        eprintln!("nothing to present: {title} produced no slides");
        return code.max(1);
    }
    // Said before a window is asked for, in words: the platform's refusal is
    // an error code with nothing behind it, and what a presenter needs is what
    // does work here.
    if !cfg!(any(windows, target_os = "macos")) {
        eprintln!(
            "{title} cannot be presented on this system yet: this build of stage opens a \
             presentation window on Windows and macOS. Everything else works here -- `check`, \
             `render`, `pdf`, `record` and `package` -- and draws the same pixels"
        );
        return code.max(2);
    }
    // Under a watcher, none of this. It is written for somebody who typed the
    // command, and a reload loop reprints all of it on every save — over the
    // top of the rustc line, which is the one that matters when something is
    // wrong. The watcher says the one thing worth saying per rebuild.
    if !resume.reload {
        println!("{} slide(s); showing 1", compiled.len());
        if !programs.is_empty() {
            println!("{} external program(s)", programs.len());
        }
        if let Some((slide, step)) = resume.at {
            println!("opening at slide {slide}, step {step}");
        }
    }

    let options = stage_runtime::Options {
        title: title.to_string(),
        programs: programs.to_vec(),
        at: resume.at,
        overlays: resume.overlays,
        reload: resume.reload,
        software: resume.software,
        adapter: resume.adapter.clone(),
        present: resume.present,
        fit: opening.0,
        fit_now: resume.fit,
        keep_view: opening.1,
        keep_view_now: resume.keep_view,
        window: resume.window,
        camera: resume.camera,
        panes: resume.panes.clone(),
        blends: resume.blends.clone(),
        plots: resume.plots.clone(),
        spotlight: resume.spotlight,
        moved: resume.moved.clone(),
        focused: !resume.unfocused,
        fullscreen: resume.fullscreen,
        crosshair: opening.2,
        pointer: opening.3,
        ..stage_runtime::Options::default()
    };
    match stage_runtime::run(compiled, &options) {
        // Where it was left, so the next run can be told to open there. Printed
        // rather than remembered: a file beside the executable would be state
        // this program does not otherwise keep, and a shell can read a line.
        Ok(left) => {
            // Not for a handover, which the watcher asked about while the
            // window was still up and has already acted on. Said when a person
            // closed the window, which under a watcher is also how they stop
            // it, and always when nobody is watching at all.
            if !left.reload {
                println!("left at {}.{}", left.slide, left.step);
                // And everything else worth coming back to, as the arguments
                // that would do it. `watch` passes this back verbatim without
                // knowing what is in it, so a new thing worth restoring is
                // added in `LeftAt::arguments` and nowhere else.
                println!("resume: {}", left.arguments());
            }
            // A talk that was given up on must not exit 0: the renderer failed
            // every frame for a second and the runtime stopped, having said so
            // on stderr. The position above is still printed, because losing a
            // window is exactly when somebody wants it back.
            after_presenting(code, left.failed.as_deref())
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// What a finished presentation exits with.
///
/// `failed` is what the runtime says when it gave up mid-talk — the renderer
/// failed every frame for a second, so it stopped and said why on stderr. That
/// still returns `Ok`, because the *position* is the answer a presenter wants
/// at exactly that moment (`LeftAt::failed`), and printing where they were is
/// not the same as saying nothing went wrong.
///
/// Split out from [`present`] because the decision can then be tested: reaching
/// it otherwise needs a window and a renderer that fails.
fn after_presenting(code: i32, failed: Option<&str>) -> i32 {
    if failed.is_some() { code.max(1) } else { code }
}

/// Lists the graphics adapters a presentation could run on.
///
/// The counterpart to `fonts`, and there for the same reason: §6 says a
/// substituted font is the failure that shows up on the projector, and a
/// presentation running on the weaker of two cards is the same kind of failure
/// -- silent, invisible, and only noticed as "this feels heavy". This project
/// ran on the wrong one of two adapters for a while with nothing anywhere
/// saying so.
///
/// Marks the one that would be chosen, so the question "which card will this
/// present on?" has an answer that does not require starting a talk.
///
/// Elsewhere than Windows there is no GPU backend to choose a card for, and
/// this says so.
#[cfg(not(windows))]
pub fn adapters() -> i32 {
    println!(
        "no graphics adapters are chosen between on this system: this build draws in software"
    );
    0
}

/// Lists the graphics adapters a presentation could run on (see above).
#[cfg(windows)]
pub fn adapters() -> i32 {
    let found = match stage_runtime::adapters() {
        Ok(found) => found,
        Err(error) => {
            eprintln!("cannot list adapters: {error}");
            return 1;
        }
    };
    if found.is_empty() {
        println!("no graphics adapters");
        return 0;
    }
    let chosen = stage_runtime::preferred_adapter(&found);
    let primary = stage_platform::primary_display();
    for (index, adapter) in found.iter().enumerate() {
        let mark = if Some(index) == chosen { "*" } else { " " };
        let outputs = adapter.outputs.unwrap_or(0);
        // Which displays, by name, and which of them is the primary: the
        // difference between "drives a display" and "drives the one a talk
        // opens on" is what the policy turns on, so the listing shows it.
        let displays: Vec<String> = adapter
            .displays
            .iter()
            .map(|screen| {
                let name = screen.name.trim_start_matches("\\\\.\\");
                if primary == Some(screen.monitor) {
                    format!("{name} (primary)")
                } else {
                    name.to_string()
                }
            })
            .collect();
        let named =
            if displays.is_empty() { String::new() } else { format!(": {}", displays.join(", ")) };
        println!(
            "{mark} {index}  {adapter}  [{}]  {outputs} display(s){named}",
            adapter.vendor_name()
        );
    }
    match chosen {
        Some(_) => println!(
            "\n* is what a presentation opened on the primary display runs on: the card \
             that drives that display. --adapter N or --adapter <name> picks another, \
             and --software draws on the processor instead."
        ),
        None => println!(
            "\nnothing here but software adapters; a presentation will fall back to the \
             software renderer and say so"
        ),
    }
    0
}

/// Reports what compiled, without opening a window.
///
/// `travels` is what the deck knows about itself that a [`Compiled`] does not,
/// and is what the last line -- "would this run on another machine?" -- is
/// answered from. It used to be answered from the figures and the fonts alone,
/// so a deck that runs a Python solver, or keeps its figures in a directory a
/// package cannot reproduce, was told it would run elsewhere as it stood.
pub fn check(compiled: &Compiled, travels: &Travels<'_>, code: i32) -> i32 {
    println!("{} slide(s)", compiled.len());

    // §6: a substituted font is the failure that shows up on the projector, so
    // it is reported here whether or not anything else went wrong.
    let problems: Vec<_> = compiled.font_problems().collect();
    if problems.is_empty() {
        println!("fonts: every requested face resolved exactly");
    } else {
        println!("fonts: {} request(s) not satisfied exactly", problems.len());
        for report in problems {
            match &report.resolved {
                Some(path) => println!(
                    "  {} ({}) -> {}",
                    report.requested,
                    report.cut.describe(),
                    path.display()
                ),
                None => println!("  {} ({}) -> nothing", report.requested, report.cut.describe()),
            }
        }
    }

    // What the deck said went wrong while it compiled. Reported before anything
    // else that is merely informative, because a missing figure is the thing
    // somebody is here to find out about.
    let diagnostics = compiled.diagnostics.items();
    if diagnostics.is_empty() {
        println!("nothing wrong: every figure, font and equation resolved");
    } else {
        println!("{} diagnostic(s):", diagnostics.len());
        for diagnostic in diagnostics {
            // The severity, because a substituted font and a missing figure are
            // not the same news and a presenter reading a list needs to know
            // which of them they have.
            println!("  {}: {}", diagnostic.severity, diagnostic.message);
        }
    }

    // Then the things that are not errors and are almost certainly mistakes:
    // content placed entirely off the page, a name on nothing, a link that
    // leads nowhere. None of them reports anything on its own -- the symptom
    // is an absence -- so this is the only place they are ever said (§34).
    let page = stage_core::Size::new(compiled.page.width, compiled.page.height);
    let notes = stage_runtime::audit::look(&compiled.slides, page);
    if notes.is_empty() {
        println!(
            "nothing odd: everything placed is on the page, every name has something, and every \
             link leads somewhere"
        );
    } else {
        println!("{} thing(s) worth a look:", notes.len());
        for note in &notes {
            println!("  {note}");
        }
    }

    // Advice and not a fault, so under a heading of its own: the picture is the
    // same either way, and it is the deck that opens sooner.
    let slow = compiled.slow_figures(None);
    if !slow.is_empty() {
        println!("{} figure(s) slower to load than they need be:", slow.len());
        for figure in &slow {
            println!("  {figure}");
        }
    }

    // And whether it would survive being copied (§28, §57). Cheap: reads
    // metadata and font headers, not pixels.
    let manifest = stage_runtime::package::manifest(compiled);
    println!(
        "assets: {} file(s), {:.1} MB",
        manifest.assets.len(),
        manifest.asset_size() as f64 / 1e6
    );
    for missing in &manifest.missing {
        println!("  missing: {}", missing.display());
    }
    // The same two questions `package` asks, so the two cannot disagree: where
    // the assets would have to go, and what the deck's programs need.
    let layout = asset_prefix(compiled.root(), travels.deck_root);
    let needs = program_needs(travels.programs, travels.deck_root);
    let mut wanted: Vec<String> = manifest.withheld.iter().map(|w| w.family.clone()).collect();
    wanted.extend(needs.commands.iter().map(|command| format!("`{command}`")));
    if let Err(complaint) = &layout {
        println!("elsewhere: it would not travel -- {complaint}");
    } else if !wanted.is_empty() {
        println!(
            "elsewhere: install {} there first -- `package` writes the rest",
            wanted.join(", ")
        );
    } else if needs.outside.is_empty() {
        println!("elsewhere: it would run on another machine as it stands");
    } else {
        println!("elsewhere: it would not travel whole -- see below");
    }
    for outside in &needs.outside {
        println!(
            "  a program reads {}, which is not under the deck and would not travel",
            outside.display()
        );
    }

    // Errors fail; warnings are reported and do not. A substituted font is
    // something to know before standing up, not something that should stop a
    // build -- and a `check` that failed on every warning would be a `check`
    // people learn to ignore.
    let failed = compiled.diagnostics.has_errors() || !manifest.missing.is_empty();
    if failed { code.max(1) } else { code }
}

/// Writes every *state* to a PNG, `width` pixels across.
///
/// States rather than slides, for the reason the PDF exporter gives: §50 claims
/// a static deck and a live presentation are two representations of the same
/// scene, and a deck whose images and pages disagreed about how many there are
/// would be making that claim only half way.
///
/// The same compilation the window uses, so what this produces is what a
/// presenter would see. That makes it the tool for checking a deck over a
/// terminal, and the one the regression suite drives (§36).
pub fn render_png(
    compiled: Compiled,
    states: usize,
    prefix: &str,
    width: u32,
    bounds: bool,
    grid: stage_runtime::Grid,
    code: i32,
) -> i32 {
    if compiled.is_empty() {
        eprintln!("nothing to render: {prefix} produced no slides");
        return code.max(1);
    }

    let page = stage_core::Size::new(compiled.page.width, compiled.page.height);
    let (scale, height) = match framing(page, width) {
        Ok(framing) => framing,
        Err(complaint) => {
            eprintln!("cannot render: {complaint}");
            return code.max(1);
        }
    };
    let background = compiled.page.fill.unwrap_or(Color::WHITE);

    let mut session = Session::new(compiled);
    // The grid is the session's to draw, lines or the page's edge alone, so it
    // is switched on there as the key would.
    session.show(&stage_runtime::Overlays { grid, ..stage_runtime::Overlays::default() });
    // Frames drawn but not yet compressed. Bounded by the core count so a long
    // deck does not hold every frame in memory at once: eight megabytes each,
    // and the radiometric deck has forty-six.
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut pending: Vec<Frame> = Vec::new();
    for index in 0..states.max(1) {
        // Bounded, because a looping video never stops being about to change.
        for _ in 0..120 {
            if !session.tick(std::time::Duration::from_millis(16)) {
                break;
            }
        }

        // Drop what is over budget and far from here (ADR-0014). The frame loop
        // gets this through `sharpen`, which a batch render has no reason to
        // call -- and without it the radiometric deck peaked at 2088 MB against
        // a budget of 1024.
        session.forget_distant_figures();

        let mut canvas = Canvas::filled(width, height, background);
        let stats = match session.deck.slide(session.slide()) {
            // Across every core, as the window does. Forty-odd states at fifty
            // milliseconds each is two seconds of a batch render that need not
            // be spent, and the result is the same pixels -- which
            // `frame_cost::bands_draw_the_same_pixels_as_one_thread` checks on
            // every slide of a real deck.
            Some(scene) => scene_render::render_across(
                scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
                std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
            ),
            None => break,
        };
        // The same annotation `B` draws in the window, written to a file: the
        // names, the anchors and the offset arrows. A still you can keep open
        // beside the source while you edit it, which is what the window version
        // cannot be.
        // The coordinate system first, under the annotation and over the
        // slide, exactly as the window draws it.
        if session.gridded() {
            // The lines, and then the numbers along the edges. Through the
            // *home* camera, because a still draws the slide without one (§59)
            // -- the numbers would otherwise be pinned to the edge of a view
            // this picture is not taken through.
            let home = session.home();
            for scene in [session.grid_scene(), session.grid_numbers_through(&home)] {
                let Some(scene) = scene else { continue };
                scene_render::render(
                    &scene,
                    &mut canvas,
                    Transform::uniform_scale(scale),
                    None,
                    &session.deck.textures,
                );
            }
        }
        // *Every* placement, not only the named ones. A still has no pointer,
        // so the window's rule -- named objects plus whatever is under the hand
        // -- leaves nothing to look at; on a deck that names nothing it leaves
        // literally nothing. A picture written to a file is for studying and
        // can be zoomed into, so it gets all of them.
        if bounds
            && let Some(slide) = session.deck.slide(session.slide())
            && let Some(scene) = session.outline_scene(&stage_runtime::outline::everything(slide))
        {
            scene_render::render(
                &scene,
                &mut canvas,
                Transform::uniform_scale(scale),
                None,
                &session.deck.textures,
            );
        }

        // Drawn here, encoded elsewhere. Compressing a 1920x1080 frame takes
        // between 90 ms and a fifth of a second -- an order of magnitude more
        // than drawing one now does -- and every state's PNG is independent of
        // every other. Queued, and written out in parallel below.
        let mut bytes = vec![0u8; canvas.pixels().len() * 4];
        canvas.write_rgba8_into(&mut bytes, cores);
        let name = format!("{prefix}{}.png", index + 1);
        println!("state {}: {} shapes -> {name}", index + 1, stats.shapes_drawn);
        pending.push(Frame { name, width: canvas.width(), height: canvas.height(), bytes });
        if pending.len() >= cores
            && let Err(complaint) = write_all(std::mem::take(&mut pending))
        {
            eprintln!("{complaint}");
            return 1;
        }

        if index + 1 < states {
            session.act(&Action::Advance);
        }
    }
    if let Err(complaint) = write_all(pending) {
        eprintln!("{complaint}");
        return 1;
    }
    code
}

/// Compresses and writes a batch of frames, one thread each.
///
/// The batch is what makes it worth threading: encoding is most of what a
/// `render` costs, and each frame is independent. Bounded by the caller so that
/// a long deck does not hold all of itself in memory.
fn write_all(frames: Vec<Frame>) -> Result<(), String> {
    write_all_with(&frames, |frame| {
        let Frame { name, width, height, bytes } = frame;
        let png = stage_image::png::encode_rgba8(*width, *height, bytes)
            .ok_or_else(|| format!("cannot encode {name}"))?;
        std::fs::write(name, png).map_err(|e| format!("cannot write {name}: {e}"))
    })
}

/// [`write_all`], with what is done to each frame handed to it.
///
/// Split out so that the part with a decision in it can be tested without a
/// frame that the real encoder chokes on: **a thread that panics is a frame
/// that was not written.** Its `join` used to go through `.ok()`, which reads
/// as "ignore the uninteresting case" and discarded exactly the interesting
/// one — the panic's `Err` was dropped with the frame, and `render` and
/// `record` went on to exit 0 over a sequence with a hole in it.
fn write_all_with(
    frames: &[Frame],
    write: impl Fn(&Frame) -> Result<(), String> + Sync,
) -> Result<(), String> {
    if frames.is_empty() {
        return Ok(());
    }
    let write = &write;
    let complaints: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> =
            frames.iter().map(|frame| (frame, scope.spawn(move || write(frame)))).collect();
        handles
            .into_iter()
            .filter_map(|(frame, handle)| match handle.join() {
                Ok(written) => written.err(),
                Err(_) => Some(format!(
                    "{} was not written: the thread encoding it panicked, and said why above",
                    frame.name
                )),
            })
            .collect()
    });
    match complaints.first() {
        Some(first) => Err(first.clone()),
        None => Ok(()),
    }
}

/// Writes the deck as a PDF (§27, §56).
///
/// One page per *state*, not per slide: §50 claims a static deck and a live
/// presentation are two representations of the same scene, and this is where
/// that becomes a file. A slide with three steps exports as four pages.
///
/// And, after a slide's states, one page for each layer of each blend that none
/// of them showed whole (§19c). A blend is the one thing a *presenter* changes
/// rather than a step, so a deck can put both maps in front of an audience
/// without writing a step at all — and a handout of it would otherwise carry
/// one map and silently drop the other. See `blends::missing_layers`.
///
/// Driven through a [`Session`] for the same reason the regression harness is:
/// the pages come from the code that shows the talk, so the exported handout
/// cannot drift from what the audience saw.
pub fn export_pdf(compiled: Compiled, states: usize, path: &str, code: i32) -> i32 {
    if compiled.is_empty() {
        eprintln!("nothing to export: {path} would have no pages");
        return code.max(1);
    }

    let setup = PageSetup {
        width: compiled.page.width,
        height: compiled.page.height,
        fill: compiled.page.fill,
    };

    // Every state, in order, as the scene the presenter would be looking at.
    let mut scenes = Vec::with_capacity(states);
    let mut session = Session::new(compiled);
    // Where the current slide's pages start, so that its blends can be asked
    // what a handout of it would be missing once all of its states are in.
    let mut began = 0;
    let mut slide = session.slide();
    for index in 0..states.max(1) {
        // A state's camera move is for a presenter; a page wants where it ends
        // up. The camera itself does not reach the page — a PDF page is the
        // whole slide — but a state's *properties* settle over the same time.
        //
        // Bounded, because a looping video never stops being about to change,
        // and §27 says a dynamic object exports its *current* state rather than
        // some settled one it may not have.
        for _ in 0..120 {
            if !session.tick(std::time::Duration::from_millis(16)) {
                break;
            }
        }
        if session.slide() != slide {
            let extra = stage_runtime::blends::missing_layers(&scenes[began..]);
            scenes.extend(extra);
            began = scenes.len();
            slide = session.slide();
        }
        if let Some(scene) = session.deck.slide(session.slide()) {
            scenes.push(scene.clone());
        }
        if index + 1 < states {
            session.act(&Action::Advance);
        }
    }
    // And the last slide's, which has no following slide to trigger it.
    let extra = stage_runtime::blends::missing_layers(&scenes[began..]);
    scenes.extend(extra);

    let textures = &session.deck.textures;
    let mut images = |id| {
        textures.get(id).map(|texture| {
            let (width, height, rgba) = texture.base_rgba8();
            // Only a file the shape of the texture, which may be smaller than
            // the file is (`DEFAULT_MAX_DIMENSION`): anything a program has
            // put there since is not what is on the disk.
            let jpeg =
                session.deck.asset_path(id).and_then(|path| std::fs::read(path).ok()).filter(
                    |bytes| {
                        stage_image::jpeg::portable(bytes).is_some_and(|(across, down, _)| {
                            let shape = f64::from(across) / f64::from(down);
                            across >= width
                                && (shape * f64::from(height) / f64::from(width) - 1.0).abs() < 0.01
                        })
                    },
                );
            Bitmap { width, height, rgba, jpeg }
        })
    };
    // §27 and ADR-0008: text exports as text where the font permits it. The
    // chain is rebuilt once and the faces read out of it, because the exporter
    // has no business opening a font file any more than it has opening a
    // figure — and because the answer must be the same on every page.
    let faces = session.deck.with_fonts(embeddable_fonts).unwrap_or_default();
    let mut fonts = |index: u16| faces.get(usize::from(index)).cloned().flatten();

    let metadata = &session.deck.metadata;
    let (bytes, problems) =
        stage_export_pdf::export(&scenes, setup, metadata, &mut images, &mut fonts);
    for problem in &problems {
        eprintln!("{problem}");
    }
    if let Err(e) = std::fs::write(path, &bytes) {
        eprintln!("cannot write {path}: {e}");
        return 1;
    }
    println!("{} page(s), {} KB -> {path}", scenes.len(), bytes.len() / 1024);
    code
}

/// Every font in the chain, as the exporter can embed it, in chain order.
///
/// `None` for a face that cannot be embedded, so that the index still lines up
/// with what a scene's text runs name. Two things disqualify a font:
///
/// - **Its licence.** `OS/2.fsType` is the designer's statement about what may
///   be done with the file, and §1's "own the core" does not extend to
///   ignoring it.
/// - **No outlines at all.** A font that parses and measures but cannot be
///   drawn has nothing to embed.
/// - **A CFF this cannot convert.** A PostScript-flavoured font is embedded as
///   a CID-keyed `CFF ` table, converted from its name-keyed one, because
///   Ghostscript mis-resolves the CIDs of a name-keyed CFF however correctly
///   the wrapper is written (ADR-0008). A font already CID-keyed, or one the
///   converter cannot read, falls back to outlines.
///
/// A disqualified font is not an error and gets no diagnostic: the run is
/// written as outlines instead, which is what the whole file did until text
/// export existed, and looks identical.
fn embeddable_fonts(fonts: &Fonts<'_>) -> Vec<Option<PdfFont>> {
    (0..fonts.chain.len())
        .map(|index| {
            let font = fonts.chain.font(index)?;
            if !font.embeddable() {
                return None;
            }
            // TrueType outlines go in whole, as the container they came in.
            // PostScript ones go in as a CID-keyed CFF table on its own, which
            // is the only form both poppler and Ghostscript agree about.
            let postscript = font.outline_format() == stage_text::OutlineFormat::Cff;
            let data = if postscript {
                stage_text::to_cid_keyed(font.outline_table()?)?
            } else {
                font.data().to_vec()
            };
            let metrics = font.metrics();
            let advances = (0..metrics.glyph_count)
                .map(|glyph| font.advance(stage_text::GlyphId(glyph)).unwrap_or(0))
                .collect();
            Some(PdfFont {
                data,
                name: font
                    .postscript_name()
                    .or_else(|| font.full_name())
                    .unwrap_or_else(|| "Embedded".to_string()),
                units_per_em: metrics.units_per_em,
                ascender: metrics.ascender,
                descender: metrics.descender,
                cap_height: metrics.cap_height,
                bounding_box: metrics.bounding_box,
                italic_angle: font.italic_angle(),
                fixed_pitch: font.is_fixed_pitch(),
                postscript,
                advances,
            })
        })
        .collect()
}

/// Every named object in the deck, with where it is (§17, §58).
///
/// The finder answers this in the window; this answers it in a shell, where it
/// can be piped. Different tools: one is for "where is that thing?" while
/// presenting, and this is for "what does this deck name?" while writing one —
/// a question you ask against a whole file, with `grep`.
pub fn names(compiled: &Compiled, needle: Option<&str>, code: i32) -> i32 {
    let found = stage_runtime::finder::search(compiled, needle.unwrap_or(""));
    if found.is_empty() {
        match needle {
            Some(needle) => eprintln!("nothing in the deck is called \"{needle}\""),
            None => eprintln!("the deck names nothing"),
        }
        // Not an error: a deck that names nothing is a deck that never asked
        // the camera or a step to address anything, which is a perfectly
        // ordinary way to write a talk.
        return code;
    }

    // One line each, in deck order, with what a person would grep for first.
    // Not a table: a table is for reading and this is for `| grep`.
    for object in &found {
        let scene = compiled.slide(object.slide);
        let bounds = scene.map(|scene| scene.world_bounds(object.node));
        let size = bounds.map_or_else(String::new, |bounds| {
            format!(
                "  {:.2} x {:.2} in at ({:.2}, {:.2})",
                shown(bounds.width()),
                shown(bounds.height()),
                shown(bounds.min.x),
                shown(bounds.min.y),
            )
        });
        let where_ = object.origin.map_or_else(String::new, |origin| format!("  {origin}"));
        println!("slide {:>3}  {}{where_}{size}", object.slide + 1, object.name);
    }
    println!("{} named object(s)", found.len());

    // When several objects report one line, the line is a *helper* and this
    // listing cannot tell its calls apart. That is not a mistake -- writing a
    // helper is the point of the deck being a program -- but it is a limitation
    // of this tool with a one-word fix, and a tool that knows its own limits
    // should say so rather than let somebody wonder why three things share a
    // line.
    let mut lines: Vec<String> =
        found.iter().filter_map(|object| object.origin.map(|o| o.to_string())).collect();
    lines.sort();
    let mut repeated: Vec<(String, usize)> = Vec::new();
    for line in lines {
        match repeated.last_mut() {
            Some((seen, count)) if *seen == line => *count += 1,
            _ => repeated.push((line, 1)),
        }
    }
    for (line, count) in repeated.into_iter().filter(|(_, count)| *count > 1) {
        // Two statements rather than one continued string: `cargo fmt` reflows
        // a `\` continuation onto one line and keeps the indentation as
        // spaces, which puts a gap in the middle of the sentence. It has done
        // that twice now.
        println!("note: {count} of them report {line}.");
        println!("      Mark that helper `#[track_caller]` and each call reports its own line.");
    }
    code
}

/// Prints one slide's scene, or one object in it (§41, §58).
pub fn inspect(compiled: &Compiled, slide: usize, name: Option<&str>, code: i32) -> i32 {
    let Some(scene) = compiled.slide(slide) else {
        eprintln!("no slide {}: the deck has {}", slide + 1, compiled.len());
        return code.max(1);
    };

    let Some(name) = name else {
        print!("{}", stage_scene::inspect::tree(scene));
        return code;
    };

    let Some(id) = stage_core::Name::new(name).and_then(|name| scene.find(&name)) else {
        eprintln!("slide {} has nothing named \"{name}\"", slide + 1);
        // What it *does* name, since being told the answer is not there is
        // half an answer and the other half is one line away.
        let names: Vec<String> = scene
            .nodes()
            .iter()
            .filter_map(|node| node.name.as_ref().map(|n| n.as_str().to_string()))
            .collect();
        if names.is_empty() {
            eprintln!("  it names nothing at all");
        } else {
            eprintln!("  it names: {}", names.join(", "));
        }
        return code.max(1);
    };
    // Through `name_fonts`, so a shell answers the same question the window
    // does: `font #0` is a fact about the chain and not one anybody asked.
    let report = stage_scene::inspect::explain(scene, id);
    let lines: Vec<String> = report.lines().map(str::to_string).collect();
    for line in stage_runtime::debug::name_fonts(compiled, &lines) {
        println!("{line}");
    }
    code
}

/// Records the deck as a sequence of frames (§59).
///
/// # Why this is nearly free
///
/// [`Session::tick`] takes the elapsed time as an *argument* rather than
/// reading a clock, which was done so that the same sequence of steps always
/// produces the same frames. That is the property a recording needs: advance
/// the clock in equal steps, draw after each, and what comes out is what a
/// presenter would have seen — camera moves, fades, everything the state system
/// drives. §59 asks that the same machinery drive both, and this is what that
/// buys.
///
/// # What it does that `render` does not
///
/// `render` writes one image per state and ignores the camera, because a
/// regression image wants the whole slide every time. A recording is the other
/// thing: it follows the camera, it draws the frames *between* states while a
/// move is in progress, and it holds on each state long enough to read.
///
/// Figures are sharpened to the resolution the camera asks for before each
/// state is drawn, rather than during it. A recording is not live, so there is
/// no reason to show a viewer the coarse image first.
///
/// **And waited for.** `Session::sharpen` answers "something arrived", not
/// "nothing is outstanding": a detail window requested on one call is still
/// being decoded when the next says `false`. Taken as "settled", that let the
/// loop draw the first frames of a state at whatever sharpness the decoder
/// happened to have reached, which makes a recording depend on a worker
/// thread's timing — and the byte-identical-recording property (§59) held only
/// while a hold outlasted a decode. It now waits for a stretch with nothing
/// arriving, bounded by [`SETTLE_WITHIN`], so a wedged decoder costs a moment
/// rather than the recording.
pub fn record(
    compiled: Compiled,
    states: usize,
    prefix: &str,
    fps: u32,
    hold: f64,
    width: u32,
    code: i32,
) -> i32 {
    if compiled.is_empty() {
        eprintln!("nothing to record: {prefix} produced no slides");
        return code.max(1);
    }
    let fps = fps.clamp(1, 240);
    // The command line refuses a hold that is not a finite number of seconds;
    // this is the same rule for anything else that calls `record`, and it is
    // worth stating twice because the failure is not an error. The frame count
    // below is `(fps * hold).round() as usize`, and an `as` cast *saturates*:
    // an infinite hold recorded `usize::MAX` frames rather than failing.
    let hold = if hold.is_finite() { hold.clamp(0.0, MOST_HOLD) } else { 2.5 };
    let step = std::time::Duration::from_secs_f64(1.0 / f64::from(fps));
    let page = stage_core::Size::new(compiled.page.width, compiled.page.height);
    let (scale, height) = match framing(page, width) {
        Ok(framing) => framing,
        Err(complaint) => {
            eprintln!("cannot record: {complaint}");
            return code.max(1);
        }
    };
    let background = compiled.page.fill.unwrap_or(Color::WHITE);

    let mut session = Session::new(compiled);
    let framing = Framing { width, height, scale, background };
    // Frames drawn but not yet compressed, as in `render_png`. Recording a
    // talk writes thousands of these and compression is most of the cost.
    let mut pending: Vec<Frame> = Vec::new();
    let mut frame = 0usize;
    for index in 0..states.max(1) {
        // Everything the camera will want, before the first frame of the state
        // rather than during it -- and *finished*, rather than merely not
        // having arrived in the last call. See the note on this function.
        settle(&mut session, scale);

        // The move into this state, drawn frame by frame, then the pause on it.
        //
        // Driven by whether the *transition* is still running rather than by
        // whether anything is moving: a looping video never stops moving, and
        // asking the wrong question recorded twenty seconds of "transition" for
        // a slide that has one on it. Still bounded, since a deck is free to
        // ask for a very long move.
        let mut moving = 0usize;
        let mut drawn = 0usize;
        while session.is_transitioning() && moving < fps as usize * 10 {
            if let Err(e) = write_frame(&session, prefix, frame + drawn + 1, framing, &mut pending)
            {
                eprintln!("{e}");
                return 1;
            }
            session.tick(step);
            moving += 1;
            drawn += 1;
        }
        let holding = (f64::from(fps) * hold).round().max(1.0) as usize;
        for _ in 0..holding {
            if let Err(e) = write_frame(&session, prefix, frame + drawn + 1, framing, &mut pending)
            {
                eprintln!("{e}");
                return 1;
            }
            // Ticked *after* drawing, so the first frame of a state is the
            // state as it is entered rather than one step into it.
            session.tick(step);
            drawn += 1;
        }
        frame += drawn;
        println!("state {}: {drawn} frame(s), {moving} of them moving", index + 1);

        if index + 1 < states {
            session.act(&Action::Advance);
        }
    }

    // Whatever the last batch did not fill. Without this the final frames are
    // drawn, queued and silently never written, and a recording short at the
    // end looks like a talk that was cut off rather than like a bug.
    // `no_frame_is_drawn_and_then_dropped` fails without it.
    if let Err(complaint) = write_all(pending) {
        eprintln!("{complaint}");
        return code.max(1);
    }

    println!("{frame} frame(s) at {fps}/s -> {prefix}00001.png ...");
    // §59 says video export is eventual. Until it is, say the one command that
    // turns this into a film, rather than leaving a directory of numbers.
    println!(
        "  ffmpeg -framerate {fps} -i {prefix}%05d.png -c:v libx264 -pix_fmt yuv420p talk.mp4"
    );
    code
}

/// The longest a state may be held, in seconds.
///
/// Ten minutes, which is longer than any state of any talk and short enough
/// that a mistyped number is a wait rather than a hang.
const MOST_HOLD: f64 = 600.0;

/// How long to wait for the figures of one state to finish arriving.
///
/// Bounded, because the alternative to a bound is a recording that never
/// returns if a decoder wedges, and it is paid per state. Long enough to cover
/// reading one figure at full resolution, which is what is being waited for.
const SETTLE_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// How long nothing may arrive before the figures count as settled.
///
/// A decode that is *running* delivers into `sharpen`, so a stretch with
/// nothing arriving and nothing left loading means nothing is on its way. Long
/// enough to cover the gap between a request being made and its answer landing;
/// short enough to cost a recording nothing worth measuring.
const QUIET_FOR: std::time::Duration = std::time::Duration::from_millis(150);

/// Waits until the figures for the state about to be drawn have stopped
/// arriving.
///
/// `Session` knows exactly when nothing is outstanding — it keeps the set of
/// requests in flight — and does not say so from outside, which is why this
/// asks the question the long way round. If that ever becomes a method, this
/// becomes a loop on it.
fn settle(session: &mut Session, scale: f64) {
    let deadline = std::time::Instant::now() + SETTLE_WITHIN;
    let mut quiet_since = std::time::Instant::now();
    loop {
        let arrived = session.sharpen(scale);
        let loading = session.deck.still_loading() > 0 || session.sharpening();
        if arrived || loading {
            quiet_since = std::time::Instant::now();
        } else if quiet_since.elapsed() >= QUIET_FOR {
            return;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        // A moment, rather than spinning: what is being waited for happens on
        // another thread, and taking a core away from it makes the wait longer.
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// How a recording's frames are drawn: the size, the scale, what is behind.
///
/// Four values that never travel apart, and clippy was right that eight
/// parameters is too many — they are one description of the picture.
#[derive(Clone, Copy)]
struct Framing {
    width: u32,
    height: u32,
    scale: f64,
    background: Color,
}

/// A frame drawn and waiting to be compressed.
struct Frame {
    name: String,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

/// Draws one frame of a recording and writes it.
///
/// Through the camera, unlike `render`: a recording follows the presentation
/// rather than cataloguing it.
fn write_frame(
    session: &Session,
    prefix: &str,
    number: usize,
    framing: Framing,
    pending: &mut Vec<Frame>,
) -> Result<(), String> {
    let Framing { width, height, scale, background } = framing;
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut canvas = Canvas::filled(width, height, background);
    if let Some(scene) = session.deck.slide(session.slide()) {
        scene_render::render_across(
            scene,
            &mut canvas,
            session.view(scale),
            None,
            &session.deck.textures,
            cores,
        );
    }
    let name = format!("{prefix}{number:05}.png");
    let mut bytes = vec![0u8; canvas.pixels().len() * 4];
    canvas.write_rgba8_into(&mut bytes, cores);
    pending.push(Frame { name, width: canvas.width(), height: canvas.height(), bytes });
    if pending.len() >= cores {
        write_all(std::mem::take(pending))?;
    }
    Ok(())
}

/// Assembles everything a deck needs onto another machine (§28, §57).
///
/// A built deck is an executable and presenting must not require a toolchain,
/// so the unit that travels is the executable plus what it reads. This writes
/// that unit into a directory: the executable, the figures and video frames the
/// deck actually names, and the fonts whose licence permits them to travel.
///
/// # What it will not do
///
/// Copy a font it found on the machine. The rule is provenance, not
/// permission (§57, and `stage_runtime::package`): `OS/2.fsType` says whether a
/// font may be *embedded in a document*, and copying the file beside an
/// executable is redistribution, which a font file carries no answer to. So a
/// font travels only if this project bundles it. Arial and Times New Roman are
/// licensed to a machine rather than to a presentation; a package reports them
/// as something the other machine must supply, which is a thing a presenter
/// can act on the night before rather than discover on stage.
///
/// # Where the assets go
///
/// Where the *packaged* deck will look, which is not the same as "at the path
/// the deck named them by" and for a long time was taken to be. A deck says
/// `.assets(deck_root!().join("assets"))` and `image("earth.jpg")`; copied to
/// another machine its root is the package directory, so it reads
/// `assets/earth.jpg` there. The figure used to be written to `earth.jpg`, one
/// level up from where anything would look for it, under a line saying the
/// package would run with nothing else installed. [`asset_prefix`] is the
/// missing `assets/`.
///
/// # And the programs
///
/// A deck's external programs (§23) are part of what it needs and were not
/// part of what this wrote. A script the deck names that sits under the deck
/// is copied to the same place under the package; the *command* that runs it
/// -- `python` -- cannot be, and is reported the way a withheld font is. What
/// a script itself imports is not followed: that is a question about another
/// language, and the note says so rather than guessing.
pub fn package(
    compiled: &Compiled,
    title: &str,
    travels: &Travels<'_>,
    into: &str,
    code: i32,
) -> i32 {
    let manifest = stage_runtime::package::manifest(compiled);
    let root = std::path::Path::new(into);

    // Before anything is written: a package whose figures would be somewhere
    // the deck never looks is worse than no package, because it is believed.
    let prefix = match asset_prefix(compiled.root(), travels.deck_root) {
        Ok(prefix) => prefix,
        Err(complaint) => {
            eprintln!("cannot package {title}: {complaint}");
            return code.max(1);
        }
    };
    let needs = program_needs(travels.programs, travels.deck_root);
    // The same rule for each figure as for the directory they are kept in:
    // `image("../shared/map.png")` would be written beside the package, and one
    // named by its full path would be copied over itself.
    if let Some(item) = manifest.assets.iter().find(|item| !stays_inside(&item.to)) {
        eprintln!(
            "cannot package {title}: it names {}, which is outside the directory its assets are \
             kept in. A copy of it somewhere else would not find that; keep the file under {}",
            item.to.display(),
            compiled.root().display()
        );
        return code.max(1);
    }

    if let Err(e) = std::fs::create_dir_all(root) {
        eprintln!("cannot make {into}: {e}");
        return code.max(1);
    }

    // The executable itself, under the name it already has.
    let mut copied = 0usize;
    match std::env::current_exe() {
        Ok(exe) => {
            let name = exe.file_name().map_or_else(|| std::ffi::OsString::from("talk"), Into::into);
            match std::fs::copy(&exe, root.join(&name)) {
                Ok(_) => copied += 1,
                Err(e) => {
                    eprintln!("cannot copy the presentation itself: {e}");
                    return code.max(1);
                }
            }
        }
        Err(e) => {
            eprintln!("cannot find the presentation itself: {e}");
            return code.max(1);
        }
    }

    let mut failed = 0usize;
    // Assets under the directory the deck keeps them in; fonts in `fonts/`
    // beside the executable, which is where discovery looks whatever the deck
    // calls its assets; a program's files where they were under the deck.
    let assets = manifest.assets.iter().map(|item| (item.from.clone(), prefix.join(&item.to)));
    let fonts = manifest.fonts.iter().map(|item| (item.from.clone(), item.to.clone()));
    for (from, to) in assets.chain(fonts).chain(needs.files.iter().cloned()) {
        let item = stage_runtime::package::Item { from, to };
        let destination = root.join(&item.to);
        if let Some(parent) = destination.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            eprintln!("cannot make {}: {e}", parent.display());
            failed += 1;
            continue;
        }
        match std::fs::copy(&item.from, &destination) {
            Ok(_) => copied += 1,
            Err(e) => {
                eprintln!("cannot copy {}: {e}", item.from.display());
                failed += 1;
            }
        }
    }

    println!("{copied} file(s), {:.1} MB -> {}", manifest.size() as f64 / 1e6, root.display());
    for missing in &manifest.missing {
        println!("  missing: {}", missing.display());
    }
    for withheld in &manifest.withheld {
        println!(
            "  install {} there: {} file(s) licensed to this machine",
            withheld.family,
            withheld.files.len()
        );
    }
    for command in &needs.commands {
        println!("  install `{command}` there: a program this deck runs is started with it");
    }
    for outside in &needs.outside {
        println!(
            "  left behind: {} -- a program reads it and it is not under the deck",
            outside.display()
        );
    }
    if manifest.withheld.is_empty()
        && manifest.missing.is_empty()
        && needs.commands.is_empty()
        && needs.outside.is_empty()
    {
        println!("{title} will run there with nothing else installed.");
    }

    // What to do next, for whoever opens the directory rather than the terminal.
    let executable = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.file_name().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "talk".to_string());
    let mut note = stage_runtime::package::note(title, &executable, &manifest);
    if !needs.commands.is_empty() {
        // The runtime's note knows about fonts and nothing about programs, so
        // this half is said here. What a script imports is not followed.
        note.push_str("\nIt runs a program while it is up, started with:\n\n");
        for command in &needs.commands {
            note.push_str("    ");
            note.push_str(command);
            note.push('\n');
        }
        note.push_str(PROGRAMS_NOTE);
    }
    if let Err(e) = std::fs::write(root.join("READ ME.txt"), note) {
        eprintln!("cannot write the note: {e}");
    }
    let incomplete = failed > 0 || !manifest.missing.is_empty() || !needs.outside.is_empty();
    if incomplete { code.max(1) } else { code }
}

/// What a package's note says after the commands a deck's programs need.
///
/// A `const` rather than a line-continued literal, for the reason
/// `toolchain::NO_RUSTC` gives: `cargo fmt` reflows a continuation and keeps
/// its indentation as spaces in the middle of the sentence.
const PROGRAMS_NOTE: &str = "\nThat has to be installed here, with whatever the program itself imports.\nWithout it the presentation still opens, and the regions the program fills\nin keep their placeholders.\n";

/// What a deck knows about itself that a [`Compiled`] does not.
///
/// Both are needed to say whether a deck would survive being copied, and both
/// were missing from the answer: the programs it runs, and the directory it
/// calls its own -- what `deck_root!()` returned -- which is what turns "where
/// the assets are" into "where the assets are *relative to the deck*".
#[derive(Clone, Copy, Debug)]
pub struct Travels<'a> {
    /// The external programs the deck starts (§23).
    pub programs: &'a [Program],
    /// The deck's own directory: what `deck_root!()` gave it.
    pub deck_root: &'a std::path::Path,
}

/// Where a package's assets go, relative to the package: the directory the
/// deck keeps them in, relative to the deck.
///
/// Empty for a deck whose assets sit beside it, `assets` for one that says
/// `.assets(deck_root!().join("assets"))`. An error for one whose assets are
/// not under the deck at all -- `deck_root!().join("../assets")`, or a path
/// typed out in full -- because there is then nowhere *inside* a package that
/// the packaged deck would look, and writing them somewhere else and reporting
/// success is the failure this exists to end.
fn asset_prefix(assets: &std::path::Path, deck_root: &std::path::Path) -> Result<PathBuf, String> {
    // As written first, since that is how the deck itself joins them; then as
    // the file system sees them, for a root reached through a relative path.
    let as_written = assets.strip_prefix(deck_root).map(std::path::Path::to_path_buf).ok();
    let relative = as_written.or_else(|| {
        let (assets, deck_root) = (assets.canonicalize().ok()?, deck_root.canonicalize().ok()?);
        assets.strip_prefix(&deck_root).map(std::path::Path::to_path_buf).ok()
    });
    let inside = relative.filter(|relative| stays_inside(relative));
    inside.ok_or_else(|| {
        format!(
            "its assets are in {}, which is not inside its own directory {}. A copy of it \
             somewhere else would look for them outside the package; keep the assets under \
             the deck -- `.assets(deck_root!().join(\"assets\"))`",
            assets.display(),
            deck_root.display()
        )
    })
}

/// Whether a path joined to a directory names something in that directory: no
/// `..`, no root and no drive.
fn stays_inside(path: &std::path::Path) -> bool {
    use std::path::Component;
    path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// What a deck's programs need on another machine.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct ProgramNeeds {
    /// Files to copy: from where they are, to where under the package.
    files: Vec<(PathBuf, PathBuf)>,
    /// Files a program names that are not under the deck, and so cannot be put
    /// anywhere a copy of the deck would find them.
    outside: Vec<PathBuf>,
    /// Commands the other machine has to supply: `python`, `julia`.
    commands: Vec<String>,
}

/// Works out what a deck's programs need, from how they are started.
///
/// A command or an argument that names a file which is there is a file the
/// program reads -- its script, a data file -- and travels if it is under the
/// deck. A command that names no file is something found on the path, and is
/// the other machine's to have. Nothing is opened or parsed: what a script
/// imports is its own language's business.
fn program_needs(programs: &[Program], deck_root: &std::path::Path) -> ProgramNeeds {
    let mut needs = ProgramNeeds::default();
    for program in programs {
        let named = std::iter::once(program.command.clone())
            .chain(program.args.iter().map(PathBuf::from))
            .enumerate();
        for (index, path) in named {
            if !path.is_file() {
                if index == 0 {
                    needs.commands.push(path.display().to_string());
                }
                continue;
            }
            match path.strip_prefix(deck_root) {
                Ok(inside) if stays_inside(inside) => {
                    needs.files.push((path.clone(), inside.to_path_buf()));
                }
                _ => needs.outside.push(path),
            }
        }
    }
    needs.files.sort();
    needs.files.dedup();
    needs.outside.sort();
    needs.outside.dedup();
    needs.commands.sort();
    needs.commands.dedup();
    needs
}

/// Lists the fonts discovery can see.
///
/// §6 asks for explicit discovery and diagnostics rather than an assumption
/// that a font is present because it is installed on the developer's machine.
/// This is how an author finds out what a machine actually has before standing
/// in front of it.
pub fn fonts(directories: &[PathBuf]) -> i32 {
    let mut directories = directories.to_vec();
    if directories.is_empty() {
        directories = stage_platform::system_directories();
    }
    let library = stage_text::discover::Library::scan(&directories);
    println!(
        "{} face(s), {} families, {} skipped",
        library.fonts().len(),
        library.families().len(),
        library.skipped().len()
    );
    for directory in library.searched() {
        println!("  searched {}", directory.display());
    }
    for family in library.families() {
        println!("{family}");
    }
    for skipped in library.skipped() {
        eprintln!("skipped {}: {}", skipped.path.display(), skipped.reason);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{
        Frame, after_presenting, asset_prefix, framing, program_needs, stays_inside, write_all_with,
    };
    use stage_core::{Abs, Size};
    use stage_runtime::Program;
    use std::path::{Path, PathBuf};

    fn frame(name: &str) -> Frame {
        Frame { name: name.to_string(), width: 1, height: 1, bytes: vec![0; 4] }
    }

    #[test]
    fn a_frame_whose_encoder_panicked_fails_the_batch() {
        // The join went through `.ok()`, so a panic was a frame silently
        // missing and an exit code of zero: a recording with a hole in it and
        // nothing anywhere saying so.
        let frames = [frame("one.png"), frame("two.png"), frame("three.png")];
        let complaint = write_all_with(&frames, |frame| {
            assert!(frame.name != "two.png", "the encoder choked on this one, as the test asks");
            Ok(())
        })
        .expect_err("a frame was not written");
        assert!(complaint.contains("two.png"), "it should name the frame: {complaint}");
        assert!(complaint.contains("panicked"), "{complaint}");

        // And the ordinary answers are unchanged: all written, or the first
        // thing that went wrong.
        assert_eq!(write_all_with(&frames, |_| Ok(())), Ok(()));
        assert_eq!(
            write_all_with(&frames, |frame| Err(format!("cannot write {}", frame.name))),
            Err("cannot write one.png".to_string())
        );
        assert_eq!(write_all_with(&[], |_| Err("never asked".to_string())), Ok(()));
    }

    #[test]
    fn assets_are_packaged_where_the_copied_deck_will_look() {
        // `.assets(deck_root!().join("assets"))`: the packaged deck's root is
        // the package, so its figures have to be under `assets/` there. They
        // were written beside the executable, one level up from where the deck
        // reads them.
        let deck = Path::new("C:/talks/ergodic");
        assert_eq!(asset_prefix(&deck.join("assets"), deck), Ok(PathBuf::from("assets")));
        assert_eq!(
            asset_prefix(&deck.join("figures/maps"), deck),
            Ok(PathBuf::from("figures/maps"))
        );
        // Beside the deck is no prefix at all, which is the case that worked.
        assert_eq!(asset_prefix(deck, deck), Ok(PathBuf::new()));
    }

    #[test]
    fn assets_outside_the_deck_cannot_be_packaged_and_say_so() {
        // There is nowhere inside a package that a copy of this deck would
        // look, so the honest answer is a refusal that says what to change.
        let deck = Path::new("C:/talks/ergodic");
        for assets in [deck.join("../assets"), PathBuf::from("D:/somewhere/else")] {
            let complaint = asset_prefix(&assets, deck).expect_err("not under the deck");
            assert!(complaint.contains("not inside its own directory"), "{complaint}");
            assert!(complaint.contains("deck_root!()"), "and what to write: {complaint}");
        }
    }

    #[test]
    fn a_packaged_file_cannot_be_written_outside_the_package() {
        for inside in ["map.png", "maps/north.png", "./map.png", ""] {
            assert!(stays_inside(Path::new(inside)), "{inside}");
        }
        for outside in ["../map.png", "maps/../../map.png", "/map.png"] {
            assert!(!stays_inside(Path::new(outside)), "{outside}");
        }

        // `strip_prefix` compares what is written, so a script reached through
        // `..` is "under" the deck by that test and lands beside the package.
        let base = std::env::temp_dir().join(format!("stage-escapes-{}", std::process::id()));
        let deck = base.join("deck");
        std::fs::create_dir_all(&deck).expect("a deck directory");
        std::fs::write(base.join("solver.py"), "# a solver").expect("a script beside the deck");
        let script = deck.join("..").join("solver.py");
        let programs = [Program::new("python").arg(script.to_string_lossy().into_owned())];
        let needs = program_needs(&programs, &deck);
        assert!(needs.files.is_empty(), "{:?}", needs.files);
        assert_eq!(needs.outside, [script]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_programs_script_travels_and_its_interpreter_is_asked_for() {
        let deck = std::env::temp_dir().join(format!("stage-programs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&deck);
        std::fs::create_dir_all(deck.join("tools")).expect("a deck directory");
        let script = deck.join("tools").join("solver.py");
        std::fs::write(&script, "# a solver").expect("a script");
        let elsewhere = std::env::temp_dir().join(format!("stage-data-{}.csv", std::process::id()));
        std::fs::write(&elsewhere, "1,2,3").expect("a data file outside the deck");

        let programs = [Program::new("python")
            .arg(script.to_string_lossy().into_owned())
            .arg("--iterations")
            .arg(elsewhere.to_string_lossy().into_owned())];
        let needs = program_needs(&programs, &deck);

        // The script goes where it was, under the package.
        assert_eq!(needs.files, [(script.clone(), PathBuf::from("tools").join("solver.py"))]);
        // The interpreter is not a file here, so it is the other machine's.
        assert_eq!(needs.commands, ["python"]);
        // And a file from somewhere else is named rather than dropped.
        assert_eq!(needs.outside, std::slice::from_ref(&elsewhere));

        assert_eq!(program_needs(&[], &deck), super::ProgramNeeds::default());
        let _ = std::fs::remove_dir_all(&deck);
        let _ = std::fs::remove_file(&elsewhere);
    }

    #[test]
    fn a_talk_that_was_given_up_on_does_not_exit_zero() {
        // The runtime returns `Ok` when it stops mid-talk, because the position
        // is still what a presenter wants printed. A caller that took `Ok` to
        // mean "nothing went wrong" would have a script see success from a
        // presentation that lost its window.
        assert_eq!(after_presenting(0, Some("the renderer failed every frame")), 1);
        assert_eq!(after_presenting(0, None), 0, "an ordinary close is a success");
        // And a code that was already set is not lowered: a deck with a missing
        // figure reports that whether or not the renderer also gave up.
        assert_eq!(after_presenting(1, None), 1);
        assert_eq!(after_presenting(2, Some("gave up")), 2);
    }

    #[test]
    fn an_ordinary_page_scales_the_way_it_always_did() {
        let page = Size::new(Abs::inches(16.0), Abs::inches(9.0));
        let (scale, height) = framing(page, 1920).expect("a page");
        assert!((scale - 1920.0 / 1152.0).abs() < 1e-12);
        assert_eq!(height, 1080);
    }

    #[test]
    fn a_page_that_cannot_be_drawn_is_a_complaint_rather_than_a_hundred_terabytes() {
        // `1920.0 / 0.0` is `inf`; the height then saturates to `u32::MAX` on
        // the `as` cast, and the canvas allocation is 132 TB. The process died
        // with no message at all.
        for (width, height) in [
            (Abs::ZERO, Abs::inches(9.0)),
            (Abs::inches(16.0), Abs::ZERO),
            (Abs::ZERO, Abs::ZERO),
            (Abs::pt(f64::NAN), Abs::inches(9.0)),
            (Abs::inches(16.0), Abs::pt(f64::INFINITY)),
            (Abs::inches(-16.0), Abs::inches(9.0)),
        ] {
            let complaint = framing(Size::new(width, height), 1920)
                .expect_err(&format!("{width:?} x {height:?} is not a page"));
            assert!(complaint.contains("cannot be drawn"), "{complaint}");
        }
    }

    #[test]
    fn a_very_wide_render_of_a_very_thin_page_still_fits_in_a_u32() {
        // The width is bounded by the command line and the page by the guard
        // above, so this cannot happen through either door — which is the point
        // of checking it here rather than trusting an `as` cast to saturate.
        let page = Size::new(Abs::pt(1e-300), Abs::pt(1e300));
        let (_, height) = framing(page, 16_384).expect("a positive page");
        assert_eq!(height, u32::MAX);
    }
}
