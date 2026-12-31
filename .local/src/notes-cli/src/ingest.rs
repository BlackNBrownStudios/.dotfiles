//! The chain event log: one JSONL event per line an intake step moved, filed or left, and per
//! row a CLI verb wrote, at `<state_dir>/ingest.jsonl`. It is the one source for "what happened
//! to this row": `notes log` and the inbox status page read it, and the triager's eval scores
//! against it. Hand edits never pass through here; vault git history holds those. Runtime
//! state, so it lives outside the vault, as the rule on telemetry in `notes-system` says.

use crate::config::Profile;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

/// One intake step on one line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    /// RFC 3339, local time.
    pub ts: String,
    /// Intake: `split` (a list became one line per ask, `why` its size), `moved` (outbox or Focus -> an inbox), `filed`, `dup`, `planned`, `left` (waits
    /// for the human) or `refused` (a write the CLI turned down). A verb's write to a row:
    /// `added`, `edited`, `detailed`, `tagged`, `started`, `unstarted`, `toggled` (a Focus row), `done`, `dropped`, `restored` (a dropped inbox line put back), `reopened` (its `why` is the reason the close was false), `placed` (another
    /// version on the same sheet), `rehomed` (another project), `removed` (left Focus undone),
    /// `swept` or `archived`.
    pub action: String,
    /// Where the line was: `outbox`, `focus`, or the project whose inbox held it.
    pub from: String,
    /// The project it went to; empty when it stayed.
    #[serde(default)]
    pub to: String,
    /// `human` or `agent` for a filing; empty otherwise.
    #[serde(default)]
    pub lane: String,
    /// The line's words.
    pub text: String,
    /// The join key of an intake or row-write event ([`Event::is_intake`]): the line's words folded
    /// ([`agent_core::lines::fold_line`]), stamped once on write ([`append`]), so a capture, its
    /// move and its filing join by one field before the line has a row id. Chain steps join by row
    /// id or item and carry none. [`Event::line_key`] reads it. An event that closes an outbox
    /// line (`dropped`, `answered`) sets it from that line's words even where it shows others
    /// (`outbox::closes`); a `dup` row write is keyed by its twin row and closes no line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The row id it was filed as, or the open row it joined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Why it stayed, for `left` and `refused`; how the sweep decided a `moved`, `filed` or
    /// `dup` (`#p: tag`, `id answer`, `typed`, or `model: <its why>`); a `split`'s line count; a
    /// `sweep`'s counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// For `filed`: the first row's words as filed ([`row_words`]). For `edited`: the row's new
    /// words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// Who wrote it ([`by`]).
    #[serde(default)]
    pub by: String,
    /// Which step of the chain from intake to landed the write is about: `intake` (a line
    /// moved or filed), `backlog` (a verb's write to a row), `queue` (an agent-queue item),
    /// `dispatch` (fleet-dispatch starting, reaping or settling, or `skipped`: a dispatch gate held a
    /// row or item back, `why` is `gate=<id>[ judge_call=<hex>]`) or `land` (a merge).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The channel a human's want entered by (`--want`), on the write that stamped `#requested`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
    /// For an `added` agent row: its writer, `ptask add --origin`, else the agentctl runner.
    /// [`ORIGIN_STORY`] is a story row, the board's copy of a queue item added already started,
    /// which `notes log --steps` leaves out of the backlog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// For an `added` row: the live agent-queue item whose row it overlaps (`project_tasks::overlap`),
    /// which the add holds a queued item after or flags on a running one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlaps: Option<String>,
    /// The agent-queue item the write belongs to or names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// The Claude session that wrote it, in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The pull request, `owner/repo#N` or a bare number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// The merge commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    /// For a `left` line: the projects the lines written beside it were filed to, which a
    /// later sweep that asks it again shows the router, since those lines left with their rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
}

/// `v` trimmed, or `None` when that leaves nothing.
pub fn set(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// The `--origin` agent-queue files a story row with (`file_story`): a mirror of work already
/// started, never a row that waited on the backlog.
pub const ORIGIN_STORY: &str = "agent-queue";

/// The stages the inbox page and the board channel read: intake's own lines ([`Event::new`]) and the row
/// writes ([`Event::row`], stage `backlog`). Every other ledger stage the pipeline (the factory definition's) names is
/// a chain step that `notes ingest record --stage` writes, so a stage added there stays off the page.
const INTAKE_STAGES: [&str; 2] = ["intake", "backlog"];

impl Event {
    pub fn new(action: &str, from: &str, to: &str, text: &str) -> Self {
        let (item, session, runner) = derived();
        Event {
            ts: chrono::Local::now().to_rfc3339(),
            action: action.into(),
            from: from.into(),
            to: to.into(),
            text: text.trim().into(),
            by: by(item.as_deref(), session.as_deref(), runner.as_deref()),
            stage: Some("intake".into()),
            item: set(item.as_deref()),
            session_id: set(session.as_deref()),
            ..Default::default()
        }
    }

    /// A verb's write to the row `line`, on `lane` when the write has one.
    pub fn row(action: &str, from: &str, to: &str, lane: &str, line: &str) -> Self {
        Event {
            lane: lane.into(),
            id: crate::md::row_id(line),
            // A line put on the outbox is a capture the sweep has yet to file, not a row.
            stage: Some(
                if from == "outbox" {
                    "intake"
                } else {
                    "backlog"
                }
                .into(),
            ),
            ..Event::new(action, from, to, &crate::md::task_text(line))
        }
    }

    /// `done`'s proof stamp (`pr:<N> commit:<sha>`) as the event's `pr` and `sha`.
    pub fn proof(mut self, stamp: &str) -> Self {
        let tok = |k: &str| {
            stamp
                .split_whitespace()
                .find_map(|w| w.strip_prefix(k))
                .and_then(|v| set(Some(v)))
        };
        self.pr = tok("pr:");
        self.sha = tok("commit:");
        self
    }

    /// The words a reader joins this event's line by: the stamped [`Event::key`], else the text
    /// folded. The fold fallback reads events written before the key (2026-12-07); drop it once
    /// [`KEEP_DAYS`] have passed, on or after 2026-12-15.
    pub fn line_key(&self) -> String {
        self.key
            .clone()
            .unwrap_or_else(|| agent_core::lines::fold_line(&self.text))
    }

    /// Whether it is a verb's write to a board row ([`Event::row`] from a project's board, stage
    /// `backlog`), not a step on a line that waits in the outbox or an inbox.
    pub fn is_row_write(&self) -> bool {
        self.stage.as_deref() == Some("backlog")
    }

    /// Whether the inbox page and the board channel read it: intake and row writes, not the
    /// chain steps (promote, queue, dispatch, land) that `notes ingest record --stage` writes.
    pub fn is_intake(&self) -> bool {
        self.stage
            .as_deref()
            .is_none_or(|s| INTAKE_STAGES.contains(&s))
    }
}

/// Who a write belongs to: the queue item, else the session's first 8 characters, else the
/// agentctl runner it runs under (`AGENTCTL_NAME`, so a sweep's filing is `inbox-triage`), else
/// `human`.
fn by(item: Option<&str>, session: Option<&str>, runner: Option<&str>) -> String {
    set(item)
        .or_else(|| set(session).map(|s| s.chars().take(8).collect()))
        .or_else(|| set(runner))
        .unwrap_or_else(|| "human".into())
}

/// [`by`] for this process's derived caller: the name a `#from/` tag on a session's follow-up carries.
pub fn writer() -> String {
    let (item, session, runner) = derived();
    by(item.as_deref(), session.as_deref(), runner.as_deref())
}

/// This process's item, session and runner as the derived caller names them (agent-core `caller`),
/// never the environment's say-so: the same three the row writer's class is read from.
fn derived() -> (Option<String>, Option<String>, Option<String>) {
    crate::project_tasks::Writer::parts(
        &agent_core::caller::current(),
        std::env::var("AGENTCTL_NAME")
            .ok()
            .filter(|v| !v.trim().is_empty()),
    )
}

pub fn path(p: &Profile) -> PathBuf {
    p.state_dir.join("ingest.jsonl")
}

/// The days the record keeps: a week, so judge-eval's 48h settle window leaves five days of
/// scored verdicts. It kept 30 under a fixed 32 MB cap, which at the fleet's volume held under two
/// days, so every settle-window verdict stayed pending (ar-5881).
const KEEP_DAYS: i64 = 7;
/// One day of the record at the fleet's volume, with headroom: 10.5 to 12 MB a day, measured
/// 2026-11-24..25. Thirty such days would be over 300 MB, read whole by every full reader (`notes
/// today` on each shell start, the hub page, judge-eval), so the days come down, not the cap up.
const DAY_BYTES: usize = 14 * 1024 * 1024;
/// A prune cuts the record to its last [`KEEP_DAYS`], and then to its newest [`PRUNE_TO_BYTES`]
/// when those days still run over, so the page's read stays bounded. The byte cut follows the days
/// (KEEP_DAYS of DAY_BYTES), so it never takes a day the days cut kept at normal volume.
const PRUNE_TO_BYTES: usize = KEEP_DAYS as usize * DAY_BYTES;
/// Past this size the record is pruned. It is a quarter over the cut, so a prune runs once per that
/// many bytes of appends, never on each: a rewrite replaces the file, and a `tail -F` reader
/// (coord-watch) re-reads it whole.
const MAX_BYTES: u64 = (PRUNE_TO_BYTES + PRUNE_TO_BYTES / 4) as u64;

/// Append `ev`. Best effort, like the inbox flag: a record that cannot be written must not
/// fail the move it describes, so the error goes to stderr and the write stands.
/// One `split` event for each list `from` had split, its size in `why`, and a line on stdout.
pub fn record_splits(p: &Profile, from: &str, lists: &[(String, usize)]) {
    for (text, n) in lists {
        let why = Some(format!("{n} lines"));
        record(
            p,
            &Event {
                why,
                ..Event::new("split", from, "", text)
            },
        );
        println!("{from}: split into {n} lines: {text}");
    }
}

/// Append `ev` to the JSONL file `path` as one line, making its directory, and return the file's size
/// after. One write, so two sessions appending at once cannot interleave within a line. An intake or
/// row-write event with no [`Event::key`] has it stamped here, so every writer's events carry it.
pub(crate) fn append(path: &std::path::Path, ev: &Event) -> std::io::Result<u64> {
    let keyed;
    let ev = if ev.key.is_none() && ev.is_intake() {
        keyed = Event {
            key: Some(agent_core::lines::fold_line(&ev.text)),
            ..ev.clone()
        };
        &keyed
    } else {
        ev
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let line = serde_json::to_string(ev).map_err(std::io::Error::other)?;
    f.write_all(format!("{line}\n").as_bytes())?;
    Ok(f.metadata()?.len())
}

pub fn record(p: &Profile, ev: &Event) {
    let path = path(p);
    let res = (|| -> std::io::Result<()> {
        let _one_writer = lock(&path)?;
        if append(&path, ev)? > MAX_BYTES || outlived(&path) {
            prune(&path, PRUNE_TO_BYTES)?;
        }
        Ok(())
    })();
    // `notes log` on another host reads this host's agent rows from its ledger, not this record; the
    // keyed dedupe reads its triage verdicts there too.
    crate::intake_ledger::note(p, ev);
    if let Err(e) = res {
        eprintln!("ingest record not written ({}): {e}", path.display());
    }
}

/// The lines of a fleet worker's record (`input`) this record should take: every event `have`
/// does not hold word for word, and the instant the next read starts from (two hours before the
/// newest any line of `input` carries). A line that does not read as an event is skipped.
/// A row write with no item counts too: notes sync carries the worker's sheets, never its
/// record, so fleet-bench dated a row reopened on a worker by its first add (tr-550, ar-6525).
fn lines_to_import<'a>(
    have: &std::collections::HashSet<&str>,
    input: &'a str,
) -> (Vec<&'a str>, Option<String>) {
    let mut newest: Option<(chrono::DateTime<chrono::FixedOffset>, String)> = None;
    let mut take: Vec<&str> = vec![];
    // A worker's first read, with no cursor, is its whole record: tens of thousands of lines.
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for l in input.lines() {
        let Ok(e) = serde_json::from_str::<Event>(l) else {
            continue;
        };
        if let Ok(at) = chrono::DateTime::parse_from_rfc3339(&e.ts) {
            if newest.as_ref().is_none_or(|(n, _)| at > *n) {
                newest = Some((at, e.ts.clone()));
            }
        }
        if !have.contains(l) && seen.insert(l) {
            take.push(l);
        }
    }
    // An overlap behind the newest line read: the reader compares instants as text, which misorders
    // lines across a DST change (one hour) and a line stamped just before the cursor but written
    // after it. The overlap is re-read and dropped as already held.
    let cursor = newest.map(|(at, _)| {
        (at - chrono::Duration::seconds(IMPORT_OVERLAP_SECS))
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, false)
    });
    (take, cursor)
}

/// Append the events of a fleet worker's record that this one lacks: a worker keeps its own
/// `ingest.jsonl`, so what its sessions did to an item (moved it to done, merged it) or to a
/// row (added, reopened, moved it) never reached the record the pipeline and fleet-bench read. Returns how many lines it took and the instant the
/// next read starts from, which the caller hands back to the worker's reader.
pub fn import(p: &Profile, input: &str) -> std::io::Result<(usize, Option<String>)> {
    let path = path(p);
    let _one_writer = lock(&path)?;
    // Only a missing record is empty: an unreadable one read as empty takes every line again.
    let have_text = agent_core::files::read_or_empty(&path)?;
    let have: std::collections::HashSet<&str> = have_text.lines().collect();
    let (take, newest) = lines_to_import(&have, input);
    if take.is_empty() {
        return Ok((0, newest));
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if let Some(at) = catch_up_at(&have_text, &take) {
        // Older than the overlap, appended they would end hub-core record_day's backward read early:
        // they go in at their stamps' place, and only the bytes from there on are rewritten.
        let mut last = None;
        let mut tail: Vec<(Option<chrono::DateTime<chrono::FixedOffset>>, &str)> = have_text[at..]
            .lines()
            .chain(take.iter().copied())
            .map(|l| {
                last = stamp(l).or(last);
                (last, l)
            })
            .collect();
        // Stable, so lines of one stamp keep their order.
        tail.sort_by_key(|(t, _)| *t);
        let mut text = have_text[..at].to_string();
        tail.iter().for_each(|(_, l)| text.extend([*l, "\n"]));
        // Marked first: a mark with no rewrite after it costs a re-read, a rewrite with no mark loses the lines.
        rewound(&path, at)?;
        crate::md::write_atomic(&path, &text).map_err(std::io::Error::other)?;
        return Ok((take.len(), newest));
    }
    let block: String = take.iter().map(|l| format!("{l}\n")).collect();
    // One write, as `record` does, so a session appending at once cannot interleave within a line.
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?
        .write_all(block.as_bytes())?;
    Ok((take.len(), newest))
}

/// How far behind the newest line read the next import of a worker starts ([`lines_to_import`]), so
/// how far behind the record's newest stamp an import may append a line and leave it in the order
/// hub-core `record_day` reads back through (its `IMPORT_LATE`, which is this number).
const IMPORT_OVERLAP_SECS: i64 = 2 * 3600; // mechanism: covers a DST hour and a line written after the cursor

/// The byte of `have` where the lines of `take` go in, when one of them is stamped more than
/// [`IMPORT_OVERLAP_SECS`] before the record's newest line (a worker out of reach for longer, or its
/// first read): the start of the run of lines back from the end stamped after the oldest of `take`.
/// None when an append keeps the record readable back from its end, as it does for every import
/// within the overlap, so a reader following the file (coord-watch's `tail -F`) sees no rewrite then.
fn catch_up_at(have: &str, take: &[&str]) -> Option<usize> {
    let overlap = chrono::Duration::seconds(IMPORT_OVERLAP_SECS);
    let oldest = take.iter().filter_map(|l| stamp(l)).min()?;
    // Read back only to a line more than the overlap older than the newest so far: no line is
    // stamped more than the overlap before any line ahead of it, so none before is newer.
    let mut newest = None;
    for t in have.lines().rev().filter_map(stamp) {
        if newest.is_some_and(|n| t < n - overlap) {
            break;
        }
        newest = newest.max(Some(t));
    }
    if oldest >= newest? - overlap {
        return None;
    }
    let mut at = have.len();
    while at > 0 {
        let end = have[..at].strip_suffix('\n').map_or(at, str::len);
        let start = have[..end].rfind('\n').map_or(0, |i| i + 1);
        if stamp(&have[start..end]).is_some_and(|t| t <= oldest) {
            break;
        }
        at = start;
    }
    Some(at)
}

/// Lower the record's rewind mark to `at`: the lowest byte of the record rewritten since its reader
/// took the mark. The bytes before it are as they were, so fleet-dispatch `pull_live`, which reads
/// the record from a byte offset, steps that offset back to the mark (taking it by a rename), and an
/// imported line older than its offset is still read. Written under the record's lock.
fn rewound(path: &std::path::Path, at: usize) -> std::io::Result<()> {
    let mark = path.with_extension("rewound");
    // A mark that does not read or parse is 0, the whole record re-read: kept as `at` it could raise a
    // lower mark it hid and lose lines, and an error would leave it unhealed and stop every import.
    let at = match agent_core::files::read_or_empty(&mark) {
        Ok(s) if s.is_empty() => at,
        Ok(s) => s.trim().parse::<usize>().map_or(0, |w| w.min(at)),
        Err(_) => 0,
    };
    crate::md::write_atomic(&mark, &format!("{at}\n")).map_err(std::io::Error::other)
}

/// Keep the events of the last [`KEEP_DAYS`], then only the newest lines that fit in `keep_bytes`,
/// newest by stamp, not by place: `import` appends a worker's older lines at the end, and a cut by
/// place dropped this machine's later lines and kept them (ar-4902: 28 closes lost, chain drift).
/// The kept lines are written in stamp order. A line with no stamp is dated by the line before it.
fn prune(path: &std::path::Path, keep_bytes: usize) -> std::io::Result<()> {
    let cut = chrono::Local::now().fixed_offset() - chrono::Duration::days(KEEP_DAYS);
    let text = fs::read_to_string(path)?;
    let mut last = None;
    let mut recent: Vec<(chrono::DateTime<chrono::FixedOffset>, &str)> = text
        .lines()
        .filter_map(|l| {
            last = stamp(l).or(last);
            last.map(|t| (t, l))
        })
        .filter(|(t, _)| *t >= cut)
        .collect();
    // Stable, so lines of one stamp keep their order.
    recent.sort_by_key(|(t, _)| *t);
    let mut size = 0;
    let from = recent
        .iter()
        .rposition(|(_, l)| {
            size += l.len() + 1;
            size > keep_bytes
        })
        .map_or(0, |i| i + 1);
    let kept: String = recent[from..]
        .iter()
        .map(|(_, l)| format!("{l}\n"))
        .collect();
    crate::md::write_atomic(path, &kept).map_err(std::io::Error::other)
}

/// The lock every writer of the record holds: `record` and `import` around each append, and a prune
/// around its read and rename, so a line appended between the two is never lost. The age prune
/// ([`outlived`]) runs that rewrite daily on every machine, where the size one ran rarely (ar-7910).
fn lock(path: &std::path::Path) -> std::io::Result<crate::md::FileLock> {
    crate::md::lock_file(&path.with_extension("lock")).map_err(std::io::Error::other)
}

/// Whether the record's first line is more than a day past [`KEEP_DAYS`], so a prune runs about once
/// a day on age as well as on size. A worker's own appends never reach [`MAX_BYTES`], so its record
/// kept every day it ever wrote; once it took the fleet lease, the closes of its worker-era items,
/// written on the old holder and pruned there, were never in it, and fleet-bench read each as chain
/// drift for good: 27 on razer-laptop, from 11-18 on 2026-12-07 (ar-7910). After a prune the first
/// line is the oldest, so it is the one to read.
fn outlived(path: &std::path::Path) -> bool {
    use std::io::BufRead;
    let mut first = String::new();
    fs::File::open(path)
        .and_then(|f| std::io::BufReader::new(f).read_line(&mut first))
        .is_ok_and(|_| {
            stamp(&first).is_some_and(|t| {
                t < chrono::Local::now().fixed_offset() - chrono::Duration::days(KEEP_DAYS + 1)
            })
        })
}

/// The `ts` a record line opens with (`{"ts":"<RFC 3339>",...`), any zone.
fn stamp(l: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let rest = l.strip_prefix("{\"ts\":\"")?;
    chrono::DateTime::parse_from_rfc3339(&rest[..rest.find('"')?]).ok()
}

/// Every event on `day` (`YYYY-MM-DD`), oldest first. A line that does not parse is skipped.
/// `ts` is serialized first, so a line from another day is passed over without parsing it:
/// `notes today` reads this on every shell start. Only tests read it whole.
#[cfg(test)]
pub fn on_day(p: &Profile, day: &str) -> Vec<Event> {
    read_day(p, day).0
}

fn read_day(p: &Profile, day: &str) -> (Vec<Event>, Vec<Reject>) {
    let head = format!("{{\"ts\":\"{day}");
    read(p, |l| l.starts_with(&head))
}

/// Every event the record holds, oldest first.
pub fn all(p: &Profile) -> Vec<Event> {
    read(p, |_| true).0
}

/// The events whose record line `keep` takes, oldest first: a cheap read of the whole record for
/// one kind of event.
pub fn matching(p: &Profile, keep: impl Fn(&str) -> bool) -> Vec<Event> {
    read(p, keep).0
}

fn read_since(p: &Profile, days: i64) -> (Vec<Event>, Vec<Reject>) {
    let cut = (chrono::Local::now() - chrono::Duration::days(days - 1))
        .format("%Y-%m-%d")
        .to_string();
    read(p, |l| l.get(7..17).is_some_and(|d| d >= &cut[..]))
}

/// A line of the record that does not read as an event (a torn write), as `notes log --json`
/// prints it so comms-lint counts it: dated by the event before it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Reject {
    pub ts: String,
    pub text: String,
    pub reject: &'static str,
}

/// The record's bytes: none when there is no record; any other failure is the error.
fn record_bytes(p: &Profile) -> std::io::Result<Vec<u8>> {
    match fs::read(path(p)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        r => r,
    }
}

/// Each line of `bytes`, `Err` holding a line that is not UTF-8, so one bad byte costs its line
/// and not the record.
fn record_lines(bytes: &[u8]) -> impl Iterator<Item = Result<&str, std::borrow::Cow<'_, str>>> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| std::str::from_utf8(l).map_err(|_| String::from_utf8_lossy(l)))
}

/// The record's lines that `keep` picks, as events, and the ones that do not read.
fn read(p: &Profile, keep: impl Fn(&str) -> bool) -> (Vec<Event>, Vec<Reject>) {
    let (mut events, mut rejects) = (vec![], vec![]);
    // A record that does not read is one reject `notes log` shows, and a line on stderr for the
    // callers that keep only events: silence would read as a quiet record.
    let bytes = record_bytes(p).unwrap_or_else(|e| {
        let text = format!("{}: {e}", path(p).display());
        eprintln!("notes: the record does not read: {text}");
        rejects.push(Reject {
            ts: String::new(),
            text,
            reject: "a record that does not read",
        });
        vec![]
    });
    for line in record_lines(&bytes) {
        let (l, reject) = match &line {
            Ok(l) => (*l, "a record line that does not read as an event"),
            Err(l) => (l.as_ref(), "a record line that is not UTF-8"),
        };
        if !keep(l) {
            continue;
        }
        // A line made UTF-8 by replacement is no event even when it parses as one.
        match serde_json::from_str::<Event>(l) {
            Ok(e) if line.is_ok() => events.push(e),
            _ => rejects.push(Reject {
                ts: events
                    .last()
                    .map(|e: &Event| e.ts.clone())
                    .unwrap_or_default(),
                text: l.to_string(),
                reject,
            }),
        }
    }
    // Oldest first by instant, whatever order the lines came in: an imported worker event is
    // appended after newer local ones.
    events.sort_by_key(|e| chrono::DateTime::parse_from_rfc3339(&e.ts).ok());
    (events, rejects)
}

/// What `notes log` shows: every set field narrows it.
#[derive(Default)]
pub struct Filter {
    pub project: Option<String>,
    pub id: Option<String>,
    pub action: Option<String>,
    pub by: Option<String>,
    pub item: Option<String>,
}

impl Filter {
    /// A filter on the flags of `notes log`; a project is read through its canonical name.
    pub fn new(
        project: Option<String>,
        id: Option<String>,
        action: Option<String>,
        by: Option<String>,
        item: Option<String>,
    ) -> Self {
        Filter {
            project: project.map(|n| project_map::canonical(&n)),
            id,
            action,
            by,
            item,
        }
    }

    fn is_empty(&self) -> bool {
        self.project.is_none()
            && self.id.is_none()
            && self.action.is_none()
            && self.by.is_none()
            && self.item.is_none()
    }

    fn hits(&self, e: &Event) -> bool {
        let is = |want: &Option<String>, got: &str| want.as_deref().is_none_or(|w| w == got);
        self.project
            .as_deref()
            .is_none_or(|w| e.from == w || e.to == w)
            && self
                .id
                .as_deref()
                .is_none_or(|w| e.id.as_deref() == Some(w))
            && is(&self.action, &e.action)
            && is(&self.by, &e.by)
            && self
                .item
                .as_deref()
                .is_none_or(|w| e.item.as_deref() == Some(w))
    }
}

/// One event as `notes log` prints it.
pub fn log_line(e: &Event) -> String {
    let at = e.ts.get(..16).unwrap_or(&e.ts).replace('T', " ");
    let id = e.id.as_deref().map(|i| format!(" {i}")).unwrap_or_default();
    let place = match (e.from.as_str(), e.to.as_str()) {
        (f, t) if t.is_empty() || t == f => f.to_string(),
        (f, t) => format!("{f} -> {t}"),
    };
    let lane = if e.lane.is_empty() {
        String::new()
    } else {
        format!(" ({})", e.lane)
    };
    let by = if e.by.is_empty() {
        String::new()
    } else {
        format!(" by {}", e.by)
    };
    let words = e.row.as_deref().unwrap_or(&e.text);
    let why = e
        .why
        .as_deref()
        .map(|w| format!(" [{w}]"))
        .unwrap_or_default();
    format!("{at} {}{id} {place}{lane}{by}: {words}{why}", e.action)
}

/// The events `notes log` prints: this machine's record of `day` or the last `days`, plus the
/// agent rows other hosts added or filed then ([`crate::intake_ledger::elsewhere`]), oldest first.
pub(crate) fn log_events(
    p: &Profile,
    day: Option<&str>,
    days: Option<i64>,
) -> (Vec<Event>, Vec<Reject>) {
    let today = chrono::Local::now().date_naive();
    let (mut events, rejects, span) = match day {
        Some(d) => {
            let (e, r) = read_day(p, d);
            let on = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
            (e, r, on.map(|d| (d, d)))
        }
        None => {
            // `--days 0` or less reads nothing, as it always has.
            let n = days.unwrap_or(1);
            let (e, r) = read_since(p, n);
            let span = (n >= 1).then(|| (today - chrono::Duration::days(n - 1), today));
            (e, r, span)
        }
    };
    if let Some((from, to)) = span {
        add_elsewhere(
            p,
            &mut events,
            crate::intake_ledger::elsewhere(p, from, to),
            from,
            to,
        );
    }
    (events, rejects)
}

/// Add `more`, the other hosts' ledger lines of `from..=to`, to `events`, this machine's record,
/// skipping each line the record already holds, and sort the result oldest first.
fn add_elsewhere(
    p: &Profile,
    events: &mut Vec<Event>,
    more: Vec<(String, Event)>,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) {
    if more.is_empty() {
        return;
    }
    // `import` copies a worker's record into this one word for word, and its ledger line
    // is that same line, so a row import already delivered is held and not added again.
    // Only the span's lines are hashed (the record keeps a week), a day wider each side: a line's
    // `ts` is its writer's zone and the ledger picks it by its local day (`intake_ledger::others`).
    let one = chrono::Duration::days(1);
    let (lo, hi) = ((from - one).to_string(), (to + one).to_string());
    // The bytes `read` took: a line it could not take is in no event, so its ledger copy is added;
    // a record that does not read gave no events, so every ledger line is new to them.
    let bytes = record_bytes(p).unwrap_or_default();
    let held: std::collections::HashSet<&str> = record_lines(&bytes)
        .filter_map(Result::ok)
        .filter(|l| l.get(7..17).is_some_and(|d| d >= &lo[..] && d <= &hi[..]))
        .collect();
    let before = events.len();
    events.extend(
        more.into_iter()
            .filter(|(l, _)| !held.contains(l.as_str()))
            .map(|(_, e)| e),
    );
    if events.len() > before {
        by_time(events);
    }
}

/// Every intake record of `day` the fleet holds: this machine's, plus the agent rows other hosts
/// added or filed ([`log_events`]). The daily note's Intake reads it, so it agrees with `notes log`.
pub fn fleet_day(p: &Profile, day: &str) -> Vec<Event> {
    log_events(p, Some(day), None).0
}

/// Oldest first, stable: a stamp that does not read takes the one before it, so a malformed line
/// stays beside its neighbours instead of jumping to the top.
fn by_time(events: &mut Vec<Event>) {
    let mut last = None;
    let mut keyed: Vec<_> = std::mem::take(events)
        .into_iter()
        .map(|e| {
            let at = chrono::DateTime::parse_from_rfc3339(&e.ts).ok().or(last);
            last = at;
            (at, e)
        })
        .collect();
    keyed.sort_by_key(|(at, _)| *at);
    events.extend(keyed.into_iter().map(|(_, e)| e));
}

/// `notes log`: the events of `day`, or of the last `days`, today when neither is given.
pub fn log(
    p: &Profile,
    day: Option<&str>,
    days: Option<i64>,
    filter: &Filter,
    json: bool,
) -> anyhow::Result<i32> {
    let (events, rejects) = log_events(p, day, days);
    print(events.iter().filter(|e| filter.hits(e)), json)?;
    // A line that does not read has no fields to filter on, so only the unfiltered log has it.
    if json && filter.is_empty() {
        for r in &rejects {
            println!("{}", serde_json::to_string(r)?);
        }
    }
    Ok(0)
}

/// `notes log --trace`: one line's whole path, capture to merge. The seeds are the events whose
/// words hold `words` (any case) or whose row id is `words`; the trace is every event of the
/// rows they were filed as or joined, and of the queue items those rows became, oldest first.
/// It reads this whole record plus every event the other hosts' ledgers keep
/// ([`crate::intake_ledger::for_trace`]), so a line triaged on another machine shows its verdict
/// here: a dropped `epic: new` proposal read `pending` on every machine but the triager's (ar-8474).
pub fn trace(p: &Profile, words: &str, json: bool) -> anyhow::Result<i32> {
    let hits = trace_events(p, words);
    if hits.is_empty() {
        // `--json` is the machine read (plan_epic_verdicts): no event is an empty stream, a result
        // and not a failure, so a caller reads the exit code alone and never this message's words,
        // which changed once (#5294) and made every `epic: new` plan read unknown.
        if json {
            return Ok(0);
        }
        eprintln!(
            "no event matches '{words}' in this record ({KEEP_DAYS} days) or the other hosts' intake ledgers ({} days)",
            crate::intake_ledger::KEEP_DAYS
        );
        return Ok(1);
    }
    print(&hits, json)?;
    Ok(0)
}

/// The events `notes log --trace <words>` prints, oldest first.
pub(crate) fn trace_events(p: &Profile, words: &str) -> Vec<Event> {
    let mut events = all(p);
    let to = chrono::Local::now().date_naive();
    let from = to - chrono::Duration::days(crate::intake_ledger::KEEP_DAYS);
    let more = crate::intake_ledger::for_trace(p, from, to);
    add_elsewhere(p, &mut events, more, from, to);
    traced(&events, words).into_iter().cloned().collect()
}

/// The events as `notes log` prints them: a line each, or one JSON object each.
fn print<'a>(events: impl IntoIterator<Item = &'a Event>, json: bool) -> anyhow::Result<()> {
    for e in events {
        if json {
            println!("{}", serde_json::to_string(e)?);
        } else {
            println!("{}", log_line(e));
        }
    }
    Ok(())
}

fn traced<'a>(events: &'a [Event], words: &str) -> Vec<&'a Event> {
    use std::collections::HashSet;
    let want = words.trim().to_lowercase();
    if want.is_empty() {
        return vec![];
    }
    let says = |e: &Event| {
        e.text.to_lowercase().contains(&want)
            || e.row
                .as_deref()
                .is_some_and(|r| r.to_lowercase().contains(&want))
    };
    let ids: HashSet<&str> = events
        .iter()
        .filter(|e| says(e) || e.id.as_deref() == Some(want.as_str()))
        .filter_map(|e| e.id.as_deref())
        .collect();
    let of_ids = |e: &&Event| e.id.as_deref().is_some_and(|i| ids.contains(i));
    let items: HashSet<&str> = events
        .iter()
        .filter(of_ids)
        .filter_map(|e| e.item.as_deref())
        .collect();
    // The words the rows were filed from, so an id's trace starts at the capture (its `moved`).
    let lines: HashSet<&str> = events
        .iter()
        .filter(of_ids)
        .filter(|e| matches!(e.action.as_str(), "filed" | "dup"))
        .map(|e| e.text.as_str())
        .collect();
    events
        .iter()
        .filter(|e| {
            says(e)
                || of_ids(e)
                || (e.is_intake() && lines.contains(e.text.as_str()))
                || e.item.as_deref().is_some_and(|i| items.contains(i))
        })
        .collect()
}

/// A row's words as the record keeps them: its text without the hashtags, so a tag edit
/// (`#plan` off, a size) leaves them as filed, and a new type, area or title does not.
pub fn row_words(line: &str) -> String {
    let text = crate::md::task_text(line);
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One byte that is not UTF-8 in the record: an import stops with the record as it was, since
    /// read as empty it would add every line a second time; a reader skips that line, reports it
    /// and reads the rest.
    #[test]
    fn a_bad_byte_in_the_record_stops_an_import_and_costs_a_reader_one_line() {
        let dir = std::env::temp_dir().join(format!("ingest-bad-byte-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let ev = Event::new("filed", "outbox", "nc", "a row");
        record(&p, &ev);
        let mut bad = format!("{{\"ts\":\"{}\",\"text\":\"caf", ev.ts).into_bytes();
        bad.extend(b"\xe9\"}\n");
        fs::OpenOptions::new()
            .append(true)
            .open(path(&p))
            .unwrap()
            .write_all(&bad)
            .unwrap();
        record(&p, &Event::new("filed", "outbox", "nc", "after it"));
        let before = fs::read(path(&p)).unwrap();
        let line = String::from_utf8_lossy(&before)
            .lines()
            .next()
            .unwrap()
            .to_string();
        let err = import(&p, &format!("{line}\n")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(fs::read(path(&p)).unwrap(), before, "nothing added twice");
        let (events, rejects) = read_since(&p, 1);
        let texts: Vec<&str> = events.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["a row", "after it"]);
        assert_eq!(rejects.len(), 1);
        assert_eq!(rejects[0].reject, "a record line that is not UTF-8");
        assert_eq!(rejects[0].ts, ev.ts, "dated by the event before it");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A rewind mark that does not read heals to 0, a whole re-read, and never stops the import.
    #[test]
    fn a_bad_rewind_mark_heals_to_zero() {
        let dir = std::env::temp_dir().join(format!("ingest-bad-mark-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let record = dir.join("ingest.jsonl");
        let mark = record.with_extension("rewound");
        rewound(&record, 50).unwrap();
        rewound(&record, 80).unwrap();
        assert_eq!(
            fs::read_to_string(&mark).unwrap(),
            "50\n",
            "the lowest kept"
        );
        fs::write(&mark, b"4\xff\n").unwrap();
        rewound(&record, 50).unwrap();
        assert_eq!(fs::read_to_string(&mark).unwrap(), "0\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_takes_every_line_it_lacks_row_writes_too_and_reports_the_newest_instant() {
        let line = |ts: &str, item: Option<&str>| {
            serde_json::to_string(&Event {
                ts: ts.to_string(),
                item: item.map(str::to_string),
                ..Event::new("item-moved", "ar", "done", "t")
            })
            .unwrap()
        };
        let held = line("2026-11-23T12:00:00-08:00", Some("a"));
        let new = line("2026-11-23T12:05:00-08:00", Some("a"));
        // A row write (a reopen, no item) is taken too: the worker's sync carries its sheet, not
        // this record (tr-550, ar-6525).
        let itemless = line("2026-11-23T12:09:00-08:00", None);
        let input = format!("{held}\n{new}\n{itemless}\nnot json\n");
        let have = std::collections::HashSet::from([held.as_str()]);
        let (take, newest) = lines_to_import(&have, &input);
        assert_eq!(take, vec![new.as_str(), itemless.as_str()]);
        assert_eq!(
            newest.as_deref(),
            Some("2026-11-23T10:09:00.000000000-08:00")
        );
        let (again, _) = lines_to_import(
            &std::collections::HashSet::from([held.as_str(), new.as_str(), itemless.as_str()]),
            &input,
        );
        assert!(again.is_empty());
        // The same line twice in one input is taken once.
        let doubled = format!("{new}\n{new}\n");
        let (twice, _) = lines_to_import(&Default::default(), &doubled);
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn a_catch_up_import_goes_in_at_its_stamps_and_marks_the_byte_it_rewrote_from() {
        let dir = std::env::temp_dir().join(format!("ingest-catch-up-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
        let line = |hm: &str| {
            serde_json::to_string(&Event {
                ts: format!("2026-12-16T{hm}:00-08:00"),
                ..Event::new("item-moved", "ar", "done", hm)
            })
            .unwrap()
        };
        let mark = || fs::read_to_string(path(&p).with_extension("rewound")).ok();
        let texts = || -> Vec<String> {
            fs::read_to_string(path(&p))
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
                .collect()
        };
        let head = format!("{}\n", line("08:00"));
        fs::write(
            path(&p),
            format!(
                "{head}{}\n{}\n{}\n",
                line("12:00"),
                line("13:00"),
                line("14:00")
            ),
        )
        .unwrap();
        // NEGATIVE CONTROL: a line within the overlap of the newest is appended, and nothing is marked.
        import(&p, &line("12:30")).unwrap();
        assert_eq!(texts(), ["08:00", "12:00", "13:00", "14:00", "12:30"]);
        assert_eq!(mark(), None);
        // A worker out of reach since 09:00 comes back: its lines go in at their stamps, every line
        // from the first one stamped after its oldest is in stamp order, and the bytes before stay.
        import(&p, &format!("{}\n{}\n", line("09:00"), line("13:30"))).unwrap();
        let after = [
            "08:00", "09:00", "12:00", "12:30", "13:00", "13:30", "14:00",
        ];
        assert_eq!(texts(), after);
        assert!(fs::read_to_string(path(&p)).unwrap().starts_with(&head));
        assert_eq!(
            mark().as_deref(),
            Some(format!("{}\n", head.len()).as_str())
        );
        // In stamp order, hub-core record_day's backward read reaches 08:00 for a window from 10:00.
        // A later catch-up from further on keeps the lower mark for the reader that has not taken it.
        import(&p, &line("11:00")).unwrap();
        assert_eq!(texts()[2], "11:00");
        assert_eq!(
            mark().as_deref(),
            Some(format!("{}\n", head.len()).as_str())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_trace_follows_a_line_to_its_row_and_the_item_it_became() {
        let ev = |action: &str, text: &str, id: Option<&str>, item: Option<&str>| Event {
            id: id.map(str::to_string),
            item: item.map(str::to_string),
            ..Event::new(action, "outbox", "demo", text)
        };
        let record = vec![
            ev("moved", "The menu Flickers", None, None),
            ev("filed", "The menu Flickers", Some("de-4"), None),
            ev("filed", "an unrelated line", Some("de-5"), None),
            ev("started", "fix(ui): no flicker", Some("de-4"), None),
            ev("item-added", "no flicker", Some("de-4"), Some("fix-menu")),
            ev("merged", "PR 12", None, Some("fix-menu")),
            ev("merged", "PR 13", None, Some("other")),
        ];
        let actions = |words: &str| -> Vec<String> {
            traced(&record, words)
                .iter()
                .map(|e| format!("{} {}", e.action, e.text))
                .collect()
        };
        let path = [
            "moved The menu Flickers",
            "filed The menu Flickers",
            "started fix(ui): no flicker",
            "item-added no flicker",
            "merged PR 12",
        ];
        assert_eq!(actions("menu flickers"), path);
        assert_eq!(actions("de-4"), path);
        assert!(actions("  ").is_empty());
        assert!(actions("nothing like it").is_empty());
    }

    #[test]
    fn a_write_belongs_to_the_queue_item_then_the_session_then_the_runner_then_the_human() {
        let r = Some("inbox-triage");
        assert_eq!(by(Some("fix-menu"), Some("6e736295-7629"), r), "fix-menu");
        assert_eq!(by(None, Some("6e736295-7629"), r), "6e736295");
        assert_eq!(by(None, None, r), "inbox-triage");
        assert_eq!(by(Some(" "), None, Some("")), "human");
        assert_eq!(by(None, None, None), "human");
    }

    #[test]
    fn a_row_write_is_the_backlog_stage_and_done_carries_its_pr_and_sha() {
        let e = Event::row("done", "ar", "", "agent", "- [x] a <!-- id:ar-1 -->")
            .proof("pr:1080 commit:becad5bb1234");
        assert_eq!(e.stage.as_deref(), Some("backlog"));
        assert_eq!(e.id.as_deref(), Some("ar-1"));
        let capture = Event::row("added", "outbox", "", "", "- [ ] a capture");
        assert_eq!(capture.stage.as_deref(), Some("intake"));
        assert_eq!(
            (e.pr.as_deref(), e.sha.as_deref()),
            (Some("1080"), Some("becad5bb1234"))
        );
        let u = Event::row("done", "ar", "", "agent", "- [x] a").proof("unverified: no PR");
        assert_eq!((u.pr, u.sha), (None, None));
    }

    #[test]
    fn only_intake_and_row_writes_are_intake() {
        let mut e = Event::new("filed", "outbox", "ar", "t");
        assert!(e.is_intake());
        e.stage = None;
        assert!(e.is_intake(), "a line from before stage");
        let reg = crate::stages::Registry::fixture();
        let chain: Vec<&str> = reg.ledger_stages().filter(|s| *s != "intake").collect();
        assert_eq!(chain, ["promote", "dispatch", "land", "queue"]);
        for s in chain {
            e.stage = Some(s.into());
            assert!(!e.is_intake(), "{s}");
        }
        e.stage = Some("backlog".into());
        assert!(e.is_intake(), "a row write");
        let json = serde_json::to_string(&Event::new("left", "a", "", "t")).unwrap();
        assert!(
            !json.contains("\"pr\""),
            "unset chain fields stay off the line: {json}"
        );
    }

    #[test]
    fn a_line_from_before_by_still_parses() {
        let old = r#"{"ts":"2026-11-05T10:53:09-08:00","action":"filed","from":"a","text":"t"}"#;
        assert_eq!(serde_json::from_str::<Event>(old).unwrap().by, "");
    }

    #[test]
    fn a_log_line_says_what_where_who_and_why() {
        let mut e = Event::row(
            "rehomed",
            "ucp",
            "home-config",
            "agent",
            "- [ ] fix(runners): a pool #low <!-- id:ar-302 -->",
        );
        e.ts = "2026-11-05T11:14:50-08:00".into();
        e.by = "6e736295".into();
        e.why = Some("hosts live there".into());
        assert_eq!(
            log_line(&e),
            "2026-11-05 11:14 rehomed ar-302 ucp -> home-config (agent) by 6e736295: \
             fix(runners): a pool [hosts live there]"
        );
    }

    #[test]
    fn a_filter_matches_either_end_of_a_move_and_narrows_on_each_field() {
        let e = Event::row("rehomed", "ucp", "hc", "agent", "- [ ] a <!-- id:ucp-1 -->");
        let f = |project: Option<&str>, id: Option<&str>| Filter {
            project: project.map(Into::into),
            id: id.map(Into::into),
            ..Default::default()
        };
        assert!(f(None, None).hits(&e));
        let mut q = e.clone();
        q.item = Some("p5".into());
        let it = |i: &str| Filter {
            item: Some(i.into()),
            ..Default::default()
        };
        assert!(it("p5").hits(&q) && !it("p6").hits(&q) && !it("p5").hits(&e));
        assert!(f(Some("ucp"), None).hits(&e));
        assert!(f(Some("hc"), Some("ucp-1")).hits(&e));
        assert!(!f(Some("other"), None).hits(&e));
        assert!(!f(None, Some("ucp-2")).hits(&e));
    }

    #[test]
    fn a_json_trace_that_matches_nothing_is_an_empty_stream_and_exit_0_the_text_one_fails() {
        // plan_epic_verdicts reads `--trace --json` by its exit code: a no-match exit 1 there was
        // read by its words, and when #5294 reworded them every `epic: new` plan read unknown.
        let dir = std::env::temp_dir().join(format!("ingest-trace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        record(&p, &Event::new("added", "outbox", "", "an unrelated line"));
        assert_eq!(trace(&p, "#plan/never-proposed", true).unwrap(), 0);
        assert_eq!(trace(&p, "#plan/never-proposed", false).unwrap(), 1);
        assert_eq!(trace(&p, "unrelated", true).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn events_round_trip_and_read_back_by_day() {
        let dir = std::env::temp_dir().join(format!("ingest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let mut ev = Event::new("filed", "outbox", "dodginballs", " the gun sound is late ");
        ev.lane = "human".into();
        ev.id = Some("db-12".into());
        record(&p, &ev);
        let mut old = Event::new("left", "nc", "", "a thought");
        old.ts = "2026-01-01T09:00:00-08:00".into();
        record(&p, &old);
        let got = on_day(&p, &ev.ts[..10]);
        assert_eq!(
            got,
            vec![Event {
                text: "the gun sound is late".into(),
                key: Some("the gun sound is late".into()),
                ..ev
            }]
        );
        assert_eq!(on_day(&p, "2026-01-01").len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prune_whose_kept_days_still_run_over_keeps_only_the_newest_bytes() {
        let dir = std::env::temp_dir().join(format!("ingest-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        for n in 0..10 {
            record(
                &p,
                &Event::new("filed", "outbox", "nc", &format!("row {n}")),
            );
        }
        let before = fs::read_to_string(path(&p)).unwrap();
        // The newest three lines exactly: a stamp's fraction is trimmed, so lines differ in length.
        let target: usize = before.lines().rev().take(3).map(|l| l.len() + 1).sum();
        prune(&path(&p), target).unwrap();
        let after = fs::read_to_string(path(&p)).unwrap();
        assert!(after.len() <= target, "cut under the target");
        let texts: Vec<String> = after
            .lines()
            .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
            .collect();
        assert_eq!(
            texts,
            ["row 7", "row 8", "row 9"],
            "the newest kept, in order"
        );
        prune(&path(&p), usize::MAX).unwrap();
        assert_eq!(
            fs::read_to_string(path(&p)).unwrap(),
            after,
            "under the target, nothing goes"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_record_a_day_past_keep_days_is_pruned_on_its_next_append_however_small() {
        let dir = std::env::temp_dir().join(format!("ingest-prune-age-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
        let line = |days: i64, t: &str| {
            let mut e = Event::new("item-moved", "ar", "review", t);
            e.ts = (chrono::Local::now().fixed_offset() - chrono::Duration::hours(days * 24))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            serde_json::to_string(&e).unwrap() + "\n"
        };
        // NEGATIVE CONTROL: a first line inside KEEP_DAYS and a day leaves a small record whole.
        let young = line(KEEP_DAYS, "edge") + &line(1, "kept");
        fs::write(path(&p), &young).unwrap();
        assert!(!outlived(&path(&p)));
        // A worker's record far under MAX_BYTES whose first line is 12 days old: a worker-era move
        // whose close only the old lease holder wrote (ar-7910).
        let old = line(12, "worker-era") + &line(1, "kept");
        fs::write(path(&p), &old).unwrap();
        assert!(outlived(&path(&p)));
        record(&p, &Event::new("filed", "outbox", "nc", "new"));
        let texts: Vec<String> = fs::read_to_string(path(&p))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
            .collect();
        assert_eq!(
            texts,
            ["kept", "new"],
            "the days past KEEP_DAYS go, the rest stays"
        );
        assert!(
            !outlived(&path(&p)),
            "a pruned record waits a day for the next"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prune_keeps_a_record_of_keep_days_at_normal_volume_whole() {
        let dir = std::env::temp_dir().join(format!("ingest-prune-days-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
        // The top day measured (2026-11-24..25), as one line an hour back to KEEP_DAYS ago. Under the
        // old 16 MB cut this kept the newest day and a third and lost the rest (ar-5881).
        let normal_day = 12 * 1024 * 1024;
        let hours = KEEP_DAYS * 24 - 1;
        let pad = "x".repeat(normal_day / 24);
        let now = chrono::Local::now().fixed_offset();
        let text: String = (0..=hours)
            .rev()
            .map(|h| {
                let mut e = Event::new("item-set", "ar", "", &pad);
                e.ts = (now - chrono::Duration::hours(h))
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
                serde_json::to_string(&e).unwrap() + "\n"
            })
            .collect();
        assert!(
            text.len() as u64 <= MAX_BYTES,
            "a normal week does not trip a prune by itself"
        );
        fs::write(path(&p), &text).unwrap();
        prune(&path(&p), PRUNE_TO_BYTES).unwrap();
        let after = fs::read_to_string(path(&p)).unwrap();
        assert_eq!(after.lines().count() as i64, hours + 1, "every hour kept");
        assert_eq!(
            after.lines().next().and_then(stamp),
            text.lines().next().and_then(stamp),
            "the first day intact"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prune_cuts_by_stamp_so_an_imported_older_block_goes_before_newer_local_lines() {
        let dir = std::env::temp_dir().join(format!("ingest-prune-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
        // This machine stamps in its own zone (-08:00 here), a worker's import in UTC: compared as
        // text, 2026-11-25T01:00-08:00 sorts before 2026-11-25T03:00Z though it is six hours later.
        let pst = chrono::FixedOffset::west_opt(8 * 3600).unwrap();
        let line = |h: i64, utc: bool, t: &str| {
            let at = chrono::Utc::now() - chrono::Duration::hours(h);
            let mut e = Event::new("filed", "outbox", "nc", t);
            e.ts = if utc {
                at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
            } else {
                at.with_timezone(&pst)
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            };
            serde_json::to_string(&e).unwrap()
        };
        // This machine's lines, then a worker's older block appended by import, as the record holds them.
        let text = [
            line(3, false, "local a"),
            line(2, false, "local b"),
            line(1, false, "local c"),
            line(5, true, "worker x"),
            line(4, true, "worker y"),
        ]
        .join("\n")
            + "\n";
        fs::write(path(&p), &text).unwrap();
        let three: usize = text.lines().take(3).map(|l| l.len() + 1).sum();
        prune(&path(&p), three).unwrap();
        let texts: Vec<String> = fs::read_to_string(path(&p))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
            .collect();
        // A cut by place (the code before ar-4902) kept local c and the worker's block; one by stamp text
        // kept the worker's UTC lines over this machine's newer -08:00 ones.
        assert_eq!(
            texts,
            ["local a", "local b", "local c"],
            "the newest by stamp, in stamp order"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_line_is_a_reject_dated_by_the_event_before_it() {
        let dir = std::env::temp_dir().join(format!("ingest-torn-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        let ev = Event::new("filed", "outbox", "nc", "a row");
        record(&p, &ev);
        let day = &ev.ts[..10];
        let torn = format!("{{\"ts\":\"{day}T23:59:00-08:00\",\"action\":\"fi");
        let mut f = fs::OpenOptions::new().append(true).open(path(&p)).unwrap();
        writeln!(f, "{torn}").unwrap();
        let (events, rejects) = read_since(&p, 1);
        assert_eq!(events.len(), 1);
        assert_eq!(rejects.len(), 1);
        assert_eq!(
            (rejects[0].ts.as_str(), rejects[0].text.as_str()),
            (ev.ts.as_str(), torn.as_str())
        );
        assert!(read_day(&p, day).1.len() == 1, "the day read keeps it too");
        assert_eq!(all(&p).len(), 1, "callers that want events see only events");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_capture_its_move_its_filing_and_a_row_write_share_one_key_and_a_chain_step_has_none() {
        let dir = std::env::temp_dir().join(format!("ingest-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let p = crate::config::test_profile(dir.to_str().unwrap());
        record(
            &p,
            &Event::new("added", "outbox", "", "#agent Fix the flaky test #p:ar"),
        );
        record(
            &p,
            &Event::new("moved", "outbox", "ar", "Fix the flaky test #p:ar"),
        );
        record(
            &p,
            &Event {
                id: Some("ar-1".into()),
                ..Event::new("filed", "ar", "ar", "fix the flaky test")
            },
        );
        record(
            &p,
            &Event {
                id: Some("ar-1".into()),
                stage: Some("backlog".into()),
                ..Event::new("refused", "ar", "", "Fix the flaky test")
            },
        );
        record(
            &p,
            &Event {
                stage: Some("queue".into()),
                ..Event::new("item-added", "ar", "running", "fix the flaky test")
            },
        );
        let evs = all(&p);
        let keys: Vec<Option<&str>> = evs.iter().map(|e| e.key.as_deref()).collect();
        assert_eq!(
            keys,
            [
                Some("fix the flaky test"),
                Some("fix the flaky test"),
                Some("fix the flaky test"),
                Some("fix the flaky test"),
                None
            ]
        );
        assert_eq!(
            evs[4].line_key(),
            "fix the flaky test",
            "an unkeyed event folds its text"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
