//! The pipeline snapshot's reads: each text its caller gathered, read the way the old jq read it.

use super::epoch;
use super::ingest::{intake, read_ingest, registry, IntakeState};
use super::snapshot::snapshot;
use super::steps::Reads;
use crate::bench::board;
use fleet_base::json::{self, Value};
use std::collections::HashSet;
use std::path::Path;

/// What the pipeline snapshot reads: the queue, board, record and pass texts its caller read, and where
/// the rest lives; None for a source that could not be read.
pub struct Sources<'a> {
    pub t: i64,
    pub factory: &'a Path,
    pub profile: &'a str,
    pub ingest: Option<&'a Path>,
    /// the runner confs (LEDGER_CONF_DIR), whose NAMEs are the flow's runner doors
    pub conf_dir: Option<&'a Path>,
    /// the intake runner's agent-proof state (BENCH_INTAKE_DIR) and how many pass lines to read
    pub intake_dir: Option<&'a str>,
    pub intake_tail: usize,
    pub stopped: Option<&'a str>,
    pub items: Option<&'a str>,
    pub done: Option<&'a str>,
    pub feed: Option<&'a str>,
    pub record: Option<&'a str>,
    pub verdicts: Option<&'a str>,
    pub headroom: Option<&'a Path>,
    pub passes: Option<&'a str>,
    pub holder: &'a str,
}

fn read(p: &Path) -> Option<String> {
    let bytes = std::fs::read(p).ok()?;
    Some(
        String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    )
}

/// Every JSON value of a read; None when it was not read or is not JSON (a failed `jq -s`).
fn all(text: Option<&str>) -> Option<Vec<Value>> {
    board::values_in(text?, "a pipeline source").ok()
}

/// The read's first value that `keep` takes (`jq -ce 'select(...)'` then `[0]`); null when none
/// does or the read is not JSON throughout.
fn first_where(text: Option<&str>, keep: fn(&Value) -> bool) -> Value {
    all(text)
        .and_then(|vs| vs.into_iter().find(keep))
        .unwrap_or(Value::Null)
}

/// The runner names the flow counts as doors: each conf's first `NAME=`, else its file name.
fn runners(dir: Option<&Path>) -> HashSet<String> {
    let Some(entries) = dir.and_then(|d| std::fs::read_dir(d).ok()) else {
        return HashSet::new();
    };
    entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let stem = name
                .strip_suffix(".conf")
                .filter(|_| !name.starts_with('.'))?;
            let text = read(&dir?.join(&name)).unwrap_or_default();
            // split on \n alone: sed keeps a CRLF conf's \r on the name, and so does this
            let n = text
                .split('\n')
                .find_map(|l| l.strip_prefix("NAME="))
                .unwrap_or("");
            Some(if n.is_empty() {
                stem.to_string()
            } else {
                n.to_string()
            })
        })
        .collect()
}

/// A file's text as `$(cat f)` holds it: trailing newlines cut.
fn trimmed(p: &Path) -> Option<String> {
    read(p).map(|s| s.trim_end_matches('\n').to_string())
}

/// The intake step's object over the runner's state dir; null when its log cannot be read or
/// holds no pass line (the grep in the old pipe failed it).
fn intake_at(dir: Option<&str>, tail: usize, t: i64) -> Value {
    let Some(d) = dir else { return Value::Null };
    let Some(log) = read(&Path::new(d).join("activity.log")) else {
        return Value::Null;
    };
    if !log.split('\n').any(|l| l.contains(" outcome=")) {
        return Value::Null;
    }
    let since = trimmed(&Path::new(d).join("held_since"))
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<f64>().ok());
    let why = trimmed(&Path::new(d).join("held_why")).unwrap_or_default();
    let s = IntakeState {
        log: &log,
        since,
        why: &why,
        name: d.rsplit('/').next().unwrap_or(d),
        tail,
    };
    intake(&s, t)
}

/// The dispatch pass record's lines of the 24h before t, each with its epoch.
fn passes_at(text: Option<&str>, t: i64) -> Option<Vec<(i64, Value)>> {
    Some(
        text?
            .split('\n')
            .filter_map(json::parse)
            .filter(|v| matches!(v, Value::Obj(_)))
            .filter_map(|v| Some((epoch(v.at("ts"))?, v)))
            .filter(|(e, _)| *e > t - 86_400)
            .collect(),
    )
}

/// The board feed's agent rows nobody has started (`BoardCount.open`); null while its groups are not known.
fn not_worked(board: &Value) -> Value {
    let sorted = matches!(board.at("sorted"), Value::Obj(_));
    json::num_or_null(board.at("open").as_f64().filter(|_| sorted))
}

/// The snapshot over `src`, or why the pipeline cannot be read.
pub fn json(src: &Sources) -> Result<Value, String> {
    let bad = |why: &str| {
        format!(
            "pipeline: the pipeline of {}/factory.json cannot be read ({why}), so there are no steps to count",
            src.factory.display()
        )
    };
    let doc = agent_core::stages::value_at(src.factory).map_err(|e| bad(&e))?;
    let reg = json::parse(&doc.to_string())
        .as_ref()
        .and_then(registry)
        .ok_or_else(|| bad("a ledger spec is malformed"))?;
    let t = src.t;
    let feed = first_where(src.feed, |v| matches!(v.at("rows"), Value::Arr(_)));
    let inbox = match feed.at("inbox").at("lines") {
        Value::Arr(l) => Some(l.iter().map(|x| x.at("text").clone()).collect()),
        _ => None,
    };
    let reads = Reads {
        t,
        runners: runners(src.conf_dir),
        ingest: src.ingest.and_then(read).map(|text| read_ingest(&text, t)),
        intake: intake_at(src.intake_dir, src.intake_tail, t),
        stop: first_where(src.stopped, |v| matches!(v, Value::Obj(_))),
        items: all(src.items),
        done: all(src.done),
        rows: match feed.at("rows") {
            Value::Arr(r) => Some(r.clone()),
            _ => None,
        },
        inbox,
        backlog: not_worked(feed.at("totals").at("board")),
        record: first_where(src.record, |v| matches!(v.at("steps"), Value::Arr(_))),
        verdicts: all(src.verdicts),
        headroom: first_where(src.headroom.and_then(read).as_deref(), |v| {
            matches!(v, Value::Obj(_))
        }),
        passes: passes_at(src.passes, t),
        profile: src.profile.to_string(),
        holder: src.holder.to_string(),
    };
    Ok(snapshot(&reg, &reads))
}
