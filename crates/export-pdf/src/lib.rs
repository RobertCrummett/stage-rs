//! Scene graph to PDF (§27). One consumer of the scene, never the source of truth.
//!
//! ```text
//!     Content  ─►  layout  ─►  Scene  ─┬─►  renderer  ─►  window, PNG
//!                                      └─►  [here]     ─►  PDF
//! ```
//!
//! The exporter walks the *same* retained scene the live renderer draws, in the
//! same order. §61 is emphatic about which way round that goes: the presentation
//! is not a PDF that happens to be shown live, it is a scene that can also be
//! written out.
//!
//! # One page per state
//!
//! §50 claims a static deck and a live presentation are two representations of
//! the same scene. Export is where that becomes a file: a slide with three
//! steps exports as four pages, which is exactly what the reference decks are
//! today — the same figure several times, each with one more annotation.
//!
//! # What survives, and what does not
//!
//! | | |
//! |---|---|
//! | Paths, fills, strokes, joins, caps | vectors, exactly as drawn |
//! | Text | text, against an embedded font. See below |
//! | Images | embedded, with an alpha channel where there is one |
//! | Transparency | constant alpha per shape; a faded group of several things is a transparency group |
//! | Transforms | one matrix per node |
//! | Links | annotations over the region: the URL, or a jump to the page a name is on |
//! | Clips | `W`/`W*` clipping paths, composing down the tree |
//! | Video | the frame that was showing, as an image (§27) |
//! | Colour emoji | vectors: one filled outline per colour layer |
//!
//! Text is text where the font can be embedded, and outlines where it cannot.
//! A scene carries both: the glyph outlines the renderer draws, and beside them
//! the run that says what those outlines are — font, glyph ids, baseline
//! positions and the characters they came from (§16). Given a font, this writes
//! the second and skips the first, so the page can be selected, searched and
//! copied out of. Given none, it writes the outlines, which is exact and is
//! what the whole file used to be.
//!
//! Two things decline a font, and neither is an error: a licence that forbids
//! embedding (`OS/2.fsType`), and a font whose outlines cannot be put into
//! either of the two forms below. PostScript outlines are **not** in that list
//! any more: they are embedded as a `FontFile3`/`CIDFontType0` pair holding a
//! CID-keyed `CFF ` table converted from the font's name-keyed one, so
//! mathematics exports as text too, and an exported handout's equations can be
//! selected and searched. ADR-0008 has the reader defect that forced the
//! conversion, and what is left of it: a font the converter cannot read — one
//! already CID-keyed among them — falls back to outlines.
//!
//! The layered glyphs of a colour emoji never reach this question. Layout gives
//! each layer its own colour and attaches no run to any of them (§16), because
//! one glyph drawn five times in five colours is not a letter anybody selects,
//! so they arrive here as ordinary filled paths and export as vectors in
//! colour. Nothing is diagnosed about them and nothing should be: the page is
//! the page the presenter showed.
//!
//! Embedded fonts are whole rather than subsetted, which costs about 400 KB
//! each. Beside a deck of figures that is nothing; beside a deck of eight text
//! slides it is most of the file. ADR-0008 says why subsetting is a subsystem
//! rather than a detail.
//!
//! Design: `docs/architecture/export.md`, `docs/design/adr-0008-pdf-export.md`

#![forbid(unsafe_code)]

mod content;
mod font;
mod metadata;
mod object;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use stage_core::{Abs, Color, Link, ResourceId};
use stage_scene::{NodeKind, Scene};

use object::{Ref, Writer, number, uri};

pub use content::Rect;
pub use font::Font;

/// An image the exporter can embed.
///
/// Straight (non-premultiplied) 8-bit RGBA, as it came out of the file. The
/// caller supplies these rather than the exporter reading them, because
/// decoding belongs to the resource system (§31) and this crate has no business
/// opening a file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Bitmap {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
    /// The JPEG these pixels came out of, when they came out of one.
    ///
    /// Goes into the file as it is if other readers will see the same picture
    /// in it ([`stage_image::jpeg::portable`]): a photograph costs what it
    /// costs on disk, and is not compressed a second time.
    pub jpeg: Option<Vec<u8>>,
}

/// The finest a figure is stored, in pixels per inch of the largest it is drawn.
///
/// What a printer wants of a photograph. A figure is reduced by a whole number,
/// so one that is reduced at all is still at least this fine.
const FINEST: f64 = 300.0;

/// How the pages are set up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageSetup {
    /// Page width.
    pub width: Abs,
    /// Page height.
    pub height: Abs,
    /// What to paint behind everything, or `None` to leave the page white.
    pub fill: Option<Color>,
}

/// Writes a presentation as a PDF.
///
/// `images` is asked for each resource a scene refers to, once. A resource it
/// declines is skipped and reported, rather than leaving a hole in the page
/// with no explanation (§34).
///
/// `metadata` is the document's description of itself, key to text: written
/// into the document information dictionary and an XMP stream, and onto no
/// page. Empty, it writes neither, and the file is the one an export wrote
/// before there was any to give. See `metadata.rs` for the keys.
///
/// Returns the file and whatever went wrong producing it. Never fails outright:
/// a deck with one unreadable figure should still export, and the presenter
/// should be told which figure.
pub fn export(
    scenes: &[Scene],
    setup: PageSetup,
    metadata: &BTreeMap<String, String>,
    images: &mut dyn FnMut(ResourceId) -> Option<Bitmap>,
    fonts: &mut dyn FnMut(u16) -> Option<Font>,
) -> (Vec<u8>, Vec<String>) {
    let mut writer = Writer::new();
    let mut problems = Vec::new();
    // Whatever an earlier export on this thread left behind, so that what is
    // reported at the end belongs to this document. See `object::number`.
    let _ = object::take_non_finite();

    let pages_ref = writer.reserve();

    // A page with no area is not a page. `/MediaBox [0 0 0 0]` is a rectangle
    // every reader draws nothing into, and a `NaN` page size came out as
    // `[0 0 0 0]` too, since `number` writes a non-finite value as zero — so the
    // file opened, showed blank sheets, and the export reported success. That is
    // §34's failure exactly: the wrong output, produced quietly. Refused here
    // rather than per page, because the page size is one setting for the whole
    // document and one sentence is the right number of sentences about it.
    let (page_width, page_height) = (setup.width.to_pt(), setup.height.to_pt());
    if !(page_width.is_finite() && page_height.is_finite() && page_width > 0.0 && page_height > 0.0)
    {
        problems.push(format!(
            "the page is {page_width} x {page_height} pt, which is not a page: \
             nothing was exported"
        ));
        writer.fill(pages_ref, "<< /Type /Pages /Count 0 /Kids [] >>".to_string());
        return (finish(writer, pages_ref, metadata, &mut problems), problems);
    }

    // ISO 32000-1 annex C: a reader need not take a page more than two hundred
    // inches across, and some show it cut off without a word.
    if page_width.max(page_height) > 14_400.0 {
        problems.push(format!(
            "the page is {:.0} x {:.0} inches, and some PDF readers do not show one past 200",
            page_width / 72.0,
            page_height / 72.0
        ));
    }

    // Embedded once and shared: a figure on six slides is one XObject, which is
    // the difference between a readable file and a hundred megabytes (§31).
    let mut embedded: BTreeMap<ResourceId, Ref> = BTreeMap::new();

    // Figures the caller declined, so that it is asked once and the presenter is
    // told once. Without it a figure missing from a deck that shows it on six
    // slides produced six copies of the same sentence, which buries every other
    // diagnostic beside it.
    let mut declined: BTreeSet<ResourceId> = BTreeSet::new();

    // The fonts are asked for before anything is drawn, because whether a run
    // is written as text or as outlines depends on the answer, and asking
    // mid-walk would mean the same font answering differently on two pages.
    //
    // The *object* for each is reserved later, when a page turns out to name it.
    // Reserving one here, for every font any node mentions, left an object
    // reserved and never filled whenever a font's only run was hidden in every
    // exported state (§20 makes that ordinary rather than exotic) — and an
    // unfilled reservation is a panic in the writer, so a deck whose second font
    // appeared only on a hidden annotation could not be exported at all. What a
    // page names and what a document embeds are then the same set by
    // construction, rather than by two walks agreeing.
    let mut faces: BTreeMap<u16, Font> = BTreeMap::new();
    let mut face_refs: BTreeMap<u16, Ref> = BTreeMap::new();
    for index in text_fonts(scenes) {
        if let Some(face) = fonts(index) {
            faces.insert(index, face);
        }
    }
    let mut used: BTreeMap<u16, BTreeMap<u16, String>> = BTreeMap::new();
    let mut too_deep = 0usize;

    // Every page's object number before any page is written, because a link
    // within the deck names the page it leads to, and that page can come after
    // it -- a citation on the second slide, the references on the ninth. Each
    // is filled at the end of its turn through the loop, and the loop writes
    // a page for every scene, so none is left reserved and empty.
    let page_refs: Vec<Ref> = scenes.iter().map(|_| writer.reserve()).collect();
    // Where each name a link leads to is first carried, asked once per name
    // rather than once per link: a citation repeated on every step of a slide
    // is one question.
    let mut leads: BTreeMap<stage_core::Name, Option<usize>> = BTreeMap::new();
    let mut nowhere: BTreeSet<stage_core::Name> = BTreeSet::new();
    let mut refused: BTreeSet<Box<str>> = BTreeSet::new();

    let largest = largest_drawn(scenes);

    for (index, scene) in scenes.iter().enumerate() {
        // Scoped so that the borrows this closure holds are given back before
        // the page below wants the writer again.
        let drawn = {
            let writer = &mut writer;
            let embedded = &mut embedded;
            let declined = &mut declined;
            let problems = &mut problems;
            let mut embed = |id: ResourceId| -> bool {
                if embedded.contains_key(&id) {
                    return true;
                }
                if declined.contains(&id) {
                    return false;
                }
                match images(id) {
                    // Checked rather than trusted. `write_image` divides the
                    // buffer into pixels, and a `Bitmap` whose `rgba` is shorter
                    // than its dimensions claim produces an image XObject with a
                    // stream too small for the `/Width` and `/Height` beside it —
                    // which readers render as garbage or refuse. The caller is
                    // this repository's own resource system, so this should never
                    // fire; it costs one comparison and turns a corrupt page into
                    // a sentence.
                    Some(bitmap) if usable(&bitmap) => {
                        let inches = largest.get(&id).copied().unwrap_or_default();
                        embedded.insert(id, write_image(writer, &bitmap, inches));
                        true
                    }
                    Some(bitmap) => {
                        declined.insert(id);
                        problems.push(format!(
                            "a figure says it is {}x{} but carries {} byte(s) of pixels, \
                             so it is missing from the export (resource {id:?})",
                            bitmap.width,
                            bitmap.height,
                            bitmap.rgba.len()
                        ));
                        false
                    }
                    None => {
                        declined.insert(id);
                        problems.push(format!(
                            "a figure could not be embedded and is missing from the export \
                             (resource {id:?})"
                        ));
                        false
                    }
                }
            };
            content::draw(scene, setup.height, &faces, &mut embed)
        };
        // Counted across the document and reported once below, rather than once
        // a page: a scene deep enough to hit the cap is usually every page of
        // the deck, and the same sentence forty times buries everything else
        // (the declined-figure set above exists for the same reason).
        too_deep += drawn.too_deep;
        for ((face, glyph), text) in &drawn.glyphs {
            // A glyph is recorded whether or not it stood for any characters, so
            // that it gets a width; the text is an upgrade over an earlier
            // sighting that had none. See `content::Page::glyphs`.
            let entry = used.entry(*face).or_default().entry(*glyph).or_default();
            if entry.is_empty() {
                entry.clone_from(text);
            }
        }

        let mut stream = Vec::new();
        if let Some(fill) = setup.fill {
            stream
                .extend_from_slice(content::background(fill, setup.width, setup.height).as_bytes());
        }
        stream.extend_from_slice(&drawn.stream);
        let contents = writer.add_stream("", &stream);

        // The three kinds of resource a stream on this page can name. A faded
        // group is a stream of its own with a resource dictionary of its own,
        // and it draws with the same names the page does -- `/GS0` is one
        // graphics state wherever it is written -- so the pieces are built once
        // and handed to the page and to every group alike.
        let mut states = String::new();
        if !drawn.alphas.is_empty() {
            states.push_str("/ExtGState << ");
            for ((fill, stroke), name) in &drawn.alphas {
                let _ = write!(
                    states,
                    "/{name} << /Type /ExtGState /ca {} /CA {} >> ",
                    number(f64::from(*fill) / 1000.0),
                    number(f64::from(*stroke) / 1000.0)
                );
            }
            states.push_str(">> ");
        }
        let mut figures = String::new();
        for (index, id) in drawn.images.iter().enumerate() {
            // Every one of these was embedded during the walk: the page
            // lists only figures it drew, and it draws one only when it was
            // told it could. So the dictionary and the stream cannot
            // disagree about what `/Im3` is.
            if let Some(object) = embedded.get(id) {
                let _ = write!(figures, "/Im{index} {object} ");
            }
        }
        let mut typefaces = String::new();
        if !drawn.fonts.is_empty() {
            typefaces.push_str("/Font << ");
            for (index, face) in drawn.fonts.iter().enumerate() {
                // Reserved on first use rather than up front, so that only a
                // font some page actually set gets an object — and every object
                // that exists is one the loop below will fill.
                let object = *face_refs.entry(*face).or_insert_with(|| writer.reserve());
                let _ = write!(typefaces, "/F{index} {object} ");
            }
            typefaces.push_str(">> ");
        }

        // Reserved before any is written, because a group names the groups
        // drawn inside it and those come later in the list.
        let group_refs: Vec<Ref> = drawn.groups.iter().map(|_| writer.reserve()).collect();
        // The resource dictionary for a stream that may invoke the groups from
        // `first` onward. The page may invoke any of them. A group may invoke
        // only those opened after it -- which is every group inside it, and by
        // construction never itself, so no dictionary reaches its own stream.
        let resources_from = |first: usize| {
            let mut resources = String::new();
            resources.push_str(&states);
            if !figures.is_empty() || first < group_refs.len() {
                resources.push_str("/XObject << ");
                resources.push_str(&figures);
                for (index, object) in group_refs.iter().enumerate().skip(first) {
                    let _ = write!(resources, "/Gx{index} {object} ");
                }
                resources.push_str(">> ");
            }
            resources.push_str(&typefaces);
            resources
        };
        for (index, group) in drawn.groups.iter().enumerate() {
            let [x0, y0, x1, y1] = group.bbox;
            // `/Group` with `/S /Transparency` is what makes this a group
            // rather than a macro: its contents are composited with each other
            // first, and the result with the page second. Isolated and
            // non-knockout by default, which is what an offscreen layer is.
            let dict = format!(
                "/Type /XObject /Subtype /Form /BBox [{} {} {} {}] \
                 /Group << /Type /Group /S /Transparency /CS /DeviceRGB >> \
                 /Resources << {}>>",
                number(x0),
                number(y0),
                number(x1),
                number(y1),
                resources_from(index + 1)
            );
            writer.fill_stream(group_refs[index], &dict, &group.stream);
        }
        let resources = resources_from(0);

        let mut annotations = Vec::with_capacity(drawn.links.len());
        for (rect, link) in &drawn.links {
            let action = match link {
                // The window's rule (`stage_core::link::is_openable`), because a
                // handout travels further than the talk does and a reader given
                // `file:` or `javascript:` may act on it.
                Link::Url(url) if !stage_core::link::is_openable(url) => {
                    if refused.insert(url.clone()) {
                        problems.push(format!(
                            "a link leads to `{url}`, and only http, https and mailto are \
                             followed: it is not clickable in the export"
                        ));
                    }
                    continue;
                }
                Link::Url(url) => format!("/S /URI /URI {}", uri(url.trim())),
                Link::Name(name) => {
                    // The first page carrying the name, which is the first step
                    // of the first slide carrying it: where the live
                    // presentation goes when the same link is clicked.
                    let at = *leads.entry(name.clone()).or_insert_with(|| {
                        scenes.iter().position(|scene| scene.find(name).is_some())
                    });
                    match at {
                        Some(at) => format!("/S /GoTo /D [{} /Fit]", page_refs[at]),
                        // No annotation, rather than one that goes nowhere: a
                        // reader clicking it would be told nothing. Reported
                        // once, however many pages show the link.
                        None => {
                            if nowhere.insert(name.clone()) {
                                problems.push(format!(
                                    "a link leads to {name}, and nothing in the deck is called \
                                     that: it is not clickable in the export"
                                ));
                            }
                            continue;
                        }
                    }
                }
            };
            annotations.push(link_annotation(&mut writer, *rect, &action));
        }

        let mut page = String::new();
        let _ = write!(
            page,
            "<< /Type /Page /Parent {pages_ref} /MediaBox [0 0 {} {}] \
             /Contents {contents} /Resources << {resources}>>",
            number(setup.width.to_pt()),
            number(setup.height.to_pt())
        );
        if !annotations.is_empty() {
            page.push_str(" /Annots [");
            for annotation in &annotations {
                let _ = write!(page, "{annotation} ");
            }
            page.push(']');
        }
        page.push_str(" >>");
        writer.fill(page_refs[index], page);
    }

    // Every reserved font object is filled here, and the reservations came from
    // the pages, so the two sets match. `no_glyphs` is the belt to that pair of
    // braces: should a font ever be named by a page and contribute no glyphs, it
    // still gets a complete font dictionary — a descriptor, the embedded file, an
    // empty `W` — rather than an empty one, which readers accept and then cannot
    // draw from, or nothing at all, which is a file no reader will open.
    let no_glyphs = BTreeMap::new();
    for (index, face) in &faces {
        let Some(at) = face_refs.get(index) else { continue };
        font::write(&mut writer, *at, face, used.get(index).unwrap_or(&no_glyphs));
    }

    let mut kids = String::new();
    for page in &page_refs {
        let _ = write!(kids, "{page} ");
    }
    writer.fill(pages_ref, format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", page_refs.len()));

    if too_deep > 0 {
        problems.push(format!(
            "{too_deep} group(s) nested deeper than the exporter will walk are missing \
             from the export"
        ));
    }
    // Said once for the document, because a `NaN` in a transform reaches every
    // coordinate under it and a message per coordinate would be thousands. The
    // file is still valid — the zero is what keeps it so — and this is the only
    // thing that says the geometry is not where the deck put it.
    let non_finite = object::take_non_finite();
    if non_finite > 0 {
        problems.push(format!(
            "{non_finite} coordinate(s) were not finite and were written as zero, so \
             something is drawn at the wrong place"
        ));
    }

    (finish(writer, pages_ref, metadata, &mut problems), problems)
}

/// Writes the metadata, if there is any, then the catalogue, and serialises.
///
/// The catalogue is the last object either way, so a file without metadata
/// numbers its objects exactly as one did before a deck could describe itself.
fn finish(
    mut writer: Writer,
    pages: Ref,
    metadata: &BTreeMap<String, String>,
    problems: &mut Vec<String>,
) -> Vec<u8> {
    let written = metadata::write(&mut writer, metadata, problems);
    let xmp = written.as_ref().map(|w| format!(" /Metadata {}", w.xmp)).unwrap_or_default();
    let catalogue = writer.add(format!("<< /Type /Catalog /Pages {pages}{xmp} >>"));
    writer.finish(catalogue, written.map(|w| w.info))
}

/// Whether a bitmap's buffer matches the size it claims.
///
/// `width * height * 4` bytes, computed with checked arithmetic: the
/// multiplication of two `u32`s is what overflows first on a nonsense size, and
/// an overflow that wrapped would make an absurd bitmap look exactly right.
fn usable(bitmap: &Bitmap) -> bool {
    let expected = (bitmap.width as usize)
        .checked_mul(bitmap.height as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    bitmap.width > 0 && bitmap.height > 0 && expected == Some(bitmap.rgba.len())
}

/// Every font index any text node in any scene names.
///
/// Asked of the caller up front rather than lazily, so that a font is embedded
/// once for the document and a run is written the same way on every page it
/// appears on.
///
/// This is the set of *candidates*, not the set that ends up in the file: it
/// counts hidden nodes, because whether a run is written as text depends on the
/// answer and the answer must not vary with what happens to be visible. Which
/// of them gets an object is decided later, by the pages.
fn text_fonts(scenes: &[Scene]) -> BTreeSet<u16> {
    let mut out = BTreeSet::new();
    for scene in scenes {
        for node in scene.nodes() {
            if let Some(run) = &node.text
                && !run.glyphs.is_empty()
            {
                out.insert(run.font);
            }
        }
    }
    out
}

/// The largest each picture is drawn on any page, across and down, in inches.
fn largest_drawn(scenes: &[Scene]) -> BTreeMap<ResourceId, (f64, f64)> {
    let mut out: BTreeMap<ResourceId, (f64, f64)> = BTreeMap::new();
    for scene in scenes {
        for node in scene.nodes() {
            let (NodeKind::Image(image) | NodeKind::Video(image)) = &node.kind else { continue };
            let onto = scene.world_transform(node.id);
            let across = image.size.width.to_pt() / 72.0 * onto.a.hypot(onto.b);
            let down = image.size.height.to_pt() / 72.0 * onto.c.hypot(onto.d);
            let most = out.entry(image.resource).or_default();
            *most = (most.0.max(across), most.1.max(down));
        }
    }
    out
}

/// How many pixels of a picture become one, along one side.
fn reduction(pixels: u32, inches: f64) -> u32 {
    let times = f64::from(pixels) / (inches * FINEST);
    // Drawn at no size, or at one that is not a number: left alone.
    if times.is_finite() && times >= 2.0 { (times as u32).min(pixels) } else { 1 }
}

/// A picture with every `across` by `down` pixels averaged into one, weighted
/// by how opaque they are so that nothing bleeds in from under a clear edge.
fn reduced(bitmap: &Bitmap, across: u32, down: u32) -> Bitmap {
    let (width, height) = (bitmap.width.div_ceil(across), bitmap.height.div_ceil(down));
    let stride = bitmap.width as usize * 4;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    let mut sums = vec![[0u64; 5]; width as usize];
    for rows in bitmap.rgba.chunks(stride * down as usize) {
        sums.fill([0; 5]);
        for row in rows.chunks_exact(stride) {
            for (sum, block) in sums.iter_mut().zip(row.chunks(across as usize * 4)) {
                for pixel in block.as_chunks::<4>().0 {
                    let alpha = u64::from(pixel[3]);
                    for channel in 0..3 {
                        sum[channel] += u64::from(pixel[channel]) * alpha;
                    }
                    sum[3] += alpha;
                    sum[4] += 1;
                }
            }
        }
        for [r, g, b, alpha, count] in &sums {
            let mean = |sum: &u64, over: u64| ((sum + over / 2) / over.max(1)) as u8;
            rgba.extend([mean(r, *alpha), mean(g, *alpha), mean(b, *alpha), mean(alpha, *count)]);
        }
    }
    Bitmap { width, height, rgba, jpeg: None }
}

/// Writes an image XObject, with a soft mask if it has any transparency.
///
/// `inches` is the largest it is drawn, across and down.
fn write_image(writer: &mut Writer, bitmap: &Bitmap, inches: (f64, f64)) -> Ref {
    let (across, down) = (reduction(bitmap.width, inches.0), reduction(bitmap.height, inches.1));
    let smaller = (across > 1 || down > 1).then(|| reduced(bitmap, across, down));

    // The file as it stands, unless the picture is drawn so small that its
    // reduced pixels take less room than the photograph before they are even
    // compressed.
    if let Some(jpeg) = &bitmap.jpeg
        && let Some((width, height, grey)) = stage_image::jpeg::portable(jpeg)
        && smaller.as_ref().is_none_or(|small| small.rgba.len() / 4 * 3 > jpeg.len())
    {
        let space = if grey { "DeviceGray" } else { "DeviceRGB" };
        return writer.add_plain_stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} \
                 /ColorSpace /{space} /BitsPerComponent 8 /Filter /DCTDecode"
            ),
            jpeg,
        );
    }

    let bitmap = smaller.as_ref().unwrap_or(bitmap);
    let pixels = bitmap.rgba.as_chunks::<4>().0;
    let transparent = pixels.iter().any(|pixel| pixel[3] != 255);
    let grey = pixels.iter().all(|[r, g, b, _]| r == g && g == b);

    // The mask has to exist before the image can name it.
    let mask = transparent.then(|| {
        let alpha: Vec<u8> = pixels.iter().map(|pixel| pixel[3]).collect();
        write_samples(writer, bitmap, 1, &alpha, "")
    });
    let extra = mask.map_or_else(String::new, |mask| format!(" /SMask {mask}"));
    if grey {
        let samples: Vec<u8> = pixels.iter().map(|pixel| pixel[0]).collect();
        write_samples(writer, bitmap, 1, &samples, &extra)
    } else {
        let samples: Vec<u8> = pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]).collect();
        write_samples(writer, bitmap, 3, &samples, &extra)
    }
}

/// Writes one plane of samples, of one channel or three, as an image XObject.
fn write_samples(
    writer: &mut Writer,
    bitmap: &Bitmap,
    channels: usize,
    samples: &[u8],
    extra: &str,
) -> Ref {
    let (width, height) = (bitmap.width, bitmap.height);
    let space = if channels == 1 { "DeviceGray" } else { "DeviceRGB" };
    let filtered = stage_image::png::filter_rows(samples, width as usize * channels, channels);
    writer.add_deflated_stream(
        &format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height {height} \
             /ColorSpace /{space} /BitsPerComponent 8{extra} /DecodeParms << /Predictor 15 \
             /Colors {channels} /BitsPerComponent 8 /Columns {width} >>"
        ),
        &filtered,
    )
}

/// Writes a link annotation over a rectangle (§13, §56).
///
/// `action` is the inside of the action dictionary: `/S /URI` and the URL for a
/// link out of the deck, the URL put through [`object::uri`] rather than
/// written as it stands (a `/URI` is ASCII, and a reader handed anything else
/// guesses), or `/S /GoTo` and the page for a link within it.
fn link_annotation(writer: &mut Writer, rect: Rect, action: &str) -> Ref {
    writer.add(format!(
        "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] \
         /A << /Type /Action {action} >> >>",
        number(rect.x0),
        number(rect.y0),
        number(rect.x1),
        number(rect.y1),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stage_core::{FillRule, Paint, Path, Point, Rect as GeomRect, Size, Transform};
    use stage_scene::{Image, Shape};

    fn setup() -> PageSetup {
        PageSetup { width: Abs::inches(16.0), height: Abs::inches(9.0), fill: Some(Color::BLACK) }
    }

    /// No font can be embedded, so every run stays outlines - which is what
    /// these tests are about.
    fn no_fonts(_: u16) -> Option<Font> {
        None
    }

    fn no_images(_: ResourceId) -> Option<Bitmap> {
        None
    }

    fn text_of(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// A face whose numbers are made up but consistent: 1000 units per em, so a
    /// width in font units is already a width in thousandths.
    fn a_face() -> Font {
        Font {
            data: b"not a real font, but it is what gets embedded".to_vec(),
            name: "Test-Regular".to_string(),
            units_per_em: 1000,
            ascender: 800,
            descender: -200,
            cap_height: 700,
            bounding_box: [-100, -200, 1000, 900],
            italic_angle: 0.0,
            fixed_pitch: false,
            postscript: false,
            advances: vec![500; 128],
        }
    }

    /// One word, as layout leaves it: a group carrying the run, with the glyph
    /// outlines beneath it as children.
    fn a_word(scene: &mut Scene) -> stage_core::NodeId {
        a_word_in(scene, 0)
    }

    /// The same, in a nominated font, for the tests that need two of them.
    fn a_word_in(scene: &mut Scene, font: u16) -> stage_core::NodeId {
        let group = scene.add_group(None);
        for (index, glyph) in [3u16, 4, 5].iter().enumerate() {
            let mut builder = Path::builder();
            builder
                .move_to(Point::new(Abs::ZERO, Abs::ZERO))
                .line_to(Point::new(Abs::pt(4.0), Abs::ZERO))
                .line_to(Point::new(Abs::pt(4.0), Abs::pt(-8.0)))
                .close();
            let path = builder.finish();
            let node =
                scene.add_shape(Some(group), Shape::filled(path, Paint::solid(Color::WHITE)));
            scene.set_transform(node, Transform::translate(Abs::pt(index as f64 * 5.0), Abs::ZERO));
            let _ = glyph;
        }
        scene.set_text(
            group,
            stage_scene::TextRun {
                text: "abc".to_string(),
                font,
                size: 10.0,
                fill: Color::WHITE,
                glyphs: vec![
                    stage_scene::PlacedGlyph { glyph: 3, x: 0.0, cluster: 0 },
                    stage_scene::PlacedGlyph { glyph: 4, x: 5.0, cluster: 1 },
                    stage_scene::PlacedGlyph { glyph: 5, x: 10.0, cluster: 2 },
                ],
            },
        );
        group
    }

    #[test]
    fn a_run_whose_font_can_be_embedded_is_set_as_text() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let mut fonts = |_: u16| Some(a_face());
        let (bytes, _) = exported(&[scene], &mut no_images, &mut fonts);

        let file = text_of(&bytes);
        assert!(file.contains("/Subtype /Type0"), "a composite font: {file}");
        assert!(file.contains("/Encoding /Identity-H"));
        assert!(file.contains("/CIDToGIDMap /Identity"));
        assert!(file.contains("/F0 "), "named in the page resources");

        let drawn = streams(&bytes);
        assert!(drawn.contains("BT"), "a text object: {drawn}");
        assert!(drawn.contains("<000300040005>"), "the glyph ids, in order: {drawn}");
        assert!(drawn.contains("1 0 0 -1 0 0 Tm"), "flipped back from the page's y-down: {drawn}");
    }

    #[test]
    fn setting_a_run_as_text_does_not_also_draw_its_outlines() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let mut fonts = |_: u16| Some(a_face());
        let drawn = streams(&exported(&[scene], &mut no_images, &mut fonts).0);
        // The outlines are the same glyphs a second time, drawn over the font's
        // own. `l` is the line-to that every one of them ends with, and the
        // fallback case below proves it is there when they are drawn.
        assert!(
            !drawn.contains(
                " l
"
            ),
            "no glyph outline was constructed: {drawn}"
        );
    }

    #[test]
    fn a_run_whose_font_cannot_be_embedded_stays_outlines() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let (bytes, _) = exported(&[scene], &mut no_images, &mut no_fonts);
        let file = text_of(&bytes);
        assert!(!file.contains("/Subtype /Type0"), "no font was embedded");
        let drawn = streams(&bytes);
        assert!(!drawn.contains("BT"), "and nothing was set as text: {drawn}");
        assert!(
            drawn.contains(
                " c
"
            ) || drawn.contains(
                " l
"
            ),
            "the outlines are there"
        );
    }

    #[test]
    fn only_the_glyphs_that_were_used_get_widths() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let mut fonts = |_: u16| Some(a_face());
        let file = text_of(&exported(&[scene], &mut no_images, &mut fonts).0);
        assert!(file.contains("/W [ 3 [500 500 500] ]"), "{file}");
    }

    #[test]
    fn the_characters_are_recoverable_from_the_file() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let mut fonts = |_: u16| Some(a_face());
        let bytes = exported(&[scene], &mut no_images, &mut fonts).0;
        assert!(text_of(&bytes).contains("/ToUnicode"), "the map is referenced");
        let cmap = streams(&bytes);
        assert!(cmap.contains("<0003> <0061>"), "glyph 3 stood for `a`: {cmap}");
        assert!(cmap.contains("<0005> <0063>"), "glyph 5 stood for `c`: {cmap}");
    }

    /// The other embedding (ADR-0008), and the one mathematics goes through.
    /// The driver reaches it for any PostScript-flavoured font, having first
    /// converted the name-keyed `CFF ` table to a CID-keyed one — Ghostscript
    /// mis-resolves the CIDs of a name-keyed CFF however correctly the wrapper
    /// is written, which is what the conversion exists for. What is pinned here
    /// is the wrapper: the pair of dictionaries, and the keys that must *not*
    /// appear in them.
    #[test]
    fn a_postscript_font_gets_the_other_pair_of_dictionaries() {
        let mut scene = Scene::new();
        a_word(&mut scene);
        let mut fonts = |_: u16| Some(Font { postscript: true, ..a_face() });
        let file = text_of(&exported(&[scene], &mut no_images, &mut fonts).0);

        assert!(file.contains("/Subtype /CIDFontType0"), "{file}");
        assert!(file.contains("/FontFile3"), "not FontFile2: {file}");
        // A bare CID-keyed CFF table, not a whole SFNT container.
        assert!(file.contains("/Subtype /CIDFontType0C"));
        assert!(!file.contains("/Subtype /OpenType"));
        // `CIDToGIDMap` belongs to CIDFontType2 alone, and `Length1` to the
        // formats that carry their length outside the stream.
        assert!(!file.contains("/CIDToGIDMap"), "{file}");
        assert!(!file.contains("/Length1"), "{file}");
    }

    #[test]
    fn one_font_serves_every_page_that_uses_it() {
        let scenes: Vec<Scene> = (0..3)
            .map(|_| {
                let mut scene = Scene::new();
                a_word(&mut scene);
                scene
            })
            .collect();
        let mut asked = 0;
        let mut fonts = |_: u16| {
            asked += 1;
            Some(a_face())
        };
        let file = text_of(&exported(&scenes, &mut no_images, &mut fonts).0);
        assert_eq!(asked, 1, "the caller is asked for a face once, not once a page");
        assert_eq!(file.matches("/Subtype /Type0").count(), 1);
    }

    #[test]
    fn a_font_used_only_by_hidden_text_still_exports() {
        // States hide things (§20), so a second font whose only run is hidden
        // in every exported state is ordinary rather than exotic: an aside in
        // italics that this step does not show yet. Reserving an object for
        // every font any *node* mentioned left that one reserved and never
        // filled, and an unfilled reservation is a panic in the writer — so the
        // deck could not be exported at all, and the message named an object
        // number rather than a font.
        let mut scene = Scene::new();
        a_word_in(&mut scene, 0);
        let hidden = a_word_in(&mut scene, 1);
        scene.set_visible(hidden, false);

        let mut fonts = |index: u16| Some(Font { name: format!("Test-{index}"), ..a_face() });
        let (bytes, problems) = exported(&[scene], &mut no_images, &mut fonts);

        assert!(problems.is_empty(), "{problems:?}");
        assert_well_formed(&bytes);
        let file = text_of(&bytes);
        assert_eq!(file.matches("/Subtype /Type0").count(), 1, "one font embedded: {file}");
        assert!(file.contains("/Test-0"), "and it is the one that drew: {file}");
        assert!(!file.contains("/Test-1"), "the hidden run's font is not in the file: {file}");
    }

    #[test]
    fn a_combining_mark_gets_a_width_though_it_stands_for_no_characters() {
        // `/W` used to be recorded only for glyphs that got `ToUnicode` text,
        // and a mark deliberately gets none — copying "é" out should not yield
        // "ee". So the mark fell back to the default width of a full em while
        // the exporter's own pen advanced by its real zero, and everything
        // after a decomposed accent sat an em to the right of where the slide
        // had it. The same held for every non-first glyph of any cluster, which
        // is most of an RTL run.
        let mut face = a_face();
        face.advances[MARK as usize] = 0;

        let mut scene = Scene::new();
        // "e" + U+0301, then "f". U+0301 is two bytes, so `f` is at offset 3.
        a_run(&mut scene, "e\u{301}f", &[(BASE, 0.0, 0), (MARK, 0.0, 0), (NEXT, 5.0, 3)]);
        let mut fonts = |_: u16| Some(face.clone());
        let (bytes, _) = exported(&[scene], &mut no_images, &mut fonts);

        let file = text_of(&bytes);
        assert!(file.contains("/W [ 20 [500 500] 90 [0] ]"), "the mark has a width: {file}");
        // And the two halves of the file agree: replaying the displacements
        // against the widths the file itself declares puts every glyph where
        // layout put it. Only a check that reads *both* halves can say so — the
        // displacements are written against the exporter's pen, so a width the
        // file omits is a disagreement neither half can see alone.
        assert_eq!(replayed_positions(&bytes, 10.0), vec![0.0, 0.0, 5.0]);
    }

    /// Glyph ids for the test above: a base, a zero-width mark on it, and the
    /// letter after, whose position is what goes wrong.
    const BASE: u16 = 20;
    const NEXT: u16 = 21;
    const MARK: u16 = 90;

    #[test]
    fn a_declined_figure_leaves_no_operator_naming_it() {
        // The stream used to invoke `/Im0` whatever the caller answered, while
        // the resource dictionary listed only what was embedded. A page naming
        // a resource it does not offer is malformed rather than merely
        // incomplete, and readers differ on whether they recover: the ones that
        // do not lose the rest of the stream, so a single missing figure took
        // the whole slide with it.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        square(&mut scene, 0.0, Color::WHITE);
        scene.add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));

        let (bytes, problems) = exported(&[scene], &mut no_images, &mut no_fonts);
        assert_eq!(problems.len(), 1, "{problems:?}");
        let ops = streams(&bytes);
        assert!(!ops.contains(" Do"), "no XObject is invoked: {ops}");
        assert!(!text_of(&bytes).contains("/XObject"), "and none is offered");
        assert!(ops.contains("1 1 1 rg"), "the rest of the page is still drawn: {ops}");
        assert_well_formed(&bytes);
    }

    #[test]
    fn a_declined_figure_is_reported_once_however_many_pages_show_it() {
        // A figure on six slides produced six copies of one sentence, which
        // buries every other diagnostic beside it (§34 wants a useful message,
        // and six of the same message is less useful than one).
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let scenes: Vec<Scene> = (0..4)
            .map(|_| {
                let mut scene = Scene::new();
                scene
                    .add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
                scene
            })
            .collect();
        let mut asked = 0;
        let mut images = |_: ResourceId| -> Option<Bitmap> {
            asked += 1;
            None
        };
        let (_, problems) = exported(&scenes, &mut images, &mut no_fonts);
        assert_eq!(asked, 1, "the caller is asked once, not once a page");
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn an_even_odd_clip_uses_the_even_odd_operator() {
        // Two same-wound rectangles, one inside the other: a filled square
        // under the non-zero rule and a frame under even-odd. Hard-coding `W`
        // exported the square, so the page quietly filled in a hole the slide
        // had — the kind of wrongness that has no symptom except being wrong.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        let mut builder = Path::builder();
        for inset in [0.0, 5.0] {
            let size = 40.0 - inset * 2.0;
            builder
                .move_to(Point::new(Abs::pt(inset), Abs::pt(inset)))
                .line_to(Point::new(Abs::pt(inset + size), Abs::pt(inset)))
                .line_to(Point::new(Abs::pt(inset + size), Abs::pt(inset + size)))
                .line_to(Point::new(Abs::pt(inset), Abs::pt(inset + size)))
                .close();
        }
        scene.set_clip_with_rule(group, builder.finish(), FillRule::EvenOdd);
        square_in(&mut scene, Some(group), 0.0, Color::WHITE);

        let ops = streams(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(ops.contains("W* n"), "{ops}");
    }

    /// A bare run: the group and its `TextRun`, with no outlines beneath it.
    ///
    /// Enough for the tests about what the *font* half of the file says, where
    /// the outlines are never drawn because a font was always supplied.
    fn a_run(scene: &mut Scene, text: &str, glyphs: &[(u16, f64, u32)]) -> stage_core::NodeId {
        let group = scene.add_group(None);
        scene.set_text(
            group,
            stage_scene::TextRun {
                text: text.to_string(),
                font: 0,
                size: 10.0,
                fill: Color::WHITE,
                glyphs: glyphs
                    .iter()
                    .map(|&(glyph, x, cluster)| stage_scene::PlacedGlyph { glyph, x, cluster })
                    .collect(),
            },
        );
        group
    }

    /// `export`, with the structural check every test of it should make.
    ///
    /// A wrapper rather than a line at the end of each test, because "each test"
    /// was the version that did not work: [`assert_well_formed`] was reached by
    /// two of the tests in this file, so a fault in the container — an offset
    /// out by a byte, a `/Length` that disagreed with its stream — would have
    /// been caught by whichever two happened to exercise it, and by nothing
    /// else. Going through one door means a test cannot forget.
    fn exported(
        scenes: &[Scene],
        images: &mut dyn FnMut(ResourceId) -> Option<Bitmap>,
        fonts: &mut dyn FnMut(u16) -> Option<Font>,
    ) -> (Vec<u8>, Vec<String>) {
        let out = export(scenes, setup(), &BTreeMap::new(), images, fonts);
        assert_well_formed(&out.0);
        out
    }

    /// Checks what a reader needs before it can read anything else: a header, a
    /// trailer, a cross-reference entry landing on each object, entries of the
    /// fixed width the format requires, a `/Size` that agrees with the table,
    /// and a `/Length` on every stream that agrees with the bytes after it.
    ///
    /// The whole class of fault where an object is written and not accounted
    /// for, or accounted for and not written, shows up here and nowhere else.
    ///
    /// Offsets are read out of the table as text but applied to the *bytes*: the
    /// header carries a binary comment that is deliberately not valid UTF-8, and
    /// a lossy conversion would move everything after it.
    fn assert_well_formed(bytes: &[u8]) {
        let whole = text_of(bytes);
        assert!(whole.starts_with("%PDF-1.7"), "a header");
        assert!(whole.ends_with("%%EOF\n"), "a trailer");

        let table = find(bytes, "xref\n0 ").expect("a cross-reference table");
        let tail = String::from_utf8_lossy(&bytes[table..]).into_owned();
        let mut lines = tail.lines();
        assert_eq!(lines.next(), Some("xref"));
        let header = lines.next().expect("a subsection header");
        let count: usize = header
            .split_whitespace()
            .nth(1)
            .and_then(|count| count.parse().ok())
            .expect("a subsection header");
        lines.next().expect("the free object");
        for number in 1..count {
            let offset: usize = lines
                .next()
                .and_then(|entry| entry.split_whitespace().next())
                .and_then(|offset| offset.parse().ok())
                .unwrap_or_else(|| panic!("an entry for object {number}"));
            assert_eq!(
                find(&bytes[offset..], &format!("{number} 0 obj")),
                Some(0),
                "the entry for object {number} must land on it"
            );
        }

        // Clause 7.5.4: every entry is exactly twenty bytes. Readers are
        // entitled to seek `20 * n` into the table rather than parsing lines, so
        // a nineteen-byte entry is a file that opens in some readers and not in
        // others — the worst possible kind of wrong.
        let entries = table + "xref\n".len() + header.len() + 1;
        let after = entries + count * 20;
        assert!(after <= bytes.len(), "the table claims {count} entries the file has no room for");
        assert_eq!(
            find(&bytes[after..], "trailer"),
            Some(0),
            "the cross-reference entries must be twenty bytes each"
        );

        // And the trailer's `/Size` is one more than the highest object number,
        // which is the count the table declares. A `/Size` that is too small
        // makes a reader ignore the objects past it.
        assert!(
            whole.contains(&format!("/Size {count} ")),
            "the trailer must declare /Size {count}"
        );

        assert_stream_lengths(bytes);
    }

    /// Every stream's `/Length` matches the bytes between `stream` and
    /// `endstream`.
    ///
    /// A reader uses `/Length` to find the end of the data rather than searching
    /// for the keyword, so a length that is one too many swallows the newline
    /// and one too few truncates the last operator — neither of which any other
    /// check here would see.
    fn assert_stream_lengths(bytes: &[u8]) {
        let mut at = 0;
        while let Some(start) = find(&bytes[at..], "stream\n") {
            let head = at + start;
            let body = head + "stream\n".len();
            let dict_start = bytes[..head].windows(2).rposition(|w| w == b"<<").unwrap_or(0);
            let dict = String::from_utf8_lossy(&bytes[dict_start..head]).into_owned();
            // `/Length`, not `/Length1`: an embedded TrueType font carries both,
            // and taking the first match read the *font's* uncompressed size as
            // the stream's length. A key ends where the name ends, so the test
            // is what follows it.
            let declared: usize = dict
                .match_indices("/Length")
                .map(|(at, key)| &dict[at + key.len()..])
                .find(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("a stream with no /Length: {dict}"));
            assert_eq!(
                find(&bytes[body + declared..], "\nendstream"),
                Some(0),
                "a stream's /Length of {declared} does not reach its endstream"
            );
            at = body + declared + "\nendstream".len();
        }
    }

    /// Where a reader would put each glyph: the `TJ` displacements replayed
    /// against the widths the file declares, relative to the first glyph.
    fn replayed_positions(bytes: &[u8], size: f64) -> Vec<f64> {
        let widths = declared_widths(&text_of(bytes));
        let ops = streams(bytes);
        let end = ops.find("] TJ").expect("a TJ array");
        let start = ops[..end].rfind('[').expect("its opening bracket");

        let mut pen = 0.0;
        let mut out = Vec::new();
        let mut chars = ops[start + 1..end].chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '<' => {
                    let mut hex = String::new();
                    for d in chars.by_ref() {
                        if d == '>' {
                            break;
                        }
                        hex.push(d);
                    }
                    // Identity-H: two bytes, four hex digits, one glyph.
                    for id in hex.as_bytes().chunks(4) {
                        let text = std::str::from_utf8(id).expect("hex is ascii");
                        let glyph = u16::from_str_radix(text, 16).expect("a glyph id");
                        out.push(pen);
                        pen += widths.get(&glyph).copied().unwrap_or(1000.0) / 1000.0 * size;
                    }
                }
                '-' | '0'..='9' => {
                    let mut token = String::from(c);
                    while let Some(&d) = chars.peek() {
                        if d.is_ascii_digit() || d == '.' {
                            token.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    // A displacement moves the pen back, which is why a glyph
                    // that layout put further along is written negative.
                    pen -= token.parse::<f64>().expect("a displacement") / 1000.0 * size;
                }
                _ => {}
            }
        }
        out
    }

    /// The `W` array read back: glyph id to width in thousandths.
    fn declared_widths(file: &str) -> BTreeMap<u16, f64> {
        let start = file.find("/W [").expect("a W array") + "/W [".len();
        let mut depth = 0usize;
        let mut end = file.len();
        for (index, c) in file[start..].char_indices() {
            match c {
                '[' => depth += 1,
                ']' if depth == 0 => {
                    end = start + index;
                    break;
                }
                ']' => depth -= 1,
                _ => {}
            }
        }

        let body = file[start..end].replace('[', " [ ").replace(']', " ] ");
        let mut tokens = body.split_whitespace();
        let mut out = BTreeMap::new();
        while let Some(first) = tokens.next() {
            let first: u16 = first.parse().expect("a glyph id");
            assert_eq!(tokens.next(), Some("["), "a run opens with a bracket");
            // A run is `first [w w w]`, the widths belonging to consecutive
            // glyph ids from `first` — which is the whole reason the array is
            // written in runs.
            for (glyph, token) in (first..).zip(tokens.by_ref()) {
                if token == "]" {
                    break;
                }
                out.insert(glyph, token.parse().expect("a width"));
            }
        }
        out
    }

    /// Every stream in the file, inflated where it was deflated.
    ///
    /// The content streams are compressed, so a test that grepped the raw file
    /// for `rg` or `cm` would be testing the compressor. Reading them back is
    /// also the only check that what was written can be read at all.
    fn streams(bytes: &[u8]) -> String {
        let mut out = String::new();
        let mut at = 0;
        while let Some(start) = find(&bytes[at..], "stream\n") {
            let head = at + start;
            let body = head + "stream\n".len();
            let Some(end) = find(&bytes[body..], "\nendstream") else { break };
            let data = &bytes[body..body + end];

            // The dictionary is the object just before this stream keyword.
            let dict_start = bytes[..head].windows(2).rposition(|w| w == b"<<").unwrap_or(0);
            let dict = String::from_utf8_lossy(&bytes[dict_start..head]).into_owned();
            if dict.contains("/FlateDecode") {
                let inflated = stage_image::inflate::zlib_decompress(data, 1 << 26)
                    .expect("a stream this crate wrote must be readable");
                out.push_str(&String::from_utf8_lossy(&inflated));
            } else {
                out.push_str(&String::from_utf8_lossy(data));
            }
            out.push('\n');
            // Past the `endstream` keyword, not merely past the data: `stream`
            // is a substring of `endstream`, so stopping short makes the next
            // search match the tail of this one and try to inflate whatever
            // follows it.
            at = body
                + end
                + "
endstream"
                    .len();
        }
        out
    }

    fn find(haystack: &[u8], needle: &str) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle.as_bytes())
    }

    fn square_in(
        scene: &mut Scene,
        parent: Option<stage_core::NodeId>,
        at: f64,
        colour: Color,
    ) -> stage_core::NodeId {
        let rect = GeomRect::from_origin_size(
            Point::new(Abs::pt(at), Abs::pt(at)),
            Size::new(Abs::pt(50.0), Abs::pt(50.0)),
        );
        scene.add_shape(parent, Shape::filled(Path::rect(rect), Paint::solid(colour)))
    }

    fn square(scene: &mut Scene, at: f64, colour: Color) -> stage_core::NodeId {
        square_in(scene, None, at, colour)
    }

    #[test]
    fn an_empty_deck_is_still_a_readable_file() {
        // §34: never crash on something a diagnostic would cover. A deck with
        // no slides is a legitimate thing to export while writing one.
        let (bytes, problems) = exported(&[], &mut no_images, &mut no_fonts);
        let text = text_of(&bytes);
        assert!(text.starts_with("%PDF-1.7"));
        assert!(text.contains("/Type /Catalog"));
        assert!(text.contains("/Count 0"));
        assert!(text.ends_with("%%EOF\n"));
        assert!(problems.is_empty());
    }

    #[test]
    fn one_page_per_scene_in_order() {
        // §56: slide ordering. A deck that exports its slides shuffled is worse
        // than one that does not export.
        let scenes: Vec<Scene> = (0..3)
            .map(|i| {
                let mut scene = Scene::new();
                square(&mut scene, f64::from(i) * 10.0, Color::WHITE);
                scene
            })
            .collect();
        let (bytes, _) = exported(&scenes, &mut no_images, &mut no_fonts);
        let text = text_of(&bytes);
        assert_eq!(text.matches("/Type /Page\n").count() + text.matches("/Type /Page ").count(), 3);
        assert!(text.contains("/Count 3"));
    }

    #[test]
    fn the_page_is_the_size_the_deck_says() {
        // §4.1 and §32: a logical page in points, not pixels.
        let (bytes, _) = exported(&[Scene::new()], &mut no_images, &mut no_fonts);
        assert!(text_of(&bytes).contains("/MediaBox [0 0 1152 648]"));
    }

    #[test]
    fn a_filled_path_exports_as_a_vector() {
        // §27: static objects export as vectors whenever possible. A page that
        // contained a rasterised square would say nothing about `re` or `f`.
        let mut scene = Scene::new();
        square(&mut scene, 100.0, Color::WHITE);
        let (bytes, _) = exported(&[scene], &mut no_images, &mut no_fonts);
        let ops = streams(&bytes);
        assert!(ops.contains(" m\n"), "a path was constructed: {ops}");
        assert!(ops.contains("f\n"), "and filled");
        assert!(ops.contains("1 1 1 rg"), "in the colour asked for");
    }

    #[test]
    fn a_transparent_shape_gets_a_graphics_state_rather_than_a_paler_colour() {
        // Faking alpha by lightening the colour would be wrong over anything
        // that is not the page background, which is most of a slide.
        let mut scene = Scene::new();
        let rect = GeomRect::from_origin_size(Point::ZERO, Size::new(Abs::pt(10.0), Abs::pt(10.0)));
        scene
            .add_shape(None, Shape::filled(Path::rect(rect), Paint::solid(Color::WHITE.fade(0.5))));
        let bytes = exported(&[scene], &mut no_images, &mut no_fonts).0;
        let text = text_of(&bytes);
        assert!(text.contains("/ExtGState"));
        assert!(text.contains("/ca 0.5"));
        assert!(streams(&bytes).contains("1 1 1 rg"), "the colour itself is unchanged");
    }

    #[test]
    fn an_opaque_shape_needs_no_graphics_state() {
        // Which is the overwhelming majority of nodes.
        let mut scene = Scene::new();
        square(&mut scene, 10.0, Color::WHITE);
        let text = text_of(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(!text.contains("/ExtGState"));
    }

    #[test]
    fn a_link_becomes_an_annotation_over_what_it_covers() {
        // §13 and §56. This is the half of links that a PDF has to carry, and
        // the reference decks have several per deck.
        let mut scene = Scene::new();
        let id = square(&mut scene, 100.0, Color::WHITE);
        scene.set_link(id, "https://example.org/paper");
        let text = text_of(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(text.contains("/Subtype /Link"));
        assert!(text.contains("/URI (https://example.org/paper)"));
        assert!(text.contains("/Annots ["));
    }

    #[test]
    fn a_link_the_window_would_refuse_is_not_in_the_handout_either() {
        for url in ["file:///C:/Windows/System32/cmd.exe", "javascript:alert(1)", "smb://a/b"] {
            let mut scene = Scene::new();
            let id = square(&mut scene, 100.0, Color::WHITE);
            scene.set_link(id, url);
            let (bytes, problems) =
                exported(&[scene.clone(), scene], &mut no_images, &mut no_fonts);
            let text = text_of(&bytes);
            assert!(!text.contains("/Subtype /Link"), "{url}: {text}");
            assert_eq!(problems.len(), 1, "said once: {problems:?}");
            assert!(problems[0].contains(url), "{}", problems[0]);
        }
    }

    /// Three pages: a citation on the first, a page of something else, and the
    /// entry it cites on the third.
    fn a_citation_and_its_entry(cited: &str) -> Vec<Scene> {
        let mut citing = Scene::new();
        let id = square(&mut citing, 100.0, Color::WHITE);
        citing.set_link(id, stage_core::Name::new(cited).expect("a name"));
        let mut between = Scene::new();
        square(&mut between, 100.0, Color::WHITE);
        let mut references = Scene::new();
        let entry = square(&mut references, 100.0, Color::WHITE);
        references.set_name(entry, stage_core::Name::new("references").expect("a name"));
        vec![citing, between, references]
    }

    /// The page objects, in page order, as the page tree lists them.
    fn kids(text: &str) -> Vec<String> {
        let at = text.find("/Kids [").expect("a page tree") + "/Kids [".len();
        let list = &text[at..at + text[at..].find(']').expect("the end of the list")];
        list.split(" R")
            .map(str::trim)
            .filter(|kid| !kid.is_empty())
            .map(|kid| format!("{kid} R"))
            .collect()
    }

    #[test]
    fn a_link_within_the_deck_jumps_to_the_page_that_carries_the_name() {
        // §13. A handout is read without the runtime, so a citation that only
        // worked in the live presentation would be one that does not work for
        // most of the people who ever click it. And the page it leads to comes
        // after it, which is the ordinary case and the one that needs every
        // page's object number before the first page is written.
        let (bytes, problems) =
            exported(&a_citation_and_its_entry("references"), &mut no_images, &mut no_fonts);
        let text = text_of(&bytes);
        assert!(problems.is_empty(), "{problems:?}");
        let pages = kids(&text);
        assert_eq!(pages.len(), 3, "{pages:?}");
        assert!(
            text.contains(&format!("/S /GoTo /D [{} /Fit]", pages[2])),
            "the link should lead to the third page, {}: {text}",
            pages[2]
        );
        assert!(!text.contains("/URI"), "a link within the deck is not a URL");
    }

    #[test]
    fn a_link_to_a_name_nothing_carries_is_reported_once_and_left_out() {
        // An annotation that leads nowhere would be clicked and say nothing,
        // which is the failure a missing annotation at least does not pretend
        // otherwise about. Once, however many pages show the citation: a
        // slide with five steps is five pages and one mistake.
        let mut scenes = a_citation_and_its_entry("refernces");
        scenes.insert(1, scenes[0].clone());
        let (bytes, problems) = exported(&scenes, &mut no_images, &mut no_fonts);
        let text = text_of(&bytes);
        assert!(!text.contains("/Subtype /Link"), "{text}");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("<refernces>"), "{}", problems[0]);
    }

    #[test]
    fn a_links_rectangle_is_in_page_coordinates() {
        // A scene is y-down from the top; a page is y-up from the bottom. An
        // annotation placed without the flip sits on the opposite side of the
        // slide, which is invisible in the file and obvious to a reader.
        let mut scene = Scene::new();
        // A square 100pt from the top of a 648pt page: the annotation should
        // run from 498 to 548 up from the bottom.
        let id = square(&mut scene, 100.0, Color::WHITE);
        scene.set_link(id, "https://example.org");
        let text = text_of(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(text.contains("/Rect [100 498 150 548]"), "{text}");
    }

    #[test]
    fn a_link_stops_at_the_window_it_is_seen_through() {
        // §19b pans a figure under a fixed window. The half that has left the
        // window is not on the page to be clicked, and the annotation used to
        // cover it anyway -- from the node's whole bounds, where the runtime
        // tests a click against the clipped ones.
        let mut scene = Scene::new();
        let window = scene.add_group(None);
        scene.set_clip(
            window,
            Path::rect(GeomRect::from_origin_size(
                Point::new(Abs::pt(100.0), Abs::pt(100.0)),
                Size::new(Abs::pt(20.0), Abs::pt(50.0)),
            )),
        );
        let id = square_in(&mut scene, Some(window), 100.0, Color::WHITE);
        scene.set_link(id, "https://example.org");
        let text = text_of(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(text.contains("/Rect [100 498 120 548]"), "{text}");
    }

    #[test]
    fn a_link_does_not_cover_what_a_step_has_hidden() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_link(group, "https://example.org");
        square_in(&mut scene, Some(group), 100.0, Color::WHITE);
        let later = square_in(&mut scene, Some(group), 300.0, Color::WHITE);
        scene.set_visible(later, false);
        let text = text_of(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(text.contains("/Rect [100 498 150 548]"), "{text}");
    }

    /// The dictionary of the form XObject a page invokes as `/Gx{index}`.
    ///
    /// Found through the page's own resources, so the test reads the file the
    /// way a reader would rather than assuming which object number a group
    /// landed on.
    fn group_dictionary(file: &str, index: usize) -> String {
        let named = format!("/Gx{index} ");
        let at = file.find(&named).unwrap_or_else(|| panic!("nothing names /Gx{index}: {file}"));
        let object: usize = file[at + named.len()..]
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .expect("an object number");
        let start = file.find(&format!("\n{object} 0 obj\n")).expect("the object");
        let end = file[start..].find("stream\n").expect("a stream") + start;
        file[start..end].to_string()
    }

    #[test]
    fn a_faded_group_of_several_things_fades_as_one() {
        // The §12 stack, dimmed by a step: a figure with a panel over it, in a
        // group at half strength. On screen the panel hides the figure and the
        // pair fades together. Exported a leaf at a time, each at half, the
        // figure shows *through* the panel -- a page that says something the
        // presenter never showed.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        square_in(&mut scene, Some(group), 100.0, Color::rgb(255, 0, 0));
        square_in(&mut scene, Some(group), 120.0, Color::BLACK);
        let (bytes, problems) = exported(&[scene], &mut no_images, &mut no_fonts);
        assert!(problems.is_empty(), "{problems:?}");

        let file = text_of(&bytes);
        let form = group_dictionary(&file, 0);
        assert!(form.contains("/Subtype /Form"), "{form}");
        assert!(form.contains("/S /Transparency"), "a group, not a macro: {form}");
        // The two squares run from 100 to 170 each way; a point of slack.
        assert!(form.contains("/BBox [99 99 171 171]"), "{form}");
        assert!(!form.contains("/Gx0"), "a group must not offer itself as a resource: {form}");

        let drawn = streams(&bytes);
        assert!(drawn.contains("/Gx0 Do"), "painted once, as a unit: {drawn}");
        assert!(file.contains("/ca 0.5"), "at the group's opacity");
        assert_eq!(
            drawn.matches(" gs\n").count(),
            1,
            "and that is the only alpha anywhere: the squares inside are at full strength\n{drawn}"
        );
        // Both squares are in the file, in the order they are drawn.
        let red = drawn.find("1 0 0 rg").expect("the figure");
        let black = drawn.find("0 0 0 rg\n100 100").or(drawn.find("0 0 0 rg\n120 120"));
        assert!(black.is_some_and(|black| black > red), "{drawn}");
    }

    /// One page of a PDF as poppler draws it, at a point to the pixel: width,
    /// height and RGB rows. `None` when `pdftoppm` is not installed.
    ///
    /// An independent reader, because everything else in this file checks what
    /// was *written* and a transparency group is a claim about what a reader
    /// will *do* with it. `stage`'s own PDF comparison goes through the same
    /// tool for the same reason.
    fn through_poppler(bytes: &[u8], stem: &str) -> Option<(usize, usize, Vec<u8>)> {
        let dir = std::env::temp_dir().join(format!("stage-export-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let pdf = dir.join(format!("{stem}.pdf"));
        std::fs::write(&pdf, bytes).expect("the file");
        let out = dir.join(stem);
        let ran = std::process::Command::new("pdftoppm")
            .args(["-r", "72", "-f", "1", "-l", "1", "-singlefile"])
            .arg(&pdf)
            .arg(&out)
            .output()
            .ok()?;
        assert!(
            ran.status.success(),
            "pdftoppm would not read the exported PDF: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let ppm = std::fs::read(out.with_extension("ppm")).expect("pdftoppm wrote a page");
        let _ = std::fs::remove_dir_all(&dir);

        // `P6`, width, height and the maximum, each ended by one whitespace
        // byte, then the samples.
        let mut at = 0;
        let mut fields = Vec::new();
        while fields.len() < 4 {
            let end = ppm[at..].iter().position(u8::is_ascii_whitespace)? + at;
            fields.push(String::from_utf8_lossy(&ppm[at..end]).into_owned());
            at = end + 1;
        }
        let (width, height) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
        Some((width, height, ppm[at..].to_vec()))
    }

    #[test]
    fn a_reader_draws_a_faded_group_the_way_the_slide_showed_it() {
        // The same pair as above, asked of poppler rather than of the file: a
        // red figure with a white panel over part of it, both at half. Where
        // they overlap the slide shows the *panel* at half over the black page
        // -- a neutral grey. Faded a leaf at a time, the red comes through and
        // the overlap is pink.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        square_in(&mut scene, Some(group), 100.0, Color::rgb(255, 0, 0));
        square_in(&mut scene, Some(group), 120.0, Color::WHITE);
        let bytes = exported(&[scene], &mut no_images, &mut no_fonts).0;

        let Some((width, height, rgb)) = through_poppler(&bytes, "faded-group") else {
            eprintln!("SKIP: pdftoppm is not installed, so no reader was asked");
            return;
        };
        assert_eq!((width, height), (1152, 648), "a point to the pixel");
        let at = |x: usize, y: usize| {
            let i = (y * width + x) * 3;
            [rgb[i], rgb[i + 1], rgb[i + 2]]
        };
        let near = |a: u8, b: u8| a.abs_diff(b) <= 6;

        let [r, g, b] = at(135, 135);
        assert!(near(r, 128) && near(g, 128) && near(b, 128), "the overlap is {r},{g},{b}");
        // And the parts that do not overlap are what they always were, which
        // is what says the group landed where the squares are.
        let [r, g, b] = at(108, 108);
        assert!(near(r, 128) && near(g, 0) && near(b, 0), "the figure alone is {r},{g},{b}");
        let [r, g, b] = at(162, 162);
        assert!(near(r, 128) && near(g, 128) && near(b, 128), "the panel alone is {r},{g},{b}");
        assert_eq!(at(60, 60), [0, 0, 0], "and the page around them is untouched");
    }

    #[test]
    fn a_faded_group_of_one_thing_needs_no_group() {
        // One painted thing cannot overlap itself, so fading it directly is
        // exact -- and a form XObject per dimmed figure would be a great many
        // objects to say nothing with. The renderers draw the same line.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.5);
        square_in(&mut scene, Some(group), 100.0, Color::WHITE);
        let bytes = exported(&[scene], &mut no_images, &mut no_fonts).0;
        let file = text_of(&bytes);
        assert!(!file.contains("/Subtype /Form"), "{file}");
        assert!(file.contains("/ca 0.5"));
    }

    #[test]
    fn a_faded_group_inside_another_is_named_by_the_one_around_it() {
        // Each group draws with a resource dictionary of its own, and the
        // inner one is invoked from inside the outer one's stream -- so the
        // outer has to offer it, and neither may offer itself.
        let mut scene = Scene::new();
        let outer = scene.add_group(None);
        scene.set_opacity(outer, 0.8);
        square_in(&mut scene, Some(outer), 100.0, Color::WHITE);
        let inner = scene.add_group(Some(outer));
        scene.set_opacity(inner, 0.5);
        square_in(&mut scene, Some(inner), 200.0, Color::WHITE);
        square_in(&mut scene, Some(inner), 220.0, Color::BLACK);

        let bytes = exported(&[scene], &mut no_images, &mut no_fonts).0;
        let file = text_of(&bytes);
        let first = group_dictionary(&file, 0);
        let second = group_dictionary(&file, 1);
        assert!(first.contains("/Gx1 "), "the outer group offers the inner: {first}");
        assert!(!first.contains("/Gx0 "), "{first}");
        assert!(!second.contains("/Gx"), "the inner offers neither: {second}");
        assert!(first.contains("/ExtGState"), "and carries the state the inner is painted with");

        let drawn = streams(&bytes);
        assert_eq!(drawn.matches("/Gx0 Do").count(), 1);
        assert_eq!(drawn.matches("/Gx1 Do").count(), 1);
    }

    #[test]
    fn an_image_is_embedded_once_however_many_slides_use_it() {
        // §31. The radiometric title slide draws one figure seven times; a file
        // that embedded it seven times would be seven times the size for no
        // reason.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let scenes: Vec<Scene> = (0..3)
            .map(|_| {
                let mut scene = Scene::new();
                scene.add_image(
                    None,
                    Image::new(resource, Size::new(Abs::pt(100.0), Abs::pt(50.0))),
                );
                scene
            })
            .collect();
        let mut asked = 0;
        let mut images = |_: ResourceId| {
            asked += 1;
            Some(Bitmap { width: 1, height: 1, rgba: vec![255, 0, 0, 255], jpeg: None })
        };
        let (bytes, problems) = exported(&scenes, &mut images, &mut no_fonts);
        assert_eq!(asked, 1, "asked for the same figure three times");
        assert!(problems.is_empty());
        let text = text_of(&bytes);
        assert_eq!(text.matches("/Subtype /Image").count(), 1);
        assert_eq!(text.matches("/Im0 ").count(), 3, "but named on all three pages");
    }

    /// One picture on one page, a hundred points across and fifty down.
    fn with_picture(bitmap: Bitmap) -> Vec<u8> {
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        scene.add_image(None, Image::new(resource, Size::new(Abs::pt(100.0), Abs::pt(50.0))));
        let mut images = |_: ResourceId| Some(bitmap.clone());
        exported(&[scene], &mut images, &mut no_fonts).0
    }

    #[test]
    fn a_figure_far_finer_than_it_is_drawn_is_reduced() {
        // 100pt at 300 to the inch is 417 pixels, so 2000 is four times over
        // and 1000 by 500 is only a little more than that and is left alone.
        let solid = |width: u32, height: u32| Bitmap {
            width,
            height,
            rgba: [9, 90, 200, 255].repeat((width * height) as usize),
            jpeg: None,
        };
        let text = text_of(&with_picture(solid(2000, 1000)));
        assert!(text.contains("/Width 500 /Height 250"), "reduced by four");
        let text = text_of(&with_picture(solid(800, 400)));
        assert!(text.contains("/Width 800 /Height 400"), "not twice too fine, so left alone");
    }

    #[test]
    fn a_reduced_edge_does_not_take_the_colour_under_what_is_clear() {
        // Red beside clear green: half as opaque, and still red.
        let bitmap = Bitmap {
            width: 3,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 0, 7, 8, 9, 255],
            jpeg: None,
        };
        let small = reduced(&bitmap, 2, 1);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.rgba, [255, 0, 0, 128, 7, 8, 9, 255], "and the odd one out is kept");
    }

    #[test]
    fn a_photograph_goes_in_as_the_file_it_was() {
        let jpeg =
            std::fs::read(stage_testkit::required("examples/assets/mars.jpg")).expect("read");
        let image = stage_image::decode(&jpeg).expect("decodes");
        let bitmap = Bitmap {
            width: image.width,
            height: image.height,
            rgba: image.pixels,
            jpeg: Some(jpeg.clone()),
        };
        let written = |inches: (f64, f64)| {
            let mut writer = Writer::new();
            let at = write_image(&mut writer, &bitmap, inches);
            writer.finish(at, None)
        };
        // Drawn a fifth of an inch across, its reduced pixels are far less.
        assert!(!text_of(&written((0.2, 0.2))).contains("/DCTDecode"));

        let bytes = written((16.0, 9.0));
        assert!(text_of(&bytes).contains("/Filter /DCTDecode"));
        assert!(bytes.windows(jpeg.len()).any(|here| here == jpeg), "byte for byte");
    }

    #[test]
    fn a_transparent_image_gets_a_soft_mask() {
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        scene.add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
        let mut images = |_: ResourceId| {
            Some(Bitmap { width: 1, height: 1, rgba: vec![0, 0, 0, 128], jpeg: None })
        };
        let text = text_of(&exported(&[scene], &mut images, &mut no_fonts).0);
        assert!(text.contains("/SMask"));
        assert!(text.contains("/DeviceGray"));
    }

    #[test]
    fn an_opaque_image_carries_no_mask() {
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        scene.add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
        let mut images = |_: ResourceId| {
            Some(Bitmap { width: 1, height: 1, rgba: vec![9, 9, 9, 255], jpeg: None })
        };
        let text = text_of(&exported(&[scene], &mut images, &mut no_fonts).0);
        assert!(!text.contains("/SMask"));
    }

    #[test]
    fn a_figure_that_cannot_be_embedded_is_reported_rather_than_dropped_silently() {
        // §34. A hole in a page with no explanation is the worst of both.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        scene.add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
        let (bytes, problems) = exported(&[scene], &mut no_images, &mut no_fonts);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("could not be embedded"), "{problems:?}");
        // And the rest of the page still exports.
        assert!(text_of(&bytes).contains("/Type /Page"));
    }

    #[test]
    fn a_dimmed_figure_exports_dimmed() {
        // A state dims things to push them into the background (§20). A figure
        // that ignored the opacity above it exported at full strength, so the
        // page said something the presenter never showed. Shapes had this right
        // and images did not, which is the kind of gap only a rendered page
        // reveals.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_opacity(group, 0.35);
        scene.add_image(Some(group), Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
        let mut images = |_: ResourceId| {
            Some(Bitmap { width: 1, height: 1, rgba: vec![9, 9, 9, 255], jpeg: None })
        };
        let bytes = exported(&[scene], &mut images, &mut no_fonts).0;
        assert!(text_of(&bytes).contains("/ca 0.35"), "the figure should carry the group opacity");
        assert!(streams(&bytes).contains(" gs"), "and the page should select it");
    }

    #[test]
    fn a_clip_becomes_a_clipping_path() {
        // §56's one outstanding item. `W` takes the clip from the path just
        // constructed and `n` consumes it without painting.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_clip(
            group,
            Path::rect(GeomRect::from_origin_size(
                Point::ZERO,
                Size::new(Abs::pt(20.0), Abs::pt(20.0)),
            )),
        );
        square_in(&mut scene, Some(group), 0.0, Color::WHITE);
        let ops = streams(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(ops.contains("W n"), "{ops}");
        // Inside the `q`/`Q` that drew the group, so the matching `Q` takes it
        // away again — which is how nesting composes.
        let clip_at = ops.find("W n").expect("a clip");
        assert!(ops[..clip_at].ends_with("h\n"), "the clip path is constructed first");
    }

    #[test]
    fn a_hidden_node_is_not_in_the_file_at_all() {
        // States hide things (§20), and an exported page must show the state it
        // is, not everything the slide could ever hold.
        let mut scene = Scene::new();
        let id = square(&mut scene, 100.0, Color::WHITE);
        scene.set_visible(id, false);
        let ops = streams(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(!ops.contains("1 1 1 rg"), "a hidden square was drawn anyway");
    }

    #[test]
    fn a_nodes_transform_becomes_a_matrix() {
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(group, Transform::translate(Abs::pt(10.0), Abs::pt(20.0)));
        square_in(&mut scene, Some(group), 0.0, Color::WHITE);
        let ops = streams(&exported(&[scene], &mut no_images, &mut no_fonts).0);
        assert!(ops.contains("1 0 0 1 10 20 cm"), "{ops}");
    }

    // --- what a caller can get wrong -----------------------------------------

    #[test]
    fn a_page_with_no_area_is_refused_rather_than_written_blank() {
        // `/MediaBox [0 0 0 0]` is a legal rectangle and every reader draws
        // nothing into it, so a zero page exported "successfully" as a stack of
        // blank sheets. A `NaN` page did the same, because `number` writes a
        // non-finite value as zero.
        for (width, height) in [
            (Abs::ZERO, Abs::inches(9.0)),
            (Abs::inches(16.0), Abs::ZERO),
            (Abs::pt(f64::NAN), Abs::inches(9.0)),
            (Abs::inches(16.0), Abs::pt(f64::INFINITY)),
            (Abs::inches(-16.0), Abs::inches(9.0)),
        ] {
            let mut scene = Scene::new();
            square(&mut scene, 10.0, Color::WHITE);
            let setup = PageSetup { width, height, fill: Some(Color::BLACK) };
            let (bytes, problems) =
                export(&[scene], setup, &BTreeMap::new(), &mut no_images, &mut no_fonts);
            assert_well_formed(&bytes);
            assert!(
                problems.iter().any(|p| p.contains("is not a page")),
                "{width:?} x {height:?} should be refused: {problems:?}"
            );
            let file = text_of(&bytes);
            assert!(file.contains("/Count 0"), "and no page written: {file}");
            assert!(!file.contains("/MediaBox"), "not even a degenerate one: {file}");
        }
        // And the ordinary page is untouched by the guard.
        let (bytes, problems) = exported(&[Scene::new()], &mut no_images, &mut no_fonts);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(text_of(&bytes).contains("/MediaBox [0 0 1152 648]"));
    }

    #[test]
    fn a_bitmap_that_does_not_match_its_size_is_declined_rather_than_embedded() {
        // The exporter divides the buffer into pixels and writes `/Width` and
        // `/Height` from the struct, so a short buffer produced an image stream
        // the dictionary above it lied about — which readers draw as garbage.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        for bitmap in [
            // Four pixels claimed, one supplied.
            Bitmap { width: 2, height: 2, rgba: vec![255, 0, 0, 255], jpeg: None },
            // More than claimed, which is the same disagreement the other way.
            Bitmap { width: 1, height: 1, rgba: vec![0; 64], jpeg: None },
            // No pixels at all.
            Bitmap { width: 0, height: 0, rgba: Vec::new(), jpeg: None },
            Bitmap { width: 4, height: 0, rgba: Vec::new(), jpeg: None },
        ] {
            let mut scene = Scene::new();
            square(&mut scene, 0.0, Color::WHITE);
            scene.add_image(None, Image::new(resource, Size::new(Abs::pt(10.0), Abs::pt(10.0))));
            let mut images = |_: ResourceId| Some(bitmap.clone());
            let (bytes, problems) = exported(&[scene], &mut images, &mut no_fonts);
            assert_eq!(problems.len(), 1, "{bitmap:?}: {problems:?}");
            assert!(problems[0].contains("byte(s) of pixels"), "{problems:?}");
            assert!(!text_of(&bytes).contains("/Subtype /Image"), "nothing was embedded");
            assert!(streams(&bytes).contains("1 1 1 rg"), "the rest of the page still drew");
        }
    }

    #[test]
    fn a_scene_nested_deeper_than_the_walk_goes_is_declined_rather_than_fatal() {
        // Two thousand groups, one inside the next. The walk is recursive, and
        // before the cap this took the stack with it: no file, no diagnostic, no
        // process. §34 says produce something useful instead.
        let mut scene = Scene::new();
        let mut parent = scene.add_group(None);
        for _ in 0..2000 {
            parent = scene.add_group(Some(parent));
        }
        square_in(&mut scene, Some(parent), 0.0, Color::WHITE);

        let (bytes, problems) = exported(&[scene], &mut no_images, &mut no_fonts);
        assert!(
            problems.iter().any(|p| p.contains("nested deeper")),
            "the dropped subtree must be reported: {problems:?}"
        );
        // Said once for the document, not once per node dropped.
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(text_of(&bytes).contains("/Type /Page"), "and the page is still a page");
    }

    #[test]
    fn a_coordinate_that_is_not_finite_is_reported_once() {
        // Writing `0` is what keeps the file readable and is the right answer;
        // doing it in silence meant geometry sat at the origin with nothing
        // anywhere saying why.
        let mut scene = Scene::new();
        let group = scene.add_group(None);
        scene.set_transform(group, Transform::new(f64::NAN, 0.0, 0.0, 1.0, Abs::ZERO, Abs::ZERO));
        square_in(&mut scene, Some(group), 0.0, Color::WHITE);

        let (bytes, problems) = exported(&[scene], &mut no_images, &mut no_fonts);
        assert_eq!(problems.len(), 1, "one sentence for the document: {problems:?}");
        assert!(problems[0].contains("not finite"), "{problems:?}");
        assert!(streams(&bytes).contains("0 0 0 1 0 0 cm"), "and the zero went in");

        // And a clean export afterwards says nothing, which is what a
        // thread-local tally has to get right.
        let mut clean = Scene::new();
        square(&mut clean, 0.0, Color::WHITE);
        assert!(exported(&[clean], &mut no_images, &mut no_fonts).1.is_empty());
    }

    #[test]
    fn a_hostile_scene_still_produces_a_file_a_reader_can_open() {
        // Everything that could come out of a deck doing arithmetic on its own
        // data (§15b), at once: an empty page, a degenerate transform, a path
        // with non-finite points in it, a zero-size figure and a figure whose
        // pixels do not match. §34's rule is that none of this is a crash and
        // none of it is a corrupt file.
        let resource = ResourceId::from_raw(std::num::NonZeroU32::new(1).expect("nonzero"));
        let mut scene = Scene::new();

        let collapsed = scene.add_group(None);
        scene.set_transform(collapsed, Transform::uniform_scale(0.0));
        square_in(&mut scene, Some(collapsed), 0.0, Color::WHITE);

        let mut builder = Path::builder();
        builder
            .move_to(Point::new(Abs::pt(f64::NAN), Abs::ZERO))
            .line_to(Point::new(Abs::pt(f64::INFINITY), Abs::pt(10.0)))
            .close();
        scene.add_shape(None, Shape::filled(builder.finish(), Paint::solid(Color::WHITE)));

        scene.add_image(None, Image::new(resource, Size::new(Abs::ZERO, Abs::ZERO)));

        let mut images = |_: ResourceId| {
            Some(Bitmap { width: 3, height: 3, rgba: vec![1, 2, 3, 4], jpeg: None })
        };
        let (bytes, problems) =
            exported(&[Scene::new(), scene, Scene::new()], &mut images, &mut no_fonts);

        // `exported` has already checked the container. What is left to say is
        // that the reader would find three pages and that nothing went unsaid.
        assert!(text_of(&bytes).contains("/Count 3"));
        assert!(problems.iter().any(|p| p.contains("byte(s) of pixels")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("not finite")), "{problems:?}");
        // And the streams still inflate, which is the only check that what was
        // written can be read at all.
        let _ = streams(&bytes);
    }
}
