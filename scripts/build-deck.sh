#!/usr/bin/env bash
# Builds the engine, then compiles a one-file deck with it.
#
#     ./scripts/build-deck.sh ~/talks/gmrc/talk.rs
#     ~/talks/gmrc/talk.exe check      # or render, or pdf
#     ~/talks/gmrc/talk.exe            # present it
#
# The compiling half now lives in `stage build`, which is a Rust program and so
# runs on a machine with no shell (`stage help` lists it). Everything that was
# fiddly about it — which `libstage-*.rlib` to use when several are present,
# moving a running deck's executable aside so the linker can write, `--out-dir`
# rather than `-o` so Windows gets a name it will run — is there, tested, in
# `crates/stage/src/toolchain.rs`.
#
# What is left here is building the *tool*: there has to be a `stage` before
# anything can be asked of it. Keeping the engine current is no longer this
# script's job -- `stage build` rebuilds the library itself when a source is
# newer than it, and refuses the deck if that fails -- so after the first build
# this is `stage build` with a `cargo build` in front that usually does nothing.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [[ "${1:-}" == "--print" ]]; then
    echo "stage build <deck.rs>"
    exit 0
fi
if [[ -z "${1:-}" ]]; then
    echo "usage: $0 [--print] <deck.rs> [extra rustc flags]" >&2
    exit 2
fi

cargo build --release -p stage -p stage-cli --manifest-path "$ROOT/Cargo.toml" >&2
exec "$ROOT/target/release/stage" build "$@"
