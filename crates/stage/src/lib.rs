//! Write a talk in Rust.
//!
//! This is the crate a deck depends on. It brings together the authoring API,
//! the runtime and the exporters so that a presentation is an ordinary Rust
//! program:
//!
//! ```no_run
//! use stage::prelude::*;
//!
//! fn main() -> ExitCode {
//!     Deck::new()
//!         .title("Ergodic sampling")
//!         .slide(content![
//!             place(Horizon + Center).body(text("Ergodic sampling").size(pt(96.0))),
//!         ])
//!         .run()
//! }
//! ```
//!
//! `cargo run` opens it in a window. `cargo run -- render` writes a PNG per
//! state. `cargo run -- check` compiles it and reports what happened without
//! opening anything. One program, several outputs, and the same compilation
//! behind all of them — so what is exported is what was shown.
//!
//! The whole list, which is what `<deck> help`, `--help` and `-h` print:
//! `present` (the default, and what a leading flag means), `check`, `render`,
//! `pdf`, `record`, `package`, `inspect`, `names`, `fonts`, `adapters` and
//! `help`.
//!
//! # The shape of the thing
//!
//! ```text
//!     the deck (Rust)  ->  Content  ->  Compiled  ->  window
//!                                          '--------->  PNG, PDF
//! ```
//!
//! [`Deck`] is the near side of that: it collects slides and page settings and
//! knows how to be run. Everything past `Compiled` belongs to the runtime, and
//! this crate adds nothing to it — which is the point of §29's layering. A deck
//! never touches a scene, a font or a window.

#![forbid(unsafe_code)]

pub mod driver;
pub mod keeper;
pub mod regression;
pub mod toolchain;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use stage_core::{Abs, Color};
use stage_doc::{Content, Item, Page, Slide, TextStyle};
use stage_runtime::{Compiled, FontRequest, Program};

pub use stage_platform::{CrosshairLook, PointerLook};
pub use stage_runtime::Fit;

/// A presentation: its page, its fonts, and its slides in order.
///
/// Built up and then [run](Deck::run). Every setting has a default that makes
/// a sixteen-by-nine white-on-black slide, because that is what a talk usually
/// is and a deck should not have to say so.
pub struct Deck {
    page: Page,
    title: String,
    metadata: BTreeMap<String, String>,
    slides: Vec<Slide>,
    assets: Option<PathBuf>,
    fonts: FontRequest,
    programs: Vec<Program>,
    fit: Fit,
    keep_view: bool,
    crosshair: Option<CrosshairLook>,
    pointer: Option<PointerLook>,
}

impl Default for Deck {
    fn default() -> Self {
        Self::new()
    }
}

impl Deck {
    /// A deck with the default page: sixteen inches by nine, no margin, white,
    /// with 60pt black text. A dark deck says so with [`Deck::fill`] and [`Deck::text_fill`].
    pub fn new() -> Self {
        Self {
            page: Page::default(),
            title: "stage".into(),
            metadata: BTreeMap::new(),
            slides: Vec::new(),
            assets: None,
            fonts: FontRequest::default(),
            programs: Vec::new(),
            fit: Fit::default(),
            keep_view: true,
            crosshair: None,
            pointer: None,
        }
    }

    /// How a slide meets a window that is not its shape.
    ///
    /// [`Fit::Width`] is the default: the slide is as wide as the window, so a
    /// window wider than sixteen by nine loses the slide's bottom edge.
    /// [`Fit::Page`] shows the whole slide whatever the window, with bars
    /// beside or above it; [`Fit::Height`] matches the height.
    ///
    /// What the presentation *opens* with. During it `zw`, `zh` and `za`
    /// choose, and `--fit` on the command line overrules this. It is a fact
    /// about the window and changes nothing a deck lays out, renders, records
    /// or exports.
    ///
    /// ```no_run
    /// # use stage::prelude::*;
    /// Deck::new().fit(Fit::Page).slide(content![text("all of it, always")]).run();
    /// ```
    #[must_use]
    pub fn fit(mut self, fit: Fit) -> Self {
        self.fit = fit;
        self
    }

    /// Leaves the camera where it is when the slide changes.
    ///
    /// What a deck does unasked: a slide dragged aside or zoomed into stays
    /// that way through the next step and the next slide, until Escape puts it
    /// back. Which is also what a run of slides that are the same figure — one
    /// model after another, one month after another — wants: the next slide's
    /// version of the corner being looked at, not the whole slide and the
    /// corner to find again. Saying so is for a deck that wants it said.
    ///
    /// Only where the *presenter* put the camera: a step that framed a figure
    /// leaves that framing with its slide. And a step that frames something
    /// still takes the camera there: what a state says wins over where a hand
    /// was. `zk` turns it off and on during the talk, and `--view keep` or
    /// `--view reset` overrules this. [`Deck::reset_view`] is the other way.
    #[must_use]
    pub fn keep_view(mut self) -> Self {
        self.keep_view = true;
        self
    }

    /// Opens every slide framed whole, wherever the camera was on the last.
    ///
    /// The way a deck behaved before keeping the view was the default (26
    /// October 2026): for a deck whose slides have nothing to do with each
    /// other's corners, and a presenter who would rather never arrive on a
    /// slide at somebody else's zoom. Within a slide a step that frames nothing
    /// puts the camera back where its state rests, too. `zk` or `--view keep`
    /// keeps the view for the talk. [`Deck::keep_view`] is the other way.
    #[must_use]
    pub fn reset_view(mut self) -> Self {
        self.keep_view = false;
        self
    }

    /// Draws the crosshair over joined plots from this look rather than copying
    /// the system's pointer: the pointer itself and its twins on the other
    /// plots, the same picture on Windows and on a Mac.
    ///
    /// Without it the twins copy whatever crosshair the machine has: its own
    /// colour and size on Windows, AppKit's on a Mac. With it a deck carries its
    /// crosshair with it, which is the way to be sure of one on a laptop seen
    /// for the first time at the talk. Measured in logical pixels, so it is the
    /// same size on any screen.
    ///
    /// ```no_run
    /// # use stage::prelude::*;
    /// let pink = CrosshairLook { core_rgba: [255, 0, 191, 255], outline_rgba: [0, 0, 0, 255], ..CrosshairLook::default() };
    /// Deck::new().crosshair(pink).slide(content![text("joined plots")]).run();
    /// ```
    #[must_use]
    pub fn crosshair(mut self, look: CrosshairLook) -> Self {
        self.crosshair = Some(look);
        self
    }

    /// Draws the regular pointer over the slide from this look rather than
    /// using the system's arrow, so the room can see where it is: the same
    /// arrow on Windows and on a Mac, whatever pointer the machine has.
    ///
    /// Everywhere over the slide, except where the pointer is something else:
    /// hidden under the light, and a crosshair over joined plots (the system's,
    /// or [`Deck::crosshair`]'s). The title bar and the window's edges keep the
    /// system's pointers. Without it the pointer is the system's, as the
    /// machine's settings make it. `PointerLook::default()` is the system's
    /// standard arrow, white outlined in black; `scale` makes it bigger, outline
    /// and all.
    ///
    /// ```no_run
    /// # use stage::prelude::*;
    /// let pink = PointerLook { core_rgba: [255, 0, 191, 255], outline_rgba: [0, 0, 0, 255], ..PointerLook::default() };
    /// Deck::new().pointer(pink).slide(content![text("see where I point")]).run();
    /// ```
    #[must_use]
    pub fn pointer(mut self, look: PointerLook) -> Self {
        self.pointer = Some(look);
        self
    }

    /// Names the presentation. Shown in the window's title bar.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Writes `value` into an exported PDF's metadata under `key`.
    ///
    /// For whoever opens the file with a tool rather than a viewer: a reader of
    /// the handout's properties, a search index, or an agent asked to work out
    /// how the results in it were made. Nothing shows it. It is on no page,
    /// selects as nothing and costs a frame nothing; the presentation never
    /// reads it. A value may be pages of Markdown.
    ///
    /// `Title`, `Author`, `Subject` and `Keywords` are the standard entries,
    /// which a viewer's document properties show. Any other key — letters,
    /// digits, `-` and `_`, starting with a letter — is a custom one. Setting a
    /// key again replaces it. [`Deck::title`] names the window, not the file.
    ///
    /// A long value is best kept in a file beside the deck and read in with
    /// `include_str!("reproduce.md")`.
    ///
    /// ```no_run
    /// # use stage::prelude::*;
    /// Deck::new()
    ///     .metadata("Author", "R. Crummett")
    ///     .metadata("Reproduction", "# How these results were made\n\n1. ...")
    ///     .slide(content![text("results")])
    ///     .run();
    /// ```
    #[must_use]
    pub fn metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    /// Sets the logical page size (§32). Nothing here is in pixels.
    #[must_use]
    pub fn size(mut self, width: Abs, height: Abs) -> Self {
        self.page.width = width;
        self.page.height = height;
        self
    }

    /// Sets the background, which is white unless a deck says otherwise.
    #[must_use]
    pub fn fill(mut self, colour: Color) -> Self {
        self.page.fill = Some(colour);
        self
    }

    /// Leaves the background unpainted, so whatever is behind shows through.
    #[must_use]
    pub fn no_fill(mut self) -> Self {
        self.page.fill = None;
        self
    }

    /// Keeps this much clear at every edge.
    #[must_use]
    pub fn margin(mut self, margin: Abs) -> Self {
        self.page.margin = margin;
        self
    }

    /// Sets the default typeface, and asks discovery for it.
    ///
    /// Both, because they are one intention: naming a font the machine does
    /// not have should be a diagnostic, and it can only be one if the request
    /// and the default agree.
    #[must_use]
    pub fn font(mut self, family: impl Into<String>) -> Self {
        let family = family.into();
        self.fonts.text.retain(|f| f != &family);
        self.fonts.text.insert(0, family.clone());
        self.page.text.font = Some(family);
        self
    }

    /// Adds a family to fall back on when the default has no glyph for
    /// something (§6).
    #[must_use]
    pub fn fallback_font(mut self, family: impl Into<String>) -> Self {
        self.fonts.text.push(family.into());
        self
    }

    /// Sets the default text size.
    #[must_use]
    pub fn text_size(mut self, size: Abs) -> Self {
        self.page.text.size = Some(size);
        self
    }

    /// Sets the default text colour, which is black unless a deck says otherwise.
    #[must_use]
    pub fn text_fill(mut self, colour: Color) -> Self {
        self.page.text.fill = Some(colour);
        self
    }

    /// Sets the whole default text style at once, for a deck that would rather
    /// state it in one place.
    #[must_use]
    pub fn text_style(mut self, style: TextStyle) -> Self {
        self.page.text = style;
        self
    }

    /// Where figures are looked for.
    ///
    /// Paths in the deck resolve against this rather than against the working
    /// directory, because §28 forbids assuming a presentation is run from
    /// where it was written. [`deck_root!`] is the usual argument.
    ///
    /// Saying nothing gets the same answer: without this, figures resolve
    /// against the executable's own directory, exactly as `deck_root!()` does.
    /// The default used to be `"."`, which meant a deck that omitted one line
    /// silently depended on where it was launched from.
    #[must_use]
    pub fn assets(mut self, root: impl Into<PathBuf>) -> Self {
        self.assets = Some(root.into());
        self
    }

    /// Adds a directory to search for fonts, before the machine's own.
    ///
    /// A deck that ships its typefaces (§28) points here.
    #[must_use]
    pub fn font_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.fonts.asked.insert(0, directory.into());
        self
    }

    /// Runs an external program while the presentation is up (§23).
    ///
    /// It is offered every region the deck declared with `live`, and its output
    /// changes them as it arrives. A program that cannot be started, or that
    /// stops, is a diagnostic — never the end of the talk.
    ///
    /// ```no_run
    /// # use stage::prelude::*;
    /// # fn main() -> ExitCode {
    /// Deck::new().program(Program::new("python").arg("solver.py")).run()
    /// # }
    /// ```
    #[must_use]
    pub fn program(mut self, program: Program) -> Self {
        self.programs.push(program);
        self
    }

    /// The programs this deck runs.
    pub fn programs(&self) -> &[Program] {
        &self.programs
    }

    /// Adds a slide.
    ///
    /// Takes content for a slide with one state, or a [`slide`](stage_deck::slide)
    /// builder for one with steps (§20) — both, because a deck that does not
    /// use states should never have to mention them.
    #[must_use]
    pub fn slide(mut self, slide: impl Into<Slide>) -> Self {
        self.slides.push(slide.into());
        self
    }

    /// Adds many slides, from anything that iterates.
    ///
    /// This is the payoff for a deck being a program: a section generated from
    /// a directory of figures, or a slide per row of a data file, needs no
    /// feature in the engine.
    #[must_use]
    pub fn slides<I, S>(mut self, slides: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<Slide>,
    {
        self.slides.extend(slides.into_iter().map(Into::into));
        self
    }

    /// How many slides it has.
    pub fn len(&self) -> usize {
        self.slides.len()
    }

    /// How many states it has in total: every press of the forward key from
    /// the first slide to the last.
    ///
    /// The number of pages a PDF export would produce, and the number of images
    /// the regression harness compares (§50).
    pub fn state_count(&self) -> usize {
        self.slides.iter().map(Slide::states).sum()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty()
    }

    /// The whole deck as one document, slides separated by page breaks.
    ///
    /// Public because it is what a test wants: the document a deck describes,
    /// with no fonts, no layout and no window in the way.
    pub fn document(&self) -> Content {
        let mut out = Content::new();
        for (index, slide) in self.slides.iter().enumerate() {
            if index > 0 {
                out.push(Item::Pagebreak);
            }
            out.items.extend(slide.body.items.iter().cloned());
        }
        out
    }

    /// Lays the deck out: fonts, measurements, scenes.
    ///
    /// Never fails outright. A deck that refers to a missing figure produces
    /// the slides it can and a diagnostic for the rest, which is what §34 asks
    /// for — the alternative is a talk that will not start.
    pub fn compile(&self) -> Compiled {
        let mut compiled = self.compile_lazily();
        compiled.finish_loading();
        compiled
    }

    /// Lays the deck out, leaving figures beyond the first slide decoding.
    ///
    /// What a *presentation* wants and nothing else does (ADR-0014): a talk
    /// opens on slide one, so slide one's figures are the only ones that have
    /// to be in hand before anything can be shown, and the rest arrive while
    /// the presenter is introducing themselves. Everything else — an export, a
    /// headless render, a regression check — needs the whole deck before it can
    /// produce anything, so [`Deck::compile`] waits and this does not.
    pub fn compile_lazily(&self) -> Compiled {
        self.compile_with(stage_runtime::Figures::Decoded)
    }

    /// Compiles the layout without decoding a single figure.
    ///
    /// For asking about a deck rather than drawing it. Geometry comes from each
    /// image's header, so the scene is identical either way -- and on the
    /// radiometric deck this is half a second against three, most of which was
    /// spent waiting at exit for figures nothing had asked to see.
    pub fn compile_geometry(&self) -> Compiled {
        self.compile_with(stage_runtime::Figures::Skipped)
    }

    /// Where figures resolve from.
    ///
    /// What [`Deck::assets`] was given, or — and this is the part that had to
    /// change — the deck's own directory when it was not. `"."` was the old
    /// default and is exactly what §28 forbids assuming: a deck copied to a
    /// conference laptop and opened from a file manager runs with a working
    /// directory nobody chose, and every figure in it is missing.
    fn assets_root(&self) -> PathBuf {
        self.assets.clone().unwrap_or_else(|| resolve_deck_root(None))
    }

    /// The deck's own directory: what `deck_root!()` gave it.
    ///
    /// Remembered by [`resolve_deck_root`] rather than worked out again here,
    /// because it cannot be: a deck that is a Cargo package gets its manifest
    /// directory from the macro, at *its* compile time, and nothing in this
    /// crate can ask for that afterwards. A deck that never used the macro has
    /// the same root `assets_root` falls back to.
    fn deck_root(&self) -> PathBuf {
        DECK_ROOT.get().cloned().unwrap_or_else(|| resolve_deck_root(None))
    }

    /// What `check` and `package` need to know beyond the compiled deck.
    fn travels<'a>(&'a self, deck_root: &'a Path) -> driver::Travels<'a> {
        driver::Travels { programs: &self.programs, deck_root }
    }

    fn compile_with(&self, figures: stage_runtime::Figures) -> Compiled {
        let root = self.assets_root();
        let mut compiled = Compiled::compile_slides_with(
            &self.slides,
            self.page.clone(),
            &root,
            &self.fonts,
            figures,
        );
        compiled.metadata = self.metadata.clone();
        compiled
    }

    /// Reads the command line and does what it asks.
    ///
    /// With no arguments, presents. The verbs, which are the ones dispatched
    /// below and the ones `usage` prints:
    ///
    /// | verb | what it does |
    /// |---|---|
    /// | `present` | open it in a window; the default, and what a leading flag means |
    /// | `check` | compile it and report diagnostics |
    /// | `render [prefix] [width]` | a PNG per state |
    /// | `pdf [file]` | the deck as a PDF |
    /// | `record [prefix] [fps] [hold] [width]` | every frame of the talk |
    /// | `package [dir]` | everything it needs to run elsewhere |
    /// | `inspect [n] [name]` | a slide's scene, or one named object in it |
    /// | `names [substring]` | every named object and where it is |
    /// | `fonts [dir...]` | what discovery can see |
    /// | `adapters` | the graphics cards a presentation could run on |
    /// | `help`, `--help`, `-h` | the list above and the keys |
    ///
    /// Returns the process's exit code rather than exiting, so `main` stays
    /// honest and a test can call [`Deck::compile`] instead. A positional
    /// argument that is not what it should be — a width that is not a number,
    /// `inspect` given a name where the slide number goes — is exit 2 and the usage text, decided by
    /// [`plan`] before anything is compiled.
    pub fn run(self) -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (command, rest) = verb(&args);

        // Before the deck is compiled: a misspelt width should cost a message
        // rather than a hundred megabytes of figures decoded first, and a
        // number that is not a number is an error rather than a silent default.
        let plan = match plan(command, rest) {
            Ok(plan) => plan,
            Err(complaint) => {
                eprintln!("{complaint}\n");
                usage(&self.title);
                return ExitCode::from(2);
            }
        };

        // A talk is kept: presented by a copy of this program, which is opened
        // again where it was if it stops without being closed (`keeper`). Here,
        // before anything is compiled, so the keeping process holds no figures.
        if command == "present"
            && let Some(code) = keeper::keep_if_wanted(rest)
        {
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }

        let code = match command {
            "present" | "check" | "render" | "pdf" | "package" | "record" | "inspect" | "names" => {
                // A verb that only reads the scene never decodes anything:
                // not the first slide synchronously, and not the rest in the
                // background -- which the process would then wait for on its
                // way out, for figures nothing asked to see.
                let reads_only = matches!(command, "names" | "inspect");
                let mut compiled =
                    if reads_only { self.compile_geometry() } else { self.compile_lazily() };
                // Only the verbs that draw pixels wait for pixels. `names`
                // and `inspect` read the *scene*, whose geometry comes from
                // each image's header at compile time rather than from its
                // contents -- so decoding a hundred and thirty megabytes of
                // figures to print eleven lines was six seconds of pure waste.
                //
                // `check` still loads, and deliberately: a figure that probes
                // cleanly and then fails to decode is exactly the kind of thing
                // it exists to find, and it is the one verb whose job is
                // finding them.
                let needs_pixels =
                    matches!(command, "check" | "render" | "pdf" | "record" | "package");
                if needs_pixels {
                    compiled.finish_loading();
                }
                // A deck run directly is the one path with nothing in front of it
                // to check that it is the engine as it is (`toolchain::
                // behind_the_engine`). Not under a watcher, which built it a
                // moment ago and would print this over its own output.
                if !rest.iter().any(|argument| argument == "--reload")
                    && let Some(note) = toolchain::behind_the_engine()
                {
                    eprintln!("note: {note}");
                }
                let code = driver::report(&compiled, &self.title, "");
                match command {
                    "present" => {
                        // Everything a `resume:` line carries -- the slide and
                        // step, the overlay, the camera, the window, and
                        // whether to close when rebuilt -- read in one place,
                        // by the type that also writes it (§58).
                        let resume = stage_runtime::Resume::parse(rest);
                        // And what that reading made nothing of, said rather
                        // than swallowed: a misspelt flag, a camera that does
                        // not parse, a stray word. Notes rather than refusals,
                        // because everything here but `--at` is a restoration
                        // off a `resume:` line, and a line that has gone stale
                        // should still open the deck (§34).
                        for note in stage_runtime::Resume::unread(rest) {
                            eprintln!("note: {note}");
                        }
                        let opening = (self.fit, self.keep_view, self.crosshair, self.pointer);
                        driver::present(
                            compiled,
                            &self.title,
                            &self.programs,
                            opening,
                            &resume,
                            code,
                        )
                    }
                    "check" => driver::check(&compiled, &self.travels(&self.deck_root()), code),
                    "names" => driver::names(&compiled, rest.first().map(String::as_str), code),
                    "inspect" => {
                        // `plan` reads every verb this dispatches, so the other
                        // arms cannot happen; they fall back rather than panic,
                        // because a mismatch would be this file disagreeing
                        // with itself and §34 says produce something useful.
                        let (slide, name) = match &plan {
                            Plan::Inspect { slide, name } => (*slide, name.as_deref()),
                            _ => (0, None),
                        };
                        driver::inspect(&compiled, slide, name, code)
                    }
                    "record" => {
                        let (prefix, fps, hold, width) = match &plan {
                            Plan::Record { prefix, fps, hold, width } => {
                                (prefix.as_str(), *fps, *hold, *width)
                            }
                            _ => ("frame", 30, 2.5, 1920),
                        };
                        driver::record(compiled, self.state_count(), prefix, fps, hold, width, code)
                    }
                    "package" => {
                        let into = rest.first().map_or("package", String::as_str);
                        let deck_root = self.deck_root();
                        let travels = self.travels(&deck_root);
                        driver::package(&compiled, &self.title, &travels, into, code)
                    }
                    "pdf" => {
                        let path = rest.first().map_or("slides.pdf", String::as_str);
                        driver::export_pdf(compiled, self.state_count(), path, code)
                    }
                    _ => {
                        // The overlay flags anywhere in the arguments; the
                        // positional ones keep their places whether the flags
                        // are there or not. Read by the same parser `present`
                        // uses, so `--bounds` cannot come to mean two things.
                        // Only two of the five draw into a still: the rest
                        // report on a running session.
                        let overlays = stage_runtime::Overlays::parse(rest);
                        let (bounds, grid) = (overlays.bounds, overlays.grid);
                        let (prefix, width) = match &plan {
                            Plan::Render { prefix, width } => (prefix.as_str(), *width),
                            _ => ("slide", 1920),
                        };
                        driver::render_png(
                            compiled,
                            self.state_count(),
                            prefix,
                            width,
                            bounds,
                            grid,
                            code,
                        )
                    }
                }
            }
            "adapters" => driver::adapters(),
            "fonts" => {
                let mut directories: Vec<PathBuf> = rest.iter().map(PathBuf::from).collect();
                if directories.is_empty() {
                    directories = self.fonts.asked.clone();
                    directories.extend(self.fonts.directories.iter().cloned());
                    directories.extend(stage_platform::system_directories());
                }
                driver::fonts(&directories)
            }
            "help" | "--help" | "-h" => {
                usage(&self.title);
                0
            }
            other => {
                eprintln!("unknown command \"{other}\"\n");
                usage(&self.title);
                2
            }
        };
        ExitCode::from(u8::try_from(code).unwrap_or(1))
    }
}

/// Splits a command line into a verb and the rest of it.
///
/// Pure, and separate from [`Deck::run`], because `run` reads
/// `std::env::args()` and so cannot be called twice in a test process with two
/// different command lines. This is the part with a decision in it.
///
/// **A leading flag means the verb was left out, and the verb left out is
/// `present`** — which is what no arguments at all already meant, and what
/// `usage` has always documented: `<deck> [--at N.S] [--gpu] …`, with no verb
/// in front of it. Until this existed, `hello.exe --gpu` answered
/// `unknown command "--gpu"` and then printed the usage text saying to write
/// exactly that.
///
/// **`--help` and `-h` are the exception**, and were the bug: every leading
/// flag went to `present`, so the `"help" | "--help" | "-h"` arm below was
/// dead code for two thirds of what it named and `deck.exe --help` opened a
/// presentation window. Asking a program what it does is the one flag that
/// cannot mean "do it".
fn verb(args: &[String]) -> (&str, &[String]) {
    const NOTHING: &[String] = &[];
    match args.split_first() {
        Some((first, _)) if is_help(first) => ("help", NOTHING),
        Some((first, _)) if first.starts_with('-') => ("present", args),
        Some((first, rest)) => (first.as_str(), rest),
        None => ("present", NOTHING),
    }
}

/// Whether an argument is asking what the deck does.
///
/// The three spellings somebody actually types. `-?` is deliberately not here:
/// on a shell that globs, an unquoted `?` is a pattern rather than a flag.
fn is_help(arg: &str) -> bool {
    matches!(arg, "help" | "--help" | "-h")
}

/// What a verb's positional arguments say.
///
/// Pure and separate from [`Deck::run`] for the same reason [`verb`] is: this
/// is the part with decisions in it, and a decision that cannot be tested
/// without opening a window is a decision nobody checks.
#[derive(Clone, PartialEq, Debug)]
enum Plan {
    /// Nothing positional that needs reading before compiling.
    Bare,
    /// `inspect [n] [name]`, with the slide counted from zero.
    Inspect {
        /// Which slide, from zero.
        slide: usize,
        /// One named object in it.
        name: Option<String>,
    },
    /// `render [prefix] [width]`.
    Render {
        /// What each file is called before the number.
        prefix: String,
        /// How many pixels across.
        width: u32,
    },
    /// `record [prefix] [fps] [hold] [width]`.
    Record {
        /// What each frame is called before the number.
        prefix: String,
        /// Frames a second.
        fps: u32,
        /// Seconds to hold on each state.
        hold: f64,
        /// How many pixels across.
        width: u32,
    },
}

/// Reads a verb's positional arguments, or says what is wrong with them.
///
/// **A number that is not a number is an error, not a default.** `render out
/// 192o` used to write 1920-pixel images and say nothing, `record talk 3o`
/// recorded at 30 frames a second, and `inspect map` printed slide one's scene
/// while the author waited to be told about an object called `map`. All three
/// are §34's failure: the wrong output, produced quietly.
fn plan(command: &str, rest: &[String]) -> Result<Plan, String> {
    match command {
        "present" => {
            opening_position(rest)?;
            Ok(Plan::Bare)
        }
        "inspect" => {
            let Some(first) = rest.first() else {
                return Ok(Plan::Inspect { slide: 0, name: None });
            };
            let Ok(number) = first.parse::<usize>() else {
                return Err(format!(
                    "inspect takes a slide number first: `inspect 3 {first}`\n  \
                     (`names {first}` finds it without knowing which slide it is on)"
                ));
            };
            // Counted from one by the presenter, from zero by everything else.
            // `inspect 0` is the first slide rather than an error: it is a
            // fence-post mistake with an obvious intent.
            Ok(Plan::Inspect { slide: number.saturating_sub(1), name: rest.get(1).cloned() })
        }
        "render" => {
            // The overlay flags may appear anywhere; the positional arguments
            // keep their places whether they are there or not.
            let positional: Vec<&String> =
                rest.iter().filter(|arg| !arg.starts_with("--")).collect();
            Ok(Plan::Render {
                prefix: positional.first().map_or_else(|| "slide".to_string(), |s| (*s).clone()),
                width: pixels(positional.get(1).copied())?,
            })
        }
        "record" => Ok(Plan::Record {
            prefix: rest.first().cloned().unwrap_or_else(|| "frame".to_string()),
            fps: whole("fps", rest.get(1), 30)?.clamp(1, 240),
            hold: seconds("hold", rest.get(2))?,
            width: pixels(rest.get(3))?,
        }),
        _ => Ok(Plan::Bare),
    }
}

/// Checks `--at`'s value before anything is compiled.
///
/// **`render out 192o` is refused and `--at abc` was not**, which is the same
/// mistake answered two different ways by one program. The runtime reads
/// `--at` with `parse().ok()?` and takes `None` to mean "open at the beginning",
/// so a typo opened slide one and said nothing — §34's failure, and exactly what
/// the doc comment above this one says the positional arguments stopped doing.
///
/// Only `--at` is *refused*, and deliberately. The other flags on a `resume:`
/// line are *restorations* — a camera that cannot be read leaves the deck where
/// it opens, which is a sensible answer to a stale line — while `--at` is what
/// somebody types by hand. Those others are not silent either, any more: the
/// `present` arm asks `Resume::unread` what the reading made nothing of and
/// prints each as a `note:`, so a misspelt `--sofware` or a `--camera nan` is
/// said before the window opens rather than discovered from its absence.
fn opening_position(rest: &[String]) -> Result<(), String> {
    let Some(index) = rest.iter().position(|argument| argument == "--at") else {
        return Ok(());
    };
    let Some(value) = rest.get(index + 1) else {
        return Err("--at takes a slide, and optionally a step within it: `--at 3` or `--at 3.2`"
            .to_string());
    };
    let (slide, step) = value.split_once('.').unwrap_or((value.as_str(), "1"));
    if slide.parse::<usize>().is_err() || step.parse::<usize>().is_err() {
        return Err(format!(
            "--at takes a slide, and optionally a step within it, and `{value}` is \
             neither: `--at 3` or `--at 3.2`"
        ));
    }
    Ok(())
}

/// The widest image `render` and `record` will draw.
///
/// A frame is held as `f32` per channel while it is drawn — sixteen bytes a
/// pixel — so a width is an allocation, and the arithmetic behind it is `width *
/// height * 16` with no bound on it. `render out 200000` asked for 360 GB and
/// the process aborted; `render out 4000000000` overflowed a `Vec`'s capacity
/// and panicked. Neither is a diagnostic (§34), and both came from a typo.
///
/// Sixteen thousand three hundred and eighty-four is past any display anybody
/// will present on, past what a GPU will hold as a texture, and is still under
/// two gigabytes of canvas at sixteen by nine — so it bounds the mistake without
/// refusing anything a person meant.
const MOST_PIXELS: u32 = 16_384;

/// A width in pixels: a whole number, at least one and at most [`MOST_PIXELS`].
///
/// Brought into range rather than refused, like `record`'s frame rate: there is
/// one sensible thing to do with a width nobody can display, and the usage text
/// says so.
fn pixels(value: Option<&String>) -> Result<u32, String> {
    Ok(whole("width", value, 1920)?.clamp(1, MOST_PIXELS))
}

/// A whole number, or a complaint naming what it was for.
fn whole(what: &str, value: Option<&String>, default: u32) -> Result<u32, String> {
    match value {
        None => Ok(default),
        Some(text) => text
            .parse::<u32>()
            .map_err(|_| format!("{what} must be a whole number, and `{text}` is not one")),
    }
}

/// A number of seconds: finite and not negative.
///
/// `inf` is the interesting one. It used to reach `record`, where the frame
/// count is `(fps * hold).round() as usize` — which saturates to
/// `usize::MAX` rather than overflowing, so the recording did not fail, it
/// simply never ended.
fn seconds(what: &str, value: Option<&String>) -> Result<f64, String> {
    const DEFAULT: f64 = 2.5;
    let Some(text) = value else { return Ok(DEFAULT) };
    match text.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => Ok(seconds),
        _ => Err(format!("{what} must be a number of seconds, and `{text}` is not one")),
    }
}

/// What a deck's binary accepts, printed by `help`.
/// What the verbs are, and what the keys do.
///
/// The key list comes from `Bindings` rather than from this string, for the
/// reason the `F1` overlay does: rebinding is a table edit, and a list written
/// out here would be wrong the first time anyone made one.
fn usage(title: &str) {
    println!(
        "{title}

USAGE
    <deck> [present] [--at N[.S]] [--camera z,x,y] [--pane name,z,x,y]
           [--blend name,mix] [--plot name,x0,x1,y0,y1] [--spotlight r,x,y]
           [--arrange] [--moved slide,sides,x,y,nth,to-x,to-y]
           [--window x,y,w,h] [--unfocused] [--reload]
           [--software] [--adapter N|name] [--present]
           [--fit width|height|page] [--view keep|reset]
           [--bounds] [--grid | --page-edge] [--debug] [--keys] [--inspect]
                              open the presentation in a window. The verb may be left
                              out -- no arguments at all, or a leading flag, means
                              `present` -- and is spelled out when a script wants to
                              be explicit. Closing it prints a `resume:` line with
                              these, to open it there again.
                              The overlay flags are the keys B, shift-B, D, F1 and
                              i -- shift-B's second press, the page's edge alone, is
                              --page-edge -- and with --arrange are how a rebuild
                              puts back what was on screen; `--present` overrules all
                              of them.
                              --pane points one named pane, once per pane (§19b);
                              --blend sets one named blend's mix, once per blend
                              (§19c); --plot says what ranges a plot shows, in its
                              own units, once per plot, by its name or by its place
                              among the slide's plots (§25). All three carry what a
                              *hand* moved -- what a step did comes back with --at.
                              --spotlight opens with the light on the pointer on
                              (the key `s`, §18b): its radius and where it points,
                              in inches of the window.
                              --arrange opens with the slide being arranged by hand
                              (ctrl-e, §58b), and --moved puts back one thing that
                              had been moved, once per thing: the slide, the sides
                              it is anchored to (`tl` for Top + Left), the offset
                              the deck gives it, which placement saying that, and
                              where it was moved to. A move the deck has since been
                              edited to make matches nothing and is dropped.
                              --window is three things in one: x,y is the window's
                              outer top-left corner, where the system puts the frame,
                              while w,h is the *client* size -- the picture, not the
                              frame around it -- and all four are logical pixels, so
                              a line moved between displays of different scaling
                              still means the same window.
                              --unfocused opens it without taking the keyboard, which
                              is what a rebuild does when the deck it replaces did
                              not have it: somebody typing in an editor beside the
                              presentation must not have the next keystroke
                              swallowed.
                              --reload is for `stage watch` rather than for a person.
                              It turns on the whole handover: the window is built
                              cloaked, `ready` is printed once a frame is in it, and
                              `where?` and `quit` are taken on standard input.
                              Direct3D draws unless --software says otherwise; a run
                              that ends up in software says so and says why.
                              --adapter picks the card, by position or by part of its
                              name; without it the card driving the display the window
                              opens on wins, which is a question about the display
                              rather than about the card (ADR-0016). `adapters` lists
                              them and marks the one that would be chosen. --gpu is
                              accepted and means the default.
                              --present is for the talk itself: every authoring key
                              is removed, so nothing mistyped can outline, grid,
                              inspect or drag the slide in front of an audience.
                              Navigation, the camera, links, video and fullscreen
                              stay. The key list below shrinks to match.
                              --fit says how the slide meets a window that is not its
                              shape: by its width (the default, which in a wide window
                              loses the slide's bottom), by its height, or the whole
                              page with bars. The keys are zw, zh and za.
                              --view keep is the default: the camera stays where you
                              put it when the slide changes, until Escape. --view
                              reset frames every slide whole. zk switches between
                              them.
    <deck> check              compile it and report diagnostics
    <deck> render [prefix] [width] [--bounds] [--grid | --page-edge]
                              write each state to a PNG, 1920 across by default and
                              16384 at the widest.
                              --bounds annotates named objects, anchors and offsets;
                              --grid rules it in inches, the unit the offsets use;
                              --page-edge draws the page's edge alone
    <deck> pdf [file]         write the deck as a PDF, one page per state, plus one
                              per blend layer no state showed whole (§19c)
    <deck> record [prefix] [fps] [hold] [width]
                              write every frame of the talk, camera and all
    <deck> inspect [n] [name] print slide n's scene, or one named object in it
    <deck> names [substring]  list every named object in the deck and where it is
    <deck> package [dir]      assemble everything it needs to run elsewhere
    <deck> fonts [dir...]     list the fonts discovery can see
    <deck> adapters           list the graphics cards a presentation could run on
    <deck> help, --help, -h   this, and the keys below
"
    );
    println!("{}", indented(&stage_runtime::debug::keys(&stage_runtime::Bindings::default())));
}

/// The key list, indented to sit under a heading like the rest of the usage.
fn indented(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| if line.is_empty() { String::new() } else { format!("    {line}") })
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

/// Where a deck's assets are, whether it was `cargo run` or copied to a
/// conference laptop.
///
/// Expands to the executable's own directory, except when the executable is
/// sitting in a Cargo `target` directory — in which case it is the deck crate's
/// source directory, because during development that is where the figures are
/// and `target/debug` is not.
///
/// ```no_run
/// # use stage::prelude::*;
/// # fn main() -> ExitCode {
/// Deck::new().assets(deck_root!()).run()
/// # }
/// ```
///
/// §28 is why this exists: a built deck has to find its figures on a machine
/// that has never seen `cargo`, and a deck under development has to find them
/// without pretending it has been packaged. The compile-time path is the
/// fallback rather than the first choice, so a package can never be shadowed by
/// a directory that only exists on the author's machine.
#[macro_export]
macro_rules! deck_root {
    () => {
        // `option_env!` rather than `env!`: a deck is a Rust *program*, not
        // necessarily a Cargo package. One compiled by `rustc` straight from a
        // single file has no manifest directory, and asking for one that is not
        // there would be a compile error rather than a missing convenience.
        $crate::resolve_deck_root(option_env!("CARGO_MANIFEST_DIR"))
    };
}

/// The implementation of [`deck_root!`]. Call the macro instead: it supplies
/// the deck's own manifest directory, which this cannot know.
#[doc(hidden)]
pub fn resolve_deck_root(manifest_dir: Option<&str>) -> PathBuf {
    let root = root_for(std::env::current_exe().ok().as_deref(), manifest_dir);
    // The first answer is the deck's: `deck_root!()` is evaluated while the
    // deck is being built up, before `run` asks anything. See `DECK_ROOT`.
    let _ = DECK_ROOT.set(root.clone());
    root
}

/// What `deck_root!()` answered, for the verbs that have to relate the deck's
/// assets to the deck.
///
/// `package` copies a deck's figures to where a *copy* of the deck will look,
/// which is the assets directory relative to the deck's own -- and only the
/// macro knows the deck's own, because for a Cargo package it is the manifest
/// directory of a crate this one has never heard of. A process is one deck, so
/// one remembered answer is the whole of the state.
static DECK_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// [`resolve_deck_root`] with the executable handed to it.
///
/// Split out so the rule can be tested. `current_exe` under `cargo test` is
/// inside a `target` directory, which is the *fallback* path — so the case that
/// matters, a deck that has been copied somewhere and run, is the one a test
/// could not otherwise reach.
fn root_for(exe: Option<&Path>, manifest_dir: Option<&str>) -> PathBuf {
    if let Some(directory) = exe.and_then(Path::parent)
        && !in_cargo_target(directory)
    {
        return directory.to_path_buf();
    }
    match manifest_dir {
        Some(directory) => PathBuf::from(directory),
        // Built by `rustc` and run from inside a Cargo target directory, which
        // is unusual enough that the working directory is the better guess than
        // giving up.
        None => PathBuf::from("."),
    }
}

/// Whether a directory is inside a Cargo build directory.
///
/// A directory named `target` is not enough on its own — a deck about targets
/// could have one — so it also has to be the child of a directory holding a
/// `Cargo.toml`, which is what makes it Cargo's.
///
/// Nor is the name needed. `CARGO_TARGET_DIR` puts the build anywhere, under
/// any name, and a deck run from there looked for its figures beside its own
/// executable. Cargo signs every build directory it makes, and the signature
/// is what is read.
fn in_cargo_target(directory: &Path) -> bool {
    directory.ancestors().any(|ancestor| {
        (ancestor.file_name().is_some_and(|name| name == "target")
            && ancestor.parent().is_some_and(|parent| parent.join("Cargo.toml").is_file()))
            || std::fs::read_to_string(ancestor.join("CACHEDIR.TAG"))
                .is_ok_and(|tag| tag.contains("created by cargo"))
    })
}

/// Everything a deck needs, in one import.
pub mod prelude {
    pub use crate::{Deck, deck_root};
    pub use stage_deck::prelude::*;
    pub use stage_platform::{CrosshairLook, PointerLook};
    pub use stage_runtime::Fit;
    pub use stage_runtime::{Program, Restart};
    pub use std::process::ExitCode;
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_deck::prelude::*;

    #[test]
    fn slides_are_separated_by_page_breaks() {
        // The document model has no notion of a list of slides; it has one
        // content stream with breaks in it, because that is what a document is
        // and where the breaks fall is layout's business.
        let deck = Deck::new().slide("one").slide("two").slide("three");
        let breaks = deck.document().items.iter().filter(|i| matches!(i, Item::Pagebreak)).count();
        assert_eq!(breaks, 2);
    }

    #[test]
    fn a_single_slide_has_no_break() {
        let deck = Deck::new().slide("only");
        assert!(!deck.document().items.iter().any(|i| matches!(i, Item::Pagebreak)));
    }

    #[test]
    fn an_empty_deck_is_an_empty_document() {
        assert!(Deck::new().document().is_empty());
        assert!(Deck::new().is_empty());
    }

    #[test]
    fn slides_can_be_generated() {
        // The reason a deck is a program.
        let deck = Deck::new().slides((1..=5).map(|n| text(format!("slide {n}")).into_content()));
        assert_eq!(deck.len(), 5);
    }

    #[test]
    fn naming_a_font_asks_discovery_for_it() {
        // Otherwise a deck could name a face the machine does not have and get
        // silence: the default would say "Georgia" and the request would never
        // look for it.
        let deck = Deck::new().font("Georgia");
        assert_eq!(deck.page.text.font.as_deref(), Some("Georgia"));
        assert_eq!(deck.fonts.text.first().map(String::as_str), Some("Georgia"));
    }

    #[test]
    fn a_font_named_twice_is_asked_for_once() {
        let deck = Deck::new().font("Arial").font("Arial");
        assert_eq!(deck.fonts.text.iter().filter(|f| *f == "Arial").count(), 1);
    }

    #[test]
    fn the_page_defaults_to_the_shape_a_talk_wants() {
        let deck = Deck::new();
        assert_eq!(deck.page.width, Abs::inches(16.0));
        assert_eq!(deck.page.height, Abs::inches(9.0));
        assert_eq!(deck.page.margin, Abs::ZERO);
        // Paper's colours unless a deck says otherwise; dark is asked for.
        assert_eq!(deck.page.fill, Some(Color::WHITE));
        assert_eq!(deck.page.text.fill, Some(Color::BLACK));
        let dark = Deck::new().fill(Color::BLACK).text_fill(Color::WHITE);
        assert_eq!((dark.page.fill, dark.page.text.fill), (Some(Color::BLACK), Some(Color::WHITE)));
    }

    #[test]
    fn a_target_directory_is_recognised_only_when_it_is_cargos() {
        // This repository's own target directory, which is Cargo's.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        assert!(in_cargo_target(&root.join("target").join("debug")));
        // A directory that merely happens to be called `target` is not.
        assert!(!in_cargo_target(Path::new("/some/where/target/debug")));

        // `CARGO_TARGET_DIR`: any name, signed by cargo. Another program's
        // cache is signed too, and is not a build.
        let elsewhere = std::env::temp_dir().join(format!("stage-builds-{}", std::process::id()));
        std::fs::create_dir_all(elsewhere.join("debug")).expect("a directory");
        let tag = elsewhere.join("CACHEDIR.TAG");
        assert!(!in_cargo_target(&elsewhere.join("debug")));
        std::fs::write(&tag, "# This file is a cache directory tag created by restic.")
            .expect("a tag");
        assert!(!in_cargo_target(&elsewhere.join("debug")));
        std::fs::write(&tag, "# This file is a cache directory tag created by cargo.")
            .expect("a tag");
        assert!(in_cargo_target(&elsewhere.join("debug")));
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn the_deck_root_falls_back_to_where_the_deck_was_written() {
        // Under `cargo test` the executable is in `target`, so this is the
        // fallback path — which is exactly the development case it exists for.
        assert_eq!(resolve_deck_root(Some("C:/talks/ergodic")), PathBuf::from("C:/talks/ergodic"));
    }

    #[test]
    fn a_deck_that_was_copied_somewhere_looks_beside_itself() {
        // §28's case, and the one `cargo test` cannot reach with the real
        // executable: a built deck on a machine that has never seen cargo.
        assert_eq!(
            root_for(Some(Path::new("D:/talks/ergodic/talk.exe")), None),
            PathBuf::from("D:/talks/ergodic"),
            "beside the executable, not the working directory"
        );
        // And the executable wins over the manifest, so a package is never
        // shadowed by a directory that exists only on the author's machine.
        assert_eq!(
            root_for(Some(Path::new("D:/talks/ergodic/talk.exe")), Some("C:/src/ergodic")),
            PathBuf::from("D:/talks/ergodic")
        );
    }

    #[test]
    fn assets_default_to_the_deck_root_rather_than_the_working_directory() {
        // A deck that never called `.assets(..)` used to resolve figures
        // against `"."`, which §28 forbids assuming. The default is now the
        // same answer `deck_root!()` gives.
        assert_eq!(Deck::new().assets_root(), resolve_deck_root(None));
        assert_eq!(Deck::new().assets("Figures").assets_root(), PathBuf::from("Figures"));
    }

    #[test]
    fn a_deck_compiled_without_cargo_still_has_a_root() {
        // A deck built straight from one file with `rustc` has no manifest
        // directory (§15b: a deck is a Rust program, not necessarily a
        // package). Asking for one that is not there must not be a compile
        // error, and having none must not be a panic.
        assert_eq!(resolve_deck_root(None), PathBuf::from("."));
    }
}

#[cfg(test)]
mod command_line_tests {
    use super::{Plan, plan, verb};

    fn split(line: &[&str]) -> (String, Vec<String>) {
        let args: Vec<String> = line.iter().map(ToString::to_string).collect();
        let (command, rest) = verb(&args);
        (command.to_string(), rest.to_vec())
    }

    /// A whole command line as `run` reads it: verb, then its arguments.
    fn read(line: &[&str]) -> Result<Plan, String> {
        let args: Vec<String> = line.iter().map(ToString::to_string).collect();
        let (command, rest) = verb(&args);
        plan(command, rest)
    }

    #[test]
    fn no_arguments_at_all_presents() {
        assert_eq!(split(&[]), ("present".into(), vec![]));
    }

    #[test]
    fn a_named_verb_keeps_its_arguments() {
        let (command, rest) = split(&["render", "out", "1920"]);
        assert_eq!(command, "render");
        assert_eq!(rest, ["out", "1920"]);
    }

    #[test]
    fn a_leading_flag_means_present_and_is_not_eaten() {
        // The bug this exists for. `--gpu` was read as a verb, so a deck
        // refused the exact line its own usage text documents -- and the flag
        // must survive into `rest`, or it would be accepted and then ignored,
        // which is worse than refusing it.
        let (command, rest) = split(&["--gpu"]);
        assert_eq!(command, "present");
        assert_eq!(rest, ["--gpu"], "the flag is an argument, not a consumed verb");

        let (command, rest) = split(&["--at", "3.2", "--gpu", "--adapter", "1"]);
        assert_eq!(command, "present");
        assert_eq!(rest, ["--at", "3.2", "--gpu", "--adapter", "1"]);
    }

    #[test]
    fn present_may_still_be_written_out() {
        let (command, rest) = split(&["present", "--gpu"]);
        assert_eq!(command, "present");
        assert_eq!(rest, ["--gpu"], "the two forms reach the same place");
    }

    #[test]
    fn asking_for_help_is_not_a_presentation() {
        // The bug: every leading dash meant `present`, so `deck.exe --help`
        // opened a window, held the shell until it was killed, and the `help`
        // arm that names `--help` and `-h` was dead code.
        for line in [&["help"][..], &["--help"][..], &["-h"][..]] {
            let (command, rest) = split(line);
            assert_eq!(command, "help", "{line:?}");
            assert!(rest.is_empty(), "{line:?}");
        }
        // And it stays a request for help whatever follows it.
        assert_eq!(split(&["--help", "--gpu"]).0, "help");
    }

    #[test]
    fn a_flag_that_is_not_help_still_means_present() {
        // The rule `--help` is the exception to, which must not have been lost
        // in making the exception.
        assert_eq!(split(&["--gpu"]).0, "present");
        assert_eq!(split(&["--at", "3.2"]).0, "present");
        // `-h` is help; something merely starting with it is not.
        assert_eq!(split(&["-hold"]).0, "present");
    }

    #[test]
    fn something_that_is_not_a_verb_is_still_not_a_verb() {
        // A misspelling must keep reporting itself rather than being swept into
        // `present`, where it would be silently ignored as an unknown argument.
        assert_eq!(split(&["renderr"]).0, "renderr");
    }

    // --- positional arguments ------------------------------------------------

    #[test]
    fn the_defaults_are_what_the_usage_text_says() {
        assert_eq!(read(&["render"]), Ok(Plan::Render { prefix: "slide".into(), width: 1920 }));
        assert_eq!(
            read(&["record"]),
            Ok(Plan::Record { prefix: "frame".into(), fps: 30, hold: 2.5, width: 1920 })
        );
        assert_eq!(read(&["inspect"]), Ok(Plan::Inspect { slide: 0, name: None }));
        assert_eq!(read(&["check"]), Ok(Plan::Bare));
    }

    #[test]
    fn positional_arguments_are_read_in_order() {
        assert_eq!(
            read(&["render", "out", "3840"]),
            Ok(Plan::Render { prefix: "out".into(), width: 3840 })
        );
        assert_eq!(
            read(&["record", "talk", "60", "1.5", "1280"]),
            Ok(Plan::Record { prefix: "talk".into(), fps: 60, hold: 1.5, width: 1280 })
        );
        // A slide is counted from one by the presenter and from zero by
        // everything under this.
        assert_eq!(
            read(&["inspect", "3", "map"]),
            Ok(Plan::Inspect { slide: 2, name: Some("map".into()) })
        );
    }

    #[test]
    fn a_render_flag_does_not_take_a_positional_place() {
        // `--bounds` may go anywhere; the prefix and the width keep theirs.
        assert_eq!(
            read(&["render", "--bounds", "out", "800"]),
            Ok(Plan::Render { prefix: "out".into(), width: 800 })
        );
    }

    #[test]
    fn a_number_that_is_not_a_number_is_refused_rather_than_defaulted() {
        // Every one of these used to be accepted silently and produce the
        // wrong output: 1920 across, 30 frames a second, 2.5 seconds.
        for line in [
            &["render", "out", "192o"][..],
            &["record", "talk", "3o"][..],
            &["record", "talk", "30", "soon"][..],
            &["record", "talk", "30", "2.5", "wide"][..],
        ] {
            let complaint = read(line).expect_err(&format!("{line:?} should be refused"));
            assert!(complaint.contains("is not one"), "{complaint}");
        }
    }

    #[test]
    fn a_hold_must_be_a_finite_number_of_seconds() {
        // `inf` reached the frame count as `(fps * hold).round() as usize`,
        // which saturates rather than overflowing: the recording did not fail,
        // it never ended.
        for hold in ["inf", "-inf", "NaN", "-1"] {
            assert!(read(&["record", "talk", "30", hold]).is_err(), "{hold} should be refused");
        }
        assert!(read(&["record", "talk", "30", "0"]).is_ok(), "zero is a hold of no time");
    }

    #[test]
    fn an_impossible_width_or_rate_is_brought_into_range() {
        // Zero pixels across is not a mistake worth refusing -- there is one
        // sensible thing to do with it -- and a rate above 240 is a recording
        // nobody can play.
        assert_eq!(
            read(&["render", "out", "0"]),
            Ok(Plan::Render { prefix: "out".into(), width: 1 })
        );
        let Ok(Plan::Record { fps, .. }) = read(&["record", "talk", "9000"]) else {
            panic!("a rate in range")
        };
        assert_eq!(fps, 240);

        // And the other end, which was unbounded. A frame is `f32` per channel,
        // so a width is an allocation: `render out 200000` asked for 360 GB and
        // aborted the process, and `render out 4000000000` panicked with a
        // capacity overflow. Neither is a diagnostic, and both are a typo.
        for width in ["200000", "4000000000", "4294967295"] {
            assert_eq!(
                read(&["render", "out", width]),
                Ok(Plan::Render { prefix: "out".into(), width: super::MOST_PIXELS }),
                "{width} should be brought into range"
            );
        }
        let Ok(Plan::Record { width, .. }) = read(&["record", "talk", "30", "2.5", "200000"])
        else {
            panic!("a width in range")
        };
        assert_eq!(width, super::MOST_PIXELS, "record takes a width too");
        // A width somebody might actually want is untouched.
        assert_eq!(
            read(&["render", "out", "3840"]),
            Ok(Plan::Render { prefix: "out".into(), width: 3840 })
        );
    }

    #[test]
    fn an_opening_position_that_is_not_one_is_refused() {
        // `render out 192o` was refused and `--at abc` was not: the runtime
        // reads it with `parse().ok()?` and takes `None` to mean the beginning,
        // so a typo opened slide one and said nothing.
        for line in [
            &["--at", "abc"][..],
            &["--at", "3.x"][..],
            &["--at", "-1"][..],
            &["--at", ""][..],
            &["present", "--at", "one"][..],
            // A trailing flag with nothing after it, which the runtime also
            // ignores.
            &["--at"][..],
            &["--at", "--gpu"][..],
        ] {
            let complaint = read(line).expect_err(&format!("{line:?} should be refused"));
            assert!(complaint.contains("--at takes a slide"), "{complaint}");
        }
        // And what the watcher writes back is accepted, which is the loop this
        // must not break.
        for line in [&["--at", "3"][..], &["--at", "3.2"][..], &["--at", "1.1", "--gpu"][..]] {
            assert_eq!(read(line), Ok(Plan::Bare), "{line:?}");
        }
    }

    #[test]
    fn inspect_says_it_wants_a_slide_number() {
        // `inspect map` printed slide one's scene while the author waited to be
        // told about an object called `map`.
        let complaint = read(&["inspect", "map"]).expect_err("a name is not a slide");
        assert!(complaint.contains("inspect takes a slide number first"), "{complaint}");
        assert!(
            complaint.contains("inspect 3 map"),
            "it should show the line to type: {complaint}"
        );
    }
}
