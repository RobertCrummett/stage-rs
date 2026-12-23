//! Golden-image comparison for visual regression tests.
//!
//! AGENTS.md §35 and §36 require reference-image testing that can compile,
//! render, compare against known-good output and report differences — and
//! explicitly warns that *"small anti-aliasing differences should be handled
//! intelligently rather than producing meaningless failures"*.
//!
//! # Two kinds of comparison, deliberately separated
//!
//! That warning is often read as "always compare loosely". It should not be.
//! There are two genuinely different situations, and using one policy for both
//! either hides regressions or drowns in false failures:
//!
//! - [`Tolerance::EXACT`] — comparing the software rasterizer against its own
//!   committed reference. That renderer is deterministic, so a single changed
//!   pixel is a real change, and a loose threshold would silently swallow it.
//! - [`Tolerance::CROSS_RENDERER`] — comparing across implementations: the
//!   D3D11 backend against the software one, or a PDF rasterised by an
//!   independent reader against the renderer that produced it. Here sub-pixel disagreement is expected and meaningless, and a
//!   tolerance is the only way to get a useful signal.
//!
//! Picking `EXACT` where it applies is what makes the harness worth having.
//!
//! # Updating references
//!
//! Set `UPDATE_GOLDEN=1` to rewrite references instead of failing. The result
//! must then be **looked at** before committing: a regenerated reference that
//! nobody inspected records the bug rather than catching it.

#![forbid(unsafe_code)]

use stage_image::{Image, png};
use std::path::{Path, PathBuf};

/// How much difference is acceptable.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tolerance {
    /// Largest permitted per-channel difference, 0..=255.
    pub max_channel_delta: u8,
    /// Largest permitted fraction of pixels that differ at all, 0.0..=1.0.
    pub max_differing_fraction: f64,
}

impl Tolerance {
    /// Byte-for-byte equality.
    ///
    /// The right choice for the software rasterizer against its own reference:
    /// it is deterministic, so any difference is a real one.
    pub const EXACT: Self = Self { max_channel_delta: 0, max_differing_fraction: 0.0 };

    /// Allows the sub-pixel disagreement expected between two independent
    /// rasterizers.
    ///
    /// The channel allowance is generous but the area allowance is tight: two
    /// correct renderers disagree slightly along *edges*, which are a small
    /// fraction of any image. A shape in the wrong place fails on area even
    /// though each individual pixel is within the channel allowance — which is
    /// exactly the discrimination wanted.
    pub const CROSS_RENDERER: Self = Self { max_channel_delta: 24, max_differing_fraction: 0.02 };

    /// A custom tolerance.
    pub const fn new(max_channel_delta: u8, max_differing_fraction: f64) -> Self {
        Self { max_channel_delta, max_differing_fraction }
    }
}

/// What a comparison found.
#[derive(Clone, PartialEq, Debug)]
pub struct Comparison {
    /// Pixels differing in any channel by any amount.
    pub differing_pixels: usize,
    /// Total pixels compared.
    pub total_pixels: usize,
    /// Largest per-channel difference seen.
    pub max_delta: u8,
    /// Where the largest difference was.
    pub worst_at: (u32, u32),
}

impl Comparison {
    /// Whether the comparison passes the given tolerance.
    pub fn passes(&self, tolerance: Tolerance) -> bool {
        if self.max_delta > tolerance.max_channel_delta {
            return false;
        }
        let fraction = self.differing_pixels as f64 / self.total_pixels.max(1) as f64;
        fraction <= tolerance.max_differing_fraction
    }

    /// A one-line summary for a failure message.
    pub fn summary(&self) -> String {
        let pct = 100.0 * self.differing_pixels as f64 / self.total_pixels.max(1) as f64;
        format!(
            "{} of {} pixels differ ({:.3}%), max channel delta {} at ({}, {})",
            self.differing_pixels,
            self.total_pixels,
            pct,
            self.max_delta,
            self.worst_at.0,
            self.worst_at.1
        )
    }
}

/// An 8-bit RGBA image, the currency this harness deals in.
#[derive(Clone, PartialEq, Debug)]
pub struct Rgba {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

impl Rgba {
    /// Builds an image, checking the buffer length.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == (width as usize) * (height as usize) * 4).then_some(Self {
            width,
            height,
            pixels,
        })
    }
}

impl From<Image> for Rgba {
    fn from(image: Image) -> Self {
        Self { width: image.width, height: image.height, pixels: image.pixels }
    }
}

/// Compares two images pixel by pixel.
///
/// Returns `None` if the dimensions differ, which is never a tolerance
/// question — a resized image is a different image.
pub fn compare(actual: &Rgba, expected: &Rgba) -> Option<Comparison> {
    if actual.width != expected.width || actual.height != expected.height {
        return None;
    }

    let mut result = Comparison {
        differing_pixels: 0,
        total_pixels: (actual.width as usize) * (actual.height as usize),
        max_delta: 0,
        worst_at: (0, 0),
    };

    for (i, (a, b)) in actual
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.pixels.as_chunks::<4>().0.iter())
        .enumerate()
    {
        let delta = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        if delta > 0 {
            result.differing_pixels += 1;
            if delta > result.max_delta {
                result.max_delta = delta;
                let w = actual.width as usize;
                result.worst_at = ((i % w) as u32, (i / w) as u32);
            }
        }
    }
    Some(result)
}

/// Renders a visual diff: matching pixels dimmed, differing pixels in red,
/// scaled by how badly they differ.
///
/// Dimming rather than blanking the background keeps the shape recognisable, so
/// a failure image answers *where* as well as *how much*.
pub fn diff_image(actual: &Rgba, expected: &Rgba) -> Option<Rgba> {
    if actual.width != expected.width || actual.height != expected.height {
        return None;
    }
    let mut pixels = Vec::with_capacity(actual.pixels.len());
    for (a, b) in
        actual.pixels.as_chunks::<4>().0.iter().zip(expected.pixels.as_chunks::<4>().0.iter())
    {
        let delta = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        if delta > 0 {
            // Amplify so a one-level difference is still visible.
            let intensity = 128u8.saturating_add(delta.saturating_mul(4));
            pixels.extend_from_slice(&[intensity, 0, 0, 255]);
        } else {
            let dim = |v: u8| v / 4;
            pixels.extend_from_slice(&[dim(a[0]), dim(a[1]), dim(a[2]), 255]);
        }
    }
    Rgba::new(actual.width, actual.height, pixels)
}

/// A font this system installs, by the file name Windows gives it.
///
/// macOS ships Arial, Times New Roman and Courier New too, under other names
/// and in another place. A test that looked only where Windows keeps them stood
/// down on a machine that had them.
pub fn system_font(name: &str) -> Option<Vec<u8>> {
    std::fs::read(system_font_path(name)).ok()
}

/// Where [`system_font`] looks, whether or not it is there.
pub fn system_font_path(name: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        let (family, cut) = match name.trim_end_matches(".ttf") {
            "arial" => ("Arial", ""),
            "arialbd" => ("Arial", " Bold"),
            "ariali" => ("Arial", " Italic"),
            "arialbi" => ("Arial", " Bold Italic"),
            "times" => ("Times New Roman", ""),
            "timesbd" => ("Times New Roman", " Bold"),
            "timesi" => ("Times New Roman", " Italic"),
            "timesbi" => ("Times New Roman", " Bold Italic"),
            "cour" => ("Courier New", ""),
            "courbd" => ("Courier New", " Bold"),
            other => (other, ""),
        };
        return PathBuf::from("/System/Library/Fonts/Supplemental")
            .join(format!("{family}{cut}.ttf"));
    }
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:/Windows".into());
    PathBuf::from(windows).join("Fonts").join(name)
}

/// The repository root, derived from this crate's manifest location.
pub fn workspace_root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// Says, on the way out, that a test stood down rather than passed.
///
/// **Why this exists at all.** A test that skips looks exactly like a test that
/// passes — `cargo test` prints `ok` either way — and this repository has now
/// been bitten by that twice. The first time, three loader tests named a figure
/// that had been renamed and spent their whole life skipping. The second time,
/// five suites probed `examples/<deck>/Figures` after ADR-0017 moved the assets
/// to `examples/assets`, and stood down for eleven commits: the cross-backend
/// agreement census, per-adapter timing, overlay pixel comparison, frame-cost
/// measurement and the glyph-cache identity claim — precisely the tests
/// covering the most expensive and least obvious behaviour here.
///
/// **Skips are not forbidden.** A machine without Arial, without an interactive
/// desktop or without a GPU is a real reason to stand down (§36, §37), and
/// pretending otherwise would only produce failures nobody could act on. The
/// goal is that a skip is *visible and countable*, not that it is impossible.
///
/// So every skip prints one recognisable line:
///
/// ```text
/// SKIP: no Arial on this machine
/// ```
///
/// which makes a run auditable with a single command:
///
/// ```sh
/// cargo test -p stage-text -- --nocapture 2>&1 | grep -c '^SKIP: '
/// ```
///
/// **A running total is deliberately not kept.** A counter would have to live
/// in the test binary's process, and Rust's harness offers no end-of-run hook
/// to print it from — there is no `#[test_teardown]`, and a `Drop` on a static
/// is not run before the harness reports. Anything that reached across the
/// process boundary (a temporary file, an environment variable) would be
/// elaborate machinery for a number that `grep -c` already gives, so the
/// uniform prefix *is* the counting mechanism.
pub fn skip(reason: impl std::fmt::Display) {
    eprintln!("SKIP: {reason}");
}

/// A file this repository commits and its test suites load.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RequiredAsset {
    /// Path relative to the repository root, with forward slashes.
    pub path: &'static str,
    /// What is lost if it goes missing — so a failure says which suite to look
    /// at rather than only which byte is absent.
    pub why: &'static str,
}

/// Every asset a test suite in this workspace probes for or loads.
///
/// **This list is the guard's whole subject.** The failure it exists to prevent
/// is a rename or a move disarming several suites at once, silently, because
/// each one treats a missing file as "not on this machine" — which for a file
/// committed to this repository is never true. Naming them in one place means
/// such a move breaks one loud test with a clear message instead of turning
/// five green suites into five green non-suites.
///
/// The rule for what belongs here: **a file this repository commits**. An
/// environment asset — the system's Arial, a GPU, a Python interpreter — must
/// not be listed, because its absence is a legitimate skip and listing it would
/// fail the guard on any machine that lacks it.
const REQUIRED_ASSETS: &[RequiredAsset] = &[
    RequiredAsset {
        path: "examples/assets/earth.jpg",
        why: "the largest raster here (9 MP): the full-bleed frame-cost measurement, the \
              zoom-past-the-cap sharpening tests, and the probe that says the stress deck's \
              assets are present",
    },
    RequiredAsset {
        path: "examples/assets/mars.jpg",
        why: "the second JPEG, so the decoder corpus is not one file's quirks",
    },
    RequiredAsset {
        path: "examples/assets/gravity.png",
        why: "one of the two figures declared on a shared coordinate plane; matched zoom has \
              nothing to match without it",
    },
    RequiredAsset { path: "examples/assets/magnetics.png", why: "the other half of that pair" },
    RequiredAsset {
        path: "examples/assets/mark.png",
        why: "96x96 RGBA written with a different row filter on every row: the only file that \
              exercises all five PNG filters and partial alpha together, and the golden suite's \
              texture",
    },
    RequiredAsset {
        path: "examples/assets/spiral.png",
        why: "a real-world palettised PNG; the only indexed-colour file, and the region-decode \
              test's subject",
    },
    RequiredAsset {
        path: "examples/assets/tiger.svg",
        why: "the only real SVG committed: twenty-three kilobytes of run-together path data, \
              and the probe that says the demonstration deck's assets are present",
    },
    RequiredAsset {
        path: "examples/assets/CREDITS.md",
        why: "where each of these came from and under what licence — the record that lets the \
              corpus be public-domain-or-generated rather than somebody's unpublished work \
              (ADR-0017)",
    },
    RequiredAsset {
        path: "examples/assets/generate.py",
        why: "regenerates the synthesised figures from their formulae, which is what makes the \
              pixel values in the decoder tests checkable rather than circular",
    },
    // The video is twenty-four numbered frames. Only the ones a test names are
    // listed, plus the last: a truncated sequence is the plausible accident,
    // and `frame-023.png` catches it. Suites that walk the whole directory
    // (`loadcost`, the exhaustive PNG sweep) count what they find themselves.
    RequiredAsset {
        path: "examples/assets/frames/frame-000.png",
        why: "24-bit RGB with no alpha channel, and the frame the loader pool and the video \
              tests open first",
    },
    RequiredAsset {
        path: "examples/assets/frames/frame-008.png",
        why: "the texture budget test needs three distinct frames resident at once",
    },
    RequiredAsset { path: "examples/assets/frames/frame-012.png", why: "the second of those" },
    RequiredAsset { path: "examples/assets/frames/frame-016.png", why: "the third of those" },
    RequiredAsset {
        path: "examples/assets/frames/frame-023.png",
        why: "the last frame: its absence is how a truncated sequence shows up",
    },
    RequiredAsset {
        path: "tests/fixtures/nested-clips.svg",
        why: "nested clip paths, which no exported figure here happens to contain; the SVG \
              clipping suite's only real input",
    },
    RequiredAsset {
        path: "crates/image/tests/fixtures/ternary.jpg",
        why: "a JPEG this project did not encode, so the decoder is not tested against its own \
              output",
    },
    RequiredAsset {
        path: "assets/fonts/NewCMMath-Regular.otf",
        why: "the vendored maths font (ADR-0006). Bundled rather than found, so a test that \
              stands down without it is standing down for a file that is right there — the \
              maths layout, CFF embedding and font-role suites all load it",
    },
];

/// Every asset a test suite in this workspace probes for or loads.
///
/// See [`RequiredAsset`] and the guard in `crates/testkit/tests/assets.rs`.
pub fn required_assets() -> &'static [RequiredAsset] {
    REQUIRED_ASSETS
}

/// The entries of [`required_assets`] that are not on disk.
///
/// Empty on a healthy checkout. Returned rather than asserted so a caller can
/// report all of them at once: a directory that moved takes a dozen files with
/// it, and naming one at a time turns one move into a dozen edit-and-rerun
/// cycles.
pub fn missing_assets() -> Vec<&'static RequiredAsset> {
    let root = workspace_root();
    REQUIRED_ASSETS.iter().filter(|asset| !root.join(asset.path).is_file()).collect()
}

/// A file this repository commits, by its repository-relative path.
///
/// **A missing file is a failure, not a skip**, for the same reason
/// [`figure`] says so. Prefer this to `std::fs::read(..).ok()` followed by a
/// stand-down.
pub fn required(path: &str) -> PathBuf {
    let full = workspace_root().join(path);
    assert!(
        full.is_file(),
        "{} is committed to this repository but is not here; has it been renamed or moved? \
         (see stage_testkit::required_assets)",
        full.display()
    );
    full
}

/// Where committed reference images live.
pub fn reference_dir() -> PathBuf {
    workspace_root().join("tests/golden/reference")
}

/// The reference for `name` on this system.
///
/// One picture serves every system unless a system has its own, in
/// `reference/<os>/` -- `macos`, say -- and only a picture that *should* differ
/// gets one: the inspector prints the source file it points into, and
/// `file!()` is `crates\stage\...` on Windows and `crates/stage/...`
/// elsewhere. Every glyph around it is the same to the pixel, and a system's
/// own reference is how that is held to without loosening the tolerance for
/// everything else.
pub fn reference_path(name: &str) -> PathBuf {
    let own = reference_dir().join(std::env::consts::OS).join(format!("{name}.png"));
    if own.is_file() { own } else { reference_dir().join(format!("{name}.png")) }
}

/// Where failing output is written, for inspection. Gitignored.
pub fn output_dir() -> PathBuf {
    workspace_root().join("tests/golden")
}

/// The directory of figures committed beside the examples.
pub fn figures_dir() -> PathBuf {
    workspace_root().join("examples/assets")
}

/// A named figure from that directory.
///
/// **A missing name is a failure, not a skip.** The distinction is the whole
/// point of this helper. Three tests over the asynchronous figure loader spent
/// their entire life skipping, because they named `CGEM.png` and the file was
/// `cgem-logo.png` — and a test that skips looks exactly like a test that
/// passes. Everything the loader does went unexercised while the suite reported
/// five green.
///
/// This once took a deck name and probed `examples/<deck>/Figures`, on the
/// argument that the reference decks were behavioural specifications (§3) that
/// a given machine might not have. ADR-0017 removed those decks, and the probe
/// then failed for every caller — the skip branch that was meant for a machine
/// without the assets became the only branch there was. The figures it names
/// now are committed to this repository, so there is nothing to stand down for
/// and no skip left to hide behind.
pub fn figure(name: &str) -> PathBuf {
    let path = figures_dir().join(name);
    assert!(path.is_file(), "{} is missing; has a figure been renamed?", path.display());
    path
}

/// Whether references should be rewritten rather than compared.
///
/// **Exactly `1`**, and nothing else. It used to be "anything that is not `0`
/// and not empty", which accepts `UPDATE_GOLDEN=false`, `UPDATE_GOLDEN=no` and
/// `UPDATE_GOLDEN=off` — every one of which is somebody saying the opposite of
/// what they get. The thing on the other side of that mistake is a run that
/// silently overwrites every committed reference with whatever the code
/// currently draws, which is the one failure mode this harness must not have:
/// a reference regenerated by accident records the bug rather than catching it,
/// and passes until somebody opens the file.
///
/// One spelling, the one the documentation gives, and everything else is off.
pub fn update_mode() -> bool {
    wants_update(std::env::var("UPDATE_GOLDEN").ok().as_deref())
}

/// [`update_mode`]'s rule, with the environment handed to it.
///
/// Split out so the rule can be tested: a test binary has one process
/// environment and cannot be run twice with two different values of it.
fn wants_update(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Compares an image against its committed reference.
///
/// On failure, writes the actual image and a diff alongside the reference and
/// returns a message naming both paths — an assertion that only says "images
/// differ" is nearly useless when the question is *how*.
///
/// With `UPDATE_GOLDEN` set, rewrites the reference and passes.
pub fn check_golden(name: &str, actual: &Rgba, tolerance: Tolerance) -> Result<(), String> {
    let reference_path = reference_path(name);

    if update_mode() {
        write_png(&reference_path, actual)?;
        return Ok(());
    }

    let Ok(bytes) = std::fs::read(&reference_path) else {
        write_png(&output_dir().join("actual").join(format!("{name}.png")), actual)?;
        return Err(format!(
            "no reference for '{name}'.\n  expected: {}\n  rendered output written to tests/golden/actual/{name}.png\n  \
             re-run with UPDATE_GOLDEN=1 to accept it, then LOOK AT IT before committing",
            reference_path.display()
        ));
    };

    let expected: Rgba = png::decode(&bytes)
        .map_err(|e| format!("reference '{name}' failed to decode: {e}"))?
        .into();

    let Some(result) = compare(actual, &expected) else {
        return Err(format!(
            "size mismatch for '{name}': rendered {}x{}, reference {}x{}",
            actual.width, actual.height, expected.width, expected.height
        ));
    };

    if result.passes(tolerance) {
        return Ok(());
    }

    write_png(&output_dir().join("actual").join(format!("{name}.png")), actual)?;
    if let Some(diff) = diff_image(actual, &expected) {
        write_png(&output_dir().join("diff").join(format!("{name}.png")), &diff)?;
    }

    Err(format!(
        "golden mismatch for '{name}': {}\n  reference: {}\n  \
         actual:    tests/golden/actual/{name}.png\n  diff:      tests/golden/diff/{name}.png\n  \
         tolerance: max delta {}, max differing {:.1}%",
        result.summary(),
        reference_path.display(),
        tolerance.max_channel_delta,
        tolerance.max_differing_fraction * 100.0
    ))
}

/// Writes an image, creating parent directories.
fn write_png(path: &Path, image: &Rgba) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let bytes = png::encode_rgba8(image.width, image.height, &image.pixels)
        .ok_or_else(|| format!("encoding {}", path.display()))?;
    std::fs::write(path, bytes).map_err(|e| format!("writing {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Rgba {
        let pixels = rgba.iter().copied().cycle().take((w * h * 4) as usize).collect();
        Rgba::new(w, h, pixels).unwrap()
    }

    #[test]
    fn identical_images_have_no_difference() {
        let a = solid(4, 4, [10, 20, 30, 255]);
        let result = compare(&a, &a).unwrap();
        assert_eq!(result.differing_pixels, 0);
        assert_eq!(result.max_delta, 0);
        assert!(result.passes(Tolerance::EXACT));
    }

    #[test]
    fn exact_tolerance_rejects_a_single_level() {
        // The point of EXACT: the software rasterizer is deterministic, so one
        // changed level is a real change and must not be swallowed.
        let a = solid(4, 4, [10, 20, 30, 255]);
        let mut b = a.clone();
        b.pixels[0] = 11;
        let result = compare(&a, &b).unwrap();
        assert_eq!(result.max_delta, 1);
        assert!(!result.passes(Tolerance::EXACT));
    }

    #[test]
    fn cross_renderer_tolerance_accepts_edge_noise() {
        // A few pixels differing slightly, as two correct rasterizers do along
        // shared edges.
        let a = solid(100, 100, [200, 200, 200, 255]);
        let mut b = a.clone();
        for i in 0..50 {
            b.pixels[i * 4] = 210; // 10 levels on 50 of 10000 pixels
        }
        let result = compare(&a, &b).unwrap();
        assert_eq!(result.differing_pixels, 50);
        assert!(result.passes(Tolerance::CROSS_RENDERER));
        assert!(!result.passes(Tolerance::EXACT));
    }

    #[test]
    fn cross_renderer_tolerance_still_catches_a_displaced_shape() {
        // The discrimination that matters: every pixel is within the channel
        // allowance, but far too many of them differ. A shape in the wrong
        // place must not pass just because each pixel is close in value.
        let a = solid(100, 100, [200, 200, 200, 255]);
        let mut b = a.clone();
        for i in 0..5000 {
            b.pixels[i * 4] = 210;
        }
        let result = compare(&a, &b).unwrap();
        assert!(result.max_delta <= Tolerance::CROSS_RENDERER.max_channel_delta);
        assert!(!result.passes(Tolerance::CROSS_RENDERER), "area check failed to fire");
    }

    #[test]
    fn a_large_channel_difference_fails_however_few_pixels() {
        let a = solid(100, 100, [0, 0, 0, 255]);
        let mut b = a.clone();
        b.pixels[0] = 255; // one pixel, but completely wrong
        let result = compare(&a, &b).unwrap();
        assert_eq!(result.max_delta, 255);
        assert!(!result.passes(Tolerance::CROSS_RENDERER));
    }

    #[test]
    fn size_mismatch_is_not_a_tolerance_question() {
        let a = solid(4, 4, [0, 0, 0, 255]);
        let b = solid(4, 5, [0, 0, 0, 255]);
        assert_eq!(compare(&a, &b), None);
        assert_eq!(diff_image(&a, &b), None);
    }

    #[test]
    fn the_worst_pixel_is_located() {
        let a = solid(10, 10, [0, 0, 0, 255]);
        let mut b = a.clone();
        // Pixel (3, 2) is index 23.
        b.pixels[23 * 4 + 1] = 200;
        let result = compare(&a, &b).unwrap();
        assert_eq!(result.worst_at, (3, 2));
        assert_eq!(result.max_delta, 200);
    }

    #[test]
    fn diff_marks_changes_red_and_dims_the_rest() {
        let a = solid(2, 1, [200, 200, 200, 255]);
        let mut b = a.clone();
        b.pixels[0] = 100;
        let diff = diff_image(&a, &b).unwrap();
        // First pixel differs -> red.
        assert!(diff.pixels[0] > 128 && diff.pixels[1] == 0 && diff.pixels[2] == 0);
        // Second matches -> dimmed, but still recognisable.
        assert_eq!(&diff.pixels[4..8], &[50, 50, 50, 255]);
    }

    #[test]
    fn summary_reports_what_a_reader_needs() {
        let a = solid(10, 10, [0, 0, 0, 255]);
        let mut b = a.clone();
        b.pixels[4] = 9;
        let text = compare(&a, &b).unwrap().summary();
        assert!(text.contains("1 of 100"), "{text}");
        assert!(text.contains("max channel delta 9"), "{text}");
        assert!(text.contains("(1, 0)"), "{text}");
    }

    #[test]
    fn only_one_spelling_turns_update_mode_on() {
        // The rule, with the environment handed to it: anything but `1` is off,
        // so `UPDATE_GOLDEN=false` no longer rewrites every committed reference
        // with whatever the code currently draws.
        assert!(wants_update(Some("1")));
        for off in [None, Some(""), Some("0"), Some("false"), Some("no"), Some("off")] {
            assert!(!wants_update(off), "UPDATE_GOLDEN={off:?} must not rewrite references");
        }
        // And the ones that used to turn it on by accident.
        for off in [Some("true"), Some("yes"), Some("2"), Some(" 1")] {
            assert!(!wants_update(off), "UPDATE_GOLDEN={off:?} must not rewrite references");
        }
    }

    #[test]
    fn a_missing_reference_says_how_to_create_one() {
        // Not applicable under `UPDATE_GOLDEN`, which replaces the comparison
        // this is about with a write. Worse, a run in that mode *creates* the
        // reference this test needs to be absent, and every later run then
        // fails — which is what happened, once.
        if update_mode() {
            skip("update mode writes references rather than comparing");
            return;
        }
        let image = solid(2, 2, [1, 2, 3, 4]);
        let err = check_golden("definitely-not-a-real-golden-name", &image, Tolerance::EXACT)
            .expect_err("should fail");
        assert!(err.contains("no reference"), "{err}");
        assert!(err.contains("UPDATE_GOLDEN=1"), "{err}");
    }
}
