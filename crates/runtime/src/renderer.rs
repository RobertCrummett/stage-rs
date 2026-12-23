//! Choosing which renderer draws a frame.
//!
//! ADR-0011 argued for *not* writing this until a second backend existed to
//! shape it: an abstraction written against one implementation comes out shaped
//! like that implementation. Both now exist and both draw every state of both
//! reference decks, so the shape below is taken from what they actually do
//! rather than from what one of them happens to need.
//!
//! ```text
//! frame loop ──> dyn Renderer ──> SoftwareRenderer -> Canvas -> window
//!                             └─> GpuRenderer      -> D3D11  -> swapchain
//! ```
//!
//! # Why the trait lives here and not beside the backends
//!
//! `stage-render` and `stage-render-d3d11` know nothing about windows, frame
//! loops or presentations, and should not: ADR-0015's `RenderList` is the seam
//! *between* a scene and a backend, and this is the seam between a backend and
//! the loop that drives one. Putting the trait here means a backend crate never
//! depends on the runtime, and the runtime adapts each one — which the orphan
//! rule permits precisely because the trait is owned here.
//!
//! # An incomplete frame is never presented
//!
//! A GPU backend declines what it cannot draw exactly, and
//! `stage_render_d3d11::Executed::complete` says whether a frame was drawn in
//! full. A partial frame is a wrong picture, so [`Renderer::draw`] reports it
//! and [`present`] refuses. That is the same rule the cross-backend comparison
//! follows, for the same reason.

use stage_core::{Color, Transform};
use stage_platform::Result;
use stage_render::scene_render::{Frame, RenderStats};
use stage_scene::Scene;

/// What one `draw` did.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Drawn {
    /// What was drawn, for the developer overlay (§58).
    ///
    /// **Only `nodes_visited` and `images_skipped` compare between backends.**
    /// Those come from the recording, which both do once. The rest are each
    /// backend's own accounting of its own work: the software renderer draws in
    /// bands and sums `shapes_drawn` across them, so a two-shape slide reports
    /// twenty, while the GPU draws each shape once and reports two. Both are
    /// right about what they did, and neither is a fact about the slide.
    ///
    /// This is worth stating because the numbers look comparable and are not.
    /// The comparison that means something is [`Drawn::declined`] and the
    /// pixels.
    pub stats: RenderStats,
    /// How many commands this backend could not draw.
    ///
    /// Always zero for the software renderer, which draws everything. A GPU
    /// backend declines what it cannot draw *exactly*, and a frame with any of
    /// these in it must not be presented.
    pub declined: usize,
}

impl Drawn {
    /// Whether the whole frame was drawn.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.declined == 0
    }

    /// Folds another draw into this one, for a frame built from several scenes.
    pub fn add(&mut self, other: &Self) {
        self.stats.add(&other.stats);
        self.declined += other.declined;
    }
}

/// Something that can draw scenes into a window.
///
/// Deliberately small, and every method is something *both* backends already
/// do. Anything only one of them needs belongs on that one, not here — which is
/// the mistake ADR-0011 was worried about.
pub trait Renderer {
    /// A short name for diagnostics: `"software"`, `"d3d11"`.
    fn name(&self) -> &'static str;

    /// Which piece of hardware is drawing, where that is a choice.
    ///
    /// `None` from the software renderer, which draws on the processor and has
    /// nothing to choose between. A GPU backend on a machine with two cards
    /// does: "which renderer drew the frame" turned out to be only half the
    /// question, because the implicit answer to the other half was the wrong
    /// card for a long time and nothing anywhere said which one it was.
    ///
    /// One exception, deliberately: a software renderer that took over from a
    /// GPU whose device was lost mid-talk answers with the note saying so
    /// (`crate::backends::device_lost_note`). This is the line the `D` overlay
    /// keeps up for the whole session, so it is where a fact about the session
    /// belongs.
    fn device(&self) -> Option<String> {
        None
    }

    /// What the backend is holding in graphics memory, if that means anything
    /// to it.
    ///
    /// `None` by default, which is the software renderer's honest answer: it
    /// samples the same textures the rest of the runtime holds and uploads
    /// nothing anywhere. A GPU backend keeps its own copies and has a budget,
    /// and whether a deck fits inside that budget is worth three or four times
    /// the frame time — so it is worth saying out loud rather than leaving to
    /// be discovered by somebody wondering why one deck feels heavy.
    fn uploaded(&self) -> Option<Uploaded> {
        None
    }

    /// Matches the drawing surface to the window's client area.
    ///
    /// Cheap to call every frame: a resize that is not one does nothing, so a
    /// caller passes the current size rather than tracking resize events.
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;

    /// The size being drawn at, which may lag the window by a frame.
    fn size(&self) -> (u32, u32);

    /// Begins a frame by filling it with the page colour.
    fn begin(&mut self, background: Color);

    /// Draws one scene through a camera.
    ///
    /// Called several times a frame: the slide, then each overlay. That is why
    /// `begin` is separate rather than a `background` parameter here.
    fn draw(&mut self, scene: &Scene, camera: Transform, frame: &Frame<'_>) -> Result<Drawn>;

    /// Keeps the frame drawn so far, so that a later frame can begin from it
    /// ([`Renderer::resume`]) instead of drawing it all again.
    ///
    /// What the crosses on joined plots are drawn over (§25). The pointer
    /// moves over a map and nothing under the crosses changes, and drawing the
    /// slide again for every movement is what made the cross trail the pointer
    /// on a slide of a hundred thousand points: 64 ms a frame there, where
    /// beginning from the kept frame costs a copy. Keeping nothing is always
    /// correct, which is what the default does.
    fn keep(&mut self) -> Result<()> {
        Ok(())
    }

    /// Begins a frame from what [`Renderer::keep`] kept, in place of
    /// [`Renderer::begin`] and the draws that made it.
    ///
    /// `false`, having done nothing, when nothing is kept at this size -- a
    /// resize, a renderer that has just taken over, or one that keeps nothing
    /// -- and the caller begins and draws as it would have.
    fn resume(&mut self) -> Result<bool> {
        Ok(false)
    }

    /// Puts the finished frame on the screen.
    fn present(&mut self) -> Result<()>;

    /// Shows each frame presented from now on no sooner than `refreshes`
    /// vertical blanks after the one before it: one is every refresh, two is
    /// every other.
    ///
    /// How a film is kept on a regular beat (`crate::pace`). A renderer that
    /// presents on its own terms -- the software one copies its frame into
    /// the window -- ignores it.
    fn pace(&mut self, refreshes: u32) {
        let _ = refreshes;
    }

    /// What the display said about the last present, where it can say.
    fn presented(&self) -> Option<Presented> {
        None
    }
}

/// What the display said after a present: which frame it last showed, and
/// when. `crate::pace` reads it to know when a film's pictures reached the
/// screen rather than when they were handed over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Presented {
    /// How many presents there have been, counting this one.
    pub present: Option<u32>,
    /// The present the display showed most recently, and at which refresh.
    pub shown: Option<Shown>,
    /// How long the card took over a recent frame, in milliseconds, when it
    /// has been asked to time them.
    pub card_ms: Option<f64>,
}

/// A present the display showed, and when it went up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// Which present, counted as [`Presented::present`] counts.
    pub present: u32,
    /// The vertical blank it went up at.
    pub refresh: u32,
    /// The vertical blank the figures were sampled at, which may be later.
    pub sampled: u32,
    /// The performance counter at that sampled blank.
    pub counter: i64,
}

/// What a backend is holding in graphics memory.
///
/// `evictions` is the number that matters and it is only meaningful beside
/// `uploads`. A handful is a deck moving past figures it will not come back to.
/// A count that climbs with every frame means the working set does not fit, and
/// each frame is throwing away figures the next one re-uploads — which costs
/// three to four times the frame time and is otherwise completely silent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uploaded {
    /// Bytes currently held.
    pub bytes: usize,
    /// Bytes allowed, sized from the card.
    pub budget: usize,
    /// Uploads thrown away to stay inside the budget, since the deck opened.
    pub evictions: usize,
    /// Uploads made, evicted ones included.
    pub uploads: usize,
}

impl Uploaded {
    /// Whether the working set does not fit and every frame is paying for it.
    ///
    /// Not simply `evictions > 0`: passing a figure and never returning to it
    /// is normal and evicts. What is not normal is evicting a large *fraction*
    /// of what has been uploaded, which only happens when the deck is cycling
    /// through more than the budget holds.
    #[must_use]
    pub fn is_thrashing(&self) -> bool {
        self.uploads > 0 && self.evictions * 4 > self.uploads
    }
}

/// Draws a frame and presents it, refusing to present a partial one.
///
/// The refusal is the point. A backend that declines a shape and presents
/// anyway shows a picture with a hole in it and reports success, which is the
/// failure this project has spent a lot of effort making impossible elsewhere.
///
/// Returns what was drawn, so a caller can report the shortfall rather than
/// merely being told there was one.
pub fn present(renderer: &mut dyn Renderer, drawn: &Drawn) -> Result<bool> {
    if !drawn.complete() {
        return Ok(false);
    }
    renderer.present()?;
    Ok(true)
}
