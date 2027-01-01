//! days owed a log, backfill and tracing a note

use super::*;
use chrono::{Duration, NaiveDate};

/// The days the engine still owes, oldest first: every day from the first nightly log through
/// yesterday that has no log. A vault with no log yet owes yesterday. Today is never due: its
/// note is still being written. Days before the first nightly log are [`backfill`].
pub fn pending(p: &Profile, today: NaiveDate) -> Vec<NaiveDate> {
    let done = log_dates(p);
    owed_days(&done, live_floor(p, &done), today)
}

/// The days before the first nightly log still to compile, oldest first: every day from the
/// oldest dated source file through the day before that log, with no log. Empty until the
/// nightly has logged a day, so a new vault starts at yesterday rather than at its oldest note.
pub fn backfill(p: &Profile) -> Vec<NaiveDate> {
    let done = log_dates(p);
    backfill_days(p, &done, live_floor(p, &done))
}

/// [`backfill`] over the dates already logged and the first nightly log.
pub(super) fn backfill_days(
    p: &Profile,
    done: &BTreeSet<NaiveDate>,
    floor: Option<NaiveDate>,
) -> Vec<NaiveDate> {
    let (Some(floor), Some(first)) = (floor, first_source_day(p)) else {
        return Vec::new();
    };
    first
        .iter_days()
        .take_while(|d| *d < floor)
        .filter(|d| !done.contains(d))
        .collect()
}

/// A day older than the first nightly log is a backfill, so `pending` never counts from it.
pub(super) fn is_backfill(p: &Profile, date: NaiveDate) -> bool {
    live_floor(p, &log_dates(p)).is_some_and(|f| date < f)
}

/// The first log that is not a backfill: the day the nightly started. Backfill logs sit before
/// it, so the logs read here are the backfilled ones plus one.
pub(super) fn live_floor(p: &Profile, done: &BTreeSet<NaiveDate>) -> Option<NaiveDate> {
    done.iter().copied().find(|d| {
        let content = fs::read_to_string(log_path(p, *d)).unwrap_or_default();
        frontmatter(&content).is_none_or(|fm| fm.get("backfill").is_none_or(|v| v != "true"))
    })
}

/// The oldest date a source file is named for: a daily note (live or archived), an inbox day,
/// a refs day, or a zettel or meeting id (`YYYYMMDDTHHMM-...`).
pub(super) fn first_source_day(p: &Profile) -> Option<NaiveDate> {
    // Only the names the runner's `sources_for` reads count, so a stray file cannot move the
    // start: `DATE.md` (daily, inbox, archive), a `DATE/` folder (refs), `YYYYMMDDT*.md`
    // (zettels, meetings).
    type Day = fn(&str) -> Option<NaiveDate>;
    pub(super) fn iso(s: &str) -> Option<NaiveDate> {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
    }
    let note: Day = |n| n.strip_suffix(".md").and_then(iso);
    let id: Day = |n| {
        n.strip_suffix(".md")
            .and_then(|s| s.get(..9))
            .and_then(|s| s.strip_suffix('T'))
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y%m%d").ok())
    };
    // The archive nests by year and month (`2026/2026-10/2026-10-12.md`); the rest are flat.
    pub(super) fn walk(dir: &Path, depth: u8, day: Day, min: &mut Option<NaiveDate>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if depth > 0 && path.is_dir() {
                walk(&path, depth - 1, day, min);
            } else if let Some(d) = day(&e.file_name().to_string_lossy()) {
                *min = Some(min.map_or(d, |m| m.min(d)));
            }
        }
    }
    let mut min = None;
    let dirs: [(&Path, u8, Day); 6] = [
        (&p.daily, 0, note),
        (&p.captures, 0, note),
        (&p.archive, 2, note),
        (&p.refs, 0, iso),
        (&p.zettel, 0, id),
        (&p.meetings, 0, id),
    ];
    for (dir, depth, day) in dirs {
        walk(dir, depth, day, &mut min);
    }
    min
}

/// [`pending`] over the dates already logged and the first nightly log.
pub(super) fn owed_days(
    done: &BTreeSet<NaiveDate>,
    floor: Option<NaiveDate>,
    today: NaiveDate,
) -> Vec<NaiveDate> {
    let yesterday = today - Duration::days(1);
    let first = floor.unwrap_or(yesterday).min(yesterday);
    first
        .iter_days()
        .take_while(|d| *d <= yesterday)
        .filter(|d| !done.contains(d))
        .collect()
}

/// A log's outcome per source. A log written before dispositions existed has none, so they are
/// rebuilt from its `### sN:` Sources headings and the ids its Changes lines cite.
pub(super) fn dispositions_of(content: &str) -> (Vec<String>, bool) {
    if let Some(lines) = md::section_lines(content, DISPOSITIONS) {
        let lines = lines.into_iter().filter(|l| l.starts_with("- ")).collect();
        return (lines, false);
    }
    let changes = md::section_lines(content, "Changes").unwrap_or_default();
    let mut pages: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &changes {
        let Some(rest) = c
            .strip_prefix("- created ")
            .or_else(|| c.strip_prefix("- updated "))
        else {
            continue;
        };
        let Some(link) = rest
            .find("]]")
            .map(|i| &rest[..i + 2])
            .filter(|l| l.starts_with("[["))
        else {
            continue;
        };
        let ids = rest
            .rsplit_once(" (")
            .and_then(|(_, t)| t.strip_suffix(')'))
            .unwrap_or("");
        // Only source ids: a reason that ends in its own "(...)" names no source.
        let is_id = |s: &&str| {
            s.strip_prefix('s').is_some_and(|n| {
                !n.is_empty()
                    && n.split('.')
                        .all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            })
        };
        for id in ids.split(", ").filter(is_id) {
            pages
                .entry(id.to_string())
                .or_default()
                .push(link.to_string());
        }
    }
    let lines = md::section_lines(content, "Sources")
        .unwrap_or_default()
        .iter()
        .filter_map(|l| l.strip_prefix("### "))
        .filter_map(|l| l.split_once(": "))
        .map(|(id, src)| {
            let verdict = match pages.get(id) {
                Some(p) => format!("compiled into {}", p.join(", ")),
                None => "read, and no op cites it".to_string(),
            };
            format!("- `{id}` {src}: {verdict} (logged before dispositions)")
        })
        .collect();
    (lines, true)
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    Logged,
    /// No log yet, and the engine owes it.
    Pending,
    /// No log, and none is owed.
    None,
}

#[derive(serde::Serialize)]
pub(super) struct Traced {
    pub(super) date: String,
    pub(super) status: Status,
    pub(super) rebuilt: bool,
    pub(super) lines: Vec<String>,
}

impl Traced {
    pub(super) fn bare(d: NaiveDate, status: Status) -> Self {
        Traced {
            date: d.to_string(),
            status,
            rebuilt: false,
            lines: Vec::new(),
        }
    }
}

pub(super) fn print_traced(found: &[Traced], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(found)?);
        return Ok(());
    }
    for t in found {
        match t.status {
            Status::Pending => println!("{}: pending, not compiled yet", t.date),
            Status::None => println!("{}: no log", t.date),
            Status::Logged => {
                println!("{}:", t.date);
                for l in &t.lines {
                    println!("  {l}");
                }
            }
        }
    }
    Ok(())
}

/// The names a page had before its recorded moves, without `.md`: every old path whose moves end
/// at `key`.
pub(super) fn earlier_names(moves: &HashMap<String, (String, bool)>, key: &str) -> Vec<String> {
    let now = format!("{key}.md");
    let mut out: Vec<String> = moves
        .keys()
        .filter(|from| knowledge_mv::resolve(moves, from).is_some_and(|(to, _)| to == now))
        .map(|from| from.strip_suffix(".md").unwrap_or(from).to_string())
        .collect();
    out.sort();
    out
}

/// `line` with a note on each `[[knowledge/...]]` page it names that is no longer on disk: where
/// the recorded moves took it, or that no move did.
pub(super) fn moved_note(
    line: &str,
    moves: &HashMap<String, (String, bool)>,
    root: &Path,
) -> String {
    let mut notes = Vec::new();
    let mut rest = line;
    while let Some(i) = rest.find("[[") {
        rest = &rest[i + 2..];
        let Some(j) = rest.find("]]") else { break };
        let target = rest[..j].split(['|', '#']).next().unwrap_or("");
        rest = &rest[j + 2..];
        if !target.starts_with("knowledge/") {
            continue;
        }
        let page = format!("{}.md", target.strip_suffix(".md").unwrap_or(target));
        if root.join(&page).exists() {
            continue;
        }
        notes.push(match knowledge_mv::resolve(moves, &page) {
            Some((to, merged)) => {
                let to = to.strip_suffix(".md").unwrap_or(&to);
                let how = if merged { "merged into" } else { "now" };
                format!("[[{target}]] {how} [[{to}]]")
            }
            None => format!("[[{target}]] is gone, and no recorded move names it"),
        });
    }
    if notes.is_empty() {
        line.to_string()
    } else {
        format!("{line} ({})", notes.join("; "))
    }
}

/// `notes knowledge trace <day|path>`: what the engine did with each source of a day, or where
/// one source went; a page a later `knowledge mv` moved or merged says where it is now. Exit 1
/// when there is nothing to show.
pub fn trace(p: &Profile, target: &str, today: NaiveDate, json: bool) -> Result<i32> {
    let done = log_dates(p);
    let floor = live_floor(p, &done);
    let owed: HashSet<NaiveDate> = owed_days(&done, floor, today)
        .into_iter()
        .chain(backfill_days(p, &done, floor))
        .collect();
    if let Ok(d) = NaiveDate::parse_from_str(target, "%Y-%m-%d") {
        return trace_day(p, d, &owed, json);
    }
    trace_path(p, target, done, &owed, json)
}

/// The knowledge log of one night, if it was written.
fn read_log(p: &Profile, d: NaiveDate) -> Option<String> {
    fs::read_to_string(log_path(p, d)).ok()
}

/// `trace` of one day: its log's lines, or pending or no log. Exit 1 when it has no log.
fn trace_day(p: &Profile, d: NaiveDate, owed: &HashSet<NaiveDate>, json: bool) -> Result<i32> {
    let t = match read_log(p, d) {
        Some(c) => {
            let (lines, rebuilt) = dispositions_of(&c);
            let moves = knowledge_mv::moves(p);
            Traced {
                lines: lines
                    .iter()
                    .map(|l| moved_note(l, &moves, &p.root))
                    .collect(),
                rebuilt,
                ..Traced::bare(d, Status::Logged)
            }
        }
        None if owed.contains(&d) => Traced::bare(d, Status::Pending),
        None => Traced::bare(d, Status::None),
    };
    let code = i32::from(t.status == Status::None);
    print_traced(&[t], json)?;
    Ok(code)
}

/// `trace` of one source path: every log line that names it, newest log first.
fn trace_path(
    p: &Profile,
    target: &str,
    done: BTreeSet<NaiveDate>,
    owed: &HashSet<NaiveDate>,
    json: bool,
) -> Result<i32> {
    // A path: a log links a vault file by its path with no `.md`, and backticks one outside it.
    let root = format!("{}/", p.root.display());
    let raw = target
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    let rel = raw.strip_prefix(&root).unwrap_or(raw);
    let key = source_key(rel);
    let moves = knowledge_mv::moves(p);
    // A page's logs name it where it was that night, so its earlier names count too.
    let needles: Vec<String> = earlier_names(&moves, &key)
        .into_iter()
        .map(|k| format!("[[{k}]]"))
        .chain([format!("[[{key}]]"), format!("`{raw}`")])
        .collect();
    // The day in the path first (a ref is compiled the night of its date), then every log.
    let dated = rel
        .split(['/', '.'])
        .find_map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
    let mut days: Vec<NaiveDate> = dated.into_iter().collect();
    days.extend(done.into_iter().rev().filter(|d| Some(*d) != dated));
    let found = logged_hits(p, days, &needles, &moves);
    if found.is_empty() {
        if let Some(d) = dated.filter(|d| owed.contains(d)) {
            print_traced(&[Traced::bare(d, Status::Pending)], json)?;
            return Ok(0);
        }
        if json {
            println!("[]");
        } else {
            println!("{key}: in no knowledge log");
        }
        return Ok(1);
    }
    print_traced(&found, json)?;
    Ok(0)
}

/// The lines of each of `days`' logs that name one of `needles`, one entry per log with any.
fn logged_hits(
    p: &Profile,
    days: Vec<NaiveDate>,
    needles: &[String],
    moves: &HashMap<String, (String, bool)>,
) -> Vec<Traced> {
    let hit = |l: &String| needles.iter().any(|n| l.contains(n.as_str()));
    let mut found = Vec::new();
    for d in days {
        // Most logs never name the target; only one that does is worth parsing.
        let Some(c) = read_log(p, d).filter(|c| needles.iter().any(|n| c.contains(n.as_str())))
        else {
            continue;
        };
        let (lines, rebuilt) = dispositions_of(&c);
        let lines: Vec<String> = lines
            .into_iter()
            .filter(hit)
            .map(|l| moved_note(&l, moves, &p.root))
            .collect();
        if !lines.is_empty() {
            found.push(Traced {
                lines,
                rebuilt,
                ..Traced::bare(d, Status::Logged)
            });
        }
    }
    found
}
