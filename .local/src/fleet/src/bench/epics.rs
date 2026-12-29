//! fleet-bench epics' document (native/epics_run.rs feeds it its reads):
//! per project its flow counts, unlinked rows and plans, and epics; per epic its brief, plans and
//! phases, leaf rows, items, PRs and the derived step. It gives no date: an epic estimate comes
//! back only once a method passes a nightly score.

use super::kpi;
use crate::clock;
use crate::json::{self, Value};
use crate::queue::owners::Item;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// What epics_json read: each project with its roadmap (`epic_projects`), every plan that names an
/// epic (`epic_plans`), every queue item and the project map.
pub struct Input<'a> {
    pub t: i64,
    pub projects: &'a [Value],
    pub plans: &'a [Value],
    pub items: &'a [Value],
    pub map: &'a Value,
}

/// `split("/") | last`: none for the empty string, whose split is `[]`.
fn last_seg(s: &str) -> Option<&str> {
    (!s.is_empty()).then(|| s.rsplit('/').next().unwrap_or(s))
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
fn plan_counts<'n>(keyed: impl IntoIterator<Item = &'n Item>) -> HashMap<String, usize> {
    let mut pc = HashMap::new();
    for n in keyed {
        let mut names: Vec<&str> = last_seg(&n.plan).into_iter().collect();
        names.extend(md_names(task_of(n)));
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

fn num(n: f64) -> Value {
    Value::Num(n)
}

/// The joins every project reads, made once (the old jq's keyed lookups: a scan per epic of every
/// row and plan was most of the jq's 1.3 s over 335 epics, ar-7871).
struct Shared<'a> {
    trackers: &'a Value,
    plans: &'a [Value],
    /// The items of each `<project>:<row>` they came from.
    byrow: HashMap<String, Vec<&'a Value>>,
    /// The items not done (`$act`), with their plan names.
    act: Vec<(&'a Value, Item)>,
    /// How many plan_keyed active items name each plan file (`$PC`).
    pc: HashMap<String, usize>,
    /// The plans of each epic (`$PE`).
    pe: HashMap<String, Vec<&'a Value>>,
    /// The file name of every plan read (`$PB`).
    pb: HashSet<String>,
}

impl<'a> Shared<'a> {
    fn new(i: &Input<'a>) -> Shared<'a> {
        let byrow = keyed_by(i.items, |it| {
            let r = json::text_at(it, "row");
            r.contains(':').then_some(r)
        });
        let act: Vec<(&Value, Item)> = i
            .items
            .iter()
            .filter(|it| *it.at("state") != super::vals::s("done"))
            .map(|it| (it, Item::from_json(it)))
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
        Shared {
            trackers: i.map.or("trackers", &Value::Null),
            plans: i.plans,
            byrow,
            act,
            pc,
            pe,
            pb,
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
        if b.is_empty() {
            return 0; // no plan name names no item (the jq `names_base` is never asked with one)
        }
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
                let p = json::text_at(it, "plan");
                !p.is_empty()
                    && !last_seg(&p).is_some_and(|b| self.pb.contains(b))
                    && self
                        .plans
                        .iter()
                        .all(|pl| !n.names_plan(&pl.at("file").text()))
            })
            .map(|(it, _)| it.at("plan").clone());
        Value::Arr(json::unique(v.collect()))
    }

}

/// epics_json's jq `plan_keyed`: an item that names a plan by its `plan:` or a `.md` in its task.
fn keyed(n: &Item) -> bool {
    last_seg(&n.plan).is_some() || task_of(n).contains(".md")
}

/// PLAN_ITEMS_JQ `plan_names`' task: none for a canary, which replays a landed phase's task and owns no phase.
fn task_of(n: &Item) -> &str {
    if n.replay() {
        ""
    } else {
        &n.task
    }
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
                .map(|r| json::text_at(r, "parent"))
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
        .filter(|r| {
            *r.at("kind") == super::vals::s("decide") && *r.at("state") != super::vals::s("done")
        })
        .count();
    let linked = lv.iter().filter(|(_, e)| e.is_some()).count();
    Value::obj(vec![
        ("ideas", num(p.at("ideas").f() + open_decide as f64)),
        ("briefs", num(p.at("briefs").len())),
        ("plans", num(eps.iter().map(|e| e.at("plans").len()).sum())),
        ("epics", num(eps.len() as f64)),
        ("rows", num(linked as f64)),
        (
            "landed",
            count(&|e| *e.at("step") == super::vals::s("landed")),
        ),
        (
            "verified",
            count(&|e| *e.at("step") == super::vals::s("verified")),
        ),
    ])
}

/// One project's epics and its flow and unlinked figures.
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
    let tagged = open
        .iter()
        .map(|e| (*e, "open"))
        .chain(closed.iter().map(|e| (*e, "closed")));
    let eps: Vec<Value> = tagged
        .map(|(e, state)| {
            let er = by_epic
                .get(e.at("id").text().as_str())
                .map_or(&[][..], Vec::as_slice);
            epic(s, p, &pname, e, state, er)
        })
        .collect();
    let loose = lv
        .iter()
        .filter(|(r, e)| e.is_none() && *r.at("state") != super::vals::s("done"))
        .map(|(r, _)| r.at("id").clone());
    let unlinked = Value::obj(vec![
        ("rows", Value::Arr(loose.collect())),
        ("plans", s.unlinked_plans(name)),
    ]);
    Value::obj(vec![
        ("project", name.clone()),
        ("profile", p.at("profile").clone()),
        ("repo", repo),
        ("flow", flow(p, &rows, &lv, &eps)),
        ("unlinked", unlinked),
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
                .filter(|x| *x.at("state") == super::vals::s("open"))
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

/// An open epic whose leaves all landed: none open, some done, and not a standing or parked epic.
fn leaves_landed(e: &Value) -> bool {
    *e.at("open") == num(0.0)
        && json::cmp(e.at("done"), &num(0.0)) == Ordering::Greater
        && *e.at("standing") != Value::Bool(true)
        && *e.at("parked") != Value::Bool(true)
}

/// The step an epic stands at, from verified down to a bare epic.
fn step(e: &Value, state: &str, er: &[&Value], ep: &[Value], brief: &Value) -> Value {
    super::vals::s(if state == "closed" && e.at("verified").truthy() {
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
            prs.extend(t.split(' ').map(super::vals::s));
        }
    }
    Value::Arr(json::unique(prs))
}

/// The file of the brief a project has for an epic; null with none.
fn brief_of(p: &Value, e: &Value) -> Value {
    p.at("briefs")
        .items()
        .iter()
        .find(|b| b.at("epic") == e.at("id"))
        .map_or(Value::Null, |b| b.or("file", &Value::Null).clone())
}

/// One epic's object: its step, plans, rows, items and PRs.
fn epic(
    s: &Shared,
    p: &Value,
    pname: &str,
    e: &Value,
    state: &str,
    er: &[&Value],
) -> Value {
    let ei = epic_items(s, pname, er);
    let prs = epic_prs(er, &ei);
    let ep = epic_plans(s, e);
    let brief = brief_of(p, e);
    let step = step(e, state, er, &ep, &brief);
    let (ow, dw) = (e.at("open_weight").f(), e.at("done_weight").f());
    let rows = er
        .iter()
        .map(|r| r.fields(&["id", "kind", "title", "size", "state", "prs"]));
    Value::obj(vec![
        ("id", e.at("id").clone()),
        ("title", e.at("title").clone()),
        ("system", e.or("system", &super::vals::s("")).clone()),
        ("version", e.at("version").clone()),
        ("state", super::vals::s(state)),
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

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn vs(s: &str) -> Vec<Value> {
        v(s).items().to_vec()
    }

    #[test]
    fn a_parked_or_standing_epic_is_not_landed_work_awaiting_proof() {
        assert!(leaves_landed(&v(r#"{"open":0,"done":2}"#)));
        assert!(!leaves_landed(&v(r#"{"open":0,"done":2,"parked":true}"#)));
        assert!(!leaves_landed(&v(r#"{"open":0,"done":2,"standing":true}"#)));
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
            Item {
                plan: "a.md".into(),
                task: "phase of /p/a.md and /p/b.md".into(),
                ..Item::default()
            },
            Item {
                task: "/q/b.md".into(),
                ..Item::default()
            },
        ];
        let pc = plan_counts(&n);
        assert_eq!(pc.get("a.md"), Some(&1));
        assert_eq!(pc.get("b.md"), Some(&2));
        assert_eq!(pc.len(), 2);
    }

    /// One project: an open epic with a row whose item carries its plan's one open phase, a
    /// verified closed epic, a loose row and an item on a plan no epic has.
    fn doc() -> Value {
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
        let i = Input {
            t: 1000,
            projects: &projects,
            plans: &plans,
            items: &items,
            map: &Value::Null,
        };
        epics(&i)
    }

    #[test]
    fn epics_joins_rows_items_and_plans() {
        let d = doc();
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
        assert_eq!(e1.at("eta"), &Value::Null, "an epic carries no date");
        assert_eq!(e2.at("step").to_json(), "\"verified\"");
        assert_eq!(p.at("flow").at("verified").to_json(), "1");
    }
}
