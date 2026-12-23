//! Finding fonts, and saying so when one is missing.
//!
//! §6: *"Do not assume a font is available merely because it exists on the
//! developer machine. Implement explicit font discovery and diagnostics."*
//!
//! A silently substituted font is the failure this module exists to prevent.
//! It is the one that looks right on the laptop, is never mentioned in any log,
//! and turns up as different metrics, different line breaks and a different
//! slide on the projector. Discovery is therefore explicit about three things:
//! where it looked, what it found, and what it could not read.
//!
//! # Identity comes from the font, not the filename
//!
//! A face is registered under the family in its own `name` table. Filenames
//! lie: `arialbd.ttf` is "Arial", not "Arialbd"; NewCMMath-Regular.otf calls
//! itself "NewComputerModernMath". Trusting the filename would make a deck that
//! asks for a font by its human name fall through to a fallback.
//!
//! # Search order
//!
//! Directories are searched in the order given, and the **first** match wins.
//! Callers should pass bundled fonts first and the system directory last (§28):
//! a presentation that ships a font must get that font, not whatever the
//! machine happens to have under the same name.
//!
//! This module takes the directories as an argument and never names one
//! itself. Where a platform keeps its fonts is the platform's business
//! (ADR-0011); `stage_platform::fonts` supplies the list.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::chain::Cut;
use crate::font::Font;
use crate::name;
use crate::sfnt;

/// One face found on disk.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FontFile {
    /// Where it is.
    pub path: PathBuf,
    /// Which face of the file, for collections. 0 for an ordinary font.
    pub index: u32,
    /// The family from its `name` table, verbatim.
    pub family: String,
    /// The subfamily from its `name` table, if it has one.
    pub subfamily: Option<String>,
    /// Which cut the subfamily describes.
    pub cut: Cut,
    /// The typographic family, when the font has one.
    ///
    /// The name that *actually* identifies the face's family. See
    /// [`FontFile::matches`] for why the two are not interchangeable.
    pub typographic_family: Option<String>,
    /// Whether the subfamily is one of the four styles the legacy family
    /// grouping can hold: regular, bold, italic, bold italic.
    pub ribbi: bool,
    /// The other names the font answers to.
    ///
    /// [`Names::matches`] consults the family, typographic family, full name
    /// and PostScript name, because a font may not name itself the same way in
    /// all four — New Computer Modern Math is `NewComputerModernMath` in one
    /// record and `NewComputerModern Math` in another. Discovery keeps them all
    /// so that matching from a scan is exactly as strong as matching from an
    /// open font, rather than quietly weaker.
    pub aliases: Vec<String>,
}

impl FontFile {
    /// Whether this face answers to a requested family name.
    ///
    /// A family record can hold at most four styles — regular, bold, italic,
    /// bold italic — so every other face of a family is filed under it anyway
    /// with the difference pushed into the subfamily. Arial Narrow Bold
    /// declares family "Arial" and subfamily "Narrow Bold".
    ///
    /// Matching on the family alone therefore resolves a request for **bold
    /// Arial** to **Arial Narrow Bold**: an exact-looking cut match on the
    /// wrong face, which is the silent substitution §6 is about. On this
    /// machine it even wins the race, because `ARIALNB.TTF` sorts before
    /// `arialbd.ttf`.
    ///
    /// The obvious fix is to prefer the typographic family (name ID 16), which
    /// the specification intends for exactly this and whose own documentation
    /// says it "splits weights the legacy family merges". **On real fonts it
    /// does not.** Arial Narrow sets ID 16 to `Arial` — the merging name, not
    /// the splitting one — so trusting it reintroduces the same bug through a
    /// different record:
    ///
    /// ```text
    /// ARIALNB.TTF   family=Arial   typographic=Arial   subfamily=Narrow Bold
    /// arialbd.ttf   family=Arial   typographic=-       subfamily=Bold
    /// ```
    ///
    /// Neither family record distinguishes them. The **subfamily** does. So a
    /// face whose subfamily is one of the four legitimate styles is addressable
    /// by its family; a face carrying any other qualifier — narrow, condensed,
    /// light, semibold — is addressable only by its full or PostScript name,
    /// which spell out what it actually is.
    ///
    /// Found by scanning this machine's font directory and reading the records,
    /// not by reasoning from the specification.
    pub fn matches(&self, query: &str) -> bool {
        if self.aliases.iter().any(|alias| name::same_family(alias, query)) {
            return true;
        }
        self.ribbi
            && (name::same_family(&self.family, query)
                || self.typographic_family.as_deref().is_some_and(|f| name::same_family(f, query)))
    }
}

/// Whether a subfamily is one of the four the legacy family grouping holds.
///
/// "Normal" appears in place of "Regular" in several Microsoft fonts, and
/// "Oblique" in place of "Italic"; both are the plain style under another name.
/// Anything else — "Narrow Bold", "Light", "SemiBold", "Condensed Black" — is a
/// different typographic family sharing a legacy bucket.
pub fn is_ribbi(subfamily: Option<&str>) -> bool {
    let Some(text) = subfamily else {
        return true;
    };
    let normalised: String =
        text.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    matches!(
        normalised.as_str(),
        "" | "regular"
            | "normal"
            | "book"
            | "roman"
            | "plain"
            | "bold"
            | "italic"
            | "oblique"
            | "bolditalic"
            | "boldoblique"
            | "italicbold"
    )
}

/// A file that looked like a font and could not be used.
///
/// Kept rather than discarded: "13 files in this directory were skipped" is a
/// diagnostic, and a font the author expected to find being quietly absent is
/// exactly the failure §6 is about.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Skipped {
    /// Where it is.
    pub path: PathBuf,
    /// Why it could not be used.
    pub reason: String,
}

/// Everything a scan found.
#[derive(Clone, Default, Debug)]
pub struct Library {
    fonts: Vec<FontFile>,
    searched: Vec<PathBuf>,
    skipped: Vec<Skipped>,
}

/// Extensions a scan will open.
///
/// Checked before reading, because the alternative is reading every file in a
/// directory that may contain hundreds of megabytes of something else.
const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

impl Library {
    /// An empty library, for a caller that will add faces itself.
    pub fn new() -> Self {
        Self::default()
    }

    /// Searches directories in order, earliest first.
    ///
    /// A directory that does not exist is recorded as searched and contributes
    /// nothing; that is not an error, because callers legitimately offer
    /// optional locations such as a presentation's own `fonts/`.
    pub fn scan<P: AsRef<Path>>(directories: &[P]) -> Self {
        let mut library = Self::new();
        for directory in directories {
            library.scan_one(directory.as_ref());
        }
        library
    }

    /// Adds one directory to an existing library, after the ones already there.
    pub fn scan_one(&mut self, directory: &Path) {
        self.searched.push(directory.to_path_buf());
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        // Directory order is filesystem-dependent, and search order is part of
        // this module's contract, so within one directory it is by name.
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_file() && has_font_extension(path))
            .collect();
        paths.sort();
        for path in paths {
            self.add_file(&path);
        }
    }

    /// Reads one file and registers every face it describes.
    ///
    /// A collection holds several, and dropping them costs real coverage: on a
    /// stock Windows install the `.ttc` files are where the CJK and Indic
    /// fonts live.
    pub fn add_file(&mut self, path: &Path) {
        let faces = match read_name_tables(path) {
            Ok(faces) => faces,
            Err(e) => return self.skip(path, e),
        };
        for (index, bytes) in faces.iter().enumerate() {
            self.add_face(path, index as u32, bytes);
        }
    }

    /// Registers one face from its `name` table.
    fn add_face(&mut self, path: &Path, index: u32, table_bytes: &[u8]) {
        let Some(table) = name::Names::from_table(table_bytes) else {
            return self.skip(path, "no usable name table".into());
        };
        let Some(family) = table.family() else {
            return self.skip(path, "the name table names no family".into());
        };
        let subfamily = table.subfamily();
        let cut = cut_of(subfamily.as_deref());
        let ribbi = is_ribbi(subfamily.as_deref());
        let typographic_family = table.get(name::ids::TYPOGRAPHIC_FAMILY);
        let aliases = [name::ids::FULL, name::ids::POSTSCRIPT]
            .into_iter()
            .filter_map(|id| table.get(id))
            .filter(|alias| *alias != family)
            .collect();
        self.fonts.push(FontFile {
            path: path.to_path_buf(),
            index,
            family,
            subfamily,
            cut,
            typographic_family,
            ribbi,
            aliases,
        });
    }

    fn skip(&mut self, path: &Path, reason: String) {
        self.skipped.push(Skipped { path: path.to_path_buf(), reason });
    }

    /// Every face found, in search order.
    pub fn fonts(&self) -> &[FontFile] {
        &self.fonts
    }

    /// Every directory the scan visited, in order.
    pub fn searched(&self) -> &[PathBuf] {
        &self.searched
    }

    /// Files that looked like fonts and could not be used.
    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    /// The distinct family names available, sorted.
    pub fn families(&self) -> Vec<&str> {
        let unique: BTreeSet<&str> = self.fonts.iter().map(|f| f.family.as_str()).collect();
        unique.into_iter().collect()
    }

    /// Finds the best face for a family and cut.
    ///
    /// Prefers an exact cut. Falling back to another cut of the *right family*
    /// is better than falling back to another family: a deck that asks for
    /// bold Arial and gets regular Arial is visibly wrong in one word, while
    /// one that gets bold Times is wrong everywhere and harder to notice.
    /// [`Resolution::exact`] reports which happened, so a caller can synthesise
    /// the missing cut or warn.
    pub fn find(&self, family: &str, cut: Cut) -> Option<Resolution<'_>> {
        let mut fallback = None;
        for font in &self.fonts {
            if !font.matches(family) {
                continue;
            }
            if font.cut == cut {
                return Some(Resolution { file: font, exact: true });
            }
            // Prefer the regular cut as the substitute over an arbitrary one.
            let better = match &fallback {
                None => true,
                Some(Resolution { file, .. }) => {
                    font.cut == Cut::REGULAR && file.cut != Cut::REGULAR
                }
            };
            if better {
                fallback = Some(Resolution { file: font, exact: false });
            }
        }
        fallback
    }

    /// Whether any face of a family exists.
    pub fn has_family(&self, family: &str) -> bool {
        self.fonts.iter().any(|f| f.matches(family))
    }

    /// Reads the bytes of the best face for a family and cut.
    ///
    /// The error is boxed because it is large — it carries every directory
    /// searched and every suggestion — and it is the rare branch. Making the
    /// common `Ok` pay for that on every call is the wrong way round.
    pub fn load(&self, family: &str, cut: Cut) -> Result<LoadedFont, Box<MissingFont>> {
        let Some(resolution) = self.find(family, cut) else {
            return Err(Box::new(self.missing(family, cut)));
        };
        match std::fs::read(&resolution.file.path) {
            Ok(bytes) => Ok(LoadedFont {
                bytes,
                path: resolution.file.path.clone(),
                index: resolution.file.index,
                family: resolution.file.family.clone(),
                cut: resolution.file.cut,
                exact: resolution.exact,
            }),
            Err(e) => {
                let mut missing = self.missing(family, cut);
                missing.unreadable = Some((resolution.file.path.clone(), e.to_string()));
                Err(Box::new(missing))
            }
        }
    }

    /// Builds the diagnostic for a family that could not be resolved.
    pub fn missing(&self, family: &str, cut: Cut) -> MissingFont {
        MissingFont {
            family: family.to_string(),
            cut,
            near: self.suggest(family),
            searched: self.searched.clone(),
            available: self.families().len(),
            skipped: self.skipped.len(),
            unreadable: None,
        }
    }

    /// Family names close enough to the query to be worth offering.
    ///
    /// Substring matches first — someone who wrote "Computer Modern" wanting
    /// "New Computer Modern Math" is not making a spelling mistake — then
    /// near-misses by edit distance.
    pub fn suggest(&self, family: &str) -> Vec<String> {
        let wanted = simplify(family);
        let mut substring = Vec::new();
        let mut close: Vec<(usize, String)> = Vec::new();
        for candidate in self.families() {
            let simple = simplify(candidate);
            if simple.contains(&wanted) || wanted.contains(&simple) {
                substring.push(candidate.to_string());
                continue;
            }
            let distance = edit_distance(&wanted, &simple);
            // A third of the length, so short names need a close match and long
            // ones tolerate a slip or two.
            if distance <= (wanted.len() / 3).max(1) {
                close.push((distance, candidate.to_string()));
            }
        }
        close.sort();
        substring.into_iter().chain(close.into_iter().map(|(_, name)| name)).take(5).collect()
    }
}

/// Which face a query resolved to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Resolution<'a> {
    /// The face.
    pub file: &'a FontFile,
    /// Whether the cut is the one asked for, rather than a substitute.
    pub exact: bool,
}

/// A font read from disk.
///
/// Carries the bytes and what they turned out to be, so a caller can report a
/// substitution rather than discovering it later as wrong-looking output.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LoadedFont {
    /// The file contents.
    pub bytes: Vec<u8>,
    /// Where they came from.
    pub path: PathBuf,
    /// Which face of that file.
    pub index: u32,
    /// The family, as the font names itself.
    pub family: String,
    /// The cut actually loaded.
    pub cut: Cut,
    /// Whether that is the cut that was asked for.
    pub exact: bool,
}

impl LoadedFont {
    /// Parses the loaded bytes.
    ///
    /// Through [`Font::parse_face`], because the bytes may be a collection and
    /// the index is the half of the answer that says which face was meant.
    pub fn parse(&self) -> Result<Font<'_>, sfnt::Error> {
        Font::parse_face(&self.bytes, self.index)
    }
}

/// A font was asked for and is not available.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MissingFont {
    /// What was asked for.
    pub family: String,
    /// Which cut.
    pub cut: Cut,
    /// Families close enough to suggest.
    pub near: Vec<String>,
    /// Where the scan looked.
    pub searched: Vec<PathBuf>,
    /// How many families are available.
    pub available: usize,
    /// How many files were skipped during the scan.
    pub skipped: usize,
    /// Set when the face was found but its file could not be read.
    pub unreadable: Option<(PathBuf, String)>,
}

impl std::fmt::Display for MissingFont {
    /// The message a presenter reads at eleven at night before a talk.
    ///
    /// It answers, in order: what was wanted, whether something near it exists,
    /// where the search looked, and what to do. A bare "font not found" answers
    /// none of those.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some((path, reason)) = &self.unreadable {
            writeln!(f, "the font \"{}\" was found but could not be read", self.family)?;
            writeln!(f, "  at {}", path.display())?;
            write!(f, "  {reason}")?;
            return Ok(());
        }

        writeln!(f, "no font named \"{}\" ({})", self.family, self.cut.describe())?;

        if !self.near.is_empty() {
            writeln!(f, "\n  did you mean:")?;
            for name in &self.near {
                writeln!(f, "    {name}")?;
            }
        }

        writeln!(f, "\n  searched, in order:")?;
        for directory in &self.searched {
            writeln!(f, "    {}", directory.display())?;
        }

        write!(f, "\n  {} families available", self.available)?;
        if self.skipped > 0 {
            write!(f, "; {} files skipped as unreadable", self.skipped)?;
        }
        if self.near.is_empty() {
            write!(
                f,
                "\n  a presentation that must run elsewhere should ship the font \
                 beside it rather than rely on the machine having it"
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for MissingFont {}

/// Which cut a subfamily name describes.
///
/// Read from the subfamily string rather than the `OS/2` weight class, because
/// the string is what the `name` table already parsed and the two agree for
/// every font that matters here. "Oblique" counts as italic: the distinction is
/// real to a typographer and not one a deck expresses.
pub fn cut_of(subfamily: Option<&str>) -> Cut {
    let Some(text) = subfamily else {
        return Cut::REGULAR;
    };
    let lower = text.to_ascii_lowercase();
    let bold = lower.contains("bold");
    let italic = lower.contains("italic") || lower.contains("oblique");
    Cut::new(bold, italic)
}

/// Whether a path ends in an extension a scan will open.
fn has_font_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FONT_EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Lowercases and strips everything that is not a letter or digit.
///
/// So that "New Computer Modern Math", "NewComputerModernMath" and
/// "new computer modern math" compare equal.
fn simplify(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Levenshtein distance, for suggestions.
///
/// Plain insert/delete/substitute; unlike the symbol suggester this does not
/// treat a transposition as one edit, because font names are read off a
/// specimen rather than typed from memory and the common error is a wrong word
/// rather than crossed fingers.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (previous[j] + cost).min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// Reads the `name` table of every face in a font file.
///
/// Discovery needs a few hundred bytes of names from each of several hundred
/// files. Reading each file whole to get them took 2.2 seconds across this
/// machine's font directory, which is 2.2 seconds of every startup. Reading the
/// table directory and then seeking to one table takes tens of kilobytes per
/// font instead of megabytes.
///
/// This is the one place that walks an SFNT header outside `sfnt`, and it does
/// so because that module is built around a complete `&[u8]` — correctly, since
/// every other consumer has one. It reuses `sfnt`'s bounds-checked reader and
/// its tag constants rather than restating either.
fn read_name_tables(path: &Path) -> Result<Vec<Vec<u8>>, String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;

    let mut header = [0u8; 12];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    let reader = sfnt::Reader::new(&header);
    let tag = reader.u32_at(0).ok_or("truncated header")?;

    // A collection holds several table directories in one file. Their offsets
    // follow the header as a u32 array.
    let starts = if tag == COLLECTION_TAG {
        let count = reader.u32_at(8).ok_or("truncated collection header")? as usize;
        if count > MAX_FACES {
            return Err(format!("collection claims {count} faces"));
        }
        let mut offsets = vec![0u8; count * 4];
        file.read_exact(&mut offsets).map_err(|e| e.to_string())?;
        let offsets_reader = sfnt::Reader::new(&offsets);
        (0..count)
            .map(|i| offsets_reader.u32_at(i * 4).map(u64::from).ok_or("truncated offset array"))
            .collect::<Result<Vec<u64>, _>>()?
    } else {
        vec![0]
    };

    // One unreadable face should not cost the rest of a collection; the file
    // is only reported as unusable if no face in it could be read.
    let mut tables = Vec::with_capacity(starts.len());
    let mut first_error = None;
    for start in starts {
        match read_one_name_table(&mut file, start) {
            Ok(table) => tables.push(table),
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    match (tables.is_empty(), first_error) {
        (true, Some(e)) => Err(e),
        (true, None) => Err("no name table".into()),
        _ => Ok(tables),
    }
}

/// Reads the `name` table of the directory beginning at `start`.
fn read_one_name_table(file: &mut std::fs::File, start: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};

    file.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    let reader = sfnt::Reader::new(&header);

    let count = usize::from(reader.u16_at(4).ok_or("truncated header")?);
    let mut records = vec![0u8; count * 16];
    file.read_exact(&mut records).map_err(|e| e.to_string())?;

    let reader = sfnt::Reader::new(&records);
    for i in 0..count {
        let at = i * 16;
        let this = sfnt::Tag([
            records.get(at).copied().ok_or("truncated table record")?,
            records.get(at + 1).copied().ok_or("truncated table record")?,
            records.get(at + 2).copied().ok_or("truncated table record")?,
            records.get(at + 3).copied().ok_or("truncated table record")?,
        ]);
        if this != sfnt::tags::NAME {
            continue;
        }
        let offset = reader.u32_at(at + 8).ok_or("truncated table record")?;
        let length = reader.u32_at(at + 12).ok_or("truncated table record")? as usize;
        // A name table is a few kilobytes. A corrupt length claiming megabytes
        // would otherwise allocate them before failing.
        if length > MAX_NAME_TABLE {
            return Err(format!("name table claims {length} bytes"));
        }
        file.seek(SeekFrom::Start(u64::from(offset))).map_err(|e| e.to_string())?;
        let mut table = vec![0u8; length];
        file.read_exact(&mut table).map_err(|e| e.to_string())?;
        return Ok(table);
    }
    Err("no name table".into())
}

/// The tag of a font collection, `ttcf`.
const COLLECTION_TAG: u32 = 0x7474_6366;

/// The most faces a scan will read from one collection.
///
/// Bounds a corrupt count before it allocates on its word. The largest real
/// collections hold a few dozen.
const MAX_FACES: usize = 1024;

/// The largest `name` table a scan will read.
///
/// Generous: the largest on this machine is under 40 KB. The cap exists to
/// bound a corrupt length, not to reject a real font.
const MAX_NAME_TABLE: usize = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    fn file(family: &str, subfamily: Option<&str>) -> FontFile {
        FontFile {
            path: PathBuf::from(format!("{family}.ttf")),
            index: 0,
            family: family.into(),
            subfamily: subfamily.map(Into::into),
            cut: cut_of(subfamily),
            typographic_family: None,
            ribbi: is_ribbi(subfamily),
            aliases: Vec::new(),
        }
    }

    fn library(files: &[FontFile]) -> Library {
        Library { fonts: files.to_vec(), searched: vec![PathBuf::from("/fonts")], skipped: vec![] }
    }

    #[test]
    fn cuts_are_read_from_the_subfamily() {
        assert_eq!(cut_of(None), Cut::REGULAR);
        assert_eq!(cut_of(Some("Regular")), Cut::REGULAR);
        assert_eq!(cut_of(Some("Bold")), Cut::BOLD);
        assert_eq!(cut_of(Some("Italic")), Cut::ITALIC);
        assert_eq!(cut_of(Some("Bold Italic")), Cut::BOLD_ITALIC);
        // Oblique is italic as far as a deck can express.
        assert_eq!(cut_of(Some("Oblique")), Cut::ITALIC);
        assert_eq!(cut_of(Some("Bold Oblique")), Cut::BOLD_ITALIC);
        // Names that describe a weight this project does not model.
        assert_eq!(cut_of(Some("Book")), Cut::REGULAR);
        assert_eq!(cut_of(Some("SemiBold")), Cut::BOLD);
    }

    #[test]
    fn an_exact_cut_wins() {
        let lib = library(&[file("Arial", Some("Regular")), file("Arial", Some("Bold"))]);
        let found = lib.find("Arial", Cut::BOLD).expect("a face");
        assert!(found.exact);
        assert_eq!(found.file.cut, Cut::BOLD);
    }

    #[test]
    fn a_missing_cut_falls_back_within_the_family_not_across_families() {
        // Bold Arial is wrong in one word; bold Times is wrong everywhere.
        let lib = library(&[file("Arial", Some("Regular")), file("Times", Some("Bold"))]);
        let found = lib.find("Arial", Cut::BOLD).expect("a face");
        assert!(!found.exact, "the substitution must be reported");
        assert_eq!(found.file.family, "Arial");
    }

    #[test]
    fn the_regular_cut_is_preferred_as_the_substitute() {
        let lib = library(&[
            file("Arial", Some("Bold Italic")),
            file("Arial", Some("Regular")),
            file("Arial", Some("Italic")),
        ]);
        let found = lib.find("Arial", Cut::BOLD).expect("a face");
        assert_eq!(found.file.cut, Cut::REGULAR, "regular is the least wrong substitute");
    }

    /// A face as the real Arial Narrow describes itself.
    fn narrow(subfamily: &str) -> FontFile {
        FontFile {
            path: PathBuf::from(format!("ARIALN{subfamily}.TTF")),
            index: 0,
            family: "Arial".into(),
            subfamily: Some(subfamily.into()),
            cut: cut_of(Some(subfamily)),
            // Both family records say "Arial"; only the subfamily differs.
            typographic_family: Some("Arial".into()),
            ribbi: is_ribbi(Some(subfamily)),
            aliases: vec![format!("Arial {subfamily}")],
        }
    }

    #[test]
    fn a_qualified_subfamily_is_not_addressable_as_its_parent_family() {
        assert!(!narrow("Narrow Bold").matches("Arial"));
        assert!(!narrow("Narrow").matches("Arial"));
        assert!(!narrow("Black").matches("Arial"));
    }

    #[test]
    fn a_qualified_face_answers_to_its_full_name() {
        assert!(narrow("Narrow Bold").matches("Arial Narrow Bold"));
        assert!(narrow("Narrow Bold").matches("arialnarrowbold"));
    }

    #[test]
    fn asking_for_a_family_prefers_the_plain_face_over_a_qualified_one() {
        // The real ordering hazard: ARIALNB.TTF sorts before arialbd.ttf, so a
        // first-match scan meets the narrow face first.
        let lib = library(&[narrow("Narrow Bold"), file("Arial", Some("Bold"))]);
        let found = lib.find("Arial", Cut::BOLD).expect("a face");
        assert_eq!(found.file.subfamily.as_deref(), Some("Bold"));
    }

    #[test]
    fn the_four_legacy_styles_are_addressable_by_family() {
        for subfamily in ["Regular", "Normal", "Bold", "Italic", "Bold Italic", "Oblique"] {
            assert!(is_ribbi(Some(subfamily)), "{subfamily}");
        }
        for subfamily in ["Narrow", "Narrow Bold", "Light", "SemiBold", "Condensed Black", "Black"]
        {
            assert!(!is_ribbi(Some(subfamily)), "{subfamily}");
        }
    }

    #[test]
    fn families_match_however_they_are_spaced_and_cased() {
        let lib = library(&[file("New Computer Modern Math", Some("Regular"))]);
        assert!(lib.has_family("NewComputerModernMath"));
        assert!(lib.has_family("new computer modern math"));
    }

    #[test]
    fn a_missing_font_suggests_a_near_miss() {
        let lib = library(&[file("Arial", None), file("Times New Roman", None)]);
        let missing = lib.missing("Ariel", Cut::REGULAR);
        assert_eq!(missing.near, vec!["Arial"], "{missing}");
    }

    #[test]
    fn a_partial_name_suggests_the_full_one() {
        let lib = library(&[file("New Computer Modern Math", None)]);
        let missing = lib.missing("Computer Modern", Cut::REGULAR);
        assert_eq!(missing.near, vec!["New Computer Modern Math"]);
    }

    #[test]
    fn the_diagnostic_says_what_where_and_what_to_do() {
        let lib = library(&[file("Arial", None)]);
        let text = lib.missing("Helvetica", Cut::BOLD).to_string();
        assert!(text.contains("Helvetica"), "{text}");
        assert!(text.contains("bold"), "the cut must be named: {text}");
        assert!(text.contains("/fonts"), "where it looked: {text}");
        assert!(text.contains("1 families available"), "{text}");
        assert!(text.contains("ship the font"), "what to do about it: {text}");
    }

    #[test]
    fn a_found_but_unreadable_font_says_so_rather_than_saying_it_is_missing() {
        // These are different problems with different fixes, and a message that
        // conflates them sends the author looking in the wrong place.
        let lib = library(&[file("Arial", None)]);
        let mut missing = lib.missing("Arial", Cut::REGULAR);
        missing.unreadable = Some((PathBuf::from("/fonts/arial.ttf"), "permission denied".into()));
        let text = missing.to_string();
        assert!(text.contains("could not be read"), "{text}");
        assert!(text.contains("permission denied"), "{text}");
        assert!(!text.contains("did you mean"), "not a spelling problem: {text}");
    }

    #[test]
    fn scanning_a_directory_that_does_not_exist_is_recorded_not_fatal() {
        let lib = Library::scan(&["definitely/not/a/directory"]);
        assert!(lib.fonts().is_empty());
        assert_eq!(lib.searched().len(), 1, "it must still say where it looked");
    }

    #[test]
    fn only_font_extensions_are_opened() {
        assert!(has_font_extension(Path::new("a/b.ttf")));
        assert!(has_font_extension(Path::new("a/b.OTF")));
        assert!(has_font_extension(Path::new("a/b.ttc")));
        assert!(!has_font_extension(Path::new("a/b.png")));
        assert!(!has_font_extension(Path::new("a/b")));
    }

    #[test]
    fn earlier_directories_win() {
        // §28: a presentation that ships a font must get that font.
        let lib = library(&[
            FontFile {
                path: PathBuf::from("bundled/arial.ttf"),
                index: 0,
                family: "Arial".into(),
                subfamily: None,
                cut: Cut::REGULAR,
                typographic_family: None,
                ribbi: true,
                aliases: Vec::new(),
            },
            FontFile {
                path: PathBuf::from("system/arial.ttf"),
                index: 0,
                family: "Arial".into(),
                subfamily: None,
                cut: Cut::REGULAR,
                typographic_family: None,
                ribbi: true,
                aliases: Vec::new(),
            },
        ]);
        let found = lib.find("Arial", Cut::REGULAR).expect("a face");
        assert_eq!(found.file.path, PathBuf::from("bundled/arial.ttf"));
    }

    #[test]
    fn edit_distance_counts_single_edits() {
        assert_eq!(edit_distance("arial", "arial"), 0);
        assert_eq!(edit_distance("ariel", "arial"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("abc", ""), 3);
    }
}
