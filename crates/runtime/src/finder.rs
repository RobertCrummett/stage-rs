//! Finding a named object anywhere in the deck (§58).
//!
//! Everything else the developer overlay does works on the slide in front of
//! you. This is the one question none of it can answer: *where is `ternary`?*
//! On a deck of forty-odd slides that is a real question, and the alternatives
//! are walking the deck looking for it or grepping the source — which finds the
//! line and not the slide.
//!
//! # Why this is the console §58 asked for
//!
//! §58 lists an "optional debug console" last. A console that offered `goto 5`
//! and `zoom figure` would be a slower spelling of keys that already exist, and
//! this project does not need a second way to do things it can already do. What
//! it needed was a way to ask a question about the **whole deck**, which no key
//! can carry because the answer is a list.
//!
//! # Names are typeable with letters alone
//!
//! A [`Name`](stage_core::Name) may contain letters, digits, `-` and `_` and
//! nothing else — a restriction that exists so names stay usable as identifiers
//! in source and in the IPC protocol. It pays off here: the platform's key
//! events already carry exactly those characters, so this needs no text-input
//! path, no dead-key handling and no input method. A search box that could
//! accept more than a name can be would only be able to fail.

use stage_core::NodeId;

use crate::deck::Compiled;

/// A named object somewhere in the deck.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found {
    /// Which slide it is on, counting from zero.
    pub slide: usize,
    /// Its name.
    pub name: String,
    /// Which line of the deck wrote it, when the builders were used (§66).
    pub origin: Option<stage_core::Origin>,
    /// The node, for framing it once the slide is showing.
    pub node: NodeId,
}

/// What has been typed, and what it matches.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Finder {
    /// What has been typed so far.
    pub typed: String,
}

impl Finder {
    /// Adds a character, if it is one a name could contain.
    ///
    /// Anything else is dropped rather than shown, because a search box holding
    /// text no name can contain is a search box that can only fail.
    pub fn push(&mut self, c: char) -> bool {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            self.typed.push(c.to_ascii_lowercase());
            true
        } else {
            false
        }
    }

    /// Removes the last character. Whether there was one to remove.
    pub fn backspace(&mut self) -> bool {
        self.typed.pop().is_some()
    }
}

/// How many matches are worth showing at once.
///
/// A deck naming two hundred things and a search for `a` is not a list anybody
/// reads; it is a wall. The count of what was left out is more use than the
/// tail of it.
pub const SHOWN: usize = 8;

/// Every named object in the deck whose name contains `typed`.
///
/// Substring rather than prefix: names run `k-th-map`, `map-ratio`,
/// `ternary-legend`, and the half anybody remembers is as often the end as the
/// beginning. Case-insensitive for the same reason.
///
/// In deck order, and within a slide in **document** order, so the list reads
/// the way the talk does and the first match is the earliest one — which is what
/// "go to it" should mean. `Scene::named` walks the node list rather than the
/// name index precisely so that this is true.
pub fn search(deck: &Compiled, typed: &str) -> Vec<Found> {
    let needle = typed.to_ascii_lowercase();
    let mut out = Vec::new();
    for (index, slide) in deck.slides.iter().enumerate() {
        let here: Vec<Found> = slide
            .named()
            .filter(|(name, _)| name.as_str().to_ascii_lowercase().contains(&needle))
            .map(|(name, node)| Found {
                slide: index,
                name: name.as_str().to_string(),
                origin: slide.get(node).and_then(|node| node.origin),
                node,
            })
            .collect();
        out.extend(here);
    }
    out
}

/// The lines to show: what has been typed, and what it matches.
pub fn lines(finder: &Finder, matches: &[Found], any_names: bool) -> Vec<String> {
    let mut lines = vec![format!("find  {}_", finder.typed)];
    // A deck that tags nothing -- an ordinary way to write a talk -- would
    // otherwise answer every search with "nothing is called that", which is
    // true of each search and misses the fact worth knowing.
    if !any_names {
        lines.push("  this deck names nothing at all, so there is nothing to find".to_string());
        return lines;
    }
    if finder.typed.is_empty() {
        lines.push("  type a name; enter goes to it, escape gives up".to_string());
        return lines;
    }
    if matches.is_empty() {
        lines.push("  nothing in the deck is called that".to_string());
        return lines;
    }
    for found in matches.iter().take(SHOWN) {
        let where_ = match &found.origin {
            Some(origin) => format!("   {origin}"),
            None => String::new(),
        };
        lines.push(format!("  slide {}  {}{where_}", found.slide + 1, found.name));
    }
    if matches.len() > SHOWN {
        lines.push(format!("  and {} more", matches.len() - SHOWN));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_characters_a_name_can_contain_are_taken() {
        let mut finder = Finder::default();
        assert!(finder.push('m'));
        assert!(finder.push('A'));
        assert!(finder.push('-'));
        assert!(finder.push('_'));
        assert!(finder.push('7'));
        // A name may not contain these, so a search box must not either.
        assert!(!finder.push(' '));
        assert!(!finder.push('.'));
        assert!(!finder.push('/'));
        assert_eq!(finder.typed, "ma-_7");
    }

    #[test]
    fn backspace_says_whether_it_did_anything() {
        let mut finder = Finder::default();
        assert!(!finder.backspace(), "nothing to delete");
        finder.push('x');
        assert!(finder.backspace());
        assert_eq!(finder.typed, "");
    }

    #[test]
    fn an_empty_search_explains_itself() {
        let lines = lines(&Finder::default(), &[], true);
        assert!(lines[1].contains("type a name"), "{lines:?}");
    }

    #[test]
    fn a_search_that_matches_nothing_says_so() {
        let finder = Finder { typed: "zzz".to_string() };
        let lines = lines(&finder, &[], true);
        assert!(lines[1].contains("nothing in the deck"), "{lines:?}");
    }

    #[test]
    fn a_long_list_is_cut_short_and_counted() {
        let finder = Finder { typed: "a".to_string() };
        let many: Vec<Found> = (0..20)
            .map(|n| Found {
                slide: n,
                name: format!("a{n}"),
                origin: None,
                node: NodeId::from_raw(std::num::NonZeroU64::new(1).expect("non-zero")),
            })
            .collect();
        let lines = lines(&finder, &many, true);
        assert_eq!(lines.len(), 1 + SHOWN + 1);
        assert!(lines.last().expect("a last line").contains("and 12 more"), "{lines:?}");
    }
}

#[cfg(test)]
mod names_nothing {
    use super::*;

    /// A deck that tags nothing says *that*, rather than answering every
    /// search with "nothing is called that".
    ///
    /// The ergodic reference deck is forty-four slides and names not one thing.
    /// On it, every search is a miss, and the fact worth knowing is not that
    /// this particular name is absent but that there are no names at all.
    #[test]
    fn a_deck_that_names_nothing_says_so() {
        let finder = Finder { typed: "figure".to_string() };
        let said = lines(&finder, &[], false).join(" | ");
        assert!(said.contains("names nothing at all"), "{said}");

        // And a deck that does name things gives the ordinary answer.
        let said = lines(&finder, &[], true).join(" | ");
        assert!(said.contains("nothing in the deck is called that"), "{said}");
    }
}
