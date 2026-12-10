//! The release windows the board feed carries and the Sprints table drawn from them.

use serde::{Deserialize, Serialize};

/// One focus window as the feed carries it: its counts and cut for a reader that sorts or
/// colours, and `line`, the words notes-cli's one formatter wrote and every surface shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SprintLine {
    pub profile: String,
    pub project: String,
    pub version: String,
    pub done: usize,
    pub committed: usize,
    /// The window's due day, `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The cut moment, `YYYY-MM-DDTHH:MM`: the cut row naming the project, else the sprint lock's cut.
    pub cut: Option<String>,
    /// `none`, `held`, `queued`, `building` or `built`.
    pub build: String,
    /// What the last cut carried into the window.
    pub carried: Option<usize>,
    pub line: String,
    /// The day the window opened, `YYYY-MM-DD`.
    pub opened: String,
    /// When a sprint lock was taken, `YYYY-MM-DDTHH:MM`; absent for a window recorded at a cut.
    pub locked: Option<String>,
    /// The next version's sprint, locked while the open one runs: it has not started.
    pub queued: bool,
    /// When a queued sprint starts, `YYYY-MM-DDTHH:MM`: the cut of the window before it.
    pub start: Option<String>,
    /// The weight of the tasks still open or in progress.
    pub remaining_weight: u32,
    /// The project's shipped weight per hour over the last 7 days; 0.0 with no history.
    pub rate_per_hour: f64,
}

/// A sprint row's times, in the words every surface shows ([`SprintLine::times`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SprintTimes {
    /// A queued sprint's start `MM-DD HH:MM`, else the lock moment, else the day it opened `MM-DD`.
    pub started: String,
    /// The cut `MM-DD HH:MM`, else the due day `MM-DD`, else `-`.
    pub cut: String,
    /// Until the cut: `49m`, `3h 20m`, `2d`, `over` once it passed, `-` with no cut; `queued`
    /// for a sprint that has not started.
    pub left: String,
    /// When the open weight lands at the 7-day rate, from now or a queued sprint's start when
    /// later: `~15:40` today, `~11-20 09:00` later, `done` with nothing open,
    /// [`crate::reading::NO_DATA`] with no rate.
    pub finish: String,
    /// The projected finish falls after the cut.
    pub late: bool,
}

/// One row of the Sprints table: a release window with its times worked out at one moment, its
/// version linking to the window's page. Built by [`Feed::sprint_rows`]; both surfaces draw it as it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SprintRow {
    pub profile: String,
    pub project: String,
    pub version: String,
    #[serde(flatten)]
    pub times: SprintTimes,
    /// `<done>/<committed>`.
    pub done: String,
    /// `none`, `held`, `queued`, `building` or `built`.
    pub build: String,
    /// The next version's sprint, locked while the open one runs: it has not started.
    pub queued: bool,
}

impl crate::table::Row for SprintRow {
    const COLUMNS: &'static [&'static str] = &[
        "project", "version", "started", "cut", "left", "done", "finish", "build",
    ];
    /// Open and queued split the windows a project's Sprint tab used to draw as two tables.
    const STATES: &'static [&'static str] = &["all", "open", "queued", "late"];
    const FACETS: &'static [&'static str] = &["project", "build"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["left", "done", "finish"];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match col {
            "project" => Val::Text(self.project.clone()),
            "version" => Val::Text(self.version.clone()),
            "started" => Val::Text(self.times.started.clone()),
            "cut" => Val::Text(self.times.cut.clone()),
            "left" => Val::Text(self.times.left.clone()),
            "done" => Val::Text(self.done.clone()),
            "finish" => Val::Text(self.times.finish.clone()),
            "build" => Val::Text(self.build.clone()),
            _ => Val::None,
        }
    }
    /// A version sorts by its release number, so v0.10 comes after v0.9.
    fn rank(&self, col: &str) -> crate::table::Val {
        match col {
            "version" => crate::table::Val::Text(super::release_order(&self.version)),
            _ => self.val(col),
        }
    }
    fn in_state(&self, s: &str) -> bool {
        match s {
            "open" => !self.queued,
            "queued" => self.queued,
            "late" => self.times.late,
            _ => false,
        }
    }
    /// The window opens on its own page, from either surface.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        let key = format!("{}/{}", self.profile, self.project);
        match col {
            "version" => Some(Link::to(Kind::Sprint, format!("{key}/{}", self.version))),
            "project" => Some(Link::to(Kind::Project, key)),
            _ => None,
        }
    }
}

/// The Sprints table's column heads, the same words on both surfaces: FINISH names the rate it
/// projects from (dashboards.md: an ETA names its window). The window is notes-cli
/// `project_tasks::BUDGET_WINDOW_DAYS`; change this head with it.
pub const SPRINT_HEADS: [(&str, &str); 8] = [
    ("project", "PROJECT"),
    ("version", "VERSION"),
    ("started", "STARTED"),
    ("cut", "CUT"),
    ("left", "LEFT"),
    ("done", "DONE"),
    ("finish", "FINISH (7d rate)"),
    ("build", "BUILD"),
];

/// `MM-DD HH:MM` of a `YYYY-MM-DDTHH:MM`.
fn short_moment(m: &chrono::NaiveDateTime) -> String {
    m.format("%m-%d %H:%M").to_string()
}

fn parse_moment(s: Option<&str>) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(s?, "%Y-%m-%dT%H:%M").ok()
}

impl SprintLine {
    /// The moment the sprint ends: its cut, else the end of its due day.
    pub(super) fn end(&self) -> Option<chrono::NaiveDateTime> {
        parse_moment(self.cut.as_deref()).or_else(|| {
            let due = chrono::NaiveDate::parse_from_str(self.due.as_deref()?, "%Y-%m-%d").ok()?;
            (due + chrono::Duration::days(1)).and_hms_opt(0, 0, 0)
        })
    }

    /// Its start, cut, time left and projected finish at `now`: the one place either surface
    /// reads them. The finish is an estimate: the open weight over the project's 7-day shipped
    /// rate, and no estimate at all when that rate is 0.
    pub fn times(&self, now: chrono::NaiveDateTime) -> SprintTimes {
        let start = parse_moment(self.start.as_deref());
        let started = start
            .or_else(|| parse_moment(self.locked.as_deref()))
            .map(|m| short_moment(&m))
            .unwrap_or_else(|| match self.opened.as_str() {
                "" => "-".to_string(),
                d => crate::text::short_day(d).to_string(),
            });
        let end = self.end();
        let cut = match (parse_moment(self.cut.as_deref()), self.due.as_deref()) {
            (Some(c), _) => short_moment(&c),
            (None, Some(d)) => crate::text::short_day(d).to_string(),
            (None, None) => "-".to_string(),
        };
        let left = end.map_or_else(
            || "-".to_string(),
            |e| match (e - now).num_minutes() {
                _ if self.queued => "queued".to_string(),
                _ if e <= now => "over".to_string(),
                0 => "<1m".to_string(),
                m if m < 60 => format!("{m}m"),
                m if m < 48 * 60 => format!("{}h {}m", m / 60, m % 60),
                m => format!("{}d", m / (24 * 60)),
            },
        );
        let finish_at = (self.remaining_weight > 0 && self.rate_per_hour > 0.0).then(|| {
            let mins = (f64::from(self.remaining_weight) / self.rate_per_hour * 60.0).ceil();
            let from = start.filter(|s| self.queued && *s > now).unwrap_or(now);
            from + chrono::Duration::minutes(mins.min(1e7) as i64)
        });
        let finish = match finish_at {
            // A feed from a notes that predates the weights reads 0 weight with rows still open:
            // no data, never done.
            _ if self.done >= self.committed => "done".to_string(),
            None => crate::reading::NO_DATA.to_string(),
            Some(f) if f.date() == now.date() => format!("~{}", f.format("%H:%M")),
            Some(f) => format!("~{}", short_moment(&f)),
        };
        SprintTimes {
            started,
            cut,
            left,
            finish,
            late: matches!((finish_at, end), (Some(f), Some(e)) if f > e),
        }
    }
}
