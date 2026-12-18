//! The Settings and Flow switch lists on the shared table (docs/dashboards.md rule 7): every
//! registry setting of Settings' Fleet and Bars (`SettingRow`, an `settings_page::Item` with its
//! section), the holds in force and the Sentinel watches (`settings_live`), each project's intake,
//! inbox and dispatch switches (`settings_page::ProjectRow`), which Flow lists twice, once per link
//! panel, and the history of every key (`settings_page::Event`, Settings' Recent changes).
//! The readers stay in those files; this one only says what each table's columns, chips and
//! facets are, so search, filters and sort work the same as on every other table.

use serde::Serialize;

use crate::display::Shown;
use crate::settings_live::{HoldRow, WatchRow};
use crate::settings_page::{Event, Group, Item, ProjectRow};
use crate::table::{Row, Val};
use crate::vocab::Level;

/// A cell that says nothing (`-`, empty) is no value, so it sorts last.
fn cell(s: &str) -> Val {
    match s {
        "-" => Val::None,
        s => Val::word(s),
    }
}

/// One registry setting on Settings' Fleet or Bars: its item, which every surface that sets a key
/// draws (setrow.js `setRow`), and the title of its section (`settings_page::SECTIONS`), so the
/// sections are a column and a facet of one table rather than one fold each.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SettingRow {
    #[serde(flatten)]
    pub item: Item,
    pub section: Shown,
}

/// Every setting of the sections drawn on `inner` (`settings_page::inner_of`: `fleet` or `bars`),
/// in the page's order: the sections in theirs, each section's keys in the registry's.
pub fn setting_rows(groups: &[Group], inner: &str) -> Vec<SettingRow> {
    groups
        .iter()
        .filter(|g| g.inner == inner)
        .flat_map(|g| {
            g.items.iter().map(|it| SettingRow {
                item: it.clone(),
                section: g.title.clone(),
            })
        })
        .collect()
}

/// Settings' Fleet and Bars: one row per registry key. The chips are what a human scans for
/// (`changed` from the default, a `window` in force, a `stale` standing override, the keys only the
/// `human` sets, the `locked` ones a PR changes); a word searches the key, label, description and
/// detail, so any description finds its row.
impl Row for SettingRow {
    const COLUMNS: &'static [&'static str] =
        &["setting", "section", "value", "source", "by", "since"];
    const STATES: &'static [&'static str] =
        &["all", "changed", "window", "stale", "human", "locked"];
    const FACETS: &'static [&'static str] = &["section", "source", "by"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "setting";
    const GLANCE: &'static [&'static str] = &["value", "source"];
    const TONES: &'static [(&'static str, Level)] = &[("stale", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        let it = &self.item;
        match col {
            "setting" => cell(it.label.full()),
            "section" => cell(self.section.full()),
            // a locked row has no value to show, only the PR that changes it
            "value" if it.kind == "locked" => Val::None,
            "value" => cell(&it.value_str),
            "source" => cell(&it.source),
            "by" => cell(&it.by),
            "since" => cell(&it.since),
            _ => Val::None,
        }
    }

    /// A number sorts as one (`9` before `10`); `since` by the second it names, not its weekday.
    fn rank(&self, col: &str) -> Val {
        match col {
            "since" => self.item.since_at.map(|t| t as f64).into(),
            "value" if self.item.kind != "locked" && self.item.value.is_number() => {
                self.item.value.as_f64().into()
            }
            col => self.val(col),
        }
    }

    fn in_state(&self, state: &str) -> bool {
        let it = &self.item;
        match state {
            "changed" => it.overridden,
            "window" => it.source == "window",
            "stale" => it.stale,
            "human" => it.who == "human",
            "locked" => it.kind == "locked",
            _ => false,
        }
    }

    fn text(&self) -> String {
        let it = &self.item;
        [
            it.label.full(),
            &it.key,
            it.description.full(),
            it.detail.full(),
            self.section.full(),
            &it.value_str,
            &it.by,
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// Settings' Holds: one row per hold in force but a stage's. The chips are the hold's kind, and
/// `standing` for a hold that has stood past `holds::STANDING_SECS` with no end (`level` warn).
impl Row for HoldRow {
    const COLUMNS: &'static [&'static str] = &["resource", "kind", "by", "since", "until", "why"];
    const STATES: &'static [&'static str] = &["all", "load", "resource", "claim", "standing"];
    const FACETS: &'static [&'static str] = &["kind", "by"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "resource";
    const GLANCE: &'static [&'static str] = &["kind", "until", "why"];
    const TONES: &'static [(&'static str, Level)] = &[("standing", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        match col {
            "resource" => cell(&self.resource),
            "kind" => cell(&self.kind),
            "by" => cell(&self.by),
            "since" => cell(&self.since),
            "until" => cell(&self.until),
            "why" => cell(self.reason.full()),
            _ => Val::None,
        }
    }

    /// `since` and `until` show as `Mon 30 Nov 08:00`, so they sort by the time it names.
    fn rank(&self, col: &str) -> Val {
        match col {
            "since" => self.since_at.map(|t| t as f64).into(),
            "until" => self.until_at.map(|t| t as f64).into(),
            col => self.val(col),
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "standing" => self.level == "warn",
            kind => self.kind == kind,
        }
    }
}

/// Settings' Watches: one row per Sentinel watch, the paused ones too. `red` is a live watch that
/// trips or errors (the page's `tripped`), `quarantined` one whose red its owner has taken on.
impl Row for WatchRow {
    const COLUMNS: &'static [&'static str] = &[
        "watch",
        "state",
        "severity",
        "system",
        "checks",
        "quarantine",
    ];
    const STATES: &'static [&'static str] = &["all", "red", "quarantined", "paused"];
    const FACETS: &'static [&'static str] = &["state", "severity", "system"];
    const LEAD: &'static str = "watch";
    const GLANCE: &'static [&'static str] = &["state", "severity", "system"];
    const TONES: &'static [(&'static str, Level)] = &[
        ("red", Level::Bad),
        ("quarantined", Level::Warn),
        ("paused", Level::Warn),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "watch" => cell(&self.watch),
            "state" => cell(&self.state),
            "severity" => cell(&self.severity),
            "system" => cell(&self.system),
            "checks" => cell(self.what.full()),
            "quarantine" => self
                .quarantine
                .as_ref()
                .map_or(Val::None, |q| cell(&q.until)),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "red" => !self.paused && matches!(self.state.as_str(), "TRIP" | "ERROR"),
            "quarantined" => self.quarantine.is_some(),
            "paused" => self.paused,
            _ => false,
        }
    }

    fn text(&self) -> String {
        let q = self.quarantine.as_ref();
        [
            self.watch.as_str(),
            &self.severity,
            &self.system,
            self.what.full(),
            q.map_or("", |q| q.owner.as_str()),
            q.map_or("", |q| q.why.full()),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// Settings' Recent changes: one row per set, end or refusal in the every-key history. The chips
/// are the op, and `when` sorts by the epoch second it names, not the `Tue 10:00` it shows.
impl Row for Event {
    const COLUMNS: &'static [&'static str] = &["when", "setting", "by", "what"];
    const STATES: &'static [&'static str] = &["all", "set", "end", "refused"];
    const FACETS: &'static [&'static str] = &["setting", "by"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "setting";
    const GLANCE: &'static [&'static str] = &["when", "by", "what"];
    const TONES: &'static [(&'static str, Level)] = &[("refused", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => cell(&self.at),
            "setting" => cell(&self.key),
            "by" => cell(&self.by),
            "what" => cell(self.what.full()),
            _ => Val::None,
        }
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "when" => Val::from(Some(self.when as f64)),
            col => self.val(col),
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.op == state
    }
}

/// A project's columns both switch tables share: `project` is `profile/name`, so the profile is
/// in its cell and its search.
fn project_val(r: &ProjectRow, col: &str) -> Option<Val> {
    Some(match col {
        "project" => Val::Text(r.label()),
        "stage" => cell(&r.stage),
        _ => return None,
    })
}

/// Flow's intake link: each board's intake and inbox switch. `paused` takes no new agent row,
/// `inbox off` leaves its inbox lines waiting for inbox-triage.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct IntakeSwitches(pub ProjectRow);

impl Row for IntakeSwitches {
    const COLUMNS: &'static [&'static str] = &["project", "intake", "inbox"];
    const STATES: &'static [&'static str] = &["all", "paused", "inbox off"];
    const FACETS: &'static [&'static str] = &["intake", "inbox"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["intake", "inbox"];
    const TONES: &'static [(&'static str, Level)] =
        &[("paused", Level::Warn), ("inbox off", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        let r = &self.0;
        project_val(r, col).unwrap_or_else(|| match col {
            "intake" => cell(&r.intake),
            "inbox" => cell(&r.inbox),
            _ => Val::None,
        })
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "paused" => self.0.intake == "paused",
            "inbox off" => self.0.inbox == "off",
            _ => false,
        }
    }
}

/// Flow's dispatch link: each project's dispatch switch, share and focus. `capped` is a project
/// with a share, `focus` one whose release windows run as sprints.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct DispatchSwitches(pub ProjectRow);

impl Row for DispatchSwitches {
    const COLUMNS: &'static [&'static str] = &["project", "stage", "dispatch", "share", "focus"];
    const STATES: &'static [&'static str] = &["all", "off", "core", "backfill", "capped", "focus"];
    const FACETS: &'static [&'static str] = &["stage", "dispatch", "focus"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["stage"];
    const TONES: &'static [(&'static str, Level)] = &[
        ("off", Level::Warn),
        ("core", Level::Warn),
        ("backfill", Level::Warn),
    ];

    fn val(&self, col: &str) -> Val {
        let r = &self.0;
        project_val(r, col).unwrap_or_else(|| match col {
            "dispatch" => cell(&r.dispatch),
            "share" => r.share.map(f64::from).into(),
            "focus" => cell(&r.prio),
            _ => Val::None,
        })
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "off" | "core" | "backfill" => self.0.dispatch == state,
            "capped" => self.0.share.is_some(),
            "focus" => self.0.prio == "focus",
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
