#!/usr/bin/env python3
"""Generates crates/text/src/unicode_data.rs.

The runtime must be able to name any symbol an author writes, both to offer it
by name in the source language and to say precisely what went wrong when no
font supplies it. That needs Unicode character names, which are data rather
than logic, so they are generated here and checked in.

The generator, not the table, is the source of truth. Rerun it with:

    python scripts/gen_unicode.py

Data comes from Python's own `unicodedata`, which embeds the Unicode Character
Database. That keeps the project offline and avoids vendoring UCD text files,
at the cost of pinning to whichever Unicode version the running Python knows.
The version is recorded in the generated header so a future mismatch is
visible rather than mysterious.
"""

import sys
import unicodedata
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates" / "text" / "src" / "unicode_data.rs"

# Ranges the presentation runtime must speak by name. Deliberately not "all of
# Unicode": a table of every assigned codepoint would be megabytes, and the
# characters a scientific talk needs are mathematics, Greek, arrows, symbols
# and Latin punctuation. Anything outside these still renders -- it just does
# not get named in a diagnostic.
NAMED_RANGES = [
    (0x0020, 0x007E, "Basic Latin"),
    (0x00A0, 0x00FF, "Latin-1 Supplement"),
    (0x0100, 0x017F, "Latin Extended-A"),
    (0x0370, 0x03FF, "Greek and Coptic"),
    (0x0400, 0x04FF, "Cyrillic"),
    (0x2000, 0x206F, "General Punctuation"),
    (0x2070, 0x209F, "Superscripts and Subscripts"),
    (0x20A0, 0x20CF, "Currency Symbols"),
    (0x20D0, 0x20FF, "Combining Diacritical Marks for Symbols"),
    (0x2100, 0x214F, "Letterlike Symbols"),
    (0x2150, 0x218F, "Number Forms"),
    (0x2190, 0x21FF, "Arrows"),
    (0x2200, 0x22FF, "Mathematical Operators"),
    (0x2300, 0x23FF, "Miscellaneous Technical"),
    (0x2400, 0x243F, "Control Pictures"),
    (0x2500, 0x257F, "Box Drawing"),
    (0x25A0, 0x25FF, "Geometric Shapes"),
    (0x2600, 0x26FF, "Miscellaneous Symbols"),
    (0x2700, 0x27BF, "Dingbats"),
    (0x27C0, 0x27EF, "Miscellaneous Mathematical Symbols-A"),
    (0x27F0, 0x27FF, "Supplemental Arrows-A"),
    (0x2900, 0x297F, "Supplemental Arrows-B"),
    (0x2980, 0x29FF, "Miscellaneous Mathematical Symbols-B"),
    (0x2A00, 0x2AFF, "Supplemental Mathematical Operators"),
    (0x2B00, 0x2BFF, "Miscellaneous Symbols and Arrows"),
    (0x1D400, 0x1D7FF, "Mathematical Alphanumeric Symbols"),
    (0x1F300, 0x1F5FF, "Miscellaneous Symbols and Pictographs"),
    (0x1F600, 0x1F64F, "Emoticons"),
    (0x1F680, 0x1F6FF, "Transport and Map Symbols"),
    (0x1F900, 0x1F9FF, "Supplemental Symbols and Pictographs"),
]

# Short names for symbols an author actually types. Every character also gets a
# systematic name derived from its Unicode name, so these are ergonomics, not
# coverage: `sum` is nicer to write than `n-ary-summation`.
ALIASES = {
    "sum": 0x2211, "product": 0x220F, "coproduct": 0x2210,
    "integral": 0x222B, "integral.double": 0x222C, "integral.triple": 0x222D,
    "integral.cont": 0x222E, "integral.surf": 0x222F, "integral.vol": 0x2230,
    "sqrt": 0x221A, "root.cube": 0x221B, "root.fourth": 0x221C,
    "infinity": 0x221E, "oo": 0x221E,
    "plus.minus": 0x00B1, "minus.plus": 0x2213, "times": 0x00D7, "div": 0x00F7,
    "dot.op": 0x22C5, "star.op": 0x22C6, "circle.small": 0x2218,
    "lt.eq": 0x2264, "gt.eq": 0x2265, "eq.not": 0x2260, "approx": 0x2248,
    "equiv": 0x2261, "prop": 0x221D, "tilde.op": 0x223C, "cong": 0x2245,
    "lt.double": 0x226A, "gt.double": 0x226B,
    "in": 0x2208, "in.not": 0x2209, "subset": 0x2282, "subset.eq": 0x2286,
    "supset": 0x2283, "supset.eq": 0x2287, "union": 0x222A, "sect": 0x2229,
    "union.big": 0x22C3, "sect.big": 0x22C2, "empty": 0x2205,
    "forall": 0x2200, "exists": 0x2203, "exists.not": 0x2204, "not": 0x00AC,
    "and": 0x2227, "or": 0x2228, "therefore": 0x2234, "because": 0x2235,
    "arrow.r": 0x2192, "arrow.l": 0x2190, "arrow.t": 0x2191, "arrow.b": 0x2193,
    "arrow.l.r": 0x2194, "arrow.r.double": 0x21D2, "arrow.l.double": 0x21D0,
    "arrow.l.r.double": 0x21D4, "arrow.r.long": 0x27F6, "arrow.r.bar": 0x21A6,
    "arrow.r.hook": 0x21AA, "arrow.r.squiggly": 0x21DD,
    # Long forms as well as the terse ones. An author reaching for a right
    # arrow is at least as likely to write `arrow.right` as `arrow.r`, and a
    # vocabulary that only accepts one spelling makes the other a dead end.
    "arrow.right": 0x2192, "arrow.left": 0x2190, "arrow.up": 0x2191,
    "arrow.down": 0x2193, "arrow.leftright": 0x2194, "arrow.updown": 0x2195,
    "arrow.right.double": 0x21D2, "arrow.left.double": 0x21D0,
    "arrow.leftright.double": 0x21D4, "arrow.right.long": 0x27F6,
    "arrow.left.long": 0x27F5, "arrow.right.maps": 0x21A6,
    "arrow.northeast": 0x2197, "arrow.northwest": 0x2196,
    "arrow.southeast": 0x2198, "arrow.southwest": 0x2199,
    "greater.eq": 0x2265, "less.eq": 0x2264, "not.eq": 0x2260,
    "element": 0x2208, "element.not": 0x2209,
    "intersection": 0x2229, "difference": 0x2216,
    "sum.big": 0x2211, "prod.big": 0x220F,
    "delta.laplace": 0x2206, "gradient": 0x2207, "diff": 0x2202,
    "partial": 0x2202, "nabla": 0x2207, "laplace": 0x2206,
    "prime": 0x2032, "prime.double": 0x2033, "degree": 0x00B0,
    "dots.h": 0x2026, "dots.c": 0x22EF, "dots.v": 0x22EE, "dots.down": 0x22F1,
    "dots.up": 0x22F0,
    "angle": 0x2220, "angle.right": 0x221F, "parallel": 0x2225, "perp": 0x22A5,
    "dagger": 0x2020, "dagger.double": 0x2021, "section": 0x00A7,
    "bullet": 0x2022, "checkmark": 0x2713, "crossmark": 0x2717,
    "ell": 0x2113, "hbar": 0x210F, "wp": 0x2118, "Re": 0x211C, "Im": 0x2111,
    "aleph": 0x2135, "beth": 0x2136,
    "top": 0x22A4, "bot": 0x22A5, "entails": 0x22A8, "turnstile": 0x22A2,
    "square": 0x25A1, "triangle": 0x25B3, "triangle.b": 0x25BD,
    "circle": 0x25CB, "circle.filled": 0x25CF, "diamond": 0x25C7,
    "oplus": 0x2295, "ominus": 0x2296, "otimes": 0x2297, "oslash": 0x2298,
    "odot": 0x2299,
    "ceil.l": 0x2308, "ceil.r": 0x2309, "floor.l": 0x230A, "floor.r": 0x230B,
    "angle.l": 0x27E8, "angle.r": 0x27E9, "norm.bar": 0x2016,
    "quote.l.double": 0x201C, "quote.r.double": 0x201D,
    "dash.en": 0x2013, "dash.em": 0x2014, "minus": 0x2212,
    "space.nb": 0x00A0, "space.thin": 0x2009,
}

GREEK_VARIANTS = {
    "GREEK SMALL LETTER FINAL SIGMA": "sigma.alt",
    "GREEK THETA SYMBOL": "theta.alt",
    "GREEK PHI SYMBOL": "phi.alt",
    "GREEK PI SYMBOL": "pi.alt",
    "GREEK KAPPA SYMBOL": "kappa.alt",
    "GREEK RHO SYMBOL": "rho.alt",
    "GREEK LUNATE EPSILON SYMBOL": "epsilon.alt",
    "GREEK BETA SYMBOL": "beta.alt",
}


def systematic(name: str) -> str:
    """The Unicode name, lowercased and hyphen-joined."""
    return name.lower().replace(" ", "-")


def greek_alias(cp: int, name: str) -> str | None:
    """Greek letters get their bare letter name: alpha, Lambda, xi."""
    if name in GREEK_VARIANTS:
        return GREEK_VARIANTS[name]
    for prefix, cap in (("GREEK SMALL LETTER ", False), ("GREEK CAPITAL LETTER ", True)):
        if name.startswith(prefix):
            letter = name[len(prefix):]
            if " " in letter:  # e.g. "ALPHA WITH TONOS" -- not a bare letter
                return None
            # Unicode spells it LAMDA; everyone else writes lambda.
            letter = {"LAMDA": "LAMBDA"}.get(letter, letter)
            return letter.capitalize() if cap else letter.lower()
    return None


def main() -> int:
    names: list[tuple[int, str]] = []
    aliases: dict[str, int] = {}

    for lo, hi, _block in NAMED_RANGES:
        for cp in range(lo, hi + 1):
            try:
                name = unicodedata.name(chr(cp))
            except ValueError:
                continue
            names.append((cp, name))
            if (g := greek_alias(cp, name)) is not None:
                aliases.setdefault(g, cp)

    # Curated aliases win over derived ones.
    for alias, cp in ALIASES.items():
        aliases[alias] = cp

    # Systematic names fill in everything else. A curated alias that collides
    # with a *different* character's systematic name would make that character
    # unwritable -- silently, since nothing else would notice. Reject instead:
    # completeness of the systematic names is what guarantees an author is
    # never stuck, so it outranks any convenience alias.
    collisions = []
    for cp, name in names:
        key = systematic(name)
        if (claimed := aliases.get(key)) is not None and claimed != cp:
            collisions.append((key, claimed, cp, name))
        aliases.setdefault(key, cp)
    if collisions:
        for key, claimed, cp, name in collisions:
            print(
                f"error: alias {key!r} -> U+{claimed:04X} shadows "
                f"U+{cp:04X} {name}, whose systematic name it is",
                file=sys.stderr,
            )
        print("fix the curated alias in ALIASES; do not ship a hole", file=sys.stderr)
        return 1

    names.sort()
    ordered = sorted(aliases.items())

    lines = [
        "//! Generated by `scripts/gen_unicode.py`. Do not edit by hand.",
        "//!",
        f"//! Unicode {unicodedata.unidata_version}, via the Python that ran the",
        "//! generator. If a future run changes this version, character names may",
        "//! shift; that is visible here rather than silently in a diagnostic.",
        "//!",
        f"//! {len(names)} named characters, {len(ordered)} names in the symbol table.",
        "",
        "/// Unicode blocks this project names characters within.",
        "///",
        "/// Not all of Unicode: a character outside these still renders, it just",
        "/// does not get named in a diagnostic.",
        "pub(crate) static BLOCKS: &[(u32, u32, &str)] = &[",
    ]
    for lo, hi, block in NAMED_RANGES:
        lines.append(f'    (0x{lo:04X}, 0x{hi:04X}, "{block}"),')
    lines += [
        "];",
        "",
        "/// Character names, sorted by codepoint for binary search.",
        "pub(crate) static NAMES: &[(u32, &str)] = &[",
    ]
    for cp, name in names:
        lines.append(f'    (0x{cp:04X}, "{name}"),')
    lines += [
        "];",
        "",
        "/// Symbol names an author can write, sorted for binary search.",
        "///",
        "/// Every named character has a systematic name derived from its Unicode",
        "/// name; common symbols also have a short curated alias.",
        "pub(crate) static SYMBOLS: &[(&str, u32)] = &[",
    ]
    for alias, cp in ordered:
        lines.append(f'    ("{alias}", 0x{cp:04X}),')
    lines.append("];")
    lines.append("")

    OUT.write_text("\n".join(lines), encoding="utf-8")
    size = OUT.stat().st_size
    print(f"wrote {OUT} ({size / 1024:.0f} KB)")
    print(f"  {len(names)} character names")
    print(f"  {len(ordered)} symbol names")
    return 0


if __name__ == "__main__":
    sys.exit(main())
