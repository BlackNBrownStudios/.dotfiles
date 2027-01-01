//! One sprint's page (`#projects/<profile>/<project>/sprint/<version>`): the window's header, a
//! By area rollup, and every row, committed and interrupt, with what became of it. The rows and
//! their outcomes are notes-cli's (`notes projects --sprints <p> --version <v> --json`, built on
//! the same code that scores the window, so the outcomes sum to its Score line); this adds each
//! row's group from `crate::areas` and the rollup, so agent-web and the hub TUI say the same
//! numbers and nothing is tallied a second time on a surface.

use serde::{Deserialize, Serialize};

use crate::areas::Areas;
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::project_sprints::{self, Past};
use crate::session_actions::Runner;
use crate::table::{Row, Sum, Val};
use crate::tasks::Feed;

/// One row of the window with its outcome, as notes-cli prints it, plus its group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SprintRow {
    pub id: Option<String>,
    /// notes-cli's `type`.
    #[serde(alias = "type")]
    pub kind: Option<String>,
    /// The row's `type(scope):` scope, notes-cli's `area`.
    #[serde(alias = "area")]
    pub scope: Option<String>,
    /// The row's words after its prefix.
    #[serde(rename = "title", deserialize_with = "crate::display::read::name")]
    pub name: Shown,
    pub pts: u32,
    /// The row as it stands now (`open`, `doing`, `done`, `dropped`, `deferred`, `gone`).
    pub state: String,
    /// `delivered`, `carried`, `open` (while the window runs) or `dropped`. Sent as `outcome`.
    #[serde(rename = "outcome")]
    pub result: String,
    /// Done in the window but not committed: it entered after the lock.
    pub interrupt: bool,
    /// The scope's group (`crate::areas`). Sent as `group`.
    #[serde(rename = "group", skip_deserializing)]
    pub area_group: String,
}

/// One group's line of the By area table.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AreaLine {
    /// Sent as `group`.
    #[serde(rename = "group")]
    pub area_group: String,
    pub rows: usize,
    pub delivered: usize,
    /// Still open, or carried once the window is cut.
    pub pending: usize,
    pub dropped: usize,
    /// Points delivered and every row's, summed while the rollup is built.
    #[serde(skip)]
    pub pts_done: u32,
    #[serde(skip)]
    pub pts_total: u32,
    /// `48/80`, points delivered of the group's: the cell both surfaces draw.
    pub pts: Shown,
}

/// The head of a column of area groups: By area's, its rows' and By area across sprints'.
pub const GROUP_HEAD: &str = "AREA";

/// A window's rows table, `(key, head)` in [`SprintRow`]'s column order: what the TUI's table
/// says and `/api/sprints/page` sends as `heads`. INTERRUPT is the column's query word too.
pub const ROW_HEADS: [(&str, &str); 9] = [
    ("id", "ID"),
    ("type", "TYPE"),
    ("scope", "SCOPE"),
    ("group", GROUP_HEAD),
    ("title", "TITLE"),
    ("pts", "PTS"),
    ("outcome", "OUTCOME"),
    ("state", "STATE"),
    ("interrupt", "INTERRUPT"),
];

/// The By area table's columns, `(key, head)`; what is not yet delivered is `OPEN` while the
/// window runs and `CARRIED` once it is cut.
pub fn area_heads(state: &str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("group", GROUP_HEAD),
        ("rows", "ROWS"),
        ("delivered", "DELIVERED"),
        (
            "pending",
            if state == "closed" { "CARRIED" } else { "OPEN" },
        ),
        ("dropped", "DROPPED"),
        ("pts", "PTS"),
    ]
}

/// The window as notes-cli prints it, with the groups and what the surfaces draw.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub version: String,
    /// `open`, `queued` or `closed`.
    pub state: String,
    pub opened: String,
    pub due: Option<String>,
    pub locked: Option<String>,
    /// When the window was cut. Sent as `cut`.
    #[serde(rename = "cut")]
    pub cut_at: Option<String>,
    /// `on time` or `late by 1 day`, once it is cut.
    #[serde(deserialize_with = "crate::display::read::sub_opt")]
    pub timing: Option<Shown>,
    pub committed: usize,
    pub delivered: usize,
    /// Committed rows still open (carried once the window is cut).
    pub open: usize,
    pub dropped: usize,
    pub interrupted: usize,
    /// The score the cut froze: a cut window's rows keep moving, so it can differ from the live counts.
    pub score: Option<Past>,
    pub rows: Vec<SprintRow>,
    /// The window's dates, then the frozen score when the live counts moved off it: one sentence
    /// each, as both surfaces print them. The counts are tiles on agent-web, from the fields above.
    #[serde(skip_deserializing)]
    pub head: Vec<Shown>,
    /// The counts as the terminal's one line (`committed 4  delivered 2  carried 1 ...`).
    #[serde(skip)]
    pub counts_line: Shown,
    #[serde(skip_deserializing)]
    pub by_area: Vec<AreaLine>,
    #[serde(skip_deserializing)]
    pub prev: Option<Link>,
    #[serde(skip_deserializing)]
    pub next: Option<Link>,
    /// What could not be read: the groups file, or the neighbouring versions.
    #[serde(skip_deserializing)]
    pub errors: Vec<crate::display::Shown>,
}

/// A sprint's page: `<profile>/<project>/<version>`.
pub fn link(profile: &str, project: &str, version: &str) -> Link {
    Link::to(Kind::Sprint, format!("{profile}/{project}/{version}"))
}

/// Whether `v` is a version name a read may pass to notes.
pub fn safe_version(v: &str) -> bool {
    crate::tasks::is_version(v)
}

/// The By area table: one line per group over every row, the biggest by points first and
/// Unsorted last.
pub fn rollup(rows: &[SprintRow]) -> Vec<AreaLine> {
    let mut out: Vec<AreaLine> = Vec::new();
    for r in rows {
        let at = match out.iter().position(|a| a.area_group == r.area_group) {
            Some(i) => i,
            None => {
                out.push(AreaLine {
                    area_group: r.area_group.clone(),
                    ..Default::default()
                });
                out.len() - 1
            }
        };
        let a = &mut out[at];
        a.rows += 1;
        a.pts_total += r.pts;
        match r.result.as_str() {
            "delivered" => {
                a.delivered += 1;
                a.pts_done += r.pts;
            }
            "dropped" => a.dropped += 1,
            _ => a.pending += 1,
        }
    }
    for a in &mut out {
        a.pts = Shown::chip(&format!("{}/{}", a.pts_done, a.pts_total));
    }
    by_weight(&mut out);
    out
}

/// The biggest group by points first, then by rows, and Unsorted last.
fn by_weight(lines: &mut [AreaLine]) {
    lines.sort_by(|a, b| {
        (a.area_group == crate::areas::UNSORTED)
            .cmp(&(b.area_group == crate::areas::UNSORTED))
            .then(b.pts_total.cmp(&a.pts_total))
            .then(b.rows.cmp(&a.rows))
            .then(a.area_group.cmp(&b.area_group))
    });
}

/// One group's line of the By area across sprints table: its By area `pts` cell in each
/// version, None where the window had no row of the group.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AcrossLine {
    /// Sent as `group`.
    #[serde(rename = "group")]
    pub area_group: String,
    pub cells: Vec<Option<String>>,
}

/// A column of the By area across sprints table: its window and that window's page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AcrossHead {
    pub version: String,
    pub link: Link,
}

/// A project's By area across sprints table, under its Sprint tab's Past: one line per group,
/// one column per window, oldest first, each cell read off that window's own rollup, so the
/// table and the window's page say the same numbers.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Across {
    pub heads: Vec<AcrossHead>,
    pub lines: Vec<AcrossLine>,
    /// What could not be read: the history, the groups file, or a window.
    pub errors: Vec<crate::display::Shown>,
}

/// The table over `pages`, already in version order, grouped and rolled up by `build`; the
/// groups weigh by their rows and points summed over every window.
pub fn across(pages: &[Page], profile: &str, project: &str) -> Across {
    let mut total: Vec<AreaLine> = Vec::new();
    for a in pages.iter().flat_map(|p| &p.by_area) {
        match total.iter_mut().find(|t| t.area_group == a.area_group) {
            Some(t) => {
                t.rows += a.rows;
                t.pts_total += a.pts_total;
            }
            None => total.push(AreaLine {
                area_group: a.area_group.clone(),
                rows: a.rows,
                pts_total: a.pts_total,
                ..Default::default()
            }),
        }
    }
    by_weight(&mut total);
    let cell = |p: &Page, group: &str| {
        p.by_area
            .iter()
            .find(|a| a.area_group == group)
            .map(|a| a.pts.full().to_string())
    };
    Across {
        heads: pages
            .iter()
            .map(|p| AcrossHead {
                version: p.version.clone(),
                link: link(profile, project, &p.version),
            })
            .collect(),
        lines: total
            .iter()
            .map(|t| AcrossLine {
                area_group: t.area_group.clone(),
                cells: pages.iter().map(|p| cell(p, &t.area_group)).collect(),
            })
            .collect(),
        errors: Vec::new(),
    }
}

/// The project's open windows in the board feed: the column a scored history lacks (a queued
/// window has no row done yet, so it has none).
pub fn open_windows(
    f: &Feed,
    profile: &str,
    project: &str,
    now: chrono::NaiveDateTime,
) -> Vec<String> {
    f.sprint_rows(Some((profile, project)), now)
        .into_iter()
        .filter(|r| !r.queued)
        .map(|r| r.version)
        .collect()
}

/// How many window reads `read_across` runs at once.
const READS_AT_ONCE: usize = 4;

/// Read a project's By area across sprints table: every scored window plus the `windows` the
/// caller knows of beside them (the open one), each read as its page is. A window that fails to
/// read is said in `errors` and left out, never drawn as an empty column.
pub fn read_across(
    runner: &(dyn Runner + Sync),
    areas: Result<Areas, String>,
    profile: &str,
    project: &str,
    windows: &[String],
) -> Across {
    if !crate::projects::safe_name(profile) || !crate::projects::safe_name(project) {
        return Across {
            errors: vec![crate::display::Shown::note(&format!(
                "refusing {profile}/{project}"
            ))],
            ..Default::default()
        };
    }
    let mut errors = Vec::new();
    let mut versions = known(runner, project, windows, &mut errors);
    in_order(&mut versions);
    let groups = groups_or_none(areas, &mut errors);
    // One notes read per window, a few side by side: they are independent and each is a process,
    // and a long history must not start one per window at once on a shared machine.
    let reads: Vec<Result<Page, String>> = versions
        .chunks(READS_AT_ONCE)
        .flat_map(|batch| {
            std::thread::scope(|s| {
                let jobs: Vec<_> = batch
                    .iter()
                    .map(|v| {
                        let groups = &groups;
                        s.spawn(move || {
                            fetch(runner, project, v)
                                .and_then(|json| build(&json, groups, profile, project, vec![]))
                                .map_err(|e| format!("{v}: {e}"))
                        })
                    })
                    .collect();
                jobs.into_iter()
                    .map(|j| {
                        j.join()
                            .unwrap_or_else(|_| Err("a window read panicked".into()))
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let pages: Vec<Page> = reads
        .into_iter()
        .filter_map(|r| r.map_err(|e| errors.push(e)).ok())
        .collect();
    let mut out = across(&pages, profile, project);
    out.errors = crate::display::Shown::notes(errors);
    out
}

/// The dates line, and the frozen score when the live counts moved off it.
fn head_lines(p: &Page) -> Vec<Shown> {
    let mut dates = vec![format!("opened {}", p.opened)];
    if let Some(l) = &p.locked {
        dates.push(format!("locked {l}"));
    }
    if let Some(d) = &p.due {
        dates.push(format!("due {d}"));
    }
    match (&p.cut_at, &p.timing) {
        (Some(c), Some(t)) => dates.push(format!("cut {c} ({})", t.full())),
        (Some(c), None) => dates.push(format!("cut {c}")),
        _ => {}
    }
    let mut out = vec![dates.join("  ")];
    if let Some(s) = p
        .score
        .as_ref()
        .filter(|s| (s.window.delivered, s.window.dropped) != (p.delivered, p.dropped))
    {
        out.push(format!("score at the cut: {}", s.window.line));
    }
    out.iter().map(|l| Shown::note_lines(l)).collect()
}

impl Page {
    /// The head as the terminal prints it: the dates, the counts line, then the score when it moved.
    pub fn terminal_head(&self) -> impl Iterator<Item = &Shown> {
        let dates = self.head.iter().take(1);
        dates
            .chain([&self.counts_line])
            .chain(self.head.iter().skip(1))
    }
}

/// The counts line the terminal prints under the dates.
fn counts_line(p: &Page) -> Shown {
    let rest = if p.state == "closed" {
        "carried"
    } else {
        "open"
    };
    Shown::note_lines(&format!(
        "committed {}  delivered {}  {rest} {}  dropped {}  interrupts {}",
        p.committed, p.delivered, p.open, p.dropped, p.interrupted
    ))
}

/// The version names a read may pass to notes, oldest first, each once.
fn in_order(all: &mut Vec<String>) {
    all.retain(|v| safe_version(v));
    // Ties on the release order break on the name, so a name listed twice sits together for dedup.
    all.sort_by(|a, b| {
        let key = crate::tasks::release_order;
        key(a).cmp(&key(b)).then_with(|| a.cmp(b))
    });
    all.dedup();
}

/// The versions either side of `version` among `all`.
fn neighbours(all: &mut Vec<String>, version: &str) -> (Option<String>, Option<String>) {
    in_order(all);
    let Some(i) = all.iter().position(|v| v == version) else {
        return (None, None);
    };
    (
        i.checked_sub(1).map(|j| all[j].clone()),
        all.get(i + 1).cloned(),
    )
}

/// The page `json` (notes-cli's) holds, grouped by `areas`, with the neighbouring versions
/// among `windows`.
pub fn build(
    json: &str,
    areas: &Areas,
    profile: &str,
    project: &str,
    mut windows: Vec<String>,
) -> Result<Page, String> {
    let mut p: Page = serde_json::from_str(json)
        .map_err(|e| format!("notes projects --sprints --version --json: {e}"))?;
    for r in &mut p.rows {
        r.area_group = areas.group(r.scope.as_deref());
    }
    p.by_area = rollup(&p.rows);
    p.head = head_lines(&p);
    p.counts_line = counts_line(&p);
    windows.push(p.version.clone());
    let (prev, next) = neighbours(&mut windows, &p.version);
    p.prev = prev.map(|v| link(profile, project, &v));
    p.next = next.map(|v| link(profile, project, &v));
    Ok(p)
}

/// notes-cli's JSON of one window: its head and every row with its outcome.
fn fetch(runner: &dyn Runner, project: &str, version: &str) -> Result<String, String> {
    runner.run(&[
        "notes".into(),
        "projects".into(),
        "--sprints".into(),
        project.into(),
        "--version".into(),
        version.into(),
        "--json".into(),
    ])
}

/// The scored versions notes lists beside `windows`; a history that fails to read is said.
fn known(
    runner: &dyn Runner,
    project: &str,
    windows: &[String],
    errors: &mut Vec<String>,
) -> Vec<String> {
    let mut all = windows.to_vec();
    match project_sprints::past(runner, project) {
        Ok(h) => all.extend(h.into_iter().map(|p| p.window.version)),
        Err(e) => errors.push(e),
    }
    all
}

/// The groups map, or none (each scope stands alone) with why it could not be read.
fn groups_or_none(areas: Result<Areas, String>, errors: &mut Vec<String>) -> Areas {
    areas.unwrap_or_else(|e| {
        errors.push(e);
        Areas::default()
    })
}

/// Read one sprint's page. `windows` are the versions the caller knows of beside the scored
/// ones (the open and queued windows), for the links to the next and the previous.
pub fn read(
    runner: &dyn Runner,
    areas: Result<Areas, String>,
    profile: &str,
    project: &str,
    version: &str,
    windows: &[String],
) -> Result<Page, String> {
    if !crate::projects::safe_name(profile)
        || !crate::projects::safe_name(project)
        || !safe_version(version)
    {
        return Err(format!("refusing {profile}/{project}/{version}"));
    }
    let out = fetch(runner, project, version)?;
    let mut errors = Vec::new();
    let known = known(runner, project, windows, &mut errors);
    let groups = groups_or_none(areas, &mut errors);
    let mut p = build(&out, &groups, profile, project, known)?;
    p.errors = crate::display::Shown::notes(errors);
    Ok(p)
}

/// The rows table on both surfaces: every row of the window, filtered by area group, scope,
/// outcome, type and interrupt.
impl Row for SprintRow {
    const COLUMNS: &'static [&'static str] = &[
        "id",
        "type",
        "scope",
        "group",
        "title",
        "pts",
        "outcome",
        "state",
        "interrupt",
    ];
    const STATES: &'static [&'static str] = &["all", "delivered", "carried", "open", "dropped"];
    const FACETS: &'static [&'static str] = &["group", "scope", "outcome", "type", "interrupt"];
    const KEY: &'static [&'static str] = &["id", "title"];
    const SUMS: &'static [(&'static str, Sum)] = &[("pts", Sum::Count)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["outcome", "pts"];
    const STATUS: &'static str = "outcome";

    fn val(&self, col: &str) -> Val {
        let text = Val::word;
        let opt = |s: &Option<String>| s.as_deref().map_or(Val::None, text);
        match col {
            "id" => opt(&self.id),
            "type" => opt(&self.kind),
            "scope" => opt(&self.scope),
            "group" => text(&self.area_group),
            "title" => text(self.name.full()),
            "pts" => Val::Num(f64::from(self.pts)),
            "outcome" => text(&self.result),
            "state" => text(&self.state),
            "interrupt" => Val::Text(if self.interrupt { "yes" } else { "no" }.into()),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        self.result == s
    }
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "id" | "title" => self.id.as_ref().map(|i| Link::to(Kind::Row, i.clone())),
            _ => None,
        }
    }
}

/// The By area table on a window's page: one line per group, the biggest by points first until
/// a header click sorts it; PTS sorts by the points delivered.
impl Row for AreaLine {
    const COLUMNS: &'static [&'static str] =
        &["group", "rows", "delivered", "pending", "dropped", "pts"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["group"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("rows", Sum::Count),
        ("delivered", Sum::Count),
        ("pending", Sum::Count),
        ("dropped", Sum::Count),
    ];
    const LEAD: &'static str = "group";
    const GLANCE: &'static [&'static str] = &["rows", "delivered", "pts"];

    fn val(&self, col: &str) -> Val {
        let n = |v: usize| Val::Num(v as f64);
        match col {
            "group" => Val::word(&self.area_group),
            "rows" => n(self.rows),
            "delivered" => n(self.delivered),
            "pending" => n(self.pending),
            "dropped" => n(self.dropped),
            "pts" => Val::word(self.pts.text()),
            _ => Val::None,
        }
    }
    fn rank(&self, col: &str) -> Val {
        match col {
            "pts" => Val::Num(f64::from(self.pts_done)),
            _ => self.val(col),
        }
    }
    fn in_state(&self, _: &str) -> bool {
        false
    }
}

/// The By area across sprints table. Its window columns differ per project, and a [`Row`]'s
/// columns are fixed, so the table's one column is the group: the search and the sort are on it,
/// and each surface draws a window's cells (`cells`, in `Across::heads` order) after it.
impl Row for AcrossLine {
    const COLUMNS: &'static [&'static str] = &["group"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["group"];
    const LEAD: &'static str = "group";

    fn val(&self, col: &str) -> Val {
        match col {
            "group" => Val::word(&self.area_group),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;

    #[test]
    fn the_row_heads_are_the_rows_columns_in_order() {
        let keys: Vec<&str> = ROW_HEADS.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, SprintRow::COLUMNS);
    }

    /// A row's id and title open its task's page.
    #[test]
    fn the_id_and_title_open_the_task_page() {
        let r = SprintRow {
            id: Some("u-1".into()),
            ..SprintRow::default()
        };
        for col in ["id", "title"] {
            assert_eq!(
                r.link(col).map(|l| l.href()).as_deref(),
                Some("#projects/rows/u-1"),
                "{col}"
            );
            assert!(SprintRow::default().link(col).is_none(), "{col}");
        }
    }

    const PAGE: &str = r#"{"version":"v0.5.5","state":"closed","opened":"2026-11-19",
        "due":"2026-11-21","locked":"2026-11-19 09:00","cut":"2026-11-22","timing":"late by 1 day",
        "committed":4,"delivered":2,"open":1,"dropped":1,"interrupted":1,
        "score":{"version":"v0.5.5","committed":4,"delivered":2,"carried":1,"dropped":1,
                 "interrupted":1,"line":"2/4"},
        "rows":[
         {"id":"u-1","type":"fix","area":"ci","title":"ssh host key","pts":3,"state":"done","outcome":"delivered","interrupt":false},
         {"id":"u-2","type":"feat","area":"gameplay","title":"dash","pts":5,"state":"open","outcome":"carried","interrupt":false},
         {"id":"u-3","type":"chore","area":"tests","title":"flaky","pts":2,"state":"dropped","outcome":"dropped","interrupt":false},
         {"id":"u-4","type":"feat","area":"unity-core-playground","title":"misc","pts":1,"state":"done","outcome":"delivered","interrupt":false},
         {"id":"u-5","type":"fix","area":"ci","title":"red main","pts":0,"state":"done","outcome":"delivered","interrupt":true}]}"#;

    fn areas() -> Areas {
        Areas::parse(
            "@unity-core-playground  Games\ntest,tests,ci  Tests, CI and benches\ngameplay  Engine\n",
        )
    }

    fn built() -> Page {
        build(
            PAGE,
            &areas(),
            "bnb",
            "unity",
            vec!["v0.5.6".into(), "v0.5.4".into()],
        )
        .unwrap()
    }

    #[test]
    fn the_rollup_sums_to_the_rows_and_aliases_share_a_group() {
        let p = built();
        let by: Vec<(&str, usize, usize, usize, usize, String)> = p
            .by_area
            .iter()
            .map(|a| {
                (
                    a.area_group.as_str(),
                    a.rows,
                    a.delivered,
                    a.pending,
                    a.dropped,
                    a.pts.text().to_string(),
                )
            })
            .collect();
        assert_eq!(
            by,
            [
                ("Tests, CI and benches", 3, 2, 0, 1, "3/5".to_string()),
                ("Engine", 1, 0, 1, 0, "0/5".to_string()),
                ("Unsorted", 1, 1, 0, 0, "1/1".to_string()),
            ],
            "ci and tests are one group, the tie on points goes to more rows, a repo-name scope is Unsorted, Unsorted is last"
        );
        assert_eq!(
            p.by_area.iter().map(|a| a.rows).sum::<usize>(),
            p.rows.len()
        );
        let delivered: usize = p.by_area.iter().map(|a| a.delivered).sum();
        assert_eq!(
            delivered,
            p.delivered + 1,
            "the committed rows plus the one interrupt"
        );
    }

    #[test]
    fn the_head_says_the_dates_the_counts_and_a_score_that_moved() {
        let p = built();
        assert_eq!(
            p.head[0].full(),
            "opened 2026-11-19  locked 2026-11-19 09:00  due 2026-11-21  cut 2026-11-22 (late by 1 day)"
        );
        assert_eq!(
            p.counts_line.full(),
            "committed 4  delivered 2  carried 1  dropped 1  interrupts 1"
        );
        assert_eq!(p.head.len(), 1, "the live counts match the frozen score");
        let moved = PAGE.replace("\"delivered\":2,\"open\":1", "\"delivered\":3,\"open\":0");
        let p = build(&moved, &areas(), "bnb", "unity", vec![]).unwrap();
        assert_eq!(p.head[1].full(), "score at the cut: 2/4");
    }

    #[test]
    fn the_neighbours_are_the_versions_either_side_in_version_order() {
        let p = built();
        assert_eq!(
            p.prev.unwrap().href(),
            "#projects/bnb%2Funity/sprint/v0.5.4"
        );
        assert_eq!(
            p.next.unwrap().href(),
            "#projects/bnb%2Funity/sprint/v0.5.6"
        );
        let ten = PAGE.replace("v0.5.5", "v0.5.10");
        let p = build(
            &ten,
            &areas(),
            "bnb",
            "unity",
            vec!["v0.5.9".into(), "v0.5.11".into(), "v0.5.2".into()],
        )
        .unwrap();
        assert_eq!(
            p.prev.unwrap().href(),
            "#projects/bnb%2Funity/sprint/v0.5.9",
            "numbers, not text"
        );
        assert_eq!(
            p.next.unwrap().href(),
            "#projects/bnb%2Funity/sprint/v0.5.11"
        );
        let alone = build(PAGE, &areas(), "bnb", "unity", vec![]).unwrap();
        assert!(alone.prev.is_none() && alone.next.is_none());
    }

    #[test]
    fn the_rows_table_filters_by_group_and_outcome_and_says_interrupts() {
        let p = built();
        let ci = View::new::<SprintRow>("group:Tests", "", "", "");
        let (kept, _) = ci.summary(&p.rows);
        let ids: Vec<_> = kept.iter().filter_map(|r| r.id.as_deref()).collect();
        assert_eq!(ids, ["u-1", "u-3", "u-5"], "one facet click is only CI");
        let (kept, table) = View::new::<SprintRow>("interrupt:yes", "", "", "").summary(&p.rows);
        assert_eq!(kept.len(), 1);
        assert_eq!(table.total, 5, "the count is the whole window's");
        let (kept, _) = View::new::<SprintRow>("", "dropped", "", "").summary(&p.rows);
        assert_eq!(kept.len(), 1);
    }

    #[test]
    fn the_by_area_table_finds_a_group_and_sorts_pts_by_points_delivered() {
        let p = built();
        let (kept, table) = View::new::<AreaLine>("engine", "", "", "").summary(&p.by_area);
        let groups: Vec<&str> = kept.iter().map(|a| a.area_group.as_str()).collect();
        assert_eq!(groups, ["Engine"], "a bare word finds a group");
        assert_eq!(table.total, p.by_area.len());
        let (kept, _) = View::new::<AreaLine>("", "", "pts", "desc").summary(&p.by_area);
        assert_eq!(kept[0].pts_done, 3, "Tests delivered 3 points, the most");
    }

    #[test]
    fn the_across_table_finds_a_group_and_keeps_its_cells() {
        let mut a = built();
        a.version = "v0.5.4".into();
        let pages = [a, built()];
        let t = across(&pages, "bnb", "unity");
        let (kept, table) = View::new::<AcrossLine>("group:Engine", "", "", "").summary(&t.lines);
        assert_eq!(kept.len(), 1, "a group term keeps only that group");
        assert_eq!(kept[0].cells.len(), 2, "one cell per window");
        assert_eq!(table.total, t.lines.len());
        let (kept, _) = View::new::<AcrossLine>("unsorted", "", "", "").summary(&t.lines);
        let groups: Vec<&str> = kept.iter().map(|l| l.area_group.as_str()).collect();
        assert_eq!(groups, ["Unsorted"], "a bare word finds a group");
    }

    #[test]
    fn a_garbled_read_and_an_unsafe_name_are_errors_never_an_empty_page() {
        assert!(build("nope", &areas(), "bnb", "unity", vec![]).is_err());
        struct Never;
        impl Runner for Never {
            fn run(&self, _: &[String]) -> Result<String, String> {
                panic!("an unsafe name never reaches notes");
            }
        }
        for (p, v) in [("../x", "v0.5.5"), ("unity", "v0.5"), ("unity", "latest")] {
            assert!(
                read(&Never, Ok(areas()), "bnb", p, v, &[]).is_err(),
                "{p} {v}"
            );
        }
    }

    #[test]
    fn a_read_asks_notes_for_the_page_and_the_history_and_keeps_what_failed() {
        struct Says;
        impl Runner for Says {
            fn run(&self, argv: &[String]) -> Result<String, String> {
                match argv.join(" ").as_str() {
                    "notes projects --sprints unity --version v0.5.5 --json" => Ok(PAGE.into()),
                    "notes projects --sprints unity --json" => {
                        Ok(r#"[{"version":"v0.5.4"}]"#.into())
                    }
                    other => Err(format!("unexpected {other}")),
                }
            }
        }
        let p = read(
            &Says,
            Err("no groups file".into()),
            "bnb",
            "unity",
            "v0.5.5",
            &[],
        )
        .unwrap();
        assert_eq!(
            p.errors,
            ["no groups file"],
            "unread groups are said, not guessed"
        );
        assert_eq!(
            p.prev.unwrap().href(),
            "#projects/bnb%2Funity/sprint/v0.5.4"
        );
        assert_eq!(p.rows[0].area_group, "ci", "no map: the scope stands alone");
    }

    #[test]
    fn the_across_table_is_each_windows_own_rollup_oldest_first() {
        let p5 = built();
        let p4 = build(
            &PAGE
                .replace("v0.5.5", "v0.5.4")
                .replace("\"area\":\"gameplay\"", "\"area\":\"ci\""),
            &areas(),
            "bnb",
            "unity",
            vec![],
        )
        .unwrap();
        let a = across(&[p4.clone(), p5.clone()], "bnb", "unity");
        let versions: Vec<&str> = a.heads.iter().map(|h| h.version.as_str()).collect();
        assert_eq!(versions, ["v0.5.4", "v0.5.5"]);
        assert_eq!(
            a.heads[1].link.href(),
            "#projects/bnb%2Funity/sprint/v0.5.5"
        );
        let lines: Vec<(&str, Vec<&str>)> = a
            .lines
            .iter()
            .map(|l| {
                (
                    l.area_group.as_str(),
                    l.cells
                        .iter()
                        .map(|c| c.as_deref().unwrap_or("-"))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                ("Tests, CI and benches", vec!["3/10", "3/5"]),
                ("Engine", vec!["-", "0/5"]),
                ("Unsorted", vec!["1/1", "1/1"]),
            ],
            "a window with no row of a group says -, Unsorted stays last"
        );
        for (p, col) in [(&p4, 0), (&p5, 1)] {
            for l in &a.lines {
                let on_page = p.by_area.iter().find(|x| x.area_group == l.area_group);
                assert_eq!(
                    on_page.map(|x| x.pts.text()),
                    l.cells[col].as_deref(),
                    "the table and the page agree"
                );
            }
        }
        assert_eq!(across(&[], "bnb", "unity"), Across::default());
    }

    #[test]
    fn a_read_across_reads_the_history_and_the_open_window_and_says_a_window_it_lost() {
        struct Says;
        impl Runner for Says {
            fn run(&self, argv: &[String]) -> Result<String, String> {
                match argv.join(" ").as_str() {
                    "notes projects --sprints unity --json" => {
                        Ok(r#"[{"version":"v0.5.4"},{"version":"v0.5.5"}]"#.into())
                    }
                    "notes projects --sprints unity --version v0.5.5 --json" => Ok(PAGE.into()),
                    "notes projects --sprints unity --version v0.5.6 --json" => {
                        Ok(PAGE.replace("v0.5.5", "v0.5.6").replace("closed", "open"))
                    }
                    "notes projects --sprints unity --version v0.5.4 --json" => {
                        Err("no sprints/v0.5.4.md".into())
                    }
                    other => Err(format!("unexpected {other}")),
                }
            }
        }
        let a = read_across(
            &Says,
            Ok(areas()),
            "bnb",
            "unity",
            &["v0.5.6".into(), "latest".into(), "v0.5.5".into()],
        );
        assert_eq!(
            a.heads
                .iter()
                .map(|h| h.version.as_str())
                .collect::<Vec<_>>(),
            ["v0.5.5", "v0.5.6"],
            "once each, in version order, never a name notes would refuse"
        );
        assert_eq!(a.errors, ["v0.5.4: no sprints/v0.5.4.md"]);
        assert_eq!(a.lines[0].cells, [Some("3/5".into()), Some("3/5".into())]);
        struct Never;
        impl Runner for Never {
            fn run(&self, _: &[String]) -> Result<String, String> {
                panic!("an unsafe name never reaches notes");
            }
        }
        let refused = read_across(&Never, Ok(areas()), "bnb", "../x", &[]);
        assert!(refused.lines.is_empty() && refused.errors.len() == 1);
    }
}
