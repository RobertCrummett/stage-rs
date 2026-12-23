#!/usr/bin/env bash
# Builds the engine, then hands over to `stage watch`.
#
#     ./scripts/watch-deck.sh examples/playground.rs
#
# The watching half is `stage watch`, which is a Rust program and so runs on a
# machine with no shell: it rebuilds the deck whenever the source changes and
# replaces the running one in place -- same slide, same camera, same window, and
# nothing closes in between -- so saving the file is the whole gesture. Close the
# window to stop. `crates/stage/src/toolchain.rs` has it, and
# `docs/architecture/cli.md` explains the choices.
#
# What is left here is the part that needs cargo: rebuilding the engine first.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [[ -z "${1:-}" ]]; then
    echo "usage: $0 <deck.rs>" >&2
    exit 2
fi

cargo build --release -p stage -p stage-cli --manifest-path "$ROOT/Cargo.toml" >&2
exec "$ROOT/target/release/stage" watch "$@"
