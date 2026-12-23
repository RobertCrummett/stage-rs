//! Reading an SVG document into a [`Document`].
//!
//! The subset is what `docs/architecture/imagery.md` records the reference
//! decks needing, and the module reports anything outside it rather than
//! dropping it silently. A figure that draws three of its four wedges and says
//! nothing is worse than one that says which element it did not understand.
//!
//! # Presentation attributes and inline `style`
//!
//! SVG lets the same properties be written as attributes (`fill="red"`) or as
//! CSS (`style="fill:red"` and `<style>` sheets). Both are read, and an inline
//! `style` **wins** over the matching presentation attribute — that is the
//! cascade's rule, not a preference, and an exporter that writes both is
//! relying on it.
//!
//! `<style>` sheets are read too, as far as the selectors exporters write:
//! an element name, a `.class`, an `#id`, and those run together (`path.st0`).
//! A sheet sits between the two in the cascade -- above an attribute, below an
//! inline `style` -- and a more specific rule beats a less specific one. A
//! selector with a combinator or a pseudo-class in it is reported and skipped;
//! see [`Sheet`]. This used to say stylesheets were not read because no asset
//! had one. Illustrator's default export is one, and such a figure came out
//! as a black silhouette with nothing reported.
//!
//! # What is said about, rather than drawn
//!
//! `stroke-dasharray` and `marker-start`/`-mid`/`-end` are **not implemented**:
//! a dashed line is drawn solid and an arrowhead is not drawn. Each is reported
//! once per file, by name, because a dashed line is usually a different *kind*
//! of line in a scientific figure and one drawn solid without a word is the
//! figure saying something its author did not.
//!
//! The root `<svg>` is read for these like anything else. It was not for a long
//! time — walked for its children and never for what it says — so
//! `<svg fill="#ff0000"><rect/></svg>` drew a black rectangle.
//!
//! # What bounds a parse
//!
//! A figure arrives from somewhere else, so this is written against a file built
//! to hurt it (§34). Three bounds, and none of them is a cycle detector: see
//! [`MAX_DEPTH`], [`MAX_NODES`] and [`Parser::spend`], and ADR-0007's amendment
//! for why "stop when an id repeats" bounds nothing.

use std::collections::BTreeMap;
use std::sync::Arc;

use stage_core::{
    Abs, Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Point, Rect, Size, Stroke,
    Transform,
};

use crate::path_data;
use crate::tree::{Document, FillStyle, Group, Image, Node, Shape};
use crate::xml::{self, Element};

/// Something in the file that could not be used.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Diagnostic {
    /// What was not understood, phrased for whoever has to fix the file.
    pub message: String,
}

/// What a parse produced.
pub struct Parsed {
    /// The figure, as far as it could be read.
    pub document: Document,
    /// Everything skipped or not understood.
    pub diagnostics: Vec<Diagnostic>,
}

/// Parses an SVG file.
///
/// Fails only when the XML itself cannot be read. Anything else — an unknown
/// element, an unreadable colour, a malformed path — is reported and skipped,
/// because most of a figure is worth drawing.
pub fn parse(source: &str) -> Result<Parsed, xml::Error> {
    let root = xml::parse(source)?;
    let mut parser = Parser {
        defs: BTreeMap::new(),
        sheet: Sheet::default(),
        clip_depth: 0,
        dashes_reported: false,
        markers_reported: false,
        inner_clip_reported: false,
        images: BTreeMap::new(),
        sizes: BTreeMap::new(),
        diagnostics: Vec::new(),
        depth: 0,
        use_depth: 0,
        budget: MAX_NODES,
        clipping: Vec::new(),
        budget_reported: false,
        deep_reported: false,
        nesting_reported: false,
    };
    // Borrowed, not cloned. Every element carrying an `id` used to have its
    // whole subtree copied in here, and copied again on every `<use>` and every
    // `clip-path` that named it -- so a file with twenty thousand references to
    // one four-thousand-element definition spent thirty-four seconds copying
    // and said nothing, and a file with nine hundred nested ids paid the
    // quadratic on the way in. A reference into the document costs nothing at
    // all, and the document outlives the parse by construction.
    for element in root.descendants() {
        if let Some(id) = element.attribute("id") {
            parser.defs.insert(id.to_string(), element);
        }
        // Wherever it sits: a sheet applies to the whole document, and
        // exporters put it in `<defs>`, at the top, or after the drawing.
        if element.name == "style" {
            let mut notes = Vec::new();
            parser.sheet.read(&element.text, &mut notes);
            for note in notes {
                parser.note(note);
            }
        }
    }
    parser.sheet.settle();

    let size = intrinsic_size(&root);
    // A figure sized in percentages is ordinary and correct — it means "as big
    // as you like", and the `viewBox` carries the proportions — so it is not
    // worth a word. With no `viewBox` there is nothing left to read the shape
    // from, and a figure that comes out square when it is not is worth saying
    // something about.
    if view_box(&root).is_none()
        && ["width", "height"]
            .iter()
            .filter_map(|name| root.attribute(name))
            .any(|text| matches!(measure(text), Measure::Percentage))
    {
        parser.note(
            "this figure's size is a percentage and it has no `viewBox`, so nothing in it says \
             what shape it is",
        );
    }
    // The root carries paint, opacity and a clip like any other element, and
    // for a long time none of it was read: `<svg fill="#ff0000"><rect/></svg>`
    // drew a black rectangle, since the rect's own fill came from a default
    // rather than from what it inherits.
    let mut group = parser.group(&root);
    // A `viewBox` maps the file's own coordinates onto its intrinsic size, and
    // composes *inside* whatever the root's own transform says.
    if let Some(view_box) = view_box(&root) {
        group.transform = group.transform.pre_concat(view_box_transform(view_box, size));
    }
    let inherited = parser.style(&root, &Style::default());
    parser.children(&root, &mut group, &inherited);

    Ok(Parsed { document: Document { size, root: group }, diagnostics: parser.diagnostics })
}

/// How deeply `<use>` may refer through itself before it is called a cycle.
///
/// Sixteen rather than the thirty-two this was: it has to fire before
/// [`MAX_DEPTH`] does, since a `<use>` that reaches itself costs at least two
/// levels of structure per level of reference, and "this refers to itself" is
/// the more useful of the two things to be told.
const MAX_USE_DEPTH: usize = 16;

/// How deeply anything may nest before the parser stops descending.
///
/// One counter for `node`, `children`, `clip_path` and `use_element` together,
/// because they call one another and a bound on any of them alone bounds
/// nothing: `MAX_USE_DEPTH` capped the *references* while each level re-entered
/// the whole target subtree, so eighty nested `<g>` behind one `<use>` — six
/// hundred bytes — overflowed the stack, and a thousand `<clipPath>` elements
/// each clipped by the next did the same with no `<use>` in the file at all. A
/// stack overflow aborts the process: no diagnostic, no figure, no deck.
///
/// Sixty-four is far past anything an illustrator produces. The deepest
/// committed figure is six, the deepest this project has met is five, and
/// `xml::MAX_DEPTH` lets a thousand through the reader on the grounds that
/// reading is cheap — this is the bound on *drawing*, which is not.
const MAX_DEPTH: usize = 64;

/// How many elements one document may expand to.
///
/// The depth cap above bounds *nesting*, which is not the same as bounding the
/// work: `<g id="a"><use href="#a"/><use href="#a"/></g>` branches two ways at
/// every level and reaches the cap after 2³² expansions. A total budget bounds
/// the tree rather than its height, so any shape of runaway reference stops.
/// The largest asset here expands to a few thousand nodes, so a hundred
/// thousand is far above anything real and far below anything that hurts.
const MAX_NODES: usize = 100_000;

struct Parser<'a> {
    /// Elements by `id`, for `url(#...)` and `<use>`.
    defs: BTreeMap<String, &'a Element>,
    /// The rules of every `<style>` in the file.
    sheet: Sheet,
    /// How many `clipPath`s are being collected, innermost counted last.
    ///
    /// Nonzero means shapes are wanted for their **geometry**: a clip is cut
    /// from what its contents cover, whatever they are painted with, so a
    /// child with `fill="none"` still clips and must not be dropped for
    /// drawing nothing.
    clip_depth: usize,
    /// Whether `stroke-dasharray` has been reported. Once says it.
    dashes_reported: bool,
    /// Whether markers have been reported, likewise.
    markers_reported: bool,
    /// Whether a clip inside a `<clipPath>` has been reported, likewise.
    inner_clip_reported: bool,
    /// Embedded images already decoded, by where their `href` is in the
    /// document. The elements outlive the parse, so an address is an identity.
    images: BTreeMap<*const u8, Arc<[u8]>>,
    /// How many elements each definition holds, counted at most once each.
    ///
    /// What a `<use>` of it costs against the budget. Memoised because the
    /// whole point is that a reference must not cost the size of its target
    /// every time it is made.
    sizes: BTreeMap<String, usize>,
    diagnostics: Vec<Diagnostic>,
    /// How deep the parse is, counting every kind of nesting together.
    depth: usize,
    /// How deep the current `<use>` expansion is.
    use_depth: usize,
    /// How many more elements this document may expand to.
    budget: usize,
    /// The `clip-path` ids currently being resolved, innermost last.
    ///
    /// A clip path whose contents refer back to it would otherwise recurse
    /// until the stack ran out, and a stack overflow is not a diagnostic.
    clipping: Vec<String>,
    /// Whether the budget has already been reported.
    ///
    /// A flag rather than a scan of the report, because a file that runs out of
    /// budget makes the check again for every element it did not expand.
    budget_reported: bool,
    /// Whether the `<use>` depth cap has already been reported. A file that
    /// hits it hits it thousands of times, and saying so once is the whole
    /// message.
    deep_reported: bool,
    /// Whether the nesting cap has already been reported, for the same reason.
    nesting_reported: bool,
}

/// How many diagnostics one file may produce.
///
/// A file that is wrong in one way is usually wrong in that way many times, and
/// a report nobody can read is no better than none. The cap also keeps a
/// hostile file from turning a bounded parse into an unbounded allocation.
const MAX_DIAGNOSTICS: usize = 1000;

/// The properties a child inherits from its parent.
#[derive(Clone, PartialEq, Debug)]
struct Style {
    fill: FillStyle,
    stroke_paint: Option<Paint>,
    stroke: Stroke,
    /// `fill-opacity`, kept as the inherited *value* rather than folded into
    /// the paint. Folding it in loses it the moment a child sets its own
    /// `fill`, since that replaces the paint; and a child that restates
    /// `fill-opacity` would compound with its parent's instead of overriding
    /// it. It is applied once, where the shape is made.
    fill_opacity: f32,
    /// `stroke-opacity`, for the same reason.
    stroke_opacity: f32,
    /// `visibility`. Inherited, and a descendant may set it back to `visible`,
    /// which is why this is a style rather than a skipped subtree.
    visible: bool,
    /// Whether a `stroke-dasharray` other than `none` is in force. Inherited;
    /// kept only so the shape it would have dashed can say it was not.
    dashed: bool,
    /// Whether a marker is asked for at any vertex. Inherited, likewise.
    markers: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: FillStyle::default(),
            // SVG's initial stroke is `none`: shapes are filled, not outlined,
            // unless the file says otherwise.
            stroke_paint: None,
            stroke: Stroke::new(Abs::pt(1.0)),
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            visible: true,
            dashed: false,
            markers: false,
        }
    }
}

impl<'a> Parser<'a> {
    fn note(&mut self, message: impl Into<String>) {
        match self.diagnostics.len().cmp(&MAX_DIAGNOSTICS) {
            std::cmp::Ordering::Less => {
                self.diagnostics.push(Diagnostic { message: message.into() })
            }
            std::cmp::Ordering::Equal => self.diagnostics.push(Diagnostic {
                message: format!("more than {MAX_DIAGNOSTICS} problems; the rest are not listed"),
            }),
            std::cmp::Ordering::Greater => {}
        }
    }

    /// Takes `n` elements off the budget, reporting once if there are not that
    /// many left.
    ///
    /// The budget is spent per element *produced*, not per element in the file,
    /// so a `<use>` that expands a subtree pays for all of it — including the
    /// case where the target draws nothing, which used to be free however large
    /// it was and however many times it was named.
    fn spend(&mut self, n: usize) -> bool {
        match self.budget.checked_sub(n) {
            Some(left) => {
                self.budget = left;
                true
            }
            None => {
                self.budget = 0;
                // Once, not once per element: a runaway reference would
                // otherwise fill the report with a hundred thousand copies.
                if !self.budget_reported {
                    self.budget_reported = true;
                    // Straight onto the report rather than through `note`: this
                    // says why the figure is incomplete, and a file that runs
                    // out of budget has usually filled the cap already.
                    self.diagnostics.push(Diagnostic {
                        message: format!(
                            "this file expands to more than {MAX_NODES} elements; \
                             a `<use>` or `clip-path` probably refers to itself"
                        ),
                    });
                }
                false
            }
        }
    }

    /// Reads an element's children into a group.
    fn children(&mut self, element: &Element, into: &mut Group, inherited: &Style) {
        for child in &element.children {
            self.node(child, into, inherited);
        }
    }

    /// Reads one element, keeping the recursion bounded.
    ///
    /// Every path that descends — a child, a `<use>` target, the contents of a
    /// `clipPath` — arrives here, so this is the one place the depth has to be
    /// counted. See [`MAX_DEPTH`] for what happens without it.
    fn node(&mut self, element: &Element, into: &mut Group, inherited: &Style) {
        if !self.spend(1) {
            return;
        }
        if self.depth >= MAX_DEPTH {
            if !self.nesting_reported {
                self.nesting_reported = true;
                self.diagnostics.push(Diagnostic {
                    message: format!(
                        "this file nests more than {MAX_DEPTH} deep; the rest of that \
                         branch is not drawn"
                    ),
                });
            }
            return;
        }
        self.depth += 1;
        self.draw(element, into, inherited);
        self.depth -= 1;
    }

    /// What one element contributes, once the recursion has been accounted for.
    fn draw(&mut self, element: &Element, into: &mut Group, inherited: &Style) {
        let style = self.style(element, inherited);

        // `display:none` removes the element *and its descendants* from the
        // rendering tree, which is why it is checked here rather than carried
        // in the inherited style the way `visibility` is: a descendant can
        // turn `visibility` back on and cannot turn `display` back on.
        if self.property(element, "display").is_some_and(|v| v.trim() == "none") {
            return;
        }

        match element.name.as_str() {
            // Definitions are not drawn where they sit; they are drawn where
            // something refers to them.
            "defs" | "clipPath" | "symbol" | "marker" | "mask" | "linearGradient"
            | "radialGradient" | "pattern" | "style" | "title" | "desc" | "metadata" => {}

            "g" | "svg" | "a" | "switch" => {
                let mut group = self.group(element);
                self.children(element, &mut group, &style);
                if !group.children.is_empty() {
                    into.children.push(Node::Group(group));
                }
            }

            "use" => self.use_element(element, into, &style),

            "path" => {
                let Some(data) = element.attribute("d") else {
                    self.note("a `<path>` has no `d`");
                    return;
                };
                let (path, error) = path_data::parse(data);
                if let Some(error) = error {
                    self.note(format!("path data: {error}"));
                }
                self.shape(element, path, into, &style);
            }
            "rect" => {
                if let Some(path) = self.rect(element) {
                    self.shape(element, path, into, &style);
                }
            }
            "circle" | "ellipse" => {
                if let Some(path) = self.ellipse(element) {
                    self.shape(element, path, into, &style);
                }
            }
            "line" => {
                let mut b = PathBuilder::new();
                let (x1, y1) = (self.number(element, "x1"), self.number(element, "y1"));
                let (x2, y2) = (self.number(element, "x2"), self.number(element, "y2"));
                b.move_to(point(x1, y1));
                b.line_to(point(x2, y2));
                self.shape(element, b.finish(), into, &style);
            }
            "polyline" | "polygon" => {
                if let Some(path) = self.polygon(element, element.name == "polygon") {
                    self.shape(element, path, into, &style);
                }
            }
            "image" => self.image(element, into, &style),

            other => self.note(format!("`<{other}>` is not supported")),
        }
    }

    /// Builds a group from an element's transform, opacity and clip.
    fn group(&mut self, element: &Element) -> Group {
        let mut group = Group::new();
        if let Some(text) = element.attribute("transform") {
            match transform(text) {
                Some(t) => group.transform = t,
                None => self.note(format!("`transform=\"{text}\"` was not understood")),
            }
        }
        // `opacity` and `clip-path` are properties, so an inline `style` may
        // carry either and takes precedence over the attribute of the same
        // name. Inkscape writes both forms in the same file.
        if let Some(text) = self.property(element, "opacity") {
            group.opacity = self.fraction("opacity", &text).unwrap_or(1.0) as f32;
        }
        if let Some(text) = self.property(element, "clip-path")
            && text.trim() != "none"
        {
            if self.clip_depth > 0 {
                // Legal -- it means "intersect with that one" -- and it would
                // need the intersection of two paths as geometry, which a clip
                // here is not built from. Said rather than quietly ignored.
                if !self.inner_clip_reported {
                    self.inner_clip_reported = true;
                    self.note(
                        "a `clip-path` on something inside a `<clipPath>` is not supported; \
                         the inner clip is ignored",
                    );
                }
            } else if let Some((path, rule)) = self.clip_path(&text) {
                group.clip = Some(path);
                group.clip_rule = rule;
            }
        }
        group
    }

    /// Resolves `clip-path="url(#id)"` into the clipping geometry and the rule
    /// that says which side of it is inside.
    ///
    /// The rule was previously not read at all and the renderer assumed
    /// non-zero, so a `clipPath` of two same-wound circles clipped to a disc
    /// where the file asked for a ring, with no diagnostic. `clip-rule` is an
    /// inherited property on the *contents* of a `clipPath` rather than on the
    /// element referring to it, so it is looked for on the `clipPath` and then
    /// on its children — first one found wins, because a clip is one path here
    /// however many shapes were unioned into it, and there is no per-contour
    /// rule to give the rest.
    fn clip_path(&mut self, reference: &str) -> Option<(Path, FillRule)> {
        let id = reference
            .trim()
            .strip_prefix("url(#")
            .and_then(|r| r.strip_suffix(')'))
            .map(str::trim)?;
        let Some(element) = self.defs.get(id).copied() else {
            self.note(format!("`clip-path` names `#{id}`, which is not in the file"));
            return None;
        };
        // A clip path whose contents are clipped by itself has no meaning and
        // would recurse until the stack ran out. §34: a diagnostic, not a
        // crash.
        if self.clipping.iter().any(|open| open == id) {
            self.note(format!("`clip-path` `#{id}` refers to itself"));
            return None;
        }
        // `objectBoundingBox` measures the clip in fractions of whatever it is
        // applied to, which this parser does not know the size of at this
        // point. Read as user units it would be a clip one unit square, in the
        // corner, hiding the figure -- so the clip is dropped and said so.
        if element.attribute("clipPathUnits").is_some_and(|u| u.trim() == "objectBoundingBox") {
            self.note(format!(
                "`clip-path` `#{id}` uses `clipPathUnits=\"objectBoundingBox\"`, which is not \
                 supported; what it clips is drawn unclipped"
            ));
            return None;
        }
        self.clipping.push(id.to_string());
        // A clip path is the union of the shapes inside it. Collected by
        // laying them out into a throwaway group and taking their geometry,
        // so `<rect>` and `<path>` are handled once rather than twice.
        let mut collected = self.group_without_clip(element);
        let style = Style::default();
        self.clip_depth += 1;
        self.children(element, &mut collected, &style);
        self.clip_depth -= 1;
        self.clipping.pop();
        let found = std::iter::once(element)
            .chain(element.children.iter())
            .find_map(|e| self.property(e, "clip-rule"));
        let rule = match found.as_deref().map(str::trim) {
            None | Some("nonzero" | "inherit") => FillRule::NonZero,
            Some("evenodd") => FillRule::EvenOdd,
            Some(other) => {
                self.note(format!("`clip-rule=\"{other}\"` was not understood"));
                FillRule::NonZero
            }
        };

        // Every shape in what was collected, however deep and under whatever
        // transforms, in the `clipPath`'s own coordinates.
        //
        // This used to take the shapes sitting *directly* in the collected
        // group and nothing else. A child with a `transform` of its own is
        // wrapped in a group to carry it; a `<use>` expands into a group; a
        // `<g>` is one. All three were therefore skipped, the union came out
        // empty, and an empty union was read as "no clip" -- so the figure was
        // drawn unclipped and nothing was reported. Illustrator writes every
        // clip as `<clipPath><use .../></clipPath>`.
        let mut builder = PathBuilder::new();
        let mut any = false;
        let mut stack: Vec<(&Group, Transform)> = vec![(&collected, collected.transform)];
        while let Some((group, transform)) = stack.pop() {
            for node in &group.children {
                match node {
                    Node::Shape(shape) => {
                        builder.extend(&transformed(&shape.path, transform));
                        any = true;
                    }
                    Node::Group(inner) => {
                        stack.push((inner, transform.pre_concat(inner.transform)));
                    }
                    // A picture has no outline to clip to.
                    Node::Image(_) => {}
                }
            }
        }
        any.then(|| (builder.finish(), rule))
    }

    /// A group carrying an element's `transform` and nothing else.
    ///
    /// For the `<clipPath>` element itself, whose `transform` moves the whole
    /// clip and whose other properties are not about drawing.
    fn group_without_clip(&mut self, element: &Element) -> Group {
        let mut group = Group::new();
        if let Some(text) = element.attribute("transform") {
            match transform(text) {
                Some(t) => group.transform = t,
                None => self.note(format!("`transform=\"{text}\"` was not understood")),
            }
        }
        group
    }

    /// Instantiates a `<use xlink:href="#id">`.
    fn use_element(&mut self, element: &Element, into: &mut Group, inherited: &Style) {
        let reference = element
            .attribute("xlink:href")
            .or_else(|| element.attribute("href"))
            .unwrap_or_default();
        let Some(id) = reference.trim().strip_prefix('#') else {
            self.note(format!("`<use>` refers to `{reference}`, which is not a local id"));
            return;
        };
        let Some(target) = self.defs.get(id).copied() else {
            self.note(format!("`<use>` names `#{id}`, which is not in the file"));
            return;
        };
        if self.use_depth >= MAX_USE_DEPTH {
            // A file where `<use>` reaches itself would otherwise expand until
            // memory ran out. Reported rather than silently truncated, and
            // reported once: a file that reaches the cap reaches it at every
            // leaf of the expansion.
            if !self.deep_reported {
                self.deep_reported = true;
                self.diagnostics.push(Diagnostic {
                    message: format!(
                        "`<use>` nests deeper than {MAX_USE_DEPTH}; `#{id}` may refer to itself"
                    ),
                });
            }
            return;
        }

        // What the instance costs, which is the size of what it instantiates.
        // Charged before anything is built, and separately from the per-element
        // charge below, because a target that draws *nothing* — a `<defs>`, a
        // `<clipPath>` — still has to be walked, and used to be free however
        // large it was and however often it was named.
        let size = self.subtree_size(id, target);
        if !self.spend(size) {
            return;
        }

        // `x` and `y` on the `<use>` translate the instance.
        let mut group = self.group(element);
        let (dx, dy) = (self.number(element, "x"), self.number(element, "y"));
        if dx != 0.0 || dy != 0.0 {
            group.transform =
                group.transform.pre_concat(Transform::translate(Abs::pt(dx), Abs::pt(dy)));
        }

        self.use_depth += 1;
        match target.name.as_str() {
            // A `<symbol>` — and a nested `<svg>` used the same way — is a
            // template: it draws nothing where it sits and everything where it
            // is referred to, which is the whole reason it exists. Reaching it
            // through `node` would find it in the list of things not drawn
            // where they sit, and draw nothing at all, silently: an icon sheet
            // is the commonest SVG there is and this produced an empty figure
            // from every one of them.
            "symbol" | "svg" => {
                // `<symbol viewBox="...">` used at a stated width and height
                // scales to fit, which is the simple case and the one icon
                // sheets use. Anything else draws the contents as they are:
                // being an unscaled picture beats being no picture.
                if let Some(view) = view_box(target)
                    && let (Some(w), Some(h)) = (
                        self.attribute_length(element, "width"),
                        self.attribute_length(element, "height"),
                    )
                    && w > 0.0
                    && h > 0.0
                {
                    let size = Size::new(Abs::pt(w), Abs::pt(h));
                    group.transform = group.transform.pre_concat(view_box_transform(view, size));
                }
                let style = self.style(target, inherited);
                self.children(target, &mut group, &style);
            }
            // Everything else a definition can be. Drawing a `<clipPath>`'s
            // rectangles because somebody pointed a `<use>` at it would be
            // worse than saying so.
            "defs" | "clipPath" | "marker" | "mask" | "linearGradient" | "radialGradient"
            | "pattern" | "style" | "title" | "desc" | "metadata" => {
                let kind = &target.name;
                self.note(format!(
                    "`<use>` names `#{id}`, which is a `<{kind}>`: a definition rather than \
                     something to draw"
                ));
            }
            _ => self.node(target, &mut group, inherited),
        }
        self.use_depth -= 1;

        if !group.children.is_empty() {
            into.children.push(Node::Group(group));
        }
    }

    /// A length, with a note for anything this parser cannot turn into one.
    ///
    /// The free [`measure`] is where the reading happens; this is where it is
    /// reported. A percentage and a `1e400` are both silently *usable* numbers
    /// if nobody looks, which is how both of them stayed wrong.
    fn measure(&mut self, name: &str, text: &str) -> Option<f64> {
        match measure(text) {
            Measure::User(value) => Some(value),
            Measure::Percentage => {
                self.note(format!(
                    "`{name}=\"{text}\"` is a percentage, which needs a viewport this figure \
                     does not have; it is ignored"
                ));
                None
            }
            Measure::Unreadable => {
                self.note(format!("`{name}=\"{text}\"` is not a length"));
                None
            }
        }
    }

    /// One of an element's attributes as a length.
    fn attribute_length(&mut self, element: &Element, name: &str) -> Option<f64> {
        let text = element.attribute(name)?;
        self.measure(name, text)
    }

    /// One of an element's attributes as a number, defaulting to zero.
    fn number(&mut self, element: &Element, name: &str) -> f64 {
        self.attribute_length(element, name).unwrap_or(0.0)
    }

    /// An opacity, with a note for anything that is not a finite number.
    fn fraction(&mut self, name: &str, text: &str) -> Option<f64> {
        match fraction(text) {
            Some(value) => Some(value),
            None => {
                self.note(format!("`{name}=\"{text}\"` is not an opacity"));
                None
            }
        }
    }

    /// How many elements a definition holds, counted at most once per `id`.
    fn subtree_size(&mut self, id: &str, element: &Element) -> usize {
        if let Some(&known) = self.sizes.get(id) {
            return known;
        }
        // Iterative, like everything else that walks a document here: this is
        // asked about exactly the elements a hostile file has made deep.
        let mut count = 0usize;
        let mut stack = vec![element];
        while let Some(next) = stack.pop() {
            count += 1;
            stack.extend(next.children.iter());
        }
        self.sizes.insert(id.to_string(), count);
        count
    }

    /// Pushes a shape, applying its own transform as a wrapping group.
    fn shape(&mut self, element: &Element, path: Path, into: &mut Group, style: &Style) {
        if path.is_empty() || !style.visible {
            return;
        }
        // Here, once, is where the inherited fill and stroke opacities meet the
        // paint they apply to.
        let mut shape = Shape {
            path,
            fill: style.fill.paint.map(|p| {
                p.with_fill_rule(style.fill.rule).with_opacity(p.opacity * style.fill_opacity)
            }),
            // A stroke of no width is SVG's way of saying no stroke. Decided
            // here, where the width and the paint meet, rather than where the
            // width is read: see `style` for what deciding it there lost.
            stroke: style
                .stroke_paint
                .filter(|_| style.stroke.width > Abs::ZERO)
                .map(|p| (style.stroke, p.with_opacity(p.opacity * style.stroke_opacity))),
        };
        if self.clip_depth > 0 {
            // Inside a `<clipPath>` a shape is its outline and nothing else:
            // `fill="none"` there does not make it clip nothing.
            shape.fill = Some(Paint::solid(Color::BLACK));
            shape.stroke = None;
        }
        // A shape with neither fill nor stroke draws nothing. Skipped rather
        // than emitted, so it does not count towards the scene's node budget or
        // its bounds.
        if shape.fill.is_none() && shape.stroke.is_none() {
            return;
        }
        if self.clip_depth == 0 {
            self.say_what_is_not_drawn(element, &shape, style);
        }

        let has_transform = element.attribute("transform").is_some()
            || self.property(element, "clip-path").is_some()
            || self.property(element, "opacity").is_some();
        if has_transform {
            let mut group = self.group(element);
            group.children.push(Node::Shape(shape));
            into.children.push(Node::Group(group));
        } else {
            into.children.push(Node::Shape(shape));
        }
    }

    /// Reports the two things a stroke may ask for that are not drawn.
    ///
    /// Once each per file. A figure that uses dashes uses them on every grid
    /// line, and the message is about the figure rather than about a line.
    fn say_what_is_not_drawn(&mut self, element: &Element, shape: &Shape, style: &Style) {
        if style.dashed && shape.stroke.is_some() && !self.dashes_reported {
            self.dashes_reported = true;
            self.note(
                "`stroke-dasharray` is not supported: dashed and dotted lines in this figure \
                 are drawn solid",
            );
        }
        // Only the elements that have vertices have markers; a `marker-end` a
        // `<rect>` happens to inherit means nothing.
        let has_vertices =
            matches!(element.name.as_str(), "path" | "line" | "polyline" | "polygon");
        if style.markers && has_vertices && !self.markers_reported {
            self.markers_reported = true;
            self.note(
                "markers (`marker-start`, `marker-mid`, `marker-end`) are not supported: \
                 arrowheads and point symbols drawn with them are missing from this figure",
            );
        }
    }

    fn rect(&mut self, element: &Element) -> Option<Path> {
        let (w, h) = (self.number(element, "width"), self.number(element, "height"));
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (x, y) = (self.number(element, "x"), self.number(element, "y"));
        let rect = Rect::from_origin_size(point(x, y), Size::new(Abs::pt(w), Abs::pt(h)));
        // `rx`/`ry` round the corners; either alone means both.
        let rx = self.attribute_length(element, "rx");
        let ry = self.attribute_length(element, "ry");
        let radius = rx.or(ry).unwrap_or(0.0).min(w / 2.0).min(h / 2.0);
        Some(if radius > 0.0 {
            Path::rounded_rect(rect, stage_core::Corners::splat(Abs::pt(radius)))
        } else {
            Path::rect(rect)
        })
    }

    fn ellipse(&mut self, element: &Element) -> Option<Path> {
        let (cx, cy) = (self.number(element, "cx"), self.number(element, "cy"));
        let (rx, ry) = if element.name == "circle" {
            let r = self.number(element, "r");
            (r, r)
        } else {
            (self.number(element, "rx"), self.number(element, "ry"))
        };
        if rx <= 0.0 || ry <= 0.0 {
            return None;
        }
        Some(Path::ellipse(point(cx, cy), Size::new(Abs::pt(rx), Abs::pt(ry))))
    }

    fn polygon(&mut self, element: &Element, close: bool) -> Option<Path> {
        let text = element.attribute("points")?;
        let Some(numbers) = path_data::numbers(text) else {
            self.note(format!("`points=\"{text}\"` was not understood"));
            return None;
        };
        if numbers.len() < 4 {
            self.note("a polygon needs at least two points");
            return None;
        }
        let mut b = PathBuilder::new();
        b.move_to(point(numbers[0], numbers[1]));
        for pair in numbers[2..].as_chunks::<2>().0 {
            b.line_to(point(pair[0], pair[1]));
        }
        if close {
            b.close();
        }
        Some(b.finish())
    }

    fn image(&mut self, element: &Element, into: &mut Group, style: &Style) {
        if !style.visible {
            return;
        }
        let href = element
            .attribute("xlink:href")
            .or_else(|| element.attribute("href"))
            .unwrap_or_default();
        // Decoded once for the element however many times it is used: a logo in
        // `<defs>` and two hundred `<use>`s was two hundred copies of it, here
        // and again as textures.
        let known = self.images.get(&href.as_ptr()).cloned();
        let decoded = known.or_else(|| crate::data_uri::decode(href).map(Arc::from));
        let Some(data) = decoded else {
            // A reference to a file beside the SVG is legal and none of the
            // decks' assets use one; saying so is more useful than guessing at
            // a path relative to something.
            self.note("an `<image>` is not an embedded `data:` URI");
            return;
        };
        self.images.insert(href.as_ptr(), Arc::clone(&data));
        let (w, h) = (self.number(element, "width"), self.number(element, "height"));
        if w <= 0.0 || h <= 0.0 {
            self.note("an `<image>` has no size");
            return;
        }
        let (x, y) = (self.number(element, "x"), self.number(element, "y"));
        let rect = Rect::from_origin_size(point(x, y), Size::new(Abs::pt(w), Abs::pt(h)));
        let image = Node::Image(Image { data, rect });

        // The same three a shape is wrapped for. Only `transform` was looked
        // at, so `<image opacity="0.5" clip-path="url(#c)">` was drawn whole
        // and at full strength unless it also happened to be moved.
        let wrapped = element.attribute("transform").is_some()
            || self.property(element, "clip-path").is_some()
            || self.property(element, "opacity").is_some();
        if wrapped {
            let mut group = self.group(element);
            group.children.push(image);
            into.children.push(Node::Group(group));
        } else {
            into.children.push(image);
        }
    }

    /// Resolves an element's paint against what it inherits.
    fn style(&mut self, element: &Element, inherited: &Style) -> Style {
        let mut style = inherited.clone();
        let declarations = self.declared(element);
        let get = |name: &str| -> Option<&str> {
            declarations.get(name).map(String::as_str).or_else(|| element.attribute(name))
        };

        if let Some(text) = get("fill") {
            match paint(text) {
                Ok(paint) => style.fill.paint = paint,
                Err(unknown) => self.note(format!("`fill=\"{unknown}\"` was not understood")),
            }
        }
        if let Some(text) = get("fill-rule") {
            style.fill.rule = match text.trim() {
                "evenodd" => FillRule::EvenOdd,
                "nonzero" => FillRule::NonZero,
                other => {
                    self.note(format!("`fill-rule=\"{other}\"` was not understood"));
                    style.fill.rule
                }
            };
        }
        if let Some(text) = get("stroke") {
            match paint(text) {
                Ok(paint) => style.stroke_paint = paint,
                Err(unknown) => self.note(format!("`stroke=\"{unknown}\"` was not understood")),
            }
        }
        if let Some(text) = get("stroke-width")
            && let Some(width) = self.measure("stroke-width", text)
        {
            // A zero-width stroke is SVG's way of saying no stroke at all, and
            // it says so about the *width*. This used to clear the paint
            // instead, and the paint is inherited: a group at `stroke-width="0"`
            // then took the stroke away from every descendant for good, so a
            // child that set its own width back found nothing to draw with.
            // The width is kept as written and `shape` declines to stroke at
            // nought.
            style.stroke.width = Abs::pt(width.max(0.0));
        }
        // Read for the sake of saying something; see `say_what_is_not_drawn`.
        if let Some(text) = get("stroke-dasharray") {
            style.dashed = !matches!(text.trim(), "none" | "inherit" | "");
        }
        for name in ["marker", "marker-start", "marker-mid", "marker-end"] {
            if let Some(text) = get(name) {
                style.markers = !matches!(text.trim(), "none" | "inherit" | "");
            }
        }
        if let Some(text) = get("stroke-linecap") {
            style.stroke.cap = match text.trim() {
                "round" => LineCap::Round,
                "square" => LineCap::Square,
                _ => LineCap::Butt,
            };
        }
        if let Some(text) = get("stroke-linejoin") {
            style.stroke.join = match text.trim() {
                "round" => LineJoin::Round,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Miter,
            };
        }
        if let Some(text) = get("stroke-miterlimit")
            && let Some(limit) = self.measure("stroke-miterlimit", text)
        {
            style.stroke.miter_limit = limit;
        }

        // These are inherited properties, so a value here *replaces* what was
        // inherited rather than compounding with it. Compounding is what
        // `opacity` on a group does, and that is a different property handled
        // on the group.
        if let Some(text) = get("fill-opacity")
            && let Some(alpha) = self.fraction("fill-opacity", text)
        {
            style.fill_opacity = alpha as f32;
        }
        if let Some(text) = get("stroke-opacity")
            && let Some(alpha) = self.fraction("stroke-opacity", text)
        {
            style.stroke_opacity = alpha as f32;
        }
        if let Some(text) = get("visibility") {
            style.visible = !matches!(text.trim(), "hidden" | "collapse");
        }
        style
    }
}

impl Parser<'_> {
    /// One property of an element: from its inline `style`, else from the
    /// sheet, else from the presentation attribute.
    ///
    /// The cascade puts a `style` declaration above a presentation attribute,
    /// so `style="display:none"` on an element that also carries
    /// `display="inline"` is hidden. Exporters rely on this: Inkscape writes a
    /// hidden layer as `style="display:none"` and leaves whatever attributes
    /// were there before.
    fn property(&self, element: &Element, name: &str) -> Option<String> {
        self.declared(element).remove(name).or_else(|| element.attribute(name).map(str::to_string))
    }

    /// Everything CSS declares for an element, the winner of each property.
    ///
    /// Sheet rules in ascending precedence and then the inline `style`, each
    /// overwriting what came before, so what is left is the cascade's answer.
    /// Presentation attributes are *not* in here: they lose to all of this and
    /// are asked for only when nothing here answers.
    fn declared(&self, element: &Element) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        self.sheet.apply(element, &mut out);
        if let Some(text) = element.attribute("style") {
            declarations(text, &mut out);
        }
        out
    }
}

/// Reads `a:b;c:d` into a map, later declarations replacing earlier ones.
fn declarations(text: &str, into: &mut BTreeMap<String, String>) {
    for declaration in text.split(';') {
        if let Some((name, value)) = declaration.split_once(':') {
            // `!important` changes precedence between sheets this parser does
            // not distinguish; left in, it would make the value unreadable.
            let value = value.trim();
            let value = value.strip_suffix("!important").map_or(value, str::trim_end);
            into.insert(name.trim().to_string(), value.to_string());
        }
    }
}

/// The rules of a document's `<style>` elements.
///
/// # How much CSS
///
/// Enough for what drawing programs write, which is very little: a sheet of
/// classes (`.st0{fill:#f00}`), sometimes an element name or an id, sometimes
/// two of those together, and matplotlib's `*{stroke-linejoin:round}`. A
/// selector is therefore a *compound*: an optional element name or `*`,
/// followed by any number of `.class` and `#id`. Several may share a block,
/// separated by commas.
///
/// What is not here is everything that makes CSS a language: combinators
/// (`g path`, `a > b`), pseudo-classes, attribute selectors, `@media`. A
/// selector that uses one is reported and its rule is not applied -- to
/// nothing, rather than to the part of the selector that could be read, since
/// `g.axis path` applied as `path` paints every path in the figure.
///
/// # Precedence
///
/// Specificity first -- ids, then classes, then element names -- and source
/// order among equals, which is the cascade for a single origin.
#[derive(Default)]
struct Sheet {
    rules: Vec<Rule>,
}

struct Rule {
    selector: Selector,
    /// Shared by every selector of one block.
    declarations: std::rc::Rc<BTreeMap<String, String>>,
}

/// One compound selector.
#[derive(Default, PartialEq, Debug)]
struct Selector {
    /// The element name, or `None` for `*` and for a selector with none.
    element: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

impl Selector {
    /// Reads one compound selector, or `None` for anything more than that.
    fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let name_end = text.find(['.', '#']).unwrap_or(text.len());
        let (name, mut rest) = text.split_at(name_end);
        let is_name =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
        let mut selector = Self::default();
        match name {
            "" | "*" => {}
            name if is_name(name) => selector.element = Some(name.to_string()),
            // Whitespace, `>`, `:`, `[` and the rest: a selector this is not.
            _ => return None,
        }
        while !rest.is_empty() {
            let kind = rest.as_bytes()[0];
            let end = rest[1..].find(['.', '#']).map_or(rest.len(), |at| at + 1);
            let word = &rest[1..end];
            if !is_name(word) {
                return None;
            }
            match kind {
                b'.' => selector.classes.push(word.to_string()),
                _ => selector.id = Some(word.to_string()),
            }
            rest = &rest[end..];
        }
        Some(selector)
    }

    fn specificity(&self) -> (usize, usize, usize) {
        (usize::from(self.id.is_some()), self.classes.len(), usize::from(self.element.is_some()))
    }

    fn matches(&self, element: &Element) -> bool {
        if self.element.as_deref().is_some_and(|name| name != element.name) {
            return false;
        }
        if self.id.as_deref().is_some_and(|id| element.attribute("id") != Some(id)) {
            return false;
        }
        if self.classes.is_empty() {
            return true;
        }
        let Some(written) = element.attribute("class") else { return false };
        self.classes.iter().all(|class| written.split_whitespace().any(|w| w == class))
    }
}

impl Sheet {
    /// Adds the rules in one `<style>` element's text.
    fn read(&mut self, text: &str, notes: &mut Vec<String>) {
        // Comments first, and the SGML comment markers old exporters wrap a
        // sheet in to hide it from browsers that predate `<style>`.
        let mut css = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("/*") {
            css.push_str(&rest[..start]);
            rest = rest[start + 2..].find("*/").map_or("", |end| &rest[start + 2 + end + 2..]);
        }
        css.push_str(rest);
        let css = css.replace("<!--", " ").replace("-->", " ");

        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let prelude = rest[..open].trim();
            // The matching brace, since an at-rule nests blocks inside its own.
            let mut depth = 0usize;
            let mut close = None;
            for (at, byte) in rest.bytes().enumerate().skip(open) {
                match byte {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(at);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { break };
            let body = &rest[open + 1..close];
            rest = &rest[close + 1..];

            if prelude.starts_with('@') {
                let name = prelude.split_whitespace().next().unwrap_or(prelude);
                notes
                    .push(format!("`{name}` in a `<style>` sheet is not supported and is ignored"));
                continue;
            }
            let mut declared = BTreeMap::new();
            declarations(body, &mut declared);
            let declared = std::rc::Rc::new(declared);
            for written in prelude.split(',') {
                match Selector::read(written) {
                    Some(selector) => {
                        self.rules.push(Rule { selector, declarations: declared.clone() });
                    }
                    None => notes.push(format!(
                        "the selector `{}` in a `<style>` sheet is more than this reads \
                         (an element, `.class` or `#id`); its rule is not applied",
                        written.trim()
                    )),
                }
            }
        }
    }

    /// Puts the rules in the order they apply in, weakest first.
    ///
    /// Stable, so rules of equal specificity keep the order they were written
    /// in and the later one wins -- across `<style>` elements as well as
    /// within one.
    fn settle(&mut self) {
        self.rules.sort_by_key(|rule| rule.selector.specificity());
    }

    /// Writes what the sheet declares for an element into `into`.
    fn apply(&self, element: &Element, into: &mut BTreeMap<String, String>) {
        for rule in &self.rules {
            if rule.selector.matches(element) {
                for (name, value) in rule.declarations.iter() {
                    into.insert(name.clone(), value.clone());
                }
            }
        }
    }
}

/// A path with every point carried through a transform.
///
/// Exact for the curves as well as the lines: an affine map of a Bézier's
/// control points is the Bézier of the mapped curve.
fn transformed(path: &Path, transform: Transform) -> Path {
    if transform == Transform::IDENTITY {
        return path.clone();
    }
    let mut builder = PathBuilder::new();
    let mut points = path.points().iter().map(|&p| transform.apply(p));
    for verb in path.verbs() {
        match verb {
            stage_core::Verb::MoveTo => {
                if let Some(p) = points.next() {
                    builder.move_to(p);
                }
            }
            stage_core::Verb::LineTo => {
                if let Some(p) = points.next() {
                    builder.line_to(p);
                }
            }
            stage_core::Verb::QuadTo => {
                if let (Some(c), Some(p)) = (points.next(), points.next()) {
                    builder.quad_to(c, p);
                }
            }
            stage_core::Verb::CubicTo => {
                if let (Some(c1), Some(c2), Some(p)) = (points.next(), points.next(), points.next())
                {
                    builder.cubic_to(c1, c2, p);
                }
            }
            stage_core::Verb::Close => {
                builder.close();
            }
        }
    }
    builder.finish()
}

/// The figure's intrinsic size.
fn intrinsic_size(root: &Element) -> Size {
    let width = root.attribute("width").and_then(length);
    let height = root.attribute("height").and_then(length);
    if let (Some(w), Some(h)) = (width, height)
        && w > 0.0
        && h > 0.0
    {
        return Size::new(Abs::pt(w), Abs::pt(h));
    }
    // Without width and height the viewBox gives the proportions, which is
    // enough: the figure is scaled to whatever the document asks for anyway.
    if let Some(view) = view_box(root) {
        let (w, h) = (view.width().to_pt(), view.height().to_pt());
        if w > 0.0 && h > 0.0 {
            return Size::new(Abs::pt(w), Abs::pt(h));
        }
    }
    Size::new(Abs::pt(1.0), Abs::pt(1.0))
}

/// The `viewBox`, as a rectangle in the file's own coordinates.
fn view_box(root: &Element) -> Option<Rect> {
    let text = root.attribute("viewBox")?;
    let n = path_data::numbers(text)?;
    if n.len() != 4 || n[2] <= 0.0 || n[3] <= 0.0 {
        return None;
    }
    Some(Rect::from_origin_size(point(n[0], n[1]), Size::new(Abs::pt(n[2]), Abs::pt(n[3]))))
}

/// Maps a `viewBox` onto the intrinsic size.
fn view_box_transform(view: Rect, size: Size) -> Transform {
    let sx = size.width.to_pt() / view.width().to_pt();
    let sy = size.height.to_pt() / view.height().to_pt();
    // Uniform, and centred: `preserveAspectRatio` defaults to `xMidYMid meet`,
    // and every asset here either omits it or asks for that.
    let scale = sx.min(sy);
    let dx = (size.width.to_pt() - view.width().to_pt() * scale) / 2.0;
    let dy = (size.height.to_pt() - view.height().to_pt() * scale) / 2.0;
    Transform::translate(Abs::pt(dx), Abs::pt(dy))
        .pre_concat(Transform::uniform_scale(scale))
        .pre_concat(Transform::translate(-view.min.x, -view.min.y))
}

/// Reads a `transform` attribute.
///
/// Several functions may be listed, and they compose left to right: the
/// leftmost is applied last, which is the opposite of reading order and the
/// usual place to get it backwards.
fn transform(text: &str) -> Option<Transform> {
    let mut out = Transform::IDENTITY;
    let mut rest = text.trim();
    let mut any = false;

    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = rest.find(')')?;
        if close < open {
            return None;
        }
        let name = rest[..open].trim();
        // The grammar path data uses, so `translate(10-5)` is two numbers; and
        // a token that is not a number fails the whole transform rather than
        // quietly becoming a different one. See `path_data::numbers`.
        let numbers = path_data::numbers(&rest[open + 1..close])?;

        let step = match (name, numbers.len()) {
            ("matrix", 6) => Some(Transform::new(
                numbers[0],
                numbers[1],
                numbers[2],
                numbers[3],
                Abs::pt(numbers[4]),
                Abs::pt(numbers[5]),
            )),
            ("translate", 1) => Some(Transform::translate(Abs::pt(numbers[0]), Abs::ZERO)),
            ("translate", 2) => {
                Some(Transform::translate(Abs::pt(numbers[0]), Abs::pt(numbers[1])))
            }
            ("scale", 1) => Some(Transform::uniform_scale(numbers[0])),
            ("scale", 2) => Some(Transform::scale(numbers[0], numbers[1])),
            ("rotate", 1) => Some(stage_core::path::rotate_about(
                stage_core::Angle::deg(numbers[0]),
                Point::ZERO,
            )),
            // `rotate(a cx cy)` turns about a point rather than the origin.
            ("rotate", 3) => Some(stage_core::path::rotate_about(
                stage_core::Angle::deg(numbers[0]),
                point(numbers[1], numbers[2]),
            )),
            ("skewX", 1) => Some(Transform::new(
                1.0,
                0.0,
                numbers[0].to_radians().tan(),
                1.0,
                Abs::ZERO,
                Abs::ZERO,
            )),
            ("skewY", 1) => Some(Transform::new(
                1.0,
                numbers[0].to_radians().tan(),
                0.0,
                1.0,
                Abs::ZERO,
                Abs::ZERO,
            )),
            _ => None,
        };
        out = out.pre_concat(step?);
        any = true;
        rest = rest[close + 1..].trim_start_matches([' ', ',', '\t', '\n', '\r']);
    }
    any.then_some(out)
}

/// Reads a paint value.
///
/// `Ok(None)` is `none` — an explicit request for no paint, which is different
/// from an absent attribute (which inherits). `Err` carries the text back so
/// the diagnostic can quote it.
fn paint(text: &str) -> Result<Option<Paint>, String> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("none") || text.eq_ignore_ascii_case("transparent") {
        return Ok(None);
    }
    match color(text) {
        Some(color) => Ok(Some(Paint::solid(color))),
        None => Err(text.to_string()),
    }
}

/// Reads a colour: `#rgb`, `#rrggbb`, `rgb(r,g,b)` or a common name.
fn color(text: &str) -> Option<Color> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return match hex.len() {
            // `#abc` is `#aabbcc`: each digit is doubled, not shifted.
            3 => {
                let d: Vec<u8> =
                    hex.chars().filter_map(|c| c.to_digit(16)).map(|d| d as u8).collect();
                (d.len() == 3).then(|| Color::rgb(d[0] * 17, d[1] * 17, d[2] * 17))
            }
            6 => {
                let v = u32::from_str_radix(hex, 16).ok()?;
                Some(Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
            }
            8 => {
                let v = u32::from_str_radix(hex, 16).ok()?;
                Some(Color::rgba((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8))
            }
            _ => None,
        };
    }
    if let Some(inner) = text.strip_prefix("rgb(").and_then(|t| t.strip_suffix(')')) {
        let parts: Vec<f64> = inner
            .split(',')
            .filter_map(|p| {
                let p = p.trim();
                match p.strip_suffix('%') {
                    Some(pct) => pct.parse::<f64>().ok().map(|v| v * 2.55),
                    None => p.parse().ok(),
                }
            })
            .collect();
        if parts.len() == 3 {
            let clamp = |v: f64| v.clamp(0.0, 255.0).round() as u8;
            return Some(Color::rgb(clamp(parts[0]), clamp(parts[1]), clamp(parts[2])));
        }
        return None;
    }
    named(text)
}

/// The colour names the decks' assets use, plus the obvious ones.
///
/// Not all 147 CSS names. The full table is a kilobyte of data to serve files
/// that do not exist yet; an unrecognised name is reported, so adding one is a
/// one-line change made when something actually needs it.
fn named(text: &str) -> Option<Color> {
    let lower = text.to_ascii_lowercase();
    Some(match lower.as_str() {
        "black" => Color::rgb(0, 0, 0),
        "white" => Color::rgb(255, 255, 255),
        "red" => Color::rgb(255, 0, 0),
        "green" => Color::rgb(0, 128, 0),
        "lime" => Color::rgb(0, 255, 0),
        "blue" => Color::rgb(0, 0, 255),
        "yellow" => Color::rgb(255, 255, 0),
        "cyan" | "aqua" => Color::rgb(0, 255, 255),
        "magenta" | "fuchsia" => Color::rgb(255, 0, 255),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "silver" => Color::rgb(192, 192, 192),
        "maroon" => Color::rgb(128, 0, 0),
        "olive" => Color::rgb(128, 128, 0),
        "navy" => Color::rgb(0, 0, 128),
        "purple" => Color::rgb(128, 0, 128),
        "teal" => Color::rgb(0, 128, 128),
        "orange" => Color::rgb(255, 165, 0),
        _ => return None,
    })
}

/// What a length attribute turned out to say.
enum Measure {
    /// A number of user units.
    User(f64),
    /// A percentage of a viewport this parser does not have.
    Percentage,
    /// Not a length: unparseable, or parseable and not finite.
    Unreadable,
}

/// Reads a length, ignoring a unit suffix.
///
/// SVG lengths may carry `px`, `pt`, `mm` and the rest. The assets use bare
/// numbers and `px`, and a user unit *is* a pixel, so the suffix is dropped
/// rather than converted — converting `pt` would be wrong here, since the
/// figure is scaled to whatever the document asks for regardless.
///
/// A **percentage** is not a length this parser can resolve: it is a fraction
/// of a viewport, and the figure has no viewport until the document places it.
/// The `%` used to be stripped like any other suffix, so `width="100%"` became
/// a hundred user units — a hundred-point-square intrinsic size, and every
/// figure written that way letterboxed at the wrong aspect ratio inside
/// whatever box the deck gave it. Answering "no length here" instead lets
/// [`intrinsic_size`] fall through to the `viewBox`, which is where the
/// proportions actually are.
///
/// **Not finite** is the other answer that is not a number: `1e400` parses
/// happily to infinity, and an infinite width reaches the geometry as a NaN one
/// subtraction later, at which point nothing on the page has a position.
fn measure(text: &str) -> Measure {
    let text = text.trim();
    if text.ends_with('%') {
        return Measure::Percentage;
    }
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic()).trim();
    match digits.parse::<f64>() {
        Ok(value) if value.is_finite() => Measure::User(value),
        _ => Measure::Unreadable,
    }
}

/// A length in user units, where there is one.
fn length(text: &str) -> Option<f64> {
    match measure(text) {
        Measure::User(value) => Some(value),
        _ => None,
    }
}

/// Reads an opacity: a number, or a percentage.
///
/// `None` for anything that is not a finite number. `f64::clamp` answers NaN
/// for a NaN, so `opacity="nan"` used to reach a group's opacity as a NaN and
/// multiply every colour under it into one.
fn fraction(text: &str) -> Option<f64> {
    let text = text.trim();
    let value = match text.strip_suffix('%') {
        Some(pct) => pct.trim().parse::<f64>().ok().map(|v| v / 100.0),
        None => text.parse::<f64>().ok(),
    }?;
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

fn point(x: f64, y: f64) -> Point {
    Point::new(Abs::pt(x), Abs::pt(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(source: &str) -> Parsed {
        parse(source).unwrap_or_else(|e| panic!("{source}: {e}"))
    }

    /// Every shape in the tree, depth first.
    fn shapes(group: &Group) -> Vec<&Shape> {
        let mut out = Vec::new();
        let mut stack: Vec<&Node> = group.children.iter().rev().collect();
        while let Some(node) = stack.pop() {
            match node {
                Node::Shape(shape) => out.push(shape),
                Node::Group(inner) => stack.extend(inner.children.iter().rev()),
                Node::Image(_) => {}
            }
        }
        out
    }

    /// The first clip in the tree, as the bounds of what it cuts to.
    fn first_clip(group: &Group) -> Option<(f64, f64, f64, f64)> {
        let mut stack = vec![group];
        while let Some(group) = stack.pop() {
            if let Some(clip) = &group.clip {
                let b = clip.tight_bounds(Transform::IDENTITY, 0.01);
                let round = |v: Abs| (v.to_pt() * 100.0).round() / 100.0;
                return Some((round(b.min.x), round(b.min.y), round(b.max.x), round(b.max.y)));
            }
            stack.extend(group.children.iter().filter_map(|node| match node {
                Node::Group(inner) => Some(inner),
                _ => None,
            }));
        }
        None
    }

    #[test]
    fn a_clip_path_written_as_a_use_still_clips() {
        // How Illustrator writes every clip it exports. The `<use>` expands to
        // a group, the union only looked at shapes sitting directly in the
        // `<clipPath>`, found none, and "no shapes" was read as "no clip": the
        // figure was drawn unclipped and nothing was said.
        let p = parsed(
            r##"<svg width="100" height="100" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <defs><rect id="r" x="10" y="20" width="30" height="40"/>
                 <clipPath id="c"><use xlink:href="#r"/></clipPath></defs>
                 <g clip-path="url(#c)"><rect width="100" height="100"/></g></svg>"##,
        );
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        assert_eq!(first_clip(&p.document.root), Some((10.0, 20.0, 40.0, 60.0)));
    }

    #[test]
    fn a_clip_path_follows_the_transforms_inside_it() {
        // A child with a transform of its own is wrapped in a group to carry
        // it, and was skipped for the same reason a `<use>` was. Three places a
        // transform can sit: on the shape, on a group around it, and on the
        // `<clipPath>` itself, which moves the whole clip.
        let clip = |inside: &str, on_clip: &str| {
            let p = parsed(&format!(
                r##"<svg width="100" height="100"><defs><clipPath id="c" {on_clip}>{inside}</clipPath></defs>
                   <g clip-path="url(#c)"><rect width="100" height="100"/></g></svg>"##
            ));
            assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
            first_clip(&p.document.root)
        };
        let moved = Some((15.0, 25.0, 25.0, 35.0));
        assert_eq!(
            clip(r##"<rect width="10" height="10" transform="translate(15 25)"/>"##, ""),
            moved
        );
        assert_eq!(
            clip(r##"<g transform="translate(15,25)"><rect width="10" height="10"/></g>"##, ""),
            moved
        );
        assert_eq!(
            clip(r##"<rect width="10" height="10"/>"##, r##"transform="translate(15 25)""##),
            moved
        );
        // And together they compose, outermost first.
        assert_eq!(
            clip(
                r##"<g transform="scale(2)"><rect width="10" height="10" transform="translate(1 2)"/></g>"##,
                r##"transform="translate(100 0)""##
            ),
            Some((102.0, 4.0, 122.0, 24.0))
        );
    }

    #[test]
    fn a_clip_is_cut_from_what_its_contents_cover_not_from_how_they_are_painted() {
        // `fill="none"` inside a `<clipPath>` is common -- the shape is there
        // for its outline -- and a shape that paints nothing used to be dropped
        // before the clip ever saw it.
        let p = parsed(
            r##"<svg width="100" height="100">
                 <defs><clipPath id="c"><rect x="5" y="5" width="20" height="20" fill="none"/></clipPath></defs>
                 <g clip-path="url(#c)"><rect width="100" height="100"/></g></svg>"##,
        );
        assert_eq!(first_clip(&p.document.root), Some((5.0, 5.0, 25.0, 25.0)));
    }

    #[test]
    fn a_clip_measured_in_bounding_boxes_is_reported_rather_than_misread() {
        // Read as user units, `width="1"` is a clip one unit square in the
        // corner of the figure, which hides it. Not implemented, so: no clip,
        // and a sentence saying so.
        let p = parsed(
            r##"<svg width="100" height="100">
                 <defs><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="1" height="1"/></clipPath></defs>
                 <g clip-path="url(#c)"><rect width="100" height="100"/></g></svg>"##,
        );
        assert_eq!(first_clip(&p.document.root), None);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("objectBoundingBox")),
            "{:?}",
            p.diagnostics
        );
    }

    fn fills(p: &Parsed) -> Vec<[u8; 3]> {
        shapes(&p.document.root)
            .iter()
            .map(|shape| {
                let c = shape.fill.expect("a fill").color.to_rgba8();
                [c[0], c[1], c[2]]
            })
            .collect()
    }

    #[test]
    fn a_style_sheet_paints_what_its_classes_name() {
        // Illustrator's default export: every colour in a sheet, every shape
        // carrying a class. `<style>` was skipped without a word and `class`
        // was never read, so the figure was a black silhouette.
        let p = parsed(
            r##"<svg width="10" height="10"><style type="text/css">
                 .st0{fill:#FF0000;}
                 .st1{fill:#00FF00;stroke:#0000FF;stroke-width:2}
               </style>
               <rect class="st0" width="5" height="5"/>
               <rect class="other st1" width="5" height="5"/>
               <rect width="5" height="5"/></svg>"##,
        );
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        assert_eq!(fills(&p), [[255, 0, 0], [0, 255, 0], [0, 0, 0]]);
        let stroked = shapes(&p.document.root)[1].stroke.expect("the sheet asked for a stroke");
        assert_eq!(stroked.0.width, Abs::pt(2.0));
    }

    #[test]
    fn a_sheet_sits_between_an_attribute_and_an_inline_style() {
        // The cascade: a presentation attribute loses to a sheet, and a sheet
        // loses to `style=`. Exporters that write two of the three rely on it.
        let p = parsed(
            r##"<svg width="10" height="10"><style>.a{fill:#00FF00}</style>
               <rect class="a" fill="#FF0000" width="5" height="5"/>
               <rect class="a" style="fill:#0000FF" width="5" height="5"/></svg>"##,
        );
        assert_eq!(fills(&p), [[0, 255, 0], [0, 0, 255]]);
    }

    #[test]
    fn the_more_specific_rule_wins_and_then_the_later_one() {
        let p = parsed(
            r##"<svg width="10" height="10">
               <style>#one{fill:#0000FF} rect.a{fill:#00FF00} .a{fill:#FF0000} rect{fill:#FFFFFF}
                      .b{fill:#FF0000} .b{fill:#00FF00}</style>
               <rect id="one" class="a" width="5" height="5"/>
               <rect class="a" width="5" height="5"/>
               <circle class="a" r="2"/>
               <rect class="b" width="5" height="5"/>
               <rect width="5" height="5"/></svg>"##,
        );
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        assert_eq!(
            fills(&p),
            [[0, 0, 255], [0, 255, 0], [255, 0, 0], [0, 255, 0], [255, 255, 255]],
            "an id, then element-and-class, then class alone, then source order, then element"
        );
    }

    #[test]
    fn a_sheet_may_be_anywhere_and_wrapped_in_anything() {
        // In `<defs>`, in CDATA, with comments, with several selectors to a
        // block, and after the shapes it styles. The universal selector is
        // what matplotlib writes.
        let p = parsed(
            r##"<svg width="10" height="10"><rect class="k" width="5" height="5"/><circle r="2"/>
               <defs><style><![CDATA[
                 /* the palette */
                 .k, circle { fill: #FF0000 !important; }
                 * { stroke-linejoin: round }
               ]]></style></defs></svg>"##,
        );
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        assert_eq!(fills(&p), [[255, 0, 0], [255, 0, 0]]);
    }

    #[test]
    fn a_selector_this_does_not_read_is_reported_and_applies_to_nothing() {
        // `g path` read as `path` would paint every path in the figure, which
        // is worse than painting none: so a selector with a combinator in it is
        // named and its rule dropped whole. The rest of the sheet still works.
        let p = parsed(
            r##"<svg width="10" height="10">
               <style>g rect{fill:#FF0000} rect:hover{fill:#FF0000} @media print{rect{fill:#FF0000}}
                      .ok{fill:#00FF00}</style>
               <g><rect width="5" height="5"/></g><rect class="ok" width="5" height="5"/></svg>"##,
        );
        assert_eq!(fills(&p), [[0, 0, 0], [0, 255, 0]]);
        let said = |what: &str| p.diagnostics.iter().any(|d| d.message.contains(what));
        assert!(said("`g rect`"), "{:?}", p.diagnostics);
        assert!(said("`rect:hover`"), "{:?}", p.diagnostics);
        assert!(said("`@media`"), "{:?}", p.diagnostics);
    }

    #[test]
    fn a_dashed_line_says_it_is_being_drawn_solid() {
        // Not implemented, and in a scientific figure a dashed line is usually
        // a different *kind* of line. Once for the file, however many there
        // are, and not at all for a figure with none.
        let p = parsed(
            r##"<svg width="10" height="10"><g stroke="#000" stroke-dasharray="4 2">
               <path d="M0 0L5 5"/><path d="M0 5L5 0"/></g></svg>"##,
        );
        let about: Vec<_> =
            p.diagnostics.iter().filter(|d| d.message.contains("stroke-dasharray")).collect();
        assert_eq!(about.len(), 1, "{:?}", p.diagnostics);
        assert_eq!(shapes(&p.document.root).len(), 2, "and the lines are still drawn");

        let p = parsed(
            r##"<svg width="10" height="10"><path d="M0 0L5 5" stroke="#000" stroke-dasharray="none"/></svg>"##,
        );
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    }

    #[test]
    fn a_missing_arrowhead_is_reported() {
        let p = parsed(
            r##"<svg width="10" height="10"><defs><marker id="m"><path d="M0 0L2 1L0 2z"/></marker></defs>
               <path d="M0 0L5 5" stroke="#000" style="marker-end:url(#m)"/>
               <line x2="5" stroke="#000" marker-start="url(#m)"/></svg>"##,
        );
        let about: Vec<_> =
            p.diagnostics.iter().filter(|d| d.message.contains("markers")).collect();
        assert_eq!(about.len(), 1, "{:?}", p.diagnostics);
    }

    #[test]
    fn an_image_used_many_times_is_decoded_once() {
        let p = parsed(
            r##"<svg><defs><image id="i" href="data:image/png;base64,iVBORw0KGgo=" width="8" height="8"/></defs>
               <use href="#i"/><use href="#i" x="9"/></svg>"##,
        );
        fn images<'a>(group: &'a Group, into: &mut Vec<&'a Image>) {
            for child in &group.children {
                match child {
                    Node::Group(group) => images(group, into),
                    Node::Image(image) => into.push(image),
                    Node::Shape(_) => {}
                }
            }
        }
        let mut found = Vec::new();
        images(&p.document.root, &mut found);
        assert_eq!(found.len(), 2);
        assert!(Arc::ptr_eq(&found[0].data, &found[1].data));
    }

    #[test]
    fn an_image_is_faded_and_clipped_without_having_to_be_moved_as_well() {
        // `opacity` and `clip-path` on an `<image>` were read only when the
        // element also carried a `transform`, since that was the one thing
        // that got it a group to put them on.
        let png = "data:image/png;base64,iVBORw0KGgo=";
        let p = parsed(&format!(
            r##"<svg width="10" height="10" xmlns:xlink="http://www.w3.org/1999/xlink">
               <defs><clipPath id="c"><rect width="4" height="4"/></clipPath></defs>
               <image xlink:href="{png}" width="8" height="8" opacity="0.5" clip-path="url(#c)"/></svg>"##
        ));
        let Node::Group(group) = &p.document.root.children[0] else {
            panic!("an image with an opacity is wrapped: {:?}", p.document.root.children)
        };
        assert!((group.opacity - 0.5).abs() < 1e-6);
        assert!(group.clip.is_some());
        assert!(matches!(group.children[0], Node::Image(_)));
    }

    #[test]
    fn a_stroke_of_no_width_does_not_take_the_stroke_away_from_what_is_inside() {
        // `stroke-width="0"` used to clear the stroke *paint*, which is
        // inherited: the group lost its stroke, correctly, and so did the child
        // that set its own width back, which is not what the file says.
        let p = parsed(
            r##"<svg width="10" height="10"><g stroke="#FF0000" stroke-width="0">
               <path d="M0 0L5 5"/><path d="M0 5L5 0" stroke-width="2"/></g></svg>"##,
        );
        let shapes = shapes(&p.document.root);
        assert_eq!(shapes.len(), 2);
        assert!(shapes[0].stroke.is_none(), "no width, no stroke");
        let (stroke, paint) = shapes[1].stroke.expect("the child asked for one");
        assert_eq!(stroke.width, Abs::pt(2.0));
        assert_eq!(paint.color.to_rgba8()[..3], [255, 0, 0], "in the colour it inherited");
    }

    #[test]
    fn numbers_run_together_are_read_in_transforms_points_and_view_boxes() {
        // What a minifier writes. Splitting on separators made `10-5` one
        // token that was not a number; the transform was reported and dropped,
        // the polygon lost a point, the viewBox was ignored.
        let p = parsed(
            r##"<svg width="10" height="20" viewBox="0 0 100-.5e1 200">
               <g transform="translate(10-5)"><polygon points="0,0 10-5 .5.5"/></g></svg>"##,
        );
        // A viewBox with a negative width is not one, and says nothing about
        // the transform and the points, which are what is being asked.
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert_eq!(group.transform, Transform::translate(Abs::pt(10.0), Abs::pt(-5.0)));
        let Node::Shape(shape) = &group.children[0] else { panic!("a polygon") };
        assert_eq!(shape.path.points().len(), 3, "three points, the last of them (.5, .5)");
        assert_eq!(shape.path.points()[2], point(0.5, 0.5));

        let p = parsed(r##"<svg viewBox="0 0 40-20 40"><rect width="1" height="1"/></svg>"##);
        assert_eq!(p.document.size, Size::new(Abs::pt(1.0), Abs::pt(1.0)), "a negative width");
        let p = parsed(r##"<svg viewBox="0,0,40.5.5"><rect width="1" height="1"/></svg>"##);
        assert_eq!(p.document.size, Size::new(Abs::pt(40.5), Abs::pt(0.5)));
    }

    #[test]
    fn a_transform_with_something_that_is_not_a_number_in_it_is_refused_whole() {
        // `scale(2 x)` used to lose the `x`, become one number, and be read as
        // a uniform scale by two -- a transform the file never asked for,
        // applied with nothing said.
        let p = parsed(
            r##"<svg width="10" height="10"><g transform="scale(2 x)"><rect width="1" height="1"/></g></svg>"##,
        );
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert_eq!(group.transform, Transform::IDENTITY);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("scale(2 x)")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn a_rect_with_no_fill_is_black() {
        // SVG's initial fill is black, not transparent. The decks put an
        // unfilled rect behind each pie chart.
        let p = parsed(r##"<svg width="10" height="10"><rect width="10" height="10"/></svg>"##);
        let shapes = shapes(&p.document.root);
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].fill.map(|f| f.color), Some(Color::BLACK));
        assert!(shapes[0].stroke.is_none(), "and no stroke unless asked for");
    }

    #[test]
    fn fill_none_is_not_the_same_as_no_fill_attribute() {
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="10" height="10" fill="none" stroke="red"/></svg>"##,
        );
        let shapes = shapes(&p.document.root);
        assert!(shapes[0].fill.is_none());
        assert!(shapes[0].stroke.is_some());
    }

    #[test]
    fn paint_inherits_from_the_enclosing_group() {
        let p = parsed(
            r##"<svg width="10" height="10"><g fill="#FF0000"><rect width="5" height="5"/></g></svg>"##,
        );
        let shapes = shapes(&p.document.root);
        assert_eq!(shapes[0].fill.map(|f| f.color.to_rgba8()[..3].to_vec()), Some(vec![255, 0, 0]));
    }

    #[test]
    fn a_child_overrides_what_it_inherits() {
        let p = parsed(
            r##"<svg width="10" height="10"><g fill="#FF0000"><rect width="5" height="5" fill="#00FF00"/></g></svg>"##,
        );
        let shapes = shapes(&p.document.root);
        assert_eq!(shapes[0].fill.map(|f| f.color.to_rgba8()[..3].to_vec()), Some(vec![0, 255, 0]));
    }

    #[test]
    fn the_even_odd_rule_is_carried_onto_the_paint() {
        // The pie charts specify it, and with the wrong rule a wedge that
        // crosses itself fills the wrong region.
        let p = parsed(
            r##"<svg width="10" height="10"><path d="M0 0L10 0L10 10Z" fill-rule="evenodd"/></svg>"##,
        );
        assert_eq!(shapes(&p.document.root)[0].fill.map(|f| f.fill_rule), Some(FillRule::EvenOdd));
    }

    #[test]
    fn stroke_properties_are_read() {
        let p = parsed(
            r##"<svg width="10" height="10"><path d="M0 0L10 0" stroke="#000000"
               stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round"
               stroke-miterlimit="10"/></svg>"##,
        );
        let (stroke, _) = shapes(&p.document.root)[0].stroke.expect("a stroke");
        assert!((stroke.width.to_pt() - 3.5).abs() < 1e-9);
        assert_eq!(stroke.cap, LineCap::Round);
        assert_eq!(stroke.join, LineJoin::Round);
        assert!((stroke.miter_limit - 10.0).abs() < 1e-9);
    }

    #[test]
    fn colours_are_read_in_every_form_the_assets_use() {
        assert_eq!(color("#FF0000").map(|c| c.to_rgba8()[..3].to_vec()), Some(vec![255, 0, 0]));
        // `#abc` doubles each digit rather than shifting it: `#0f0` is pure
        // green, not half green.
        assert_eq!(color("#0f0").map(|c| c.to_rgba8()[..3].to_vec()), Some(vec![0, 255, 0]));
        assert_eq!(
            color("rgb(0, 128, 255)").map(|c| c.to_rgba8()[..3].to_vec()),
            Some(vec![0, 128, 255])
        );
        assert_eq!(color("red").map(|c| c.to_rgba8()[..3].to_vec()), Some(vec![255, 0, 0]));
        assert!(color("chartreuse").is_none(), "an unlisted name is reported, not guessed");
    }

    #[test]
    fn an_unknown_colour_is_reported_rather_than_dropped() {
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" fill="chartreuse"/></svg>"##,
        );
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("chartreuse")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn transforms_compose_left_to_right() {
        // The leftmost function is applied *last*, which is the opposite of
        // reading order and the usual place to get it backwards.
        let t = transform("translate(10 0) scale(2)").expect("parses");
        let p = t.apply(point(1.0, 0.0));
        assert!((p.x.to_pt() - 12.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn every_transform_function_the_assets_use_is_read() {
        assert!(transform("matrix(1 0 0 1 5 5)").is_some());
        assert!(transform("translate(5)").is_some());
        assert!(transform("rotate(45)").is_some());
        assert!(transform("rotate(45 10 10)").is_some());
        assert!(transform("scale(2 3)").is_some());
        assert!(transform("skewX(10)").is_some());
        assert!(transform("nonsense(1)").is_none());
    }

    #[test]
    fn a_viewbox_maps_the_files_coordinates_onto_its_size() {
        // rgb.svg is 504 wide with a viewBox of the same size, so the mapping
        // is the identity; a mismatched one has to scale.
        let p = parsed(
            r##"<svg width="100" height="100" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"##,
        );
        let corner = p.document.root.transform.apply(point(50.0, 50.0));
        assert!((corner.x.to_pt() - 100.0).abs() < 1e-9, "{corner:?}");
    }

    #[test]
    fn the_intrinsic_size_falls_back_to_the_viewbox() {
        let p = parsed(r##"<svg viewBox="0 0 40 20"><rect width="1" height="1"/></svg>"##);
        assert!((p.document.size.width.to_pt() - 40.0).abs() < 1e-9);
        assert!((p.document.size.height.to_pt() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn definitions_are_not_drawn_where_they_sit() {
        let p = parsed(
            r##"<svg width="10" height="10"><defs><rect id="r" width="5" height="5"/></defs></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty(), "a def draws nothing on its own");
    }

    #[test]
    fn use_instantiates_a_definition() {
        let p = parsed(
            r##"<svg width="10" height="10"><defs><rect id="r" width="5" height="5"/></defs>
               <use xlink:href="#r" x="3" y="3"/></svg>"##,
        );
        assert_eq!(shapes(&p.document.root).len(), 1, "the definition should be drawn once");
    }

    #[test]
    fn a_use_that_refers_to_itself_is_reported_rather_than_expanding_forever() {
        let p =
            parsed(r##"<svg width="10" height="10"><g id="a"><use xlink:href="#a"/></g></svg>"##);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("refer to itself")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn an_unsupported_element_is_named() {
        let p = parsed(r##"<svg width="10" height="10"><foreignObject/></svg>"##);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("foreignObject")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn a_style_declaration_beats_the_matching_attribute() {
        // Exporters emit presentation attributes and `style` interchangeably,
        // and the cascade puts `style` above the attribute.
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" style="fill:#FF0000"/></svg>"##,
        );
        assert_eq!(
            shapes(&p.document.root)[0].fill.map(|f| f.color.to_rgba8()[..3].to_vec()),
            Some(vec![255, 0, 0])
        );
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" fill="#00FF00" style="fill:#FF0000"/></svg>"##,
        );
        assert_eq!(
            shapes(&p.document.root)[0].fill.map(|f| f.color.to_rgba8()[..3].to_vec()),
            Some(vec![255, 0, 0]),
            "the declaration wins over the attribute"
        );
    }

    #[test]
    fn fill_opacity_reaches_the_paint() {
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" fill="#FF0000" fill-opacity="0.5"/></svg>"##,
        );
        let fill = shapes(&p.document.root)[0].fill.expect("a fill");
        assert!((fill.opacity - 0.5).abs() < 1e-6, "{}", fill.opacity);
    }

    #[test]
    fn fill_opacity_is_inherited_rather_than_folded_into_the_paint() {
        // A child that sets its own `fill` replaces the paint, and must keep
        // the group's `fill-opacity`: it is an inherited property, not
        // something baked into the colour above.
        let p = parsed(
            r##"<svg width="10" height="10"><g fill-opacity="0.5"><rect width="5" height="5" fill="#FF0000"/></g></svg>"##,
        );
        let fill = shapes(&p.document.root)[0].fill.expect("a fill");
        assert!((fill.opacity - 0.5).abs() < 1e-6, "a child `fill` must not reset it: {fill:?}");

        // And a child that restates it *overrides* rather than compounding —
        // 0.5 inside 0.5 is 0.5, not 0.25. Compounding is what `opacity` on a
        // group does, which is a different property.
        let p = parsed(
            r##"<svg width="10" height="10"><g fill-opacity="0.5"><rect width="5" height="5" fill="#FF0000" fill-opacity="0.5"/></g></svg>"##,
        );
        let fill = shapes(&p.document.root)[0].fill.expect("a fill");
        assert!((fill.opacity - 0.5).abs() < 1e-6, "{fill:?}");
    }

    #[test]
    fn stroke_opacity_reaches_the_stroke_paint() {
        let p = parsed(
            r##"<svg width="10" height="10"><g stroke-opacity="0.25"><path d="M0 0L5 5" stroke="#000000"/></g></svg>"##,
        );
        let (_, paint) = shapes(&p.document.root)[0].stroke.expect("a stroke");
        assert!((paint.opacity - 0.25).abs() < 1e-6, "{paint:?}");
    }

    #[test]
    fn display_none_in_a_style_attribute_hides_the_subtree() {
        // Inkscape writes hidden layers exactly this way. Drawing them puts
        // the author's scratch work on the screen.
        let p = parsed(
            r##"<svg width="10" height="10"><g style="display:none"><rect width="5" height="5"/></g></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty(), "{:?}", p.diagnostics);
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" display="none"/></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty());
    }

    #[test]
    fn visibility_hidden_hides_a_shape_and_a_descendant_may_undo_it() {
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" style="visibility:hidden"/></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty());

        // Unlike `display`, `visibility` is inherited and a descendant can set
        // it back.
        let p = parsed(
            r##"<svg width="10" height="10"><g visibility="hidden"><rect width="5" height="5" visibility="visible"/></g></svg>"##,
        );
        assert_eq!(shapes(&p.document.root).len(), 1);
    }

    #[test]
    fn opacity_and_clip_path_are_read_from_a_style_attribute() {
        let p = parsed(
            r##"<svg width="10" height="10"><g style="opacity:0.5"><rect width="5" height="5"/></g></svg>"##,
        );
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert!((group.opacity - 0.5).abs() < 1e-6, "{}", group.opacity);

        let p = parsed(
            r##"<svg width="10" height="10"><defs><clipPath id="c"><rect width="4" height="4"/></clipPath></defs>
               <g style="clip-path:url(#c)"><rect width="5" height="5"/></g></svg>"##,
        );
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert!(group.clip.is_some(), "{:?}", p.diagnostics);
    }

    #[test]
    fn a_clip_path_that_refers_to_itself_is_reported_rather_than_recursing() {
        let p = parsed(
            r##"<svg width="10" height="10"><defs><clipPath id="c">
                 <rect width="4" height="4" clip-path="url(#c)"/></clipPath></defs>
               <g clip-path="url(#c)"><rect width="5" height="5"/></g></svg>"##,
        );
        // A clip on something *inside* a `<clipPath>` is no longer followed at
        // all -- it would need two paths intersected -- so the reference back
        // is never taken and what is reported is that. Either way: a sentence,
        // and no recursion.
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("inside a `<clipPath>`")),
            "{:?}",
            p.diagnostics
        );
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert!(group.clip.is_some(), "and the clip itself still clips");
    }

    #[test]
    fn a_use_that_branches_through_itself_is_bounded_by_the_node_budget() {
        // Two self-references at each level reach the depth cap only after
        // 2³² expansions, so the depth cap alone does not save this file. The
        // total budget does, and it must say why it stopped.
        let started = std::time::Instant::now();
        let p = parsed(
            r##"<svg width="10" height="10"><g id="a"><use href="#a"/><use href="#a"/></g></svg>"##,
        );
        assert!(started.elapsed().as_secs() < 10, "it must finish, not merely terminate");
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("expands to more than")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn a_shape_with_neither_fill_nor_stroke_is_skipped() {
        let p = parsed(
            r##"<svg width="10" height="10"><rect width="5" height="5" fill="none"/></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty());
    }

    /// Parses on a thread with a two-megabyte stack.
    ///
    /// The bound under test is the recursion, and a test harness thread has
    /// enough stack to let a parser that recurses a thousand deep look fine. A
    /// stack overflow aborts the whole process rather than failing one test, so
    /// a failure here is a hard stop with no message — which is exactly the
    /// behaviour these files used to produce in a deck.
    fn on_a_small_stack(source: String) -> Parsed {
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || parse(&source).expect("parses"))
            .expect("a thread")
            .join()
            .expect("parsing must not overflow the stack")
    }

    /// The deepest run of nested groups in a document.
    fn nesting(group: &Group) -> usize {
        1 + group
            .children
            .iter()
            .map(|node| match node {
                Node::Group(inner) => nesting(inner),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn a_chain_of_clip_paths_is_bounded_even_though_none_repeats() {
        // The self-reference guard asks whether an id is already open, which a
        // chain of *distinct* ids answers no to at every step. A thousand of
        // them in seventy kilobytes recursed a thousand frames deep and
        // overflowed the stack: no diagnostic, no figure, and the process gone.
        let mut source = String::from(r##"<svg width="10" height="10"><defs>"##);
        source.push_str(r##"<clipPath id="c0"><rect width="9" height="9"/></clipPath>"##);
        for i in 1..1000 {
            source.push_str(&format!(
                r##"<clipPath id="c{i}"><rect width="9" height="9" clip-path="url(#c{})"/></clipPath>"##,
                i - 1
            ));
        }
        source.push_str(
            r##"</defs><g clip-path="url(#c999)"><rect width="5" height="5"/></g></svg>"##,
        );
        let p = on_a_small_stack(source);
        // It parsed, on a stack that the recursion used to run off the end of.
        // The chain is not followed now -- a clip on a `<clipPath>`'s contents
        // is reported and left -- so what bounds it is that nothing descends,
        // and the report is one sentence rather than a thousand.
        let about_nesting: Vec<_> =
            p.diagnostics.iter().filter(|d| d.message.contains("inside a `<clipPath>`")).collect();
        assert_eq!(about_nesting.len(), 1, "{:?}", &p.diagnostics[..p.diagnostics.len().min(3)]);
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert!(group.clip.is_some());
    }

    #[test]
    fn a_use_of_a_deep_target_is_bounded_by_nesting_rather_than_by_reference_count() {
        // `MAX_USE_DEPTH` counts references, and each reference re-enters the
        // *whole* target subtree — so a target eighty groups deep multiplies
        // the cap by eighty. Six hundred bytes, and the stack was gone.
        let mut source = String::from(r##"<svg width="10" height="10"><defs><g id="a">"##);
        source.push_str(&"<g>".repeat(80));
        source.push_str(r##"<use xlink:href="#a"/>"##);
        source.push_str(&"</g>".repeat(80));
        source.push_str(r##"</g></defs><use xlink:href="#a"/></svg>"##);
        let p = on_a_small_stack(source);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("nests more than")),
            "{:?}",
            &p.diagnostics[..p.diagnostics.len().min(3)]
        );
        assert!(nesting(&p.document.root) <= MAX_DEPTH + 2, "{}", nesting(&p.document.root));
    }

    #[test]
    fn many_uses_of_one_large_definition_are_charged_for_what_they_expand() {
        // Twenty thousand references to a four-thousand-element definition.
        // Every one of them used to deep-copy the target — thirty-four seconds,
        // no diagnostic, and a definition that draws nothing anyway — because
        // the budget charged a reference one element regardless of what it
        // named.
        let mut source = String::from(r##"<svg width="10" height="10"><defs id="d">"##);
        source.push_str(&r##"<rect width="1" height="1"/>"##.repeat(4000));
        source.push_str("</defs>");
        source.push_str(&r##"<use xlink:href="#d"/>"##.repeat(20_000));
        source.push_str("</svg>");
        let p = parsed(&source);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("expands to more than")),
            "{:?}",
            &p.diagnostics[..p.diagnostics.len().min(3)]
        );
    }

    #[test]
    fn nine_hundred_nested_ids_cost_what_they_are_rather_than_their_square() {
        // Every element carrying an `id` was cloned into `defs`, subtree and
        // all, so a chain of nested ids copied the whole remainder of the
        // document once per level. Nothing is copied now, and the drawing stops
        // at the nesting cap.
        let mut source = String::from(r##"<svg width="10" height="10">"##);
        for i in 0..900 {
            source.push_str(&format!(r##"<g id="g{i}">"##));
        }
        source.push_str(r##"<rect width="5" height="5"/>"##);
        source.push_str(&"</g>".repeat(900));
        source.push_str("</svg>");
        let p = on_a_small_stack(source);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("nests more than")),
            "{:?}",
            &p.diagnostics[..p.diagnostics.len().min(3)]
        );
        // The rect is past the cap, so nothing is drawn — and every group above
        // it is empty, so nothing is kept either.
        assert!(shapes(&p.document.root).is_empty());
        assert!(nesting(&p.document.root) <= MAX_DEPTH + 2, "{}", nesting(&p.document.root));
    }

    #[test]
    fn the_roots_own_presentation_attributes_are_read() {
        // `<svg fill="#ff0000"><rect/></svg>` drew a black rectangle: the root
        // was walked for its children and never for what it says, so its paint
        // reached nothing and the rect fell back to SVG's initial black.
        let p = parsed(
            r##"<svg width="10" height="10" fill="#FF0000"><rect width="5" height="5"/></svg>"##,
        );
        assert_eq!(
            shapes(&p.document.root)[0].fill.map(|f| f.color.to_rgba8()[..3].to_vec()),
            Some(vec![255, 0, 0]),
            "{:?}",
            p.diagnostics
        );

        // And its opacity, and its clip, from either spelling.
        let p = parsed(
            r##"<svg width="10" height="10" style="opacity:0.5"><rect width="5" height="5"/></svg>"##,
        );
        assert!((p.document.root.opacity - 0.5).abs() < 1e-6, "{}", p.document.root.opacity);

        let p = parsed(
            r##"<svg width="10" height="10" clip-path="url(#c)"><defs><clipPath id="c"><rect width="4" height="4"/></clipPath></defs>
               <rect width="5" height="5"/></svg>"##,
        );
        assert!(p.document.root.clip.is_some(), "{:?}", p.diagnostics);

        // A `viewBox` still maps onto the intrinsic size, underneath all of it.
        let p = parsed(
            r##"<svg width="100" height="100" viewBox="0 0 50 50" fill="#00FF00"><rect width="50" height="50"/></svg>"##,
        );
        let corner = p.document.root.transform.apply(point(50.0, 50.0));
        assert!((corner.x.to_pt() - 100.0).abs() < 1e-9, "{corner:?}");
    }

    #[test]
    fn a_percentage_is_not_a_length() {
        // `width="100%"` used to have its `%` stripped like a unit suffix and
        // become a hundred user units, so a figure written that way was a
        // hundred-point square whatever shape it really was — and then
        // letterboxed inside the box the deck gave it.
        let p = parsed(
            r##"<svg width="100%" height="100%" viewBox="0 0 40 20"><rect width="1" height="1"/></svg>"##,
        );
        assert!((p.document.size.width.to_pt() - 40.0).abs() < 1e-9, "{:?}", p.document.size);
        assert!((p.document.size.height.to_pt() - 20.0).abs() < 1e-9);
        // And nothing is said about it: a percentage with a `viewBox` beside it
        // is how a scalable figure is written, not a fault.
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);

        // With no `viewBox` there is nothing left to take the shape from, and
        // that is worth a word.
        let p = parsed(r##"<svg width="100%" height="100%"><rect width="1" height="1"/></svg>"##);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("what shape it is")),
            "{:?}",
            p.diagnostics
        );

        // Where the figure does have to resolve one, it says so rather than
        // quietly using the number.
        let p = parsed(
            r##"<svg width="10" height="10"><path d="M0 0L5 5" stroke="#000000" stroke-width="50%"/></svg>"##,
        );
        let (stroke, _) = shapes(&p.document.root)[0].stroke.expect("a stroke");
        assert!((stroke.width.to_pt() - 1.0).abs() < 1e-9, "the default, not fifty");
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("percentage")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn a_use_of_a_symbol_draws_it_rather_than_nothing() {
        // A `<symbol>` is a template: it draws nothing where it sits, which is
        // exactly what the list of definitions says — so a `<use>` of one
        // reached that list and drew nothing at all, silently. An icon sheet is
        // the commonest SVG there is and every one of them came out empty.
        let p = parsed(
            r##"<svg width="20" height="20"><defs>
                 <symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#FF0000"/></symbol>
               </defs><use xlink:href="#s" width="20" height="20"/></svg>"##,
        );
        assert_eq!(shapes(&p.document.root).len(), 1, "{:?}", p.diagnostics);
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        // The `viewBox` is honoured, so the ten-unit rect covers the twenty
        // units the `<use>` asked for.
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        let corner = group.transform.apply(point(10.0, 10.0));
        assert!((corner.x.to_pt() - 20.0).abs() < 1e-9, "{corner:?}");

        // A nested `<svg>` used the same way draws too.
        let p = parsed(
            r##"<svg width="20" height="20"><defs><svg id="s"><rect width="4" height="4"/></svg></defs>
               <use xlink:href="#s"/></svg>"##,
        );
        assert_eq!(shapes(&p.document.root).len(), 1, "{:?}", p.diagnostics);

        // Anything else a definition can be is named rather than drawn or
        // silently skipped.
        let p = parsed(
            r##"<svg width="20" height="20"><defs><clipPath id="c"><rect width="4" height="4"/></clipPath></defs>
               <use xlink:href="#c"/></svg>"##,
        );
        assert!(shapes(&p.document.root).is_empty());
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("definition rather than")),
            "{:?}",
            p.diagnostics
        );
    }

    #[test]
    fn a_value_that_is_not_a_number_does_not_become_one() {
        // `f64::clamp` answers NaN for a NaN, so `opacity="nan"` reached the
        // group as a NaN — and a NaN opacity multiplies every colour under it
        // into nothing, with no diagnostic anywhere.
        let p = parsed(
            r##"<svg width="10" height="10"><g opacity="nan"><rect width="5" height="5"/></g></svg>"##,
        );
        let Node::Group(group) = &p.document.root.children[0] else { panic!("a group") };
        assert!(group.opacity.is_finite(), "{}", group.opacity);
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("not an opacity")),
            "{:?}",
            p.diagnostics
        );

        // And `1e400` is a perfectly good `f64` parse that produces infinity,
        // which reaches the geometry as a NaN one subtraction later.
        let p = parsed(r##"<svg width="10" height="10"><rect width="1e400" height="5"/></svg>"##);
        assert!(shapes(&p.document.root).is_empty());
        assert!(
            p.diagnostics.iter().any(|d| d.message.contains("not a length")),
            "{:?}",
            p.diagnostics
        );
        assert!(p.document.size.width.to_pt().is_finite());
    }

    #[test]
    fn hostile_input_never_panics() {
        for source in [
            "<svg/>",
            r##"<svg width="0" height="0"/>"##,
            r##"<svg viewBox="0 0 0 0"><rect/></svg>"##,
            r##"<svg><path d=""/></svg>"##,
            r##"<svg><path/></svg>"##,
            r##"<svg><rect width="-5" height="5"/></svg>"##,
            r##"<svg><circle r="-1"/></svg>"##,
            r##"<svg><polygon points="1"/></svg>"##,
            r##"<svg><use/></svg>"##,
            r##"<svg><use xlink:href="#nope"/></svg>"##,
            r##"<svg><image/></svg>"##,
            r##"<svg><g transform="matrix(1)"/></svg>"##,
            r##"<svg><g clip-path="url(#nope)"><rect width="1" height="1"/></g></svg>"##,
        ] {
            let _ = parse(source);
        }
    }
}
