//! The authoring API: what a deck is written with.
//!
//! A deck is a Rust program. It calls the builders here, gets a [`Content`]
//! value back, and hands it to the runtime:
//!
//! ```no_run
//! use stage_deck::prelude::*;
//!
//! # fn main() {
//! let slide = content![
//!     place(Top + Left).at(inches(1.0), inches(1.0)).body(
//!         text("Ergodic sampling").size(pt(76.0)).fill(Color::WHITE),
//!     ),
//!     place(Bottom + Right).at(inches(-0.3), inches(-0.3)).body(counter("page")),
//! ];
//! # let _ = slide;
//! # }
//! ```
//!
//! # What this crate is for
//!
//! Everything below it — layout, the scene graph, the renderer, PDF export —
//! consumes the [document model](stage_doc), not this API. This crate only
//! *constructs* that model, which is why it depends on nothing but the model
//! and the geometry beneath it: no fonts, no renderer, no window. A deck can be
//! built and its structure asserted in a test with no graphics at all.
//!
//! # What it is judged by
//!
//! §14: the engine must not know the names `SlideTitle`, `PageNumber` or
//! `GeoEntry`. They are functions in the deck, written with nothing this crate
//! keeps for itself:
//!
//! ```
//! use stage_deck::prelude::*;
//!
//! const CGEM: Color = hex("#90C5FB");
//!
//! fn slide_title(title: &str) -> Content {
//!     place(Top + Center)
//!         .dy(inches(0.5))
//!         .body(text(title).size(pt(76.0)).fill(CGEM))
//!         .into_content()
//! }
//!
//! fn page_number() -> Content {
//!     place(Bottom + Right)
//!         .at(inches(-0.3), inches(-0.3))
//!         .body(counter("page"))
//!         .size(pt(32.0))
//!         .fill(CGEM)
//! }
//! ```
//!
//! If a helper an author would want cannot be written that way, the API is
//! missing something. If it can be written but takes twenty lines, the API is
//! too long. Both are failures, not preferences.

#![forbid(unsafe_code)]

mod build;
mod plots;
mod steps;
mod units;

pub use build::{
    BlendBuilder, Boxed, Figure, IntoContent, LiveBuilder, PaneBuilder, Placed, ShapeBuilder,
    Styled, Styling, Text, Video, blend, boxed, counter, display_math, enumerate, h, image,
    linebreak, link, link_to, list, live, math, opacity, pane, parbreak, place, rotate, shape,
    space, styled, tag, text, v, video,
};
pub use plots::{
    GuideBuilder, PlotBuilder, SeriesBuilder, curve, line, plot, scatter, xline, xspan, yline,
    yspan,
};
pub use steps::{
    blend_to, dim, hide, hold, look_at, look_on, pause, play, scale, seek, shift, show, slide,
    whole_plot, whole_slide, zoom_plot, zoom_plot_x, zoom_plot_y,
};
pub use units::{cm, em, hex, inches, mm, percent, pt, rgb, rgba, transparentize, with_alpha};

// Re-exported so a deck needs one `use`, and so the `content![]` macro can
// name them through `$crate` no matter what the deck has imported.
pub use stage_core::{Abs, Color, Extent, PlanePoint, Ratio, extent};
pub use stage_doc::{
    Align, Axis, BlendLayer, Change, Content, Dash, Format, HAlign, Item, Live, Marker, Mix,
    Playback, Plot, Relative, Series, Slide, Step, Target, TextStyle, VAlign,
};

/// Everything a deck needs, in one import.
///
/// ```
/// use stage_deck::prelude::*;
/// ```
///
/// Alignments come in as bare variants — `Top`, `Left`, `Horizon` — because
/// `Top + Left` is how a placement reads, and `VAlign::Top + HAlign::Left` is
/// not. That is a lot of short names to put in an author's namespace, which is
/// exactly why they are in a prelude a deck opts into rather than at the crate
/// root.
pub mod prelude {
    pub use crate::Ratio;
    pub use crate::{Dash, Marker};
    pub use crate::{Extent, PlanePoint, extent};
    // The builder *types*, not only the functions that make them. A deck that
    // writes a helper returning a builder — `fn fig(name: &str) -> Figure`, so
    // the caller can still say `.width(..)` — has to name its type, and until
    // these were here that meant importing it by path from a crate the deck
    // does not otherwise mention. Both reference decks hit it the first time
    // they factored a figure helper out.
    pub use crate::{
        Abs, Align, Axis, Color, Content, IntoContent, Relative, TextStyle, blend, blend_to, boxed,
        cm, content, counter, curve, dim, display_math, em, enumerate, h, hex, hide, hold, image,
        inches, line, linebreak, link, link_to, list, live, look_at, look_on, math, mm, opacity,
        pane, parbreak, pause, percent, place, play, plot, pt, rgb, rgba, rotate, scale, scatter,
        seek, shape, shift, show, slide, slides, space, styled, tag, text, transparentize, v,
        video, whole_plot, whole_slide, with_alpha, xline, xspan, yline, yspan, zoom_plot,
        zoom_plot_x, zoom_plot_y,
    };
    pub use crate::{
        BlendBuilder, Boxed, Figure, GuideBuilder, LiveBuilder, PaneBuilder, Placed, PlotBuilder,
        SeriesBuilder, ShapeBuilder, Styled, Styling, Text, Video,
    };
    pub use crate::{Slide, Step};
    pub use stage_doc::HAlign::{Center, Left, Right};
    pub use stage_doc::VAlign::{Bottom, Horizon, Top};
}
