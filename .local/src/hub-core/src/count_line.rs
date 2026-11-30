//! A linked count: the one line a tab shows for a fact whose full table lives on another tab
//! (docs/dashboards.md rule 2). Served by Rust so both surfaces say the same words and follow the
//! same link; the browser draws `says` as a link to `href` and adds nothing.
//!
//! A source that could not be read says so (rule 6): `unread` words the line `reading::NOT_READ`,
//! never a count of zero.

use serde::Serialize;

use crate::display::Shown;
use crate::links::Link;
use crate::reading::NOT_READ;
use crate::vocab::Level;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CountLine {
    pub says: Shown,
    /// The count the words say; None for an unread line, which has none to give.
    pub n: Option<usize>,
    pub level: Level,
    /// agent-web's address for `link`; the hub opens the same link by `Link::tab_args`.
    pub href: String,
    #[serde(skip)]
    pub link: Link,
}

impl CountLine {
    pub fn new(says: impl Into<String>, n: usize, level: Level, link: Link) -> CountLine {
        CountLine {
            says: Shown::note(&says.into()),
            n: Some(n),
            level,
            href: link.href(),
            link,
        }
    }

    /// `<what>: not read`, in the colour of a failed read, still linking to the full home.
    pub fn unread(what: &str, link: Link) -> CountLine {
        CountLine {
            says: Shown::note(&format!("{what}: {NOT_READ}")),
            n: None,
            level: Level::Warn,
            href: link.href(),
            link,
        }
    }

    /// The words, as drawn.
    pub fn says(&self) -> &str {
        self.says.text()
    }

    /// Whether the line is the unread one, never a count.
    pub fn is_unread(&self) -> bool {
        self.n.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::Kind;

    #[test]
    fn a_line_carries_the_href_of_its_link_and_an_unread_one_never_a_count() {
        let l = CountLine::new("Runs: 2", 2, Level::Ok, Link::to(Kind::ReleaseRuns, ""));
        assert_eq!(l.href, "#infra/runs?bq=release:*");
        let u = CountLine::unread("Runs", Link::to(Kind::ReleaseRuns, ""));
        assert_eq!(u.says, "Runs: not read");
        assert!(u.is_unread() && !l.is_unread());
        assert_eq!(serde_json::to_value(&l).unwrap().get("link"), None);
    }
}
