//! Where this platform keeps its fonts.
//!
//! `stage-text` does the finding and never names a directory, because where an
//! operating system files its fonts is exactly the kind of knowledge ADR-0011
//! confines to this crate. Porting means adding a branch here, not touching
//! discovery.
//!
//! No FFI: these are environment variables and paths, which `std` reads
//! portably. The module is here for the layering, not for the `unsafe`.

use std::path::PathBuf;

/// The directories a font search should visit, machine-wide ones last.
///
/// Per-user fonts come first because a user who installed a font without
/// administrator rights meant to use it, and a machine-wide font of the same
/// name is the one they were working around.
///
/// Callers should put a presentation's own bundled fonts *before* all of these
/// (§28): a deck that ships a font must get that font on any machine, not
/// whatever happens to be installed under the same name.
#[cfg(windows)]
pub fn system_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();

    // Per-user installs, which need no administrator rights.
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        directories.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
    }

    // The machine-wide directory. `WINDIR` rather than a literal `C:\Windows`,
    // because the system volume is not always C: and a hard-coded path fails
    // silently by finding nothing.
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| String::from("C:\\Windows"));
    directories.push(PathBuf::from(windows).join("Fonts"));

    directories
}

/// The directories a font search should visit on a Mac, the system's last.
///
/// The user's own, then the machine's, then the system's: `Supplemental` is
/// where macOS keeps the fonts a Windows deck most often names -- Arial, Times
/// New Roman, Georgia -- and it is searched before the system's core set so
/// that a name found in both is found where a Windows user would expect it.
#[cfg(target_os = "macos")]
pub fn system_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        directories.push(PathBuf::from(home).join("Library").join("Fonts"));
    }
    directories.push(PathBuf::from("/Library/Fonts"));
    directories.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
    directories.push(PathBuf::from("/System/Library/Fonts"));
    directories
}

/// The directories a font search should visit on any other system: the
/// freedesktop places, the user's first.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_directories() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        directories.push(home.join(".local").join("share").join("fonts"));
        directories.push(home.join(".fonts"));
    }
    directories.push(PathBuf::from("/usr/local/share/fonts"));
    directories.push(PathBuf::from("/usr/share/fonts"));
    directories
}

/// The colour emoji families this system installs that the engine can draw.
///
/// The engine draws colour glyphs from COLR and CPAL, layers of outlines
/// (`stage-text`'s `colr`). Windows' Segoe UI Emoji is that. A Mac's Apple
/// Color Emoji is not -- it is bitmaps (`sbix`) -- and neither is the Noto
/// Color Emoji most Linux desktops have (`CBDT`): asked for, either would load
/// and draw every emoji as nothing, without a word. So elsewhere the answer is
/// none, and a deck that uses an emoji is told which character no font could
/// set, which is the failure §6 wants said.
pub fn colour_emoji_families() -> Vec<String> {
    if cfg!(windows) { vec!["Segoe UI Emoji".into()] } else { Vec::new() }
}

/// Families this system installs that set the characters its prose fonts
/// lack, to be consulted last.
///
/// A Mac's Arial and Times New Roman are Monotype's 5.01, which have no
/// subscript digits and no superscript zero -- the `₂` of CO₂ -- where
/// Windows' Times New Roman has them all. Arial Unicode MS has them, and every
/// Mac since 10.5 has it. Windows needs none.
///
/// It goes where Windows' emoji font goes, which on a Mac is empty
/// (`colour_emoji_families`): consulted after the prose families *and* the
/// mathematics font, so every character either of those sets on Windows --
/// the triangle a list is bulleted with comes from the mathematics font -- is
/// set by the same font on a Mac, and this decides only what nothing else
/// can.
pub fn fallback_families() -> Vec<String> {
    if cfg!(target_os = "macos") { vec!["Arial Unicode MS".into()] } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_machine_directory_is_always_offered() {
        let directories = system_directories();
        assert!(!directories.is_empty());
        assert!(
            directories.iter().any(|d| d.ends_with("Fonts")),
            "{directories:?} names no font directory"
        );
    }

    #[test]
    fn the_machine_directory_comes_last() {
        // A per-user font must win over a machine-wide one of the same name.
        let directories = system_directories();
        let last = directories.last().expect("at least one").to_string_lossy().to_lowercase();
        let machine = if cfg!(windows) { "windows" } else { "/system/" };
        let machine = if cfg!(any(windows, target_os = "macos")) { machine } else { "/usr/" };
        assert!(
            last.contains(machine),
            "the machine directory should be searched last, got {last:?}"
        );
    }

    #[test]
    fn the_directories_are_absolute() {
        for directory in system_directories() {
            assert!(directory.is_absolute(), "{directory:?} is relative");
        }
    }
}
