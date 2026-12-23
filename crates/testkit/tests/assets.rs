//! The guard: every committed asset a test suite depends on is still there.
//!
//! # Why this exists
//!
//! Five suites — the cross-backend GPU agreement census, per-adapter timing,
//! overlay pixel comparison, frame-cost measurement and the glyph-cache
//! identity assertion — passed without asserting anything for eleven commits.
//! Each probed for a directory that ADR-0017 had moved, found it absent,
//! printed "figures are not here" and returned green. They were, between them,
//! the tests covering the most expensive and least obvious behaviour in the
//! project, and nothing said a word.
//!
//! The repointing fixed those five. This is the part that stops it recurring:
//! a rename or a move now breaks *one* loud test that names the file, instead
//! of quietly disarming however many suites happened to probe for it.
//!
//! # Why it lives in `stage-testkit`
//!
//! Three reasons, in order of weight:
//!
//! 1. **The inventory belongs here.** `stage_testkit::required_assets` is the
//!    list; the test that checks it should not be somewhere else, or the two
//!    drift.
//! 2. **It is the cheapest place to fail.** This crate has one dependency and
//!    builds in about a second, so the guard fires before the suites that need
//!    the assets have finished compiling — which is the difference between a
//!    clear message and eighteen seconds of unrelated output.
//! 3. **The alternative needs a new workspace member.** There is no crate at
//!    the repository root, so a "workspace-level" test would mean inventing one
//!    whose only content is this file. Testkit is already the crate every
//!    asset-consuming suite pulls in as a dev-dependency, so it is where a
//!    shared concern goes.
//!
//! It does *not* live in the crates that load the assets, deliberately: putting
//! a copy in each is how the checks drift apart, and putting it in one arbitrary
//! crate means `cargo test -p <other crate>` never runs it.

use stage_testkit::{missing_assets, required_assets};

#[test]
fn every_asset_a_test_suite_depends_on_is_committed_and_present() {
    let missing = missing_assets();
    assert!(
        missing.is_empty(),
        "{} of {} committed test assets are missing.\n\n{}\n\
         Each of these is a file this repository commits, so its absence is a rename, a move or \
         a bad checkout — never \"not on this machine\". A suite that treats it as a skip \
         reports green while testing nothing, which is what this guard exists to prevent.\n\
         Fix the path, or if the asset is genuinely retired, remove its entry from \
         `stage_testkit::required_assets` *and* the suite that loads it.",
        missing.len(),
        required_assets().len(),
        missing
            .iter()
            .map(|a| format!("  {}\n      needed for: {}\n", a.path, a.why))
            .collect::<String>(),
    );
}

#[test]
fn the_inventory_is_well_formed() {
    // Cheap self-checks on the list itself, because a typo'd duplicate or an
    // empty reason makes the failure message above worse at the moment it is
    // most needed.
    let mut seen: Vec<&str> = Vec::new();
    for asset in required_assets() {
        assert!(!asset.path.is_empty(), "an entry has no path");
        assert!(!asset.why.is_empty(), "{} has no reason recorded", asset.path);
        assert!(
            !asset.path.contains('\\'),
            "{} uses a backslash; entries are repository-relative with forward slashes",
            asset.path
        );
        assert!(
            !asset.path.starts_with('/') && !asset.path.contains(':'),
            "{} is not repository-relative",
            asset.path
        );
        assert!(!seen.contains(&asset.path), "{} is listed twice", asset.path);
        seen.push(asset.path);
    }
    // A list that emptied itself would pass every assertion above and the guard
    // as well, which is the same failure this whole file is about.
    assert!(required_assets().len() >= 15, "the inventory has shrunk; was that deliberate?");
}
