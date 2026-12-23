//! What a deck needs in order to run somewhere else (§28, §57).
//!
//! A built deck is an executable, and §28 is explicit that presenting must not
//! require a toolchain: the built artefact plus its assets is the unit that
//! gets copied to the conference laptop. This works out what that unit *is*.
//!
//! # Why it cannot be "copy the directory"
//!
//! It nearly can, and for a small deck it is. Two things stop it.
//!
//! A deck's assets are named by the deck, so only the deck knows which of the
//! files beside it are needed — `Figures/` may hold forty images and the talk
//! may use nine. Copying the lot is defensible; knowing which is better, and
//! the compiled deck already has the answer.
//!
//! And fonts are not beside the deck at all. They are installed on the machine
//! that built it, and the machine the talk is given from may not have them —
//! which is §6's whole point about not assuming a font is available. The
//! runtime looks in `fonts/` beside the executable before it looks at the
//! system (`bundled_directories`), so a font *can* travel with a talk. Whether
//! it may is a different question, and this module answers it rather than
//! assuming.
//!
//! # A font travels only if this project shipped it
//!
//! The tempting test is `OS/2.fsType`, which the exporter already reads. It is
//! the wrong question. `fsType` says whether a font may be **embedded in a
//! document**; copying the file next to an executable is **redistribution**,
//! which is a different permission and one a font file does not carry an answer
//! to. Arial's `fsType` permits editable embedding and its licence still does
//! not permit shipping `arial.ttf` to somebody else — a first version of this
//! module read the bit, concluded Arial could travel, and copied it.
//!
//! So the test is provenance rather than permission: a font travels if it came
//! from a directory this project *bundles* — `assets/fonts`, or the `fonts/`
//! directory beside an executable that a previous package wrote. Everything
//! found on the machine stays on the machine, and is reported as something the
//! other machine has to supply. §28 said this in a sentence; this is the
//! sentence made executable.

use std::path::{Path, PathBuf};

use crate::deck::Compiled;

/// One file a package needs, and where it goes inside it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    /// Where it is now.
    pub from: PathBuf,
    /// Where it goes, relative to the package directory.
    pub to: PathBuf,
}

/// A family the deck used that has to stay on this machine.
///
/// Per *family* rather than per file, because that is the unit a presenter
/// installs: being told four times that Arial cannot travel, once for each
/// cut, is four times less useful than being told once.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Withheld {
    /// The family, as the deck asked for it.
    pub family: String,
    /// The files that were used to build the deck, one per cut.
    pub files: Vec<PathBuf>,
}

/// Everything a deck needs somewhere else.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Manifest {
    /// Figures, videos and anything else the deck reads at run time.
    pub assets: Vec<Item>,
    /// Fonts whose licence permits them to travel.
    pub fonts: Vec<Item>,
    /// Fonts the target machine has to supply for itself.
    pub withheld: Vec<Withheld>,
    /// Assets the deck names that are not there to copy.
    pub missing: Vec<PathBuf>,
}

impl Manifest {
    /// How many bytes the package will hold, assets and fonts together.
    pub fn size(&self) -> u64 {
        bytes(&self.assets) + bytes(&self.fonts)
    }

    /// How many bytes the *figures* alone weigh.
    ///
    /// Separate because a line reading "assets: 0 file(s), 1.3 MB" is a line
    /// nobody can make sense of, and the 1.3 MB was a font.
    pub fn asset_size(&self) -> u64 {
        bytes(&self.assets)
    }
}

/// What a list of items weighs on disk.
fn bytes(items: &[Item]) -> u64 {
    items.iter().filter_map(|item| std::fs::metadata(&item.from).ok()).map(|meta| meta.len()).sum()
}

/// Works out what a compiled deck would need on another machine.
///
/// Reads nothing but metadata and font headers, so it is cheap enough to run
/// as part of `check` and answer "would this talk survive being copied?".
pub fn manifest(deck: &Compiled) -> Manifest {
    let mut out = Manifest::default();
    let root = deck.root();

    for path in deck.asset_paths() {
        let full = root.join(&path);
        if full.exists() {
            out.assets.push(Item { from: full, to: path });
        } else {
            out.missing.push(path);
        }
    }
    // A video is a directory of frames, so every file in it travels.
    let mut expanded = Vec::new();
    for item in out.assets.drain(..) {
        if item.from.is_dir() {
            expanded.extend(directory(&item.from, &item.to));
        } else {
            expanded.push(item);
        }
    }
    out.assets = expanded;
    out.assets.sort_by(|a, b| a.to.cmp(&b.to));
    out.assets.dedup_by(|a, b| a.to == b.to);

    let bundled = crate::deck::bundled_directories();
    let mut staying: std::collections::BTreeMap<String, Vec<PathBuf>> =
        std::collections::BTreeMap::new();
    for (family, file) in deck.font_files() {
        if travels(&file, &bundled) {
            let name = file.file_name().map_or_else(PathBuf::new, PathBuf::from);
            out.fonts.push(Item { from: file, to: Path::new("fonts").join(name) });
        } else {
            staying.entry(family).or_default().push(file);
        }
    }
    out.fonts.sort_by(|a, b| a.to.cmp(&b.to));
    out.fonts.dedup_by(|a, b| a.to == b.to);
    for (family, mut files) in staying {
        files.sort();
        files.dedup();
        out.withheld.push(Withheld { family, files });
    }
    out
}

/// A note to leave in the package, for whoever opens it.
///
/// §57 asks a package to carry metadata. The metadata a person actually needs
/// is what to do next, so that is what this says: the one command that runs it,
/// and the families the machine has to have first.
pub fn note(title: &str, executable: &str, manifest: &Manifest) -> String {
    let mut out = String::new();
    out.push_str(title);
    out.push_str("\n\n");
    out.push_str("To present:\n\n    ");
    out.push_str(executable);
    out.push_str("\n\nNothing has to be installed to build it -- it is already built. ");
    out.push('`');
    out.push_str(executable);
    out.push_str(" help` lists the other things it can do.\n");

    if manifest.withheld.is_empty() {
        out.push_str("\nEvery font it needs travels with it.\n");
    } else {
        out.push_str(
            "\nThese typefaces are licensed to the machine they are installed on \
             rather than\nto this presentation, so they could not be copied. \
             Install them before\npresenting, or the text will be set in \
             something else:\n\n",
        );
        for withheld in &manifest.withheld {
            out.push_str("    ");
            out.push_str(&withheld.family);
            out.push('\n');
        }
    }
    if !manifest.missing.is_empty() {
        out.push_str(
            "\nThe deck names these and they were not found, so they are not here \
                      either:\n\n",
        );
        for missing in &manifest.missing {
            out.push_str("    ");
            out.push_str(&missing.display().to_string());
            out.push('\n');
        }
    }
    out
}

/// How deep a packaged directory may nest.
///
/// A bound rather than a judgement about asset trees: `assets/frames/take-3`
/// is three, and nothing a deck ships is anywhere near this. It is here so that
/// a tree this walk cannot make sense of ends the walk instead of the process.
const DEEPEST: usize = 32;

/// Every file under a directory, with its place in the package.
///
/// Follows symbolic links, because `read_dir` and `is_dir` do and a linked
/// assets directory is a perfectly ordinary thing to have. That is also how a
/// walk comes to have no end -- `assets/link -> assets` is an infinite package
/// -- so [`walk`] carries both guards against it.
fn directory(from: &Path, to: &Path) -> Vec<Item> {
    // The real directory this is a walk of, so a link back up to it can be
    // recognised however it is spelt. Falling back to the path as given is
    // right for a directory that cannot be canonicalised: it will not match
    // anything below, which leaves the depth bound as the guard.
    let root = from.canonicalize().unwrap_or_else(|_| from.to_path_buf());
    let mut out = Vec::new();
    walk(from, to, &root, 0, &mut out);
    out
}

/// One level of [`directory`], and then the levels under it.
fn walk(from: &Path, to: &Path, root: &Path, depth: usize, out: &mut Vec<Item>) {
    if depth >= DEEPEST {
        return;
    }
    let Ok(entries) = std::fs::read_dir(from) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name() else { continue };
        let inside = to.join(name);
        if path.is_dir() {
            // A link pointing at the root of the walk, or at anything above it,
            // is the cycle: descending would arrive back here with one more
            // directory on the package path, for ever. Skipped rather than
            // reported, because the files it leads to are already being copied
            // by whichever branch is the real one.
            let real = path.canonicalize().unwrap_or_else(|_| path.clone());
            if root.starts_with(&real) {
                continue;
            }
            walk(&path, &inside, root, depth + 1, out);
        } else {
            out.push(Item { from: path, to: inside });
        }
    }
}

/// Whether a font file may be copied alongside a presentation.
///
/// Provenance, not permission: see the module note. A font under a directory
/// this project bundles was shipped deliberately and under a licence that was
/// checked when it was vendored; a font found on the machine was not.
fn travels(file: &Path, bundled: &[PathBuf]) -> bool {
    let Ok(file) = file.canonicalize() else { return false };
    bundled.iter().any(|directory| {
        directory.canonicalize().is_ok_and(|directory| file.starts_with(directory))
    })
}
