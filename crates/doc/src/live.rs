//! Content an external program can change while it is on screen.
//!
//! §23 and §24. A deck marks a region as live and gives it a name; a program
//! elsewhere sends new values for that name and the runtime replaces what is
//! drawn there, without recompiling the deck and without re-flowing the slide
//! around it.
//!
//! # Declared, not discovered
//!
//! A live object is written down in the deck rather than inferred from what a
//! program happens to send. That buys two things §23 asks for: the runtime can
//! tell a client, on connection, exactly which names it may use — so a typo is
//! a diagnostic rather than a value that vanishes — and layout knows in advance
//! which subtrees have to be rebuildable, which is what makes an update cheap.
//!
//! Design: `docs/design/adr-0010-ipc.md`

use crate::{Content, Item};

/// A region an external program owns.
#[derive(Clone, PartialEq, Debug)]
pub struct Live {
    /// What a program calls it. The same identity the camera and states use
    /// (§17).
    pub name: String,
    /// What is shown until the first update arrives.
    ///
    /// Also what fixes the style: an update replaces the *value*, not the
    /// typeface, size or colour, so a deck sets those once here and a client
    /// need not know they exist.
    pub placeholder: Content,
    /// How a number is written.
    pub format: Format,
}

/// How a bare number becomes something to read.
///
/// A client that wants full control sends text instead; this is for the common
/// case where a solver has a `float` and the deck knows it is a concentration
/// in parts per million to two places.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Format {
    /// Digits after the point, or `None` for the shortest form that round-trips.
    pub decimals: Option<usize>,
    /// Written before the number.
    pub prefix: String,
    /// Written after it.
    pub suffix: String,
}

impl Format {
    /// Renders a number.
    pub fn apply(&self, value: f64) -> String {
        let body = match self.decimals {
            // More digits than `f64` has is as many as it can say; past what
            // the formatter takes, it stops the deck.
            Some(places) => format!("{value:.0$}", places.min(300)),
            // Rust's default float formatting is the shortest string that reads
            // back as the same number, which is the right default for a value
            // whose magnitude nobody has told us about.
            None => format!("{value}"),
        };
        format!("{}{body}{}", self.prefix, self.suffix)
    }
}

/// Puts new text into the first text run of a template.
///
/// The placeholder is a *template*, not just something to look at until the
/// first value arrives: it carries the typeface, size and colour the deck chose,
/// and an update replaces the value inside it rather than replacing it.
///
/// Building a bare run instead loses all of that — `live("x", text("—").bold())`
/// stopped being bold the moment a solver said anything, which is the kind of
/// bug that only shows up in front of an audience.
///
/// Returns whether anything was found to replace.
pub fn put_text(content: &mut Content, value: &str) -> bool {
    for item in &mut content.items {
        let found = match item {
            Item::Text { text, .. } => {
                *text = value.to_string();
                true
            }
            Item::Styled { body, .. }
            | Item::Placed { body, .. }
            | Item::Box { body, .. }
            | Item::Link { body, .. }
            | Item::Rotate { body, .. }
            | Item::Faded { body, .. }
            | Item::Tagged { body, .. } => put_text(body, value),
            Item::Group(inner) => put_text(inner, value),
            _ => false,
        };
        if found {
            return true;
        }
    }
    false
}

/// Puts new points into the first series of the first plot in a template -- or
/// into the one the deck marked as the live one (`Series::live`), wherever it
/// comes, so that it can be drawn over the rest.
///
/// The same idea: the deck fixed the axes, the colour and the legend, and an
/// update changes only the numbers.
pub fn put_series(content: &mut Content, points: &[[f64; 2]]) -> bool {
    for item in &mut content.items {
        let found = match item {
            Item::Plot(plot) => {
                let k = plot.series.iter().position(|s| s.live).unwrap_or(0);
                match plot.series.get_mut(k) {
                    Some(series) => {
                        series.points = points.to_vec();
                        true
                    }
                    None => {
                        plot.series.push(crate::Series {
                            points: points.to_vec(),
                            ..crate::Series::default()
                        });
                        true
                    }
                }
            }
            Item::Styled { body, .. }
            | Item::Placed { body, .. }
            | Item::Box { body, .. }
            | Item::Link { body, .. }
            | Item::Rotate { body, .. }
            | Item::Faded { body, .. }
            | Item::Tagged { body, .. } => put_series(body, points),
            Item::Group(inner) => put_series(inner, points),
            _ => false,
        };
        if found {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_can_be_written_the_way_the_deck_wants_it_read() {
        let format = Format { decimals: Some(2), prefix: String::new(), suffix: " ppm".into() };
        assert_eq!(format.apply(2.3149), "2.31 ppm");
    }

    #[test]
    fn without_a_format_a_number_reads_back_as_itself() {
        // The shortest string that round-trips, which is the right default for
        // a value whose magnitude nobody has told us about.
        assert_eq!(Format::default().apply(0.1), "0.1");
        assert_eq!(Format::default().apply(1e21), "1000000000000000000000");
    }

    #[test]
    fn new_text_goes_into_the_template_rather_than_replacing_it() {
        // The placeholder carries the typeface, size and colour the deck chose.
        // Building a bare run instead loses all of it, and `live("x",
        // text("—").bold())` stops being bold the moment a solver speaks.
        let mut template = Content::single(Item::Styled {
            style: crate::TextStyle { bold: true, ..crate::TextStyle::default() },
            body: Content::single(Item::Text {
                text: "—".into(),
                style: crate::TextStyle::default(),
            }),
        });
        assert!(put_text(&mut template, "2.31 ppm"));

        let Item::Styled { style, body } = &template.items[0] else { panic!("a scope") };
        assert!(style.bold, "the style survived");
        let Item::Text { text, .. } = &body.items[0] else { panic!("a run") };
        assert_eq!(text, "2.31 ppm");
    }

    #[test]
    fn only_the_first_run_is_replaced() {
        // A placeholder like `text("misfit: ") + text("—")` puts the label and
        // the value in one region, and replacing both would eat the label.
        let mut template = Content {
            items: vec![
                Item::Text { text: "misfit: ".into(), style: crate::TextStyle::default() },
                Item::Text { text: "—".into(), style: crate::TextStyle::default() },
            ],
        };
        assert!(put_text(&mut template, "2.31"));
        let Item::Text { text, .. } = &template.items[0] else { panic!("a run") };
        assert_eq!(text, "2.31", "the first run is the value");
        let Item::Text { text, .. } = &template.items[1] else { panic!("a run") };
        assert_eq!(text, "—", "and the second is left alone");
    }

    #[test]
    fn a_template_with_nowhere_to_put_the_value_says_so() {
        let mut template = Content::single(Item::Space);
        assert!(!put_text(&mut template, "anything"));
    }

    #[test]
    fn new_points_go_into_the_plot_the_deck_set_up() {
        // The axes, the colour and the legend are the deck's; only the numbers
        // are the solver's.
        let mut template = Content::single(Item::Plot(Box::new(crate::Plot {
            series: vec![crate::Series {
                name: Some(Content::from("misfit")),
                colour: Some(stage_core::Color::RED),
                ..crate::Series::default()
            }],
            ..crate::Plot::default()
        })));
        assert!(put_series(&mut template, &[[0.0, 1.0], [1.0, 0.5]]));

        let Item::Plot(plot) = &template.items[0] else { panic!("a plot") };
        assert_eq!(plot.series[0].points, [[0.0, 1.0], [1.0, 0.5]]);
        assert_eq!(plot.series[0].name, Some(Content::from("misfit")), "the name survived");
        assert_eq!(plot.series[0].colour, Some(stage_core::Color::RED), "and the colour");
    }

    #[test]
    fn new_points_go_into_the_series_marked_live_wherever_it_comes() {
        // Drawn last so that it lies over the others: the deck says which.
        let mut template = Content::single(Item::Plot(Box::new(crate::Plot {
            series: vec![
                crate::Series { points: vec![[5.0, 5.0]], ..crate::Series::default() },
                crate::Series { live: true, ..crate::Series::default() },
            ],
            ..crate::Plot::default()
        })));
        assert!(put_series(&mut template, &[[0.0, 1.0], [1.0, 0.5]]));
        let Item::Plot(plot) = &template.items[0] else { panic!("a plot") };
        assert_eq!(plot.series[0].points, [[5.0, 5.0]], "the deck's own series untouched");
        assert_eq!(plot.series[1].points, [[0.0, 1.0], [1.0, 0.5]]);
    }

    #[test]
    fn a_plot_with_no_series_yet_gets_one() {
        // `live("curve", plot().y_range(0.0, 1.0))` is how a deck says "the
        // axes are mine, the data is yours".
        let mut template = Content::single(Item::Plot(Box::default()));
        assert!(put_series(&mut template, &[[0.0, 0.0]]));
        let Item::Plot(plot) = &template.items[0] else { panic!("a plot") };
        assert_eq!(plot.series.len(), 1);
    }

    #[test]
    fn a_prefix_and_suffix_are_both_kept() {
        let format = Format { decimals: Some(0), prefix: "n = ".into(), suffix: "".into() };
        assert_eq!(format.apply(42.0), "n = 42");
    }
}
