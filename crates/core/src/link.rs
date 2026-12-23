//! Where a link leads (AGENTS.md §13).
//!
//! Two places, and kept apart by type rather than by spelling. A link *out* of
//! the deck is a URL the operating system opens: a paper's DOI, a data
//! repository, an address to write to. A link *within* it is a [`Name`] (§17),
//! and leads to the slide that carries the object of that name: a citation to
//! the references at the end, a figure's caption to the figure.
//!
//! The other way to write the second is as a URL, `#references`, which is how
//! a web page says it. The scene has already been bitten once by a string
//! formatted to stand for something else -- every link was a `Name` spelled
//! `link:https://...`, and not one of them was ever clickable (see
//! `Node::link`) -- and a runtime, an exporter and an audit that each parse a
//! string are three chances to read it three ways. A type is read one way.

use std::fmt::{self, Display};

use crate::Name;

/// Where a link leads.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Link {
    /// Out of the deck, to whatever the operating system opens for this URL.
    Url(Box<str>),
    /// Within the deck, to the first slide that carries an object of this
    /// name.
    ///
    /// The *first* because a name is unique within a slide and not across a
    /// deck: a figure tagged `map` on four slides is four objects, one each.
    /// A link has to choose one, and the earliest is the one a reader of the
    /// deck's source would guess.
    Name(Name),
}

impl Link {
    /// The URL, if this leads out of the deck.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Url(url) => Some(url),
            Self::Name(_) => None,
        }
    }

    /// The name, if this leads somewhere within the deck.
    #[must_use]
    pub fn name(&self) -> Option<&Name> {
        match self {
            Self::Name(name) => Some(name),
            Self::Url(_) => None,
        }
    }
}

/// The schemes a link may lead out of a deck by.
///
/// A presentation is a document, and documents do not get to start processes.
/// `ShellExecuteW` will run a `file:` URL, a UNC path or anything else with a
/// registered handler, and a PDF reader handed one may do the same. Listed here
/// so that widening it is a decision somebody makes on purpose.
const SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// Whether a URL is one a deck may lead to: `http`, `https` or `mailto`.
///
/// Asked by the window when a link is followed, by the exporter before it
/// writes one, and by `check`, so that the three cannot disagree.
#[must_use]
pub fn is_openable(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    SCHEMES.iter().any(|scheme| lower.starts_with(scheme))
}

/// A URL with everything RFC 3986 does not allow in one percent-encoded.
///
/// What survives is the RFC's own character set: the unreserved characters,
/// both classes of delimiter, and `%` itself, since encoding an escape again
/// would change where the link goes. A space, a quotation mark, a line break
/// pasted in with the address and anything above U+007F are encoded, the last
/// as its UTF-8. So what is handed to a PDF reader or to a command line is one
/// address, whatever was in it.
#[must_use]
pub fn encoded(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for byte in url.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                // Unreserved (RFC 3986 §2.3).
                b'-' | b'.' | b'_' | b'~'
                // Reserved: gen-delims then sub-delims (§2.2), which are
                // structural and must arrive as themselves.
                | b':' | b'/' | b'?' | b'#' | b'[' | b']' | b'@'
                | b'!' | b'$' | b'&' | b'\'' | b'(' | b')'
                | b'*' | b'+' | b',' | b';' | b'='
                // An escape that is already there.
                | b'%'
            );
        if keep {
            out.push(char::from(byte));
        } else {
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("%{byte:02X}"));
        }
    }
    out
}

impl From<&str> for Link {
    fn from(url: &str) -> Self {
        Self::Url(url.into())
    }
}

impl From<String> for Link {
    fn from(url: String) -> Self {
        Self::Url(url.into())
    }
}

impl From<Name> for Link {
    fn from(name: Name) -> Self {
        Self::Name(name)
    }
}

/// A URL as itself and a name as `<name>`, the way a [`Name`] shows itself, so
/// a diagnostic that quotes a link says which kind it is.
impl Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(url) => f.write_str(url),
            Self::Name(name) => Display::fmt(name, f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_handed_on_is_one_address() {
        assert_eq!(encoded("https://a.org/x?y=1&z=%20#f"), "https://a.org/x?y=1&z=%20#f");
        assert_eq!(
            encoded("https://a.org/\" --flag \r\n<caf\u{e9}>"),
            "https://a.org/%22%20--flag%20%0D%0A%3Ccaf%C3%A9%3E"
        );
    }

    #[test]
    fn a_string_is_a_url_and_a_name_is_a_name() {
        // `set_link(id, "https://...")` is how every link was made before there
        // were two kinds, and must go on meaning what it meant.
        let out = Link::from("https://doi.org/10.1016/j.cageo.2020.104682");
        assert_eq!(out.url(), Some("https://doi.org/10.1016/j.cageo.2020.104682"));
        assert_eq!(out.name(), None);

        let name = Name::new("references").expect("a usable name");
        let within = Link::from(name.clone());
        assert_eq!(within.name(), Some(&name));
        assert_eq!(within.url(), None);
    }

    #[test]
    fn the_two_kinds_read_differently() {
        assert_eq!(Link::from("https://example.org").to_string(), "https://example.org");
        let name = Name::new("references").expect("a usable name");
        assert_eq!(Link::from(name).to_string(), "<references>");
    }
}
