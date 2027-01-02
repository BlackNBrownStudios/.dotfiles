//! The Releases tab's lists as shared tables (docs/dashboards.md rule 7): an app's channels,
//! release history, builds, incidents and flags, a release's cuts, and a version's rows, apps and
//! cuts. Each is a [`Row`], so agent-web filters, sorts and pages it like every other table and
//! the page only draws (static/releases.js).

use serde::Serialize;

use crate::app_flags::{self, Item};
use crate::app_status::Incident;
use crate::release_graph::Shipment;
use crate::release_page::Cut;
use crate::releases::{self, AppBuild, Release};
use crate::table::{phone_table, PhoneTable, Row, Sum, Val};
use crate::version_page::{self, AppRelease};

/// The Releases lists' phone layouts; table::phone_tables lists them with every other table's.
pub(crate) fn phone_tables() -> [PhoneTable; 8] {
    [
        phone_table::<Release>(),
        phone_table::<Shipment>(),
        phone_table::<AppBuild>(),
        phone_table::<Flag<'static>>(),
        phone_table::<Cut>(),
        phone_table::<version_page::Row>(),
        phone_table::<AppRelease>(),
        phone_table::<Incident>(),
    ]
}

/// One app's channel: its versions on both sides and the collector's word.
impl Row for Release {
    const COLUMNS: &'static [&'static str] =
        &["channel", "id", "live", "pinned", "status", "where"];
    const STATES: &'static [&'static str] = &["all", "attention", "ok"];
    const FACETS: &'static [&'static str] = &["channel", "status"];
    const KEY: &'static [&'static str] = &["channel", "id"];
    const LEAD: &'static str = "channel";
    const GLANCE: &'static [&'static str] = &["live", "status", "where"];
    const STATUS: &'static str = "status";

    fn val(&self, col: &str) -> Val {
        match col {
            "channel" => Val::word(&self.channel),
            "id" => Val::word(&self.id),
            "live" => Val::word(self.live_text.full()),
            "pinned" => Val::word(self.pinned_text.full()),
            "status" => Val::word(self.status_text.full()),
            "where" => Val::word(self.location.as_deref().unwrap_or("")),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "attention" => !self.status_level.calm(),
            "ok" => self.status_level.calm(),
            _ => true,
        }
    }

    /// `status` sorts worst first, as the Apps table's does.
    fn rank(&self, col: &str) -> Val {
        match col {
            "status" => Val::Num(-(releases::rank(&self.status) as f64)),
            _ => self.val(col),
        }
    }
}

/// One release of an app's history: when it was tagged and what it reached.
impl Row for Shipment {
    const COLUMNS: &'static [&'static str] = &["tag", "at", "prev", "reached", "prs", "rows"];
    const STATES: &'static [&'static str] = &["all", "reached", "not reached"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["tag"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "tag";
    const GLANCE: &'static [&'static str] = &["at", "reached"];

    fn val(&self, col: &str) -> Val {
        match col {
            "tag" => Val::word(&self.tag),
            "at" => Val::word(self.at_text.full()),
            "prev" => Val::word(self.prev_text.full()),
            "reached" => Val::word(self.reached_text.full()),
            "prs" => Val::word(self.prs_text.full()),
            "rows" => Val::word(self.rows_text.full()),
            _ => Val::None,
        }
    }

    /// `reached:prod` matches a release that reached any prod channel.
    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "reached" if !self.reached.is_empty() => {
                self.reached.iter().map(|r| Val::word(&r.channel)).collect()
            }
            c => vec![self.val(c)],
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "reached" => !self.reached.is_empty(),
            "not reached" => self.reached.is_empty(),
            _ => true,
        }
    }

    /// Newest first by when it was tagged, not by the words that say it.
    fn rank(&self, col: &str) -> Val {
        match col {
            "at" => self.at.map(|a| a as f64).into(),
            _ => self.val(col),
        }
    }
}

/// One build run joined to an app's tag.
impl Row for AppBuild {
    const COLUMNS: &'static [&'static str] = &["tag", "workflow", "state", "started", "ended"];
    const STATES: &'static [&'static str] = &["all", "running", "failed"];
    const FACETS: &'static [&'static str] = &["workflow", "state"];
    const KEY: &'static [&'static str] = &["tag", "workflow", "started"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "tag";
    const GLANCE: &'static [&'static str] = &["state", "started"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "tag" => Val::word(&self.tag),
            "workflow" => Val::word(&self.workflow),
            "state" => Val::word(&self.state),
            "started" => Val::word(self.started_text.full()),
            "ended" => Val::word(self.ended_text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "running" => self.live,
            "failed" => self.level == releases::Level::Bad,
            _ => true,
        }
    }

    /// Times sort by their seconds; a live run has no end, so it sorts with the unfinished.
    fn rank(&self, col: &str) -> Val {
        match col {
            "started" => Val::Num(self.started as f64),
            "ended" => self.ended.map(|e| e as f64).into(),
            _ => self.val(col),
        }
    }
}

/// One flag of one app's flag file: Releases > Flags lists every app's in one table.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Flag<'a> {
    pub app: &'a str,
    #[serde(flatten)]
    pub item: &'a Item,
}

/// Every flag of a flags read, app by app in the read's order.
pub fn flags(p: &app_flags::Page) -> Vec<Flag<'_>> {
    p.apps
        .iter()
        .flat_map(|a| a.items.iter().map(move |item| Flag { app: &a.app, item }))
        .collect()
}

impl Row for Flag<'_> {
    const COLUMNS: &'static [&'static str] = &["app", "name", "value", "gates"];
    /// `by pr` is a flag the page cannot flip (its value is not a yes or no).
    const STATES: &'static [&'static str] = &["all", "on", "off", "by pr"];
    const FACETS: &'static [&'static str] = &["app"];
    const KEY: &'static [&'static str] = &["app", "name"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["value"];

    fn val(&self, col: &str) -> Val {
        match col {
            "app" => Val::word(self.app),
            "name" => Val::word(&self.item.flag),
            "value" => Val::word(&self.item.setting),
            "gates" => Val::word(self.item.gates.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "on" => self.item.on == Some(true),
            "off" => self.item.on == Some(false),
            "by pr" => self.item.on.is_none(),
            _ => true,
        }
    }
}

/// One cut of a version: its state, each workflow's result and time, and its wall time. A
/// release's page lists one app's; a version's page every app's, with the app column.
impl Row for Cut {
    const COLUMNS: &'static [&'static str] = &[
        "app", "tag", "at", "state", "runs", "wall", "wait", "reached", "prs",
    ];
    /// Every word `release_page::worst` gives a cut, so each cut sits under one chip.
    const STATES: &'static [&'static str] = &[
        "all", "red", "running", "queued", "green", "other", "no runs",
    ];
    const FACETS: &'static [&'static str] = &["app", "state"];
    const KEY: &'static [&'static str] = &["app", "tag"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "tag";
    const GLANCE: &'static [&'static str] = &["at", "state", "wall"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "app" => Val::word(&self.app),
            "tag" => Val::word(&self.tag),
            "at" => Val::word(self.at_text.full()),
            "state" => Val::word(&self.state),
            "runs" => Val::word(&self.states.join(" ")),
            "wall" => Val::word(self.wall_text.full()),
            "wait" => Val::word(self.wait_text.full()),
            "reached" => Val::word(self.reached_text.full()),
            "prs" => Val::word(self.prs_text.full()),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state
    }

    /// Times sort by their seconds, newest tag first by when it was tagged.
    fn rank(&self, col: &str) -> Val {
        match col {
            "at" => self.at.map(|a| a as f64).into(),
            "wall" => self.wall.map(|w| w as f64).into(),
            "wait" => self.wait.map(|w| w as f64).into(),
            _ => self.val(col),
        }
    }
}

/// One board row aimed at a version: who works it and its PRs.
impl Row for version_page::Row {
    const COLUMNS: &'static [&'static str] =
        &["id", "title", "state", "priority", "assignee", "prs"];
    const STATES: &'static [&'static str] = &["all", "open", "doing", "done", "dropped"];
    const FACETS: &'static [&'static str] = &["state", "priority", "assignee"];
    const KEY: &'static [&'static str] = &["id"];
    const HIDE_EMPTY: bool = true;
    const PIN: &'static str = "id";
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["id", "state", "assignee"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "id" => Val::word(&self.id),
            "title" => Val::word(self.title.full()),
            "state" => Val::word(&self.state),
            "priority" => Val::word(&self.priority),
            "assignee" => Val::word(&self.assignee),
            "prs" => Val::word(
                &self
                    .prs
                    .iter()
                    .map(|p| p.pr_ref.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state == state
    }
}

/// One app's cut of a version.
impl Row for AppRelease {
    const COLUMNS: &'static [&'static str] = &["app", "tag", "state", "reached", "fixing", "cuts"];
    const STATES: &'static [&'static str] = &["all", "attention", "ok"];
    const FACETS: &'static [&'static str] = &["state"];
    const KEY: &'static [&'static str] = &["app"];
    const SUMS: &'static [(&'static str, Sum)] = &[("cuts", Sum::Count)];
    const LEAD: &'static str = "app";
    const GLANCE: &'static [&'static str] = &["tag", "state"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        match col {
            "app" => Val::word(&self.app),
            "tag" => Val::word(&self.tag),
            "state" => Val::word(&self.state),
            "reached" => Val::word(self.reached_text.full()),
            "fixing" => Val::word(&self.fixers),
            "cuts" => Val::Num(self.cuts() as f64),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "attention" => !self.level.calm(),
            "ok" => self.level.calm(),
            _ => true,
        }
    }
}

/// One incident of an app's checks in the last 7 days.
impl Row for Incident {
    const COLUMNS: &'static [&'static str] = &["check", "from", "to", "fails"];
    const STATES: &'static [&'static str] = &["all", "ongoing", "ended"];
    const FACETS: &'static [&'static str] = &["check"];
    const KEY: &'static [&'static str] = &["check", "from"];
    const SUMS: &'static [(&'static str, Sum)] = &[("fails", Sum::Count)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "check";
    const GLANCE: &'static [&'static str] = &["from", "to"];
    const STATUS: &'static str = "to";

    fn val(&self, col: &str) -> Val {
        match col {
            "check" => Val::word(&self.check_name),
            "from" => Val::Num(self.from as f64),
            "to" => self.to.map(|t| t as f64).into(),
            "fails" => Val::Num(self.fails as f64),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "ongoing" => self.to.is_none(),
            "ended" => self.to.is_some(),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_graph::Reached;
    use crate::releases::Level;
    use crate::table::View;

    fn kept<R: Row>(rows: &[R], q: &str, s: &str) -> usize {
        View::new::<R>(q, s, "", "").summary(rows).0.len()
    }

    fn channel(channel: &str, status: &str, level: Level) -> Release {
        Release {
            channel: channel.into(),
            id: format!("{channel}-1"),
            status: status.into(),
            status_text: crate::display::Shown::chip(status),
            status_level: level,
            ..Default::default()
        }
    }

    #[test]
    fn channels_filter_by_channel_and_status_and_chip_on_attention() {
        let rows = vec![
            channel("prod", "drift", Level::Bad),
            channel("beta", "ok", Level::Ok),
        ];
        assert_eq!(kept(&rows, "channel:prod", ""), 1);
        assert_eq!(kept(&rows, "status:drift", ""), 1);
        assert_eq!(kept(&rows, "", "attention"), 1);
        assert_eq!(kept(&rows, "beta-1", ""), 1, "a bare word searches the id");
        let v = View::new::<Release>("", "", "status", "desc");
        assert_eq!(v.summary(&rows).0[0].channel, "prod", "worst status first");
    }

    #[test]
    fn history_matches_a_reached_channel_and_sorts_by_when() {
        let tag = |t: &str, at: i64, reached: &[&str]| Shipment {
            tag: t.into(),
            at: Some(at),
            reached: reached
                .iter()
                .map(|c| Reached {
                    channel: c.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let rows = vec![tag("v1", 100, &["prod"]), tag("v2", 200, &[])];
        assert_eq!(kept(&rows, "reached:prod", ""), 1);
        assert_eq!(kept(&rows, "", "not reached"), 1);
        let v = View::new::<Shipment>("", "", "at", "desc");
        assert_eq!(v.summary(&rows).0[0].tag, "v2");
    }

    #[test]
    fn flags_list_every_app_and_chip_on_what_a_flip_can_change() {
        let item = |n: &str, on: Option<bool>| Item {
            flag: n.into(),
            on,
            ..Default::default()
        };
        let page = app_flags::Page {
            apps: vec![
                app_flags::App {
                    app: "site".into(),
                    items: vec![item("SIGNUPS", Some(true)), item("PLAN", None)],
                    ..Default::default()
                },
                app_flags::App {
                    app: "game".into(),
                    items: vec![item("PVP", Some(false))],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let rows = flags(&page);
        assert_eq!(rows.len(), 3);
        assert_eq!(kept(&rows, "app:site", ""), 2);
        assert_eq!(kept(&rows, "", "by pr"), 1);
        assert_eq!(kept(&rows, "pvp", ""), 1);
        let v = serde_json::to_value(&rows[0]).unwrap();
        assert_eq!(
            (v["app"].as_str(), v["name"].as_str()),
            (Some("site"), Some("SIGNUPS"))
        );
    }

    #[test]
    fn builds_sort_by_time_and_facet_on_the_state_word() {
        let build = |tag: &str, started: i64, took: &str| AppBuild {
            tag: tag.into(),
            state: "in progress".into(),
            state_text: crate::display::Shown::note(&format!("in progress {took}")),
            started,
            started_text: crate::display::Shown::note(if started < 100 {
                "12-30 10:00"
            } else {
                "01-02 10:00"
            }),
            live: true,
            ..Default::default()
        };
        let rows = vec![build("new", 200, "3m"), build("old", 50, "12m")];
        assert_eq!(
            kept(&rows, "state:=\"in progress\"", ""),
            2,
            "the elapsed time is not in the facet"
        );
        let v = View::new::<AppBuild>("", "", "started", "asc");
        assert_eq!(
            v.summary(&rows).0[0].tag,
            "old",
            "by seconds, not by the MM-DD text"
        );
    }

    #[test]
    fn cuts_chip_on_their_state_and_filter_by_app() {
        let cut = |app: &str, state: &str, wall: i64| Cut {
            app: app.into(),
            tag: format!("{app}-v1"),
            state: state.into(),
            wall: Some(wall),
            ..Default::default()
        };
        let rows = vec![cut("game", "red", 60), cut("site", "green", 30)];
        assert_eq!(kept(&rows, "", "red"), 1);
        assert_eq!(kept(&rows, "app:site", ""), 1);
        let v = View::new::<Cut>("", "", "wall", "asc");
        assert_eq!(v.summary(&rows).0[0].tag, "site-v1", "shortest wall first");
        let mut waits = rows.clone();
        waits[0].wait = Some(180);
        waits[1].wait = Some(720);
        let v = View::new::<Cut>("", "", "wait", "asc");
        assert_eq!(
            v.summary(&waits).0[0].tag,
            "game-v1",
            "3m before 12m, by seconds"
        );
    }

    #[test]
    fn version_rows_chip_on_their_state_and_apps_on_attention() {
        let row = |id: &str, state: &str| version_page::Row {
            id: id.into(),
            state: state.into(),
            ..Default::default()
        };
        let rows = vec![row("ar-1", "done"), row("ar-2", "open")];
        assert_eq!(kept(&rows, "", "open"), 1);
        assert_eq!(kept(&rows, "id:=ar-1", ""), 1);
        let apps = vec![
            AppRelease {
                app: "game".into(),
                level: Level::Bad,
                ..Default::default()
            },
            AppRelease {
                app: "site".into(),
                ..Default::default()
            },
        ];
        assert_eq!(kept(&apps, "", "attention"), 1);
    }

    #[test]
    fn incidents_chip_on_ongoing_and_search_their_check() {
        let inc = |check: &str, to: Option<i64>| Incident {
            check_name: check.into(),
            from: 10,
            to,
            fails: 3,
        };
        let rows = vec![inc("home", None), inc("api", Some(20))];
        assert_eq!(kept(&rows, "", "ongoing"), 1);
        assert_eq!(kept(&rows, "check:api", ""), 1);
        assert_eq!(kept(&rows, "hom", ""), 1);
    }
}
