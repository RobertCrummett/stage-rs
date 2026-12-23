//! A compiled presentation.
//!
//! Source in, scenes out. This is the boundary between the parts of the system
//! that read a document and the parts that show one: everything below it runs
//! once, and everything above it runs sixty times a second.
//!
//! # The scenes do not borrow the fonts
//!
//! A `Fonts` borrows a `FontChain`, which borrows `Font`s, which borrow the
//! bytes read from disk. A struct holding the bytes *and* the things borrowing
//! them would be self-referential, which this crate cannot express — it carries
//! `#![forbid(unsafe_code)]`.
//!
//! It does not have to. A [`Scene`] is finished geometry: layout has already
//! consulted the fonts and written down where every glyph goes, so a scene
//! borrows nothing and the renderer needs no font to draw one. That is §63 —
//! structure preserved, pixels not baked — and this is the first place it pays
//! off.
//!
//! What is kept is the **bytes**, which borrow nothing either. Live data (§24)
//! needs to set text again while the presentation runs, so the borrow graph is
//! rebuilt on demand by [`Compiled::with_fonts`] rather than held. Rebuilding
//! it is reading table offsets — see `relaying_out_text_is_not_expensive` in
//! this crate's tests for what it actually costs.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use stage_core::{Abs, Diagnostics, ResourceKind, Size, Span};
use stage_doc::{Content, Item, Slide};
use stage_layout::{
    Fonts, MathFont, Page, PlotSlot, ResolvedImage, Slot, VideoSlot, relay_out, render, replot,
};
use stage_live::Value;

use crate::state::{self, State};
use stage_render::TextureCache;
use stage_scene::{Resources, Scene};
use stage_text::discover::Library;
use stage_text::{Cut, Font, FontChain, MathTable, Role};

/// The byte-order mark, as the character it is.
///
/// Named because `\u{feff}` inside a `trim_start_matches` call is a puzzle
/// rather than a constant, and an invisible character deserves a name.
const BOM: char = '\u{feff}';

/// What a shed figure is kept at, in pixels on its long side.
///
/// Enough to recognise a figure and to fill a slide with something rather than
/// nothing while the file is read again; far too little to read a label off.
/// A 4096-pixel figure shed to this gives back about 98% of its memory.
const THUMBNAIL: u32 = 512;

/// The floor, for a deck with more figures than thumbnails will fit.
///
/// Barely a picture, but a slide showing a blur is a slide the audience can see
/// is loading. A slide showing nothing is one they think is broken.
const SMALLEST: u32 = 128;

/// Every image resource a scene draws.
fn figures_of(scene: &Scene) -> std::collections::HashSet<stage_core::ResourceId> {
    scene
        .nodes()
        .iter()
        .filter_map(|node| match &node.kind {
            stage_scene::NodeKind::Image(image) | stage_scene::NodeKind::Video(image) => {
                Some(image.resource)
            }
            _ => None,
        })
        .collect()
}

/// A presentation ready to show.
pub struct Compiled {
    /// One scene per slide, in order.
    pub slides: Vec<Scene>,
    /// The page the slides were laid out for.
    pub page: Page,
    /// What the deck says about itself for an exported file to carry, key to
    /// text: a title, an author, notes on how its results were made.
    ///
    /// Nothing draws it and the presentation never reads it. Empty unless the
    /// deck set some, which a `Compiled` from anywhere but a deck never has.
    pub metadata: std::collections::BTreeMap<String, String>,
    /// Everything that went wrong compiling it.
    pub diagnostics: Diagnostics,
    /// The directory assets resolve against (§28).
    pub root: PathBuf,
    /// What the fonts turned out to be.
    pub fonts: Vec<FontReport>,
    /// The images the slides refer to, decoded once (§31).
    pub textures: TextureCache,
    /// Figures decoding in the background, and which ones.
    ///
    /// A talk opens on its first slide, so that is the only slide whose figures
    /// have to be in hand before anything can be shown; the rest decode while
    /// the presenter is introducing themselves (ADR-0014). The same pool later
    /// serves figures asked for again after a memory budget evicted them, which
    /// is why it outlives the opening.
    background: stage_render::Loader,
    /// Figures requested and not yet arrived.
    pending: std::collections::HashSet<stage_core::ResourceId>,
    /// Large pictures a program sent, being made ready off this thread.
    pictures: crate::pictures::Pictures,
    /// Figures whose pixels a program supplied (§24).
    ///
    /// Their file is the placeholder and no longer what they show, so it must
    /// never be read for one of these again: not when it finishes loading late,
    /// not to restore a figure memory was taken back from -- which is why it is
    /// not taken back from these -- and not to sharpen one looked at closely.
    given: std::collections::HashSet<stage_core::ResourceId>,
    /// How many bytes of decoded figures to hold.
    ///
    /// `usize::MAX` by default, which is what an export wants: it needs every
    /// figure and gains nothing from dropping one it will ask for again. A
    /// presentation sets a real number.
    budget: usize,
    /// Each resident figure's last use, newest largest, for eviction order.
    used: std::collections::HashMap<stage_core::ResourceId, u64>,
    /// The clock those stamps come from.
    clock: u64,
    /// Images that arrived *inside* another asset and have no file of their
    /// own — an SVG's `<image>` carries its own PNG.
    ///
    /// Registered under a synthetic key so one figure drawn on several slides
    /// shares a texture, which means the key looks like a path and is not one.
    /// A package has to know the difference (§57).
    embedded: std::collections::HashSet<stage_core::ResourceId>,
    /// The vector figures the deck read.
    ///
    /// Kept separately because an SVG is *parsed* rather than registered as a
    /// texture -- it becomes paths in the scene, not pixels -- so nothing in
    /// the resource registry knows it exists. A package that did not ask would
    /// silently leave every vector figure behind, which is what the first one
    /// did (§57).
    figures: Vec<String>,
    /// Where each of those images came from.
    ///
    /// Kept because a figure the camera has zoomed into is read again, for one
    /// region at higher resolution (ADR-0014). The cache holds pixels; only
    /// this holds the path they came from.
    resources: Resources,
    /// Each figure's size in pixels and its resolution, as its header said when
    /// the deck was laid out: what a region laid out again asks of its figures.
    /// Without it a live series moving a line over a map read the map's file
    /// from disk again on every movement of the mouse -- tens of megabytes for
    /// two numbers -- and a long drag outran the frame loop.
    sizes: std::collections::BTreeMap<String, (Size, Option<f64>)>,
    /// The live regions the deck declared (§23, §24).
    pub live: Vec<Slot>,
    /// The page numbers the deck asked for, per slide.
    ///
    /// Set again on every state, because a stepped slide is several pages of a
    /// handout and a page number counts what a reader turns. See
    /// [`Compiled::number_pages`].
    counters: Vec<Slot>,
    /// The plots the deck drew, in the order it wrote them (§25).
    ///
    /// Kept so that one can be drawn again over another part of its data: a
    /// plot is a window onto data, and looking somewhere else in it means
    /// lowering the same model over different ranges. See
    /// [`Compiled::replot`].
    plots: Vec<PlotSlot>,
    /// Plots a relayout has drawn afresh since anybody last asked: which slide,
    /// and the node that is there now.
    ///
    /// Each is as the deck's own model draws it, which is not necessarily what
    /// a presenter was looking at. See [`Compiled::take_relaid_plots`].
    relaid_plots: Vec<(usize, stage_core::NodeId)>,
    /// The videos the deck placed (§26).
    pub videos: Vec<VideoSlot>,
    /// The font files this deck was laid out with.
    ///
    /// Kept so that text can be set again while the presentation runs. Bytes
    /// rather than parsed faces: a parsed face borrows its bytes, and holding
    /// both would be the self-referential struct the module note explains this
    /// crate cannot write.
    faces: Vec<Face>,
    /// The states of each slide, one entry per slide, never empty (§20).
    ///
    /// A slide with no steps has one state, so this is the same shape whether a
    /// deck uses states or not and nothing has to ask whether it does.
    pub states: Vec<Vec<State>>,
    /// What each slide's states were resolved from: name to node, per slide.
    ///
    /// The states hold [`stage_core::NodeId`]s, which are handles into one
    /// scene and do not survive that scene's nodes being replaced. Laying a
    /// live region out again replaces every node under it, so a step naming a
    /// tag *inside* a live region stopped working the moment the first update
    /// arrived — silently, because writing a property through a stale handle is
    /// a no-op rather than an error. This is what [`Compiled::re_resolve`] uses
    /// to put them back in touch.
    named: Vec<Vec<(String, stage_core::NodeId)>>,
    /// Nodes a relayout has rebuilt that a step addresses: which slide, and
    /// the node as it is now.
    ///
    /// Putting the states back in touch with the scene is half of it. The
    /// other half is that a rebuilt node is *as laid out* -- shown, opaque,
    /// unmoved -- and whatever state is showing may say otherwise. That is the
    /// session's to put right, since the session is what knows which state is
    /// showing; this is how it finds out there is something to do. Taken by
    /// [`Compiled::take_rebuilt`].
    rebuilt: Vec<(usize, stage_core::NodeId)>,
}

/// One face a deck was compiled with, and the name it answers to.
///
/// The family is the one that was *requested*, not the one in the file: §5.3
/// makes the family a property of a run of text, so `font("Times New Roman")`
/// on a box has to match against what the deck asked for rather than against
/// whichever of a font's several naming records the system chose.
struct Face {
    family: String,
    role: Role,
    cut: Cut,
    font: stage_text::discover::LoadedFont,
}

/// One font a deck was compiled with.
///
/// Recorded rather than discarded because §6's failure is the *silent*
/// substitution. A deck that got regular Arial where it asked for bold should
/// be able to say so without the author noticing the shapes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FontReport {
    /// The family that was asked for.
    pub requested: String,
    /// The cut that was asked for.
    pub cut: Cut,
    /// What was loaded, or `None` if nothing was.
    pub resolved: Option<PathBuf>,
    /// Whether the cut is the one requested.
    pub exact: bool,
}

/// Which typefaces a deck is compiled against, and in what order.
///
/// This is the deck's stated *preference*: the family it sets as its default,
/// what to fall back to, and where to look. Order matters here and nowhere
/// else, because it is the fallback order.
///
/// It is not the whole set. Every family the document names anywhere -- a run
/// with its own `.font(..)`, a styled block -- is added by
/// [`stage_doc::Content::families`] when the deck is compiled, after these, so
/// that naming a face resolves it without reordering the chain. It was a fixed
/// list alone until then, and a family named only on a run was set in the
/// default face with no diagnostic (§6, §34).
#[derive(Clone, Debug)]
pub struct FontRequest {
    /// Prose families, most preferred first.
    pub text: Vec<String>,
    /// The mathematics family.
    pub math: String,
    /// Emoji and pictograph families: consulted after prose and
    /// mathematics, for what neither sets.
    pub emoji: Vec<String>,
    /// Directories to search before the system ones.
    pub directories: Vec<PathBuf>,
    /// Directories the deck named, searched before those, and reported when
    /// they are not there. `directories` are places fonts *may* be.
    pub asked: Vec<PathBuf>,
}

impl Default for FontRequest {
    fn default() -> Self {
        Self {
            text: vec!["Arial".into(), "Times New Roman".into()],
            math: "New Computer Modern Math".into(),
            // The system's own: Windows' Segoe UI Emoji, and on a Mac, which
            // has no colour emoji font the engine can draw, the family that
            // sets what its prose fonts lack (`colour_emoji_families` and
            // `fallback_families` say why). The same place in the chain on
            // both, after prose and mathematics.
            emoji: [stage_platform::colour_emoji_families(), stage_platform::fallback_families()]
                .concat(),
            directories: bundled_directories(),
            asked: Vec::new(),
        }
    }
}

/// Where the fonts that ship with the runtime live.
///
/// The mathematics font is one of these: no operating system installs an
/// OpenType `MATH` font, so a build that cannot find its own bundled one sets
/// no equations at all. Leaving each caller to know the path meant every
/// caller *except one* got that wrong, which is how this function came to
/// exist.
///
/// Two locations, in order:
///
/// 1. `fonts/` beside the executable, which is where §28's portable package
///    puts them and the only one that matters for a copied presentation.
/// 2. The repository's `assets/fonts`, resolved from the compile-time manifest
///    path. A development convenience, and honestly that: it is baked in at
///    build time and means nothing on another machine. It is last, so it can
///    never shadow a font a package actually ships.
pub fn bundled_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        directories.push(parent.join("fonts"));
    }
    directories.push(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("assets").join("fonts"),
    );
    directories
}

/// Whether a compile decodes the deck's figures.
///
/// Geometry does not need them: an image's size in the scene comes from its
/// *header*, read during layout, not from its contents. A verb that only reads
/// the scene — `names`, `inspect` — can skip decoding altogether, and skipping
/// is worth a great deal.
///
/// On the radiometric deck it is the difference between half a second and
/// three. The first slide's figures are decoded synchronously, the rest are
/// queued behind them, and dropping the deck then waits nearly two seconds for
/// whatever is still in flight — which cannot be aborted safely part-way
/// through a decode, so the only way not to wait is not to start.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Figures {
    /// Decode them: anything that draws.
    Decoded,
    /// Do not: anything that only reads the scene.
    Skipped,
}

impl Compiled {
    /// Lays out content that is already built, however it was built.
    ///
    /// A deck is a Rust program (§15b): it hands over a `Content` and a
    /// `Page`, and there is nothing to parse. What is left is everything that
    /// needs the operating system — finding fonts, reading figures — and the
    /// layout pass that turns measurements into scenes.
    ///
    /// Never fails outright. A deck that names a missing figure produces the
    /// slides it can and a diagnostic for the rest (§34); the alternative is a
    /// talk that will not start.
    ///
    /// `root` is the directory assets resolve against (§28).
    pub fn compile_content(
        content: &Content,
        page: Page,
        root: &Path,
        request: &FontRequest,
    ) -> Self {
        Self::compile_content_with(content, page, root, request, Figures::Decoded)
    }

    /// [`Compiled::compile_content`], saying whether to decode the figures.
    pub fn compile_content_with(
        content: &Content,
        page: Page,
        root: &Path,
        request: &FontRequest,
        figures: Figures,
    ) -> Self {
        let mut diagnostics = Diagnostics::new();

        // The font bytes live exactly as long as this function. See the module
        // note on why nothing that outlives it borrows them.
        for asked in &request.asked {
            if !asked.is_dir() {
                diagnostics.push(
                    stage_core::Diagnostic::warning(
                        Span::DETACHED,
                        format!("there is no font directory {}", asked.display()),
                    )
                    .with_help(
                        "a relative path is from where the deck is run; \
                         `deck_root!().join(..)` is from where the deck is",
                    ),
                );
            }
        }
        let mut directories = request.asked.clone();
        directories.extend(request.directories.iter().cloned());
        directories.extend(stage_platform::system_directories());
        let library = Library::scan(&directories);

        let mut loaded = Vec::new();
        let mut reports = Vec::new();
        let mut wanted: Vec<(String, Role, Cut)> = Vec::new();
        // The request first, because its order is the fallback order: a deck
        // says which family it prefers and what to fall back to, and that is a
        // decision the document cannot make.
        //
        // Then every family the document names anywhere else. Those are not
        // preferences -- a run that asks for Georgia wants Georgia -- so they
        // go after, where they can be resolved by name without displacing the
        // chain. Before this, a family named only on a run was never looked
        // for, the run was set in the default face, and nothing said so: the
        // chain had no Georgia to miss (§6, §34).
        let named = content.families();
        let families =
            request.text.iter().chain(named.iter().filter(|f| !request.text.contains(f)));
        for family in families {
            for cut in [Cut::REGULAR, Cut::BOLD, Cut::ITALIC, Cut::BOLD_ITALIC] {
                wanted.push((family.clone(), Role::Text, cut));
            }
        }
        wanted.push((request.math.clone(), Role::Math, Cut::REGULAR));
        for family in &request.emoji {
            wanted.push((family.clone(), Role::Emoji, Cut::REGULAR));
        }

        for (family, role, cut) in wanted {
            match library.load(&family, cut) {
                Ok(font) => {
                    // A cut that fell back to another cut of the same family is
                    // already in the chain under its own cut; adding it again
                    // would shadow the real one.
                    let substituted = !font.exact;
                    let family_name = family.clone();
                    reports.push(FontReport {
                        requested: family,
                        cut,
                        resolved: Some(font.path.clone()),
                        exact: font.exact,
                    });
                    if !substituted {
                        loaded.push(Face { family: family_name, role, cut, font });
                    }
                }
                Err(missing) => {
                    // Only the regular cut is worth complaining about: a family
                    // with no italic is ordinary, a family that is absent is
                    // not.
                    if cut == Cut::REGULAR {
                        diagnostics.warning(stage_core::Span::DETACHED, missing.to_string());
                    }
                    reports.push(FontReport {
                        requested: family,
                        cut,
                        resolved: None,
                        exact: false,
                    });
                }
            }
        }

        let mut parsed: Vec<(Role, Cut, &str, Font<'_>)> = Vec::new();
        for face in &loaded {
            match face.font.parse() {
                Ok(font) => parsed.push((face.role, face.cut, &face.family, font)),
                Err(e) => diagnostics
                    .warning(Span::DETACHED, format!("{}: {e}", face.font.path.display())),
            }
        }
        let mut chain = FontChain::new();
        for (role, cut, family, font) in &parsed {
            // Registered under the name it was *asked for*, which is what a
            // deck's `font("Times New Roman")` has to match against.
            chain.push_named(font.clone(), *role, *cut, *family);
        }
        if chain.is_empty() {
            diagnostics.error(
                Span::DETACHED,
                "no usable fonts were found, so nothing can be set".to_string(),
            );
        }

        // Mathematics needs the MATH table, not just the outlines.
        let math_font = parsed.iter().find(|(role, ..)| *role == Role::Math).map(|(.., f)| f);
        let math_table = math_font.and_then(|font| MathTable::parse(font.directory()));
        let math = match (math_font, math_table.as_ref()) {
            (Some(font), Some(table)) => Some(MathFont { font, table }),
            _ => None,
        };
        if math.is_none() {
            diagnostics.warning(
                stage_core::Span::DETACHED,
                format!(
                    "no mathematics font: \"{}\" was not found or carries no MATH table, \
                     so equations cannot be set",
                    request.math
                ),
            );
        }

        let fonts = Fonts { chain: &chain, math: math.as_ref() };
        let root = root.to_path_buf();
        let mut assets = FileAssets::new(root.clone());
        let out = render(content, &page, &fonts, &mut assets);
        diagnostics.extend(out.diagnostics);
        for problem in std::mem::take(&mut assets.problems) {
            diagnostics.push(
                stage_core::Diagnostic::warning(Span::DETACHED, problem)
                    .with_help("the rest of the figure was drawn; this part was left out"),
            );
        }
        // And the figures that were read and could not be used at all, which
        // used to be a silence: the sniff said "not SVG", the image reader said
        // "not a picture", and the only thing that reached the author was
        // layout's `cannot load`.
        for refused in std::mem::take(&mut assets.unreadable) {
            diagnostics.push(
                stage_core::Diagnostic::warning(Span::DETACHED, refused)
                    .with_help("figures are PNG, JPEG, or SVG saved as UTF-8"),
            );
        }
        // And the videos, for the same reason.
        for refused in std::mem::take(&mut assets.unplayable) {
            diagnostics.push(stage_core::Diagnostic::warning(Span::DETACHED, refused).with_help(
                "a video is a directory of numbered PNG or JPEG frames, or a file this \
                 machine can decode (H.264 in an `.mp4` is the one every Windows has)",
            ));
        }

        // Every image the slides refer to, decoded before it is drawn rather
        // than during a frame (§31).
        let mut textures = TextureCache::new();
        // Images embedded inside figures first: they have no path, so the
        // registry cannot find them and would report each as missing.
        for (id, data) in &assets.embedded {
            if let Err(e) = textures.insert(*id, data) {
                diagnostics.warning(Span::DETACHED, format!("an embedded image: {e}"));
            }
        }

        // The first slide's figures now; the rest while it is being looked at.
        //
        // A deck that decoded everything up front took fifty seconds to open,
        // and would take longer as its figures grew. Nothing is lost by
        // deferring: a figure that is *missing* was already diagnosed by
        // layout, which reads every file's header to learn its aspect ratio, so
        // the only thing this defers is the discovery that a file which exists
        // and has a valid header cannot be fully decoded.
        let loader = stage_render::Loader::new(0);
        let mut deferred_ids = std::collections::HashSet::new();
        if figures == Figures::Decoded {
            let wanted_now = out.slides.first().map(figures_of).unwrap_or_default();
            let mut later = Vec::new();
            for (id, path) in textures.missing(&assets.resources, &root) {
                if wanted_now.contains(&id) {
                    loader.request(id, path, textures.max_dimension());
                } else {
                    later.push((id, path));
                }
            }
            for loaded in loader.wait() {
                let id = loaded.id;
                if let Err(e) = textures.absorb(loaded) {
                    let what = assets
                        .resources
                        .get(id)
                        .map_or_else(|| "an image".into(), |e| e.path.display().to_string());
                    diagnostics.warning(
                        Span::DETACHED,
                        format!("image '{what}' could not be loaded: {e}"),
                    );
                }
            }
            for (id, path) in later {
                deferred_ids.insert(id);
                loader.request(id, path, textures.max_dimension());
            }
        }

        let states = vec![vec![State::default()]; out.slides.len()];
        let named = vec![Vec::new(); out.slides.len()];
        Self {
            slides: out.slides,
            page,
            metadata: std::collections::BTreeMap::new(),
            embedded: assets.embedded.iter().map(|(id, _)| *id).collect(),
            // Only the ones that parsed. The cache remembers failures too, so
            // that a figure which is not an SVG is not re-read on every slide
            // -- and collecting those as well made a missing `.png` appear as a
            // missing *vector* figure, reported twice and packaged never.
            figures: assets
                .figures
                .iter()
                .filter(|(_, parsed)| parsed.is_some())
                .map(|(path, _)| path.clone())
                .collect(),
            resources: assets.resources,
            sizes: assets.sizes,
            background: loader,
            pending: deferred_ids,
            pictures: crate::pictures::Pictures::default(),
            given: std::collections::HashSet::new(),
            budget: usize::MAX,
            used: std::collections::HashMap::new(),
            clock: 0,
            live: out.live,
            counters: out.counters,
            plots: out.plots,
            relaid_plots: Vec::new(),
            videos: out.videos,
            faces: loaded,
            diagnostics,
            root,
            fonts: reports,
            textures,
            states,
            named,
            rebuilt: Vec::new(),
        }
    }

    /// Lays out a deck whose slides may have states (§20).
    ///
    /// The bodies are laid out as one document, with a page break between them,
    /// because the page counter runs across the whole deck and a slide laid out
    /// alone would not know what number it is. The steps are then resolved
    /// against the slides that came back.
    pub fn compile_slides(
        slides: &[Slide],
        page: Page,
        root: &Path,
        request: &FontRequest,
    ) -> Self {
        Self::compile_slides_with(slides, page, root, request, Figures::Decoded)
    }

    /// [`Compiled::compile_slides`], saying whether to decode the figures.
    pub fn compile_slides_with(
        slides: &[Slide],
        page: Page,
        root: &Path,
        request: &FontRequest,
        figures: Figures,
    ) -> Self {
        let mut body = Content::new();
        for (index, slide) in slides.iter().enumerate() {
            if index > 0 {
                body.push(Item::Pagebreak);
            }
            body.items.extend(slide.body.items.iter().cloned());
        }

        let mut compiled = Self::compile_content_with(&body, page, root, request, figures);
        compiled.resolve_states(slides);
        // Layout numbered the pages by slide, which is right only where no
        // slide has steps. Renumber every slide's first state now, so a deck
        // that is never presented -- an export, a regression render -- still
        // gets the numbers a reader would see.
        for slide in 0..compiled.slides.len() {
            compiled.number_pages(slide, 0);
        }
        compiled
    }

    /// How many figure decodes were given up on rather than answered.
    ///
    /// Zero on every healthy run. Nonzero means a decode thread panicked or a
    /// job outlived the loader's deadline, which is a fault in this project or
    /// in the machine rather than in a deck -- and the symptom is a figure that
    /// never arrives, which looks exactly like a figure that is still on its
    /// way. `stage_render::Loader::lost` is where the count comes from; this is
    /// both of this deck's loaders, because a presenter asking "why is that
    /// blank?" does not care which pool lost it.
    #[must_use]
    pub fn lost_figures(&self) -> usize {
        self.background.lost()
    }

    /// Takes whatever finished decoding in the background.
    ///
    /// Cheap and non-blocking, so the frame loop calls it every frame. Returns
    /// how many figures arrived and were taken in, which is the caller's cue to
    /// draw again, and what went wrong with any that would not be — normally
    /// nothing, and never a reason to stop: a figure that will not decode
    /// leaves a slide without it and a diagnostic saying so (§34).
    ///
    /// It returned only the problems, once, and the session drew again only on
    /// a problem: a figure that arrived for the slide on screen was taken in
    /// and nothing said so. A slide opened before its figures -- every rebuild
    /// under `stage watch` that is not on slide one -- stayed without them
    /// until the presenter left it and came back.
    pub fn pump(&mut self) -> (usize, Vec<String>) {
        let mut arrived = 0;
        let mut problems = Vec::new();
        for loaded in self.background.drain() {
            let id = loaded.id;
            // A detail window is not a figure arriving; it does not clear the
            // pending mark, and its owner is already resident.
            if loaded.region.is_none() {
                self.pending.remove(&id);
            }
            if self.given.contains(&id) {
                continue;
            }
            match self.textures.absorb(loaded) {
                Ok(()) => arrived += 1,
                Err(e) => problems.push(format!("{}: {e}", self.describe(id))),
            }
        }
        let made = self.pictures.take();
        self.put_up(made, &mut arrived, &mut problems);
        for problem in &problems {
            self.diagnostics.warning(Span::DETACHED, problem.clone());
        }
        (arrived, problems)
    }

    /// Waits for every figure, and reports what could not be decoded.
    ///
    /// What an export, a headless render or `check` wants: those must not begin
    /// until everything is in hand, and they gain nothing from showing a first
    /// slide early. A presentation calls [`Compiled::pump`] instead.
    pub fn finish_loading(&mut self) {
        for loaded in self.background.wait() {
            let id = loaded.id;
            self.pending.remove(&id);
            if self.given.contains(&id) {
                continue;
            }
            if let Err(e) = self.textures.absorb(loaded) {
                let what = self.describe(id);
                self.diagnostics
                    .warning(Span::DETACHED, format!("image '{what}' could not be loaded: {e}"));
            }
        }
        let (made, mut problems) = (self.pictures.wait(), Vec::new());
        self.put_up(made, &mut 0, &mut problems);
        for problem in problems {
            self.diagnostics.warning(Span::DETACHED, problem);
        }
    }

    /// Shows pictures that were made off this thread.
    fn put_up(
        &mut self,
        made: Vec<crate::pictures::Made>,
        arrived: &mut usize,
        problems: &mut Vec<String>,
    ) {
        for made in made {
            match made.texture {
                Some(texture) => {
                    self.textures.insert_texture(made.id, texture);
                    *arrived += 1;
                }
                None => problems.push(format!(
                    "{}: a picture a program sent for it could not be used",
                    self.describe(made.id)
                )),
            }
        }
    }

    /// How many figures are still decoding.
    pub fn still_loading(&self) -> usize {
        self.pending.len()
    }

    /// How many bytes of decoded figures to hold (ADR-0014).
    ///
    /// Above this, figures nothing on screen needs are dropped, least recently
    /// used first, and read again if the presenter goes back to them. Below it,
    /// nothing is ever dropped. `usize::MAX` disables eviction, which is what
    /// an export wants.
    ///
    /// This is the number that stops a deck's memory being a consequence of how
    /// many figures it has. The radiometric deck holds 3.2 GB with no budget.
    pub fn set_texture_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// How many bytes of decoded figures this deck may hold.
    ///
    /// Reported by the developer overlay beside how many it *is* holding: a
    /// number is only wrong against another number, and this one was over by a
    /// factor of two for a while with nothing on screen to say so.
    pub fn texture_budget(&self) -> usize {
        self.budget
    }

    /// Makes sure a slide's figures are on their way, ahead of the queue.
    ///
    /// Called when a presenter arrives at a slide, and for the slides either
    /// side of it, so that moving on is never the moment a figure starts
    /// decoding. Asks only for what is neither resident nor already coming.
    pub fn want(&mut self, slide: usize) {
        let Some(scene) = self.slides.get(slide) else { return };
        let cap = self.textures.max_dimension();
        for id in figures_of(scene) {
            let held = self.textures.get(id);
            // A shed figure is resident and drawable but soft: read it again,
            // because the presenter is standing in front of it.
            if held.is_some_and(|texture| !texture.is_shed())
                || self.pending.contains(&id)
                || self.given.contains(&id)
            {
                continue;
            }
            let Some(path) = self.asset_path(id) else { continue };
            self.pending.insert(id);
            self.background.request_first(id, path, cap);
        }
        self.touch(slide);
    }

    /// Marks a slide's figures as just used, for eviction order.
    fn touch(&mut self, slide: usize) {
        let Some(scene) = self.slides.get(slide) else { return };
        self.clock += 1;
        let now = self.clock;
        for id in figures_of(scene) {
            self.used.insert(id, now);
        }
    }

    /// Drops figures until the budget is met, keeping what `slides` need.
    ///
    /// Returns how many were dropped. Whole figures rather than parts of them:
    /// a texture is the unit the loader can restore, and dropping half of one
    /// would leave a figure that could only be repaired by decoding it all
    /// again anyway.
    pub fn evict(&mut self, slides: &[usize]) -> usize {
        if self.budget == usize::MAX || self.textures.memory_usage() <= self.budget {
            return 0;
        }
        let mut keep = std::collections::HashSet::new();
        for slide in slides {
            if let Some(scene) = self.slides.get(*slide) {
                keep.extend(figures_of(scene));
            }
        }
        // Oldest first, and never anything a nearby slide needs or that is
        // still on its way.
        let mut candidates: Vec<(u64, stage_core::ResourceId)> = self
            .textures
            .iter_ids()
            .filter(|id| !keep.contains(id) && !self.pending.contains(id))
            .filter(|id| !self.given.contains(id))
            .map(|id| (self.used.get(&id).copied().unwrap_or(0), id))
            .collect();
        candidates.sort_unstable();

        let mut dropped = 0;
        for cap in [THUMBNAIL, SMALLEST] {
            for (_, id) in &candidates {
                if self.textures.memory_usage() <= self.budget {
                    return dropped;
                }
                if self.textures.shed(*id, cap) > 0 {
                    dropped += 1;
                }
            }
        }
        // Everything a nearby slide does not need is now a small thumbnail and
        // the budget is *still* not met, which means the slides in front of the
        // presenter exceed it on their own. Nothing here can fix that: dropping
        // a figure outright would give back a megabyte and leave a slide
        // drawing a black rectangle, which is worse than being over a number.
        dropped
    }

    /// How a figure is named in a diagnostic.
    fn describe(&self, id: stage_core::ResourceId) -> String {
        self.resources
            .get(id)
            .map_or_else(|| "an image".to_string(), |e| e.path.display().to_string())
    }

    /// The directory assets resolve against (§28).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every path the deck names, relative to the root.
    ///
    /// What a package has to carry (§57). Figures, videos, and the images
    /// embedded inside SVG figures are all registered; the embedded ones have
    /// no path and so do not appear, which is right -- they already travel
    /// inside the figure that holds them.
    pub fn asset_paths(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self
            .resources
            .iter()
            .filter(|(id, _)| !self.embedded.contains(id))
            .map(|(_, entry)| entry.path.clone())
            .chain(self.figures.iter().map(PathBuf::from))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The font files this deck was built against, with the families that
    /// asked for them.
    pub fn font_files(&self) -> Vec<(String, PathBuf)> {
        self.faces.iter().map(|face| (face.family.clone(), face.font.path.clone())).collect()
    }

    /// Where a registered image lives on disk, if it is still there.
    ///
    /// Used to read one region of a figure again at higher resolution. Returns
    /// `None` for anything that has no file behind it — an image embedded in an
    /// SVG, a video's texture, a live region a program writes into — all of
    /// which are exactly the cases where there is nothing sharper to fetch.
    pub fn asset_path(&self, id: stage_core::ResourceId) -> Option<PathBuf> {
        let entry = self.resources.get(id)?;
        if entry.kind != ResourceKind::Image {
            return None;
        }
        let full = self.root.join(&entry.path);
        full.is_file().then_some(full)
    }

    /// Whether the deck prints page numbers: whether any slide shows `counter("page")`.
    ///
    /// Then the number on a slide is its page, counted over every state before
    /// it, and not where it is in the deck -- so going to "slide 34" means the
    /// page that says 34, which may be the twenty-seventh slide.
    #[must_use]
    pub fn numbers_pages(&self) -> bool {
        self.counters.iter().any(|slot| slot.name == "page")
    }

    /// The slide and state (both from zero) that a page number, counted from one
    /// as [`Compiled::number_pages`] prints it, falls on; `None` past the end.
    #[must_use]
    pub fn page_at(&self, page: usize) -> Option<(usize, usize)> {
        let mut left = page.checked_sub(1)?;
        for (slide, states) in self.states.iter().enumerate() {
            if left < states.len() {
                return Some((slide, left));
            }
            left -= states.len();
        }
        None
    }

    /// How many pages the deck prints: every state of every slide.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.pages_before(0).1
    }

    /// How many states come before a slide, and how many there are in all.
    fn pages_before(&self, slide: usize) -> (usize, usize) {
        let before = self.states.iter().take(slide).map(Vec::len).sum();
        let total = self.states.iter().map(Vec::len).sum();
        (before, total)
    }

    /// Sets the page numbers on one slide to what the given state should show.
    ///
    /// A page is what a reader turns, and a stepped slide is several of them:
    /// §50 claims a static deck and a live presentation are two representations
    /// of one scene, and a number that stood still while the slide advanced
    /// would make the exported handout disagree with the talk that produced it.
    ///
    /// A deck that wants the other reading -- one number for a slide and all
    /// its reveals -- writes `counter("slide")`, which is left alone.
    pub fn number_pages(&mut self, slide: usize, state: usize) {
        if self.counters.is_empty() {
            return;
        }
        let (before, total) = self.pages_before(slide);
        let page = before + state + 1;
        let slots: Vec<Slot> =
            self.counters.iter().filter(|slot| slot.slide == slide).cloned().collect();
        let page_config = self.page.clone();
        let root = self.root.clone();
        let mut laid_out = false;
        for slot in slots {
            let value = match slot.name.as_str() {
                "page" => page.to_string(),
                "total" => total.to_string(),
                // `slide` and `slides` are what layout already wrote.
                _ => continue,
            };
            let Some(scene) = self.slides.get_mut(slide) else { continue };
            let content = Content::from(value);
            let mut assets = FileAssets::with_cache(
                root.clone(),
                std::mem::take(&mut self.resources),
                std::mem::take(&mut self.sizes),
            );
            let laid = with_faces(&self.faces, |fonts| {
                relay_out(scene, &slot, &content, &page_config, fonts, &mut assets).diagnostics
            });
            self.resources = std::mem::take(&mut assets.resources);
            self.sizes = std::mem::take(&mut assets.sizes);
            let Some(diagnostics) = laid else {
                return;
            };
            laid_out = true;
            // Deduplicated: this runs on every step of every slide, so a page
            // number set in a font with a glyph missing would otherwise add the
            // same sentence to the list for the length of the talk. See
            // `Compiled::keep`.
            self.keep(diagnostics);
        }
        if laid_out {
            self.re_resolve(slide);
        }
    }

    /// How many diagnostics are worth keeping from a talk in progress.
    ///
    /// Generous: a compiled deck's own list is a handful, and this is the room
    /// left for everything a *running* one adds. It is a bound rather than a
    /// budget — the point is that an hour of updates cannot grow the list
    /// without limit, not that the thousandth complaint is the last one worth
    /// reading.
    const KEPT: usize = 1000;

    /// Adds diagnostics from a relayout, without letting the list grow forever.
    ///
    /// [`Compiled::number_pages`] runs on every step and [`Compiled::set_live`]
    /// on every value an external program sends — thousands of times in a talk,
    /// each laying text out again and each able to complain about the same
    /// thing. `extend` on that path is a leak with a diagnostic attached: the
    /// list grows, the overlay that shows it grows with it, and the hundredth
    /// copy of "no glyph for U+2212" says nothing the first did not.
    ///
    /// So a diagnostic whose severity and words are already here is dropped,
    /// and past [`Compiled::KEPT`] one final line says that the rest were not
    /// kept. Severity and message rather than the whole diagnostic, because the
    /// span on these is always `DETACHED` — there is no source location to tell
    /// two apart by.
    fn keep(&mut self, arrived: Diagnostics) {
        for diagnostic in arrived.items() {
            if self.diagnostics.items().iter().any(|kept| {
                kept.severity == diagnostic.severity && kept.message == diagnostic.message
            }) {
                continue;
            }
            if self.diagnostics.len() >= Self::KEPT {
                // Said once, so a reader knows the list is a sample rather than
                // the whole of it. Checked for rather than pushed, because the
                // line is a diagnostic like any other and would otherwise be
                // the thing that grows without bound.
                let note =
                    format!("more than {} diagnostics; further ones were not kept", Self::KEPT);
                if !self.diagnostics.items().iter().any(|kept| kept.message == note) {
                    self.diagnostics.warning(Span::DETACHED, note);
                }
                return;
            }
            self.diagnostics.push(diagnostic.clone());
        }
    }

    /// Turns each slide's steps into states, against the slide as laid out.
    ///
    /// Separate from laying out because it needs the finished scene: a step
    /// names an object, and only the scene knows where that object ended up.
    fn resolve_states(&mut self, slides: &[Slide]) {
        // A deck with no slides at all. Layout lays an empty document out as
        // one empty page, so the counts differ and the guard below would report
        // a page break in a slide body that does not exist — for a deck whose
        // only real problem is having nothing in it, which `driver::present`
        // already says in a sentence a person can act on. One empty state per
        // laid-out page, and nothing to complain about.
        if slides.is_empty() {
            self.states = vec![vec![State::default()]; self.slides.len()];
            self.named = vec![Vec::new(); self.slides.len()];
            return;
        }
        // A slide body holding its own page break would put the steps against
        // the wrong scene, which would be silent and baffling. It is not
        // something the authoring API can produce — `Deck::slide` takes one
        // slide — so this is a guard on a mistake rather than a case to handle.
        if self.slides.len() != slides.len() {
            self.diagnostics.warning(
                Span::DETACHED,
                format!(
                    "the deck describes {} slide(s) but laid out {}; a slide body contains a page break of its own, and its steps have been dropped",
                    slides.len(),
                    self.slides.len()
                ),
            );
            self.states = vec![vec![State::default()]; self.slides.len()];
            self.named = vec![Vec::new(); self.slides.len()];
            return;
        }

        let viewport = Size::new(self.page.width, self.page.height);
        // A `%` in a step is a fraction of the page and an `em` is the deck's
        // default text size: a step is about the slide, not about any container
        // within it.
        let text_size = self.page.text.size.unwrap_or(Abs::pt(60.0));
        let mut diagnostics = Diagnostics::new();
        let resolved: Vec<state::Resolved> = self
            .slides
            .iter()
            .zip(slides)
            .map(|(scene, slide)| {
                state::resolve(slide, scene, viewport, text_size, &mut diagnostics)
            })
            .collect();
        self.states = resolved.iter().map(|r| r.states.clone()).collect();
        self.named = resolved.into_iter().map(|r| r.named).collect();
        self.diagnostics.extend(diagnostics);
    }

    /// Puts a slide's states back in touch with its scene after a relayout.
    ///
    /// A [`stage_core::NodeId`] is a handle into one scene, and laying part of
    /// that scene out again — which is what a live update and a page number
    /// both do — frees every node under the region and gives the replacements
    /// new handles. A state that named something inside such a region then
    /// holds ids for nodes that are gone, and every property it writes is
    /// discarded in silence: a step saying `show("label")` stopped working
    /// after the first update, with nothing anywhere to say why.
    ///
    /// The name is what survives (§17), so this looks each one up again and
    /// rewrites the id wherever the slide's states hold the old one. Only names
    /// a step mentioned, which is the set that can be addressed at all.
    ///
    /// Nothing is done about animation tracks holding the old id: writing
    /// through a stale handle is a no-op, a freed slot is refused by generation
    /// rather than confused with its replacement, and the track lands harmlessly
    /// a fraction of a second later.
    fn re_resolve(&mut self, slide: usize) {
        let Some(names) = self.named.get_mut(slide) else { return };
        let Some(scene) = self.slides.get(slide) else { return };
        let mut rewritten: Vec<(stage_core::NodeId, stage_core::NodeId)> = Vec::new();
        for (name, id) in names.iter_mut() {
            // The overwhelmingly common case, and the reason this is cheap
            // enough to run after every update: nothing was replaced.
            if scene.get(*id).is_some() {
                continue;
            }
            let Some(found) = stage_core::Name::new(name.as_str()).and_then(|n| scene.find(&n))
            else {
                // The tag went with the relayout -- a live template that no
                // longer contains it. The step's own diagnostic was made when
                // the deck was compiled; there is nothing to say here that
                // would not be said on every frame.
                continue;
            };
            rewritten.push((*id, found));
            *id = found;
        }
        if rewritten.is_empty() {
            return;
        }
        self.rebuilt.extend(rewritten.iter().map(|(_, to)| (slide, *to)));
        let Some(states) = self.states.get_mut(slide) else { return };
        for state in states {
            for (id, _) in &mut state.nodes {
                if let Some((_, to)) = rewritten.iter().find(|(from, _)| from == id) {
                    *id = *to;
                }
            }
        }
    }

    /// The step-addressed nodes relayouts have rebuilt since this was last
    /// asked, as a slide and the node that is there now.
    ///
    /// Each is as layout made it, which is not necessarily how the state
    /// showing wants it. See [`crate::Session::update_live`].
    pub fn take_rebuilt(&mut self) -> Vec<(usize, stage_core::NodeId)> {
        std::mem::take(&mut self.rebuilt)
    }

    /// Rebuilds the font chain and hands it to `f`.
    ///
    /// For laying text out again after the deck was compiled: a live update
    /// that changes what a label says changes how wide it is, and only the
    /// shaper knows by how much (§24).
    ///
    /// Returns `None` when there are no usable faces, which is the same
    /// condition that produced no slides.
    pub fn with_fonts<R>(&self, f: impl FnOnce(&Fonts<'_>) -> R) -> Option<R> {
        with_faces(&self.faces, f)
    }

    /// Every live region's name, for the inventory a client is sent on
    /// connection (§23).
    ///
    /// So a client can fail loudly on a name the deck does not have, rather
    /// than sending values into nothing for the length of a talk.
    pub fn live_targets(&self) -> Vec<String> {
        self.live.iter().map(|slot| slot.name.clone()).collect()
    }

    /// Which slide a live region is on, if the deck has one by that name.
    pub fn live_slide(&self, target: &str) -> Option<usize> {
        self.live.iter().find(|slot| slot.name == target).map(|slot| slot.slide)
    }

    /// Puts a new value into a live region.
    ///
    /// Returns whether anything changed, so a caller knows whether to redraw.
    /// A name the deck does not have is a diagnostic rather than a silent
    /// no-op: §17's identity exists so that a renamed region is *reported*.
    ///
    /// §24's distinction is made here. Text and numbers change what the region
    /// measures, so they go back through the shaper — for that subtree only.
    /// Everything else is a property the renderer already reads.
    pub fn set_live(&mut self, target: &str, value: &Value) -> Result<bool, String> {
        let Some(slot) = self.live.iter().find(|slot| slot.name == target).cloned() else {
            return Err(format!(
                "no live region is called \"{target}\"; the deck offers {}",
                if self.live.is_empty() {
                    "none".to_string()
                } else {
                    self.live_targets().join(", ")
                }
            ));
        };
        let Some(scene) = self.slides.get_mut(slot.slide) else {
            return Ok(false);
        };

        match value {
            Value::Text(_) | Value::Scalar(_) | Value::Series(_) => {
                // The placeholder is a template: the value goes *into* it, so
                // the typeface, colour, axes and legend the deck chose survive
                // an update rather than being replaced by defaults.
                let mut content = slot.template.clone();
                let put = match value {
                    Value::Text(text) => stage_doc::put_text(&mut content, text),
                    Value::Scalar(number) => {
                        stage_doc::put_text(&mut content, &slot.format.apply(*number))
                    }
                    Value::Series(points) => stage_doc::put_series(&mut content, points),
                    Value::Image { .. } => unreachable!("matched below"),
                };
                if !put {
                    return Err(format!(
                        "\"{target}\" has nowhere to put a {}: its placeholder holds no {}",
                        value.kind(),
                        if matches!(value, Value::Series(_)) { "plot" } else { "text" }
                    ));
                }

                let page = self.page.clone();
                let root = self.root.clone();
                let known = self.resources.len() as u32;
                let mut assets = FileAssets::with_cache(
                    root.clone(),
                    std::mem::take(&mut self.resources),
                    std::mem::take(&mut self.sizes),
                );
                let relaid = with_faces(&self.faces, |fonts| {
                    relay_out(scene, &slot, &content, &page, fonts, &mut assets)
                });
                self.resources = std::mem::take(&mut assets.resources);
                self.sizes = std::mem::take(&mut assets.sizes);
                let Some(relaid) = relaid else {
                    return Err("no font is loaded, so nothing can be set".into());
                };
                // A figure the region names that nothing else did is new to the
                // registry, and to the textures: read it now. Only those: the
                // deck's own deferred figures are read where they always are.
                let missing: Vec<_> = self
                    .textures
                    .missing(&self.resources, &root)
                    .into_iter()
                    .filter(|(id, _)| id.get() > known)
                    .collect();
                if !missing.is_empty() {
                    let loader = stage_render::Loader::new(0);
                    for (id, path) in missing {
                        loader.request(id, path, self.textures.max_dimension());
                    }
                    for loaded in loader.wait() {
                        let _ = self.textures.absorb(loaded);
                    }
                }
                // A plot under the region is a new node now, so the record of
                // how to draw it again has to follow it. In the old ones' place
                // in the list, because a plot with no name is known by where it
                // comes on its slide and that must not change under a presenter
                // who has zoomed into it.
                let gone =
                    |plot: &PlotSlot| plot.slide == slot.slide && scene.get(plot.node).is_none();
                let at = self.plots.iter().position(gone).unwrap_or(self.plots.len());
                self.plots.retain(|plot| !gone(plot));
                let at = at.min(self.plots.len());
                let arrived: Vec<PlotSlot> = relaid
                    .plots
                    .into_iter()
                    .map(|plot| PlotSlot { slide: slot.slide, ..plot })
                    .collect();
                // Whatever was waiting to be told about the nodes just replaced
                // has nothing left to be told about, so the list holds one
                // entry per plot however many updates go by unasked -- a deck
                // compiled to be exported has nobody taking these.
                self.relaid_plots
                    .retain(|(slide, node)| *slide != slot.slide || scene.get(*node).is_some());
                self.relaid_plots.extend(arrived.iter().map(|plot| (plot.slide, plot.node)));
                self.plots.splice(at..at, arrived);
                // A plot that boxes another came back from its model without
                // the box, which layout draws only when a whole slide is laid
                // out; and a close-up that came back moved its box home.
                self.relocate(slot.slide, None);
                // Bounded, not accumulated: a solver sending a value ten times
                // a second for an hour is thirty-six thousand chances to say
                // the same thing. See `Compiled::keep`.
                self.keep(relaid.diagnostics);
                // The relayout replaced every node under the region, so any
                // step that names something inside it is now holding a handle
                // to a node that is gone. See `Compiled::re_resolve`.
                self.re_resolve(slot.slide);
                Ok(true)
            }
            Value::Image { width, height, rgba } => {
                // §24's cheap path taken to its limit: the pixels of a texture
                // are replaced and *nothing* is laid out, because the node
                // already knows how big it is drawn.
                let Some(id) = image_under(scene, slot.node) else {
                    return Err(format!(
                        "\"{target}\" holds no figure, so an image cannot be put in it"
                    ));
                };
                match self.textures.insert_rgba8(id, *width, *height, rgba) {
                    Ok(()) => {
                        // Newer than anything still being made for it.
                        self.pictures.forget(id);
                        self.given.insert(id);
                        Ok(true)
                    }
                    Err(e) => Err(format!("\"{target}\": {e}")),
                }
            }
        }
    }

    /// [`Compiled::set_live`] for a presentation, which cannot wait for a large
    /// picture to be made ready to draw.
    ///
    /// One is made on another thread and is shown by the [`Compiled::pump`]
    /// that finds it finished; `Ok(false)`, because nothing has changed yet.
    /// Everything else happens here and now, as it does there.
    pub fn send_live(&mut self, target: &str, value: Value) -> Result<bool, String> {
        let figure = match &value {
            Value::Image { width, height, rgba }
                if crate::pictures::is_large(*width, *height, rgba) =>
            {
                self.live
                    .iter()
                    .find(|slot| slot.name == target)
                    .and_then(|slot| image_under(self.slides.get(slot.slide)?, slot.node))
            }
            _ => None,
        };
        match (figure, value) {
            (Some(id), Value::Image { width, height, rgba }) => {
                self.given.insert(id);
                match self.pictures.make(id, (width, height), rgba, self.textures.max_dimension()) {
                    Ok(()) => Ok(false),
                    Err(rgba) => self.set_live(target, &Value::Image { width, height, rgba }),
                }
            }
            (_, value) => self.set_live(target, &value),
        }
    }

    /// Figures whose size makes them slow to get ready, and the size that would
    /// not: on one slide, or in the whole deck. In a stable order.
    ///
    /// Only of figures already decoded, and only of files an author can export
    /// again: not a picture inside an SVG, nor one a program sent, which is
    /// told so when it sends it.
    pub fn slow_figures(&self, slide: Option<usize>) -> Vec<String> {
        let mut ids: Vec<_> = match slide {
            Some(slide) => self.slides.get(slide).map(figures_of).into_iter().flatten().collect(),
            None => self.textures.iter_ids().collect(),
        };
        ids.sort_unstable();
        ids.into_iter()
            .filter(|id| !self.embedded.contains(id) && !self.given.contains(id))
            .filter_map(|id| {
                let size = self.textures.get(id)?.source_size();
                Some(format!("{} {}", self.describe(id), self.size_advice(size)?))
            })
            .collect()
    }

    /// What to say about a picture of this size, if it is a slow one.
    pub(crate) fn size_advice(&self, (width, height): (u32, u32)) -> Option<String> {
        let (w, h) =
            stage_render::texture::quicker_size(width, height, self.textures.max_dimension())?;
        Some(format!(
            "is {width} x {height}, which is slow to get ready to draw; {w} x {h} would take \
             less than half the time"
        ))
    }

    /// Whether a figure shows what a program sent rather than its file.
    pub fn is_given(&self, id: stage_core::ResourceId) -> bool {
        self.given.contains(&id)
    }

    /// The plots on a slide, in the order the deck wrote them.
    ///
    /// Each with the node it is drawn under and the model it was drawn from. A
    /// plot that has nothing to draw yet is still here: it is one, and its
    /// place among the slide's plots is how it is known when it has no name.
    pub fn plots_on(&self, slide: usize) -> impl Iterator<Item = &PlotSlot> {
        self.plots.iter().filter(move |plot| plot.slide == slide)
    }

    /// The plots relayouts have drawn afresh since this was last asked, as a
    /// slide and the node that is there now.
    ///
    /// A live update draws the region it owns from the deck's model, so a plot
    /// in one comes back showing the whole of itself. Whoever is holding a
    /// view of it puts that view back; see `Session::settle_plots`.
    pub fn take_relaid_plots(&mut self) -> Vec<(usize, stage_core::NodeId)> {
        std::mem::take(&mut self.relaid_plots)
    }

    /// Draws a plot again over another part of its data (§25).
    ///
    /// What zooming a plot is: the same model lowered over the ranges `view`
    /// gives, in the place the plot already occupies. Nothing around it moves
    /// and nothing else is laid out, which is the bargain a live value makes
    /// (§24) — and it is as cheap for the same reason.
    ///
    /// Returns whether there was such a plot to draw.
    pub fn replot(
        &mut self,
        slide: usize,
        node: stage_core::NodeId,
        view: &stage_doc::plot::View,
    ) -> bool {
        let Some(slot) = self.plots.iter().find(|p| p.slide == slide && p.node == node).cloned()
        else {
            return false;
        };
        let Some(scene) = self.slides.get_mut(slide) else { return false };
        if scene.get(node).is_none() {
            return false;
        }
        let page = self.page.clone();
        let mut assets = FileAssets::with_cache(
            self.root.clone(),
            std::mem::take(&mut self.resources),
            std::mem::take(&mut self.sizes),
        );
        let drawn = with_faces(&self.faces, |fonts| {
            replot(scene, &slot, view, &page, fonts, &mut assets);
        })
        .is_some();
        self.resources = std::mem::take(&mut assets.resources);
        self.sizes = std::mem::take(&mut assets.sizes);
        if drawn && let Some(name) = &slot.plot.name {
            self.relocate(slide, Some(name));
        }
        drawn
    }

    /// Boxes again, on each plot of a slide that locates another
    /// (`Plot::locates`), what that plot is showing now -- on those that locate
    /// `only`, when it is given.
    ///
    /// Here rather than in the session, because every way a plot comes to show
    /// other ranges passes through [`Self::replot`]: a wheel, a drag, the ease
    /// after either, Escape, a step, a `resume:` line, a live update put back.
    /// So the box follows all of them without any of them knowing it exists.
    /// Read from what the located plot drew, as layout reads it, so the two
    /// cannot disagree about where the box goes.
    ///
    /// A plot that locates is always drawn whole. It is never looked into
    /// itself -- every gesture over it is about the box -- and drawing it at a
    /// view somebody gave it once would have the survey jump under the box.
    fn relocate(&mut self, slide: usize, only: Option<&str>) {
        let Some(scene) = self.slides.get(slide) else { return };
        let boxes: Vec<(usize, [f64; 4])> = self
            .plots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.slide == slide)
            .filter_map(|(index, slot)| {
                let name = slot.plot.locates.as_deref()?;
                if only.is_some_and(|only| only != name) {
                    return None;
                }
                let target = self.plots.iter().find(|other| {
                    other.slide == slide && other.plot.name.as_deref() == Some(name)
                })?;
                let drawn = scene.get(target.node)?.plot.as_deref().filter(|d| d.is_drawn())?;
                let shown = [drawn.x.0, drawn.x.1, drawn.y.0, drawn.y.1];
                (slot.plot.located != Some(shown)).then_some((index, shown))
            })
            .collect();
        for (index, shown) in boxes {
            let Some(slot) = self.plots.get_mut(index) else { continue };
            slot.plot.located = Some(shown);
            let slot = slot.clone();
            let Some(scene) = self.slides.get_mut(slide) else { return };
            let page = self.page.clone();
            let mut assets = FileAssets::with_cache(
                self.root.clone(),
                std::mem::take(&mut self.resources),
                std::mem::take(&mut self.sizes),
            );
            with_faces(&self.faces, |fonts| {
                replot(scene, &slot, &stage_doc::plot::View::WHOLE, &page, fonts, &mut assets);
            });
            self.resources = std::mem::take(&mut assets.resources);
            self.sizes = std::mem::take(&mut assets.sizes);
        }
    }

    /// The states of one slide. Never empty for a slide that exists.
    pub fn states(&self, index: usize) -> &[State] {
        self.states.get(index).map_or(&[], Vec::as_slice)
    }

    /// How many slides the deck has.
    pub fn len(&self) -> usize {
        self.slides.len()
    }

    /// Whether the deck has no slides.
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty()
    }

    /// A slide by index.
    pub fn slide(&self, index: usize) -> Option<&Scene> {
        self.slides.get(index)
    }

    /// A slide by index, to change.
    ///
    /// The runtime already mutates these to apply a state's visibility and
    /// opacity; this is the same door, named. What goes through it must be
    /// undoable, because the compiled deck is the only copy there is.
    pub fn slide_mut(&mut self, index: usize) -> Option<&mut Scene> {
        self.slides.get_mut(index)
    }

    /// The fonts that were substituted or missing.
    pub fn font_problems(&self) -> impl Iterator<Item = &FontReport> {
        self.fonts.iter().filter(|report| !report.exact)
    }
}

/// Rebuilds a font chain from font files and hands it to `f`.
///
/// A free function rather than a method, because the update path needs it while
/// the scene it writes into is already mutably borrowed from the same struct.
fn with_faces<R>(faces: &[Face], f: impl FnOnce(&Fonts<'_>) -> R) -> Option<R> {
    let mut parsed: Vec<(Role, Cut, &str, Font<'_>)> = Vec::new();
    for face in faces {
        if let Ok(font) = face.font.parse() {
            parsed.push((face.role, face.cut, &face.family, font));
        }
    }
    if parsed.is_empty() {
        return None;
    }

    let mut chain = FontChain::new();
    for (role, cut, family, font) in &parsed {
        chain.push_named(font.clone(), *role, *cut, *family);
    }
    let math_font = parsed.iter().find(|(role, ..)| *role == Role::Math).map(|(.., f)| f);
    let math_table = math_font.and_then(|font| MathTable::parse(font.directory()));
    let math = match (math_font, math_table.as_ref()) {
        (Some(font), Some(table)) => Some(MathFont { font, table }),
        _ => None,
    };
    Some(f(&Fonts { chain: &chain, math: math.as_ref() }))
}

/// The first image node in a subtree, which is what a live image replaces.
fn image_under(scene: &Scene, root: stage_core::NodeId) -> Option<stage_core::ResourceId> {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = scene.get(id)?;
        if let stage_scene::NodeKind::Image(image) = &node.kind {
            return Some(image.resource);
        }
        stack.extend(node.children.iter().copied());
    }
    None
}

/// Resolves image paths relative to the document.
///
/// §28: never assume the presentation runs from the directory it was written
/// in. Paths in the source are relative to the *source file*, so a deck that is
/// copied elsewhere still finds its figures.
///
/// §31 wants one resource registry, so this registers into the one the deck
/// keeps rather than starting a second.
struct FileAssets {
    root: PathBuf,
    resources: Resources,
    /// Intrinsic sizes, remembered so a figure used on several slides is
    /// measured once.
    sizes: std::collections::BTreeMap<String, (Size, Option<f64>)>,
    /// Video frame sizes, remembered so a clip used twice is opened once.
    videos: std::collections::BTreeMap<String, Size>,
    /// Parsed vector figures, shared between the slides that use them.
    ///
    /// The radiometric title slide draws the same figure seven times; parsing
    /// it once and sharing it is the difference between one 35 KB decode and
    /// seven.
    figures: std::collections::BTreeMap<String, Option<Rc<stage_svg::Document>>>,
    /// Images embedded inside figures, and their decoded bytes.
    embedded: Vec<(stage_core::ResourceId, Vec<u8>)>,
    /// What reading a figure had to skip, and which figure it was.
    ///
    /// `stage_svg::parse` draws as much of a figure as it understands and
    /// reports the rest, because most of a figure is worth drawing. That report
    /// used to be dropped on the floor here -- `parse(..).ok().map(|p|
    /// p.document)` kept the document and discarded the diagnostics -- so an
    /// unsupported element left a hole in a figure with nothing said (§34).
    problems: Vec<String>,
    /// Why a file was not taken as a vector figure, when there is something
    /// worth saying about it. See [`FileAssets::vector`].
    ///
    /// Kept rather than reported on the spot, because *every* figure is offered
    /// here before it is offered to the image reader: a PNG is "not an SVG" and
    /// saying so about each one would bury the case that matters. It is said
    /// only if the image reader then refuses it too.
    refused: std::collections::BTreeMap<String, String>,
    /// Figures that are neither a picture this can decode nor a vector figure.
    ///
    /// Layout says `cannot load` for these, which is true and does not say why.
    /// This is the why.
    unreadable: Vec<String>,
    /// Videos that are there and cannot be shown, and why: the same silence
    /// as `unreadable`, for the other kind of thing a slide can name.
    unplayable: Vec<String>,
}

impl FileAssets {
    /// One that registers into the deck's own registry, for a region laid out
    /// again after the deck was compiled: its figures must come back as the
    /// handles the deck already holds. A registry of its own numbers from one
    /// again, and a plot's pictures came back as the deck's *first* pictures --
    /// a talk's maps turned into its title slide's background the first time a
    /// live series moved a line over them.
    fn with_resources(root: PathBuf, resources: Resources) -> Self {
        Self { resources, ..Self::new(root) }
    }

    /// The deck's registry and the sizes it already knows, for a region laid
    /// out again: no figure the deck has measured is read from disk again.
    fn with_cache(
        root: PathBuf,
        resources: Resources,
        sizes: std::collections::BTreeMap<String, (Size, Option<f64>)>,
    ) -> Self {
        Self { sizes, ..Self::with_resources(root, resources) }
    }

    fn new(root: PathBuf) -> Self {
        Self {
            root,
            resources: Resources::new(),
            sizes: std::collections::BTreeMap::new(),
            videos: std::collections::BTreeMap::new(),
            figures: std::collections::BTreeMap::new(),
            embedded: Vec::new(),
            problems: Vec::new(),
            refused: std::collections::BTreeMap::new(),
            unreadable: Vec::new(),
            unplayable: Vec::new(),
        }
    }

    /// Whether a file that has been read is a vector figure.
    ///
    /// Sniffed from the bytes rather than from the extension: an extension is a
    /// claim, and a deck's own paths disagree with their filenames about
    /// capitalisation already.
    ///
    /// Two things that are *not* an absence of SVG-ness were being read as one,
    /// silently:
    ///
    /// - A **byte-order mark**. It is invisible to a person and a character to
    ///   `trim_start`, which leaves it exactly where it is -- so `<svg` was not
    ///   the start of the string and a perfectly good figure was refused here,
    ///   before `stage_svg`'s reader, which handles one, ever saw the text.
    ///   Several editors and exporters write one.
    /// - **UTF-16.** `String::from_utf8` refuses it, so the file became "not a
    ///   figure" with nothing said. It cannot be parsed -- the reader takes a
    ///   `&str` -- but a sentence naming the encoding is something an author can
    ///   act on in ten seconds, and "cannot load" is not.
    fn vector(&mut self, path: &str, bytes: &[u8]) -> Option<Rc<stage_svg::Document>> {
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                // Only when it is recognisably text in the wrong encoding. Any
                // other invalid UTF-8 is a PNG or a JPEG on its way to the image
                // reader, which is the ordinary case and not a fault.
                if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
                    self.refused.insert(
                        path.to_string(),
                        "it begins with a UTF-16 byte-order mark; save it as UTF-8".to_string(),
                    );
                }
                return None;
            }
        };
        // The mark, then whitespace, then the mark again: a file may have either
        // order, and neither is worth refusing a figure over.
        let trimmed = text.trim_start().trim_start_matches(BOM).trim_start();
        if !(trimmed.starts_with("<svg")
            || trimmed.starts_with("<?xml")
            || trimmed.starts_with("<!DOCTYPE svg"))
        {
            if trimmed.starts_with('<') {
                self.refused
                    .insert(path.to_string(), "it is XML, but its root is not `<svg>`".to_string());
            }
            return None;
        }
        let parsed = stage_svg::parse(trimmed).ok()?;
        for note in &parsed.diagnostics {
            self.problems.push(format!("`{path}`: {}", note.message));
        }
        Some(Rc::new(parsed.document))
    }

    /// Reads a file, tolerating a filename whose case does not match.
    ///
    /// The reference decks write `Figures/PieChart1.svg` for a file named
    /// `PieChart1.SVG`. That works on Windows and fails on any case-sensitive
    /// filesystem, so a deck that renders on the author's laptop would not
    /// render on a colleague's (§28).
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let direct = self.root.join(path);
        if let Ok(bytes) = std::fs::read(&direct) {
            return Some(bytes);
        }
        let full = self.root.join(path);
        let directory = full.parent()?;
        let wanted = full.file_name()?.to_str()?.to_ascii_lowercase();
        let found =
            std::fs::read_dir(directory).ok()?.filter_map(Result::ok).map(|e| e.path()).find(
                |candidate| {
                    candidate
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_lowercase() == wanted)
                },
            )?;
        std::fs::read(found).ok()
    }
}

impl stage_layout::Assets for FileAssets {
    fn image(&mut self, path: &str) -> Option<ResolvedImage> {
        if let Some(&(pixels, dpi)) = self.sizes.get(path) {
            let id = self.resources.register(path, ResourceKind::Image, Span::DETACHED);
            return Some(ResolvedImage { resource: id, pixels, dpi });
        }
        // Only the file knows its intrinsic size, and the aspect ratio depends
        // on it -- but the *header* knows it, and layout has no use for the
        // pixels. This used to call `decode`, which meant every figure in the
        // deck was decoded twice: once here to learn two integers and once
        // again in the texture cache to draw with. On the radiometric deck
        // that was eighteen seconds spent inflating 510 megapixels and
        // throwing them away. `probe` reads the header: 2.4 microseconds for
        // the file that took 2.2 seconds to decode.
        //
        // Registered only once the header has been read. Registering first and
        // failing afterwards left a resource pointing at a file that is not
        // there, so the texture loader reported the same missing figure a
        // second time in different words -- and the packager counted it as an
        // asset it could not find. Layout's own diagnostic is the one worth
        // having: it says which slide asked for it.
        let bytes = self.read(path)?;
        let info = match stage_image::probe(&bytes) {
            Ok(info) => info,
            Err(e) => {
                // Read, and neither a picture this can decode nor a vector
                // figure. Layout says `cannot load`, which is true and does not
                // say why; if the vector sniff had something to say about this
                // file, this is where it is finally worth saying.
                let why = self.refused.get(path).cloned();
                self.unreadable.push(match why {
                    Some(why) => format!("`{path}` was not drawn: {why}"),
                    None => format!("`{path}` was not drawn: {e}"),
                });
                return None;
            }
        };
        let pixels = Size::new(Abs::pt(f64::from(info.width)), Abs::pt(f64::from(info.height)));
        self.sizes.insert(path.to_string(), (pixels, info.dpi));
        let id = self.resources.register(path, ResourceKind::Image, Span::DETACHED);
        Some(ResolvedImage { resource: id, pixels, dpi: info.dpi })
    }

    fn video(&mut self, path: &str) -> Option<ResolvedImage> {
        // Opened here rather than by the runtime, because the *size* is needed
        // now: a video is placed by its aspect ratio like any figure, and only
        // the first frame knows what that is.
        // Registered as a video rather than an image, so the texture cache
        // does not try to read the directory as a file: a video's texture is
        // filled by a decoder, frame by frame, and there is nothing to load.
        let id = self.resources.register(path, ResourceKind::Video, Span::DETACHED);
        if let Some(&pixels) = self.videos.get(path) {
            return Some(ResolvedImage { resource: id, pixels, dpi: None });
        }
        // A directory of frames or a compressed file: `Session::open_videos`
        // makes the same distinction when it opens the thing to play it.
        let on_disk = self.root.join(path);
        let size = if on_disk.is_file() {
            crate::movie::size(&on_disk)
        } else {
            stage_video::Frames::open(&on_disk, 1.0)
                .map(|opened| stage_video::Decoder::size(&opened))
        };
        let (width, height) = match size {
            Ok(size) => size,
            Err(why) => {
                // Not there at all is layout's to say, because it knows which
                // slide asked. There and unusable was a silence: a file that
                // is not a video, a codec this machine has no decoder for and
                // a directory with nothing in it all reached the author as
                // `cannot load`, which is true and says nothing to act on.
                let refused = format!("`{path}` was not shown: {why}");
                if on_disk.exists() && !self.unplayable.contains(&refused) {
                    self.unplayable.push(refused);
                }
                return None;
            }
        };
        let pixels = Size::new(Abs::pt(f64::from(width)), Abs::pt(f64::from(height)));
        self.videos.insert(path.to_string(), pixels);
        // A frame has pixels and no opinion about inches.
        Some(ResolvedImage { resource: id, pixels, dpi: None })
    }

    fn figure(&mut self, path: &str) -> Option<Rc<stage_svg::Document>> {
        if let Some(cached) = self.figures.get(path) {
            return cached.clone();
        }
        let parsed = match self.read(path) {
            // Missing: layout's own diagnostic is the one worth having, because
            // it says which slide asked for it.
            None => None,
            Some(bytes) => self.vector(path, &bytes),
        };
        self.figures.insert(path.to_string(), parsed.clone());
        parsed
    }

    fn embedded(&mut self, key: &str, data: &[u8]) -> Option<stage_core::ResourceId> {
        // Registered under the figure-relative key so the same figure drawn on
        // several slides shares one texture.
        if let Some(existing) = self.resources.find(key, ResourceKind::Image) {
            return Some(existing);
        }
        let id = self.resources.register(key, ResourceKind::Image, Span::DETACHED);
        self.embedded.push((id, data.to_vec()));
        Some(id)
    }
}
