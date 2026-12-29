//! What the ladder reads and says with no program of its own: the canary top-up's idle stamp, the
//! line a headless run's replay shows, a direct run's PR body, the provider holds, the opencode log
//! lines of one run and a harness's lane-sandbox run dir. The verbs run-result, run-log and
//! provider-holds are native (src/bin/fleet-dispatch.rs); the ladder glue the pass still calls
//! (provider_hold_scan, canary_top_up) stays bash in lib/trainee.sh and lib/pass.sh.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! canary-idle --stamp F --min N          exit 0 while stamp F says the last canary top-up queued nothing, this ISO week, under N minutes ago, else 1 (pass.sh)
//! canary-keep < items                    how many of the queued items hold a canary keep slot: canaries not of an earlier week (pass.sh)
//! ladder-counts --harness H < items  how many of the items are trainee or direct runs on harness H (trainee.sh)

use super::op::{self, int, text_out, Ops};
use super::runnow::slurp;
use super::sys::{self, TOOL};
use agent_core::pick::graph::find;
use fleet_base::call::{emit, need, say, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// canary_superseded: the queued item is a canary of an earlier ISO week than `week` by its title
/// (`check(canary): <task> <YYYYwWW>`), outside an ablation context, whose cell holds across weeks.
/// fleet-bench's canary retire cancels these; the canary top-up's keep counts none of them, so an
/// earlier week's set left queued never fills DISPATCH_CANARY_KEEP and holds the week's pair runs out
/// (five week-52 items did, ar-11649). The title is the item's `title`, else its `task` (an item
/// whose file carries no title line lists only `task`).
pub fn canary_superseded(v: &Value, week: &str) -> bool {
    let title = fleet_base::ere::Ere::new("^check\\(canary\\): [^ ]+ ([0-9]{4}w[0-9]{2})( |$)");
    let none = Value::Str(String::new());
    let t = v.or("title", v.at("task")).as_str().unwrap_or("");
    v.at("from").as_str() == Some("canary")
        && matches!(v.or("context", &none), Value::Str(c) if c.is_empty())
        && title.captures(t).is_some()
        && title.group(t, 1).as_str() < week
}

/// canary_keep: how many of the queued items hold a DISPATCH_CANARY_KEEP slot: the canaries this
/// week's top-up keeps (none canary_superseded at `week`).
pub fn canary_keep(items: &[Value], week: &str) -> usize {
    items
        .iter()
        .filter(|v| v.at("from").as_str() == Some("canary") && !canary_superseded(v, week))
        .count()
}

/// canary_idle: the stamp `<ISO week> <epoch>` the last top-up that queued nothing wrote is this
/// week's and under `min` minutes old at `now`. Every lane such a top-up skipped waits on a source's
/// room, a provider hold, a spent monthly quota or a lane with no source, and its week's set queued
/// already, none of which sends a signal dispatch could wait on, so the top-up asks again on this
/// cadence instead of every pass: each ask reads the whole 10-day queue and each lane's room, about
/// 20s (ar-7459). A new week asks at once, since its set is not queued yet. Bash's `read` refused a
/// file with no newline (the writer always ends its line), and read the rest of the line as the
/// epoch, so a third word is no number.
pub fn canary_idle(stamp: &str, now: i64, min: i64) -> bool {
    let Some((line, _)) = stamp.split_once('\n') else {
        return false;
    };
    let line = line.trim_matches([' ', '\t']);
    let (week, at) = line
        .split_once([' ', '\t'])
        .map_or((line, ""), |(w, a)| (w, a.trim_matches([' ', '\t'])));
    if week != clock::local_iso_week(now)
        || at.is_empty()
        || !at.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    at.parse::<i64>()
        .is_ok_and(|at| now.saturating_sub(at) < min.saturating_mul(60))
}

/// The run-result line of a review hand-off's patch: its files and its added and removed lines,
/// counting no header line of a file's diff (`---`/`+++`) until its first hunk.
pub fn patch_line(patch: &[u8]) -> String {
    let (mut files, mut added, mut removed, mut head) = (0usize, 0, 0, false);
    for l in patch.split(|b| *b == b'\n') {
        if l.starts_with(b"diff --git ") {
            files += 1;
            head = true;
        } else if l.starts_with(b"@@") {
            head = false;
        } else if head {
            continue;
        } else if l.starts_with(b"+") {
            added += 1;
        } else if l.starts_with(b"-") {
            removed += 1;
        }
    }
    format!(
        "patch written, {}, +{added} -{removed}",
        agent_core::fmt::counted(files, "file")
    )
}

/// The run-result line of a run that left no patch: its item's PR and state, else its note on one
/// line (117 characters and `...` past 120), else its state and status. No item is said so.
pub fn item_line(it: &Value) -> String {
    let set = |k: &str| {
        let v = it.at(k);
        v.truthy() && !matches!(v, Value::Str(s) if s.is_empty())
    };
    if matches!(it, Value::Null) {
        return "no queue item".into();
    }
    if set("pr") {
        return format!("PR {}, {}", it.at("pr").text(), it.at("state").text());
    }
    if set("note") {
        let note = it.at("note").text();
        let one = note.split_whitespace().collect::<Vec<_>>().join(" ");
        // gsub("\\s+"; " ") keeps a lead or trailing run as one space, where split_whitespace drops it
        let lead = if note.starts_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let tail = if note.ends_with(char::is_whitespace) && !one.is_empty() {
            " "
        } else {
            ""
        };
        let one = format!("{lead}{one}{tail}");
        return if one.chars().count() > 120 {
            format!("{}...", one.chars().take(117).collect::<String>())
        } else {
            one
        };
    }
    let status = if set("status") {
        format!(" ({})", it.at("status").text())
    } else {
        String::new()
    };
    match it.at("state") {
        // jq's null + "" is null, which -r prints as `null`
        Value::Null if status.is_empty() => "null".into(),
        Value::Null => status,
        v => format!("{}{status}", v.text()),
    }
}

/// A direct run's PR body: the task it ran and the Task: line the board reads (agent-land stamps
/// the Item: line).
pub fn direct_pr_body(it: &Value, pair: &str, key: &str) -> String {
    let mut out = format!(
        "{}\n\nDirect run: {pair}, which model-lane score promoted for this class. It ran in its lane sandbox, and this PR lands on its checks with no review.",
        it.at("task").text()
    );
    if !key.is_empty() {
        out.push_str(&format!("\n\nTask: {key}"));
    }
    out
}

/// The latest hold-until epoch the provider-ends ledger (`run TAB source TAB until`) gives `src`,
/// 0 for none; a row whose until is no whole number is skipped.
pub fn hold_until(ledger: &str, src: &str) -> i64 {
    ledger
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (_, s, until) = (f.next()?, f.next()?, f.next()?);
            (s == src).then(|| until.trim().parse::<i64>().ok())?
        })
        .fold(0, i64::max)
}

/// Why `src` takes no start at `now` (a run on it ended on a provider refusal
/// and its hold stands), or `None`.
pub fn hold_why(ledger: &str, src: &str, now: i64) -> Option<String> {
    if src.is_empty() {
        return None;
    }
    let until = hold_until(ledger, src);
    (until > now).then(|| {
        format!(
            "a run on {src} ended on a provider refusal, so it takes no start until {}",
            clock::local_minute(until).replace('T', " ")
        )
    })
}

/// cmd_provider_holds: one JSON object, source -> its hold's why, for each source (one a line) whose
/// hold stands; `{}` when none does.
pub fn holds(ledger: &str, sources: &str, now: i64) -> String {
    let kv: Vec<String> = sources
        .lines()
        .filter_map(|s| {
            hold_why(ledger, s, now).map(|w| format!("{}:{}", json::quote(s), json::quote(&w)))
        })
        .collect();
    format!("{{{}}}", kv.join(","))
}

/// The ` run=<id> ` field of an opencode log line: the first ` run=` followed by a word and a space.
fn run_id(line: &[u8]) -> Option<&[u8]> {
    let mut from = 0;
    while let Some(i) = find(&line[from..], b" run=").map(|i| from + i) {
        let start = i + 5;
        let end = line[start..]
            .iter()
            .position(|b| *b == b' ')
            .map(|n| start + n);
        if let Some(end) = end.filter(|e| *e > start) {
            return Some(&line[start..end]);
        }
        from = i + 1;
    }
    None
}

/// cmd_run_log: the lines of an opencode log that the runs claiming `ids` wrote. A run claims an id
/// when its `cli starting` line passes it as `--session`, and every line it writes carries its
/// `run=` field; a line with no such field belongs to no run.
pub fn run_log(log: &[u8], ids: &[String]) -> Vec<u8> {
    let lines: Vec<&[u8]> = log.split(|b| *b == b'\n').collect();
    // a log that ends on a newline has no line after it
    let lines = match lines.split_last() {
        Some(([], rest)) => rest,
        _ => &lines[..],
    };
    let wants: Vec<Vec<u8>> = ids
        .iter()
        .map(|id| format!("\\\"--session\\\",\\\"{id}\\\"").into_bytes())
        .collect();
    let mut keep: Vec<&[u8]> = vec![];
    for l in lines {
        if find(l, b"message=\"cli starting\"").is_none() {
            continue;
        }
        if let Some(rid) = run_id(l) {
            if wants.iter().any(|w| find(l, w).is_some()) && !keep.contains(&rid) {
                keep.push(rid);
            }
        }
    }
    let mut out = vec![];
    for l in lines {
        if run_id(l).is_some_and(|r| keep.contains(&r)) {
            out.extend_from_slice(l);
            out.push(b'\n');
        }
    }
    out
}

/// ladder.sh `ladder_counts`: the active items of agent `harness` that a ladder run took (their
/// `trainee` or `direct` starts `<harness>:`) and whose run is under way: past queued, not running.
/// One that records a PR (`open_pr:` or `pr:`) was approved and only waits on CI to merge, so it holds
/// no `max_waiting` place: two approved diffs on a slow CI queue shut agy-claude for 16 hours on
/// 2026-12-22 (ar-11529). A `trainee` or `direct` that is no string is the jq's `startswith` error.
pub fn ladder_counts(items: &[Value], harness: &str) -> Result<usize, String> {
    let prefix = format!("{harness}:");
    let empty = Value::Str(String::new());
    let mut n = 0;
    for it in items {
        let state = it.at("state").as_str();
        if state == Some("queued")
            || state == Some("running")
            || it.at("agent").as_str() != Some(harness)
            || !super::key_text(it, "open_pr").is_empty()
            || !super::key_text(it, "pr").is_empty()
        {
            continue;
        }
        let run = it.or("trainee", it.or("direct", &empty));
        match run {
            Value::Str(s) if s.starts_with(&prefix) => n += 1,
            Value::Str(_) => {}
            other => {
                return Err(format!(
                    "startswith() requires string inputs, not {}",
                    other.to_json()
                ))
            }
        }
    }
    Ok(n)
}

pub(crate) const OPS: &Ops = &[
    ("canary-idle", &["--stamp", "--min"], 0, canary_idle_op),
    ("canary-keep", &[], 0, |c| {
        let week = clock::local_iso_week(clock::now());
        emit(canary_keep(&slurp(&c.stdin_text()?)?, &week).to_string());
        Ok(0)
    }),
    ("ladder-counts", &["--harness"], 0, |c| {
        let n = ladder_counts(&slurp(&c.stdin_text()?)?, need(c, "--harness")?)?;
        emit(n.to_string());
        Ok(0)
    }),
];

/// harness_launcher: the wrapper that runs harness `h`, its `launcher` in the harness map at `path`
/// when jq reads one as true, else `h` itself (no map, no entry, a map that is no JSON).
pub fn harness_launcher(path: &str, h: &str) -> String {
    launcher_of(&harness_map(path), h)
}

/// harness_launcher over a map already read.
pub fn launcher_of(map: &Value, h: &str) -> String {
    match map.at("harnesses").at(h).at("launcher") {
        l if l.truthy() => super::shell_text(l),
        _ => h.to_string(),
    }
}

/// harnesses.json's flag `key` of a harness: true, and nothing else, is on.
pub(super) fn harness_flag(map: &Value, h: &str, key: &str) -> bool {
    matches!(map.at("harnesses").at(h).at(key), Value::Bool(true))
}

/// item_rollout: on a Codex launcher, the newest thread id the item's `sessions:` names (its last
/// word first) with a rollout file `rollout-*-<id>.jsonl` under `dir`, and that file as `find -type f
/// -print -quit` meets it first; None for another launcher, sessions that are no text, or no
/// rollout on disk.
pub fn item_rollout(it: &Value, launcher: String, dir: &Path) -> Option<(String, PathBuf)> {
    if launcher != "codex" {
        return None;
    }
    let sessions = match it.at("sessions") {
        Value::Str(s) => s.as_str(),
        v if !v.truthy() => "",
        _ => return None,
    };
    // jq's split(" ") reversed, each part then split by bash's words
    let ids = sessions.split(' ').rev().flat_map(str::split_whitespace);
    ids.into_iter()
        .find_map(|id| first_file(dir, &|n| rollout_of(n, id)).map(|f| (id.to_string(), f)))
}

/// A file name `rollout-*-<id>.jsonl` matches, the `*` any text, empty too.
fn rollout_of(name: &str, id: &str) -> bool {
    let tail = format!("-{id}.jsonl");
    name.len() >= "rollout-".len() + tail.len()
        && name.starts_with("rollout-")
        && name.ends_with(&tail)
}

/// The first regular file under `dir` whose name passes `is`, in find's walk: each entry in the
/// order the directory lists it, a directory's own entries before its next sibling, no link followed.
fn first_file(dir: &Path, is: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_file() && e.file_name().to_str().is_some_and(is) {
            return Some(e.path());
        }
        if t.is_dir() {
            if let Some(f) = first_file(&e.path(), is) {
                return Some(f);
            }
        }
    }
    None
}

/// A file the bash tested with `[ -r ]`: its text, or None when it cannot be read.
fn readable(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

fn canary_idle_op(c: &Call) -> Result<i32, String> {
    let min = int(c, "--min")?;
    // no stamp is no idle top-up, and says nothing (the runner log read the open error each pass, ar-10208)
    let stamp = readable(need(c, "--stamp")?).unwrap_or_default();
    let idle = canary_idle(&String::from_utf8_lossy(&stamp), clock::now(), min);
    Ok(op::verdict(idle))
}

/// `fleet-dispatch run-result <slug>`: a headless run's replay line, from its trainee patch when
/// that has any bytes, else from its queue item (none: "no queue item").
pub fn run_result_verb(args: &[String]) -> i32 {
    let slug = args.first().map_or("", String::as_str);
    let slug_ok = slug
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b));
    if slug.is_empty() || !slug_ok {
        say(TOOL, "run-result: no slug");
        return 2;
    }
    let patch = format!("{}/{slug}.patch", sys::trainee_dir());
    // `[ -s ]`: a patch with any bytes is the run's answer, and its item is not read
    if let Some(p) = readable(&patch).filter(|p| !p.is_empty()) {
        return text_out(&patch_line(&p));
    }
    text_out(&item_line(&sys::show(slug).unwrap_or(Value::Null)))
}

/// `fleet-dispatch run-log <harness> <session id>...`: the lines of the harness's lane-sandbox
/// opencode log the runs claiming those ids wrote; exit 2 refuses a bad harness or id, and a harness
/// with no run dir or log prints nothing.
pub fn run_log_verb(args: &[String]) -> i32 {
    let h = args.first().map_or("", String::as_str);
    let ids = args.get(1..).unwrap_or(&[]);
    // a word no awk or path can read as more
    if !sys::harness_word(h) {
        say(TOOL, "run-log: no harness");
        return 2;
    }
    if let Some(id) = ids.iter().find(|id| !sys::id_word(id)) {
        say(TOOL, &format!("run-log: {id} is not a session id"));
        return 2;
    }
    let map = harness_map(&sys::harnesses());
    let Some(dir) = harness_run_dir(&map, h) else {
        return 0;
    };
    let Some(log) = readable(&format!("{dir}/data/opencode/log/opencode.log")) else {
        return 0;
    };
    let out = run_log(&log, ids);
    use std::io::Write;
    let _ = std::io::stdout().write_all(&out);
    0
}

/// `fleet-dispatch provider-holds`.
pub fn provider_holds_verb(_: &[String]) -> i32 {
    emit(provider_holds());
    0
}

/// The JSON object source -> why for each source the harness map names (sorted, once each) that the
/// provider-ends ledger holds; `{}` when none is held.
pub fn provider_holds() -> String {
    let map = harness_map(&sys::harnesses());
    let mut sources: Vec<String> = match map.at("harnesses") {
        Value::Obj(kv) => kv
            .iter()
            .map(|(_, e)| e.at("source"))
            .filter(|s| s.truthy())
            .map(Value::text)
            .collect(),
        _ => vec![],
    };
    sources.sort();
    sources.dedup();
    let ledger = readable(&sys::provider_ends())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    holds(&ledger, &sources.join("\n"), clock::now())
}

/// harness_project_why's verdict on `p` for an entry with a `projects` key: whether it may run the
/// project; why not, when its list is not a list of names.
pub(crate) fn project_ok(entry: &Value, p: &str, file: &str) -> Result<bool, String> {
    let Value::Arr(ps) = entry.at("projects") else {
        return Err(format!(
            "its projects in {file} is not a list of project names"
        ));
    };
    if ps.iter().any(|x| x.as_str().is_none_or(str::is_empty)) {
        return Err(format!(
            "its projects in {file} is not a list of project names"
        ));
    }
    Ok(ps.iter().any(|x| x.as_str() == Some(p)))
}

/// Why the harness of this map entry may not run the project's work (its `projects` allowlist), or that
/// the list cannot be read, which refuses too. A harness with no list takes every project.
pub(super) fn project_why(entry: &Value, project: &str, file: &str) -> Option<String> {
    if !matches!(entry, Value::Obj(_)) {
        return Some(format!("its project allowlist cannot be read from {file}"));
    }
    entry.get("projects")?;
    match project_ok(entry, project, file) {
        Ok(true) => None,
        Err(why) => Some(why),
        Ok(false) => {
            let ps: Vec<_> = entry
                .at("projects")
                .items()
                .iter()
                .map(Value::text)
                .collect();
            if ps.is_empty() {
                return Some(format!("its projects in {file} allows no project"));
            }
            let this = if project.is_empty() {
                "an item with no project"
            } else {
                project
            };
            Some(format!(
                "it takes only {} work (projects in {file}), and this is {this}",
                ps.join(",")
            ))
        }
    }
}

/// The harness map at `path`, Null when it cannot be read or is no JSON.
pub fn harness_map(path: &str) -> Value {
    readable(path)
        .and_then(|b| json::parse(&String::from_utf8_lossy(&b)))
        .unwrap_or(Value::Null)
}

/// harness_run_dir: where a sandboxed opencode harness `h` keeps its runs' data (XDG_DATA_HOME,
/// `<dir>/data`), cache, state and tmp: `<config_dir>/run` with `~` for HOME and its trailing slashes
/// cut, inside the config_dir its sandbox leaves writable, so the shared opencode.db stays masked;
/// None for a harness with no config_dir.
pub fn harness_run_dir(map: &Value, h: &str) -> Option<String> {
    let Value::Str(d) = map.at("harnesses").at(h).at("config_dir") else {
        return None;
    };
    let d = match d.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", std::env::var("HOME").unwrap_or_default()),
        None => d.clone(),
    };
    Some(format!("{}/run", d.trim_end_matches('/')))
}

/// harness_run_dbs: the opencode.db of each harness that runs in its own lane sandbox, in map order.
pub fn harness_run_dbs(map: &Value) -> Vec<String> {
    let Value::Obj(kv) = map.at("harnesses") else {
        return vec![];
    };
    kv.iter()
        .filter(|(_, e)| e.at("sandbox").truthy() && e.at("config_dir").truthy())
        .filter_map(|(h, _)| harness_run_dir(map, h))
        .map(|d| format!("{d}/data/opencode/opencode.db"))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ladder_counts_are_the_started_runs_a_harness_took() {
        let q: Vec<Value> = [
            r#"{"state":"review","agent":"codex","trainee":"codex:a"}"#,
            r#"{"state":"review","agent":"codex","direct":"codex:b"}"#,
            r#"{"state":"running","agent":"codex","trainee":"codex:c"}"#,
            r#"{"state":"queued","agent":"codex","trainee":"codex:d"}"#,
            r#"{"state":"review","agent":"claude","trainee":"codex:e"}"#,
            r#"{"state":"review","agent":"codex","trainee":"opencode:f"}"#,
            r#"{"state":"review","agent":"codex"}"#,
            r#"{"state":"review","agent":"codex","trainee":"codex:g","open_pr":"o/r#1","pr":""}"#,
            r#"{"state":"review","agent":"codex","trainee":"codex:h","pr":"o/r#2"}"#,
        ]
        .iter()
        .map(|l| json::parse(l).unwrap())
        .collect();
        assert_eq!(ladder_counts(&q, "codex").unwrap(), 2);
        // NEGATIVE CONTROL: an approved diff whose PR waits on CI (open_pr or pr) counts for none,
        // another harness, and a run that is no string
        assert_eq!(ladder_counts(&q, "opencode").unwrap(), 0);
        let bad = [json::parse(r#"{"state":"review","agent":"codex","trainee":5}"#).unwrap()];
        assert!(ladder_counts(&bad, "codex").is_err());
    }

    use super::*;

    #[test]
    fn a_sandboxed_harness_keeps_its_runs_under_config_dir_run() {
        let map = json::parse(r#"{"harnesses":{"free":{"config_dir":"~/free//"},"go":{"config_dir":"/x/go"},"nodir":{}}}"#)
            .unwrap();
        let home = std::env::var("HOME").unwrap_or_default();
        assert_eq!(
            harness_run_dir(&map, "free"),
            Some(format!("{home}/free/run"))
        );
        assert_eq!(harness_run_dir(&map, "go"), Some("/x/go/run".into()));
        // NEGATIVE CONTROL: no config_dir, no run dir
        assert_eq!(harness_run_dir(&map, "nodir"), None);
    }

    #[test]
    fn canary_keep_counts_no_earlier_week_canary() {
        let q: Vec<Value> = [
            r#"{"from":"canary","title":"check(canary): a 2026w52"}"#,
            r#"{"from":"canary","task":"check(canary): b 2026w52 codex/sol@high"}"#,
            r#"{"from":"canary","title":"check(canary): c 2026w53"}"#,
            r#"{"from":"canary","title":"check(canary): d 2026w52 claude#domain","context":"domain"}"#,
            r#"{"from":"canary","title":"check(canary): e"}"#,
            r#"{"from":"human","title":"check(canary): f 2026w53"}"#,
        ]
        .iter()
        .map(|l| json::parse(l).unwrap())
        .collect();
        // five week-52 items held the keep into week 53 (ar-11649): they count for none of it
        assert_eq!(canary_keep(&q, "2026w53"), 3);
        assert!(canary_superseded(&q[0], "2026w53") && canary_superseded(&q[1], "2026w53"));
        // NEGATIVE CONTROL: in their own week every canary holds a slot; an ablation cell and a weekless title always do
        assert_eq!(canary_keep(&q, "2026w52"), 5);
        assert!(!canary_superseded(&q[3], "2026w53") && !canary_superseded(&q[4], "2026w53"));
    }

    #[test]
    fn canary_idle_holds_this_week_under_the_window_only() {
        let now = 1_766_000_000;
        let week = clock::local_iso_week(now);
        assert!(canary_idle(&format!("{week} {}\n", now - 60), now, 60));
        // NEGATIVE CONTROL: past the window, another week, no newline, a third word, no epoch
        assert!(!canary_idle(&format!("{week} {}\n", now - 3600), now, 60));
        assert!(!canary_idle(&format!("1999w01 {}\n", now - 60), now, 60));
        assert!(!canary_idle(&format!("{week} {}", now - 60), now, 60));
        assert!(!canary_idle(&format!("{week} {} x\n", now - 60), now, 60));
        assert!(!canary_idle(&format!("{week}\n"), now, 60));
        assert!(!canary_idle("", now, 60));
        // a window of 0 never holds
        assert!(!canary_idle(&format!("{week} {now}\n"), now, 0));
    }

    #[test]
    fn patch_line_counts_files_and_hunk_lines_not_headers() {
        let p = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n+c\ndiff --git a/y b/y\n--- a/y\n+++ b/y\n@@ -0,0 +1 @@\n+d\n";
        assert_eq!(patch_line(p), "patch written, 2 files, +3 -1");
        let one = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(patch_line(one), "patch written, 1 file, +1 -1");
    }

    #[test]
    fn item_line_reads_pr_then_note_then_state() {
        let it = |s: &str| json::parse(s).unwrap();
        assert_eq!(
            item_line(&it(r#"{"pr":"o/r#5","state":"review","note":"x"}"#)),
            "PR o/r#5, review"
        );
        assert_eq!(
            item_line(&it(r#"{"pr":"","note":"two\n  lines","state":"done"}"#)),
            "two lines"
        );
        let long = "w ".repeat(70);
        let got = item_line(&it(&format!(r#"{{"note":"{long}"}}"#)));
        assert_eq!(got.chars().count(), 120);
        assert!(got.ends_with("..."));
        assert_eq!(
            item_line(&it(r#"{"state":"done","status":"failed"}"#)),
            "done (failed)"
        );
        assert_eq!(
            item_line(&it(r#"{"state":"queued","status":""}"#)),
            "queued"
        );
        // NEGATIVE CONTROL: no item at all is said, not read as an empty state
        assert_eq!(item_line(&Value::Null), "no queue item");
    }

    #[test]
    fn direct_pr_body_names_the_task_line_only_with_a_key() {
        let it = json::parse(r#"{"task":"fix: x"}"#).unwrap();
        let body = direct_pr_body(&it, "go:glm", "ar-1");
        assert!(body.starts_with("fix: x\n\nDirect run: go:glm, "));
        assert!(body.ends_with("\n\nTask: ar-1"));
        // NEGATIVE CONTROL: no key, no Task: line
        assert!(!direct_pr_body(&it, "go:glm", "").contains("Task:"));
    }

    #[test]
    fn a_provider_hold_stands_until_its_latest_end_and_names_only_its_source() {
        let now = 1_000;
        let ledger = "a@1\tgo\t900\nb@2\tgo\t1600\nc@3\tnim\t0\nbad\tgo\tsoon\n";
        assert_eq!(hold_until(ledger, "go"), 1600);
        assert!(hold_why(ledger, "go", now)
            .unwrap()
            .starts_with("a run on go ended on a provider refusal"));
        // NEGATIVE CONTROL: a source whose hold lapsed, one with none, and no source
        assert_eq!(hold_why(ledger, "nim", now), None);
        assert_eq!(hold_why(ledger, "zen", now), None);
        assert_eq!(hold_why(ledger, "", now), None);
        assert_eq!(hold_why("x\tgo\t1600\n", "go", 1600), None);
        let all = holds(ledger, "go\nnim\n", now);
        assert!(all.starts_with("{\"go\":\"a run on go "), "{all}");
        assert!(!all.contains("nim"));
        assert_eq!(holds("", "go\n", now), "{}");
    }

    #[test]
    fn run_log_keeps_the_lines_of_the_runs_that_claimed_the_ids() {
        let log = concat!(
            "t=1 run=aa11 message=\"cli starting\" args=\"[\\\"run\\\",\\\"--session\\\",\\\"ses_a\\\"]\"\n",
            "t=2 run=bb22 message=\"cli starting\" args=\"[\\\"run\\\",\\\"--session\\\",\\\"ses_b\\\"]\"\n",
            "t=3 run=aa11 message=\"provider error\"\n",
            "t=4 message=\"cli starting\" args=\"[\\\"--session\\\",\\\"ses_c\\\"]\"\n",
            "t=5 message=\"no run\"\n",
        );
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let out = String::from_utf8(run_log(log.as_bytes(), &ids(&["ses_a"]))).unwrap();
        assert_eq!(out.lines().count(), 2);
        assert!(out.contains("t=3 run=aa11"));
        assert!(!out.contains("bb22"));
        assert_eq!(
            run_log(log.as_bytes(), &ids(&["ses_a", "ses_b"]))
                .split(|b| *b == b'\n')
                .count(),
            4
        );
        // NEGATIVE CONTROL: a prefix of an id claims nothing, and a start with no run= claims no run
        assert!(run_log(log.as_bytes(), &ids(&["ses_"])).is_empty());
        assert!(run_log(log.as_bytes(), &ids(&["ses_c"])).is_empty());
        assert!(run_log(log.as_bytes(), &[]).is_empty());
    }

    #[test]
    fn run_id_wants_a_space_after_the_word() {
        assert_eq!(run_id(b"x run=ab y"), Some(&b"ab"[..]));
        assert_eq!(run_id(b"x run=ab"), None);
        assert_eq!(run_id(b"x run= run=cd e"), Some(&b"cd"[..]));
    }

    #[test]
    fn item_rollout_finds_the_newest_claimed_thread_on_a_codex_launcher() {
        use fleet_base::test_util::{write, Scratch};
        let s = Scratch::new("dispatch-item-rollout");
        let map = s.0.join("harnesses.json");
        write(
            &map,
            r#"{"harnesses":{"codex-mini":{"launcher":"codex"},"lazer":{"launcher":null}}}"#,
        );
        let m = map.to_str().unwrap();
        assert_eq!(harness_launcher(m, "codex-mini"), "codex");
        assert_eq!(harness_launcher(m, "lazer"), "lazer");
        assert_eq!(harness_launcher("/nonexistent", "codex"), "codex");
        let dir = s.0.join("sessions");
        write(
            &dir.join("2026/12/20/rollout-2026-12-20T10-00-00-aaa.jsonl"),
            "{}",
        );
        write(
            &dir.join("2026/12/19/rollout-2026-12-19T10-00-00-bbb.jsonl"),
            "{}",
        );
        let it = |t: &str| json::parse(t).unwrap();
        let found =
            item_rollout(&it(r#"{"sessions":"aaa bbb ccc"}"#), "codex".into(), &dir).unwrap();
        assert_eq!(found.0, "bbb");
        assert!(found
            .1
            .ends_with("2026/12/19/rollout-2026-12-19T10-00-00-bbb.jsonl"));
        assert_eq!(
            item_rollout(&it(r#"{"sessions":"aaa  ccc "}"#), "codex".into(), &dir)
                .unwrap()
                .0,
            "aaa"
        );
        // NEGATIVE CONTROL: another launcher, sessions that are no text, no rollout, a name with no `-` before the id
        assert_eq!(
            item_rollout(&it(r#"{"sessions":"aaa"}"#), "claude".into(), &dir),
            None
        );
        assert_eq!(
            item_rollout(&it(r#"{"sessions":7}"#), "codex".into(), &dir),
            None
        );
        assert_eq!(
            item_rollout(&it(r#"{"sessions":"ccc"}"#), "codex".into(), &dir),
            None
        );
        assert_eq!(item_rollout(&it(r#"{}"#), "codex".into(), &dir), None);
        assert!(!rollout_of("rollout-aaa.jsonl", "aaa"));
        assert!(rollout_of("rollout--aaa.jsonl", "aaa"));
    }
}
