//! The agent-queue candidates snapshot: what the judge would start next, and why the rest wait.

use super::*;

/// How many candidates a view lists before "+N more"; its heading counts them all.
pub const CANDIDATES_SHOWN: usize = 30;

/// One open board row `fleet-dispatch suggest --json` ranks: what the Queue tab's Candidates
/// section shows. fleet-dispatch ranks and stores it (`suggest --write`); this only types it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Candidate {
    /// Its place in fleet-dispatch's ranking, from 1: the line it is on (`parse_candidates`), kept
    /// when the parse moves the human's rows after the backlog.
    #[serde(skip_deserializing)]
    pub rank: usize,
    pub profile: String,
    pub project: String,
    /// `agent` or `human`.
    pub lane: String,
    /// The row's id (`ucp-408`), or its text when it has none.
    pub key: String,
    /// The board line as it stands, what a promote passes back.
    pub text: String,
    pub stage: String,
    pub priority: String,
    /// Why it ranks where it does, e.g. "due today, #high, beta".
    pub why: String,
    /// A dispatch worker takes it.
    pub auto: bool,
    /// The judge's cached verdict, or `unjudged`.
    pub verdict: String,
    /// An active queue item holds its area.
    pub held: bool,
    pub area: String,
    /// Row priority as fleet-dispatch ranks it: 0 is `#urgent`, 3 is `#low`.
    pub prio: Option<u8>,
    /// Each reason no worker would start it, as fleet-dispatch words it ("no worker covers
    /// trader", "judge: skip, <reason>"); empty when one would.
    pub blocked: Vec<String>,
    /// No worker covers it and its repo has a commit in the last day: a gap in cover.
    pub active: bool,
}

impl Candidate {
    /// On the agent backlog: every row but the human's own lane. The one rule `Candidates::backlog`,
    /// the fold and the table's first chip all count by.
    pub fn in_backlog(&self) -> bool {
        self.lane != "human"
    }

    /// The row's words, [`crate::text::clean`] and capped.
    pub fn title(&self) -> String {
        cap(&crate::text::clean(&self.text).shown(), TITLE_MAX)
    }

    /// Each blocked reason as a chip names it: the judge's own reason cut off, so every skip
    /// is one chip.
    pub fn reasons(&self) -> Vec<String> {
        self.blocked
            .iter()
            .map(|b| b.split(", ").next().unwrap_or(b).to_string())
            .collect()
    }

    /// The why, then what blocks it: the WHY cell of both views.
    pub fn why_line(&self) -> String {
        if self.blocked.is_empty() {
            self.why.clone()
        } else {
            format!("{}; blocked: {}", self.why, self.blocked.join("; "))
        }
    }

    /// How it would start: auto or man, the judge's verdict once it has one, and held.
    pub fn start_label(&self) -> String {
        let mut l = vec![if self.auto { "auto" } else { "man" }];
        if !self.verdict.is_empty() && self.verdict != "unjudged" {
            l.push(&self.verdict);
        }
        if self.held {
            l.push("held");
        }
        l.join(" ")
    }

    /// The board write that starts it: `fleet-dispatch promote`, the Projects tab's Start.
    pub fn start(&self) -> crate::tasks::Write {
        crate::tasks::Write {
            profile: self.profile.clone(),
            project: self.project.clone(),
            lane: self.lane.clone(),
            verb: crate::tasks::Verb::Start {
                raw: self.text.clone(),
            },
        }
    }
}

impl crate::table::Row for Candidate {
    /// `blocked` is each reason as `Candidate::reasons` words it, one row holding several.
    const COLUMNS: &'static [&'static str] =
        &["rank", "project", "key", "task", "start", "why", "blocked"];
    /// The table opens on the agent backlog, what its heading counts; `all` adds the human's rows.
    const STATES: &'static [&'static str] = &["agent", "clear", "blocked", "all"];
    const FACETS: &'static [&'static str] = &["project", "blocked"];
    const LEAD: &'static str = "task";
    const GLANCE: &'static [&'static str] = &["project", "start"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            "agent",
            "the agent backlog: every row but the human's own lane",
        ),
        (
            "clear",
            "a worker takes it and no judge, size or held area stops it",
        ),
        ("blocked", "no worker would start it; BLOCKED says why"),
    ];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: &str| match s {
            "" => Val::None,
            s => Val::Text(s.to_string()),
        };
        match col {
            "rank" => Val::Num(self.rank as f64),
            "project" => text(&self.project),
            "key" => text(&self.key),
            "task" => Val::Text(self.title()),
            "start" => Val::Text(self.start_label()),
            "why" => text(&self.why),
            "blocked" => self.reasons().first().map_or(Val::None, |r| text(r)),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<crate::table::Val> {
        match col {
            "blocked" => self
                .reasons()
                .into_iter()
                .map(crate::table::Val::Text)
                .collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_default(&self) -> bool {
        self.in_backlog()
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "clear" => self.blocked.is_empty(),
            "blocked" => !self.blocked.is_empty(),
            _ => true,
        }
    }

    /// A bare word finds the title, project, key, why and each reason in full.
    fn text(&self) -> String {
        [
            self.title(),
            self.project.clone(),
            self.key.clone(),
            self.why.clone(),
        ]
        .into_iter()
        .chain(self.blocked.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
    }

    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "project" if !self.project.is_empty() => Some(Link::to(Kind::Project, &self.project)),
            _ => None,
        }
    }
}

/// The ranked list, every row in rank order, with what its head says about all of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Candidates {
    pub rows: Vec<Candidate>,
    pub auto: usize,
    /// `#urgent` rows something blocks: a view opens its Candidates by itself while any are.
    pub urgent_blocked: usize,
    /// Projects worked on in the last day that have a row no worker covers, sorted.
    pub uncovered: Vec<String>,
    /// When the snapshot file was written (its mtime), None when the rows came from no file. Kept
    /// raw so a reader that keeps the parse words it at serve time (`as_of`).
    #[serde(skip)]
    pub written: Option<std::time::SystemTime>,
}

impl Candidates {
    /// The backlog's first `CANDIDATES_SHOWN`, what the TUI's fold lists. The parse puts the
    /// backlog's rows first, so they are a prefix.
    pub fn shown(&self) -> &[Candidate] {
        &self.rows[..self.backlog().min(CANDIDATES_SHOWN)]
    }

    /// When the snapshot was written, `HH:MM` (the day in front once it is not today's); empty
    /// when the rows came from no file.
    pub fn as_of(&self, now: chrono::DateTime<chrono::Local>) -> String {
        self.written.map_or(String::new(), |t| as_of(t.into(), now))
    }

    /// The backlog's rows past `shown`.
    pub fn more(&self) -> usize {
        self.backlog() - self.shown().len()
    }

    /// The agent backlog (`Candidate::in_backlog`). The Flow rail's backlog state, the Candidates
    /// heading and the rows the fold and the table open on all count this one set.
    pub fn backlog(&self) -> usize {
        self.rows.iter().filter(|r| r.in_backlog()).count()
    }

    /// The backlog as a live count at `now`: None once the snapshot is past
    /// `bar::SNAPSHOT_STALE_SECS`, so the rail and the bar read `-` for a stale pass, never a number.
    pub fn backlog_at(&self, now: i64) -> Option<usize> {
        let stale =
            (self.written_epoch()).is_some_and(|t| now - t > crate::bar::SNAPSHOT_STALE_SECS);
        (!stale).then(|| self.backlog())
    }

    /// When the snapshot was written, unix seconds; None when the rows came from no file.
    pub fn written_epoch(&self) -> Option<i64> {
        let t = self.written?.duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(t.as_secs()).ok()
    }

    /// Each blocked reason and how many rows it blocks, most first: the `blocked` facet's counts,
    /// a row counted once per reason as the facet counts it, without scanning every other facet.
    pub fn reasons(&self) -> Vec<(String, usize)> {
        let mut counts = BTreeMap::<String, usize>::new();
        for r in &self.rows {
            let mut seen = std::collections::BTreeSet::new();
            for x in r.reasons() {
                if !x.is_empty() && seen.insert(x.clone()) {
                    *counts.entry(x).or_default() += 1;
                }
            }
        }
        let mut by: Vec<(String, usize)> = counts.into_iter().collect();
        by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        by
    }
}

/// A row no worker covers: what `uncovered` counts.
pub(super) fn uncovered_reason(r: &str) -> bool {
    r.starts_with("no worker covers ") || r.starts_with("night only: ")
}

/// `fleet-dispatch suggest --json` prints one object per line, in rank order, and nothing when
/// there is no row; a line that does not parse is skipped. The backlog's rows come first, each
/// part in rank order, so `shown` is a prefix.
pub fn parse_candidates(jsonl: &str) -> Candidates {
    let mut c = Candidates::default();
    for mut row in jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<Candidate>(l).ok())
    {
        row.rank = c.rows.len() + 1;
        c.auto += usize::from(row.auto);
        if !row.blocked.is_empty() && row.prio == Some(0) {
            c.urgent_blocked += 1;
        }
        if row.active
            && row.blocked.iter().any(|r| uncovered_reason(r))
            && !c.uncovered.contains(&row.project)
        {
            c.uncovered.push(row.project.clone());
        }
        c.rows.push(row);
    }
    c.uncovered.sort();
    c.rows.sort_by_key(|r| !r.in_backlog());
    c
}

/// The ranked candidates, from the snapshot each real `fleet-dispatch run` writes (`suggest
/// --write`, at `boards::candidates_file`): a file read, never a live suggest, which reads every
/// board (55s on 1,600 rows, 2026-11-09). Stamped with the file's age, since it is up to a pass old.
pub fn candidates(path: &std::path::Path) -> Result<Candidates, String> {
    let body = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            format!(
                "no snapshot yet at {}, the next dispatch pass writes one",
                path.display()
            )
        }
        _ => format!("{}: {e}", path.display()),
    })?;
    let mut c = parse_candidates(&body);
    c.written = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Ok(c)
}

/// The snapshot file's mtime and inode, what a kept read of it is keyed by. fleet-dispatch
/// replaces the file by a rename on every write, so the inode is new each time; a promote drops
/// its row and keeps the pass's mtime (`candidates_drop`, `touch -r`), which the mtime alone
/// would miss.
pub fn snapshot_key(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.ino()))
}

/// `HH:MM`, with the day in front once it is not today's.
pub(super) fn as_of(
    t: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    let f = if t.date_naive() == now.date_naive() {
        "%H:%M"
    } else {
        "%b %-d %H:%M"
    };
    t.format(f).to_string()
}
