#!/usr/bin/env bash
# Re-derives the oracle colour values pinned in crates/core/src/color.rs.
#
# Renders known transparentize expressions through Typst and samples the
# resulting pixels. Test-only: Typst never appears in the build or runtime
# (see docs/design/adr-0001-zero-dependencies.md).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${TMPDIR:-/tmp}/stage-probe-color"
mkdir -p "$OUT"

cat > "$OUT/probe.typ" <<'TYP'
#set page(width: 4in, height: 1in, margin: 0in, fill: white)
#place(top+left)[#box(width: 1in, height: 1in, fill: black.transparentize(30%))]
#place(top+left, dx: 1in)[#box(width: 1in, height: 1in, fill: black.transparentize(50%))]
#place(top+left, dx: 2in)[#box(width: 1in, height: 1in, fill: rgb("#90C5FB").transparentize(20%))]
#place(top+left, dx: 3in)[#box(width: 1in, height: 1in, fill: black.transparentize(30%).transparentize(30%))]
TYP

typst compile "$OUT/probe.typ" "$OUT/probe.png" --format png --ppi 20

echo "columns, left to right:"
echo "  1. black.transparentize(30%)"
echo "  2. black.transparentize(50%)"
echo "  3. rgb(#90C5FB).transparentize(20%)"
echo "  4. black.transparentize(30%) applied twice"
python "$ROOT/scripts/png_pixels.py" "$OUT/probe.png" --grid 4
