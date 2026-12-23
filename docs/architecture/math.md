# Mathematics

The `MATH` table and, later, mathematical layout.

Required by AGENTS.md §69. Governed by §7 ("mathematics is a first-class
requirement") and §63 ("don't bake pixels too early").

## Why a font table at all

§7 forbids rendering equations as pre-generated images: a fraction must become
a scene object with a numerator and a denominator, individually addressable and
animatable. So the engine has to decide *where* things go — and a maths font is
the only thing that knows. TeX's constants are Computer Modern's measurements,
not universal ones; hard-coding them produces equations that look approximately
right in one font and wrong in every other.

`stage-text`'s `math` module reports what the font says. It does not decide what
to do about it — §64 keeps layout separate from the data layout consumes.

## Three parts

| Part | Answers |
|---|---|
| `MathConstants` | ~57 measurements: subscript drop, fraction rule thickness, the maths axis, script scale-downs |
| `MathVariants` | how a glyph stretches: pre-drawn variants, then an assembly recipe |
| glyph info | italic corrections, top-accent attachment, extended shapes |

Measured from New Computer Modern Math (1000 units per em): axis height 250,
fraction rule thickness 40, script scale 70%, script-script 50%, 163 vertically
stretchy glyphs, 86 horizontally.

## Stretchy delimiters

The reference deck writes `lr({, size: #500%)`. A brace that large is **not a
scaled brace** — scaling thickens the strokes with the height. The font supplies
progressively larger pre-drawn variants (8 for a brace, 1001 to 3001 units), and
past the largest, an assembly:

```
bottom hook  750
extender     748   [repeatable]
middle cusp 1500
extender     748   [repeatable]
top hook     750
```

`GlyphConstruction::assemble` finds the fewest repetitions that can reach the
target, then takes up the slack by overlapping the joints further. Overlap is
bounded below by the font's `minConnectorOverlap` (20 here) and above by the
shorter connector at each joint, so a piece count spans a *range* of lengths.

The pieces overlap, and are drawn as **one shape** (`Content::Assembly`, whose
outlines the lowering joins). Painted one at a time, each put the soft edge of
the overlap down again and a long brace had a bead at every joint.

Two choices worth stating:

- **Slack is spread evenly across joints**, not piled onto the first. Piling it
  on makes a brace's arms asymmetric, which is obvious at the sizes §7 asks for.
- **A delimiter may end up bigger than requested, never smaller.** A delimiter
  that falls short fails to enclose what it wraps, which is worse than one that
  is slightly generous.

### When a delimiter grows at all

Matched parentheses written in an expression become a `Delimited` node and grow
to hold what is between them: a fraction inside parentheses that stayed the
height of a letter is the classic sign of an equation set by something that is
not a typesetter. Function application is not that case — `f(x)` is parsed as a
call and keeps plain parentheses.

`DelimitedSubFormulaMinHeight` is the height at which the font says a delimited
expression counts as a *subformula* and its delimiters should be enlarged. Below
it they are not. Reading the constant the other way round — as a floor to
stretch *up* to — puts outsized parentheses around every `(x)` in a deck, which
is how the mistake announces itself.

### A stated height

`lr({, size: 500%)` is a brace beside a block of prose, spanning material the
equation does not contain. Stretching to the contents cannot express it, because
there are none, so `Delimited` carries an optional `size`: a multiple of the
size in force, which is what an author who writes `500%` means by it.

`size:` is a **named option**, and the notation now understands those. An option
is a setting rather than a sub-expression, so its value is taken as raw text and
interpreted by whichever function asked for it — `500%` is a measurement, and
parsing it as three symbols would only have to be undone. Only names in a fixed
list are recognised, because otherwise `a : b` — an ordinary ratio — reads as an
argument named `a` and the colon vanishes from the equation.

A size must be **positive and finite**. `f64::from_str` accepts `inf`,
`infinity`, `NaN`, and overflows `1e400` to infinity without a word, so
`size: inf` used to give a delimiter no finite coordinate to be drawn at while
`size: wide` — the same nonsense — was already reported. Both are now.

### What `lr` may lift

`lr(..)` takes the delimiters out of its own contents: the first and last things
inside it become the pair that stretches. The test used to be *"is it a
symbol"*, which every character in `lr(a+b)` passes — so that set as a stretched
`a`, a plus, and a stretched `b`, with every character still on the slide and
two of them meaning something they do not mean. The test is now whether the
character is a delimiter: `Class::Open` or `Class::Close`, plus the vertical
bars, which `class_of` calls `Ord` because that is how they *space* and which
are delimiters all the same.

One end being a delimiter and the other not is reported rather than ignored. It
used to return the row unchanged, which also discarded `size:` — a `500%` that
vanished with nothing said.

## Verification

Every constant was cross-checked against an independent Python reader of the
same font. That caught a real error: the table opens with **four plain 16-bit
fields** before the 51 `MathValueRecord`s, and treating them all as records
shifted every later constant by four bytes —
`radicalDegreeBottomRaisePercent` read as 7228% instead of 60%. The check that
settles the alignment is that `MathConstants` ends at exactly the offset where
`MathGlyphInfo` begins; `the_constants_table_ends_where_glyph_info_begins`
asserts it.

Visual confirmation is `cargo run -p stage-render --example stretchy`, which
draws a brace at eight requested sizes, coloured by mechanism. The thing to look
at is the variant-to-assembly transition: if stroke weight jumps there, the
assembly is wrong.

Verifying it was itself instructive. Three apparent bugs turned out to be the
harness rather than the code, each found by measuring pixels rather than
trusting a glance:

1. The largest brace looked asymmetric — it was clipped by a fixed-height
   canvas. The example now sizes the canvas from its content.
2. Variants looked misplaced against assemblies — a variant is an ordinary
   glyph and descends below the baseline, while assembly parts have boxes
   running `-height..0`. The example bottom-aligns both.
3. The first fix for that applied the font scale twice, throwing the larger
   variants off-canvas.

The assemblies themselves measured symmetric to within 0.9%, antialiasing
included, at every size.

## Layout: `stage-math`

`MathNode` (what it is) -> layout -> `MathBox` (where it goes) -> scene.

Nothing in the layout engine contains a magic number for how far a subscript
drops or how thick a bar is. Every measurement comes from `MathConstants`,
which is the whole point of §7 asking for real typesetting rather than
approximate stacking: TeX's numbers are Computer Modern's, and a font that is
not Computer Modern needs its own.

### Style

Four levels -- display, text, script, script-script -- plus an orthogonal
*cramped* flag for places with no room to grow upward (under a radical, in a
denominator). Display and text are the same **size** and differ only in how airy
constructions are, which is why the font carries a display variant of nearly
every fraction measurement.

Two rules that look like bugs until worked through:

- `ScriptScript` is a fixed point. A superscript on a superscript on a
  superscript does not shrink a fourth time; it would be illegible.
- A **display** fraction sets its parts at *text* level, not script. Only
  nesting shrinks them.

### Spacing

TeX's atom classes, unchanged in forty years because they are right. `a+b` is
not `a b` with a plus between: the plus is a binary operator and takes a medium
space, unless it is a *sign*, in which case it takes none. `resolve_binary`
demotes a `Bin` with nothing on its left to `Ord`.

That rewrite is **sequential and in place**, so a demotion changes what the next
atom sees. In `+ + y` the first plus is demoted, so the second follows an
ordinary atom and stays binary. TeX behaves the same way; it has a test of its
own because it reads as a bug.

Medium and thick spaces vanish in script styles. Thin does not.

### Constraint solving

The font's nominal shifts are a starting point, not an answer. A fraction's
numerator must clear the bar by at least `fractionNumeratorGapMin`, so where a
deep numerator would collide, the shift grows. Scripts are pushed apart by three
separate constraints: clearing the base, clearing the baseline by the font's
minimum, and -- with both present -- clearing each other.

When a sub/superscript pair is too tight, the **subscript** moves first. Moving
the superscript would detach it from its base; `x_i^2` should read as attached.

**On a letter or a number the shifts are the font's and nothing else** (TeX's
rule 18a). `p` descends and `b` ascends, and clearing them put the index of
`p_i` below that of `x_i` in the same line and the square of `b^2` above that of
`a^2`. Only something built -- a bracket, a fraction, a group -- has to be
cleared.

### Two asymmetries that are deliberate

- A superscript clears the base's **italic correction**; a subscript does not.
  The overhang on a slanted glyph is at the top.
- **An operator's glyph states the same lean the other way round**, and for a
  long time this file read it as a letter's. A letter's advance stops short of
  its overhang, so the correction is *added* for the superscript. An integral's
  advance already reaches the top of the sign — the displayed one in this font
  is 999 wide with ink to 943 — and its correction, 459, is how far the foot is
  *behind* that. Adding it to the upper limit counted the lean twice: both
  limits stood in a column to the right of the sign, the upper half an em clear
  of it and the lower nowhere near the foot. So on an operator symbol the
  superscript sits at the advance and the subscript tucks in by the correction,
  and each is the same distance from the ink. It was wrong inline too, by half
  as much, which is why only the displayed one was reported.
- **A script on a delimiter that grew keeps the gap it had before it did**
  (`delimiter_tuck`). A parenthesis's side bearing grows with it — 101 units on
  the plain glyph, 277 on the largest drawn — and it is a curve, so at the
  height a superscript sits the ink has swung further back the taller it is.
  The gap is therefore measured where the script is: from the delimiter's ink
  in the band at its top (or its foot) to its advance, on the glyph as
  stretched and as plain, and the script moves in by the difference. A
  delimiter that did not grow measures the same twice, so every `(x)^2` is
  where it was. Reported as an exponent on `lr(( a/b ))` standing further off
  than the one on `(m - m_0)` beside it.
- An uncovered character occupies **no** width, rather than a guessed one, so
  the gap in the output is honest about what happened. `stage-text`'s
  diagnostics name it.

### ASCII is mapped into mathematics

An author types `-`, which is U+002D HYPHEN-MINUS -- a short dash sized for
hyphenating words. Mathematics wants U+2212 MINUS SIGN, set at the same width
and weight as the plus it pairs with. `math_char` maps it, along with the
apostrophe (to a prime) and the asterisk. The difference is glaring once seen,
and it was seen: the first render of `-x + y = z` had a visibly stunted hyphen
next to a full-width plus.

That fix then broke a width-comparison test, which caught that `classed()` was
not applying the same mapping -- so `classed('-', Ord)` drew a hyphen where
`symbol('-')` drew a minus.

## Verification

Layout tests assert *relationships*, not coordinates: "the numerator clears the
bar", "the scripts do not overlap", "a superscript on an integral sits higher
than one on an x". A test pinning an exact offset would need rewriting on every
font change and would not say what it protected.

One such test was wrong and worth recording. "A descending numerator raises the
fraction" failed, because at display style the nominal shift is generous enough
that an ordinary descender never binds the constraint -- and `a` is a hair
taller than `y`. Replaced by the actual invariant, checked across styles and
numerator shapes: *no numerator piece ever overlaps the bar*.

Visual confirmation is `cargo run -p stage-render --example equation`.

### Radicals and stretchy delimiters

Both go through one helper, `stretch_vertical`, which asks the font for a glyph
at least a given height. Below the largest pre-drawn variant it gets one glyph;
above it, the assembly recipe runs.

**The origin convention differs between the two, and that caused a real bug.**
A pre-drawn variant is an ordinary glyph: its origin is the baseline, and a
parenthesis descends below it. Assembly parts are not -- their boxes run from
`-height` to `0`, so their origin is their foot. Returning both unchanged made a
radical's bar float clear of its sign, because the caller cannot tell which
shape it received. `stretch_vertical` now normalises to the assembly's
convention by lifting a variant by its own descent. (This is the *second* time
this distinction bit: the `stretchy` example hit it too.)

A radical stretches its sign to cover the radicand, the gap above it and the
rule's thickness, then draws the bar itself. Fonts draw only the hook -- never
the bar -- because the bar's length depends on what is under it.

Delimiters centre on the **maths axis**, not the baseline. The axis is where a
fraction bar sits, and a parenthesis centred on the baseline looks tipped in any
formula containing a fraction.

An nth root's index does **not** widen the root, and asserting that it did was a
test bug. This font sets `radicalKernBeforeDegree` to 278 and
`radicalKernAfterDegree` to **-556**: the negative kern pulls the sign back over
the index so it tucks into the crook, and the two roughly cancel. That is the
intended typography.

### A large operator is bigger in display style

A summation set at the size of the letters around it is wrong rather than
merely small. A displayed sigma is supposed to stand as tall as the expression
it governs, and one that does not makes a geometric series read as a typing
accident beside its own fraction — which is how this was reported.

Every maths font draws at least two sizes of every large operator, and says
which to use through `DisplayOperatorMinHeight`: *in display style, no smaller
than this*. `Context::display_variant` reaches for it, and the choice is the
font's twice over — the font sets the threshold and the font supplies the
variants that clear it. Nothing in the layout has a size in it.

Three things it deliberately does not do:

- **It does not scale.** Enlarging an outline thickens every stroke with it.
  Same argument as `stretch_vertical`, same reason §7 wants real font machinery
  rather than a transform.
- **It does not assemble.** A delimiter grows without limit because it has to
  reach around whatever it is given. An operator has an ordinary size and a
  display size, and a sigma built out of stacked pieces is not something any
  font intends. Past the largest pre-drawn variant, that variant is the answer.
- **It does not re-centre.** The display variants are drawn on the baseline
  with their ink already balanced about the maths axis. Measured rather than
  assumed: New Computer Modern's display sigma runs 19pt up and 9pt down at a
  20pt em, whose midpoint is the 5pt axis exactly.

Self-limiting in both directions: a font with no variants, a character with no
vertical construction, an operator already tall enough, or any style but
display, and the glyph comes back unchanged. Integrals are enlarged too — the
"limits stay beside an integral" rule is about *where the scripts go*, not about
what size the sign is.

**One consequence reached all the way to PDF export.** A variant glyph is
reachable only through `MATH` and is in no character map, so the reverse lookup
that lets each maths glyph say which character it is — `Renderer::speech`, what
becomes `ToUnicode` — did not have it, and the enlarged sigma exported as an
anonymous outline. That was true of every stretched bracket already and nobody
had noticed, because no test had asked a bracket to come back out of a PDF.
`speech` now registers the pre-drawn variants under the character they are a
size of. Assembly *parts* are deliberately left silent: a brace drawn as a
hook, extenders and a cusp is one character in fragments, and giving each
fragment the character would put five copies of it in the extracted text.
`crates/layout/tests/math_speech.rs` covers all three cases.

### Limits, over- and underbraces

One node, `Limits`, covers two constructs that share all their geometry: a
displayed operator's bounds set above and below the sigma, and a brace spanning
its content. They differ in one respect the **font** decides -- whether the
material stretches to the base's width. A brace does; a summation's bound does
not.

That difference also selects which constants apply: a stretched glyph uses the
stretch-stack measurements, an ordinary limit the limit measurements. The font
carries both for exactly this reason.

`overbrace` and `underbrace` are two applications of the same node rather than
a node of their own -- the brace goes above the content, the label above the
brace. Composing keeps the geometry in one place.

`stretch_horizontal` is the mirror of `stretch_vertical` and is simpler: a
horizontal glyph's origin is its left edge whether it is a variant or an
assembly part, so there is no origin convention to reconcile. It returns `None`
when the font does not stretch a glyph sideways, and that `None` is how the
caller tells a brace from an ordinary limit.

Centring happens *after* all three pieces are laid out, against the widest of
them. Guessing the width up front would let a stretched brace be wider than its
base while the base drifted off-centre.

#### Both limits sit the same distance from the operator

A base carrying limits above *and* below is read as one object, and an object
whose halves sit at different distances looks broken rather than deliberate.
Reported as "the limit sits too far beneath the summation sign", and it did —
by nearly twice the space above.

Most of that was the size problem in disguise. `LowerLimitBaselineDropMin` is
measured for a *display-sized* operator; against the small one it governed
instead of the gap, and pushed the lower bound down as though the sigma were
tall. Setting operators at their display size leaves the two font minimums,
which in New Computer Modern differ by 33 units — small, but visible at a
presentation's text size.

So `limits` computes both clearances first, and when both limits are present and
neither is a stretched brace, opens the tighter one to match the looser.
**Only ever opens.** Every font minimum is a minimum, and closing a gap to reach
symmetry would break the one rule this module has — that all its measurements
come from the `MATH` table. A single limit is left exactly where the font puts
it: there is nothing to balance against, and inventing a partner would move
`lim` and every underbrace label for no reason.

### Accents

An accent is **not** a centred limit. The font supplies a top-accent attachment
point for both base and accent, and the two are aligned — which is why a hat
over a slanted `f` sits over its visual middle rather than the middle of its
advance.

Seven things here were found by rendering and then measuring. The first three
are old; the last four were found in one sitting, by somebody reading
`examples/07-maths.rs` carefully and then by the proof sheets added to it.

**Accents stretch only over a compound base.** This font's circumflex variants
run 305, 645, 769, …; an `x` is 528 units wide, so fitting the accent to the
base skips the natural 305 and lands on 645 — more than double the size, for a
base 73 units wider than the accent. On the page it reads as a misprint. TeX
distinguishes a plain hat from a wide one and leaves the choice to the author;
the structural version of that rule is that a hat on one letter is a plain
accent and a hat over an expression is a wide one.

**A combining mark drawn behind its own origin is not the wrong glyph**, though
this section said so for a long time. An author writes U+0304 because that is
what the character means, and in this font it has a zero advance and a negative
attachment:

| mark | advance | attachment | ink |
|---|---|---|---|
| U+0302 combining circumflex | 500 | +250 | 98 to 402 |
| U+0303 combining tilde | 500 | +254 | 84 to 417 |
| U+0304 combining macron | 0 | −263 | −444 to −83 |
| U+20D7 combining arrow | 0 | −264 | −472 to −56 |

That was read as "unusable", and the spacing forms stood in — for a vector,
U+2192, the arrow of `a -> b`: a full em of it over a letter half as wide. But
the attachment point is in the middle of the ink in every row of that table.
What could not use the last two was this file, which centred an accent by half
its *advance*. Aligning attachment points places them exactly, and an accent
with no attachment point is now centred by its ink. So any mark the font gives
an attachment point to is taken as written; the spacing forms are the fallback
for a font that offers neither.

**What stretches is not always the mark that was written.** A macron is a fixed
dash, with no wider variant, and `bar(a b)` was that dash alone over the gap
between the letters. The mark that spans is the overline, U+0305 — TeX's
`\overline` to its `\bar` — and the same structural rule chooses between them:
one letter or several.

**The attachment point is asked of the glyph that was drawn.** An author's `f`
is set as U+1D453, whose attachment is 464 units along; the upright letter's is
264. Asking about the character that was *written* put the hat a fifth of an em
left of the stem, on the one common letter slanted enough to show it.

**An accent adds height and no width.** Its advance is a text-setting number,
and letting it count pushed whatever followed a hatted `f` away by the hat's
overhang.

**And it does not move the scripts.** A superscript is raised to clear a tall
base, and a hat made `f` taller, so the 2 of `hat(f)^2` stood a quarter of an
em above the 2 of `f^2` beside it — one letter, squared, at two heights.
`script` therefore measures the base *without* whatever is drawn over it, through
any number of accents and names, and a test asserts the two are identical for
every mark over a short, a tall and a slanted letter. The accent says something
about the letter; where the exponent goes is the letter's business.

**The accent's ink is what sits on the base, not its box.** An accent glyph is
drawn entirely above its own baseline: the ink of a macron begins about half an
em up. `MathBox::descent` cannot say that, because it is clamped at zero — a
glyph with no ink below the baseline and a glyph resting exactly on it are the
same number there. Resting "the accent's bottom on the base's top" therefore put
the accent's *baseline* at the base's top, and left the bar floating half an em
clear of the `x` it belonged to.

The first repair put the accent's ink bottom *on* the base's ink top, which
traded a bar half an em away for a bar touching: over an `x` it read as a
thickening of the letter's top edge, and from the back of a room it did not
read at all. Both were the same mistake from opposite sides. **The accent keeps
the clearance its designer drew.** An accent glyph is drawn where it belongs
over a base exactly `accentBaseHeight` tall — this font's macron begins 609
units up against a base height of 450, and those 159 units *are* the gap. So a
base taller than that lifts the accent by what it exceeds it by, which is TeX's
rule, and a shorter one leaves it alone. That constant is also what makes
accents line up across `x`, `a` and `o` rather than following each letter's own
height, and a test asserts exactly that. A glyph that was never an accent has
no such clearance to keep and rests on the base.

Two consequences worth stating, because both look wrong at first:

- Over a short base the accent's shift is **zero**, not negative: it is already
  where it belongs. Tests take the accent by position in the row rather than by
  the sign of its shift.
- `descent` is still clamped everywhere else, and should be. The unclamped ink
  bottom is read from the outline in `ink_bottom`, at the one place that needs
  it.

None of this could be caught by asking the box: the box was self-consistently
wrong, and the equation was the only thing that showed it. It was found by
looking at a slide of `examples/07-maths.rs`, which is the argument for having
small decks that exercise the API rather than only talks that use some of it.

When nothing pre-drawn fits and the font offers no assembly, both stretch
helpers fall back to the **largest** variant rather than the natural one. A tiny
tilde over a long expression is worse than one merely not long enough.

`untag` looks through `Tagged` wrappers so a name can never change a structural
decision — without it, tagging a symbol would make it count as compound and
change how an accent over it is set.

### Matrices

Columns are as wide as their widest cell, rows as tall as their tallest, cells
centred in their column, and the grid centred on the maths axis so a matrix
beside an equals sign sits level with it. Cells are set one level down, as TeX
does — a matrix of fractions at display size would be enormous.

Row spacing uses the font's `mathLeading`. Column spacing has **no MATH-table
constant** — the table describes symbols, not arrays — so it is half an em, the
TeX default. That is the one measurement in this engine not taken from the font,
and it is called out rather than buried.

Ragged rows are laid out as written rather than rejected: a malformed matrix
should still render (§34).

A test premise was wrong here too. "A two-column matrix has two distinct x
values" fails, because cells are *centred* in their columns and cells of
different widths therefore start at different x. Restated as the real property:
the column bands do not overlap.

## A subexpression can state its own spacing class

`log` is three letters. They must set tight against each other like any word —
but the *word* is an operator, and takes an operator's space before its
argument. Marking each letter an operator instead spaces the word out as
`l o g`, which is exactly what the first version did.

`MathNode::Classed { class, node }` states what the neighbours see while leaving
the interior spaced by its own rules. It is TeX's `\mathop` and its siblings,
and it is what both `log` and an author's `op("geo")` are built from. Like
`Tagged` and `Alphabet` it is transparent to geometry: it changes what is around
it and moves nothing.

## Quoted prose is set in the text's font

What an author puts in quotation marks, `x = 2.31 " ppm"`, is prose, and is a
`MathNode::Text` rather than a row of symbols. Layout sets it in the font of
the text around the equation when it is given one
(`Context::with_text_font`, which `document.rs` supplies from the equation's
own style), as Typst does: a word in an equation is the word in the sentence
beside it, so in an Arial deck `"depth vs. time"` reads as Arial while the
operators, numbers and radicals stay the maths font's. Without a text font it is
set upright in the maths font, which is what a quotation always was here.

Either way it is **one ordinary atom**. As a row of symbols each character took
its own class, so the hyphen in `"no β-rays"` was spaced as a minus sign (with
a gap either side) and a two-letter quotation was spaced as a subformula; both
were found on a talk's slides. The characters are placed at the text font's
advances and drawn as `Content::Prose` glyphs, which the lowering draws from the
text font and, on the export path, marks with their characters and the text
font's chain index so an exported equation's words are still text. Not shaped:
no kerning and no ligatures, since an equation's words are a few letters and a
shaper would be a second text engine inside this one.

`slash` (an alias) is for a fraction written on the line: `sqrt(1
slash 6)` sets 1/6 on its side, where `1/6` is a fraction.

Two more from Typst, for tables of equations. `display(x)` (`MathNode::Display`)
sets its content in display style wherever it is: a `mat` cell is otherwise set
a level down, as TeX sets it, which makes a column of fractions small. And a
backslash before a character that is not a space is that character and nothing
more: `\(` is a parenthesis that opens no group, so `lr(\(, size: 240%)` is one
tall bracket standing alone -- a column of brackets in a table whose fractions
are centred between them. Together they let `mat(...)` with no brackets align
three equations part by part.

**A number is an ordinary atom**, however many digits it has: `12x` closes up as
`2x` does and `100%` has no gap in it. As a row of several nodes it used to be
spaced as a subformula. What does stand off a number is a quoted word, because
that is a unit: `100 "nT"` gets a thin space whether or not one was written
inside the quotation marks.

**A bracket written against an accent or an alphabet belongs to it.**
`hat(f)(k)` and `bold(u)(k)` are set as `f(k)` is, with no gap, and all of
`hat(f)(k)/2` is over the bar. With a space before the bracket, `hat(f) (k)`,
it is a factor.

## Reading the notation

`stage_math::parse` turns the string a deck writes into the tree above. The
whole vocabulary — every head, every alias, every named space — is the table in
the module documentation of `crates/math/src/parse.rs`, which is the list this
document deliberately does not duplicate; eleven heads had gone unrecorded once
already, and one list that can go stale is better than two.

Some rules in it are worth stating here, because each was wrong and each was
silent.

**Parentheses that only say what a fraction is made of are not drawn.** In
`(a + b)/(c + d)` they are there because a slash binds tighter than a plus and
a written line has no other way to say where the numerator ends. Once the bar
is drawn it says so itself. So exactly one pair goes, from a numerator or a
denominator that is *wholly* a parenthesised group (`ungroup`):

| written | drawn |
|---|---|
| `(a + b)/(c + d)` | no parentheses |
| `((a + b))/((c + d))` | one pair each: two were written |
| `(a + b)^2/(c + d)` | on top only, where they say what is squared |
| `f(x)/2` | kept: an application, not a group |
| `lr((a + b))/c` | kept: asked for by name |

The last row is why the question is asked of the *source* — was this operand
written starting with `(`? — rather than of the node: `lr(( a ))` builds the
same `Delimited` and means the opposite. For most of the parser's life every
pair was kept, on the ground that parentheses "are part of the mathematics".
Everywhere else they are. Reported from a proof sheet in
`examples/07-maths.rs`, which is also where the table above is drawn.

**A separator belongs to the head, not to the parser.** `mat(a, b; c, d)`
divides its columns and rows by them; `N(mu, sigma^2)` is a name applied to two
things with a comma between, and the comma is part of what the reader sees.
Deciding centrally lost the second case: separators became markers for the
matrix parser and were deleted before the ordinary-call arm ever ran, so
`max(a, b)` set as `max(ab)` with no diagnostic. The argument list is now kept
in source order with the separators in it, and the head decides. A separator
that is set gets `Class::Punct` — a thin space after and none before.

**A closer nothing opened is reported, and the rest of the equation survives.**
The top-level sequence stops at a `)` so that whoever opened the bracket can
report it; nobody opens the top level, so `f(x)) + y` used to render as `f(x)`
with an empty error list. The parser consumes the stray closer, says
``unmatched `)` `` at its offset, and carries on.

**A script may not be a closer or a separator.** `(x^)` made the bracket the
exponent and then reported ``unclosed `(` `` at offset 0 — the one bracket that
*was* closed — and `mat(a_, b)` made the comma a subscript and came out one
column wide. A script and a denominator now take a restricted atom that refuses
`)`, `,` and `;`, while an ordinary atom goes on accepting them where they mean
themselves: a comma in `i = 1,2,3,4` is four numbers.

**A marker with nothing before it is reported too.** `x^` said ``nothing after
`^` `` from the day the parser was written; `^x` set a literal caret and said
nothing, even though the module's own table claimed otherwise. It is the same
mistake seen from the other side — `postfix` takes every `^`, `_` and `/` that
*has* something in front of it, so one reaching the atom parser is one that does
not — and it now says ``nothing before `^` `` and sets what follows.

### How deep an equation may nest

Parsing is recursive descent, so `(((((…` five thousand deep is a stack
overflow, and a stack overflow is an **abort**: no diagnostic, no partial
equation, nothing for §34 to report. An equation is authored input rather than a
hostile file, but it is still input somebody can get wrong, and this is the one
way of getting it wrong that takes the process with it.

Two caps, counting two different things:

- **`parse::MAX_NESTING` (64)** bounds how deeply the *parser* recurses. Sixty
  brackets is far past anything a reader could follow; the deepest equation in
  `examples/` is about six. Past it the parser reports `expression nested too
  deeply` **once** — five thousand copies of one message is a worse diagnostic
  than none — consumes the bracket and carries on.
- **`layout::MAX_DEPTH` (256)** bounds how deeply *layout* walks the tree, which
  is a different number because one bracket the parser counts once becomes a
  `Delimited` and a `Row` in the tree. Layout needs its own cap because
  `MathNode`'s constructors are public: a deck can build a tree in a loop that
  no author could have written. Past it the subtree becomes an empty box and
  `Context::too_deep` says so.

Counting turns through `Parser::atom` is what counts nesting, because every
cycle in the parser's call graph passes through it — with one exception that
cost an afternoon to find. `x^(x^(x^(…` enters `atom` for the `x`, which
*returns* before the bracket is read, so the frame that counted has already
given its depth back by the time `postfix_scripts` recurses into `sequence`.
Every other bracketing form was refused and that one still overflowed. It is
counted at the recursion rather than at `atom`.

A third bound is not about the stack at all. `x_1_2_3…` is a loop, not a
recursion: it pops the last node and pushes a deeper one, so a long enough chain
builds a tree thousands deep from a parser that never nested. Nothing notices
until the tree is **dropped**, which the compiler's derived `Drop` does
recursively. `postfix` therefore allows a fragment to be wrapped at most
`MAX_NESTING` times; past that the markers are still consumed, so the rest of
the equation is not then read as an equation of its own.

**What remains open**, stated rather than glossed: `MathNode`'s `Drop` and
`Clone` are still recursive. The caps mean nothing this crate *produces* is deep
enough to matter, but a deck that builds a twenty-thousand-deep tree by hand
still drops it recursively. Making that iterative means hand-writing `Drop` for
every variant, and a manual `Drop` would stop the parser from destructuring a
`MathNode` by value — which `Parser::call` does on the `lr` path and several
places do on `Row`. Not worth the weight for a tree only a deliberate loop can
build; `crates/math/tests/layout.rs` leaks one rather than dropping it, and says
why.

Every error carries a byte range into the equation, and `MathError::context`
turns it into the note a presenter reads: `` in `f(x)) + y`, at `)` `` rather
than the whole expression, which in a long equation names everything and so says
nothing. `unclosed `(`` is anchored on the bracket by both paths that report it
— the call parser and `expect` — which it was not.

## Not yet built

Big-operator limits that switch between beside and above according to style,
overline and underline as rules (the overbar and underbar constants are read
but unused), and matrix column alignment other than centred.
