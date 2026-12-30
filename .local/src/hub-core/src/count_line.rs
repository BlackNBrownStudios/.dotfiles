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
use crate::view::{Run, Tile, Tone};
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
    /// What it counts (`Release runs`) and the words after the count (`in 30d, 1 failed`): the
    /// halves `says` joins round the count, which a tile draws apart.
    #[serde(skip)]
    pub what: Shown,
    #[serde(skip)]
    pub tail: Shown,
}

impl CountLine {
    /// `<what>: <n> <tail>`.
    pub fn new(
        what: &str,
        n: usize,
        tail: impl Into<String>,
        level: Level,
        link: Link,
    ) -> CountLine {
        let tail = tail.into();
        let says = format!("{what}: {n} {tail}");
        CountLine {
            says: Shown::note(says.trim_end()),
            n: Some(n),
            level,
            href: link.href(),
            link,
            what: Shown::note(what),
            tail: Shown::note(&tail),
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
            what: Shown::note(what),
            tail: Shown::note(NOT_READ),
        }
    }

    /// The words, as drawn.
    pub fn says(&self) -> &str {
        self.says.text()
    }

    /// The count as a tile: what it counts, the count in its verdict's hue (`-` when unread), the
    /// words after it, linking to the full home.
    pub fn tile(&self) -> Tile {
        let value = self.n.map_or("-".to_string(), |n| n.to_string());
        let tail = Tone::warn_if(self.n.is_none(), Tone::Dim);
        Tile {
            sub: (!self.tail.full().is_empty())
                .then(|| Run::new(self.tail.full(), tail))
                .into_iter()
                .collect(),
            href: Some(self.href.clone()),
            ..Tile::figure(self.what.full(), &value, Tone::verdict(self.level))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::Kind;

    #[test]
    fn a_line_carries_the_href_of_its_link_and_an_unread_one_never_a_count() {
        let l = CountLine::new("Runs", 2, "", Level::Ok, Link::to(Kind::ReleaseRuns, ""));
        assert_eq!(l.says, "Runs: 2");
        assert_eq!(l.href, "#infra/runs?bq=release:*");
        let u = CountLine::unread("Runs", Link::to(Kind::ReleaseRuns, ""));
        assert_eq!(u.says, "Runs: not read");
        assert!(u.n.is_none() && l.n.is_some());
        assert_eq!(serde_json::to_value(&l).unwrap().get("link"), None);
    }

    #[test]
    fn a_tile_draws_what_it_counts_over_the_count_and_an_unread_one_a_dash() {
        let link = || Link::to(Kind::ReleaseRuns, "");
        let t = CountLine::new("Release runs", 3, "in 30d, 1 failed", Level::Warn, link()).tile();
        assert_eq!(
            (t.label.full(), t.value.full(), t.tone),
            ("Release runs", "3", Tone::Warn)
        );
        assert_eq!(t.sub[0].text.full(), "in 30d, 1 failed");
        assert_eq!(t.href.as_deref(), Some("#infra/runs?bq=release:*"));
        let u = CountLine::unread("Release runs", link()).tile();
        assert_eq!((u.value.full(), u.sub[0].tone), ("-", Tone::Warn));
        assert_eq!(u.sub[0].text.full(), NOT_READ);
    }
}
