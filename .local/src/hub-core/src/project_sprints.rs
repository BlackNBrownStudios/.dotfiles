//! The sprint history both surfaces draw under a project's Sprint inner tab and Projects'
//! Sprints inner tab (docs/dashboards.md, "Hub layout"): the scored windows of one project and
//! each project's last score. The open and queued windows are `tasks::SprintRow`s
//! ([`crate::tasks::Feed::sprint_rows`]); this module is the part a feed does not hold, what
//! `notes projects --sprints <p> --json` lists (one `sprints/vX.Y.Z.md` per window).

use agent_core::board_feed;
use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::projects::Card;
use crate::session_actions::Runner;
use crate::table::{Row, Sum, Val};

/// One scored window as notes-cli lists it (agent-core [`board_feed::Past`]), with its page link.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    #[serde(flatten)]
    pub window: board_feed::Past,
    /// The window's page (`crate::sprint_page::link`), set by the page read that knows the
    /// project's profile; a row of the table links to it.
    #[serde(skip_deserializing)]
    pub link: Option<Link>,
}

impl Past {
    /// The sprint file this window's score is in, under the project's directory.
    pub fn file(&self) -> String {
        format!("sprints/{}.md", self.window.version)
    }

    /// `26/26`, delivered of committed.
    pub fn score(&self) -> String {
        format!("{}/{}", self.window.delivered, self.window.committed)
    }
}

/// A project's scored windows, newest first (notes lists them oldest first).
pub fn past(runner: &dyn Runner, project: &str) -> Result<Vec<Past>, String> {
    if !crate::projects::safe_name(project) {
        return Err(format!("refusing project name {project:?}"));
    }
    let out = runner.run(&[
        "notes".into(),
        "projects".into(),
        "--sprints".into(),
        project.into(),
        "--json".into(),
    ])?;
    let mut v: Vec<Past> =
        serde_json::from_str(&out).map_err(|e| format!("notes projects --sprints --json: {e}"))?;
    v.reverse();
    Ok(v)
}

/// The Past table's columns, `(key, head)`, one per [`Past`] field it shows, in its order: what
/// the TUI's table says and `/api/sprints` sends as `past_heads`.
pub const PAST_HEADS: [(&str, &str); 9] = [
    ("version", "VERSION"),
    ("opened", "OPENED"),
    ("cut", "CUT"),
    ("committed", "COMMITTED"),
    ("delivered", "DELIVERED"),
    ("carried", "CARRIED"),
    ("dropped", "DROPPED"),
    ("interrupted", "INTERRUPTED"),
    ("timing", "TIMING"),
];

/// The Past table on both surfaces: a project's scored windows, newest first, each linking to
/// its page; a chip splits the ones cut on time from the late.
impl Row for Past {
    const COLUMNS: &'static [&'static str] = &[
        "version",
        "opened",
        "cut",
        "committed",
        "delivered",
        "carried",
        "dropped",
        "interrupted",
        "timing",
    ];
    const STATES: &'static [&'static str] = &["all", "on time", "late"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["version"];
    const SUMS: &'static [(&'static str, Sum)] =
        &[("delivered", Sum::Count), ("dropped", Sum::Count)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "version";
    const GLANCE: &'static [&'static str] = &["delivered", "timing"];
    const STATUS: &'static str = "timing";

    fn val(&self, col: &str) -> Val {
        let w = &self.window;
        let opt = |s: &Option<String>| s.as_deref().map_or(Val::None, Val::word);
        let n = |v: usize| Val::Num(v as f64);
        match col {
            "version" => Val::word(&w.version),
            "opened" => opt(&w.opened),
            "cut" => opt(&w.cut),
            "committed" => n(w.committed),
            "delivered" => n(w.delivered),
            "carried" => n(w.carried),
            "dropped" => n(w.dropped),
            "interrupted" => n(w.interrupted),
            "timing" => opt(&w.timing),
            _ => Val::None,
        }
    }
    /// A version sorts by its release number, so v0.10 comes after v0.9.
    fn rank(&self, col: &str) -> Val {
        match col {
            "version" => Val::Text(crate::tasks::release_order(&self.window.version)),
            _ => self.val(col),
        }
    }
    /// The score line is searched too: it is what the window delivered, in words.
    fn text(&self) -> String {
        let w = &self.window;
        [
            w.version.as_str(),
            w.timing.as_deref().unwrap_or(""),
            &w.line,
        ]
        .join("\n")
        .to_lowercase()
    }
    fn in_state(&self, s: &str) -> bool {
        match (s, self.window.timing.as_deref()) {
            ("on time", Some(t)) => t == "on time",
            ("late", Some(t)) => t.starts_with("late"),
            _ => false,
        }
    }
    fn link(&self, col: &str) -> Option<Link> {
        (col == "version").then(|| self.link.clone()).flatten()
    }
}

/// The Last score table's columns, `(key, head)` by [`LastScore`] field: `/api/sprints` sends
/// them as `last_heads` (the TUI's list has no header line).
pub const LAST_HEADS: [(&str, &str); 3] = [
    ("project", "PROJECT"),
    ("version", "VERSION"),
    ("line", "SCORE"),
];

/// One project's last cut score, a row of Projects' Sprints inner tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LastScore {
    pub profile: String,
    pub project: String,
    pub version: String,
    /// The `## Score` line.
    pub line: Shown,
}

/// Projects' Last score table: one row per project with a scored window, its version linking to
/// that window's page and its name to the project.
impl Row for LastScore {
    const COLUMNS: &'static [&'static str] = &["project", "version", "line"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["project", "version"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["version", "line"];

    fn val(&self, col: &str) -> Val {
        match col {
            "project" => Val::word(&self.project),
            "version" => Val::word(&self.version),
            "line" => Val::word(self.line.full()),
            _ => Val::None,
        }
    }
    /// A version sorts by its release number, so v0.10 comes after v0.9.
    fn rank(&self, col: &str) -> Val {
        match col {
            "version" => Val::Text(crate::tasks::release_order(&self.version)),
            _ => self.val(col),
        }
    }
    fn in_state(&self, _: &str) -> bool {
        false
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "version" => Some(crate::sprint_page::link(
                &self.profile,
                &self.project,
                &self.version,
            )),
            "project" => Some(Link::to(
                Kind::Project,
                format!("{}/{}", self.profile, self.project),
            )),
            _ => None,
        }
    }
}

/// Every card's last score, in the cards' order; a card whose last cut had no snapshot has none.
pub fn last_scores(cards: &[Card]) -> Vec<LastScore> {
    cards
        .iter()
        .filter_map(|c| {
            let w = c.last_window.as_ref()?;
            Some(LastScore {
                profile: c.profile.clone(),
                project: c.project.clone(),
                version: w.version.clone(),
                line: Shown::note(&w.line),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::LastWindow;

    struct Says(&'static str);
    impl Runner for Says {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            assert_eq!(
                argv.join(" "),
                "notes projects --sprints game --json",
                "the one CLI the history is read from"
            );
            Ok(self.0.to_string())
        }
    }

    #[test]
    fn the_history_reads_newest_first() {
        let json = r#"[
            {"version":"v0.5.3","opened":"2026-11-01","cut":"2026-11-08","committed":10,"delivered":8,
             "carried":2,"dropped":0,"interrupted":1,"timing":"on time","line":"a"},
            {"version":"v0.5.4","opened":null,"cut":null,"committed":4,"delivered":4,
             "carried":0,"dropped":0,"interrupted":0,"timing":null,"line":"b"}]"#;
        let got = past(&Says(json), "game").unwrap();
        let order: Vec<&str> = got.iter().map(|p| p.window.version.as_str()).collect();
        assert_eq!(order, ["v0.5.4", "v0.5.3"]);
        assert_eq!(got[1].score(), "8/10");
        assert_eq!(got[1].file(), "sprints/v0.5.3.md");
        assert_eq!(got[0].window.timing, None);
    }

    #[test]
    fn a_garbled_read_and_an_unsafe_name_are_errors_never_an_empty_history() {
        assert!(past(&Says("not json"), "game").is_err());
        assert!(past(&Says("[]"), "../x").is_err());
        assert_eq!(past(&Says("[]"), "game").unwrap(), vec![]);
    }

    fn window(version: &str, timing: Option<&str>, line: &str) -> Past {
        Past {
            window: board_feed::Past {
                version: version.into(),
                timing: timing.map(str::to_string),
                line: line.into(),
                ..Default::default()
            },
            link: None,
        }
    }

    #[test]
    fn the_past_table_splits_on_time_from_late_and_finds_a_window_by_its_score() {
        use crate::table::View;
        let rows = [
            window("v0.5.4", Some("late by 2 days"), "4/4 delivered"),
            window("v0.5.3", Some("on time"), "8/10 delivered, 2 carried"),
            window("v0.5.2", None, "3/3 delivered"),
        ];
        let versions = |v: View| -> Vec<String> {
            v.summary(&rows)
                .0
                .iter()
                .map(|p| p.window.version.clone())
                .collect()
        };
        assert_eq!(versions(View::new::<Past>("", "late", "", "")), ["v0.5.4"]);
        assert_eq!(
            versions(View::new::<Past>("", "on time", "", "")),
            ["v0.5.3"]
        );
        assert_eq!(
            versions(View::new::<Past>("version:v0.5.2", "", "", "")),
            ["v0.5.2"]
        );
        assert_eq!(
            versions(View::new::<Past>("carried", "", "", "")),
            ["v0.5.3"]
        );
    }

    #[test]
    fn the_past_table_sorts_versions_by_release_number() {
        use crate::table::View;
        let rows = [window("v0.9.0", None, ""), window("v0.10.0", None, "")];
        let (kept, _) = View::new::<Past>("", "", "version", "asc").summary(&rows);
        let order: Vec<&str> = kept.iter().map(|p| p.window.version.as_str()).collect();
        assert_eq!(order, ["v0.9.0", "v0.10.0"]);
    }

    #[test]
    fn the_last_score_table_finds_a_project_and_links_its_window() {
        use crate::table::View;
        let row = |project: &str| LastScore {
            profile: "bnb".into(),
            project: project.into(),
            version: "v0.5.6".into(),
            line: Shown::note("score"),
        };
        let rows = [row("game"), row("tool")];
        let (kept, table) = View::new::<LastScore>("project:tool", "", "", "").summary(&rows);
        assert_eq!(kept.len(), 1);
        assert_eq!(table.total, 2);
        let (kept, _) = View::new::<LastScore>("game", "", "", "").summary(&rows);
        assert_eq!(kept[0].project, "game", "a bare word finds a project");
        assert!(
            rows[0].link("version").is_some(),
            "a version opens its page"
        );
    }

    #[test]
    fn only_a_card_with_a_score_has_one() {
        let scored = Card {
            profile: "bnb".into(),
            project: "game".into(),
            last_window: Some(LastWindow {
                version: "v0.5.6".into(),
                line: "score".into(),
            }),
            ..Default::default()
        };
        let bare = Card {
            project: "tool".into(),
            ..Default::default()
        };
        let got = last_scores(&[bare, scored]);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].project.as_str(), got[0].version.as_str()),
            ("game", "v0.5.6")
        );
    }
}
