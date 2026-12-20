//! fleet-bench epics' document (`store epics-json`, which forecast.sh epics_json feeds with its reads):
//! per project its flow counts, unlinked rows and plans, ETA accuracy and epics; per epic its brief,
//! plans and phases, leaf rows, items, PRs, the derived step, an ETA for open work, the newest
//! frozen baseline, on track or behind, and its score once landed.
//!
//! An open leaf whose item is on the forecast takes that item's end; the rest (the open leaves with
//! no scheduled item, or the plan phases no active item carries, whichever is more) run one after
//! another, after the agent queue drains, at the repo's phase pace. The baselines and the epic scores
//! are read here (`read_baselines`, `read_scores`), and the ETA accuracy per basis is sample.rs's
//! `accuracy` over every score. Bash keeps the reads that still run bash: the roadmaps, the plans, the
//! queue items and the forecast (plan P197; the rest of epics_json is the plan's later phases).

use super::{kpi, sample};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// What epics_json read: each project with its roadmap (`epic_projects`), every plan that names an
/// epic (`epic_plans`), every queue item, the forecast's `.items` (null when there is none), the
/// project map, the frozen baselines and epic scores of the project asked for (all with none), and
/// the ETA accuracy per basis over every score.
pub struct Input<'a> {
    pub t: i64,
    pub projects: &'a [Value],
    pub plans: &'a [Value],
    pub items: &'a [Value],
    pub fc: &'a Value,
    pub map: &'a Value,
    pub base: &'a [Value],
    pub scores: &'a [Value],
    pub acc: &'a [Value],
}

/// `of_project`: the lines of `text` that name `project` (all of them with none). A text filter
/// ahead of the parse, as the jq read had: a row that holds the text elsewhere passes and is keyed
/// out by the join.
pub fn of_project(text: &str, project: Option<&str>) -> String {
    match project {
        None => text.to_string(),
        Some(p) => {
            let k = format!("\"project\":\"{p}\"");
            text.lines()
                .filter(|l| l.contains(&k))
                .map(|l| format!("{l}\n"))
                .collect()
        }
    }
}

/// The frozen baselines file's text; nothing when it cannot be read, as the redirect gave.
pub fn read_baselines(f: &Path) -> String {
    std::fs::read(f)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Every epic score, as `epic_scores` printed them: each project's `<dir>/<p>/epics/scores.jsonl`
/// that is not empty, in name order.
pub fn read_scores(dir: &Path) -> Result<String, String> {
    let mut files: Vec<_> = match std::fs::read_dir(dir) {
        Err(_) => return Ok(String::new()),
        Ok(d) => d
            .filter_map(Result::ok)
            .map(|e| e.path().join("epics/scores.jsonl"))
            .filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
            .collect(),
    };
    files.sort();
    let mut out = String::new();
    for f in files {
        let b = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        out.push_str(&String::from_utf8_lossy(&b));
    }
    Ok(out)
}

/// `split("/") | last`: none for the empty string, whose split is `[]`.
fn last_seg(s: &str) -> Option<&str> {
    (!s.is_empty()).then(|| s.rsplit('/').next().unwrap_or(s))
}

/// A key as jq's `.key // ""` reads it, as text.
fn or_empty(v: &Value, k: &str) -> String {
    let x = v.at(k);
    if x.truthy() {
        x.text()
    } else {
        String::new()
    }
}

/// PLAN_ITEMS_JQ `plan_names`: an item's plan file name (none with no `plan:`) and its task (none
/// for a canary, which replays a landed phase's task and owns no phase).
struct Names {
    b: Option<String>,
    t: String,
}

impl Names {
    fn of(i: &Value) -> Names {
        let canary = or_empty(i, "from") == "canary";
        Names {
            b: last_seg(&or_empty(i, "plan")).map(str::to_string),
            t: if canary {
                String::new()
            } else {
                or_empty(i, "task")
            },
        }
    }

    /// `names_base($b)`: its plan is that file, or its task names `/<b>`.
    fn names_base(&self, b: &str) -> bool {
        self.b.as_deref() == Some(b) || self.t.contains(&format!("/{b}"))
    }

    /// `names_plan($p)`: names_base of the plan's file name.
    fn names_plan(&self, file: &str) -> bool {
        self.names_base(last_seg(file).unwrap_or(""))
    }
}

/// `match("/([^/]*?\\.md)"; "g") | .captures[0].string`: each `/<name>.md` in `t`, to the first
/// `.md` after the slash, left to right.
fn md_names(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(j) = t[i..].find('/') {
        let from = i + j + 1;
        let rest = &t[from..];
        let seg = &rest[..rest.find('/').unwrap_or(rest.len())];
        match seg.find(".md") {
            Some(k) => {
                out.push(&rest[..k + 3]);
                i = from + k + 3;
            }
            None => i = from,
        }
    }
    out
}

/// epics_json's jq `plan_counts`: {<name>: how many items name it}, each item counted once under its
/// plan: name and each `/<name>.md` in its task.
fn plan_counts<'n>(keyed: impl IntoIterator<Item = &'n Names>) -> HashMap<String, usize> {
    let mut pc = HashMap::new();
    for n in keyed {
        let mut names: Vec<&str> = n.b.as_deref().into_iter().collect();
        names.extend(md_names(&n.t));
        names.sort_unstable();
        names.dedup();
        for x in names {
            *pc.entry(x.to_string()).or_insert(0) += 1;
        }
    }
    pc
}

/// epics_json's jq `one_md`: a name that ends in its one `.md`, which plan_counts counts as names_base would.
fn one_md(b: &str) -> bool {
    b.strip_suffix(".md").is_some_and(|s| !s.contains(".md"))
}

/// A list keyed by a field's text, each list in input order (group_by is a stable sort); rows with
/// the field null are left out.
fn keyed_by<'v>(
    rows: impl IntoIterator<Item = &'v Value>,
    key: impl Fn(&Value) -> Option<String>,
) -> HashMap<String, Vec<&'v Value>> {
    let mut m: HashMap<String, Vec<&Value>> = HashMap::new();
    for r in rows {
        if let Some(k) = key(r) {
            m.entry(k).or_default().push(r);
        }
    }
    m
}

/// `unique_by(.id)`: sorted by id, the first row of each id.
fn unique_by_id<'v>(rows: impl IntoIterator<Item = &'v Value>) -> Vec<&'v Value> {
    let g = json::group_by(rows.into_iter().collect(), |r| r.at("id").clone());
    g.into_iter().filter_map(|g| g.first().copied()).collect()
}

/// jq's `unique`: sorted in jq's order, repeats dropped.
fn unique(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by(json::cmp);
    v.dedup_by(|a, b| json::cmp(a, b).is_eq());
    v
}

/// jq's `max` over these values, null over none.
fn max_of(v: impl IntoIterator<Item = Value>) -> Value {
    v.into_iter()
        .reduce(|a, b| if json::cmp(&b, &a).is_ge() { b } else { a })
        .unwrap_or(Value::Null)
}

fn num(n: f64) -> Value {
    Value::Num(n)
}

fn sv(s: &str) -> Value {
    Value::Str(s.into())
}

/// The fields of `v` named, each as `{a, b}` picks it.
fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::obj(keys.iter().map(|k| (*k, v.at(k).clone())).collect())
}

/// A baseline's or a score's `<project>/<epic>`.
fn epic_key(v: &Value) -> String {
    format!("{}/{}", v.at("project").text(), v.at("epic").text())
}

/// The newest frozen baseline of each `<project>/<epic>` with how many there are, `n`:
/// `group_by([.project, .epic]) | map(sort_by(.made_epoch) | last + {n: length})`.
fn newest_baselines(base: &[Value]) -> HashMap<String, Value> {
    let mut newest: HashMap<String, (&Value, usize)> = HashMap::new();
    for b in base {
        let e = newest.entry(epic_key(b)).or_insert((b, 0));
        e.1 += 1;
        if json::cmp(b.at("made_epoch"), e.0.at("made_epoch")).is_ge() {
            e.0 = b;
        }
    }
    newest
        .into_iter()
        .map(|(k, (b, n))| {
            let mut b = b.clone();
            b.put("n", num(n as f64));
            (k, b)
        })
        .collect()
}

/// The joins every project reads, made once (the old jq's keyed lookups: a scan per epic of every
/// row and plan was most of the jq's 1.3 s over 335 epics, ar-7871).
struct Shared<'a> {
    t: i64,
    fc: &'a Value,
    trackers: &'a Value,
    plans: &'a [Value],
    /// The items of each `<project>:<row>` they came from.
    byrow: HashMap<String, Vec<&'a Value>>,
    /// The items not done (`$act`), with their plan names.
    act: Vec<(&'a Value, Names)>,
    /// How many plan_keyed active items name each plan file (`$PC`).
    pc: HashMap<String, usize>,
    /// The plans of each epic (`$PE`).
    pe: HashMap<String, Vec<&'a Value>>,
    /// The file name of every plan read (`$PB`).
    pb: HashSet<String>,
    /// The newest frozen baseline of each `<project>/<epic>`, with how many there are (`$B`).
    base: HashMap<String, Value>,
    /// The score of each `<project>/<epic>` (`$S`).
    score: HashMap<String, &'a Value>,
    /// The accuracy row of each basis kind (`$acc`).
    acc: HashMap<String, &'a Value>,
    scores: &'a [Value],
}

impl<'a> Shared<'a> {
    fn new(i: &Input<'a>) -> Shared<'a> {
        let byrow = keyed_by(i.items, |it| {
            let r = or_empty(it, "row");
            r.contains(':').then_some(r)
        });
        let act: Vec<(&Value, Names)> = i
            .items
            .iter()
            .filter(|it| *it.at("state") != sv("done"))
            .map(|it| (it, Names::of(it)))
            .collect();
        let pc = plan_counts(act.iter().map(|(_, n)| n).filter(|n| keyed(n)));
        let pe = keyed_by(i.plans, |p| {
            let e = p.at("epic");
            (*e != Value::Null).then(|| e.text())
        });
        let pb = i
            .plans
            .iter()
            .filter_map(|p| last_seg(&p.at("file").text()).map(str::to_string))
            .collect();
        let base = newest_baselines(i.base);
        let score = i.scores.iter().map(|s| (epic_key(s), s)).collect();
        Shared {
            t: i.t,
            fc: i.fc,
            trackers: i.map.or("trackers", &Value::Null),
            plans: i.plans,
            byrow,
            act,
            pc,
            pe,
            pb,
            base,
            score,
            acc: i.acc.iter().map(|a| (a.at("basis").text(), a)).collect(),
            scores: i.scores,
        }
    }

    /// The items of a project's row.
    fn row_items(&self, project: &str, r: &Value) -> &[&'a Value] {
        self.byrow
            .get(&format!("{project}:{}", r.at("id").text()))
            .map_or(&[], Vec::as_slice)
    }

    /// How many active items hold plan `b`'s phases: plan_counts for a name that ends in its one
    /// `.md`, else names_base over the plan_keyed items.
    fn queued(&self, b: &str) -> usize {
        if one_md(b) {
            return self.pc.get(b).copied().unwrap_or(0);
        }
        let keyed = self.act.iter().map(|(_, n)| n).filter(|n| keyed(n));
        keyed.filter(|n| n.names_base(b)).count()
    }

    /// epics_json's jq `unlinked_plans`: the plans a project's active items name that no read plan is.
    fn unlinked_plans(&self, project: &Value) -> Value {
        let v = self
            .act
            .iter()
            .filter(|(it, _)| it.at("project") == project)
            .filter(|(it, n)| {
                let p = or_empty(it, "plan");
                !p.is_empty()
                    && !last_seg(&p).is_some_and(|b| self.pb.contains(b))
                    && self
                        .plans
                        .iter()
                        .all(|pl| !n.names_plan(&pl.at("file").text()))
            })
            .map(|(it, _)| it.at("plan").clone());
        Value::Arr(unique(v.collect()))
    }

    /// The forecast's pace for a repo: its own, else the fleet's; null with no forecast.
    fn pace(&self, repo: &Value) -> Value {
        let p = self.fc.at("pace");
        let own = match repo {
            Value::Str(r) => p.at("repos").at(r),
            _ => &Value::Null,
        };
        if own.truthy() {
            own.clone()
        } else {
            p.at("fleet").clone()
        }
    }
}

/// epics_json's jq `plan_keyed`: an item that names a plan by its `plan:` or a `.md` in its task.
fn keyed(n: &Names) -> bool {
    n.b.is_some() || n.t.contains(".md")
}

/// Each open leaf's end on the forecast, from its first open item the forecast ends; none for a
/// leaf with no such item.
fn leaf_ends<'v>(s: &Shared<'v>, pname: &str, er: &[&Value]) -> Vec<Option<&'v Value>> {
    let ends = s.fc.at("ends");
    er.iter()
        .filter(|r| *r.at("state") != sv("done"))
        .map(|r| {
            s.row_items(pname, r)
                .iter()
                .filter(|it| *it.at("state") != sv("done"))
                .filter_map(|it| match it.at("slug") {
                    Value::Str(k) => Some(ends.at(k)).filter(|e| e.truthy()),
                    _ => None,
                })
                .next()
        })
        .collect()
}

/// `{eta, why}` of an open epic: its open leaves' scheduled ends, then the tail of unscheduled
/// leaves or open plan phases at the repo's pace after the queue drains.
fn eta(s: &Shared, pname: &str, er: &[&Value], ep: &[Value], pace: &Value) -> (Value, Value) {
    let t = s.t as f64;
    let ends = leaf_ends(s, pname, er);
    let sch: Vec<&Value> = ends.iter().flatten().copied().collect();
    let phases: f64 = ep
        .iter()
        .map(|p| (p.at("open").len() - p.at("queued").f()).max(0.0))
        .sum();
    let tail = (ends.iter().filter(|e| e.is_none()).count() as f64).max(phases);
    if sch.is_empty() && tail == 0.0 {
        return (Value::Null, sv("no rows or plan phases filed"));
    }
    if tail > 0.0 && *pace == Value::Null {
        return (Value::Null, sv("no phase pace measured yet"));
    }
    let basis = if tail == 0.0 {
        "queue".to_string()
    } else if sch.is_empty() {
        format!("pace({})", pace.at("basis").text())
    } else {
        format!("queue+pace({})", pace.at("basis").text())
    };
    // [$sch[].<at>] + the tail's end after the queue's finish, max, floored
    let end = |at: &str, finish: &str, per: &str| -> f64 {
        let mut v: Vec<Value> = sch.iter().map(|e| e.at(at).clone()).collect();
        if tail > 0.0 {
            let from = max_of([num(t), s.fc.or(finish, &num(t)).clone()]).f();
            v.push(num(from + tail * pace.at(per).f()));
        }
        max_of(v).f().floor()
    };
    let (p50, slow) = (
        end("p50", "finish_p50", "P"),
        end("slow", "finish_slow", "S"),
    );
    let kind = sample::kind(&Value::Str(basis.clone())).unwrap_or_default();
    let f = s
        .acc
        .get(&kind)
        .map_or(Value::Null, |a| a.at("factor").clone());
    let cal = if f == Value::Null {
        Value::Null
    } else {
        num((t + (p50 - t) * f.f()).floor())
    };
    let eta = Value::obj(vec![
        ("p50", num(p50)),
        ("slow", num(slow.max(p50))),
        ("basis", Value::Str(basis)),
        ("scheduled", num(sch.len() as f64)),
        ("unscheduled", num(tail)),
        ("factor", f),
        ("cal_p50", cal),
    ]);
    (eta, Value::Null)
}

/// Each row with the epic it climbs to by its `#of/` links, three levels at most (story, subtask).
fn leaf_epics<'v>(
    rows: &[&'v Value],
    epic_ids: &HashSet<String>,
) -> Vec<(&'v Value, Option<String>)> {
    let by_id: HashMap<String, &Value> = rows.iter().map(|r| (r.at("id").text(), *r)).collect();
    let up = |id: &Value| -> Option<String> {
        let mut id = id.text();
        for _ in 0..3 {
            let par = by_id
                .get(&id)
                .map(|r| or_empty(r, "parent"))
                .unwrap_or_default();
            if par.is_empty() {
                return None;
            }
            if epic_ids.contains(&par) {
                return Some(par);
            }
            id = par;
        }
        None
    };
    rows.iter().map(|r| (*r, up(r.at("id")))).collect()
}

/// A project's flow counts: ideas (with its open decide rows), briefs, plans, epics, linked rows,
/// and its landed and verified epics.
fn flow(p: &Value, rows: &[&Value], lv: &[(&Value, Option<String>)], eps: &[Value]) -> Value {
    let count = |f: &dyn Fn(&Value) -> bool| num(eps.iter().filter(|e| f(e)).count() as f64);
    let open_decide = rows
        .iter()
        .filter(|r| *r.at("kind") == sv("decide") && *r.at("state") != sv("done"))
        .count();
    let linked = lv.iter().filter(|(_, e)| e.is_some()).count();
    Value::obj(vec![
        ("ideas", num(p.at("ideas").f() + open_decide as f64)),
        ("briefs", num(p.at("briefs").len())),
        ("plans", num(eps.iter().map(|e| e.at("plans").len()).sum())),
        ("epics", num(eps.len() as f64)),
        ("rows", num(linked as f64)),
        ("landed", count(&|e| *e.at("step") == sv("landed"))),
        ("verified", count(&|e| *e.at("step") == sv("verified"))),
    ])
}

/// A project's ETA accuracy over its epic scores that have a ratio.
fn accuracy(s: &Shared, name: &Value) -> Value {
    let ps: Vec<&Value> = s
        .scores
        .iter()
        .filter(|x| x.at("project") == name && *x.at("ratio") != Value::Null)
        .collect();
    let n_of = |f: &dyn Fn(&Value) -> bool| num(ps.iter().filter(|x| f(x)).count() as f64);
    Value::obj(vec![
        ("scored", num(ps.len() as f64)),
        (
            "median_ratio",
            kpi::median(ps.iter().map(|x| x.at("ratio")).collect()),
        ),
        ("on_time", n_of(&|x| *x.at("verdict") == sv("ahead"))),
        ("within_slow", n_of(&|x| x.at("within_slow").truthy())),
    ])
}

/// One project's epics and its flow, unlinked and accuracy figures.
fn project(s: &Shared, p: &Value) -> Value {
    let pname = p.at("name").text();
    let rm = p.at("rm").items();
    let list = |k: &str| unique_by_id(rm.iter().flat_map(|r| r.at(k).items()));
    let (open, closed, rows) = (list("epics"), list("closed_epics"), list("rows"));
    let epic_ids: HashSet<String> = open
        .iter()
        .chain(&closed)
        .map(|e| e.at("id").text())
        .collect();
    let lv = leaf_epics(&rows, &epic_ids);
    let mut by_epic: HashMap<&str, Vec<&Value>> = HashMap::new();
    for (r, e) in &lv {
        if let Some(e) = e {
            by_epic.entry(e.as_str()).or_default().push(r);
        }
    }
    let name = p.at("name");
    let repo = match s.trackers.at(&pname).at("repo") {
        r if r.truthy() => r.clone(),
        _ => name.clone(),
    };
    let pace = match s.fc {
        Value::Null => Value::Null,
        _ => s.pace(&repo),
    };
    let tagged = open
        .iter()
        .map(|e| (*e, "open"))
        .chain(closed.iter().map(|e| (*e, "closed")));
    let eps: Vec<Value> = tagged
        .map(|(e, state)| {
            let er = by_epic
                .get(e.at("id").text().as_str())
                .map_or(&[][..], Vec::as_slice);
            epic(s, p, &pname, e, state, er, &pace)
        })
        .collect();
    let loose = lv
        .iter()
        .filter(|(r, e)| e.is_none() && *r.at("state") != sv("done"))
        .map(|(r, _)| r.at("id").clone());
    let unlinked = Value::obj(vec![
        ("rows", Value::Arr(loose.collect())),
        ("plans", s.unlinked_plans(name)),
    ]);
    Value::obj(vec![
        ("project", name.clone()),
        ("profile", p.at("profile").clone()),
        ("repo", repo),
        ("pace", pace),
        ("flow", flow(p, &rows, &lv, &eps)),
        ("unlinked", unlinked),
        ("accuracy", accuracy(s, name)),
        ("epics", Value::Arr(eps)),
    ])
}

/// The items of an epic's leaves, each with the row it came from.
fn epic_items(s: &Shared, pname: &str, er: &[&Value]) -> Vec<Value> {
    er.iter()
        .flat_map(|r| {
            s.row_items(pname, r).iter().map(|it| {
                Value::obj(vec![
                    ("slug", it.at("slug").clone()),
                    ("state", it.at("state").clone()),
                    ("pr", it.or("pr", &Value::Null).clone()),
                    ("row", r.at("id").clone()),
                ])
            })
        })
        .collect()
}

/// An epic's plans: each one's phase counts, its open phases, and how many active items hold them.
fn epic_plans(s: &Shared, e: &Value) -> Vec<Value> {
    let pls = s.pe.get(&e.at("id").text()).map_or(&[][..], Vec::as_slice);
    pls.iter()
        .map(|pl| {
            let b = last_seg(&pl.at("file").text()).unwrap_or("").to_string();
            let ph = pl.at("phases").items();
            let open: Vec<Value> = ph
                .iter()
                .filter(|x| *x.at("state") == sv("open"))
                .map(|x| x.at("name").clone())
                .collect();
            Value::obj(vec![
                ("file", pl.at("file").clone()),
                ("done", num((ph.len() - open.len()) as f64)),
                ("total", num(ph.len() as f64)),
                ("open", Value::Arr(open)),
                ("queued", num(s.queued(&b) as f64)),
            ])
        })
        .collect()
}

/// An open epic whose leaves all landed: none open, some done, and not a standing epic.
fn leaves_landed(e: &Value) -> bool {
    *e.at("open") == num(0.0)
        && json::cmp(e.at("done"), &num(0.0)) == Ordering::Greater
        && *e.at("standing") != Value::Bool(true)
}

/// The step an epic stands at, from verified down to a bare epic.
fn step(e: &Value, state: &str, er: &[&Value], ep: &[Value], brief: &Value) -> Value {
    sv(if state == "closed" && e.at("verified").truthy() {
        "verified"
    } else if state == "closed" || leaves_landed(e) {
        "landed"
    } else if !er.is_empty() {
        "rows"
    } else if !ep.is_empty() {
        "plan"
    } else if *brief != Value::Null {
        "brief"
    } else {
        "epic"
    })
}

/// On track or behind its newest baseline: behind once now is past the baseline's p50 or the
/// ETA's p50 is past its slow end; null with no baseline or no ETA.
fn track(t: i64, b: Option<&Value>, eta: &Value) -> Value {
    match b {
        Some(b) if *eta != Value::Null => {
            let late = json::cmp(&num(t as f64), b.at("p50")).is_gt()
                || json::cmp(eta.at("p50"), b.at("slow")).is_gt();
            sv(if late { "behind" } else { "on track" })
        }
        _ => Value::Null,
    }
}

/// The fields of a baseline an epic shows.
const BASELINE_KEYS: [&str; 8] = [
    "made_epoch",
    "reason",
    "total",
    "total_weight",
    "p50",
    "slow",
    "basis",
    "n",
];

/// An epic's PRs: its leaves' `prs` and each item's space-separated `pr`, sorted and unique.
fn epic_prs(er: &[&Value], ei: &[Value]) -> Value {
    let mut prs: Vec<Value> = Vec::new();
    for r in er {
        match r.at("prs") {
            Value::Arr(a) => prs.extend(a.iter().cloned()),
            Value::Obj(kv) => prs.extend(kv.iter().map(|(_, v)| v.clone())),
            _ => {}
        }
    }
    for i in ei {
        let t = match i.at("pr") {
            Value::Null => continue,
            v => v.text(),
        };
        if !t.is_empty() {
            prs.extend(t.split(' ').map(sv));
        }
    }
    Value::Arr(unique(prs))
}

/// The file of the brief a project has for an epic; null with none.
fn brief_of(p: &Value, e: &Value) -> Value {
    p.at("briefs")
        .items()
        .iter()
        .find(|b| b.at("epic") == e.at("id"))
        .map_or(Value::Null, |b| b.or("file", &Value::Null).clone())
}

/// One epic's object: its step, plans, rows, items, PRs, ETA, baseline, track and score.
fn epic(
    s: &Shared,
    p: &Value,
    pname: &str,
    e: &Value,
    state: &str,
    er: &[&Value],
    pace: &Value,
) -> Value {
    let k = format!("{pname}/{}", e.at("id").text());
    let ei = epic_items(s, pname, er);
    let prs = epic_prs(er, &ei);
    let ep = epic_plans(s, e);
    let brief = brief_of(p, e);
    let over = state == "closed" || leaves_landed(e);
    let step = step(e, state, er, &ep, &brief);
    let (eta, why) = if over {
        (Value::Null, Value::Null)
    } else {
        eta(s, pname, er, &ep, pace)
    };
    let b = s.base.get(&k);
    let track = track(s.t, b, &eta);
    let baseline = b.map_or(Value::Null, |b| pick(b, &BASELINE_KEYS));
    let score = s.score.get(&k).map_or(Value::Null, |x| (*x).clone());
    let (ow, dw) = (e.at("open_weight").f(), e.at("done_weight").f());
    let rows = er
        .iter()
        .map(|r| pick(r, &["id", "kind", "title", "size", "state", "prs"]));
    Value::obj(vec![
        ("id", e.at("id").clone()),
        ("title", e.at("title").clone()),
        ("system", e.or("system", &sv("")).clone()),
        ("version", e.at("version").clone()),
        ("state", sv(state)),
        ("verified", e.at("verified").clone()),
        ("proof", e.at("proof").clone()),
        ("open", e.at("open").clone()),
        ("done", e.at("done").clone()),
        ("open_weight", e.at("open_weight").clone()),
        ("done_weight", e.at("done_weight").clone()),
        ("progress", kpi::ratio(dw, ow + dw)),
        ("step", step),
        ("brief", brief),
        ("plans", Value::Arr(ep)),
        ("rows", Value::Arr(rows.collect())),
        ("items", Value::Arr(ei)),
        ("prs", prs),
        ("eta", eta),
        ("no_eta", why),
        ("baseline", baseline),
        ("track", track),
        ("score", score),
    ])
}

/// epics_json's document over what it read.
pub fn epics(i: &Input) -> Value {
    let s = Shared::new(i);
    let projects = i.projects.iter().map(|p| project(&s, p)).collect();
    Value::obj(vec![
        ("made_epoch", num(i.t as f64)),
        ("made_at", Value::Str(clock::local_iso(i.t))),
        ("projects", Value::Arr(projects)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn vs(s: &str) -> Vec<Value> {
        v(s).items().to_vec()
    }

    #[test]
    fn md_names_reads_each_slash_name_to_its_first_md() {
        assert_eq!(
            md_names("do /a/plan-x.md then /b.md.md and /c/d"),
            ["plan-x.md", "b.md"]
        );
        assert_eq!(
            md_names("no plan here, a.md has no slash"),
            Vec::<&str>::new()
        );
        assert_eq!(md_names("/x.mdy/z.md"), ["x.md", "z.md"]);
    }

    #[test]
    fn one_md_is_a_name_with_its_only_md_at_the_end() {
        assert!(one_md("plan-a.md"));
        assert!(!one_md("plan.md.md"));
        assert!(!one_md("plan-a"));
    }

    #[test]
    fn plan_counts_counts_an_item_once_per_name() {
        let n = [
            Names {
                b: Some("a.md".into()),
                t: "phase of /p/a.md and /p/b.md".into(),
            },
            Names {
                b: None,
                t: "/q/b.md".into(),
            },
        ];
        let pc = plan_counts(&n);
        assert_eq!(pc.get("a.md"), Some(&1));
        assert_eq!(pc.get("b.md"), Some(&2));
        assert_eq!(pc.len(), 2);
    }

    #[test]
    fn of_project_keeps_the_lines_that_name_it() {
        let t = "{\"project\":\"a\",\"x\":1}\n{\"project\":\"ab\"}\n{\"project\":\"b\"}\n";
        assert_eq!(of_project(t, Some("a")), "{\"project\":\"a\",\"x\":1}\n");
        assert_eq!(of_project(t, None), t);
    }

    #[test]
    fn read_scores_joins_each_project_file_in_name_order() {
        let s = Scratch::new("epics-scores");
        write(&s.0.join("b/epics/scores.jsonl"), "{\"project\":\"b\"}\n");
        write(&s.0.join("a/epics/scores.jsonl"), "{\"project\":\"a\"}\n");
        write(&s.0.join("c/epics/scores.jsonl"), "");
        assert_eq!(
            read_scores(&s.0).unwrap(),
            "{\"project\":\"a\"}\n{\"project\":\"b\"}\n"
        );
        assert_eq!(read_scores(&s.0.join("none")).unwrap(), "");
        assert_eq!(read_baselines(&s.0.join("none")), "");
    }

    /// One project: an open epic with a row whose item is on the forecast and carries its plan's
    /// one open phase, a verified closed epic, a loose row and an item on a plan no epic has.
    fn doc(base: &str) -> Value {
        let projects = vs(
            r##"[{"name":"p","profile":"lab","ideas":1,"briefs":[],"rm":[{
            "epics":[{"id":"E1","title":"one","version":"v1","open":1,"done":0,"open_weight":2,"done_weight":0}],
            "closed_epics":[{"id":"E2","title":"two","verified":true,"open":0,"done":3,"open_weight":0,"done_weight":3}],
            "rows":[{"id":"R1","kind":"story","parent":"E1","state":"open","prs":["#5"]},
                    {"id":"R9","kind":"story","state":"open"}]}]}]"##,
        );
        let plans = vs(
            r#"[{"file":"/x/plan-a.md","epic":"E1","phases":[{"name":"P1","state":"open"},{"name":"P2","state":"done"}]}]"#,
        );
        let items = vs(
            r#"[{"slug":"s1","project":"p","row":"p:R1","state":"running","pr":"o/r#7","plan":"/x/plan-a.md","task":"P1"},
            {"slug":"s2","project":"p","state":"queued","plan":"/y/other.md","task":"t"},
            {"slug":"s3","project":"p","state":"done","plan":"/z/old.md","task":"t"}]"#,
        );
        let fc = v(
            r#"{"ends":{"s1":{"p50":2000,"slow":3000}},"finish_p50":1500,"finish_slow":1600,"pace":{"fleet":{"P":100,"S":200,"basis":"fleet"}}}"#,
        );
        let base = vs(base);
        let i = Input {
            t: 1000,
            projects: &projects,
            plans: &plans,
            items: &items,
            fc: &fc,
            map: &Value::Null,
            base: &base,
            scores: &[],
            acc: &[],
        };
        epics(&i)
    }

    #[test]
    fn epics_joins_rows_items_plans_eta_and_baseline() {
        let d = doc(
            r#"[{"project":"p","epic":"E1","made_epoch":5,"p50":900,"slow":900},
            {"project":"p","epic":"E1","made_epoch":10,"p50":1500,"slow":2500}]"#,
        );
        let p = &d.at("projects").items()[0];
        assert_eq!(p.at("repo").to_json(), "\"p\"");
        assert_eq!(
            p.at("unlinked").to_json(),
            r#"{"rows":["R9"],"plans":["/y/other.md"]}"#
        );
        let e = p.at("epics").items();
        let (e1, e2) = (&e[0], &e[1]);
        assert_eq!(e1.at("step").to_json(), "\"rows\"");
        assert_eq!(e1.at("prs").to_json(), r##"["#5","o/r#7"]"##);
        assert_eq!(e1.at("plans").items()[0].at("queued").to_json(), "1");
        assert_eq!(
            e1.at("eta").to_json(),
            r#"{"p50":2000,"slow":3000,"basis":"queue","scheduled":1,"unscheduled":0,"factor":null,"cal_p50":null}"#
        );
        assert_eq!(e1.at("baseline").at("made_epoch").to_json(), "10");
        assert_eq!(e1.at("baseline").at("n").to_json(), "2");
        assert_eq!(e1.at("track").to_json(), "\"on track\"");
        assert_eq!(e2.at("step").to_json(), "\"verified\"");
        assert_eq!(e2.at("eta").to_json(), "null");
        assert_eq!(p.at("flow").at("verified").to_json(), "1");
    }

    #[test]
    fn an_eta_past_the_baseline_slow_is_behind() {
        let d = doc(r#"[{"project":"p","epic":"E1","made_epoch":10,"p50":1500,"slow":1800}]"#);
        let e1 = &d.at("projects").items()[0].at("epics").items()[0];
        assert_eq!(e1.at("track").to_json(), "\"behind\"");
    }
}
