//! What the queue and the roadmap know of each session: the join every other row field hangs on.

use super::{doc, pr_ref, unique, warn, words};
use crate::ask::sys::{run, with, Opt};
use crate::call::{emit, whole, Call};
use crate::clock::utc_iso;
use crate::json::{self, Value};
use crate::runtypes::RunTypes;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
mod tests;

/// The judge whose run type's items a trainee ran.
const TRAINEE_JUDGE: &str = "trainee-review";
/// A session's item can close days before it ends, and a re-observation (final, rework) comes weeks
/// after, so the queue is read from this long before the oldest due session's last update.
const BACK_SECS: f64 = 7.0 * 86_400.0; // mechanism: a week's slack on the read, never a cut of a row

/// `queue-since DUE --now N`: the day `queue-index` reads from for those rows.
pub fn since_op(c: &Call) -> Result<i32, String> {
    let now: i64 = whole(c, "--now")?;
    let due = json::slurp(&c.read_file("DUE", c.word(0, "DUE")?)?, "DUE")?;
    emit(queue_since(&due, now));
    Ok(0)
}

fn queue_since(due: &[Value], now: i64) -> String {
    let oldest = due
        .iter()
        .filter_map(|r| r.at("updated").as_f64())
        .reduce(f64::min)
        .unwrap_or(now as f64);
    utc_iso((oldest - BACK_SECS) as i64)[..10].to_string()
}

/// `queue-index [--since DAY]`: DAY is the oldest done day read, since `list --state all` alone reads
/// today's done items only. An unreadable queue prints `{}` and exits 1.
pub fn queue_op(c: &Call) -> Result<i32, String> {
    match read_queue(c.flag("--since").unwrap_or_default()) {
        Ok(v) => {
            emit(v.to_json());
            Ok(0)
        }
        Err(e) => {
            warn(&format!("queue unread: {e}"));
            emit("{}");
            Ok(1)
        }
    }
}

fn read_queue(since: &str) -> Result<Value, String> {
    let types = RunTypes::load(&crate::dispatch::sys::run_types())?;
    let mode = types
        .by_judge(TRAINEE_JUDGE)
        .ok_or_else(|| format!("{} names no run type {TRAINEE_JUDGE} judges", types.file()))?;
    let queue = crate::dispatch::sys::var("SO_QUEUE").unwrap_or_else(|| "agent-queue".into());
    let mut cmd = vec![queue.as_str(), "list", "--json", "--state", "all"];
    if !since.is_empty() {
        cmd.extend(["--since", since]);
    }
    let got = run(&cmd, &Opt::quiet());
    if !got.ok() {
        return Err(format!("{queue} list exited {}", got.code));
    }
    let items = json::slurp(&got.out, &format!("{queue} list"))?;
    let maybe: Vec<Value> = items
        .iter()
        .filter(|i| second_to_last(i).is_some())
        .cloned()
        .collect();
    let trainee: HashSet<String> = if maybe.is_empty() {
        HashSet::new()
    } else {
        let at = types.mode_indices(mode, &Value::Arr(maybe.clone()))?;
        at.items()
            .iter()
            .filter_map(|n| maybe.get(n.f() as usize))
            .map(|i| i.at("slug").text())
            .collect()
    };
    Ok(queue_index(&items, &trainee))
}

/// The session before the last of an item with several and no `landed_by`: for a trainee's item, the
/// run that left the diff (the batch review's is last).
fn second_to_last(item: &Value) -> Option<String> {
    let on = words(item.at("sessions"));
    (words(item.at("landed_by")).is_empty() && on.len() > 1).then(|| on[on.len() - 2].clone())
}

/// `{"<sid>": {agent, pr, items, iprojects, refs, landed}}` of the queue's items: the items whose
/// `sessions:` list it, their projects (the queue's project_credit, so a session in the dotfiles
/// checkout that ran an agent-runtime item counts for agent-runtime), the harness it ran on and the
/// PR the brief set, for a headless harness, and `landed`, the item PRs it landed. Those are its
/// agent-land `landed_by:` pairs, or every PR of an item it is the only session on when the item has
/// no landed_by, or, for an item in `trainee`, the PRs of its last trainee session, since the reviewer
/// session landed that diff (ar-4750: 1 landed of 36 approved diffs credited). A session that landed
/// an item without being on its `sessions:` gets only `landed`, not the item (ar-9125).
fn queue_index(items: &[Value], trainee: &HashSet<String>) -> Value {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    for i in items {
        let on = words(i.at("sessions"));
        let landed_by = words(i.at("landed_by"));
        let pairs: Vec<(&str, &str)> = landed_by
            .iter()
            .filter_map(|p| p.split_once('='))
            .filter(|(s, _)| !s.is_empty())
            .collect();
        let mut landers: Vec<String> = pairs.iter().map(|(s, _)| s.to_string()).collect();
        landers.retain(|s| !on.contains(s));
        landers.sort();
        landers.dedup();
        let alone = on.iter().collect::<HashSet<_>>().len() == 1;
        let trained = second_to_last(i).filter(|_| trainee.contains(&i.at("slug").text()));
        for (n, sid) in on.iter().chain(&landers).enumerate() {
            let at = *place.entry(sid.clone()).or_insert_with(|| {
                out.push((sid.clone(), Value::Obj(vec![])));
                out.len() - 1
            });
            let row = &mut out[at].1;
            if n < on.len() {
                work(row, i);
            }
            let credited: Vec<String> = if !landed_by.is_empty() {
                pairs
                    .iter()
                    .filter(|(s, _)| s == sid)
                    .map(|(_, r)| r.to_string())
                    .collect()
            } else if alone || trained.as_ref() == Some(sid) {
                words(i.at("pr"))
            } else {
                vec![]
            };
            let refs = credited.into_iter().filter(|r| pr_ref(r).is_some());
            append(row, "landed", refs.map(Value::Str));
        }
    }
    Value::Obj(out)
}

/// One item a session worked, added to its entry.
fn work(row: &mut Value, item: &Value) {
    let or_empty = |k: &str| match item.at(k) {
        Value::Null => Value::Str(String::new()),
        v => v.clone(),
    };
    row.put("agent", item.at("agent").clone());
    row.put("pr", item.at("pr").clone());
    append(row, "items", [item.at("slug").clone()]);
    let project = Some(item.at("project").clone()).filter(|p| p.truthy() && !p.text().is_empty());
    append(row, "iprojects", project);
    let all = unique(row.at("iprojects").items().to_vec());
    row.put("iprojects", Value::Arr(all));
    let r = Value::obj(vec![("row", or_empty("row")), ("type", or_empty("type"))]);
    append(row, "refs", [r]);
}

fn append(row: &mut Value, key: &str, more: impl IntoIterator<Item = Value>) {
    let mut v = row.at(key).items().to_vec();
    v.extend(more);
    row.put(key, Value::Arr(v));
}

/// `roadmap-index QUEUE DUE`: `{"<project>:<id>": {size, kind, area}}` for every row the due
/// sessions' items name, one roadmap read per project. An unreadable roadmap leaves its rows out (the
/// row's last class, else the item's type, then stands in): a class is a label, not a gate.
pub fn roadmap_op(c: &Call) -> Result<i32, String> {
    let queue = doc(c, 0, "QUEUE")?;
    let due = json::slurp(&c.read_file("DUE", c.word(1, "DUE")?)?, "DUE")?;
    let command = crate::dispatch::sys::var("SO_ROADMAP")
        .unwrap_or_else(|| "notes projects --roadmap".into());
    let mut rows: Vec<(String, Value)> = Vec::new();
    for project in projects(&queue, &due) {
        let got = run(&with(&command, &[&project, "--json"]), &Opt::quiet());
        rows.extend(roadmap_rows(&project, &json::values(&got.out)));
    }
    if !rows.is_empty() && rows.iter().all(|(_, r)| *r.at("area") == Value::Null) {
        warn("the roadmap rows carry no area (notes is older than the system stamp), so no session gets a system until it is rebuilt");
    }
    emit(Value::Obj(rows).to_json());
    Ok(0)
}

/// The projects of the rows the due sessions' items name.
fn projects(queue: &Value, due: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = due
        .iter()
        .filter_map(|r| r.at("session_id").as_str())
        .flat_map(|sid| queue.at(sid).at("refs").items())
        .filter_map(|r| r.at("row").as_str()?.split_once(':'))
        .map(|(p, _)| p.to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn roadmap_rows(project: &str, docs: &[Value]) -> Vec<(String, Value)> {
    docs.iter()
        .flat_map(Value::items)
        .flat_map(|t| t.at("rows").items())
        .map(|r| {
            let keep = ["size", "kind", "area"].map(|k| (k, r.at(k).clone()));
            let key = format!("{project}:{}", r.at("id").text());
            (key, Value::obj(keep.to_vec()))
        })
        .collect()
}
