//! The "Red fixes" section on Infra, both surfaces: each red the triage queued as a `red` queue
//! item in the last `DAYS` and whether its fix held, then each merged cleanup item and whether it
//! held. `fleet-bench reds --json` owns the rows and the outcome words (fixed, came back, still
//! red, ...), so this module only types them, splits them into open and settled, orders the open
//! ones worst first and words the summary line.

use crate::display::Shown;
use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::links::{Kind, Link};
use crate::queue::{pr_links, ItemLink};
use crate::session_actions::{self, Runner};
use crate::table::{Row, Val};
use crate::vocab::Level;

/// The window: fleet-bench's own default (`REDS_DAYS`), passed so the summary's "in 7d" is true.
pub const DAYS: u32 = 7;

/// The open outcomes, worst first: a merged fix whose red is back or never went, a cleanup merge a
/// red names now, then no fix, an unmerged PR, and the ones still in hand. An outcome not listed
/// here or in `SETTLED` sorts last among the open ones, so a new word from fleet-bench is never
/// hidden as settled.
pub const OPEN: [&str; 7] = [
    "came back",
    "still red",
    "went red",
    "no fix",
    "needs merge",
    "fixing",
    "queued",
];
/// The outcomes that need nothing: the fix held, its alert fired on while the fix settled, the red cleared itself, the item was dropped, its
/// red is routed to alert (its watch pages the human on a KPI no merge clears), an owner holds it (an
/// `owned:` route's row or a live quarantine's owner), or a cleanup merge held, is inside its hold
/// window, or broke and the red is over.
pub const SETTLED: [&str; 9] = [
    "fixed",
    "lagged",
    "cleared",
    "cancelled",
    "alert route",
    "owned",
    "held",
    "holding",
    "recovered",
];

/// One red queue item, as `fleet-bench reds --json` prints it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Red {
    pub slug: String,
    /// The queue item's project; empty when the item names none.
    #[serde(default)]
    pub project: String,
    /// `<area> <name>` (`watch playground-nightly`), else the item's title: the key alerts and
    /// schedules match a red by, so it is kept as written; sent as `red`.
    #[serde(default, rename = "red")]
    pub red_key: String,
    /// The `cause:` tag: a commit or the fault's key; sent as `cause`.
    #[serde(default, rename = "cause")]
    pub cause_id: Option<String>,
    #[serde(default)]
    pub state: String,
    /// The tmux session working the item (`lab:dotfiles-agent-24`), once one started it.
    #[serde(default)]
    pub session: Option<String>,
    /// When a fix in hand (queued or fixing) is due, epoch seconds: fleet-bench's p90 of the
    /// window's merged fix times after it was queued; none once settled or with too few fixes.
    #[serde(default)]
    pub due: Option<i64>,
    /// When it was queued, the item's stamp; sent as `queued`.
    #[serde(default, rename = "queued")]
    pub filed: Option<String>,
    #[serde(default)]
    pub finished: Option<String>,
    /// As the queue item stores it: `owner/repo#N`, a URL, or a bare number.
    #[serde(default, deserialize_with = "text")]
    pub pr: Option<String>,
    /// The merge commit, once merged.
    #[serde(default, deserialize_with = "text")]
    pub merged: Option<String>,
    /// Minutes from queued to finished, for a merged fix.
    #[serde(default)]
    pub fix_min: Option<i64>,
    /// fleet-bench's word for where the fix stands (`OPEN`, `SETTLED`); sent as `outcome`.
    #[serde(rename = "outcome")]
    pub result: String,
    /// Where the PR opens, when `pr` says enough to build it; filled here, never read.
    #[serde(default, skip_deserializing)]
    pub pr_url: Option<String>,
    /// The hue of `outcome`, judged here for both surfaces; filled by `split`, never read.
    #[serde(default, skip_deserializing)]
    pub level: Level,
    /// The board row the fix works as, its id alone (`ar-5133`): the ticket. None when the item
    /// names no row.
    #[serde(default, rename = "row", deserialize_with = "text")]
    pub row_id: Option<String>,
    /// What the fix names, each to its one page ([`Red::links`]); filled here, never read.
    #[serde(default, skip_deserializing)]
    pub links: Vec<ItemLink>,
}

/// A queue field that is a string, a number or null, as text.
fn text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) if s.is_empty() => None,
        serde_json::Value::String(s) => Some(s),
        v => Some(v.to_string()),
    })
}

/// A GitHub PR page's checks tab, where its CI runs are listed. None for any other forge, whose
/// PR page is the only link a row has until the PR store carries its runs.
pub fn checks_url(pr_url: &str) -> Option<String> {
    let url = pr_url.trim_end_matches('/');
    (url.starts_with("https://github.com/") && url.contains("/pull/"))
        .then(|| format!("{url}/checks"))
}

/// A PR as a link: a URL as it is, `owner/repo#N` on GitHub, anything else (a bare number, a
/// list) none, since it names no repo.
pub fn pr_url(pr: &str) -> Option<String> {
    let pr = pr.trim();
    if pr.starts_with("https://") || pr.starts_with("http://") {
        return Some(pr.to_string());
    }
    let (repo, n) = pr.split_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    let word = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (word(owner) && word(name) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .then(|| format!("https://github.com/{owner}/{name}/pull/{n}"))
}

impl Red {
    /// The outcome's hue: broken (came back, still red, no fix) is red, a fix waiting on a merge
    /// is amber, one in hand (queued, fixing) is grey, a settled one green.
    pub fn outcome_level(&self) -> Level {
        match self.result.as_str() {
            "came back" | "still red" | "no fix" => Level::Bad,
            "needs merge" => Level::Warn,
            "queued" | "fixing" => Level::Neutral,
            _ => Level::Ok,
        }
    }

    /// True while the red needs something: anything but fixed, cleared or cancelled.
    pub fn open(&self) -> bool {
        !SETTLED.contains(&self.result.as_str())
    }

    /// When the fix was queued, as epoch seconds.
    pub fn queued_at(&self) -> Option<i64> {
        self.filed.as_deref().and_then(crate::fleet::ts)
    }

    /// When the fix item finished, as epoch seconds; none while it is open.
    pub fn finished_at(&self) -> Option<i64> {
        self.finished.as_deref().and_then(crate::fleet::ts)
    }

    /// How long ago it was queued, as `agent_core::fmt::age` words; `-` when the time does not parse.
    pub fn age(&self, now: i64) -> String {
        self.queued_at()
            .map_or("-".into(), |t| agent_core::fmt::age(now - t))
    }

    /// What the fix names, each to its one page, in the order both surfaces list them: its board
    /// row (the ticket), its queue item (the run), its session, then each PR and its CI runs.
    pub fn links(&self) -> Vec<ItemLink> {
        let mut out = vec![];
        let mut add = |what, text: &str, link| out.push(ItemLink::new(what, text, link));
        if let Some(id) = self.row_id.as_deref().filter(|r| !r.is_empty()) {
            add("row", id, Link::to(Kind::Row, id));
        }
        if !self.slug.is_empty() {
            add("item", &self.slug, Link::to(Kind::Queue, self.slug.clone()));
        }
        // A session page is found by the item it worked (`session_page::find`), live or ended.
        if let Some(s) = self.session.as_deref().filter(|s| !s.is_empty()) {
            add("session", s, Link::to(Kind::Session, self.slug.clone()));
        }
        let prs = self.pr.as_deref().unwrap_or("");
        out.extend(pr_links(
            prs.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|w| !w.is_empty()),
        ));
        out
    }

    fn rank(&self) -> usize {
        OPEN.iter()
            .position(|o| *o == self.result)
            .unwrap_or(OPEN.len())
    }
}

/// Alerts' Fixes on the shared table, over the open fixes then the settled (`Reds::rows`). It opens
/// on the open ones, worst first; `settled` and `all` are a chip away.
impl Row for Red {
    const COLUMNS: &'static [&'static str] = &["outcome", "row", "red", "project", "queued"];
    const STATES: &'static [&'static str] = &["open", "settled", "all"];
    const FACETS: &'static [&'static str] = &["outcome", "project"];
    const KEY: &'static [&'static str] = &["row", "red"];
    const LEAD: &'static str = "red";
    const GLANCE: &'static [&'static str] = &["outcome", "queued"];
    const STATUS: &'static str = "outcome";

    fn val(&self, col: &str) -> Val {
        match col {
            "outcome" => Val::word(&self.result),
            "row" => Val::word(self.row_id.as_deref().unwrap_or("")),
            "red" => Val::word(&self.red_key),
            "project" => Val::word(&self.project),
            "queued" => self.queued_at().map_or(Val::None, |t| Val::Num(t as f64)),
            _ => Val::None,
        }
    }

    fn in_default(&self) -> bool {
        self.open()
    }

    fn in_state(&self, state: &str) -> bool {
        match state {
            "settled" => !self.open(),
            _ => true,
        }
    }

    /// The outcome sorts worst first (`OPEN`'s order, then the settled ones), not by spelling.
    fn rank(&self, col: &str) -> Val {
        match col {
            "outcome" => Val::Num(
                SETTLED
                    .iter()
                    .position(|o| *o == self.result)
                    .map_or(self.rank(), |i| OPEN.len() + 1 + i) as f64,
            ),
            c => self.val(c),
        }
    }

    fn text(&self) -> String {
        [
            &self.red_key,
            &self.project,
            &self.result,
            &self.slug,
            self.row_id.as_deref().unwrap_or(""),
            self.pr.as_deref().unwrap_or(""),
            self.cause_id.as_deref().unwrap_or(""),
        ]
        .join("\n")
        .to_lowercase()
    }
}

/// The rows split for the section: the open ones worst first (oldest first within an outcome),
/// the settled ones newest first, and the one-line summary both surfaces print.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reds {
    pub open: Vec<Red>,
    pub settled: Vec<Red>,
    pub summary: crate::display::Shown,
}

impl Reds {
    /// Every fix, the open ones then the settled, each in its order: the rows Alerts' Fixes table
    /// views.
    pub fn rows(&self) -> impl Iterator<Item = &Red> {
        self.open.iter().chain(&self.settled)
    }
}

fn argv() -> Vec<String> {
    session_actions::argv(&["fleet-bench", "reds", "--json", "--days", &DAYS.to_string()])
}

/// `fleet-bench reds --json --days DAYS`, split. A failed run or a line that is not a row is an
/// error, never an empty (green-looking) list. The error is worded here, once, as
/// `fleet-bench reds: <why>`, and every surface shows it as it is.
pub fn read(runner: &dyn Runner) -> Result<Reds, String> {
    rows(runner).map(split)
}

/// `read`'s rows as fleet-bench printed them, before `split` fills and orders them: what a
/// cache keeps, since they write and read back the same (agent-web keeps them across a restart).
pub fn rows(runner: &dyn Runner) -> Result<Vec<Red>, String> {
    let out = runner.run(&argv()).map_err(|e| failed(&e))?;
    out.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Red>(l).map_err(|e| failed(&format!("--json: {e}"))))
        .collect()
}

/// The source every `read` error opens with: a card that is not Alerts tells the red by it.
pub const SOURCE: &str = "fleet-bench reds";

/// `fleet-bench reds: <why>`. Each line of fleet-bench's stderr opens with its own name and the
/// verb (`say`: `fleet-bench: reds: ...`), which are cut so the source is said once, and its lines
/// join on `; `: Alerts read `fleet-bench reds: fleet-bench: reds: cannot read the queue`.
fn failed(e: &str) -> String {
    let why: Vec<&str> = e
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.strip_prefix("fleet-bench: ").unwrap_or(l))
        .map(|l| l.strip_prefix("reds: ").unwrap_or(l))
        .collect();
    format!("{SOURCE}: {}", why.join("; "))
}

/// A route from fleet-triage's table (TRIAGE_ROUTES), as `triage --route` prints it: where a red
/// filed under its key goes, the skill that takes it and the row's tags.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub route: String,
    pub skill: String,
    pub tags: String,
}

impl Route {
    /// `agent nightly-fix`, or the route alone when it names no skill.
    pub fn word(&self) -> String {
        match self.skill.as_str() {
            "" | "-" => self.route.clone(),
            s => format!("{} {s}", self.route),
        }
    }
}

/// `triage --route` lines (`key TAB route TAB skill TAB tags`) by key; a key the table has no route for (`-`) is left out.
pub fn parse_routes(out: &str) -> HashMap<String, Route> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let key = f.next()?.to_string();
            let route = f.next()?.to_string();
            let skill = f.next().unwrap_or("").to_string();
            let tags = f.next().unwrap_or("").to_string();
            Some((key, Route { route, skill, tags }))
        })
        .filter(|(_, r)| r.route != "-")
        .collect()
}

/// The route of each key (`watch X`, `runner X`, `unit X`): fleet-triage's `triage --route`, run in
/// process through the fleet crate, its settings read from this process's environment.
pub fn routes(keys: Vec<String>) -> Result<HashMap<String, Route>, String> {
    let watches = agent_core::store::path("watches");
    routes_in(
        &fleet_tools::bench::routes::process_env,
        &watches.to_string_lossy(),
        keys,
    )
}

/// `routes` with the environment `var` reads and the watch folder TRIAGE_WATCHES falls back to.
pub fn routes_in(
    var: &dyn Fn(&str) -> Option<String>,
    watches: &str,
    mut keys: Vec<String>,
) -> Result<HashMap<String, Route>, String> {
    keys.sort();
    keys.dedup();
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let mut ctx = fleet_tools::bench::routes::Ctx::from_env(var, watches)?;
    ctx.load_table()?;
    Ok(parse_routes(&ctx.triage_lookup(&keys)))
}

/// The rows as the section shows them; see `Reds`.
pub fn split(rows: Vec<Red>) -> Reds {
    let (mut open, mut settled): (Vec<Red>, Vec<Red>) = rows
        .into_iter()
        .map(|mut r| {
            r.pr_url = r.pr.as_deref().and_then(pr_url);
            r.links = r.links();
            r.level = r.outcome_level();
            r
        })
        .partition(Red::open);
    // By the instant queued, oldest first among open and newest first among settled; a row
    // with no readable time goes last in both, never ahead of a dated one.
    let last = |r: &Red| (r.queued_at().is_none(), r.queued_at().unwrap_or_default());
    open.sort_by_key(|r| (r.rank(), last(r)));
    settled.sort_by_key(|r| {
        let (none, t) = last(r);
        (none, std::cmp::Reverse(t))
    });
    let summary = summary(&open, &settled);
    Reds {
        open,
        settled,
        summary: Shown::sub(&summary),
    }
}

/// `2 open: 1 came back, 1 fixing | 5 fixed, 1 cancelled in 7d, fix p50 34m`. The p50 is
/// fleet-bench's `red_fix_min_p50`: the lower median of every merged fix's minutes.
fn summary(open: &[Red], settled: &[Red]) -> String {
    if open.is_empty() && settled.is_empty() {
        return format!("no red fix queued in the last {DAYS} days");
    }
    let counts = |rows: &[Red], order: &[&str]| -> Vec<String> {
        let mut words: Vec<&str> = order.to_vec();
        for r in rows {
            if !words.contains(&r.result.as_str()) {
                words.push(&r.result);
            }
        }
        words
            .iter()
            .filter_map(|w| {
                let n = rows.iter().filter(|r| r.result == *w).count();
                (n > 0).then(|| format!("{n} {w}"))
            })
            .collect()
    };
    let head = if open.is_empty() {
        "none open".to_string()
    } else {
        format!("{} open: {}", open.len(), counts(open, &OPEN).join(", "))
    };
    let done = if settled.is_empty() {
        format!("none settled in {DAYS}d")
    } else {
        format!("{} in {DAYS}d", counts(settled, &SETTLED).join(", "))
    };
    let mut mins: Vec<i64> = open
        .iter()
        .chain(settled)
        .filter_map(|r| r.fix_min)
        .collect();
    mins.sort_unstable();
    let p50 = mins
        .get(mins.len().saturating_sub(1) / 2)
        .map(|m| format!(", fix p50 {}", agent_core::fmt::dur_min(Some(*m))))
        .unwrap_or_default();
    format!("{head} | {done}{p50}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fixed(Result<&'static str, &'static str>, RefCell<Vec<String>>);
    impl Runner for Fixed {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            *self.1.borrow_mut() = argv.to_vec();
            self.0.map(String::from).map_err(String::from)
        }
    }

    fn fixed(out: Result<&'static str, &'static str>) -> Fixed {
        Fixed(out, RefCell::new(vec![]))
    }

    // One of each outcome, in no useful order, with the field types fleet-bench prints.
    const OUT: &str = concat!(
        r#"{"slug":"ar-1","red":"watch a","cause":null,"state":"done","queued":"2026-11-05T10:00:00Z","finished":"2026-11-05T10:34:00Z","pr":"Kblack0610-lab/.dotfiles#1185","merged":"0a982c08","fix_min":34,"outcome":"fixed"}"#,
        "\n",
        r#"{"slug":"ar-2","red":"watch playground-nightly","cause":"4be3eead","state":"queued","queued":"2026-11-06T17:31:45Z","finished":null,"pr":null,"merged":null,"fix_min":null,"outcome":"queued"}"#,
        "\n",
        r#"{"slug":"ar-3","red":"runner dream","cause":null,"state":"done","queued":"2026-11-04T09:00:00Z","finished":"2026-11-04T10:00:00Z","pr":"https://git.example.org/k/home-config/pulls/9","merged":"abc","fix_min":60,"outcome":"came back"}"#,
        "\n",
        r#"{"slug":"ar-4","red":"unit x","state":"running","queued":"2026-11-06T12:00:00Z","pr":null,"outcome":"fixing"}"#,
        "\n",
        r#"{"slug":"ar-5","red":"watch b","state":"done","queued":"2026-11-03T08:00:00Z","pr":986,"merged":null,"outcome":"needs merge"}"#,
        "\n",
        r#"{"slug":"ar-6","red":"watch c","state":"done","queued":"2026-11-06T01:00:00Z","outcome":"cancelled"}"#,
        "\n",
        r#"{"slug":"ar-7","red":"watch d","state":"done","queued":"2026-11-02T08:00:00Z","fix_min":20,"merged":"def","outcome":"still red"}"#,
        "\n",
        r#"{"slug":"ar-8","red":"watch e","state":"done","queued":"2026-11-01T08:00:00Z","outcome":"no fix"}"#,
        "\n",
        r#"{"slug":"ar-9","red":"watch f","state":"done","queued":"2026-11-06T02:00:00Z","outcome":"cleared"}"#,
        "\n",
        r#"{"slug":"ar-10","red":"watch chain-doctor_fail","state":"done","queued":"2026-11-05T12:00:00Z","merged":"fed","outcome":"alert route"}"#,
        "\n",
        r#"{"slug":"ar-11","red":"watch mkt-costs-stale","state":"done","queued":"2026-11-05T13:00:00Z","merged":"fee","outcome":"owned"}"#,
        "\n",
    );

    #[test]
    fn read_runs_reds_and_splits_open_worst_first_from_settled() {
        let f = fixed(Ok(OUT));
        let r = read(&f).unwrap();
        assert_eq!(f.1.borrow().join(" "), "fleet-bench reds --json --days 7");
        let slugs = |rows: &[Red]| rows.iter().map(|r| r.slug.clone()).collect::<Vec<_>>();
        assert_eq!(
            slugs(&r.open),
            ["ar-3", "ar-7", "ar-8", "ar-5", "ar-4", "ar-2"],
            "came back, still red, no fix, needs merge, fixing, queued"
        );
        assert_eq!(
            slugs(&r.settled),
            ["ar-9", "ar-6", "ar-11", "ar-10", "ar-1"],
            "newest first"
        );
        assert_eq!(
            r.summary.full(),
            "6 open: 1 came back, 1 still red, 1 no fix, 1 needs merge, 1 fixing, 1 queued | 1 fixed, 1 cleared, 1 cancelled, 1 alert route, 1 owned in 7d, fix p50 34m"
        );
    }

    /// What agent-web keeps of the reds (`rows`, split per request) reads back the same.
    #[test]
    fn the_rows_read_back_the_same_so_a_restart_can_load_them() {
        let rows = rows(&fixed(Ok(OUT))).unwrap();
        assert_eq!(rows.len(), 11);
        crate::assert_reads_back(&Ok::<_, String>(rows));
    }

    #[test]
    fn the_fixes_table_opens_on_the_open_ones_and_a_chip_facet_or_word_narrows_it() {
        use crate::table::View;
        let r = read(&fixed(Ok(OUT))).unwrap();
        let all: Vec<&Red> = r.rows().collect();
        let slugs = |q: &str, s: &str| -> Vec<String> {
            View::new::<&Red>(q, s, "", "")
                .summary(&all)
                .0
                .iter()
                .map(|r| r.slug.clone())
                .collect()
        };
        assert_eq!(
            slugs("", ""),
            ["ar-3", "ar-7", "ar-8", "ar-5", "ar-4", "ar-2"],
            "open, worst first"
        );
        assert_eq!(
            slugs("", "settled"),
            ["ar-9", "ar-6", "ar-11", "ar-10", "ar-1"],
            "the settled chip"
        );
        assert_eq!(
            slugs("outcome:queued", ""),
            ["ar-2"],
            "a facet keeps only its rows"
        );
        assert_eq!(
            slugs("playground", "all"),
            ["ar-2"],
            "a bare word finds a fix by its red"
        );
        let by_outcome = View::new::<&Red>("", "all", "outcome", "asc")
            .summary(&all)
            .0;
        assert_eq!(
            (
                by_outcome[0].result.as_str(),
                by_outcome[by_outcome.len() - 1].result.as_str()
            ),
            ("came back", "owned"),
            "outcome sorts worst first, the settled after the open"
        );
    }

    #[test]
    fn a_pr_reads_as_text_and_links_when_it_names_a_repo() {
        let r = read(&fixed(Ok(OUT))).unwrap();
        let by = |s: &str| {
            r.open
                .iter()
                .chain(&r.settled)
                .find(|x| x.slug == s)
                .unwrap()
        };
        assert_eq!(by("ar-5").pr.as_deref(), Some("986"), "a number is text");
        assert_eq!(by("ar-5").pr_url, None, "a bare number names no repo");
        assert_eq!(
            by("ar-1").pr_url.as_deref(),
            Some("https://github.com/Kblack0610-lab/.dotfiles/pull/1185")
        );
        assert_eq!(
            by("ar-3").pr_url.as_deref(),
            Some("https://git.example.org/k/home-config/pulls/9")
        );
        assert_eq!(by("ar-2").pr, None);
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-06T19:31:45Z").unwrap();
        assert_eq!(by("ar-2").age(at.timestamp()), "2h");
        assert_eq!(Red::default().age(0), "-");
        assert_eq!(pr_url("a/b#1 #2, c/d#3"), None, "a list is not one PR");
    }

    #[test]
    fn a_fix_links_its_ticket_run_session_and_pr_in_that_order() {
        let line = r#"{"slug":"red-fleet-liveness-1124","row":"ar-5133","red":"watch fleet-liveness","state":"done","session":"lab:dotfiles-agent-1","queued":"2026-11-24T15:13:08Z","pr":"Kblack0610-lab/.dotfiles#3409","merged":"d231ad22","outcome":"fixed"}"#;
        let r = split(vec![serde_json::from_str(line).unwrap()]);
        let f = &r.settled[0];
        assert_eq!(f.row_id.as_deref(), Some("ar-5133"));
        let got: Vec<(&str, String, String)> = f
            .links
            .iter()
            .map(|l| (l.what, l.text.full().to_string(), l.link.href()))
            .collect();
        assert_eq!(
            got,
            [
                ("row", "ar-5133".into(), "#projects/rows/ar-5133".into()),
                (
                    "item",
                    "red-fleet-liveness-1124".into(),
                    "#flow/red-fleet-liveness-1124".into()
                ),
                (
                    "session",
                    "lab:dotfiles-agent-1".into(),
                    Link::to(Kind::Session, "red-fleet-liveness-1124").href()
                ),
                (
                    "pr",
                    ".dotfiles#3409".into(),
                    "https://github.com/Kblack0610-lab/.dotfiles/pull/3409".into()
                ),
                (
                    "ci",
                    "CI runs of kblack0610-lab/.dotfiles#3409".into(),
                    Link::to(Kind::PrRuns, "kblack0610-lab/.dotfiles#3409").href()
                ),
            ]
        );
        // Negative control: an item with no row, session or PR links only to its run.
        let bare: Red =
            serde_json::from_str(r#"{"slug":"ar-2","row":"","outcome":"queued"}"#).unwrap();
        let bare = split(vec![bare]);
        let w: Vec<&str> = bare.open[0].links.iter().map(|l| l.what).collect();
        assert_eq!(w, ["item"], "no empty ticket link");
        assert_eq!(bare.open[0].row_id, None);
    }

    #[test]
    fn a_failed_run_or_a_bad_line_is_an_error_never_an_empty_list() {
        // fleet-bench's own `say` prefix is cut, so the source is named once.
        let e = read(&fixed(Err("fleet-bench: reds: cannot read the queue"))).unwrap_err();
        assert_eq!(e, "fleet-bench reds: cannot read the queue");
        let e = read(&fixed(Err("fleet-bench: exit status: 1"))).unwrap_err();
        assert_eq!(e, "fleet-bench reds: exit status: 1");
        // Every stderr line is cut, not only the first: jq's own error leads the say line.
        let two = "jq: error (at <stdin>:0): short\nfleet-bench: reds: cannot read the queue\n";
        let e = read(&fixed(Err(two))).unwrap_err();
        assert_eq!(
            e,
            "fleet-bench reds: jq: error (at <stdin>:0): short; cannot read the queue"
        );
        let bad = concat!(
            r#"{"slug":"ar-1","red":"watch a","outcome":"fixed"}"#,
            "\nnot json\n"
        );
        let e = read(&fixed(Ok(bad))).unwrap_err();
        assert!(e.starts_with("fleet-bench reds: --json:"), "{e}");
        let e = read(&fixed(Ok(r#"{"slug":"ar-1","red":"watch a"}"#))).unwrap_err();
        assert!(
            e.contains("outcome"),
            "a row with no outcome is not a row: {e}"
        );
    }

    #[test]
    fn a_cleanup_merge_is_open_only_while_a_red_names_it() {
        let rows = concat!(
            r#"{"slug":"a","red":"x","outcome":"held"}"#,
            "\n",
            r#"{"slug":"b","red":"x","outcome":"holding"}"#,
            "\n",
            r#"{"slug":"c","red":"x","outcome":"recovered"}"#,
            "\n",
            r#"{"slug":"d","red":"x","outcome":"went red"}"#,
            "\n",
            r#"{"slug":"e","red":"x","outcome":"no fix"}"#,
        );
        let reds = read(&fixed(Ok(rows))).unwrap();
        let open: Vec<&str> = reds.open.iter().map(|r| r.slug.as_str()).collect();
        assert_eq!(open, ["d", "e"]);
        assert_eq!(
            reds.summary,
            "2 open: 1 went red, 1 no fix | 1 held, 1 holding, 1 recovered in 7d"
        );
    }

    #[test]
    fn routes_read_the_table_in_process_and_fail_on_a_missing_one() {
        let d = std::env::temp_dir().join(format!("hub-reds-routes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("routes"),
            "^fix.runner.: dream is\tagent\tfix-red\tfix it\t#size/s\n",
        )
        .unwrap();
        let root = d.display().to_string();
        let var = |table: &'static str| {
            let root = root.clone();
            move |k: &str| match k {
                "TRIAGE_ROUTES" => Some(format!("{root}/{table}")),
                "TRIAGE_WATCH_STATE" => Some(format!("{root}/state")),
                "BENCH_SKILLS_DIR" => Some(format!("{root}/skills")),
                "BENCH_NOTES_CMD" => Some("no-such-notes-command".into()),
                _ => None,
            }
        };
        let watches = format!("{root}/watches");
        let keys = vec![
            "runner dream".into(),
            "runner other".into(),
            "runner dream".into(),
        ];
        let got = routes_in(&var("routes"), &watches, keys.clone()).unwrap();
        assert_eq!(got.len(), 1, "a key no line routes is left out: {got:?}");
        assert_eq!(got["runner dream"].word(), "agent fix-red");
        assert_eq!(got["runner dream"].tags, "#size/s");
        assert!(routes_in(&var("routes"), &watches, vec![])
            .unwrap()
            .is_empty());
        let err = routes_in(&var("missing"), &watches, keys).unwrap_err();
        assert!(err.starts_with("cannot read "), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_summary_says_when_nothing_is_open_or_queued() {
        let r = read(&fixed(Ok(""))).unwrap();
        assert!(r.open.is_empty() && r.settled.is_empty());
        assert_eq!(r.summary, "no red fix queued in the last 7 days");
        let one = r#"{"slug":"ar-1","red":"watch a","fix_min":150,"merged":"x","outcome":"fixed"}"#;
        assert_eq!(
            read(&fixed(Ok(one))).unwrap().summary,
            "none open | 1 fixed in 7d, fix p50 2h30m"
        );
        let two = concat!(
            r#"{"slug":"ar-1","red":"a","outcome":"fixing"}"#,
            "\n",
            r#"{"slug":"ar-2","red":"b","outcome":"retrying"}"#,
        );
        let r = read(&fixed(Ok(two))).unwrap();
        assert_eq!(
            r.summary,
            "2 open: 1 fixing, 1 retrying | none settled in 7d"
        );
        assert_eq!(
            r.open[1].result, "retrying",
            "an unknown outcome is open, last"
        );
    }
}
