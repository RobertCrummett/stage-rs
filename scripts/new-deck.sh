#!/usr/bin/env bash
# Starts a new deck.
#
#     ./scripts/new-deck.sh mytalk
#
# A deck is a Rust crate (AGENTS.md §15b), which means three things have to
# agree before `cargo` will look at it: the package name, the library and binary
# names inside it, and the workspace's `members` list. Copying an existing deck
# gets the first of those and none of the others, and the error cargo gives for
# the last one -- "current package believes it's in a workspace when it's not"
# -- names the fix without saying that the package name also has to change.
#
# So this does all three, and writes a deck small enough to read in one go
# rather than a copy of a deck that is already doing something else.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="${1:-}"

if [[ -z "$NAME" ]]; then
    echo "usage: $0 <name>" >&2
    echo "  a short lowercase name: the crate becomes deck-<name>" >&2
    exit 2
fi
if [[ ! "$NAME" =~ ^[a-z][a-z0-9_]*$ ]]; then
    echo "'$NAME': use lowercase letters, digits and underscores" >&2
    exit 2
fi

DIR="$ROOT/examples/$NAME"
if [[ -e "$DIR" ]]; then
    echo "$DIR already exists" >&2
    exit 1
fi

# The workspace first, before anything is written.
#
# It used to be last, on the reasonable-sounding grounds that the files should
# exist before cargo is told about them. That is the wrong way round for the
# failure that actually happens: this step is the only one that can fail, and
# when it did -- `set -e` and a dead `assert` -- the script left a half-made
# crate in `examples/` that cargo could not see and the author had to delete by
# hand. Failing before touching anything leaves nothing to clean up.
#
# Anchored on `"crates/*"` rather than on a deck's name. It anchored on
# `"examples/radiometric"`, which ADR-0017 removed, so the assertion fired on
# every run and the script died exactly there.
python - "$ROOT/Cargo.toml" "$NAME" <<'PYEOF'
import io
import sys

path, name = sys.argv[1], sys.argv[2]
s = io.open(path, encoding="utf-8").read()
# The engine's own glob, which is the one entry that cannot go away: a
# workspace with no `crates/*` in it is not this workspace.
needle = '"crates/*"'
assert needle in s, "the members list has moved; add examples/%s by hand" % name
entry = '"examples/%s"' % name
if entry not in s:
    s = s.replace(needle, '%s, %s' % (needle, entry), 1)
    io.open(path, "w", encoding="utf-8").write(s)
PYEOF

mkdir -p "$DIR/src" "$DIR/Figures"

cat > "$DIR/Cargo.toml" <<EOF
# A talk, written in the runtime's own authoring API.
#
# A deck is a Rust crate (AGENTS.md §15b). This one is both a library and a
# binary: the library so a test can compile the same deck the presenter sees,
# the binary so \`cargo run -p deck-$NAME\` shows it.

[package]
name = "deck-$NAME"
version.workspace      = true
edition.workspace      = true
rust-version.workspace = true
publish = false

[lib]
name = "deck_$NAME"
path = "src/lib.rs"

[[bin]]
name = "$NAME"
path = "src/main.rs"

[dependencies]
stage = { path = "../../crates/stage" }

[lints]
workspace = true
EOF

cat > "$DIR/src/main.rs" <<EOF
//! Runs the deck.
//!
//! \`cargo run -p deck-$NAME\` presents it; \`-- render s 1920\` writes one PNG
//! per state; \`-- pdf\` exports it; \`-- check\` compiles it and says what
//! happened. All the binary does is hand over the deck, because everything a
//! deck can be asked to do belongs to the runtime.

use stage::prelude::*;

fn main() -> ExitCode {
    deck_$NAME::deck().run()
}
EOF

cat > "$DIR/src/lib.rs" <<EOF
//! A talk.
//!
//! Everything below the palette is this deck's own: the engine has no idea what
//! a slide title or a page number is, and §14 requires that it never learn.
//!
//! For more of the API than this uses, read \`examples/demo/src/lib.rs\` (a
//! figure, an equation, a video, a live plot fed by a Python solver) and
//! \`examples/README.md\`, which indexes a ladder of single-file decks, one idea
//! each.

use stage::prelude::*;

/// The accent colour. \`hex\` is checked when the deck is compiled, so a typo in
/// a colour is a compile error rather than a black rectangle in a talk.
const ACCENT: Color = hex("#90C5FB");

// --- this deck's own vocabulary (§14) ---------------------------------------

/// A slide's heading.
fn slide_title(title: &str) -> Content {
    place(Top + Left).at(inches(1.0), inches(0.8)).body(text(title).size(pt(88.0))).into_content()
}

/// The number in the corner.
///
/// The deck cannot know what number a slide is -- it is written before the
/// document is broken into pages -- so it leaves a counter for layout to fill
/// in. That is the whole mechanism; there is no page-number feature.
fn page_number() -> Content {
    place(Bottom + Right)
        .at(inches(-0.6), inches(-0.5))
        .body(styled().fill(ACCENT).size(pt(32.0)).body(counter("page")))
        .into_content()
}

// --- the slides -------------------------------------------------------------

fn title() -> Content {
    content![
        place(Horizon + Center).body(
            styled().align(Center).body(
                text("A Title").size(pt(96.0))
                    + linebreak()
                    + text("and a subtitle").size(pt(48.0)).fill(ACCENT),
            )
        ),
        page_number(),
    ]
}

fn first() -> Content {
    content![
        slide_title("The first thing"),
        place(Top + Left).at(inches(1.0), inches(2.6)).body(
            styled().size(pt(48.0)).leading(em(0.6)).body(
                text("Ordinary prose, with ")
                    + text("a word picked out").bold().fill(ACCENT)
                    + text(" in the middle of it.")
                    + parbreak()
                    + list(["one point", "another point"])
            )
        ),
        page_number(),
    ]
}

/// The deck.
pub fn deck() -> Deck {
    Deck::new()
        .title("A Title")
        .font("Arial")
        .text_size(pt(60.0))
        .text_fill(Color::WHITE)
        // Figures resolve against the deck's own directory rather than the
        // working directory, so a built deck runs from anywhere (§28).
        .assets(deck_root!())
        .slide(title())
        .slide(first())
}
EOF

echo "wrote examples/$NAME"
echo
echo "  cargo run -p deck-$NAME -- check          compile it, and say what happened"
echo "  cargo run -p deck-$NAME -- render s 1920  one PNG per state"
echo "  cargo run -p deck-$NAME -- pdf            export it"
echo "  cargo run -p deck-$NAME                   present it"
