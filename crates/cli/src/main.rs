//! Command-line entry point for the presentation runtime.
//!
//! Design: `docs/architecture/cli.md`
//!
//! # What is left of it
//!
//! This used to be how a presentation was shown: `stage present talk.stage`
//! read a document, compiled it and opened a window. A deck is a Rust program
//! now (AGENTS.md §15b), so it is its own executable and needs no launcher —
//! `cargo run` presents it, `-- render` writes PNGs, `-- check` compiles it.
//!
//! What does not belong to any one deck stays here: asking what fonts this
//! machine actually has. §6 wants explicit discovery and diagnostics rather
//! than an assumption that a face is present because it is installed on the
//! developer's machine, and the question is worth answering *before* standing
//! in front of a projector with a deck that was not built for it.
//!
//! Deliberately thin. Everything it does is a call into a library that can be
//! driven without it, because a command-line interface that owns behaviour is
//! behaviour no test can reach.

#![forbid(unsafe_code)]

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".into());
    let rest: Vec<String> = args.collect();

    let code = match command.as_str() {
        "build" | "run" | "watch" => match read(&command, &rest) {
            Ok(Asked::Universal { source }) => {
                match stage::toolchain::build_universal(std::path::Path::new(source)) {
                    Ok(built) => {
                        println!("wrote {} (Apple silicon and Intel)", built.display());
                        0
                    }
                    Err(complaint) => {
                        eprintln!("{complaint}");
                        1
                    }
                }
            }
            Ok(Asked::Build { source, extra }) => {
                match stage::toolchain::build(std::path::Path::new(source), extra) {
                    Ok(built) => {
                        println!("wrote {}", built.display());
                        0
                    }
                    // rustc's own words when it is rustc, and nothing added:
                    // it has already said what is wrong, on the line that is
                    // wrong, which is the whole reason a deck is Rust.
                    Err(complaint) => {
                        eprintln!("{complaint}");
                        1
                    }
                }
            }
            Ok(Asked::Run { source, args }) => {
                stage::toolchain::run(std::path::Path::new(source), args)
            }
            // Unoptimised unless asked otherwise: half the build, and no
            // measurable difference to running it, because the engine is
            // already an optimised library. `--release` is for a deck whose own
            // code computes something.
            Ok(Asked::Watch { source, release }) => {
                stage::toolchain::watch(std::path::Path::new(source), release)
            }
            Err(complaint) => {
                eprintln!("{complaint}");
                2
            }
        },
        "fonts" => {
            let directories: Vec<PathBuf> = rest.iter().map(PathBuf::from).collect();
            stage::driver::fonts(&directories)
        }
        "version" | "--version" | "-V" => {
            println!("stage {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "help" | "--help" | "-h" => {
            usage();
            0
        }
        other => {
            eprintln!("unknown command \"{other}\"\n");
            usage();
            2
        }
    };
    std::process::exit(code);
}

/// What the tool accepts, and where a presentation actually comes from.
fn usage() {
    println!(
        "\
stage {version}

USAGE
    stage build <deck.rs>    compile a one-file deck, beside its source
    stage build --universal <deck.rs>
                             on a Mac, one executable for Apple silicon and Intel
    stage run <deck.rs> [..] compile it and run it, passing on what follows
    stage watch [--release] <deck.rs>
                             present it, rebuilding on every save, until stopped
                             (--release if the deck's own code computes)
    stage fonts [dir...]     list the fonts discovery can see
    stage version
    stage help

A presentation is a Rust program, not a file this tool opens. To make one,
depend on the `stage` crate and write:

    use stage::prelude::*;

    fn main() -> ExitCode {{
        Deck::new()
            .assets(deck_root!())
            .slide(content![
                place(Horizon + Center).body(text(\"Hello\").size(pt(96.0))),
            ])
            .run()
    }}

Then `stage run talk.rs` presents it, `stage run talk.rs render` writes a PNG
per state, and `stage run talk.rs check` compiles it and reports what happened.
`stage build talk.rs` leaves `talk.exe` beside the source, which is the thing
that gets copied to the conference laptop -- and once built, `talk.exe help`
lists everything it can do.

If the deck is a Cargo package instead, `cargo run` does the same. See the decks
in `examples/` for how a real talk is put together.
",
        version = env!("CARGO_PKG_VERSION"),
    );
}

/// What `build`, `run` or `watch` was asked to do, once its arguments are read.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Asked<'a> {
    /// `stage build --universal <deck.rs>`: one executable for both kinds of
    /// Mac.
    Universal {
        /// The deck.
        source: &'a str,
    },
    /// `stage build <deck.rs> [rustc flags...]`.
    Build {
        /// The deck.
        source: &'a str,
        /// What follows it, for `rustc`.
        extra: &'a [String],
    },
    /// `stage run <deck.rs> [deck arguments...]`.
    Run {
        /// The deck.
        source: &'a str,
        /// What follows it, for the deck.
        args: &'a [String],
    },
    /// `stage watch [--release] <deck.rs>`.
    Watch {
        /// The deck.
        source: &'a str,
        /// Whether to optimise the deck's own code.
        release: bool,
    },
}

/// Reads the arguments of the three verbs that take a deck, or says what is
/// wrong with them.
///
/// Pure and separate from `main` for the reason `plan` in the `stage` crate
/// is: this is the part with a decision in it, and `main` reads
/// `std::env::args()` and exits.
///
/// **A flag this tool does not have is refused, not ignored.** `stage watch
/// --relase talk.rs` used to build unoptimised and say nothing, and `stage
/// watch talk.rs --at 3` opened on slide one: the same quiet wrong answer the
/// deck's own command line stopped giving (`Resume::unread`).
///
/// Where the line is drawn is the deck's path. **Everything after it belongs
/// to somebody else** -- to `rustc` for `build`, to the deck for `run` -- and
/// is passed on untouched, flags included, because this tool cannot know what
/// they mean. What comes *before* the path can only be this tool's own, and it
/// has exactly one flag: `watch`'s `--release`. `watch` passes nothing on at
/// all (the replacement is opened where the running deck says it is), so there
/// anything else is refused wherever it stands.
fn read<'a>(command: &str, rest: &'a [String]) -> Result<Asked<'a>, String> {
    let usage = match command {
        "build" => "usage: stage build [--universal] <deck.rs> [rustc flags...]",
        "run" => "usage: stage run <deck.rs> [deck arguments...]",
        _ => "usage: stage watch [--release] <deck.rs>",
    };
    if command == "watch" {
        let mut source = None;
        let mut release = false;
        for argument in rest {
            match argument.as_str() {
                "--release" => release = true,
                flag if flag.starts_with('-') => {
                    return Err(format!(
                        "`{flag}` is not a flag `stage watch` has; `--release` is the only one\n{usage}"
                    ));
                }
                path if source.is_none() => source = Some(path),
                extra => {
                    return Err(format!(
                        "`stage watch` takes one deck, and passes nothing on to it: `{extra}` \
                         would be ignored\n{usage}"
                    ));
                }
            }
        }
        return match source {
            Some(source) => Ok(Asked::Watch { source, release }),
            None => Err(usage.to_string()),
        };
    }

    if command == "build" && rest.first().is_some_and(|flag| flag == "--universal") {
        return match &rest[1..] {
            [source] if !source.starts_with('-') => Ok(Asked::Universal { source }),
            _ => Err(format!(
                "`--universal` takes one deck and no rustc flags: it chooses them\n{usage}"
            )),
        };
    }
    let Some((source, following)) = rest.split_first() else {
        return Err(usage.to_string());
    };
    if source.starts_with('-') {
        let whose = if command == "build" { "rustc's flags" } else { "the deck's arguments" };
        return Err(format!(
            "`{source}` is not a flag `stage {command}` has: it has none of its own, and \
             {whose} go after the deck\n{usage}"
        ));
    }
    Ok(match command {
        "build" => Asked::Build { source, extra: following },
        _ => Asked::Run { source, args: following },
    })
}

#[cfg(test)]
mod tests {
    use super::{Asked, read};

    fn line(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn what_follows_the_deck_is_passed_on_untouched() {
        // `stage run talk.rs --at 3 --software` is the deck's command line,
        // flags and all; refusing or eating any of it would break the one verb
        // people use most.
        let rest = line(&["talk.rs", "--at", "3", "--software"]);
        assert_eq!(read("run", &rest), Ok(Asked::Run { source: "talk.rs", args: &rest[1..] }));
        let rest = line(&["talk.rs", "render", "out", "1920"]);
        assert_eq!(read("run", &rest), Ok(Asked::Run { source: "talk.rs", args: &rest[1..] }));
        // And for `build` it is rustc's.
        let rest = line(&["talk.rs", "-g", "--cfg", "draft"]);
        assert_eq!(read("build", &rest), Ok(Asked::Build { source: "talk.rs", extra: &rest[1..] }));
    }

    #[test]
    fn a_flag_before_the_deck_is_refused_rather_than_taken_for_the_deck() {
        // `stage run --software talk.rs` used to try to build a file called
        // `--software`, and say there was no such file.
        for (command, whose) in [("run", "the deck's arguments"), ("build", "rustc's flags")] {
            let complaint =
                read(command, &line(&["--software", "talk.rs"])).expect_err("a flag is not a deck");
            assert!(complaint.contains("`--software` is not a flag"), "{complaint}");
            assert!(complaint.contains(whose), "it should say where it goes: {complaint}");
        }
    }

    #[test]
    fn universal_is_build_s_one_flag_and_takes_one_deck() {
        let rest = line(&["--universal", "talk.rs"]);
        assert_eq!(read("build", &rest), Ok(Asked::Universal { source: "talk.rs" }));
        // It chooses rustc's flags itself, so none are passed on.
        let complaint = read("build", &line(&["--universal", "talk.rs", "-g"])).expect_err("flags");
        assert!(complaint.contains("one deck and no rustc flags"), "{complaint}");
        assert!(read("build", &line(&["--universal"])).is_err(), "and a deck is needed");
        // Not a flag of `run`'s.
        assert!(read("run", &rest).is_err());
    }

    #[test]
    fn watch_has_one_flag_and_refuses_the_rest() {
        // Either side of the deck, as it always could be.
        for words in [&["--release", "talk.rs"][..], &["talk.rs", "--release"][..]] {
            assert_eq!(
                read("watch", &line(words)),
                Ok(Asked::Watch { source: "talk.rs", release: true })
            );
        }
        assert_eq!(
            read("watch", &line(&["talk.rs"])),
            Ok(Asked::Watch { source: "talk.rs", release: false })
        );

        // The misspelling built unoptimised and said nothing; a deck flag was
        // dropped and the deck opened on slide one.
        for words in [&["--relase", "talk.rs"][..], &["talk.rs", "--at", "3"][..]] {
            let complaint = read("watch", &line(words)).expect_err("not a flag watch has");
            assert!(complaint.contains("is not a flag `stage watch` has"), "{complaint}");
            assert!(complaint.contains("--release"), "and the one it does: {complaint}");
        }
        // A second positional would have been ignored the same way.
        let complaint = read("watch", &line(&["talk.rs", "other.rs"])).expect_err("one deck");
        assert!(complaint.contains("`other.rs` would be ignored"), "{complaint}");
    }

    #[test]
    fn a_verb_with_no_deck_says_how_it_is_used() {
        for command in ["build", "run", "watch"] {
            let complaint = read(command, &[]).expect_err("nothing to build");
            assert!(complaint.starts_with(&format!("usage: stage {command}")), "{complaint}");
        }
        // `--release` alone names no deck either.
        assert!(read("watch", &line(&["--release"])).is_err());
    }
}
