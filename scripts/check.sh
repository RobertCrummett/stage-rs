#!/usr/bin/env bash
# Full local verification gate. Run before every commit.
#
# Toolchain note: `cargo fmt` and `cargo clippy` can dispatch to a rustup proxy
# with no default toolchain and fail, while the real binaries work when invoked
# directly. So they are invoked directly, from wherever this machine keeps them.
#
# Finding that directory has now been wrong three times, each time in a way that
# stopped the gate rather than a way that made it lenient:
#
#   1. hard-coded to a scoop path, which broke when the toolchain moved;
#   2. derived from `dirname $(command -v cargo)`, which finds scoop's *shim*
#      directory — that holds cargo, rustc and rustdoc, and no cargo-fmt;
#   3. `~/.cargo/bin`, which here holds rustup proxies with no default
#      toolchain configured, so `cargo-fmt` exists and refuses to run.
#
# Existing and executable was never the question. Whether it *runs* is, so that
# is what is asked: each candidate is tried with `--version` and the first that
# answers is used. A gate that cannot run is worse than no gate, because it
# reports success by never having checked.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

candidates=(
    "$(dirname "$(command -v cargo)")"
    "${CARGO_HOME:-$HOME/.cargo}/bin"
    "$HOME/scoop/apps/rust/current/bin"
)
# Whatever rustup has, newest last so the glob's own order decides.
for toolchain in "$HOME/.rustup/toolchains"/*/bin; do
    [ -d "$toolchain" ] && candidates+=("$toolchain")
done

bin="" fmt="" clippy=""
for dir in "${candidates[@]}"; do
    for suffix in .exe ""; do
        [ -x "$dir/cargo-fmt$suffix" ] && [ -x "$dir/cargo-clippy$suffix" ] || continue
        "$dir/cargo-fmt$suffix" --version >/dev/null 2>&1 || continue
        bin="$dir"
        fmt="$dir/cargo-fmt$suffix"
        clippy="$dir/cargo-clippy$suffix"
        break 2
    done
done

if [ -z "$bin" ]; then
    echo "no cargo-fmt that runs was found. Looked in:" >&2
    printf '  %s\n' "${candidates[@]}" >&2
    exit 1
fi

step() { printf '\n=== %s ===\n' "$1"; }

# Cheapest first, so the gate says no as early as it can. The order is not
# cosmetic: after a one-line change to `stage-core`, clippy answers in 3.0 s and
# `cargo build --workspace --all-targets` takes 18.3 s, and clippy is a
# front-end pass that reports the same type errors. A mistyped name used to cost
# eighteen seconds to hear about; it now costs four.
#
# The build step stays, after them. It is not redundant with `cargo test`: it is
# what compiles the bins and the example decks, which nothing else here does.
step "format"; "$fmt" --check
step "clippy"; PATH="$bin:$PATH" "$clippy" --workspace --all-targets -- -D warnings
step "build";  cargo build --workspace --all-targets

# The test step, with the skips counted.
#
# **A test that skips looks exactly like a test that passes** — `cargo test`
# prints `ok` either way — and this repository has been bitten by that twice:
# three loader tests named a renamed figure and spent their whole lives standing
# down, and five suites went quiet for eleven commits when ADR-0017 moved the
# example assets. Both were invisible because nothing counted.
#
# A stand-down that goes through `stage_testkit::skip` prints one recognisable
# line, so the count is a `grep -c`. `--nocapture` is what lets it out of the
# harness; the output goes to the terminal as it always did, through `tee`, and
# only the tally is added.
#
# It counts the stand-downs that announce themselves, which is not all of them:
# the workspace still has silent `else { return }` guards in crates nobody has
# been through. `docs/architecture/testing.md` says which crates are audited.
#
# A *number* rather than a threshold, deliberately. How many skips are legitimate
# depends on the machine — the reference fonts, poppler, Python, a GPU, an
# interactive desktop — so there is nothing to assert. What there is to do is
# notice it moving.
step "test"
log="$(mktemp)"
trap 'rm -f "$log"' EXIT
cargo test --workspace -- --nocapture 2>&1 | tee "$log"
printf '\n%s test(s) stood down (SKIP:)\n' "$(grep -c '^SKIP: ' "$log" || true)"

printf '\nall checks passed\n'
