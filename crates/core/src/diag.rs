//! Source locations and diagnostics.
//!
//! AGENTS.md §34 is unusually specific: diagnostics must carry source location,
//! object id, invalid property, missing asset, font failure, math parse failure
//! and layout failure — and the system must **never crash on a malformed
//! presentation if a useful diagnostic can be produced**.
//!
//! That requirement shapes the API. Fallible operations throughout the project
//! return `Option`/`Result` and record a [`Diagnostic`], rather than panicking
//! or silently substituting a default. A presentation that renders the wrong
//! thing quietly is worse than one that says what went wrong: the first is
//! discovered on stage, the second at compile time.
//!
//! §66 additionally asks that the mapping from source location to AST node to
//! scene node be preserved, which is why [`Span`] is a first-class value
//! carried through evaluation rather than reconstructed for error messages.

use crate::ids::{Name, NodeId};
use std::fmt::{self, Debug, Display};

/// Identifies one source file within a compilation.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SourceId(pub u32);

/// A byte range within a source file.
///
/// Byte offsets rather than line/column because they are cheap to produce
/// during lexing and stable under edits elsewhere in the file. Line and column
/// are computed only when a diagnostic is actually rendered for a human.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// The file this span refers to.
    pub source: SourceId,
    /// The start byte offset, inclusive.
    pub start: u32,
    /// The end byte offset, exclusive.
    pub end: u32,
}

/// Where in a deck's source a thing was written.
///
/// §66 asks that a mapping from source location to scene node survive, so that
/// a runtime diagnostic can say which line produced the object it is about.
/// [`Span`] was built for that and is byte offsets into a parsed file — the
/// shape a markup front end produces. A deck is a Rust *program* (§15b), so
/// nothing parses it here and no span was ever set: `rustc` compiles it, and
/// the location comes from `#[track_caller]` instead.
///
/// `file` is `&'static str` because that is what `Location::caller` yields, so
/// this costs nothing to carry and needs no table of file names.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Origin {
    /// The source file, as `rustc` recorded it.
    pub file: &'static str,
    /// The line, from one.
    pub line: u32,
    /// The column, from one.
    pub column: u32,
}

impl Origin {
    /// Where the caller of the calling function is.
    ///
    /// Only meaningful inside a `#[track_caller]` function, which is where every
    /// use of this belongs: the interesting location is the *deck's*, not the
    /// builder's.
    #[track_caller]
    #[must_use]
    pub fn caller() -> Self {
        Self::of(std::panic::Location::caller())
    }

    /// A location as an origin.
    #[must_use]
    pub const fn of(location: &'static std::panic::Location<'static>) -> Self {
        Self { file: location.file(), line: location.line(), column: location.column() }
    }

    /// Just the file's name, without the path that leads to it.
    ///
    /// What an overlay has room for. The path is relative to wherever the deck
    /// was compiled from, which is rarely where it is being presented.
    #[must_use]
    pub fn basename(&self) -> &'static str {
        self.file.rsplit(['/', '\\']).next().unwrap_or(self.file)
    }
}

impl std::fmt::Display for Origin {
    /// `playground.rs:99`, which is what a terminal will turn into a link.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.basename(), self.line)
    }
}

impl Span {
    /// A span used for synthesised content that has no source location.
    pub const DETACHED: Self = Self { source: SourceId(u32::MAX), start: 0, end: 0 };

    /// Creates a span.
    #[inline]
    pub const fn new(source: SourceId, start: u32, end: u32) -> Self {
        Self { source, start, end }
    }

    /// Whether the span refers to real source text.
    #[inline]
    pub fn is_detached(self) -> bool {
        self.source == SourceId(u32::MAX)
    }

    /// The length in bytes.
    #[inline]
    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// Whether the span covers no bytes.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The smallest span covering both, or `None` if they are in different
    /// files.
    ///
    /// Returns `None` rather than picking one arbitrarily, because a span that
    /// silently claims the wrong file points the user at innocent code.
    #[inline]
    pub fn join(self, other: Self) -> Option<Self> {
        (self.source == other.source).then(|| Self {
            source: self.source,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        })
    }

    /// Resolves to a 1-based line and column by counting through the file text.
    ///
    /// Columns count UTF-8 *characters*, not bytes, so a column number lines up
    /// with what an editor shows for non-ASCII source — and both decks contain
    /// Greek and emoji directly in the source text.
    pub fn line_col(self, text: &str) -> (usize, usize) {
        let offset = (self.start as usize).min(text.len());
        let mut line = 1;
        let mut col = 1;
        for ch in text[..offset].chars() {
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col)
    }
}

impl Debug for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_detached() {
            write!(f, "<detached>")
        } else {
            write!(f, "{}:{}..{}", self.source.0, self.start, self.end)
        }
    }
}

/// How serious a diagnostic is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Severity {
    /// Informational; the presentation is fine.
    Info,
    /// Something is suspect but the presentation still renders.
    ///
    /// A substituted font belongs here: the deck will display, but not as
    /// authored, and the presenter must be told before they are on stage.
    Warning,
    /// The presentation cannot be rendered as written.
    Error,
}

impl Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        };
        f.write_str(s)
    }
}

/// A single problem, with enough context to act on it.
#[derive(Clone, PartialEq, Debug)]
pub struct Diagnostic {
    /// How serious it is.
    pub severity: Severity,
    /// What went wrong, phrased for the deck author.
    pub message: String,
    /// Where in the source it happened.
    pub span: Span,
    /// The scene object involved, when there is one (§34).
    pub node: Option<NodeId>,
    /// The authored name of the object involved, when it has one.
    pub name: Option<Name>,
    /// Additional context, such as which fallback was used instead.
    pub notes: Vec<String>,
    /// What the author can actually do about it.
    ///
    /// Separate from `notes` because the distinction matters to a reader under
    /// time pressure: a note explains, a help fixes. Rendered last, so the
    /// actionable line is the one left on screen.
    pub helps: Vec<String>,
}

impl Diagnostic {
    /// Creates a diagnostic.
    pub fn new(severity: Severity, span: Span, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
            span,
            node: None,
            name: None,
            notes: Vec::new(),
            helps: Vec::new(),
        }
    }

    /// Creates an error.
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, span, message)
    }

    /// Creates a warning.
    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, span, message)
    }

    /// Creates an informational diagnostic.
    pub fn info(span: Span, message: impl Into<String>) -> Self {
        Self::new(Severity::Info, span, message)
    }

    /// Attaches the scene object involved.
    #[must_use]
    pub fn with_node(mut self, node: NodeId) -> Self {
        self.node = Some(node);
        self
    }

    /// Attaches the authored name involved.
    #[must_use]
    pub fn with_name(mut self, name: Name) -> Self {
        self.name = Some(name);
        self
    }

    /// Adds a clarifying note: something the reader needs to know.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds a help line: something the reader can do about it.
    #[must_use]
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.helps.push(help.into());
        self
    }

    /// Renders the diagnostic against its source, with the offending text
    /// quoted and underlined.
    ///
    /// §34 requires diagnostics that carry a source location. A location is a
    /// number; *showing the line* is what makes it usable, and these will be
    /// read by an author editing a deck, not by a compiler engineer reading
    /// offsets.
    ///
    /// Falls back to the plain `Display` form when the span is detached or
    /// points outside the text, so a caller never has to check first.
    pub fn render(&self, path: &str, source: &str) -> String {
        if self.span.is_detached() || self.span.start as usize > source.len() {
            return self.to_string();
        }
        let (line_no, col) = self.span.line_col(source);
        let Some(line) = source.lines().nth(line_no - 1) else {
            return self.to_string();
        };

        let mut out = format!("{}: {}", self.severity, self.message);
        if let Some(name) = &self.name {
            out.push_str(&format!(" (in {name})"));
        }

        // The gutter is as wide as the line number, so the bars line up.
        let pad = " ".repeat(line_no.to_string().len());
        out.push_str(&format!("\n{pad}--> {path}:{line_no}:{col}\n"));
        out.push_str(&format!("{pad} |\n"));
        out.push_str(&format!("{line_no} | {line}\n"));

        // Both offsets count characters, matching `line_col`, so non-ASCII
        // source underlines the right place -- and this project's decks have
        // Greek and emoji directly in them.
        let width = source
            .get(self.span.start as usize..self.span.end as usize)
            .map_or(1, |text| text.chars().count().max(1));
        out.push_str(&format!("{pad} | {}{}", " ".repeat(col - 1), "^".repeat(width)));

        for note in &self.notes {
            out.push_str(&format!("\n{pad} = note: {note}"));
        }
        for help in &self.helps {
            out.push_str(&format!("\n{pad} = help: {help}"));
        }
        out
    }
}

impl Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.severity, self.message)?;
        if let Some(name) = &self.name {
            write!(f, " (in {name})")?;
        }
        for note in &self.notes {
            write!(f, "\n  note: {note}")?;
        }
        for help in &self.helps {
            write!(f, "\n  help: {help}")?;
        }
        Ok(())
    }
}

/// Collects diagnostics during compilation.
///
/// Compilation continues after an error so that one broken slide reports every
/// problem in the deck rather than only the first — §34's "never crash on a
/// malformed presentation" implies making progress past the failure.
#[derive(Clone, Default, Debug)]
pub struct Diagnostics {
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    /// Creates an empty collector.
    #[inline]
    pub const fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// Records a diagnostic.
    #[inline]
    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.items.push(diagnostic);
    }

    /// Records an error.
    #[inline]
    pub fn error(&mut self, span: Span, message: impl Into<String>) {
        self.push(Diagnostic::error(span, message));
    }

    /// Records a warning.
    #[inline]
    pub fn warning(&mut self, span: Span, message: impl Into<String>) {
        self.push(Diagnostic::warning(span, message));
    }

    /// Every recorded diagnostic, in the order they were reported.
    #[inline]
    pub fn items(&self) -> &[Diagnostic] {
        &self.items
    }

    /// Whether anything at all was recorded.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many diagnostics were recorded.
    #[inline]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether any error was recorded.
    ///
    /// The signal for "do not present this", as distinct from "present it but
    /// tell the author something is off".
    #[inline]
    pub fn has_errors(&self) -> bool {
        self.items.iter().any(|d| d.severity == Severity::Error)
    }

    /// How many diagnostics of the given severity were recorded.
    #[inline]
    pub fn count(&self, severity: Severity) -> usize {
        self.items.iter().filter(|d| d.severity == severity).count()
    }

    /// Absorbs another collector's diagnostics.
    #[inline]
    pub fn extend(&mut self, other: Diagnostics) {
        self.items.extend(other.items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: SourceId = SourceId(0);

    #[test]
    fn spans_join_within_a_file() {
        let a = Span::new(SRC, 10, 20);
        let b = Span::new(SRC, 15, 30);
        assert_eq!(a.join(b), Some(Span::new(SRC, 10, 30)));
        assert_eq!(a.len(), 10);
    }

    #[test]
    fn spans_refuse_to_join_across_files() {
        // Silently picking a file would point the author at innocent code.
        let a = Span::new(SourceId(0), 10, 20);
        let b = Span::new(SourceId(1), 15, 30);
        assert_eq!(a.join(b), None);
    }

    #[test]
    fn detached_spans_are_recognisable() {
        assert!(Span::DETACHED.is_detached());
        assert!(!Span::new(SRC, 0, 1).is_detached());
        assert_eq!(format!("{:?}", Span::DETACHED), "<detached>");
    }

    #[test]
    fn empty_span_has_zero_length() {
        let s = Span::new(SRC, 5, 5);
        assert!(s.is_empty());
        assert_eq!(s.len(), 0);
        // Inverted spans must not underflow.
        assert_eq!(Span::new(SRC, 10, 5).len(), 0);
    }

    #[test]
    fn line_col_counts_from_one() {
        let text = "first\nsecond\nthird";
        assert_eq!(Span::new(SRC, 0, 1).line_col(text), (1, 1));
        assert_eq!(Span::new(SRC, 6, 7).line_col(text), (2, 1));
        assert_eq!(Span::new(SRC, 8, 9).line_col(text), (2, 3));
        assert_eq!(Span::new(SRC, 13, 14).line_col(text), (3, 1));
    }

    #[test]
    fn line_col_counts_characters_not_bytes() {
        // Both decks contain Greek and emoji directly in source text, so a
        // byte-based column would not match what an editor shows.
        let text = "α β γ x";
        // 'x' is at byte offset 9 but character column 7.
        assert_eq!(text.find('x'), Some(9));
        assert_eq!(Span::new(SRC, 9, 10).line_col(text), (1, 7));
    }

    #[test]
    fn line_col_clamps_past_the_end() {
        // A span past EOF must not panic; §34 forbids crashing on bad input.
        let text = "short";
        assert_eq!(Span::new(SRC, 9999, 10000).line_col(text), (1, 6));
    }

    #[test]
    fn severity_orders_by_seriousness() {
        assert!(Severity::Error > Severity::Warning);
        assert!(Severity::Warning > Severity::Info);
    }

    #[test]
    fn diagnostics_carry_object_context() {
        let name = Name::new("residual").unwrap();
        let alloc = crate::ids::IdAllocator::new();
        let id = alloc.allocate();
        let d = Diagnostic::error(Span::new(SRC, 0, 5), "missing asset")
            .with_node(id)
            .with_name(name.clone())
            .with_note("looked in Figures/");
        assert_eq!(d.node, Some(id));
        assert_eq!(d.name, Some(name));
        assert_eq!(d.notes.len(), 1);
    }

    #[test]
    fn diagnostic_display_includes_name_and_notes() {
        let d = Diagnostic::warning(Span::DETACHED, "font 'Arial' not found")
            .with_name(Name::new("title").unwrap())
            .with_note("substituted 'Liberation Sans'");
        let text = d.to_string();
        assert!(text.starts_with("warning: font 'Arial' not found (in <title>)"));
        assert!(text.contains("note: substituted 'Liberation Sans'"));
    }

    #[test]
    fn collector_distinguishes_errors_from_warnings() {
        let mut d = Diagnostics::new();
        assert!(d.is_empty());
        assert!(!d.has_errors());

        d.warning(Span::DETACHED, "substituted a font");
        assert!(!d.has_errors(), "a warning must not block presenting");

        d.error(Span::DETACHED, "missing image");
        assert!(d.has_errors());
        assert_eq!(d.len(), 2);
        assert_eq!(d.count(Severity::Warning), 1);
        assert_eq!(d.count(Severity::Error), 1);
    }

    #[test]
    fn collection_continues_past_the_first_error() {
        // One broken slide must report every problem, not just the first.
        let mut d = Diagnostics::new();
        for i in 0..5 {
            d.error(Span::new(SRC, i, i + 1), format!("problem {i}"));
        }
        assert_eq!(d.len(), 5);
        assert_eq!(d.items()[4].message, "problem 4");
    }

    #[test]
    fn collectors_merge_preserving_order() {
        let mut a = Diagnostics::new();
        a.error(Span::DETACHED, "first");
        let mut b = Diagnostics::new();
        b.error(Span::DETACHED, "second");
        a.extend(b);
        assert_eq!(a.len(), 2);
        assert_eq!(a.items()[1].message, "second");
    }
}
