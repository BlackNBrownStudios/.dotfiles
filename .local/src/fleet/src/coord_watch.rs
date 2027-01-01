//! coord-watch: the event stream a /coordinate session waits on: one line per chain event
//! (`~/.local/state/notes/ingest.jsonl`) or synced queue move or triage verdict (store-sync's
//! `pulled.jsonl`) on a row, item or PR the session still tracks.
//!
//! Tracked: the first word of each open `- [ ]` line under the plan's `## Follow-through`, plus the
//! board row of each tracked queue item. An event matches on its id, item or a pr word, or on text
//! carrying `#from/<writer>` (triage acting on the session's outbox follow-ups). Writers:
//! `$AGENT_QUEUE_ITEM`, `$CLAUDE_CODE_SESSION_ID`'s first 8 characters (notes-cli ingest.rs
//! writer()), each --from. The session's own writes and bookkeeping actions drop, and so does a
//! child row's progress under a tracked item ([`CHILD_PROGRESS`]); every other action passes, so an
//! unlisted failure still reaches the coordinator. An action in [`FLEET_WIDE`] passes whatever it
//! names: it stops every line.
//!
//! Sources: this machine's chain record, which holds only what ran here (the fleet lease holder also
//! imports its workers' lines), and store-sync's pull feed: one item-added, -moved or -claimed line
//! per queue item a pull brought into a new state, so a close on any peer of the store reaches a
//! coordinator on any other (2026-12-03: hc-1467 closed on razer-laptop at 11:06 and the
//! workstation's coordinator slept until 16:45, ar-7518). The feed also carries each intake-ledger
//! line a pull brought in, so a peer's triage filing a coordinator's outbox line reaches it too
//! (ar-10400), and each dispatch, promote or land step a peer wrote (ar-10587).
//! A merge GitHub made wakes it before its lander records one: reap writes a `pr-merged` line when it
//! first reads a review item's PR as MERGED (dispatch/merged_wake.rs, ar-12697).
//!
//! A cursor (the ts of the last event read) makes each re-arm replay what landed while unarmed.
//! Follow mode also writes `session-<CLAUDE_CODE_SESSION_ID>.pid` (its pid and the plan) while it
//! runs: the armed mark the Stop hook's coord-watch step reads ([`unwatched`]).

use fleet_base::json::{self, Value};
use fleet_base::signals;
use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const USAGE: &str = "\
coord-watch --until <plan.md> [--from <writer>]...   print the first events, then exit 0 (exit 3: no open line, 4: the record ended first)
coord-watch <plan.md> [--from <writer>]...   follow the record, one line per event (exit 3: no open line)
coord-watch filter <plan.md> [--from w]... [--since ts] [--cursor file] [--batch s]   the filter over stdin
coord-watch ids <plan.md>                    the tracked tokens, one per line
";

/// Lines re-read on each arm before the cursor filter: about two weeks of the record's usual rate.
const REPLAY_LINES: &str = "20000"; // mechanism: the replay depth, sized to the record's rate
/// --until: after the first event, how long to keep reading so a burst (merged, done) wakes the
/// session once. A cap on one batch, not a poll: the wait for the first event has no timeout.
const BATCH_S: &str = "5"; // mechanism: one burst's span, overridden by COORD_WATCH_BATCH_S
/// Actions that record bookkeeping, not progress: never a coordinator's cue.
const NOISE: &[&str] = &[
    "item-set",
    "tagged",
    "edited",
    "detailed",
    "sweep",
    "sweep-stopped",
    "item-claimed",
    "running",
];
/// What a child row (its id untracked, its item a tracked pass) does as progress: drops, so a focus
/// pass closing rows does not wake the coordinator per row (2026-11-25: about once a minute). Its
/// failures (land-failed, item-cancelled, reopened, refused) and any other action still pass.
const CHILD_PROGRESS: &[&str] = &["done", "dropped", "rehomed"];
/// Actions that stop the whole fleet, so they wake every coordinator whatever ids it tracks:
/// dispatch-blind is a pass that found the pass lock held past DISPATCH_LOCK_STALE_S (ar-10011).
const FLEET_WIDE: &[&str] = &["dispatch-blind"];

/// The exit for a usage error and for a plan that cannot be watched.
const BAD: i32 = 2; // mechanism: the tool's exit contract
/// No open line: the ledger is ticked, coordinate step 6.
const TICKED: i32 = 3; // mechanism: the tool's exit contract
/// --until saw the record end before any event.
const ENDED: i32 = 4; // mechanism: the tool's exit contract
/// The exit after a TERM, INT or HUP, as the bash trap gave.
const SIGNALLED: i32 = 143; // mechanism: 128 + SIGTERM, the exit a killed watch reports

pub fn main(args: &[String]) -> i32 {
    match run(args) {
        Ok(rc) => rc,
        Err((rc, msg)) => {
            if !msg.is_empty() {
                eprintln!("{msg}");
            }
            rc
        }
    }
}

type Fail = (i32, String);

fn usage() -> Fail {
    eprint!("{USAGE}");
    (BAD, String::new())
}

fn run(args: &[String]) -> Result<i32, Fail> {
    let first = args.first().map(String::as_str).unwrap_or("");
    match first {
        "" | "-h" | "--help" => Err(usage()),
        "ids" => {
            let plan = args.get(1).filter(|p| !p.is_empty()).ok_or_else(usage)?;
            let mut out = std::io::stdout().lock();
            for w in ids(Path::new(plan))? {
                let _ = writeln!(out, "{w}");
            }
            Ok(0)
        }
        "filter" => {
            let plan = args.get(1).filter(|p| !p.is_empty()).ok_or_else(usage)?;
            let opts = Opts::parse(&args[2..])?;
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || relay(std::io::stdin().lock(), tx));
            filter(Path::new(plan), &opts, rx)
        }
        _ => follow(args),
    }
}

/// The tracked tokens of `plan`'s `## Follow-through`: the first word of each open line.
pub fn ids(plan: &Path) -> Result<Vec<String>, Fail> {
    let text = std::fs::read_to_string(plan)
        .map_err(|_| (BAD, format!("coord-watch: no plan at {}", plan.display())))?;
    let heading = |l: &str| {
        l.strip_prefix("## Follow-through")
            .is_some_and(|r| r.chars().all(char::is_whitespace))
    };
    if !text.lines().any(heading) {
        return Err((
            BAD,
            format!(
                "coord-watch: {} has no '## Follow-through' section",
                plan.display()
            ),
        ));
    }
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            on = heading(line);
            continue;
        }
        let Some(rest) = on
            .then(|| line.trim_start().strip_prefix("- [ ] "))
            .flatten()
        else {
            continue;
        };
        // awk's split on runs of space: a leading space makes the first word empty.
        let word = rest.split(char::is_whitespace).next().unwrap_or("");
        let word = word.trim_start_matches(['`', '*']);
        let word = word.trim_end_matches(['`', '*', ':', ',', '.', ';']);
        if !word.is_empty() {
            out.push(word.to_string());
        }
    }
    Ok(out)
}

/// The filter's options: writers, the since cut, the cursor file and the batch window.
#[derive(Default)]
struct Opts {
    from: Vec<String>,
    since: String,
    cursor: Option<PathBuf>,
    batch: Option<u64>,
}

impl Opts {
    fn parse(args: &[String]) -> Result<Opts, Fail> {
        let mut o = Opts::default();
        let mut i = 0;
        while i < args.len() {
            let val = args.get(i + 1).cloned().unwrap_or_default();
            match args[i].as_str() {
                "--from" if !val.is_empty() => o.from.push(val),
                "--since" => o.since = val,
                "--cursor" if !val.is_empty() => o.cursor = Some(PathBuf::from(val)),
                "--batch" if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()) => {
                    o.batch = Some(val.parse().map_err(|_| usage())?)
                }
                _ => return Err(usage()),
            }
            i += 2;
        }
        Ok(o)
    }
}

/// Each line of `input` to `tx`, until it ends or nobody reads.
fn relay(input: impl BufRead, tx: mpsc::Sender<String>) {
    for line in input.split(b'\n') {
        let Ok(line) = line else { return };
        if tx
            .send(String::from_utf8_lossy(&line).into_owned())
            .is_err()
        {
            return;
        }
    }
}

/// Whether `text` holds `#from/<w>` followed by no word character of a slug.
fn from_tag(text: &str, w: &str) -> bool {
    let tag = format!("#from/{w}");
    text.match_indices(&tag).any(|(at, _)| {
        text[at + tag.len()..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
    })
}

/// What one event is to this watch: None for a line that is no JSON object or is older than the
/// since cut; Some((ts, None)) for an event read and skipped; Some((ts, Some(line))) for a match.
fn judge(
    line: &str,
    tracked: &HashSet<String>,
    writers: &[String],
    since: &str,
) -> Option<(String, Option<String>)> {
    let ev = fleet_base::json::parse(line)?;
    if !matches!(ev, Value::Obj(_)) {
        return None;
    }
    let ts = json::join_cell(ev.at("ts"));
    if !since.is_empty() && ts.as_str() <= since {
        return None;
    }
    let text = json::join_cell(ev.at("text"));
    let why = json::join_cell(ev.at("why"));
    let pr = json::join_cell(ev.at("pr"));
    let action = json::join_cell(ev.at("action"));
    let id = json::join_cell(ev.at("id"));
    let item = json::join_cell(ev.at("item"));
    let is_tracked = |k: &str| !k.is_empty() && tracked.contains(k);
    let own = is_tracked(&id)
        || pr.split(' ').any(is_tracked)
        || writers.iter().any(|w| from_tag(&text, w));
    let via_item = is_tracked(&item);
    let in_list = |l: &[&str]| l.contains(&action.as_str());
    let child_progress =
        via_item && !own && !id.is_empty() && id != item && in_list(CHILD_PROGRESS);
    let by = json::join_cell(ev.at("by"));
    if in_list(NOISE)
        || writers.contains(&by)
        || !(own || via_item || in_list(FLEET_WIDE))
        || child_progress
    {
        return Some((ts, None));
    }
    let named = json::join_cell(ev.or("id", ev.at("item")));
    let mut parts = vec![
        action.clone(),
        if named.is_empty() { "-".into() } else { named },
    ];
    if !item.is_empty() && !id.is_empty() {
        parts.push(format!("item={item}"));
    }
    if !pr.is_empty() {
        parts.push(format!("pr={pr}"));
    }
    let to = json::join_cell(ev.at("to"));
    if !to.is_empty() {
        parts.push(format!("to={to}"));
    }
    if !why.is_empty() {
        parts.push(format!("why={}", json::head(&why, 300)));
    }
    parts.push(format!("| {}", json::head(&text, 160)));
    Some((ts, Some(parts.join(" ").replace(['\n', '\x1f'], " "))))
}

/// The tracked ids: the plan's, plus the board row (`row:` of `agent-queue show`) of each.
fn tracked(plan: &Path) -> Result<HashSet<String>, Fail> {
    let mut out = HashSet::new();
    for w in ids(plan)? {
        let (_, shown) = fleet_base::code_and_out(
            Command::new("agent-queue")
                .args(["show", &w])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        for row in shown.lines().filter(|l| l.starts_with("row:")) {
            let tail = row.rsplit([':', ' ']).next().unwrap_or("");
            if !tail.is_empty() {
                out.insert(tail.to_string());
            }
        }
        out.insert(w);
    }
    Ok(out)
}

/// The filter over the lines `rx` brings. Each event read moves the cursor, matched or not; each
/// match prints once (a prune replaces the record and `tail -F` re-reads it whole, so a match seen
/// again is a replay; a set, not a newest ts, since two writers can append out of ts order).
fn filter(plan: &Path, o: &Opts, rx: mpsc::Receiver<String>) -> Result<i32, Fail> {
    let tracked = tracked(plan)?;
    let mut writers: Vec<String> = Vec::new();
    if let Some(item) = crate::env_set("AGENT_QUEUE_ITEM") {
        writers.push(item);
    }
    if let Some(sid) = crate::env_set("CLAUDE_CODE_SESSION_ID") {
        writers.push(json::head(&sid, 8).to_string());
    }
    writers.extend(o.from.iter().cloned());
    let mut last = String::new();
    let mut printed = HashSet::new();
    let mut deadline: Option<Instant> = None;
    let mut any = false;
    let mut out = std::io::stdout().lock();
    loop {
        let line = match deadline {
            Some(d) => {
                let left = d.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match rx.recv_timeout(left) {
                    Ok(l) => l,
                    Err(_) => break,
                }
            }
            None => match rx.recv() {
                Ok(l) => l,
                Err(_) => break,
            },
        };
        if signals::caught().is_some() {
            break;
        }
        let Some((ts, hit)) = judge(&line, &tracked, &writers, &o.since) else {
            continue;
        };
        if let Some(cursor) = &o.cursor {
            let floor = if last.is_empty() { &o.since } else { &last };
            if ts.as_str() > floor.as_str() {
                last = ts.clone();
                let _ = std::fs::write(cursor, format!("{ts}\n")); // lossy: replays once
            }
        }
        let Some(hit) = hit else { continue };
        if !ts.is_empty() && !printed.insert(format!("{ts} {hit}")) {
            continue;
        }
        if writeln!(out, "{hit}").and_then(|_| out.flush()).is_err() {
            break;
        }
        any = true;
        if let (Some(b), None) = (o.batch, deadline) {
            deadline = Some(Instant::now() + Duration::from_secs(b));
        }
    }
    // The window opens only on a print, so a --batch loop that printed nothing ended on EOF: the
    // tail died. An exit 0 there would read as an empty wake, and a re-arm on it as the loop this
    // mode ends.
    if o.batch.is_some() && !any && signals::caught().is_none() {
        return Err((
            ENDED,
            format!(
                "coord-watch: the record stream ended with no event (tail -F of {} exited)",
                log().display()
            ),
        ));
    }
    Ok(0)
}

fn log() -> PathBuf {
    agent_core::paths::env_path("COORD_WATCH_LOG")
        .unwrap_or_else(|| agent_core::paths::home_state("notes/ingest.jsonl"))
}

/// store-sync feed-pulled (store_sync::feed) writes it, local to this machine (the store's untracked .sync/).
fn pulled() -> PathBuf {
    agent_core::paths::env_path("COORD_WATCH_PULLED")
        .unwrap_or_else(|| agent_core::store::root().join(".sync/pulled.jsonl"))
}

/// `$(cd "$(dirname p)" && pwd)/$(basename p)`: absolute, with `.` and `..` folded as the logical
/// `pwd` folds them, symlinks kept.
fn absolute(p: &Path) -> PathBuf {
    let base = if p.is_absolute() {
        PathBuf::new()
    } else {
        agent_core::paths::env_path("PWD")
            .filter(|d| d.is_absolute())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    };
    let mut out = PathBuf::new();
    for c in base.join(p).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// `date +%Y-%m-%dT%H:%M:%S.%N%:z`: the record's ts form.
fn now_ts() -> String {
    let d = fleet_base::clock::since_epoch();
    let mut t = fleet_base::clock::local_is(d.as_secs() as i64);
    if t.len() >= 19 {
        t.insert_str(19, &format!(".{:09}", d.subsec_nanos()));
    }
    t
}

/// The ledger words shaped like a row id or slug (lowercase words joined by '-', one with a digit)
/// that no event carried, no board row has and no queue item is named: those can never match
/// (2026-11-23 a ledger named a phase by a slug its item never had, and its coordinator waited all
/// day). A board that cannot be read refuses nothing: an unverified id is not a known-bad one.
fn unknown(open: &[String]) -> Vec<String> {
    let shaped = |w: &str| {
        let parts: Vec<&str> = w.split('-').collect();
        parts.len() > 1
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
            && w.bytes().any(|b| b.is_ascii_digit())
    };
    let mut left: Vec<String> = open.iter().filter(|w| shaped(w)).cloned().collect();
    if left.is_empty() {
        return left;
    }
    let records: Vec<Vec<u8>> = [log(), pulled()]
        .iter()
        .filter_map(|p| std::fs::read(p).ok())
        .collect();
    left.retain(|w| {
        let needle = format!("\"{w}\"");
        !records
            .iter()
            .any(|r| r.windows(needle.len()).any(|x| x == needle.as_bytes()))
    });
    if left.is_empty() {
        return left;
    }
    let (rc, board) = fleet_base::code_and_out(
        Command::new("notes")
            .args(["board", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let mut rows = Vec::new();
    if rc == 0 {
        if let Some(doc) = fleet_base::json::parse(&board) {
            board_ids(&doc, &mut rows);
        }
    }
    if rows.is_empty() {
        eprintln!(
            "coord-watch: notes board gave no rows, so {} went unchecked",
            left.join(" ")
        );
        return Vec::new();
    }
    left.retain(|w| !rows.contains(w));
    left.retain(|w| {
        !fleet_base::status(
            Command::new("agent-queue")
                .args(["show", w])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .is_ok_and(|s| s.success())
    });
    left
}

/// jq's `.. | objects | select(has("id") and has("text")) | .id`.
fn board_ids(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Obj(kv) => {
            if kv.iter().any(|(k, _)| k == "id") && kv.iter().any(|(k, _)| k == "text") {
                out.push(v.at("id").text());
            }
            for (_, x) in kv {
                board_ids(x, out);
            }
        }
        Value::Arr(a) => a.iter().for_each(|x| board_ids(x, out)),
        _ => {}
    }
}

/// Removes the armed mark at the end of the watch, only while it still records this pid: a re-arm
/// overlaps the old watch, whose exit must not remove the new watch's mark.
struct Mark(Option<PathBuf>);

impl Drop for Mark {
    fn drop(&mut self) {
        let Some(mark) = &self.0 else { return };
        let mine = std::fs::read_to_string(mark).is_ok_and(|t| {
            t.split(' ').next().unwrap_or("").trim_end() == std::process::id().to_string()
        });
        if mine {
            let _ = std::fs::remove_file(mark);
        }
    }
}

fn follow(args: &[String]) -> Result<i32, Fail> {
    let (until, rest) = match args.first().map(String::as_str) {
        Some("--until") => (true, &args[1..]),
        _ => (false, args),
    };
    let plan = rest.first().filter(|p| !p.is_empty()).ok_or_else(usage)?;
    let mut opts = Opts::parse(&rest[1..])?;
    let plan = Path::new(plan);
    // A ledger with every line ticked tracks nothing, so a watch on it is a timer that only wakes
    // the session: 2026-11-22 a coordinator re-armed one 58 times over 29h.
    let open = ids(plan)?;
    let state = state_dir();
    let _ = std::fs::create_dir_all(&state);
    let sid = crate::env_set("CLAUDE_CODE_SESSION_ID");
    let abs = absolute(plan);
    // The session's plan, kept past the watch's exit (the mark below goes with it), so the Stop
    // check can tell a ticked ledger from a missing watch. Coordinate step 6 removes it.
    if let Some(sid) = &sid {
        let at = state.join(format!("session-{sid}.plan"));
        agent_core::files::report_write(&at, std::fs::write(&at, format!("{}\n", abs.display())));
    }
    watchable(plan, &open)?;
    let _mark = arm(&state, sid.as_deref(), &abs);
    let cursor = state.join(format!("{}.ts", stem(plan)));
    opts.since = std::fs::read_to_string(&cursor)
        .map(|t| t.trim_end_matches('\n').to_string())
        .unwrap_or_else(|_| now_ts());
    opts.cursor = Some(cursor);
    if until {
        let b = crate::var_or("COORD_WATCH_BATCH_S", BATCH_S);
        opts.batch = Some(b.parse().map_err(|_| usage())?);
    }
    tail_filter(plan, &opts)
}

/// Refuses a ledger the watch could never end on: every line ticked, or a line no event carries.
fn watchable(plan: &Path, open: &[String]) -> Result<(), Fail> {
    if open.is_empty() {
        return Err((
            TICKED,
            format!(
                "coord-watch: no open line under '## Follow-through' in {}, so there is nothing to watch; coordinate step 6: report and close",
                plan.display()
            ),
        ));
    }
    let left = unknown(open);
    if !left.is_empty() {
        return Err((
            BAD,
            format!(
                "coord-watch: no event, board row or queue item carries {} in {}, so those lines can never match; name the row id (ar-N) the chain events carry",
                left.join(" "),
                plan.display()
            ),
        ));
    }
    Ok(())
}

/// Where the marks and cursors live.
pub(crate) fn state_dir() -> PathBuf {
    agent_core::paths::state_dir("COORD_WATCH_STATE", "coord-watch")
}

/// The armed mark: the Stop hook's coord-watch step blocks a coordinator's turn end while no live
/// watch of its own session is recorded here. A kill that skips the cleanup leaves the file; the
/// reader ([`unwatched`]) checks the pid is a live coord-watch, so a stale file never passes.
fn arm(state: &Path, sid: Option<&str>, abs: &Path) -> Mark {
    let Some(sid) = sid else {
        eprintln!("coord-watch: no CLAUDE_CODE_SESSION_ID, so no armed mark for the Stop check");
        return Mark(None);
    };
    let mark = state.join(format!("session-{sid}.pid"));
    let body = format!("{} {}\n", std::process::id(), abs.display());
    agent_core::files::report_write(&mark, std::fs::write(&mark, body));
    Mark(Some(mark))
}

/// None while a live `coord-watch` of session `sid` follows its plan (its mark in `state`, its pid
/// read under `proc`),
/// else the plan it last watched ("" for none) and whether every ledger line in it is ticked.
pub(crate) fn unwatched(sid: &str, state: &Path, proc: &Path) -> Option<(String, bool)> {
    let mark =
        std::fs::read_to_string(state.join(format!("session-{sid}.pid"))).unwrap_or_default();
    let (pid, plan) = mark
        .trim_end_matches('\n')
        .split_once(' ')
        .unwrap_or((mark.trim(), ""));
    let plan = match plan {
        "" => std::fs::read_to_string(state.join(format!("session-{sid}.plan")))
            .map(|t| t.lines().next().unwrap_or("").to_string())
            .unwrap_or_default(),
        p => p.to_string(),
    };
    if agent_core::digits(pid) && following(&argv(proc, pid)) {
        return None;
    }
    let ticked = Path::new(&plan).is_file() && ids(Path::new(&plan)).is_ok_and(|o| o.is_empty());
    Some((plan, ticked))
}

/// A process's argv: its /proc cmdline, else `ps` split on spaces.
fn argv(proc: &Path, pid: &str) -> Vec<String> {
    if let Ok(raw) = std::fs::read(proc.join(pid).join("cmdline")) {
        return raw
            .split(|b| *b == 0)
            .map(|w| String::from_utf8_lossy(w).into_owned())
            .collect();
    }
    let mut c = Command::new("ps");
    c.args(["-p", pid, "-o", "args="]);
    fleet_base::output(c.stdin(Stdio::null()))
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether argv is a follow-mode coord-watch: the program (or the script an interpreter runs) is
/// coord-watch, and the word after it is a plan, not a listing verb or help.
fn following(a: &[String]) -> bool {
    (0..2).any(|i| {
        let prog = a.get(i).map_or("", String::as_str);
        let next = a.get(i + 1).map_or("", String::as_str);
        (prog == "coord-watch" || prog.ends_with("/coord-watch"))
            && !matches!(next, "" | "ids" | "filter" | "-h" | "--help")
    })
}

/// The plan's file name without `.md`, the name of its cursor file.
fn stem(plan: &Path) -> String {
    let name = plan
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.strip_suffix(".md") {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => name,
    }
}

/// One tail follows both sources (-q: no file headers), and -F waits for a pull feed that no
/// sync has written yet. Its own group, so a TERM to this watch ends it at once.
fn tail_filter(plan: &Path, opts: &Opts) -> Result<i32, Fail> {
    signals::catch(&[signals::SIGTERM, signals::SIGINT, signals::SIGHUP]);
    let mut cmd = Command::new("tail");
    cmd.args(["-q", "-n", REPLAY_LINES, "-F"])
        .arg(log())
        .arg(pulled())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut tail = fleet_base::spawn(&mut cmd)
        .map_err(|e| (BAD, format!("coord-watch: cannot run tail: {e}")))?;
    signals::end_on_signal(tail.id() as i32);
    let (tx, rx) = mpsc::channel();
    if let Some(out) = tail.stdout.take() {
        std::thread::spawn(move || relay(std::io::BufReader::new(out), tx));
    }
    let rc = filter(plan, opts, rx);
    signals::release_group();
    let _ = tail.kill();
    let _ = tail.wait();
    if signals::caught().is_some() {
        return Ok(SIGNALLED);
    }
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(words: &[&str]) -> HashSet<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_tracked_id_prints_with_its_fields_and_bookkeeping_drops() {
        let t = set(&["ar-10"]);
        let w = vec!["abcdef12".to_string()];
        let hit = judge(
            r#"{"ts":"1","action":"merged","id":"ar-10","item":"x","pr":"o/r#1","to":"done","why":"w"}"#,
            &t,
            &w,
            "",
        );
        assert_eq!(
            hit,
            Some((
                "1".into(),
                Some("merged ar-10 item=x pr=o/r#1 to=done why=w | ".into())
            ))
        );
        let noise = judge(r#"{"ts":"2","action":"tagged","id":"ar-10"}"#, &t, &w, "");
        assert_eq!(noise, Some(("2".into(), None)));
        assert_eq!(
            judge(r#"{"ts":"0","action":"merged","id":"ar-10"}"#, &t, &w, "1"),
            None
        );
        assert_eq!(judge("123", &t, &w, ""), None);
    }

    #[test]
    fn a_merge_reap_read_wakes_the_coordinator_with_no_lander_record() {
        // dispatch/merged_wake.rs's event: stage dispatch, by fleet-dispatch, the item, its row and the PR.
        let ev = r#"{"ts":"2","action":"pr-merged","id":"hc-2466","item":"hc-2466","pr":"o/r#7727","by":"fleet-dispatch","stage":"dispatch","text":"perf(fleet)"}"#;
        let (t, w) = (set(&["hc-2466"]), vec!["abc12345".to_string()]);
        assert_eq!(
            judge(ev, &t, &w, "1").and_then(|(_, l)| l),
            Some("pr-merged hc-2466 item=hc-2466 pr=o/r#7727 | perf(fleet)".into())
        );
        // A coordinator tracking only the PR is woken too.
        assert!(judge(ev, &set(&["o/r#7727"]), &w, "1").is_some_and(|(_, l)| l.is_some()));
        // An untracked item's merge wakes nobody.
        assert!(judge(ev, &set(&["ar-1"]), &w, "1").is_some_and(|(_, l)| l.is_none()));
    }

    #[test]
    fn a_from_tag_matches_only_a_whole_writer() {
        assert!(from_tag("#agent #from/abcdef12 fix", "abcdef12"));
        assert!(from_tag("x #from/abcdef12", "abcdef12"));
        assert!(!from_tag("#from/abcdef123", "abcdef12"));
        assert!(!from_tag("#from/abcdef12-x", "abcdef12"));
    }

    #[test]
    fn absolute_folds_dots_and_keeps_an_absolute_path() {
        assert_eq!(
            absolute(Path::new("/a/b/../c/./p.md")),
            PathBuf::from("/a/c/p.md")
        );
    }
}
