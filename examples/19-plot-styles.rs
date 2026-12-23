//! 19 — Plot styles: what a plot can be told.
//!
//! `09-plots.rs` is a plot and how to look into one. This is the rest of the
//! vocabulary, a slide at a time: how a series is drawn, how uncertainty is
//! shown, and how an axis is scaled and marked.
//!
//!     stage run examples/19-plot-styles.rs
//!
//! Everything here is still geometry — a dash is a short path, a band is a
//! filled one, a tick that reads π/2 is an equation — so every plot on these
//! slides zooms under the wheel the way the first one does. **Try it on the
//! spectrum:** a logarithmic axis zooms by *ratio*, so a notch takes the same
//! bite out of every decade, and past the last whole decade the ticks go back
//! to round values rather than running out.
//!
//! **Try:** change `.legend_outside()` to `.legend_at(Bottom + Left)`, or
//! `Marker::Ring` to `Marker::Cross`. The key follows: each entry is drawn by
//! the series it names.
//!
//! What is deliberately not here is anything that is arithmetic on the data.
//! The fit on the second slide is three lines of Rust in this file, and the
//! engine draws what it is handed.

use std::f64::consts::PI;

use stage::prelude::*;

const COOL: Color = hex("#90C5FB");
const ACCENT: Color = hex("#F6906D");
const LEAF: Color = hex("#9AD6A0");
const GOLD: Color = hex("#E8C76A");
const DIM: Color = hex("#93A0B6");

fn title(words: &str) -> Content {
    place(Top + Left).at(inches(0.8), inches(0.6)).body(text(words).size(pt(54.0)))
}

fn aside(words: &str) -> Content {
    place(Top + Left).at(inches(11.2), inches(2.2)).body(
        boxed()
            .width(inches(4.0))
            .body(styled().fill(DIM).leading(em(0.45)).body(text(words))),
    )
}

/// `count` points of `f` from `lo` to `hi`.
fn sampled(lo: f64, hi: f64, count: u32, f: impl Fn(f64) -> f64) -> Vec<[f64; 2]> {
    (0..=count)
        .map(|n| lo + (hi - lo) * f64::from(n) / f64::from(count))
        .map(|x| [x, f(x)])
        .collect()
}

/// Lines told apart by how they are broken and what marks their points, which
/// is what survives a projector that has lost a colour and a handout printed
/// in grey.
fn lines() -> Content {
    let wave = |damping: f64| move |t: f64| (-damping * t).exp() * (2.0 * PI * t / 2.5).cos();
    let fine = |damping: f64| sampled(0.0, 10.0, 200, wave(damping));
    let coarse = |damping: f64| sampled(0.0, 10.0, 20, wave(damping));
    content![
        title("How a series is drawn"),
        place(Top + Left).at(inches(0.8), inches(1.9)).body(
            plot()
                .size(inches(10.0), inches(5.6))
                .text_size(em(0.5))
                .title(text("Damped oscillation, ") + math("e^(-gamma t) cos omega t"))
                .x_label(text("time, ") + math("t") + text(" (s)"))
                .y_label("displacement")
                .y_range(-1.0, 1.0)
                .grid()
                .ink(DIM)
                // Beside the data rather than over it: these curves reach
                // every corner.
                .legend_outside()
                .series(curve(math("gamma = 0.1"), &fine(0.1)).colour(COOL).width(pt(2.5)))
                .series(curve(math("gamma = 0.3"), &fine(0.3)).colour(ACCENT).width(pt(2.5)).dashed())
                .series(curve(math("gamma = 0.6"), &fine(0.6)).colour(LEAF).width(pt(2.5)).dotted())
                .series(
                    scatter("sampled", &coarse(0.1))
                        .colour(GOLD)
                        .marker(Marker::Ring)
                        .marker_size(pt(10.0)),
                )
                .guide(yline(0.0).colour(DIM)),
        ),
        aside("Solid, dashed and dotted; a ring where a reading was taken. The key shows each as it is drawn, and sits beside the data."),
    ]
}

/// Readings with their uncertainty, a line through them with its own, and the
/// level and interval a reader should be looking at.
fn uncertainty() -> Content {
    let readings: Vec<[f64; 2]> = [1.1, 1.9, 3.2, 3.8, 5.3, 5.8, 7.1, 8.3]
        .iter()
        .zip(1..)
        .map(|(y, x): (&f64, i32)| [f64::from(x), *y])
        .collect();
    let errors = [0.5, 0.4, 0.6, 0.4, 0.7, 0.5, 0.6, 0.8];

    // A least-squares line, here rather than in the engine: how a fit is made
    // is the author's decision, and it is three lines.
    let n = readings.len() as f64;
    let (sx, sy) = readings.iter().fold((0.0, 0.0), |(a, b), [x, y]| (a + x, b + y));
    let (sxx, sxy) = readings.iter().fold((0.0, 0.0), |(a, b), [x, y]| (a + x * x, b + x * y));
    let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
    let intercept = (sy - slope * sx) / n;
    let fit = sampled(0.0, 9.0, 60, |x| intercept + slope * x);
    // Wider away from the middle of the data, as a fit's uncertainty is.
    let spread: Vec<f64> = fit.iter().map(|[x, _]| 0.25 + 0.06 * (x - sx / n).powi(2)).collect();

    content![
        title("How uncertain it is"),
        place(Top + Left).at(inches(0.8), inches(1.9)).body(
            plot()
                .size(inches(10.0), inches(5.6))
                .text_size(em(0.5))
                .x_label("station")
                .y_label(text("thickness (m)"))
                .x_range(0.0, 9.0)
                .y_range(0.0, 10.0)
                .x_tick_every(1.0)
                .minor_ticks(1)
                .y_grid()
                .ink(DIM)
                .legend_at(Top + Left)
                // A span behind everything, then a level across it.
                .guide(xspan(3.0, 6.0).colour(with_alpha(GOLD, 0.12)))
                .guide(yline(6.0).dashed().colour(GOLD).label("design depth"))
                .series(
                    curve(math("a + b x"), &fit)
                        .colour(COOL)
                        .width(pt(2.5))
                        .band(&spread),
                )
                .series(
                    scatter("measured", &readings)
                        .colour(ACCENT)
                        .marker(Marker::Diamond)
                        .marker_size(pt(9.0))
                        .error(&errors),
                )
                .note([3.15, 0.55], text("fitted over stations 3 to 6").fill(GOLD)),
        ),
        aside("A whisker at each reading, a band about the fit, a shaded interval and a level with its own label. The fit is arithmetic the deck did."),
    ]
}

/// Two axes that are not even: a spectrum on logarithmic ones, and a sine
/// whose meaningful places are multiples of pi.
fn scales() -> Content {
    // A power law that rolls off above a corner frequency.
    let spectrum: Vec<[f64; 2]> = (0..=120)
        .map(|n| 10f64.powf(-1.0 + f64::from(n) / 30.0))
        .map(|f| [f, 1.0 / (f * (1.0 + (f / 80.0).powi(2)))])
        .collect();
    let sine = sampled(0.0, 2.0 * PI, 120, f64::sin);
    content![
        title("How an axis is marked"),
        place(Top + Left).at(inches(0.8), inches(1.9)).body(
            plot()
                .name("spectrum")
                .size(inches(7.2), inches(5.6))
                .text_size(em(0.5))
                .title("A spectrum")
                .x_label("frequency (Hz)")
                .y_label(text("power, ") + math("P(f)"))
                .x_log()
                .y_log()
                .grid()
                .minor_grid()
                .framed()
                .ticks_inward()
                .ink(DIM)
                .series(line(&spectrum).colour(COOL).width(pt(2.5)))
                .guide(xline(80.0).dotted().colour(ACCENT).label(math("f_c"))),
        ),
        place(Top + Left).at(inches(8.6), inches(1.9)).body(
            plot()
                .size(inches(6.6), inches(5.6))
                .text_size(em(0.5))
                .title("Ticks where they mean something")
                .x_ticks_at([
                    (0.0, math("0")),
                    (PI / 2.0, math("pi/2")),
                    (PI, math("pi")),
                    (3.0 * PI / 2.0, math("(3 pi)/2")),
                    (2.0 * PI, math("2 pi")),
                ])
                .y_tick_every(0.5)
                .y_range(-1.25, 1.25)
                .x_grid()
                .ink(DIM)
                .series(line(&sine).colour(LEAF).width(pt(2.5)).fill_to(0.0))
                .guide(yline(0.0).colour(DIM)),
        ),
    ]
}

fn main() -> ExitCode {
    Deck::new()
        .fill(Color::BLACK)
        .text_fill(Color::WHITE)
        .title("Plot styles")
        .font("Arial")
        .text_size(pt(28.0))
        .slide(lines())
        .slide(uncertainty())
        .slide(scales())
        .run()
}
