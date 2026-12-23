//! 07 — Mathematics: inline, display, and the notation.
//!
//! An equation is a string in the compact notation a scientist already writes,
//! and what comes out is a *tree of scene objects* — a fraction with a
//! numerator and a denominator — not a picture of one. So it can be tagged,
//! zoomed into, and exported as selectable text.
//!
//!     stage run examples/07-maths.rs
//!
//! **The one people ask about.** `math(..)` sets an equation *inline*, where a
//! sum's bounds go beside the sigma; `display_math(..)` sets it on its own
//! line, where they go above and below. That is TeX's rule and the right one —
//! a stacked pair inside a paragraph would push its lines apart — but it does
//! mean the call is the choice. An integral is the standing exception and
//! keeps its limits beside even in display.
//!
//! The whole notation is the table at the top of `crates/math/src/parse.rs`,
//! and the symbol vocabulary has 5,653 names in it.
//!
//! **The last two slides are proof sheets**, and are here to be looked at
//! rather than read. Each row sets one construction several ways, side by side
//! — a hat on a short letter and on a tall one, an exponent on a plain bracket
//! and on one that grew — because that is how a misplaced accent or an uneven
//! gap shows: not in an equation on its own, where it only looks slightly odd,
//! but beside its neighbour, where it looks different. Four faults were found
//! by reading the slide before them, and three more by the sheets themselves
//! the first time they were drawn. Add to them.

use stage::prelude::*;

const ACCENT: Color = hex("#F6906D");
const DIM: Color = hex("#93A0B6");

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Mathematics")
        .font("Arial")
        .text_size(pt(36.0))
        .slide(inline_or_display())
        .slide(gallery())
        .slide(proofs_of_marks())
        .slide(proofs_of_stacks())
        .run()
}

/// The same notation, set two ways.
fn inline_or_display() -> Content {
    content![
        place(Top + Left)
            .at(inches(1.0), inches(0.7))
            .body(text("Inline, or on its own line").size(pt(60.0))),
        place(Top + Left)
            .at(inches(1.0), inches(2.1))
            .body(text("math(..)").font("Courier New").size(pt(28.0)).fill(ACCENT)),
        place(Top + Left)
            .at(inches(1.0), inches(2.7))
            .body(text("with ") + math("sum_(i=1)^n x_i") + text(" in a sentence")),
        place(Top + Left)
            .at(inches(9.0), inches(2.1))
            .body(text("display_math(..)").font("Courier New").size(pt(28.0)).fill(ACCENT)),
        place(Top + Left).at(inches(9.0), inches(2.6)).body(display_math("sum_(i=1)^n x_i")),
        place(Top + Left).at(inches(1.0), inches(5.6)).body(
            boxed().width(inches(14.0)).body(
                styled().size(pt(28.0)).fill(DIM).leading(em(0.45)).body(
                    text("A large operator sets its scripts as ")
                        + text("limits").fill(ACCENT)
                        + text(" — above and below — in display style, and beside itself inline. An integral is the exception: ")
                        + math("integral_0^1")
                        + text(" keeps its limits beside even in display, because a stacked pair reads badly on a tall slanted sign."),
                ),
            ),
        ),
    ]
}

/// Enough constructions to show what the notation reaches.
fn gallery() -> Content {
    // An equation is a string, and a string is a value: named here, set below.
    let objective = "Phi(m) = 1/2 sum_(i=1)^N ((d_i - g_i)/sigma_i)^2 + beta/2 (m - m_0)^2";
    let transform = "hat(f)(k) = integral_(-oo)^oo f(x) e^(-2 pi i k x) upright(d) x";
    let algebra = "bold(A) = lr([mat(a_11, a_12; a_21, a_22)]), quad bb(E)[X] in cal(H)";
    let assorted = "underbrace(x_1 + x_2 + dots.c + x_n, \"n terms\") approx bar(x) times n";

    content![
        place(Top + Left).at(inches(1.0), inches(0.7)).body(text("At length").size(pt(60.0))),
        place(Top + Left).at(inches(1.0), inches(2.0)).body(
            styled().size(pt(30.0)).leading(em(0.6)).spacing(em(0.4)).body(
                display_math(objective)
                    + parbreak()
                    + display_math(transform)
                    + parbreak()
                    + display_math(algebra)
                    + parbreak()
                    + display_math(assorted),
            ),
        ),
    ]
}

/// One construction per row, set several ways, so that they can be compared.
///
/// Read across a row and ask whether the same thing is the same everywhere:
/// every accent as clear of its letter, every exponent as near its bracket,
/// every limit as far from its sign.
fn proof_sheet(title: &str, rows: &[(&str, &str)]) -> Content {
    let mut sheet = content![
        place(Top + Left).at(inches(1.0), inches(0.7)).body(text(title).size(pt(60.0))),
    ];
    for (index, (label, source)) in rows.iter().enumerate() {
        // A row every inch and six tenths: room for a stacked limit below one
        // and a tall bracket above the next.
        let y = 2.3 + 1.6 * index as f64;
        sheet = sheet
            + place(Top + Left)
                .at(inches(1.0), inches(y + 0.1))
                .body(text(*label).font("Courier New").size(pt(24.0)).fill(ACCENT))
            + place(Top + Left).at(inches(3.6), inches(y)).body(display_math(*source)).size(pt(30.0));
    }
    sheet
}

/// Marks over letters, scripts beside them, and both on things that grew.
fn proofs_of_marks() -> Content {
    proof_sheet(
        "A proof sheet",
        &[
            (
                "accents",
                "hat(x) quad hat(f) quad bar(x) quad bar(h) quad tilde(a) quad dot(q) quad vec(v) \
                 quad hat(x + y) quad bar(a b) quad vec(A B)",
            ),
            (
                "scripts",
                "x_i^2 quad f^2 quad f_i quad P_n^m quad e^(x^2) quad x_(i_j) quad hat(f)^2 quad bar(x)_k",
            ),
            (
                "brackets",
                "(a)^2 quad lr((a/b))^2 quad lr(((a/b)/(c/d)))^2 quad lr([a/b])^2 quad lr({a/b})_k",
            ),
            (
                "integrals",
                "integral_a^b f quad integral_(-oo)^oo g quad integral_Omega h quad \
                 integral.double_S quad integral.cont_C",
            ),
        ],
    )
}

/// What stacks: limits, fractions, roots.
fn proofs_of_stacks() -> Content {
    proof_sheet(
        "And another",
        &[
            (
                "operators",
                "sum_(i=1)^n a_i quad product_(k=1)^N b_k quad lim_(x arrow.r 0) f(x) quad max_i c_i",
            ),
            // Parentheses that only say what is over what are not drawn; write
            // two pairs, or give them an exponent to carry, and they are.
            (
                "fractions",
                "a/b quad (a + b)/(c + d) quad ((a + b))/((c + d)) quad (a + b)^2/(c + d) quad                  1/(1 + 1/x) quad x^(a/b)",
            ),
            ("radicals", "sqrt(x) quad sqrt(a/b) quad root(3, x + y) quad sqrt(1 + sqrt(1 + x))"),
            (
                "alphabets",
                "bb(R)^n quad cal(H)_0 quad bold(v) dot bold(w) quad upright(d) x quad frak(g) quad \
                 \"misfit\" = 2.31 thin \"ppm\"",
            ),
        ],
    )
}
