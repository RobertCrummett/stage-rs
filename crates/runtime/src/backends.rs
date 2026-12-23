//! The two [`Renderer`](crate::renderer::Renderer) implementations.
//!
//! Both are thin. That is the evidence the seam is in the right place: neither
//! adapter has to *do* anything, because both backends already had exactly
//! these operations for their own reasons.
//!
//! Design: `docs/architecture/render-d3d11.md`, `docs/architecture/rendering.md`

use crate::renderer::{Drawn, Renderer};
use stage_core::{Color, Transform};
use stage_platform::{Result, Surface};
use stage_render::GlyphAtlas;
use stage_render::scene_render::{self, Frame};
use stage_scene::Scene;

/// The software rasterizer, presenting through a window's pixel buffer.
///
/// Stays the correctness reference whatever the GPU does (§64), and is what a
/// machine with no usable GPU falls back to.
pub struct SoftwareRenderer {
    /// The frame itself, held as bands rather than as one canvas.
    ///
    /// A band is not scratch here: it *is* its rows of the frame. Keeping the
    /// frame in a canvas and the bands beside it meant three passes over
    /// thirty-three megabytes a frame — each band copied back, then the whole
    /// thing read again to hand it to the window. This way there is one, and an
    /// overlay drawn over a slide needs no seeding at all.
    bands: stage_render::Bands,
    surface: Surface,
    glyphs: GlyphAtlas,
    /// Whether anything has been drawn since [`Renderer::begin`].
    ///
    /// The first draw of a frame fills its bands with the page colour instead
    /// of copying it out of the canvas, which is why `begin` does not clear:
    /// the clear and the fill are the same write, and doing both is two passes
    /// over thirty-three megabytes to achieve what one does.
    painted: bool,
    background: Color,
    threads: usize,
    width: u32,
    height: u32,
    /// Why this renderer is drawing, when it was not the one asked for.
    ///
    /// `None` normally. `Some` when the GPU was the default and this renderer
    /// took over anyway — a device lost mid-talk, or one that could not be made
    /// at startup. The text is what [`Renderer::device`] then reports, so the
    /// `D` overlay says so for the rest of the session rather than only for the
    /// three seconds an announcement stays up, or only in a terminal that is
    /// behind the presentation.
    standing_in_for: Option<String>,
}

impl SoftwareRenderer {
    /// A renderer drawing into a window's client area.
    pub fn new(window: &stage_platform::Window, width: u32, height: u32, threads: usize) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let mut bands = stage_render::Bands::new();
        bands.fit_frame(width, height, threads, stage_render::raster::DEFAULT_TOLERANCE);
        Self {
            bands,
            surface: Surface::new(window.raw_handle(), width, height),
            glyphs: GlyphAtlas::new(),
            painted: false,
            background: Color::BLACK,
            threads,
            width,
            height,
            standing_in_for: None,
        }
    }

    /// Marks this renderer as the one that took over from a lost GPU device.
    ///
    /// `note` is [`device_lost_note`]'s sentence, and is what
    /// [`Renderer::device`] reports from now on.
    #[must_use]
    pub fn standing_in_for(mut self, note: String) -> Self {
        self.standing_in_for = Some(note);
        self
    }

    /// One pixel of the frame, for a caller that wants pixels not the screen.
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        self.bands.pixel(x, y)
    }

    /// The whole frame, assembled.
    ///
    /// Allocates and copies, which is what the band arrangement exists to
    /// avoid — so this is for tests and comparisons, never for a frame.
    pub fn to_pixels(&self) -> Vec<Color> {
        self.bands.to_pixels()
    }
}

impl Renderer for SoftwareRenderer {
    fn name(&self) -> &'static str {
        "software"
    }

    fn device(&self) -> Option<String> {
        // Nothing to choose between, normally. A renderer that is standing in
        // for a lost GPU says so here, because this is the line the `D`
        // overlay keeps up for the whole session.
        self.standing_in_for.clone()
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        if (self.width, self.height) != (width, height) {
            self.bands.fit_frame(
                width,
                height,
                self.threads,
                stage_render::raster::DEFAULT_TOLERANCE,
            );
            self.bands.clear(self.background);
            self.surface.resize(width, height);
            self.width = width;
            self.height = height;
        }
        Ok(())
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn begin(&mut self, background: Color) {
        // Deliberately does *not* clear. The first `draw` fills its bands with
        // this colour, and the copy back covers every row -- so clearing here
        // would be writing the canvas twice. `present` clears for the case
        // where a frame draws nothing at all.
        self.background = background;
        self.painted = false;
    }

    fn draw(&mut self, scene: &Scene, camera: Transform, frame: &Frame<'_>) -> Result<Drawn> {
        // Glyphs are sighted before the frame is banded, which is what lets the
        // bands share the cache without a lock. See `stage_render::glyph_atlas`.
        //
        // Only the ones that land on the canvas. A camera zoomed into a corner
        // puts most of a slide outside it, and a glyph outside it is one the
        // draw pass will never ask about -- so sighting it means building a mask
        // for a letter nobody can see, at whatever size the zoom has made it.
        // The per-mask budget bounds the *allocation*; this is what stops the
        // work (`scene_render::prepare_within`).
        scene_render::prepare_within(
            scene,
            camera,
            stage_render::raster::DEFAULT_TOLERANCE,
            Some(stage_core::Rect::from_corners(
                stage_core::Point::ZERO,
                stage_core::Point::new(
                    stage_core::Abs::pt(f64::from(self.width)),
                    stage_core::Abs::pt(f64::from(self.height)),
                ),
            )),
            &mut self.glyphs,
        );
        let frame = frame.with_glyphs(&self.glyphs);

        // Record, then execute — the same two steps the GPU adapter takes, and
        // for the same reason. Driving both through `render_across_with` would
        // have been shorter and would have made `Drawn::stats` mean different
        // things per backend: the banded path sums its execution counts across
        // bands, so a two-shape slide reported twenty. The seam is only worth
        // having if a number crossing it means one thing.
        let mut list = stage_render::RenderList::new();
        let mut stats = scene_render::record(scene, camera, &frame, &mut list);
        // Through the pool, which holds the band buffers between frames.
        // Allocating and zeroing sixteen of them every frame was a third of a
        // banded draw: 22.5 ms became 14.5 on the radiometric deck.
        // The first draw of a frame fills its bands with the page colour; every
        // later one draws over what is already there, and needs no seeding at
        // all because the bands hold the frame.
        let seed = (!self.painted).then_some(self.background);
        self.painted = true;
        let executed = self.bands.draw(&list, &frame, seed);
        stats.add(&executed);
        // Nothing is ever declined: this backend draws everything, which is
        // what makes it the reference.
        Ok(Drawn { stats, declined: 0 })
    }

    fn keep(&mut self) -> Result<()> {
        if !self.painted {
            // Nothing drawn yet: what is kept is the page colour `begin` left
            // to the first draw.
            self.bands.clear(self.background);
            self.painted = true;
        }
        self.bands.keep();
        Ok(())
    }

    fn resume(&mut self) -> Result<bool> {
        // The bands drop what they kept when they are reshaped, so a resize
        // answers `false` here without being told.
        let resumed = self.bands.resume();
        // Drawn over from here, like a frame whose first draw has seeded it.
        self.painted |= resumed;
        Ok(resumed)
    }

    fn present(&mut self) -> Result<()> {
        if !self.painted {
            // A frame with nothing on it. `begin` left the clearing to the
            // first draw, and there was none.
            self.bands.clear(self.background);
            self.painted = true;
        }
        self.surface.resize(self.width, self.height);
        // Straight from the bands into the window's own buffer, in its own
        // channel order, across the cores. No copy stands between them.
        self.bands.write_bgra8_into(self.surface.pixels_mut());
        self.surface.present()
    }
}

/// Why a run is drawing in software, when Direct3D is the default (§30).
///
/// The whole point of the default moving to the GPU: a talk that ends up on the
/// other renderer must **say so on the way up**, and say why. Silence about
/// which renderer is drawing is the failure ADR-0016 was written about, and it
/// arrives by exactly this door — a machine with no adapter, a card named on
/// the command line that nothing matches, or a device that would not be made
/// look identical from the audience, which is to say invisible.
///
/// A value rather than a `println!` at the point of decision, so the sentence
/// and the stream it belongs on can both be tested without a GPU to fail.
#[derive(Clone, PartialEq, Debug)]
pub enum InSoftware {
    /// `--software` was on the command line: a choice, and not a failure.
    Asked,
    /// This build has no GPU backend on this system -- a Mac -- so software is
    /// not a fallback but the renderer, and is said as plainly as a choice.
    Only,
    /// Direct3D could not be had, with the reason it gave.
    ///
    /// The reason is [`stage_render_d3d11::DeviceError`]'s own sentence, which
    /// already separates the three cases worth separating: no adapter on this
    /// machine, `no adapter matches "9070". This machine has: ...`, and a
    /// device creation that failed with an `HRESULT`. Kept as text because
    /// nothing downstream branches on it — it is read by a person.
    Instead(String),
}

impl InSoftware {
    /// The one line to print, in the voice of `presenting on <card>`.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Self::Asked => "presenting in software (--software)".to_string(),
            Self::Only => "presenting in software, the renderer this build has here".to_string(),
            Self::Instead(why) => format!("presenting in software: {why}"),
        }
    }

    /// Whether this is a failure, and so belongs on the error stream.
    ///
    /// `--software` being honoured is a choice and reads as one. Falling back
    /// is not, and a presenter who asked for nothing and got the slow renderer
    /// needs it where the other things that went wrong are.
    #[must_use]
    pub fn is_failure(&self) -> bool {
        matches!(self, Self::Instead(_))
    }
}

/// The machine's graphics adapters, in DXGI's order.
#[cfg(windows)]
///
/// Re-exported through the runtime because `stage` speaks to the runtime and
/// not to a backend crate -- the same reason `Renderer` lives here (ADR-0011).
/// A backend crate must not become something the front end depends on directly.
///
/// # Errors
///
/// When the graphics stack cannot be reached at all.
pub fn adapters() -> stage_render_d3d11::Result<Vec<stage_render_d3d11::Adapter>> {
    stage_render_d3d11::adapters()
}

/// Which of them a presentation would run on, if any, for a window on the
/// primary display -- which is where one opens when nothing says otherwise.
///
/// The card that drives the display the window is on comes first, so a
/// window opened somewhere else may be planned differently; the overlay says
/// which card a running talk is actually on, and whether it drives that
/// display. `None` when the machine has nothing but software adapters, in
/// which case the run falls back to the software renderer -- which is the
/// better of the two, since it at least knows what it is drawing -- and says
/// so ([`InSoftware`]).
#[cfg(windows)]
#[must_use]
pub fn preferred_adapter(found: &[stage_render_d3d11::Adapter]) -> Option<usize> {
    stage_render_d3d11::adapter::preference_for(found, stage_platform::primary_display())
        .first()
        .copied()
}

/// The D3D11 backend, presenting through a swapchain.
#[cfg(windows)]
///
/// Roughly thirty times faster than the software renderer on the reference
/// decks, with its worst frame a sixteenth of a 60 Hz budget. Which card it
/// runs on is chosen rather than left to D3D11 (ADR-0016), and is worth a
/// factor of four on its own.
pub struct GpuRenderer {
    presenter: stage_render_d3d11::Presenter,
}

#[cfg(windows)]
impl GpuRenderer {
    /// A renderer presenting to a window, if a GPU will have it.
    ///
    /// The window must outlive the renderer, which is the same contract
    /// `SoftwareRenderer` has through `stage_platform::Surface` and is kept the
    /// same way: declaration order. Binding it as a borrow instead was tried,
    /// and makes the frame loop impossible to write — it needs `&mut window` to
    /// poll events while the renderer lives.
    /// `adapter` is `--adapter`: an index into the machine's adapter list, or
    /// part of a card's name. `None` takes the one the policy chooses, which
    /// is the card with the most memory of its own.
    pub fn new(
        window: &stage_platform::Window,
        width: u32,
        height: u32,
        adapter: Option<&str>,
    ) -> stage_render_d3d11::DeviceResult<Self> {
        Ok(Self {
            presenter: stage_render_d3d11::Presenter::for_window(window, width, height, adapter)?,
        })
    }

    /// Copies the frame back to the CPU, for comparing against the software
    /// renderer.
    ///
    /// Not on the trait, and deliberately: presenting never reads a frame back,
    /// and a method on `Renderer` that only exists for tests is exactly the
    /// shape ADR-0011 warned an abstraction takes when it is written around one
    /// implementation.
    pub fn read_back(&mut self) -> stage_render_d3d11::Result<Vec<u8>> {
        self.presenter.read_back()
    }
}

/// A D3D11 error, as a platform error.
///
/// The runtime speaks `stage_platform::Error`, which carries a `GetLastError`
/// code; a COM call carries an `HRESULT`. They are different numbers from
/// different worlds, so the `HRESULT` is kept as the code and the call name is
/// kept as the call — a reader who searches for it finds the right thing, which
/// is the whole reason `Error` names its call at all.
///
/// The bit pattern survives the cast, which is what lets [`device_lost_note`]
/// ask the D3D11 crate's own question of the code afterwards, and what lets
/// the platform error print it in hexadecimal: an `HRESULT` has its top bit
/// set, no `GetLastError` value does, and the platform error prints anything
/// in that range the searchable way.
#[cfg(windows)]
fn as_platform(error: stage_render_d3d11::Error) -> stage_platform::Error {
    stage_platform::Error { call: error.call, code: error.code as u32 }
}

/// What the frame loop records when a GPU renderer's device is lost, or
/// `None` when the error is anything else.
///
/// The decision behind the software fallback, kept pure so it is testable
/// without a GPU to lose. A lost device — a driver update, a timeout-and-reset,
/// a hybrid laptop powering its discrete card down — is a fact about the
/// machine, not about the deck, and **a talk must not end because of it**: the
/// software renderer needs no device at all, so the frame is drawn again there
/// and the presenter sees a slide rather than a desktop. Every other error is
/// returned as it always was, because falling back on *those* would hide the
/// GPU backend's own bugs behind a renderer that does not have them.
///
/// The sentence is the one the `D` overlay carries for the rest of the session
/// and the one printed to the terminal; the code is in hexadecimal because that
/// is the only form a D3D error is searchable in.
#[must_use]
pub fn device_lost_note(renderer: &str, error: &stage_platform::Error) -> Option<String> {
    if renderer != "d3d11" {
        return None;
    }
    // A driver that stopped answering (`crate::guard`) is the same event as a
    // lost device to a presenter, with the same remedy, and is worse in one
    // way: nothing was *reported*, so this is the only place it can be turned
    // into a sentence. The guard has already given the thread up by the time
    // this is asked.
    if error.call == crate::guard::NO_ANSWER {
        return Some(format!(
            "d3d11 stopped answering within {} s; presenting in software",
            crate::guard::ANSWER_WITHIN.as_secs()
        ));
    }
    // The cast `as_platform` made, undone: the bits are the `HRESULT`'s.
    #[cfg(windows)]
    {
        let code = error.code as stage_render_d3d11::HRESULT;
        stage_render_d3d11::com::is_device_lost(code)
            .then(|| format!("d3d11 device lost ({:#010X}); presenting in software", error.code))
    }
    // No Direct3D, so no device of its to lose.
    #[cfg(not(windows))]
    None
}

/// What the frame loop records when a renderer has failed `frames` frames in a
/// row and another can take over, or `None` when none can.
///
/// The rest of the decision [`device_lost_note`] begins. An error that is not a
/// lost device is drawn again rather than fallen back on, because most are a
/// moment in the machine's life -- a lock screen arriving, a display changing
/// mode -- and because falling back at the first one would hide the GPU
/// backend's own bugs behind a renderer that does not have them. But a *run*
/// of them long enough to be given up on used to end the talk, which is the one
/// thing a presentation must not do (with
/// `E_OUTOFMEMORY` from `CreateTexture2D` on an integrated card as a plausible
/// trigger). So a GPU renderer given up on hands over to the software
/// renderer, which needs no device, exactly as a lost device does. A bug is
/// still said: on the slide, in the terminal, and on the `D` overlay for the
/// rest of the session.
///
/// `None` for the software renderer itself, which has nothing below it.
#[must_use]
pub fn gave_up_note(renderer: &str, frames: u32, error: &stage_platform::Error) -> Option<String> {
    (renderer != "software").then(|| {
        format!(
            "{renderer} could not draw {frames} frames in a row ({error}); presenting in software"
        )
    })
}

#[cfg(windows)]
impl Renderer for GpuRenderer {
    fn name(&self) -> &'static str {
        "d3d11"
    }

    fn device(&self) -> Option<String> {
        let device = self.presenter.device();
        let name = device.adapter()?.to_string();
        // A card nobody here chose is said to be that. ADR-0016 found the
        // implicit choice to be the wrong card on this machine, and the whole
        // reason `Device::implicit_choice` exists is so that it cannot happen
        // again without a line on the overlay saying so.
        Some(match device.implicit_choice() {
            Some(why) => format!("{name} (left to D3D11, since {why})"),
            None => name,
        })
    }

    fn uploaded(&self) -> Option<crate::renderer::Uploaded> {
        let device = self.presenter.device();
        Some(crate::renderer::Uploaded {
            bytes: device.uploaded_bytes(),
            budget: device.upload_budget(),
            evictions: device.evictions(),
            uploads: device.uploads(),
        })
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.presenter.resize(width, height).map_err(as_platform)
    }

    fn size(&self) -> (u32, u32) {
        self.presenter.size()
    }

    fn begin(&mut self, background: Color) {
        self.presenter.clear(background.to_rgba8().map(|c| f32::from(c) / 255.0));
    }

    fn draw(&mut self, scene: &Scene, camera: Transform, frame: &Frame<'_>) -> Result<Drawn> {
        // Recorded here rather than by the caller, so that the trait's shape is
        // "draw this scene" for both backends. The software renderer records
        // internally too; neither exposes a `RenderList` to the frame loop,
        // because the frame loop has no use for one.
        let mut list = stage_render::RenderList::new();
        let recorded = scene_render::record(scene, camera, frame, &mut list);
        let executed = self.presenter.execute(&list, frame).map_err(as_platform)?;

        let mut stats = recorded;
        stats.shapes_drawn = executed.shapes_drawn;
        stats.images_drawn = executed.images_drawn;
        Ok(Drawn { stats, declined: executed.declined() })
    }

    fn present(&mut self) -> Result<()> {
        // Vsync, which is what §30's "smooth camera movement" actually needs: a
        // frame presented mid-scan tears however fast it was drawn.
        self.presenter.present(true).map_err(as_platform)
    }
}

// Every case here is a Direct3D error, which only Windows has.
#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// The error `as_platform` makes of a lost device at `Present`.
    fn lost_at_present(code: u32) -> stage_platform::Error {
        as_platform(stage_render_d3d11::Error::new(
            "IDXGISwapChain::Present",
            code as stage_render_d3d11::HRESULT,
        ))
    }

    #[test]
    fn a_lost_device_on_the_gpu_renderer_becomes_the_software_fallback() {
        // The three codes a driver reports the one event by, and the sentence
        // the overlay and the terminal carry for each.
        assert_eq!(
            device_lost_note("d3d11", &lost_at_present(0x887A_0005)).as_deref(),
            Some("d3d11 device lost (0x887A0005); presenting in software")
        );
        assert_eq!(
            device_lost_note("d3d11", &lost_at_present(0x887A_0006)).as_deref(),
            Some("d3d11 device lost (0x887A0006); presenting in software")
        );
        assert_eq!(
            device_lost_note("d3d11", &lost_at_present(0x887A_0007)).as_deref(),
            Some("d3d11 device lost (0x887A0007); presenting in software")
        );
    }

    #[test]
    fn a_driver_that_stopped_answering_is_survived_too() {
        // The failure that ended two talks on the development machine: no
        // error code at all, because the call never returned. The guard turns
        // it into this error, and this turns it into the software fallback.
        let silent = stage_platform::Error { call: crate::guard::NO_ANSWER, code: 0 };
        assert_eq!(
            device_lost_note("d3d11", &silent).as_deref(),
            Some("d3d11 stopped answering within 2 s; presenting in software")
        );
        assert_eq!(device_lost_note("software", &silent), None);
    }

    #[test]
    fn any_other_error_is_not_survived() {
        // `DXGI_ERROR_INVALID_CALL` is this project's fault, and falling back
        // would hide it behind a renderer that does not have the bug.
        assert_eq!(device_lost_note("d3d11", &lost_at_present(0x887A_0001)), None);
        assert_eq!(device_lost_note("d3d11", &lost_at_present(0x8000_4005)), None, "E_FAIL");
        // Nor is a platform error from the software renderer's surface, even
        // one whose code happened to collide: the question is only asked of
        // the renderer that has a device to lose.
        let surface = stage_platform::Error { call: "BitBlt", code: 0x887A_0005 };
        assert_eq!(device_lost_note("software", &surface), None);
    }

    #[test]
    fn a_gpu_renderer_given_up_on_hands_over_to_software() {
        // Not a lost device, so not survived on the first frame -- but a run of
        // them used to end the talk. Now the software renderer takes over.
        let failed =
            stage_platform::Error { call: "ID3D11Device::CreateTexture2D", code: 0x8007_000E };
        assert_eq!(device_lost_note("d3d11", &failed), None, "E_OUTOFMEMORY is not a lost device");
        let note = gave_up_note("d3d11", 120, &failed).expect("software takes over");
        assert!(note.starts_with("d3d11 could not draw 120 frames in a row ("), "{note}");
        assert!(note.ends_with("); presenting in software"), "{note}");
        // The software renderer has nothing below it: it keeps the window and
        // keeps trying (`app.rs`), which this says by having no note.
        let surface = stage_platform::Error { call: "BitBlt", code: 5 };
        assert_eq!(gave_up_note("software", 120, &surface), None);
    }

    /// A talk that ends up in software says so, and says which of the four
    /// reasons it was.
    ///
    /// The point of the default moving to Direct3D (§30): the *failure* mode
    /// has to stay loud. A run drawing on the renderer nobody chose, saying
    /// nothing, is what ADR-0016 was written about — and with the GPU as the
    /// default that can now happen without anybody typing a flag.
    #[test]
    fn a_run_that_ends_up_in_software_says_so_and_says_why() {
        // Asked for. A choice, not a warning: no "no GPU" in the sentence, and
        // not on the error stream.
        let asked = InSoftware::Asked;
        assert_eq!(asked.line(), "presenting in software (--software)");
        assert!(!asked.is_failure());

        // The three that are failures all arrive as the device error's own
        // sentence, which already separates them. Written out as the strings
        // `DeviceError` produces rather than paraphrased, so a reader can see
        // what a presenter would.
        let no_such = InSoftware::Instead(
            stage_render_d3d11::DeviceError::NoSuchAdapter {
                wanted: "9070".into(),
                available: vec!["Intel(R) UHD Graphics".into()],
            }
            .to_string(),
        );
        assert!(no_such.line().starts_with("presenting in software: no adapter matches \"9070\""));
        assert!(no_such.is_failure(), "nobody asked for this, so it belongs with the errors");

        let refused = InSoftware::Instead(
            stage_render_d3d11::DeviceError::Unavailable(stage_render_d3d11::Error::new(
                "D3D11CreateDevice",
                0x887A_0004_u32 as stage_render_d3d11::HRESULT,
            ))
            .to_string(),
        );
        assert!(refused.line().starts_with("presenting in software: "), "{}", refused.line());
        assert!(refused.line().contains("D3D11CreateDevice"), "{}", refused.line());
        assert!(refused.is_failure());
    }

    #[test]
    fn a_d3d11_error_still_prints_its_code_in_hexadecimal_as_a_platform_error() {
        // The whole reason the code crosses as bits rather than as a value:
        // "os error 2289696773" is not a thing anybody can search for.
        let error = lost_at_present(0x887A_0005);
        assert_eq!(error.to_string(), "IDXGISwapChain::Present failed (HRESULT 0x887A0005)");
    }
}

#[cfg(test)]
mod everywhere {
    use super::InSoftware;

    #[test]
    fn the_only_renderer_is_said_as_a_fact_not_a_failure() {
        let only = InSoftware::Only;
        assert!(!only.is_failure(), "nothing went wrong, so it is not an error");
        assert!(only.line().starts_with("presenting in software"), "{}", only.line());
        assert!(!only.line().contains("GPU"), "and it does not apologise: {}", only.line());
    }
}
