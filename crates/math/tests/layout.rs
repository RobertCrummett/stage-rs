//! Mathematical layout, measured against the real maths font.
//!
//! These assert *relationships* rather than absolute coordinates. A test that
//! pinned the numerator's exact offset would have to be rewritten whenever the
//! font changed, and would not say what it was protecting. "The numerator sits
//! above the bar and clears it" survives a font change and states the rule.

use stage_math::{Class, Content, Context, MathBox, MathNode, Style, visit};
use stage_text::{Font, MathTable};

/// Runs `body` with a layout context.
///
/// The font is **committed to this repository** (ADR-0006), so its absence is a
/// broken checkout rather than a machine without it. This used to return
/// silently when the file could not be read, which meant every one of the
/// fifty-two tests in this file would report green while asserting nothing —
/// the exact failure `stage_testkit::required` exists to prevent, and the one
/// that let three loader tests spend their whole life skipping over a renamed
/// figure.
fn with_context(body: impl FnOnce(&Context<'_>)) {
    let path = stage_testkit::required("assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    body(&Context::new(&font, &math, 20.0));
}

/// NewCM's units per em, and the two limit gaps this file measures against.
///
/// Written down rather than read back out of the `MATH` table: a test that asks
/// the same table the code asks agrees with it by construction, including when
/// both are wrong. These came from a separate reader of the font, the way
/// `math.rs`'s constants did.
const UPEM: f64 = 1000.0;
const DISPLAY_OPERATOR_MIN_HEIGHT: u16 = 1300;
const UPPER_LIMIT_GAP_MIN: u16 = 200;
const LOWER_LIMIT_GAP_MIN: u16 = 167;

/// The drawable pieces of a laid-out box, with absolute offsets.
fn pieces(root: &MathBox) -> Vec<(f64, f64, MathBox)> {
    let mut out = Vec::new();
    visit(root, |x, y, b| out.push((x, y, b.clone())));
    out
}

#[test]
fn a_symbol_measures_its_own_extent() {
    with_context(|ctx| {
        let x = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        assert!(x.width > 0.0, "a glyph must advance");
        assert!(x.ascent > 0.0, "x sits above the baseline");

        let y = ctx.layout(&MathNode::symbol('y'), Style::DISPLAY);
        assert!(y.descent > 0.0, "y descends below the baseline");

        // Compared with `y` rather than against a fixed tolerance. The upright
        // `x` has a flat serif foot and measured exactly zero; the italic one
        // this now sets has a curved foot that overshoots the baseline by a
        // hundredth of an em, as curved glyphs do everywhere. A fixed tolerance
        // tests the font's overshoot rather than the claim, which is that `x`
        // has no descender in the way `y` does.
        assert!(
            x.descent < y.descent / 4.0,
            "x should not descend like y: x {} vs y {}",
            x.descent,
            y.descent
        );
    });
}

#[test]
fn a_row_advances_and_is_as_tall_as_its_tallest_member() {
    with_context(|ctx| {
        let row = ctx.layout(&MathNode::text("xyz"), Style::DISPLAY);
        let x = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        let y = ctx.layout(&MathNode::symbol('y'), Style::DISPLAY);
        assert!(row.width > x.width, "a row is wider than one of its members");
        assert!(row.descent >= y.descent - 1e-9, "the row must contain y's descender");
    });
}

#[test]
fn class_spacing_widens_a_row() {
    with_context(|ctx| {
        // Same three glyphs either way; only the middle atom's class differs.
        // So the width difference is the binary operator's spacing and nothing
        // else.
        let spaced = ctx.layout(&MathNode::text("x+y"), Style::DISPLAY);
        let bare = ctx.layout(
            &MathNode::row([
                MathNode::symbol('x'),
                MathNode::classed('+', Class::Ord),
                MathNode::symbol('y'),
            ]),
            Style::DISPLAY,
        );
        assert!(
            spaced.width > bare.width,
            "binary spacing should widen the row: {} vs {}",
            spaced.width,
            bare.width
        );
    });
}

#[test]
fn a_leading_sign_takes_no_space_on_its_left() {
    with_context(|ctx| {
        // A leading minus is a sign, so laying out `-x` must match laying out
        // the same row with the minus declared ordinary.
        let sign = ctx.layout(&MathNode::text("-x"), Style::DISPLAY);
        let explicit = ctx.layout(
            &MathNode::row([MathNode::classed('-', Class::Ord), MathNode::symbol('x')]),
            Style::DISPLAY,
        );
        assert!(
            (sign.width - explicit.width).abs() < 1e-9,
            "a leading minus should already be ordinary: {} vs {}",
            sign.width,
            explicit.width
        );
        // And it really is narrower than a genuine subtraction.
        let binary = ctx.layout(&MathNode::text("y-x"), Style::DISPLAY);
        let y = ctx.layout(&MathNode::symbol('y'), Style::DISPLAY);
        assert!(binary.width - y.width > sign.width, "a real minus is spaced");
    });
}

#[test]
fn scripts_are_smaller_than_their_base() {
    with_context(|ctx| {
        let base = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        let scripted = ctx.layout(
            &MathNode::superscript(MathNode::symbol('x'), MathNode::symbol('2')),
            Style::DISPLAY,
        );
        let two_full = ctx.layout(&MathNode::symbol('2'), Style::DISPLAY);

        let parts = pieces(&scripted);
        assert_eq!(parts.len(), 2, "base and superscript");
        let sup = &parts[1].2;
        assert!(sup.width < two_full.width, "a superscript is set smaller");
        assert!(scripted.width > base.width, "and adds to the width");
    });
}

#[test]
fn a_superscript_sits_above_the_baseline_and_a_subscript_below() {
    with_context(|ctx| {
        let up = pieces(&ctx.layout(
            &MathNode::superscript(MathNode::symbol('x'), MathNode::symbol('2')),
            Style::DISPLAY,
        ));
        assert!(up[1].1 < 0.0, "a superscript is above the baseline (negative y)");

        let down = pieces(&ctx.layout(
            &MathNode::subscript(MathNode::symbol('x'), MathNode::symbol('i')),
            Style::DISPLAY,
        ));
        assert!(down[1].1 > 0.0, "a subscript is below the baseline");
    });
}

#[test]
fn a_sub_and_a_superscript_do_not_overlap() {
    with_context(|ctx| {
        // The constraint the font's subSuperscriptGapMin exists to enforce.
        let node =
            MathNode::scripts(MathNode::symbol('x'), MathNode::symbol('i'), MathNode::symbol('2'));
        let parts = pieces(&ctx.layout(&node, Style::DISPLAY));
        assert_eq!(parts.len(), 3);
        let (_, sup_y, sup) = &parts[1];
        let (_, sub_y, sub) = &parts[2];
        let sup_bottom = sup_y + sup.descent;
        let sub_top = sub_y - sub.ascent;
        assert!(
            sub_top > sup_bottom,
            "scripts overlap: superscript bottom {sup_bottom}, subscript top {sub_top}"
        );
    });
}

#[test]
fn a_tall_base_pushes_its_superscript_up() {
    with_context(|ctx| {
        let short = pieces(&ctx.layout(
            &MathNode::superscript(MathNode::symbol('x'), MathNode::symbol('2')),
            Style::DISPLAY,
        ));
        let tall = pieces(&ctx.layout(
            &MathNode::superscript(MathNode::symbol('\u{222B}'), MathNode::symbol('2')),
            Style::DISPLAY,
        ));
        assert!(
            tall[1].1 < short[1].1,
            "a superscript on an integral should sit higher: {} vs {}",
            tall[1].1,
            short[1].1
        );
    });
}

#[test]
fn a_superscript_clears_a_slanted_letters_overhang() {
    with_context(|ctx| {
        // A letter's advance stops short of where its top leans to, so its
        // superscript starts further right than the advance alone, and its
        // subscript does not.
        let node =
            MathNode::scripts(MathNode::symbol('f'), MathNode::symbol('a'), MathNode::symbol('b'));
        let parts = pieces(&ctx.layout(&node, Style::DISPLAY));
        let base = &parts[0].2;
        assert!(base.italic > 0.0, "an italic `f` should carry an italic correction");
        assert!((parts[1].0 - base.width - base.italic).abs() < 1e-9, "the superscript clears it");
        assert!((parts[2].0 - base.width).abs() < 1e-9, "the subscript sits at the advance");
    });
}

#[test]
fn what_follows_a_slanted_letter_clears_its_overhang() {
    with_context(|ctx| {
        // Reported from a slide: the top of `Y` ran into the `)` of `F(Y)` and
        // the `|` of `Y|X`, and `X` sat closer to its `)` than to its `(`. A
        // letter's advance stops short of where its top leans to, so whatever
        // follows starts its italic correction further on, in a row and inside
        // brackets alike.
        let row = ctx
            .layout(&MathNode::row([MathNode::symbol('Y'), MathNode::symbol('|')]), Style::DISPLAY);
        let parts = pieces(&row);
        let (y, bar) = (&parts[0], &parts[1]);
        assert!(y.2.italic > 0.0, "an italic `Y` should carry an italic correction");
        assert!(
            bar.0 >= y.0 + y.2.width + y.2.italic - 1e-9,
            "the bar starts past the overhang: {} against {} + {}",
            bar.0,
            y.2.width,
            y.2.italic
        );

        let fenced =
            ctx.layout(&MathNode::delimited('(', MathNode::symbol('X'), ')'), Style::DISPLAY);
        let parts = pieces(&fenced);
        let (x, close) = (&parts[1], &parts[2]);
        assert!(x.2.italic > 0.0, "an italic `X` should carry an italic correction");
        assert!(
            (close.0 - (x.0 + x.2.width + x.2.italic)).abs() < 1e-9,
            "the closing bracket clears the overhang: {} against {} + {} + {}",
            close.0,
            x.0,
            x.2.width,
            x.2.italic
        );
    });
}

/// NewCM's SpaceAfterScript, in units of the em: 56 of 1000, from a separate
/// reader of the font, as the limit gaps above are.
const SPACE_AFTER_SCRIPT: f64 = 56.0;

#[test]
fn a_subscripted_letter_and_an_operator_owe_nothing_to_what_follows() {
    with_context(|ctx| {
        // The other half of the rule. A letter with only a subscript has set
        // its subscript at the advance, and what follows goes after the
        // subscript, which carries its own correction and the space after a
        // script (the next test), not the letter's; an integral's advance
        // already reaches the top of its sign. Neither adds its correction a
        // second time.
        let subscripted = MathNode::Script {
            base: Box::new(MathNode::symbol('f')),
            sub: Some(Box::new(MathNode::symbol('a'))),
            sup: None,
        };
        let row = ctx.layout(&MathNode::row([subscripted, MathNode::symbol(')')]), Style::DISPLAY);
        let parts = pieces(&row);
        let (base, sub, close) = (&parts[0], &parts[1], &parts[2]);
        let after = SPACE_AFTER_SCRIPT / UPEM * 20.0;
        assert!(base.2.italic > 0.0, "an italic `f` should carry an italic correction");
        assert!(
            (close.0 - (sub.0 + sub.2.width + sub.2.italic + after)).abs() < 1e-9,
            "the bracket follows the subscript and its own correction, not the letter's: {} against {} + {} + {} + {}",
            close.0,
            sub.0,
            sub.2.width,
            sub.2.italic,
            after
        );

        let row = ctx.layout(
            &MathNode::row([MathNode::symbol('\u{222B}'), MathNode::symbol('x')]),
            Style::DISPLAY,
        );
        let parts = pieces(&row);
        let (sign, x) = (&parts[0], &parts[1]);
        assert!(sign.2.italic > 0.0, "the integral should carry an italic correction");
        assert!(
            x.0 - (sign.0 + sign.2.width) < sign.2.italic,
            "the letter is not pushed off by the sign's correction: gap {} against {}",
            x.0 - (sign.0 + sign.2.width),
            sign.2.italic
        );
    });
}

#[test]
fn a_script_ending_in_a_slanted_letter_clears_what_follows() {
    with_context(|ctx| {
        // Reported from a slide: the `Y` of `rho_Y` ran into the `]` of
        // `[rho_Y]`, and the `t` of `Y_t` crowded its `)`. TeX sets a script as
        // a list of its own, so its last letter carries its italic correction
        // (Appendix G, rule 17), and adds \scriptspace after it (rule 18):
        // OpenType MATH's SpaceAfterScript. Both scripts, both sides of a
        // bracket.
        let after = SPACE_AFTER_SCRIPT / UPEM * 20.0;
        let bracketed = |script: MathNode| {
            MathNode::row([MathNode::symbol('['), script, MathNode::symbol(']')])
        };
        for (which, script) in [
            (
                "subscript",
                MathNode::Script {
                    base: Box::new(MathNode::symbol('\u{03C1}')),
                    sub: Some(Box::new(MathNode::symbol('Y'))),
                    sup: None,
                },
            ),
            (
                "superscript",
                MathNode::Script {
                    base: Box::new(MathNode::symbol('\u{03C1}')),
                    sub: None,
                    sup: Some(Box::new(MathNode::symbol('Y'))),
                },
            ),
        ] {
            let parts = pieces(&ctx.layout(&bracketed(script), Style::DISPLAY));
            // `[`, the base, its script, `]`
            assert_eq!(parts.len(), 4, "four glyphs: {parts:?}");
            let (script, close) = (&parts[2], &parts[3]);
            assert!(script.2.italic > 0.0, "an italic `Y` should carry an italic correction");
            assert!(
                close.0 >= script.0 + script.2.width + script.2.italic + after - 1e-9,
                "the {which}'s `]` starts past its overhang and the space after a script: {} against {} + {} + {} + {}",
                close.0,
                script.0,
                script.2.width,
                script.2.italic,
                after
            );
        }
    });
}

#[test]
fn an_asterisk_is_a_binary_operator() {
    with_context(|ctx| {
        // `rho_X * k` is a convolution: the asterisk takes a medium space on
        // both sides, as `+` does, where it used to sit against both letters.
        let width = |op: char| {
            ctx.layout(
                &MathNode::row([
                    MathNode::symbol('f'),
                    MathNode::symbol(op),
                    MathNode::symbol('g'),
                ]),
                Style::DISPLAY,
            )
            .width
        };
        let tight = |op: char| {
            ctx.layout(
                &MathNode::row([
                    MathNode::symbol('f'),
                    MathNode::classed(op, Class::Ord),
                    MathNode::symbol('g'),
                ]),
                Style::DISPLAY,
            )
            .width
        };
        assert_eq!(MathNode::symbol('*').class(), Class::Bin);
        assert!(width('*') > tight('*'), "the asterisk is spaced as a binary operator");
        assert!(
            ((width('*') - tight('*')) - (width('+') - tight('+'))).abs() < 1e-9,
            "by the same space as a plus"
        );
        // Alone as a script, `X^*`, it has no neighbours to be spaced from: it
        // sits where any superscript does, past the letter's overhang.
        let parts = pieces(&ctx.layout(
            &MathNode::superscript(MathNode::symbol('X'), MathNode::symbol('*')),
            Style::DISPLAY,
        ));
        let (x, star) = (&parts[0], &parts[1]);
        assert!(
            (star.0 - (x.0 + x.2.width + x.2.italic)).abs() < 1e-9,
            "the star of `X^*` sits at the superscript's place: {} against {} + {}",
            star.0,
            x.2.width,
            x.2.italic
        );
    });
}

#[test]
fn an_integrals_limits_are_each_as_far_from_the_sign() {
    with_context(|ctx| {
        // An operator's glyph states its lean the other way round: the advance
        // already reaches the top of the sign, and the italic correction is how
        // far the foot is behind it. So the upper limit sits at the advance and
        // the lower one tucks in by the correction -- in both sizes of sign.
        //
        // Adding the correction to the upper limit instead, as for a letter,
        // counted the lean twice. It was reported from a slide: the two limits
        // of a displayed integral stood in a column to the right of the sign,
        // the lower one half an em from the foot it belongs to.
        let node = MathNode::scripts(
            MathNode::symbol('\u{222B}'),
            MathNode::symbol('a'),
            MathNode::symbol('b'),
        );
        for style in [Style::DISPLAY, Style::TEXT] {
            let parts = pieces(&ctx.layout(&node, style));
            let base = &parts[0].2;
            let (sup_x, sub_x) = (parts[1].0, parts[2].0);
            assert!(base.italic > 0.0, "the integral should carry an italic correction");
            assert!((sup_x - base.width).abs() < 1e-9, "the upper limit sits at the advance");
            assert!(
                (sup_x - sub_x - base.italic).abs() < 1e-9,
                "and the lower one is behind it by the lean: {sub_x} against {sup_x}"
            );
            assert!(sub_x > 0.0, "though still beside the sign and not under it");
        }
    });
}

#[test]
fn a_fraction_puts_the_numerator_above_the_bar_and_clears_it() {
    with_context(|ctx| {
        let node = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        let parts = pieces(&ctx.layout(&node, Style::DISPLAY));

        let rule = parts.iter().find(|(_, _, b)| b.content == Content::Rule).expect("a bar");
        let drawn: Vec<&(f64, f64, MathBox)> =
            parts.iter().filter(|(_, _, b)| b.content != Content::Rule).collect();
        assert_eq!(drawn.len(), 2, "numerator and denominator");

        let (_, num_y, num) = drawn[0];
        let (_, den_y, den) = drawn[1];
        assert!(*num_y < 0.0, "the numerator is above the baseline");
        assert!(*den_y > 0.0, "the denominator is below it");

        let num_bottom = num_y + num.descent;
        let den_top = den_y - den.ascent;
        assert!(num_bottom < rule.1 - rule.2.ascent, "the numerator must clear the bar");
        assert!(den_top > rule.1 + rule.2.descent, "the denominator must clear the bar");
    });
}

#[test]
fn the_bar_gap_survives_any_numerator() {
    with_context(|ctx| {
        // The nominal shift is only a starting point; where a deep numerator
        // would collide, the shift has to grow. Stated as the invariant rather
        // than by comparing two letters -- at display style the nominal shift
        // is generous enough that an ordinary descender never binds the
        // constraint, so `y` over `c` proves nothing.
        let deep = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        for numerator in [
            MathNode::text("a"),
            MathNode::text("y"),
            MathNode::subscript(MathNode::symbol('x'), MathNode::symbol('j')),
            deep,
        ] {
            for style in [Style::DISPLAY, Style::TEXT] {
                let laid =
                    ctx.layout(&MathNode::fraction(numerator.clone(), MathNode::text("c")), style);
                let parts = pieces(&laid);
                let rule = parts.iter().find(|(_, _, b)| b.content == Content::Rule).expect("bar");
                let bar_top = rule.1 - rule.2.ascent;
                // Every drawable above the bar must be clear of it.
                for (_, y, b) in parts.iter().filter(|(_, _, b)| b.content != Content::Rule) {
                    if *y < rule.1 {
                        assert!(
                            y + b.descent <= bar_top + 1e-9,
                            "a numerator piece at {y} overlaps the bar at {bar_top}"
                        );
                    }
                }
            }
        }
    });
}

#[test]
fn a_deep_numerator_does_raise_the_fraction() {
    with_context(|ctx| {
        // Where the constraint *does* bind: a numerator that is itself a
        // fraction descends far enough to push the whole thing up.
        let plain = ctx
            .layout(&MathNode::fraction(MathNode::text("a"), MathNode::text("c")), Style::DISPLAY);
        let deep = ctx.layout(
            &MathNode::fraction(
                MathNode::fraction(MathNode::text("a"), MathNode::text("b")),
                MathNode::text("c"),
            ),
            Style::DISPLAY,
        );
        assert!(
            deep.ascent > plain.ascent,
            "a nested numerator should raise the fraction: {} vs {}",
            deep.ascent,
            plain.ascent
        );
    });
}

#[test]
fn a_fraction_bar_spans_the_wider_of_its_parts() {
    with_context(|ctx| {
        let node = MathNode::fraction(MathNode::text("a"), MathNode::text("bcd"));
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);
        let rule = parts.iter().find(|(_, _, b)| b.content == Content::Rule).expect("bar");
        assert!((rule.2.width - laid.width).abs() < 1e-9, "the bar spans the fraction");

        let num = ctx.layout(&MathNode::text("a"), Style::DISPLAY.numerator());
        assert!(laid.width > num.width, "the fraction is as wide as its wider part");
    });
}

#[test]
fn a_display_fraction_is_airier_than_an_inline_one() {
    with_context(|ctx| {
        let node = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        let display = ctx.layout(&node, Style::DISPLAY);
        let inline = ctx.layout(&node, Style::TEXT);
        assert!(
            display.height() > inline.height(),
            "display {} should exceed inline {}",
            display.height(),
            inline.height()
        );
    });
}

#[test]
fn a_nested_fraction_is_set_smaller() {
    with_context(|ctx| {
        let inner = MathNode::fraction(MathNode::text("a"), MathNode::text("b"));
        let alone = ctx.layout(&inner, Style::DISPLAY);
        let nested_style = ctx.layout(&inner, Style::DISPLAY.numerator());
        assert!(
            nested_style.height() < alone.height(),
            "a fraction inside a numerator should shrink: {} vs {}",
            nested_style.height(),
            alone.height()
        );
    });
}

#[test]
fn a_radical_encloses_its_radicand() {
    with_context(|ctx| {
        // The sign must reach from below the radicand to above it, and the bar
        // must sit above the radicand with a gap. A sign that merely sat beside
        // the content would look like a tick mark.
        let node = MathNode::sqrt(MathNode::text("x+1"));
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);

        let rule = parts.iter().find(|(_, _, b)| b.content == Content::Rule).expect("a bar");
        let bar_bottom = rule.1 + rule.2.descent;

        // Every radicand piece is below the bar and to the right of the sign.
        let content: Vec<&(f64, f64, MathBox)> =
            parts.iter().filter(|(x, _, b)| b.content != Content::Rule && *x > 0.0).collect();
        assert!(!content.is_empty(), "the radicand should be placed after the sign");
        for (_, y, b) in &content {
            assert!(y - b.ascent >= bar_bottom - 1e-9, "radicand pokes through the bar");
        }
        assert!(laid.ascent > 0.0);
    });
}

#[test]
fn the_radical_sign_grows_with_its_radicand() {
    with_context(|ctx| {
        // A root over a fraction needs a much taller sign than one over a
        // letter, and the font supplies the sizes rather than a scale factor.
        let short = ctx.layout(&MathNode::sqrt(MathNode::text("x")), Style::DISPLAY);
        let tall = ctx.layout(
            &MathNode::sqrt(MathNode::fraction(MathNode::text("a"), MathNode::text("b"))),
            Style::DISPLAY,
        );
        assert!(
            tall.height() > short.height() * 1.5,
            "a root over a fraction should be much taller: {} vs {}",
            tall.height(),
            short.height()
        );

        // And the sign itself grew, not just the box.
        let sign_of = |laid: &MathBox| {
            pieces(laid)
                .into_iter()
                .filter(|(x, _, b)| *x < 1e-9 && b.content != Content::Rule)
                .map(|(_, _, b)| b.height())
                .fold(0.0f64, f64::max)
        };
        assert!(sign_of(&tall) > sign_of(&short), "the sign must stretch, not just the box");
    });
}

#[test]
fn an_nth_root_places_its_index_before_the_sign() {
    with_context(|ctx| {
        let plain = ctx.layout(&MathNode::sqrt(MathNode::text("x")), Style::DISPLAY);
        let cubed =
            ctx.layout(&MathNode::root(MathNode::symbol('3'), MathNode::text("x")), Style::DISPLAY);

        // The index does *not* necessarily widen the root, and asserting that
        // it does was wrong. This font sets radicalKernBeforeDegree to 278 and
        // radicalKernAfterDegree to -556: the negative kern pulls the sign back
        // over the index so it tucks into the crook, and the two roughly
        // cancel. That is the intended typography, not a bug.
        assert!(cubed.width >= plain.width, "the index must not make the root narrower");

        // What must hold: there is one more piece, and it is raised and sits
        // left of the radicand.
        assert_eq!(
            pieces(&cubed).len(),
            pieces(&plain).len() + 1,
            "the index should add exactly one piece"
        );
        let parts = pieces(&cubed);
        let radicand_x = parts.iter().map(|(x, _, _)| *x).fold(f64::NEG_INFINITY, f64::max);
        let index = parts
            .iter()
            .find(|(_, y, b)| *y < 0.0 && b.height() < ctx.em(Style::DISPLAY) * 0.5)
            .expect("a small raised piece");
        assert!(index.1 < 0.0, "the index is raised above the baseline");
        assert!(index.0 < radicand_x, "and sits left of the radicand");
    });
}

#[test]
fn delimiters_stretch_to_their_content() {
    with_context(|ctx| {
        let small = ctx.layout(&MathNode::delimited('(', MathNode::text("x"), ')'), Style::DISPLAY);
        let large = ctx.layout(
            &MathNode::delimited(
                '(',
                MathNode::fraction(MathNode::text("a"), MathNode::text("b")),
                ')',
            ),
            Style::DISPLAY,
        );
        assert!(
            large.height() > small.height(),
            "delimiters must grow with their content: {} vs {}",
            large.height(),
            small.height()
        );
    });
}

#[test]
fn delimiters_centre_on_the_maths_axis_not_the_baseline() {
    with_context(|ctx| {
        // A parenthesis centred on the baseline would look tipped in any
        // formula containing a fraction, because the fraction sits on the axis.
        let node = MathNode::delimited(
            '(',
            MathNode::fraction(MathNode::text("a"), MathNode::text("b")),
            ')',
        );
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);

        // The two delimiters are the leftmost and rightmost pieces; they must
        // sit at the same height as each other.
        let left = parts.iter().min_by(|a, b| a.0.total_cmp(&b.0)).expect("left");
        let right = parts.iter().max_by(|a, b| a.0.total_cmp(&b.0)).expect("right");
        assert!(
            (left.1 - right.1).abs() < 1e-9,
            "a delimiter pair must be level: {} vs {}",
            left.1,
            right.1
        );
        // And the box extends both above and below the baseline.
        assert!(laid.ascent > 0.0 && laid.descent > 0.0, "a delimiter straddles the axis");
    });
}

#[test]
fn a_delimiter_too_tall_for_any_variant_is_assembled() {
    with_context(|ctx| {
        // This font's largest pre-drawn brace is 3.001 em, so the body has to
        // beat that before the assembly recipe runs at all. Two stacked
        // fractions come to almost exactly 3 em and are served by a variant --
        // which is what the first version of this test got wrong. Three levels
        // clear it comfortably.
        let deep = MathNode::fraction(
            MathNode::fraction(
                MathNode::fraction(MathNode::text("1"), MathNode::text("x")),
                MathNode::text("y"),
            ),
            MathNode::fraction(MathNode::text("z"), MathNode::text("w")),
        );
        let laid = ctx.layout(&MathNode::delimited('{', deep.clone(), '}'), Style::DISPLAY);
        assert!(
            laid.height() > ctx.em(Style::DISPLAY) * 3.001,
            "the body must exceed the largest variant for this test to mean anything: {}",
            laid.height()
        );

        let bare = pieces(&ctx.layout(&deep, Style::DISPLAY)).len();
        let with_braces = pieces(&laid).len();
        assert!(
            with_braces > bare + 2,
            "each brace should be several pieces, not one glyph: {bare} -> {with_braces}"
        );
    });
}

#[test]
fn a_stated_height_is_what_the_delimiter_gets() {
    with_context(|ctx| {
        // A brace beside a block of prose: nothing inside it says how tall it
        // should be, so the author says. Five times the size means five times
        // the size, whatever the contents are.
        let em = ctx.em(Style::DISPLAY);
        let tall = ctx.layout(
            &MathNode::delimited_sized(Some('{'), MathNode::Empty, None, 5.0),
            Style::DISPLAY,
        );
        let ordinary =
            ctx.layout(&MathNode::delimited('{', MathNode::text("x"), '}'), Style::DISPLAY);

        assert!(
            tall.height() > ordinary.height() * 2.0,
            "a stated 500% should tower over one sized to a letter: {} vs {}",
            tall.height(),
            ordinary.height()
        );
        // Assembled or a large variant, but in the neighbourhood of what was
        // asked for -- a font's pieces do not divide evenly, so this is not an
        // equality.
        assert!(
            tall.height() > em * 4.0 && tall.height() < em * 7.0,
            "five ems is {}, the brace is {}",
            em * 5.0,
            tall.height()
        );
    });
}

#[test]
fn an_absent_delimiter_leaves_only_the_other_side() {
    with_context(|ctx| {
        // TeX's `\left.` -- how a `cases` construct gets a brace on one side.
        let both = ctx.layout(&MathNode::delimited('(', MathNode::text("x"), ')'), Style::DISPLAY);
        let one = ctx.layout(
            &MathNode::Delimited {
                left: Some('('),
                body: Box::new(MathNode::text("x")),
                right: None,
                size: None,
            },
            Style::DISPLAY,
        );
        assert!(one.width < both.width, "one delimiter is narrower than two");
        assert!(one.width > ctx.layout(&MathNode::text("x"), Style::DISPLAY).width);
    });
}

/// The top and bottom halves of a laid-out limits box, as ink extents measured
/// from the base's baseline: `(base top, base bottom, over bottom, under top)`.
///
/// Everything about limits is a *gap between ink*, so the tests measure ink.
/// The pieces come back in the order `limits` pushes them: base, over, under.
fn stacked(laid: &MathBox) -> (f64, f64, Option<f64>, Option<f64>) {
    let Content::Row(children) = &laid.content else { panic!("limits build a row") };
    let base = &children[0];
    let mut over = None;
    let mut under = None;
    for child in &children[1..] {
        // `dy` is positive downward, so the upper limit is the negative one.
        if child.dy < 0.0 {
            over = Some(-(child.dy + child.box_.descent));
        } else {
            under = Some(child.dy - child.box_.ascent);
        }
    }
    (base.box_.ascent, base.box_.descent, over, under)
}

/// A displayed large operator is drawn from the font's *display* variant.
///
/// Reported as "in display mode, the summation signs are dwarfed by fractions;
/// a geometric series definition looks imbalanced", and that is exactly what it
/// was: the sigma was set at the size of the letters beside it, so a displayed
/// series was a small operator next to a full-height fraction.
#[test]
fn a_displayed_operator_is_larger_than_an_inline_one() {
    with_context(|ctx| {
        for ch in ['\u{2211}', '\u{220F}', '\u{222B}', '\u{2A01}', '\u{22C3}'] {
            let inline = ctx.layout(&MathNode::symbol(ch), Style::TEXT);
            let displayed = ctx.layout(&MathNode::symbol(ch), Style::DISPLAY);
            assert!(
                displayed.height() > inline.height() * 1.1,
                "U+{:04X} is {:.2}pt in display and {:.2}pt inline: the display size is not \
                 being reached for",
                ch as u32,
                displayed.height(),
                inline.height(),
            );
            // Same em, so this is a different glyph rather than a scale.
            assert!(
                (ctx.em(Style::TEXT) - ctx.em(Style::DISPLAY)).abs() < 1e-9,
                "display and text are one size",
            );
        }
    });
}

/// And the point of it: the operator holds its own beside a fraction.
///
/// The reported symptom was a geometric series looking imbalanced, which is a
/// claim about a *ratio* — so that is what is asserted.
///
/// A displayed fraction is genuinely taller than a displayed sum, here and in
/// TeX: the fraction's halves are pushed apart by two shift constants that
/// together come to about two ems, while the font draws its display sigma at
/// 1.4. Being shorter is correct. Being **half** the height was the defect, and
/// two thirds is the far side of it — the number is a fence around the bug
/// rather than a design target, which is why it is loose.
#[test]
fn a_displayed_summation_is_not_dwarfed_by_a_fraction() {
    with_context(|ctx| {
        let sigma = ctx.layout(&MathNode::symbol('\u{2211}'), Style::DISPLAY);
        let fraction = ctx
            .layout(&MathNode::fraction(MathNode::text("1"), MathNode::text("2")), Style::DISPLAY);
        let ratio = sigma.height() / fraction.height();
        assert!(
            ratio > 0.65,
            "a displayed sigma is {:.2}pt against a fraction's {:.2}pt, a ratio of {ratio:.2}",
            sigma.height(),
            fraction.height(),
        );

        // And it reaches the height the font itself declares for display style,
        // which is the rule the ratio above is a consequence of.
        let least = f64::from(DISPLAY_OPERATOR_MIN_HEIGHT) * ctx.em(Style::DISPLAY) / UPEM;
        assert!(
            sigma.height() >= least - 1e-9,
            "{:.2}pt where the font asks for at least {least:.2}pt in display style",
            sigma.height(),
        );
    });
}

/// A summation's two limits sit the same distance from the sigma.
///
/// Reported as "the limit sits too far beneath the summation sign". It did: the
/// font's `LowerLimitBaselineDropMin` is measured for a *display-sized*
/// operator, and against the small one it governed instead of the gap, opening
/// the space below to nearly twice the space above.
///
/// Fixing the size alone leaves the font's own two minimums, which differ.
/// Balancing closes that, and the assertion is tight because the whole point is
/// that a reader cannot see a difference.
#[test]
fn limits_sit_equally_far_above_and_below_the_operator() {
    with_context(|ctx| {
        let node = MathNode::limits(
            MathNode::symbol('\u{2211}'),
            MathNode::text("i=1"),
            MathNode::symbol('n'),
        );
        let laid = ctx.layout(&node, Style::DISPLAY);
        let (top, bottom, over, under) = stacked(&laid);
        let (over, under) = (over.expect("an upper limit"), under.expect("a lower limit"));

        let above = over - top;
        let below = under - bottom;
        assert!(above > 0.0 && below > 0.0, "a limit overlaps the sigma: {above} / {below}");
        assert!(
            (above - below).abs() < 1e-9,
            "the upper limit clears the sigma by {above:.3}pt and the lower by {below:.3}pt",
        );
    });
}

/// Balancing only ever opens a gap; it never closes one below what the font
/// asks for.
///
/// The module's one rule is that every measurement comes from the `MATH` table
/// (§7). Reaching symmetry by tightening a side would break it silently, and
/// the failure would look like a font that draws its limits too close.
#[test]
fn balancing_the_limits_never_tightens_a_font_minimum() {
    with_context(|ctx| {
        let em = ctx.em(Style::DISPLAY);
        let upper = f64::from(UPPER_LIMIT_GAP_MIN) * em / UPEM;
        let lower = f64::from(LOWER_LIMIT_GAP_MIN) * em / UPEM;

        // A tall lower limit and a short upper one, and the reverse, so that
        // whichever side would have been tightened is tried both ways round.
        let pairs = [
            (MathNode::text("i=1"), MathNode::symbol('n')),
            (MathNode::symbol('n'), MathNode::text("i=1")),
        ];
        for (under, over) in pairs {
            let laid = ctx.layout(
                &MathNode::limits(MathNode::symbol('\u{2211}'), under, over),
                Style::DISPLAY,
            );
            let (top, bottom, above, below) = stacked(&laid);
            let above = above.expect("an upper limit") - top;
            let below = below.expect("a lower limit") - bottom;
            assert!(above >= upper - 1e-9, "{above:.3}pt above, the font asks {upper:.3}pt");
            assert!(below >= lower - 1e-9, "{below:.3}pt below, the font asks {lower:.3}pt");
        }
    });
}

/// One limit on its own is left exactly where the font puts it.
///
/// There is nothing to balance against, and inventing a partner would move
/// `lim` and every underbrace label for no reason.
#[test]
fn a_single_limit_is_placed_by_the_font_alone() {
    with_context(|ctx| {
        let laid = ctx.layout(
            &MathNode::Limits {
                base: Box::new(MathNode::symbol('\u{2211}')),
                under: Some(Box::new(MathNode::text("i=1"))),
                over: None,
            },
            Style::DISPLAY,
        );
        let (_, bottom, above, below) = stacked(&laid);
        assert!(above.is_none(), "nothing was asked for above");
        let below = below.expect("a lower limit") - bottom;
        let expected = f64::from(LOWER_LIMIT_GAP_MIN) * ctx.em(Style::DISPLAY) / UPEM;
        assert!(
            (below - expected).abs() < 1e-9,
            "{below:.3}pt below where the font asks {expected:.3}pt",
        );
    });
}

#[test]
fn limits_are_centred_above_and_below_the_base() {
    with_context(|ctx| {
        // A displayed sum sets its bounds over and under the sigma, not beside
        // it. Centring is what distinguishes this from a script.
        let node = MathNode::limits(
            MathNode::symbol('\u{2211}'),
            MathNode::text("i=1"),
            MathNode::symbol('n'),
        );
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);

        let above: Vec<_> = parts.iter().filter(|(_, y, _)| *y < -1e-9).collect();
        let below: Vec<_> = parts.iter().filter(|(_, y, _)| *y > 1e-9).collect();
        assert!(!above.is_empty(), "the upper limit should be above the baseline");
        assert!(!below.is_empty(), "the lower limit should be below it");

        // Each piece's centre should be near the box's centre.
        let mid = laid.width / 2.0;
        for (x, _, b) in parts.iter() {
            let centre = x + b.width / 2.0;
            assert!(
                (centre - mid).abs() < laid.width * 0.5,
                "a limit at centre {centre} is not centred on {mid}"
            );
        }
    });
}

#[test]
fn limits_sit_above_and_below_rather_than_beside() {
    with_context(|ctx| {
        // The distinction from scripts, stated as a measurement: a limits box
        // is taller and no wider than the same content as scripts would be.
        //
        // Compared at *text* style deliberately. In display style a large
        // operator's scripts now become limits automatically, so the two would
        // be the same box and this would prove nothing.
        let base = MathNode::symbol('\u{2211}');
        let as_limits = ctx.layout(
            &MathNode::limits(base.clone(), MathNode::symbol('i'), MathNode::symbol('n')),
            Style::TEXT,
        );
        let as_scripts = ctx.layout(
            &MathNode::scripts(base, MathNode::symbol('i'), MathNode::symbol('n')),
            Style::TEXT,
        );
        assert!(as_limits.height() > as_scripts.height(), "limits stack, so they are taller");
        assert!(as_limits.width < as_scripts.width, "and scripts sit beside, so they are wider");
    });
}

#[test]
fn a_brace_stretches_to_span_its_content() {
    with_context(|ctx| {
        // The font stretches U+23DF horizontally; an ordinary limit does not
        // stretch at all. That difference is what makes a brace a brace.
        let short = ctx.layout(&MathNode::underbrace(MathNode::text("x"), None), Style::DISPLAY);
        let long = ctx.layout(&MathNode::underbrace(MathNode::text("x+y+z"), None), Style::DISPLAY);

        // The brace is the widest piece below the baseline in each.
        let brace_width = |laid: &MathBox| {
            pieces(laid)
                .into_iter()
                .filter(|(_, y, _)| *y > 1e-9)
                .map(|(_, _, b)| b.width)
                .fold(0.0f64, f64::max)
        };
        assert!(
            brace_width(&long) > brace_width(&short) * 1.5,
            "the brace must grow with its content: {} vs {}",
            brace_width(&long),
            brace_width(&short)
        );
        assert!(long.width >= brace_width(&long) - 1e-9, "the box contains its brace");
    });
}

#[test]
fn an_ordinary_limit_does_not_stretch() {
    with_context(|ctx| {
        // `n` over a sum must stay `n`-sized however wide the base is. If
        // stretching were applied indiscriminately, a limit would smear.
        let narrow = ctx.layout(
            &MathNode::over(MathNode::symbol('\u{2211}'), MathNode::symbol('n')),
            Style::DISPLAY,
        );
        let wide = ctx.layout(
            &MathNode::over(MathNode::text("abcdefgh"), MathNode::symbol('n')),
            Style::DISPLAY,
        );
        let limit_width = |laid: &MathBox| {
            pieces(laid)
                .into_iter()
                .filter(|(_, y, _)| *y < -1e-9)
                .map(|(_, _, b)| b.width)
                .fold(0.0f64, f64::max)
        };
        assert!(
            (limit_width(&narrow) - limit_width(&wide)).abs() < 1e-9,
            "an unstretchable limit must keep its size: {} vs {}",
            limit_width(&narrow),
            limit_width(&wide)
        );
    });
}

#[test]
fn an_underbrace_puts_its_label_below_the_brace() {
    with_context(|ctx| {
        // Composition: the brace goes under the content, the label under the
        // brace. Getting the nesting backwards would put the label between.
        let node = MathNode::underbrace(MathNode::text("x+y"), Some(MathNode::symbol('n')));
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);

        // The label is the lowest thing, and the brace is between it and the
        // content.
        let lowest = parts.iter().max_by(|a, b| a.1.total_cmp(&b.1)).expect("a lowest piece");
        assert!(lowest.1 > 0.0, "the label is below the baseline");
        let brace_bottom = parts.iter().filter(|(_, y, _)| *y > 1e-9 && *y < lowest.1).count();
        assert!(brace_bottom > 0, "the brace should sit between content and label");
        assert!(laid.descent > 0.0 && laid.ascent > 0.0);
    });
}

#[test]
fn an_overbrace_grows_upward_and_an_underbrace_downward() {
    with_context(|ctx| {
        let content = MathNode::text("x+y");
        let plain = ctx.layout(&content, Style::DISPLAY);
        let over = ctx.layout(&MathNode::overbrace(content.clone(), None), Style::DISPLAY);
        let under = ctx.layout(&MathNode::underbrace(content, None), Style::DISPLAY);

        assert!(over.ascent > plain.ascent, "an overbrace adds height above");
        assert!(
            (over.descent - plain.descent).abs() < 1e-9,
            "and nothing below: {} vs {}",
            over.descent,
            plain.descent
        );
        assert!(under.descent > plain.descent, "an underbrace adds depth below");
        assert!((under.ascent - plain.ascent).abs() < 1e-9, "and nothing above");
    });
}

#[test]
fn a_differential_closes_up_to_its_variable() {
    with_context(|ctx| {
        // `dif x` is the d and the x side by side, with nothing between them;
        // `f dif x` has a thin space (3 mu, a sixth of an em) before the d.
        let width = |source: &str| {
            let (node, errors) = stage_math::parse(source);
            assert!(errors.is_empty(), "{source}: {errors:?}");
            ctx.layout(&node, Style::TEXT).width
        };
        let (d, x, f) = (width("dif"), width("x"), width("f"));
        assert!(
            (width("dif x") - (d + x)).abs() < 1e-9,
            "dif x: {} against {}",
            width("dif x"),
            d + x
        );
        let thin = 3.0 / 18.0 * 20.0;
        let spaced = width("f dif x") - (f + d + x);
        // the f's italic correction may add to the gap; the gap is at least the thin space
        assert!(
            spaced >= thin - 1e-9 && spaced < thin + 0.25 * 20.0,
            "f dif x: a gap of {spaced} before the d"
        );
    });
}

#[test]
fn a_sum_with_limits_still_spaces_as_an_operator() {
    with_context(|ctx| {
        // §7's spacing depends on class. A summation with bounds is still an
        // operator, not a generic subformula, or the gap before the summand is
        // wrong.
        let node = MathNode::limits(
            MathNode::symbol('\u{2211}'),
            MathNode::text("i=1"),
            MathNode::symbol('n'),
        );
        assert_eq!(node.class(), Class::Op);
        assert_eq!(ctx.layout(&node, Style::DISPLAY).class, Class::Op);
    });
}

#[test]
fn an_accent_sits_above_its_base_without_widening_it_much() {
    with_context(|ctx| {
        let plain = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        let hatted =
            ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0302}'), Style::DISPLAY);
        assert!(hatted.ascent > plain.ascent, "the accent adds height");
        assert!((hatted.descent - plain.descent).abs() < 1e-9, "and nothing below the baseline");
        let parts = pieces(&hatted);
        assert_eq!(parts.len(), 2, "base and accent");
    });
}

#[test]
fn an_accent_overlaps_its_base_rather_than_stacking_on_top_of_it() {
    with_context(|ctx| {
        // An accent glyph is drawn entirely above its own baseline: the ink of
        // a macron begins about half an em up. So an accented `x` is about as
        // tall as the macron alone -- *not* as tall as the two added together,
        // which is what stacking the accent's box on the base's box produced,
        // and which put a visible gap between the bar and the letter.
        //
        // The engine's own rendering is what caught it. This test states the
        // property so a box that is self-consistently wrong cannot pass again.
        let base = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        let macron = ctx.layout(&MathNode::symbol('\u{00AF}'), Style::DISPLAY);
        let barred =
            ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0304}'), Style::DISPLAY);

        assert!(
            barred.ascent < base.ascent + macron.ascent - 1e-9,
            "the accent must overlap the base's height band: {} against {} + {}",
            barred.ascent,
            base.ascent,
            macron.ascent,
        );
        // And short letters get their accents at exactly the same height,
        // which is the whole reason a font states an accent base height: an
        // accent that followed each letter's own ascent would leave `x` and
        // `o` visibly out of line.
        let over_o =
            ctx.layout(&MathNode::accent(MathNode::symbol('o'), '\u{0304}'), Style::DISPLAY);
        assert!(
            (barred.ascent - over_o.ascent).abs() < 1e-9,
            "accents on short letters must line up: {} against {}",
            barred.ascent,
            over_o.ascent,
        );
    });
}

#[test]
fn a_tall_base_pushes_its_accent_up_and_a_short_one_does_not() {
    with_context(|ctx| {
        // `accentBaseHeight` is what makes accents line up across short
        // letters, and what stops a hat from sitting inside a tall one. An `f`
        // reaches well past it; an `x` does not reach it at all.
        let short =
            ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0302}'), Style::DISPLAY);
        let tall = ctx.layout(&MathNode::accent(MathNode::symbol('f'), '\u{0302}'), Style::DISPLAY);
        assert!(
            tall.ascent > short.ascent,
            "a hat on `f` must clear it: {} against {}",
            tall.ascent,
            short.ascent,
        );

        // And the accent still sits above the letter rather than in it.
        let f = ctx.layout(&MathNode::symbol('f'), Style::DISPLAY);
        assert!(tall.ascent > f.ascent, "the accent adds height over a tall base too");
    });
}

#[test]
fn an_accent_stands_clear_of_its_base() {
    with_context(|ctx| {
        // A bar over an `x` whose ink began where the letter's ended was a
        // thickening of its top edge: reported from a slide as "very difficult
        // to see", which from the back of a room it was not at all. The font
        // draws an accent with its clearance built in, over a base of its
        // accent base height, and that clearance is what must survive.
        let em = ctx.em(Style::DISPLAY);
        for (letter, mark) in [('x', '\u{0304}'), ('x', '\u{0302}'), ('f', '\u{0302}')] {
            let base = ctx.layout(&MathNode::symbol(letter), Style::DISPLAY);
            let laid =
                ctx.layout(&MathNode::accent(MathNode::symbol(letter), mark), Style::DISPLAY);
            let parts = pieces(&laid);
            let accent = &parts[1];
            // The accent's box reaches from its own baseline, so its ink is
            // somewhere in the top of it; the ink's *top* is what the box says.
            let ink_top = accent.2.ascent - accent.1;
            assert!(
                ink_top > base.ascent + 0.05 * em,
                "`{letter}` under U+{:04X}: ink to {ink_top}, base to {}",
                mark as u32,
                base.ascent
            );
            assert!(laid.ascent < base.ascent + 0.5 * em, "and it has not floated away");
        }
        // The bar itself: a twentieth of an em wide of the letter at least.
        let barred =
            ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0304}'), Style::DISPLAY);
        let x = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        // A macron is thirty-odd units thick, so its top less that is its foot.
        assert!(barred.ascent - 0.04 * em > x.ascent + 0.1 * em, "a bar clears an `x` by a tenth");
    });
}

#[test]
fn a_hat_sits_over_the_stem_of_the_letter_that_was_drawn() {
    with_context(|ctx| {
        // An author's `f` is drawn as the mathematical italic, which leans: its
        // top is well right of the middle of its advance. The font says where
        // (the top-accent attachment), and it says so of *that* glyph. Asking
        // about the upright `f` the author typed put the hat a fifth of an em
        // to the left, over nothing.
        let laid = ctx.layout(&MathNode::accent(MathNode::symbol('f'), '\u{0302}'), Style::DISPLAY);
        let parts = pieces(&laid);
        let (base, accent) = (&parts[0], &parts[1]);
        let middle_of_hat = accent.0 + accent.2.width / 2.0;
        let middle_of_f = base.0 + base.2.width / 2.0;
        assert!(
            middle_of_hat > middle_of_f + 0.1 * ctx.em(Style::DISPLAY),
            "the hat belongs over the top of the `f`, right of its middle: {middle_of_hat} \
             against {middle_of_f}"
        );
        // And tagging the letter moves nothing, which centring a tagged base
        // used to.
        let tagged = ctx.layout(
            &MathNode::accent(MathNode::tagged("f", MathNode::symbol('f')), '\u{0302}'),
            Style::DISPLAY,
        );
        assert_eq!(pieces(&tagged)[1].0, accent.0);
    });
}

#[test]
fn a_script_is_where_it_would_be_without_the_accent() {
    with_context(|ctx| {
        // Reported from a proof sheet: `f^2` and `hat(f)^2` side by side, the
        // second exponent a quarter of an em higher. The hat had made the base
        // taller and the exponent had climbed to clear it. Whatever is drawn
        // over a letter, its scripts go where the letter's go.
        let scripted = |base: MathNode| {
            let node = MathNode::scripts(base, MathNode::symbol('k'), MathNode::symbol('2'));
            let parts = pieces(&ctx.layout(&node, Style::DISPLAY));
            // The last two glyphs drawn are the scripts, upper then lower.
            let n = parts.len();
            (parts[n - 2].1, parts[n - 1].1)
        };
        for letter in ['f', 'x', 'v'] {
            let plain = scripted(MathNode::symbol(letter));
            for mark in ['\u{0302}', '\u{0304}', '\u{0303}', '\u{0307}', '\u{20D7}'] {
                let marked = scripted(MathNode::accent(MathNode::symbol(letter), mark));
                assert_eq!(marked, plain, "`{letter}` under U+{:04X}", mark as u32);
            }
            // One over another, and a name on the way, change nothing either.
            let twice = scripted(MathNode::accent(
                MathNode::tagged("a", MathNode::accent(MathNode::symbol(letter), '\u{0302}')),
                '\u{0304}',
            ));
            assert_eq!(twice, plain);
        }
    });
}

#[test]
fn an_accent_on_a_single_symbol_is_not_stretched() {
    with_context(|ctx| {
        // This font's circumflex variants run 305, 645, 769... An `x` is 528
        // units wide, so fitting the accent to it skips the natural size and
        // lands on 645 -- more than double, for a base 73 units wider. On the
        // page that reads as a misprint, which is how it was found.
        //
        // TeX distinguishes `\hat` from `\widehat`; the structural version of
        // that rule is that one letter takes a plain accent.
        let single =
            ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0302}'), Style::DISPLAY);
        let compound =
            ctx.layout(&MathNode::accent(MathNode::text("x+y+z"), '\u{0302}'), Style::DISPLAY);

        // The accent is the second piece; see the note in the fallback test
        // about why it is no longer found by the sign of its shift.
        let accent_width = |laid: &MathBox| pieces(laid)[1].2.width;
        assert!(
            accent_width(&compound) > accent_width(&single) * 1.5,
            "only the compound base should stretch its accent: {} vs {}",
            accent_width(&compound),
            accent_width(&single)
        );
    });
}

#[test]
fn tagging_a_base_does_not_change_how_its_accent_is_set() {
    with_context(|ctx| {
        // `untag` exists for this: a name is an annotation, so a tagged symbol
        // must still count as a single symbol and take a plain accent.
        let bare = ctx.layout(&MathNode::accent(MathNode::symbol('x'), '\u{0302}'), Style::DISPLAY);
        let tagged = ctx.layout(
            &MathNode::accent(MathNode::tagged("base", MathNode::symbol('x')), '\u{0302}'),
            Style::DISPLAY,
        );
        assert_eq!(bare.width, tagged.width);
        assert_eq!(bare.ascent, tagged.ascent);
    });
}

#[test]
fn a_mark_drawn_behind_its_own_origin_still_lands_on_its_letter() {
    with_context(|ctx| {
        // U+0304 COMBINING MACRON and U+20D7, the vector arrow, have a zero
        // advance and a negative attachment in this font: they are drawn to
        // the left of their own origin. That was read as "bad metrics" and the
        // spacing forms substituted -- for a vector, the full-width arrow of
        // `a -> b`, twice as wide as the letter under it. Aligning attachment
        // points places them exactly; the advance never came into it.
        let em = ctx.em(Style::DISPLAY);
        for mark in ['\u{0304}', '\u{20D7}'] {
            let base = ctx.layout(&MathNode::symbol('v'), Style::DISPLAY);
            let laid = ctx.layout(&MathNode::accent(MathNode::symbol('v'), mark), Style::DISPLAY);
            let parts = pieces(&laid);
            assert_eq!(parts.len(), 2, "base and accent");
            assert_eq!(parts[1].2.width, 0.0, "U+{:04X} is the mark itself", mark as u32);
            assert!(
                (laid.width - base.width).abs() < 1e-9,
                "and the letter is no wider for it: {} against {}",
                laid.width,
                base.width
            );
            // Its origin is right of the letter's middle by about a quarter of
            // an em, which is where a mark drawn leftward has to start from.
            let origin = parts[1].0 - parts[0].0;
            assert!(
                origin > base.width / 2.0 && origin < base.width / 2.0 + 0.4 * em,
                "U+{:04X} starts at {origin}, over a letter {} wide",
                mark as u32,
                base.width
            );
        }
    });
}

#[test]
fn a_bar_over_several_letters_spans_them() {
    with_context(|ctx| {
        // A macron is a fixed dash, and over `a b` it was that dash alone,
        // above the gap between the letters. Found on the proof sheet in
        // `examples/07-maths.rs`, the first time one was drawn beside a bar
        // over a single letter.
        let base = ctx.layout(&MathNode::text("ab"), Style::DISPLAY);
        let over_one =
            ctx.layout(&MathNode::accent(MathNode::symbol('b'), '\u{0304}'), Style::DISPLAY);
        let over_two =
            ctx.layout(&MathNode::accent(MathNode::text("ab"), '\u{0304}'), Style::DISPLAY);
        // Everything after the two letters is the bar, in one piece or several.
        let parts = pieces(&over_two);
        let bar: Vec<_> = parts.iter().skip(2).collect();
        assert!(!bar.is_empty(), "there is a bar");
        let from = bar.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let to = bar.iter().map(|p| p.0 + p.2.width).fold(f64::NEG_INFINITY, f64::max);
        assert!(
            to - from >= 0.8 * base.width,
            "a bar {} wide over letters {} wide",
            to - from,
            base.width
        );
        assert!(from < base.width * 0.25 && to > base.width * 0.75, "and it is over them");
        // At the height a bar over the taller letter alone is, near enough.
        let em = ctx.em(Style::DISPLAY);
        assert!(
            (over_two.ascent - over_one.ascent).abs() < 0.1 * em,
            "{} against {} of an em",
            over_two.ascent / em,
            over_one.ascent / em
        );
    });
}

#[test]
fn a_matrix_lays_out_as_a_grid() {
    with_context(|ctx| {
        let node = MathNode::matrix([
            vec![MathNode::text("a"), MathNode::text("b")],
            vec![MathNode::text("c"), MathNode::text("d")],
        ]);
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);
        assert_eq!(parts.len(), 4, "four cells");

        // Rows share a baseline, so two distinct y values.
        let mut ys: Vec<i64> = parts.iter().map(|(_, y, _)| (y * 100.0) as i64).collect();
        ys.sort_unstable();
        ys.dedup();
        assert_eq!(ys.len(), 2, "two rows sharing a baseline each");

        // Columns are *bands*, not shared x values: a cell is centred in its
        // column, so cells of different widths start at different x. The
        // property is that the two bands do not overlap.
        let mut spans: Vec<(f64, f64)> = parts.iter().map(|(x, _, b)| (*x, x + b.width)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let split = spans[1].1;
        assert!(spans[2].0 >= split, "the columns overlap: {spans:?}");
        // Two cells on the left, two on the right.
        assert_eq!(spans.iter().filter(|(s, _)| *s < split).count(), 2);
    });
}

#[test]
fn a_matrix_column_is_as_wide_as_its_widest_cell() {
    with_context(|ctx| {
        let narrow = ctx.layout(
            &MathNode::matrix([vec![MathNode::text("a")], vec![MathNode::text("b")]]),
            Style::DISPLAY,
        );
        let wide = ctx.layout(
            &MathNode::matrix([vec![MathNode::text("a")], vec![MathNode::text("bbbb")]]),
            Style::DISPLAY,
        );
        assert!(wide.width > narrow.width, "one wide cell widens the column");
    });
}

#[test]
fn a_matrix_straddles_the_maths_axis() {
    with_context(|ctx| {
        // So a matrix beside an equals sign sits level with it, rather than
        // hanging below the baseline like a paragraph.
        let node = MathNode::matrix([
            vec![MathNode::text("a")],
            vec![MathNode::text("b")],
            vec![MathNode::text("c")],
        ]);
        let laid = ctx.layout(&node, Style::DISPLAY);
        assert!(laid.ascent > 0.0 && laid.descent > 0.0, "it must extend both ways");
        // Roughly balanced: the axis is low, so the ascent is the larger half.
        assert!(laid.ascent > laid.descent, "the axis sits below the middle");
        assert!(laid.ascent < laid.descent * 3.0, "but not wildly so");
    });
}

#[test]
fn a_ragged_matrix_still_renders() {
    with_context(|ctx| {
        // §34: a malformed presentation must produce something, not a panic.
        let node = MathNode::matrix([
            vec![MathNode::text("a"), MathNode::text("b"), MathNode::text("c")],
            vec![MathNode::text("d")],
            vec![],
        ]);
        let laid = ctx.layout(&node, Style::DISPLAY);
        assert!(laid.width > 0.0);
        assert_eq!(pieces(&laid).len(), 4, "every cell that exists is placed");

        // And an empty matrix is empty rather than a crash.
        let empty = ctx.layout(&MathNode::matrix([]), Style::DISPLAY);
        assert_eq!(empty.width, 0.0);
    });
}

#[test]
fn matrix_cells_are_set_smaller_than_the_surrounding_display() {
    with_context(|ctx| {
        // A matrix of fractions at full display size would be enormous.
        let cell = MathNode::fraction(MathNode::text("1"), MathNode::text("2"));
        let alone = ctx.layout(&cell, Style::DISPLAY);
        let inside = ctx.layout(&MathNode::matrix([vec![cell]]), Style::DISPLAY);
        assert!(
            inside.height() < alone.height(),
            "cells should shrink: {} vs {}",
            inside.height(),
            alone.height()
        );
    });
}

#[test]
fn a_large_operator_takes_limits_in_display_but_scripts_inline() {
    with_context(|ctx| {
        // A displayed sum puts its bounds above and below; the same formula
        // inline puts them beside. That is the difference between the two
        // styles a reader actually notices.
        let node = MathNode::scripts(
            MathNode::symbol('\u{2211}'),
            MathNode::symbol('i'),
            MathNode::symbol('n'),
        );
        let display = ctx.layout(&node, Style::DISPLAY);
        let inline = ctx.layout(&node, Style::TEXT);
        assert!(display.height() > inline.height(), "display stacks, so it is taller");
        assert!(display.width < inline.width, "inline sits beside, so it is wider");
    });
}

#[test]
fn an_exponent_is_as_near_a_bracket_that_grew_as_one_that_did_not() {
    with_context(|ctx| {
        // Reported from a slide: `lr((a/b))^2` and `(m)^2` on one line, the
        // first exponent visibly further from its bracket. A grown parenthesis
        // has a wider side bearing and a top that has curved further back, and
        // a script placed at the advance inherits both.
        let stack = || {
            MathNode::fraction(
                MathNode::fraction(MathNode::symbol('a'), MathNode::symbol('b')),
                MathNode::fraction(MathNode::symbol('c'), MathNode::symbol('d')),
            )
        };
        // How far inside the advance of what it is on the exponent starts. The
        // exponent is the last glyph drawn.
        let inset_of = |open: char, inner: MathNode, close: char| {
            let bracketed = MathNode::delimited(open, inner, close);
            let advance = ctx.layout(&bracketed, Style::DISPLAY).width;
            let squared = MathNode::superscript(bracketed, MathNode::symbol('2'));
            let parts = pieces(&ctx.layout(&squared, Style::DISPLAY));
            advance - parts.last().expect("an exponent").0
        };
        let small = inset_of('(', MathNode::symbol('m'), ')');
        let tall = inset_of('(', stack(), ')');
        let square = inset_of('[', stack(), ']');
        assert!(small.abs() < 1e-9, "a plain bracket's exponent is where it always was");
        let em = ctx.em(Style::DISPLAY);
        assert!(
            tall > 0.15 * em,
            "a tall bracket's exponent moves in to meet it: {} of an em",
            tall / em
        );
        assert!(tall < 0.6 * em, "and not into it: {} of an em", tall / em);
        // A square bracket has a flat top, so it gives up only its bearing.
        assert!(square >= 0.0 && square < tall, "{} against {}", square / em, tall / em);
    });
}

#[test]
fn a_limit_under_a_word_is_as_near_as_one_under_a_sigma() {
    with_context(|ctx| {
        // Reported from a proof sheet: the `x -> 0` under `lim` hung six tenths
        // of an em below it, beside a sum whose `i = 1` sat at a sixth. The
        // font's lower-limit drop is from the base's bottom to the limit's
        // *baseline*, and had been spent as clear space above the limit's top
        // -- which a sigma, reaching well below the baseline, happened to hide.
        let em = ctx.em(Style::DISPLAY);
        let gap_under = |base: MathNode| {
            let bottom = ctx.layout(&base, Style::DISPLAY).descent;
            let node = MathNode::Limits {
                base: Box::new(base),
                under: Some(Box::new(MathNode::symbol('x'))),
                over: None,
            };
            let parts = pieces(&ctx.layout(&node, Style::DISPLAY));
            // The limit is the last glyph; its ink starts its ascent above
            // where its baseline was put.
            let limit = parts.last().expect("a limit");
            (limit.1 - limit.2.ascent) - bottom
        };
        let under_a_word = gap_under(MathNode::operator("lim"));
        let under_a_sigma = gap_under(MathNode::symbol('\u{2211}'));
        assert!(
            (under_a_word - under_a_sigma).abs() < 0.02 * em,
            "{} of an em under `lim`, {} under a sigma",
            under_a_word / em,
            under_a_sigma / em
        );
        assert!(under_a_word > 0.1 * em && under_a_word < 0.3 * em, "{}", under_a_word / em);
    });
}

#[test]
fn a_root_sign_taller_than_it_need_be_shares_the_difference() {
    with_context(|ctx| {
        // The smallest radical this font draws is an em tall and an `x` needs
        // six tenths of one. All of the difference used to go between the
        // letter and the bar; half of it now goes below the letter, as the
        // sign's foot, which is TeX's rule and what every printed root does.
        let em = ctx.em(Style::DISPLAY);
        let x = ctx.layout(&MathNode::symbol('x'), Style::DISPLAY);
        let root = ctx.layout(&MathNode::sqrt(MathNode::symbol('x')), Style::DISPLAY);
        // The rule's box is centred on its line; above the letter by:
        let parts = pieces(&root);
        let bar = parts.iter().find(|p| p.2.height() < 0.1 * em && p.2.width > 0.0);
        let bar = bar.expect("a bar");
        let clear = -(bar.1 + bar.2.descent) - x.ascent;
        assert!(clear > 0.1 * em && clear < 0.4 * em, "the bar is {} of an em clear", clear / em);
        assert!(root.descent > 0.1 * em, "and the sign's foot is below the baseline");

        // Shared evenly: what is above the letter beyond the font's own gap is
        // what is below it. (`x` stands on the baseline, so the root's depth
        // is the foot and nothing else.)
        let above = clear - root.descent;
        assert!(
            above > 0.1 * em && above < 0.2 * em,
            "the gap with the excess taken off is the font's: {} of an em",
            above / em
        );
    });
}

#[test]
fn an_integral_keeps_its_limits_beside_even_in_display() {
    with_context(|ctx| {
        // The standing exception. An integral sign is tall and slanted, and
        // stacked limits read badly on it; TeX defaults the same way.
        let node = MathNode::scripts(
            MathNode::symbol('\u{222B}'),
            MathNode::symbol('0'),
            MathNode::symbol('\u{221E}'),
        );
        let laid = ctx.layout(&node, Style::DISPLAY);
        let parts = pieces(&laid);
        let base = &parts[0].2;
        // Beside means the scripts start after the sign, not centred on it --
        // the upper past its top, the lower past its foot -- and add nothing to
        // its height, which stacked limits would.
        assert!(parts[1].0 >= base.width, "the superscript should sit after the sign");
        assert!(parts[2].0 >= base.width - base.italic, "and the subscript after its foot");
        assert!(parts[2].0 > base.width / 2.0, "which is not the middle of it");
    });
}

#[test]
fn layout_is_deterministic() {
    with_context(|ctx| {
        // §34. A formula that shifted between frames would shimmer under a
        // camera move.
        let node = MathNode::fraction(
            MathNode::scripts(MathNode::symbol('x'), MathNode::symbol('i'), MathNode::symbol('2')),
            MathNode::text("y+1"),
        );
        assert_eq!(ctx.layout(&node, Style::DISPLAY), ctx.layout(&node, Style::DISPLAY));
    });
}

#[test]
fn an_uncovered_character_takes_no_space() {
    with_context(|ctx| {
        // U+2081 is in no maths font; the text layer reports it by name. Here
        // it must occupy nothing rather than a guessed width, so the gap in the
        // output is honest about what happened.
        let missing = ctx.layout(&MathNode::symbol('\u{2081}'), Style::DISPLAY);
        assert_eq!(missing.width, 0.0);
        assert_eq!(missing.ascent, 0.0);
    });
}

/// A tower of fractions, `depth` deep, built without recursing to build it.
fn nested_fractions(depth: usize) -> MathNode {
    let mut node = MathNode::symbol('x');
    for _ in 0..depth {
        node = MathNode::fraction(node, MathNode::symbol('1'));
    }
    node
}

#[test]
fn a_deeply_nested_formula_is_laid_out_to_its_full_depth() {
    with_context(|ctx| {
        // Well inside the cap, which is where a real equation lives: the
        // deepest thing the examples here write is about six.
        let laid = ctx.layout(&nested_fractions(60), Style::DISPLAY);
        let mut count = 0;
        visit(&laid, |_, _, _| count += 1);
        assert!(count > 60, "every leaf should be visited, got {count}");
        assert!(!ctx.too_deep(), "sixty is not deep");
    });
}

#[test]
fn a_formula_past_the_cap_is_refused_rather_than_set() {
    with_context(|ctx| {
        // §34: never crash mid-presentation, and say what went. `MathNode`'s
        // constructors are public, so a deck can build a tree in a loop that
        // no author could have written; past the cap the subtree becomes an
        // empty box and the context says so. This used to recurse as far as it
        // was asked, which on a thread with a small stack is an abort -- no
        // diagnostic, no slide, nothing to report.
        let laid = ctx.layout(&nested_fractions(2000), Style::DISPLAY);
        assert!(ctx.too_deep(), "the cap should have been reported");
        assert!(laid.width.is_finite() && laid.ascent.is_finite(), "{laid:?}");

        let mut count = 0;
        visit(&laid, |_, _, _| count += 1);
        assert!(count > 0, "everything above the cap should still be set");
        assert!(count < 2000, "the tail should have been refused, got {count}");
    });
}

#[test]
fn laying_out_a_pathological_tree_fits_in_a_small_stack() {
    // The cap's whole purpose, stated as the property it buys. A megabyte is
    // a quarter of what a test thread usually gets and far less than a frame
    // loop's; without the cap this overflows and takes the process with it.
    let worker = std::thread::Builder::new()
        .name("deep-maths".into())
        .stack_size(1 << 20)
        .spawn(|| {
            let node = nested_fractions(20_000);
            with_context(|ctx| {
                let laid = ctx.layout(&node, Style::DISPLAY);
                assert!(ctx.too_deep());
                assert!(laid.width.is_finite());
            });
            // Deliberately leaked. `MathNode`'s derived `Drop` is recursive and
            // the cap does not change that -- dropping twenty thousand nodes
            // here would overflow this thread's stack after the thing being
            // tested had already passed. `docs/architecture/math.md` records
            // that this is the part still open.
            std::mem::forget(node);
        })
        .expect("spawn");
    worker.join().expect("layout overflowed a small stack");
}

#[test]
fn a_phantom_takes_its_contents_room_and_draws_nothing() {
    with_context(|ctx| {
        let (tall, _) = stage_math::parse("G^T");
        let tall = ctx.layout(&tall, Style::DISPLAY);
        for (source, wide) in [("phantom(G^T)", true), ("vphantom(G^T)", false)] {
            let (node, problems) = stage_math::parse(source);
            assert!(problems.is_empty(), "{source}: {problems:?}");
            let laid = ctx.layout(&node, Style::DISPLAY);
            assert!(
                pieces(&laid).iter().all(|(_, _, b)| b.content == Content::Empty),
                "{source} drew something"
            );
            assert_eq!((laid.ascent, laid.descent), (tall.ascent, tall.descent), "{source}");
            assert_eq!(laid.width, if wide { tall.width } else { 0.0 }, "{source}");
        }
    });
}

#[test]
fn a_vphantom_lines_up_the_rows_of_a_vector_with_a_matrix_beside_it() {
    // The case it is for: m over a beside a matrix of transposes. A row is as
    // tall as its ink, so the vector's rows sit lower and closer than the
    // matrix's -- unless each carries the matrix row's height.
    with_context(|ctx| {
        let baselines = |source: &str| {
            let (node, problems) = stage_math::parse(source);
            assert!(problems.is_empty(), "{source}: {problems:?}");
            let laid = ctx.layout(&node, Style::DISPLAY);
            let ys: Vec<f64> = pieces(&laid)
                .iter()
                .filter(|(_, _, b)| matches!(b.content, Content::Glyph { .. }))
                .map(|(_, y, _)| *y)
                .collect();
            (laid.ascent + laid.descent, ys)
        };
        let (matrix_height, matrix) =
            baselines("mat(G^T G, G^T bold(r); bold(r)^T G, bold(r)^T bold(r))");
        let on_a_row = |ys: &[f64]| ys.iter().all(|y| matrix.iter().any(|m| (m - y).abs() < 1e-9));

        let (bare_height, bare) = baselines("mat(bold(m); a)");
        assert!(!on_a_row(&bare), "the bare vector already lines up, so this tests nothing");
        assert!(bare_height < matrix_height);

        let (height, padded) = baselines("mat(bold(m) vphantom(G^T G); a vphantom(bold(r)^T G))");
        assert_eq!(padded.len(), 2, "the phantoms drew: {padded:?}");
        assert!(
            on_a_row(&padded),
            "m and a are off the matrix's rows: {padded:?} against {matrix:?}"
        );
        assert!((height - matrix_height).abs() < 1e-9, "{height} against {matrix_height}");
    });
}

#[test]
fn quoted_prose_is_set_in_the_text_font_as_one_word() {
    // Given a text font, a quotation's characters are that font's glyphs, side
    // by side at their advances, and the whole is one ordinary atom: the hyphen
    // in "well-posed" is not spaced as a minus sign. The maths font stands in
    // for the text font here -- what is tested is where the glyphs come from
    // and how they are spaced, not what they look like.
    let path = stage_testkit::required("assets/fonts/NewCMMath-Regular.otf");
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    let font = Font::parse(&data).expect("math font");
    let math = MathTable::parse(font.directory()).expect("MATH table");
    let words = "well-posed";
    let ctx = Context::new(&font, &math, 20.0).with_text_font(&font);
    let laid = ctx.layout(&MathNode::Text(words.into()), Style::DISPLAY);
    let prose: Vec<_> = pieces(&laid)
        .into_iter()
        .filter(|(_, _, b)| matches!(b.content, Content::Prose { .. }))
        .collect();
    assert_eq!(prose.len(), words.chars().count(), "one glyph a character");
    let advances: f64 = prose.iter().map(|(_, _, b)| b.width).sum();
    assert!(
        (laid.width - advances).abs() < 1e-9,
        "nothing between the letters but their advances: {} against {advances}",
        laid.width
    );
    assert_eq!(laid.class, Class::Ord, "one ordinary atom");

    // Without a text font, as quotations always were: the maths font's glyphs.
    let plain =
        Context::new(&font, &math, 20.0).layout(&MathNode::Text("ppm".into()), Style::DISPLAY);
    let plain = pieces(&plain);
    assert!(plain.iter().all(|(_, _, b)| !matches!(b.content, Content::Prose { .. })));
    assert!(plain.iter().any(|(_, _, b)| matches!(b.content, Content::Glyph { .. })));
}

/// How far below its base's baseline a subscript sits, or above it for a
/// superscript, in an equation that is one scripted letter.
fn script_at(ctx: &Context<'_>, source: &str) -> f64 {
    let (node, problems) = stage_math::parse(source);
    assert!(problems.is_empty(), "{source}: {problems:?}");
    pieces(&ctx.layout(&node, Style::DISPLAY)).last().expect("a script").1
}

#[test]
fn scripts_on_letters_are_level_whatever_the_letter() {
    // `p` descends and `b` ascends, and the scripts followed them: the index
    // of `p_i` was lower than that of `x_i` in the same line.
    with_context(|ctx| {
        let level = |sources: &[&str]| {
            let first = script_at(ctx, sources[0]);
            for source in sources {
                assert!((script_at(ctx, source) - first).abs() < 1e-9, "{source}");
            }
        };
        level(&["x_i", "p_i", "y_i", "beta_i", "bold(p)_i", "hat(p)_i"]);
        level(&["a^2", "b^2", "f^2", "10^2", "hat(f)^2"]);
        // Something built still has to be cleared.
        assert!(script_at(ctx, "(a/b)_i") > script_at(ctx, "x_i") + 1.0);
    });
}

#[test]
fn a_number_is_an_ordinary_atom_and_a_unit_stands_off_it() {
    with_context(|ctx| {
        let width = |source: &str| ctx.layout(&stage_math::parse(source).0, Style::DISPLAY).width;
        let gap = |a: &str, b: &str| width(&format!("{a} {b}")) - width(a) - width(b);
        assert!(gap("12", "x").abs() < 1e-9 && gap("2", "x").abs() < 1e-9);
        assert!(gap("100", "%").abs() < 1e-9);
        assert!(gap("100", "\"nT\"") > 1.0 && gap("2", "\"nT\"") > 1.0);
    });
}

#[test]
fn a_function_with_a_hat_is_applied_as_one_without_is() {
    with_context(|ctx| {
        let width = |source: &str| ctx.layout(&stage_math::parse(source).0, Style::DISPLAY).width;
        assert!(width("hat(f)(k)") < width("hat(f) (k)") - 1.0, "no space before the bracket");
    });
    // And all of it is over the bar.
    let (node, _) = stage_math::parse("hat(f)(k)/2");
    let MathNode::Row(nodes) = &node else { return };
    assert_eq!(nodes.len(), 1, "one fraction: {node:?}");
}

#[test]
fn a_brace_too_wide_to_be_one_glyph_is_an_assembly() {
    // Drawn as one shape by the lowering; as a row, every joint was a bead.
    fn assembled(box_: &MathBox) -> bool {
        match &box_.content {
            Content::Assembly(parts) => parts.len() > 2,
            Content::Row(children) => children.iter().any(|child| assembled(&child.box_)),
            _ => false,
        }
    }
    with_context(|ctx| {
        let set = |source: &str| ctx.layout(&stage_math::parse(source).0, Style::DISPLAY);
        assert!(assembled(&set("underbrace(a + b + c + d + e + f + g + h + i + j, n)")));
    });
}
