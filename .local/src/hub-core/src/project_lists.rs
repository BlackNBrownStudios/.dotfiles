//! The lists of an opened project's page on the shared table (docs/dashboards.md rule 7): its
//! systems, versions and apps (with their Legacy fold), the Knowledge tab's documents, and a
//! department's outbound ledger, checklist and pipelines. Each is a `table::Row` over a type the
//! page read already holds, so a search, a facet, a sort and a page narrow the kept read and the
//! page draws the same words the hub TUI would.

use serde::Serialize;

use crate::departments::{Check, Pipe};
use crate::display::Shown;
use crate::outbound::Item;
use crate::page::System;
use crate::project_releases::{AppLine, Version};
use crate::space::{Doc, Note};
use crate::table::{Row, Sum, Val};
use crate::vocab::Level;

/// A project page's lists, each kept under its own view keys (`<prefix>q`, `<prefix>s`, ...): the
/// route's `{kind}` and the table.js prefix of that list's table.
pub const LISTS: &[(&str, &str)] = &[
    ("systems", "ys"),
    ("versions", "yv"),
    ("legacy-versions", "yw"),
    ("apps", "ya"),
    ("legacy-apps", "yb"),
    ("lab", "yl"),
    ("repo", "yr"),
    ("adrs", "yd"),
    ("plans", "yp"),
    ("sessions", "yx"),
    ("outcomes", "yo"),
    ("notes", "yn"),
    ("outbound", "yu"),
    ("checks", "yk"),
    ("pipes", "yi"),
];

/// The view-key prefix of the list `kind`; None for a kind no page has.
pub fn prefix(kind: &str) -> Option<&'static str> {
    LISTS.iter().find(|(k, _)| *k == kind).map(|(_, p)| *p)
}

/// The phone layout of each row type a project page list draws (`table::phone_tables`).
pub fn phone_tables() -> Vec<crate::table::PhoneTable> {
    use crate::table::phone_table;
    vec![
        phone_table::<System>(),
        phone_table::<Version>(),
        phone_table::<AppLine>(),
        phone_table::<DocRow>(),
        phone_table::<Item>(),
        phone_table::<Check>(),
        phone_table::<Pipe>(),
    ]
}

/// A system: its percent and counts as columns; a project type that lists none leaves the cell blank.
impl Row for System {
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["system"];
    const SUMS: &'static [(&'static str, Sum)] = &[("features", Sum::Count), ("open", Sum::Count)];
    const COLUMNS: &'static [&'static str] = &[
        "system", "done", "features", "standard", "open", "criteria", "wave",
    ];
    const STATES: &'static [&'static str] = &["all", "open"];
    const LEAD: &'static str = "system";
    const GLANCE: &'static [&'static str] = &["done", "open", "wave"];
    const LEGEND: &'static [(&'static str, &'static str)] =
        &[("open", "rows are open under its epics")];

    fn val(&self, col: &str) -> Val {
        let n = |v: usize| {
            if v == 0 {
                Val::None
            } else {
                Val::Num(v as f64)
            }
        };
        match col {
            "system" => Val::word(if self.id.is_empty() {
                "no system"
            } else {
                &self.id
            }),
            "done" => self.percent.map(f64::from).into(),
            "features" => n(self.features),
            "standard" => n(self.standing),
            "open" => n(self.open_rows as usize),
            "criteria" => self.criteria_met.map(f64::from).into(),
            "wave" => self
                .wave
                .as_ref()
                .map_or(Val::None, |w| Val::word(w.title.text())),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "open" => self.open_rows > 0,
            _ => false,
        }
    }
}

/// A version of the line, or of the Legacy fold: its chip is its status.
impl Row for Version {
    const COLUMNS: &'static [&'static str] = &["version", "status", "line", "rows", "cut"];
    const STATES: &'static [&'static str] = &["all", "released", "cut", "unreleased", "legacy"];
    const FACETS: &'static [&'static str] = &["line"];
    const KEY: &'static [&'static str] = &["version"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "version";
    const GLANCE: &'static [&'static str] = &["status"];
    const STATUS: &'static str = "status";

    fn val(&self, col: &str) -> Val {
        match col {
            "version" => Val::word(&self.version),
            "status" => Val::word(&self.status),
            "line" => Val::word(self.line_text.full()),
            "rows" => (self.total > 0)
                .then(|| self.done as f64 / self.total as f64)
                .into(),
            "cut" => Val::word(self.cut_text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.status == s
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        self.status.eq_ignore_ascii_case(chip).then_some(self.level)
    }
}

/// An app with a release line, or in the Legacy fold: `attention` is the ones a look would change.
impl Row for AppLine {
    const COLUMNS: &'static [&'static str] =
        &["app", "status", "deployed", "released", "line", "flags"];
    const STATES: &'static [&'static str] = &["all", "attention"];
    const FACETS: &'static [&'static str] = &["status"];
    const KEY: &'static [&'static str] = &["app"];
    const LEAD: &'static str = "app";
    const GLANCE: &'static [&'static str] = &["status"];
    const STATUS: &'static str = "status";
    const LEGEND: &'static [(&'static str, &'static str)] =
        &[("attention", "its status word is amber or red")];

    /// `flags` is the page's own read (Settings' flag counts), so no value here: it sorts last.
    fn val(&self, col: &str) -> Val {
        match col {
            "app" => Val::word(&self.app),
            "status" => Val::word(self.status_text.full()),
            "deployed" => Val::word(self.live_text.full()),
            "released" => Val::word(self.released_text.full()),
            "line" => Val::word(self.line_text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        s == "attention" && matches!(self.level, Level::Bad | Level::Warn)
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        self.in_state(chip).then_some(self.level)
    }
}

/// One file of the Knowledge tab, or a knowledge note naming the project. A route builds the rows
/// of one list (`lab`, `repo`, `adrs`, `plans`, `sessions`, `outcomes` or `notes`), so a table
/// carries only its own files.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DocRow {
    pub path: String,
    pub title: Option<Shown>,
    pub modified: String,
    /// Why a knowledge note names the project: `path`, `frontmatter` or `body`; empty for a file.
    #[serde(rename = "why")]
    pub via: String,
}

impl From<&Doc> for DocRow {
    fn from(d: &Doc) -> Self {
        DocRow {
            path: d.path.clone(),
            title: d.title.clone(),
            modified: d.modified.clone(),
            via: String::new(),
        }
    }
}

impl From<&Note> for DocRow {
    fn from(n: &Note) -> Self {
        DocRow {
            path: n.path.clone(),
            title: n.title.clone(),
            modified: String::new(),
            via: n.via.clone(),
        }
    }
}

impl Row for DocRow {
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["file"];
    const COLUMNS: &'static [&'static str] = &["file", "title", "modified", "why"];
    const STATES: &'static [&'static str] = &["all"];
    const LEAD: &'static str = "file";
    const GLANCE: &'static [&'static str] = &["title", "modified"];

    fn val(&self, col: &str) -> Val {
        match col {
            "file" => Val::word(&self.path),
            "title" => self
                .title
                .as_ref()
                .map_or(Val::None, |t| Val::word(t.text())),
            "modified" => Val::word(&self.modified),
            "why" => Val::word(&self.via),
            _ => Val::None,
        }
    }

    fn in_state(&self, _: &str) -> bool {
        false
    }
}

/// A line of a marketing department's outbound ledger, newest first: its chip is the last step it reached.
impl Row for Item {
    const COLUMNS: &'static [&'static str] = &[
        "when", "channel", "kind", "item", "review", "state", "result",
    ];
    const STATES: &'static [&'static str] = &[
        "all", "draft", "review", "approved", "revise", "skipped", "sent",
    ];
    const FACETS: &'static [&'static str] = &["channel", "kind"];
    const KEY: &'static [&'static str] = &["channel", "kind", "item", "when"];
    const HIDE_EMPTY: bool = true;
    const PIN: &'static str = "id";
    const LEAD: &'static str = "item";
    const GLANCE: &'static [&'static str] = &["state", "when"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => self.sent.or(self.created).map(|t| t as f64).into(),
            "channel" => Val::word(&self.channel),
            "kind" => Val::word(&self.kind),
            "item" => Val::word(self.title.text()),
            "id" => Val::word(&self.id),
            "review" => Val::word(
                &[self.verdict.as_str(), self.reviewer.as_str()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" by "),
            ),
            "state" => Val::word(&self.state),
            "result" => Val::word(self.results.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        (chip == "review").then_some(Level::Warn)
    }
}

/// An item of the Legal checklist: its chip is `ok`, `gap` or `not yet`.
impl Row for Check {
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["item"];
    const COLUMNS: &'static [&'static str] = &["item", "state", "says", "evidence"];
    const STATES: &'static [&'static str] = &["all", "ok", "gap", "not yet"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "item";
    const GLANCE: &'static [&'static str] = &["state"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "item" => Val::word(self.item.full()),
            "state" => Val::word(&self.state),
            "says" => Val::word(self.says.text()),
            "evidence" => Val::word(&self.evidence_ref),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        self.state.eq_ignore_ascii_case(chip).then_some(self.level)
    }
}

/// A pipeline feeding a department: its chip is where it was found on this machine.
impl Row for Pipe {
    const COLUMNS: &'static [&'static str] =
        &["source", "kind", "for", "last", "verdict", "record"];
    const STATES: &'static [&'static str] = &["all", "ok", "missing", "not cloned"];
    const FACETS: &'static [&'static str] = &["kind", "for"];
    const KEY: &'static [&'static str] = &["source", "kind", "for"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "source";
    const GLANCE: &'static [&'static str] = &["last", "verdict"];
    const STATUS: &'static str = "verdict";

    fn val(&self, col: &str) -> Val {
        match col {
            "source" => Val::word(&self.source),
            "kind" => Val::word(&self.kind),
            "for" => Val::word(if self.shared {
                "every product"
            } else {
                "this one"
            }),
            "last" => self.last.map(|t| t as f64).into(),
            "verdict" => Val::word(&self.verdict),
            "record" => Val::word(&self.record),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.found == s
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        (chip == "missing").then_some(Level::Warn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;

    fn n<R: Row>(rows: &[R], q: &str, s: &str) -> usize {
        View::new::<R>(q, s, "", "").apply(rows).len()
    }

    fn sys(id: &str, open: u32) -> System {
        System {
            id: id.into(),
            open_rows: open,
            ..Default::default()
        }
    }

    #[test]
    fn every_list_has_a_prefix_no_other_list_shares() {
        let mut seen = std::collections::BTreeSet::new();
        for (kind, pre) in LISTS {
            assert!(seen.insert(*pre), "{kind}: prefix {pre} is another list's");
            assert_eq!(prefix(kind), Some(*pre));
        }
        assert_eq!(prefix("nope"), None);
    }

    #[test]
    fn systems_filter_by_state_and_search() {
        let rows = vec![sys("ui", 3), sys("ci", 2), sys("", 0)];
        assert_eq!(n(&rows, "", ""), 3);
        assert_eq!(n(&rows, "", "open"), 2);
        assert_eq!(n(&rows, "ui", ""), 1, "a bare word finds a system");
        assert_eq!(n(&rows, "system:\"no system\"", ""), 1);
    }

    #[test]
    fn versions_and_apps_filter_by_status_facet_and_attention() {
        let v = |version: &str, status: &str, line: &str| Version {
            version: version.into(),
            status: status.into(),
            line_text: Shown::sub(line),
            ..Default::default()
        };
        let vs = vec![
            v("v0.2.0", "released", "on the line"),
            v("v0.3.0", "cut", "on the line"),
            v("v0.1.0", "legacy", "before the line"),
        ];
        assert_eq!(n(&vs, "", "cut"), 1);
        assert_eq!(n(&vs, "line:\"before the line\"", ""), 1);
        assert_eq!(n(&vs, "v0.2", ""), 1);
        let app = |app: &str, level: Level| AppLine {
            app: app.into(),
            level,
            status_text: Shown::chip("ok"),
            ..Default::default()
        };
        let apps = vec![app("web", Level::Ok), app("api", Level::Warn)];
        assert_eq!(n(&apps, "", "attention"), 1);
        assert_eq!(n(&apps, "app:api", ""), 1);
    }

    #[test]
    fn documents_are_found_by_title_path_and_why() {
        let d = |path: &str, title: &str, why: &str| DocRow {
            path: path.into(),
            title: (!title.is_empty()).then(|| Shown::name(title)),
            modified: "2026-12-01".into(),
            via: why.into(),
        };
        let rows = vec![
            d("docs/a.md", "The arena", ""),
            d("docs/b.md", "", ""),
            d("k/c.md", "A note", "frontmatter"),
        ];
        assert_eq!(n(&rows, "arena", ""), 1, "by title");
        assert_eq!(n(&rows, "docs/", ""), 2, "by path");
        assert_eq!(n(&rows, "why:frontmatter", ""), 1);
        assert_eq!(n(&rows, "-file:docs", ""), 1);
    }

    #[test]
    fn department_lists_filter_by_chip_and_facet() {
        let item = |id: &str, channel: &str, state: &'static str| Item {
            id: id.into(),
            channel: channel.into(),
            title: Shown::name(id),
            state: state.into(),
            ..Default::default()
        };
        let items = vec![
            item("a", "x", "sent"),
            item("b", "x", "review"),
            item("c", "reddit", "sent"),
        ];
        assert_eq!(n(&items, "", "sent"), 2);
        assert_eq!(n(&items, "channel:reddit", ""), 1);
        let check = |item: &'static str, state: &'static str| Check {
            item: Shown::name(item),
            state: state.into(),
            ..Default::default()
        };
        let checks = vec![check("privacy", "ok"), check("terms", "gap")];
        assert_eq!(n(&checks, "", "gap"), 1);
        assert_eq!(n(&checks, "terms", ""), 1);
        let pipe = |source: &str, found: &'static str, shared: bool| Pipe {
            source: source.into(),
            found: found.into(),
            shared,
            ..Default::default()
        };
        let pipes = vec![pipe("a", "ok", false), pipe("b", "missing", true)];
        assert_eq!(n(&pipes, "", "missing"), 1);
        assert_eq!(n(&pipes, "for:\"every product\"", ""), 1);
    }
}
