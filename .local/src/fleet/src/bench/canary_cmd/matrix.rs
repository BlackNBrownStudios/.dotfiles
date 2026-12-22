//! canary matrix [--harness h] [--days N] [--json]: the task matrix for one harness (default codex),
//! from BENCH_MATRIX. A kind-by-stack cell counts that harness's canary scores on tasks of the kind and
//! stack, and its own items done in the last N days (default 30; canaries come in by score, not item):
//! a pass is a passed score or an item closed ok; a fail is a failed score or an item closed failed,
//! except an end that says nothing about the model (UNRATED_ENDS, lib/end-reasons.conf; a score not
//! run, graded). Proven is a pass, failing is fails and no pass, excluded is BENCH_MATRIX's why (an
//! entry naming a `harness` holds that one alone) or what route() refuses the harness by its
//! harnesses.json entry (a stack none of whose projects its `projects` allowlist names, plan items when
//! headless with no resume, and a mode or a stack's PR-opening kinds whose capability its
//! `capabilities` list leaves out), no work is a cell no item on any harness touched in the window,
//! empty is the rest. A kind and scope are a row's type and area from `notes row parse`, the grammar's
//! one home (agent-queue add records them on an item); an untyped one is in no cell. Each mode is
//! `modes`' test on the item (interactive: the harness's own outcome rows no item claims, a pass when
//! it merged a PR; forgejo: a project whose checkout is Forgejo-canonical, forge::remote::canonical).

use super::{say, Env};
use crate::bench::items::sids;
use crate::bench::kpi;
use crate::bench::sources_read;
use crate::bench::vals::s;
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::process::{Command, Stdio};

const USAGE: &str = "usage: fleet-bench canary matrix [--harness h] [--days N] [--json]";
/// The item keys the matrix reads from the done items.
const KEYS: &str =
    "agent,area,end_reason,finished,from,mode,project,salvage,sessions,slug,stack,status,tags,type";

pub(super) fn verb(env: &Env, args: &[String]) -> i32 {
    let (mut h, mut days, mut as_json) = ("codex".to_string(), 30, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--harness" => match it.next() {
                Some(v) if !v.is_empty() => h = v.clone(),
                _ => {
                    say("canary matrix: --harness needs a value");
                    return 2;
                }
            },
            "--days" => match it.next().filter(|d| whole(d)).and_then(|d| d.parse().ok()) {
                Some(d) => days = d,
                None => {
                    say("canary matrix: --days takes a whole number");
                    return 2;
                }
            },
            "--json" => as_json = true,
            _ => {
                say(USAGE);
                return 2;
            }
        }
    }
    match build(env, &h, days) {
        Ok(m) if as_json => {
            println!("{}", m.to_pretty());
            0
        }
        Ok(m) => {
            print!("{}", kpi::matrix_text(&m));
            0
        }
        Err((why, rc)) => {
            say(&why);
            rc
        }
    }
}

/// `^[1-9][0-9]*$`
fn whole(d: &str) -> bool {
    d.bytes().all(|b| b.is_ascii_digit()) && !d.is_empty() && !d.starts_with('0')
}

fn read_json(f: &std::path::Path) -> Option<Value> {
    json::parse(&std::fs::read_to_string(f).ok()?)
}

/// `.k // null` as a string, none for null, false or a missing key.
fn opt(v: &Value, k: &str) -> Option<String> {
    let x = v.at(k);
    x.truthy()
        .then(|| x.as_str().map_or_else(|| x.text(), str::to_string))
}

/// jq's tagged($t): the item's space-separated tags name `t`.
fn tagged(v: &Value, t: &str) -> bool {
    v.at("tags")
        .as_str()
        .unwrap_or("")
        .split(' ')
        .any(|x| x == t)
}

/// harness_project_why's verdict on `p` for an entry with a `projects` key: whether it may run the
/// project; why not, when its list is not a list of names.
fn project_ok(entry: &Value, p: &str, file: &str) -> Result<bool, String> {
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

/// One piece of evidence for a cell or a mode: its verdict (pass, fail, none), when, and what.
struct Ev {
    kind: Option<String>,
    stack: Option<String>,
    modes: Vec<&'static str>,
    v: Option<&'static str>,
    at: String,
    r#ref: Value,
}

/// cell($rs): the passes, the fails and the newest evidence's ref.
fn cell(rs: &[&Ev]) -> (usize, usize, Value) {
    let n = |w| rs.iter().filter(|e| e.v == Some(w)).count();
    // sort_by(.at) | last: the last of the newest
    let newest = rs
        .iter()
        .filter(|e| e.v.is_some())
        .fold(None::<&&Ev>, |best, e| match best {
            Some(b) if e.at < b.at => Some(b),
            _ => Some(e),
        });
    (
        n("pass"),
        n("fail"),
        newest.map_or(Value::Null, |e| e.r#ref.clone()),
    )
}

fn status(pass: usize, fail: usize, ex: bool, work: usize) -> &'static str {
    match () {
        _ if ex => "excluded",
        _ if pass > 0 => "proven",
        _ if fail > 0 => "failing",
        _ if work == 0 => "no work",
        _ => "empty",
    }
}

/// The matrix the scorecard and `canary matrix` print; why not and its exit code (2 a bad input
/// the human named, 1 a source that could not be read).
pub(super) fn build(env: &Env, h: &str, days: i64) -> Result<Value, (String, i32)> {
    let mfile = env.matrix.display().to_string();
    let m = read_json(&env.matrix)
        .filter(|m| {
            matches!(m.at("kinds"), Value::Arr(_))
                && matches!(m.at("stacks"), Value::Obj(_))
                && matches!(m.at("modes"), Value::Arr(_))
        })
        .ok_or_else(|| bad(format!("{mfile} is not a matrix (kinds, stacks, modes)")))?;
    let kinds: Vec<String> = m.at("kinds").items().iter().map(Value::text).collect();
    let Value::Obj(stacks) = m.at("stacks") else {
        unreachable!()
    };
    let hn = harness(env, h, stacks)?;
    let since = crate::clock::utc_z(env.now - days * 86400)[..10].to_string();
    let tasks = parsed_tasks(env)?;
    let items =
        done_items(env, &since).ok_or_else(|| unread("the done items could not be read"))?;
    let os = recent_outcomes(env, &since)
        .map_err(|e| unread(&format!("the outcomes could not be read: {e}")))?;
    let cx = Cx {
        h,
        stacks,
        by_sid: os
            .iter()
            .filter_map(|o| Some((o.at("session_id").as_str()?.to_string(), o)))
            .collect(),
        forgejo: forgejo(env, &items),
        ends: unrated_ends()
            .map_err(|e| unread(&format!("the unrated ends could not be read: {e}")))?,
    };
    let all: Vec<&Value> = items
        .iter()
        .filter(|i| i.at("from").as_str() != Some("canary"))
        .collect();
    let mut ev = cx.evidence(&all, &os);
    ev.scores = scores(env, &cx, &tasks, &since)?;
    let exs = exclusions(&m, h, &hn, &kinds, &prkinds(env, &kinds));
    Ok(Value::obj(vec![
        ("harness", s(h)),
        ("since", s(&since)),
        ("kinds", m.at("kinds").clone()),
        (
            "stacks",
            Value::Arr(stacks.iter().map(|(k, _)| s(k)).collect()),
        ),
        ("cells", Value::Arr(cells(&kinds, stacks, &ev, &exs))),
        ("modes", Value::Arr(mode_rows(&m, &ev, &exs))),
        ("excluded", Value::Arr(shown(&exs, &kinds))),
    ]))
}

/// The exclusions no cell shows: those on no kind of the matrix.
fn shown(exs: &[Value], kinds: &[String]) -> Vec<Value> {
    exs.iter()
        .filter(|x| {
            x.at("kind")
                .as_str()
                .is_none_or(|k| !kinds.iter().any(|kd| kd == k))
        })
        .cloned()
        .collect()
}

fn bad(m: String) -> (String, i32) {
    (format!("canary matrix: {m}"), 2)
}

fn unread(m: &str) -> (String, i32) {
    (format!("canary matrix: {m}"), 1)
}

/// What the harness's map entry adds: the entry, each capability of the map's vocabulary it does
/// not list, and the stacks every project of which its projects allowlist leaves out.
struct Harness {
    entry: Value,
    lacks: Vec<(String, Value)>,
    xstacks: Vec<Value>,
}

fn harness(env: &Env, h: &str, stacks: &[(String, Value)]) -> Result<Harness, (String, i32)> {
    let hfile = env.harnesses.display().to_string();
    let mut hn = Harness {
        entry: Value::Obj(Vec::new()),
        lacks: Vec::new(),
        xstacks: Vec::new(),
    };
    if !env.harnesses.exists() {
        return Ok(hn);
    }
    let no = || {
        bad(format!(
            "{hfile} is unreadable, or its {h} entry is no object"
        ))
    };
    let map = read_json(&env.harnesses).ok_or_else(no)?;
    let entry = map.at("harnesses").at(h);
    match entry {
        Value::Null => return Ok(hn),
        Value::Obj(kv) => {
            let has: Vec<&str> = entry
                .at("capabilities")
                .items()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if let Value::Obj(voc) = map.at("capabilities") {
                hn.lacks = voc
                    .iter()
                    .filter(|(k, _)| !has.contains(&k.as_str()))
                    .cloned()
                    .collect();
            }
            if kv.iter().any(|(k, _)| k == "projects") {
                hn.xstacks = refused_stacks(entry, h, stacks, &hfile)?;
            }
            hn.entry = entry.clone();
        }
        _ => return Err(no()),
    }
    Ok(hn)
}

/// The stacks with projects none of which the entry's projects allowlist names (route() fails closed).
fn refused_stacks(
    entry: &Value,
    h: &str,
    stacks: &[(String, Value)],
    hfile: &str,
) -> Result<Vec<Value>, (String, i32)> {
    let mut out = Vec::new();
    for (st, v) in stacks {
        let ps = v.at("projects").items();
        if ps.is_empty() {
            continue;
        }
        let mut refused = true;
        for p in ps.iter().map(Value::text) {
            if project_ok(entry, &p, hfile).map_err(|w| bad(format!("{h}: {w}")))? {
                refused = false;
                break;
            }
        }
        if refused {
            let why =
                format!("{h}: none of its projects is in its projects allowlist (harnesses.json)");
            out.push(Value::obj(vec![("stack", s(st)), ("why", s(&why))]));
        }
    }
    Ok(out)
}

/// The kinds that open a PR, which a stack-bound capability refuses a harness without it (route()).
fn prkinds(env: &Env, kinds: &[String]) -> Vec<String> {
    match read_json(&env.kinds) {
        Some(Value::Obj(kv)) => kv
            .iter()
            .filter(|(_, v)| matches!(v.at("exit").as_str().unwrap_or(""), "" | "pr"))
            .map(|(k, _)| k.clone())
            .collect(),
        _ => kinds.to_vec(),
    }
}

/// What every item's kind, stack, verdict and modes are read against.
struct Cx<'a> {
    h: &'a str,
    stacks: &'a [(String, Value)],
    by_sid: HashMap<String, &'a Value>,
    forgejo: BTreeSet<String>,
    ends: Vec<String>,
}

/// The evidence: canary scores, the harness's items, every item's (kind, stack), and the harness's
/// outcome rows no item claims.
struct Evidence {
    scores: Vec<Ev>,
    live: Vec<Ev>,
    demand: Vec<(Option<String>, Option<String>)>,
    hand: Vec<Ev>,
}

impl Cx<'_> {
    fn stack_of(&self, v: &Value) -> Option<String> {
        if let Some(own) = opt(v, "stack") {
            return Some(own);
        }
        let p = v.at("project");
        let has = |list: &Value, x: &Value| list.items().iter().any(|i| i == x);
        let by_scope = opt(v, "area").and_then(|sc| {
            self.stacks
                .iter()
                .find(|(_, st)| has(st.at("scopes"), &s(&sc)))
        });
        by_scope
            .or_else(|| self.stacks.iter().find(|(_, st)| has(st.at("projects"), p)))
            .map(|(k, _)| k.clone())
    }

    fn verdict(&self, v: &Value) -> Option<&'static str> {
        let unrated = self
            .ends
            .iter()
            .any(|u| Some(u.as_str()) == v.at("end_reason").as_str());
        match v.at("status").as_str() {
            Some("ok") => Some("pass"),
            Some("failed") if !unrated => Some("fail"),
            _ => None,
        }
    }

    fn modes_of(&self, v: &Value) -> Vec<&'static str> {
        let mode = v.at("mode").as_str();
        let (night, red) = (tagged(v, "night"), tagged(v, "red"));
        let fans = sids(v).iter().any(|sid| {
            self.by_sid.get(*sid).is_some_and(|o| {
                o.at("harness").as_str() == Some(self.h)
                    && matches!(o.at("uses").at("subagents"), Value::Obj(x) if !x.is_empty())
            })
        });
        let on = [
            ("oneshot", mode == Some("oneshot") && !night && !red),
            ("night", night),
            ("red", red),
            ("plan", mode == Some("plan")),
            (
                "ask-resume",
                format!(" {}", v.at("tags").as_str().unwrap_or("")).contains(" ask:"),
            ),
            (
                "salvage-resume",
                v.at("salvage").as_str().is_some_and(|x| !x.is_empty()),
            ),
            ("fan-out", fans),
            (
                "forgejo",
                v.at("project")
                    .as_str()
                    .is_some_and(|p| self.forgejo.contains(p)),
            ),
        ];
        on.iter().filter(|(_, b)| *b).map(|(m, _)| *m).collect()
    }

    /// The items' and outcome rows' evidence; the scores come from `scores`.
    fn evidence(&self, all: &[&Value], os: &[Value]) -> Evidence {
        let live = all
            .iter()
            .filter(|i| i.at("agent").as_str().unwrap_or("claude") == self.h)
            .map(|i| Ev {
                kind: kind_of(i),
                stack: self.stack_of(i),
                modes: self.modes_of(i),
                v: self.verdict(i),
                at: i.at("finished").as_str().unwrap_or("").to_string(),
                r#ref: i.at("slug").clone(),
            })
            .collect();
        let claimed: BTreeSet<&str> = all.iter().flat_map(|i| sids(i)).collect();
        let hand = os
            .iter()
            .filter(|o| o.at("harness").as_str() == Some(self.h))
            .filter(|o| !claimed.contains(o.at("session_id").as_str().unwrap_or("")))
            .map(|o| Ev {
                kind: None,
                stack: None,
                modes: Vec::new(),
                v: o.at("prs_merged")
                    .as_f64()
                    .is_some_and(|n| n > 0.0)
                    .then_some("pass"),
                at: o.at("updated").as_str().unwrap_or("").to_string(),
                r#ref: o.at("session_id").clone(),
            })
            .collect();
        Evidence {
            scores: Vec::new(),
            live,
            demand: all.iter().map(|i| (kind_of(i), self.stack_of(i))).collect(),
            hand,
        }
    }
}

fn kind_of(v: &Value) -> Option<String> {
    if tagged(v, "research") {
        Some("research".to_string())
    } else {
        opt(v, "type")
    }
}

/// The harness's graded canary scores since `since` on tasks the matrix knows.
fn scores(env: &Env, cx: &Cx, tasks: &[Value], since: &str) -> Result<Vec<Ev>, (String, i32)> {
    let since_epoch = crate::clock::from_utc_iso(&format!("{since}T00:00:00Z")).unwrap_or(0);
    let tk: HashMap<String, (Option<String>, Option<String>)> = tasks
        .iter()
        .map(|t| (t.at("id").text(), (kind_of(t), cx.stack_of(t))))
        .collect();
    let k = env
        .scores()
        .map_err(|e| unread(&format!("the canary scores could not be read: {e}")))?;
    let mut out = Vec::new();
    for g in kpi::graded(k) {
        let r = &g.row;
        let harness = r.at("harness").as_str().unwrap_or("claude");
        let epoch = r.at("epoch").as_f64().unwrap_or(0.0);
        if harness != cx.h || epoch < since_epoch as f64 {
            continue;
        }
        let Some((kind, stack)) = tk.get(&r.at("id").text()) else {
            continue;
        };
        let v = match g.pass {
            Value::Null => None,
            ref p if p.truthy() => Some("pass"),
            _ => Some("fail"),
        };
        out.push(Ev {
            kind: kind.clone(),
            stack: stack.clone(),
            modes: Vec::new(),
            v,
            at: crate::clock::utc_z(epoch as i64),
            r#ref: r.at("run").clone(),
        });
    }
    Ok(out)
}

/// The exclusions: the matrix's own (for every harness or this one), the allowlist's stacks, the
/// capabilities it lacks (a mode, or each PR-opening kind on a stack), and plan items when it runs
/// headless with no resume.
fn exclusions(
    m: &Value,
    h: &str,
    hn: &Harness,
    kinds: &[String],
    prkinds: &[String],
) -> Vec<Value> {
    let mut exs: Vec<Value> = m
        .at("excluded")
        .items()
        .iter()
        .filter(|x| matches!(x.at("harness"), Value::Null) || x.at("harness").as_str() == Some(h))
        .cloned()
        .collect();
    exs.extend(hn.xstacks.iter().cloned());
    let mut by_stack = Vec::new();
    for (cap, c) in &hn.lacks {
        let why = format!(
            "{h} lacks the {cap} capability (harnesses.json): {}",
            c.at("why")
                .as_str()
                .map_or_else(|| text_or_empty(c.at("why")), str::to_string)
        );
        if !matches!(c.at("mode"), Value::Null) {
            exs.push(Value::obj(vec![
                ("mode", c.at("mode").clone()),
                ("why", s(&why)),
            ]));
        }
        if !matches!(c.at("stack"), Value::Null) {
            for kd in kinds.iter().filter(|kd| prkinds.contains(kd)) {
                by_stack.push(Value::obj(vec![
                    ("kind", s(kd)),
                    ("stack", c.at("stack").clone()),
                    ("why", s(&why)),
                ]));
            }
        }
    }
    exs.extend(by_stack);
    let e = &hn.entry;
    if e.at("headless") == &Value::Bool(true) && e.at("resume") != &Value::Bool(true) {
        let why = format!(
            "{h} runs headless and cannot resume, so it takes no plan item (harnesses.json)"
        );
        exs.push(Value::obj(vec![("mode", s("plan")), ("why", s(&why))]));
    }
    exs
}

/// The first exclusion that covers a cell or mode: an exact match, then one naming the kind alone,
/// then one naming the stack alone.
fn excluded<'a>(
    exs: &'a [Value],
    kind: Option<&str>,
    stack: Option<&str>,
    mode: Option<&str>,
) -> Option<&'a Value> {
    let key = |x: &Value, k: &str| x.at(k).as_str().map(str::to_string);
    let is = |x: &Value, k: &str, w: Option<&str>| {
        key(x, k).as_deref() == w && (w.is_some() || matches!(x.at(k), Value::Null))
    };
    let alone = |x: &Value, k: &str, w: Option<&str>, other: &str, ow: Option<&str>| {
        ow.is_some()
            && is(x, other, None)
            && is(x, "mode", None)
            && w.is_some()
            && key(x, k).as_deref() == w
    };
    exs.iter()
        .find(|x| is(x, "kind", kind) && is(x, "stack", stack) && is(x, "mode", mode))
        .or_else(|| exs.iter().find(|x| alone(x, "kind", kind, "stack", stack)))
        .or_else(|| exs.iter().find(|x| alone(x, "stack", stack, "kind", kind)))
}

fn row(
    head: Vec<(&str, Value)>,
    (pass, fail, ev): (usize, usize, Value),
    ex: Option<&Value>,
    work: usize,
) -> Value {
    let mut kv = head;
    kv.extend([
        ("pass", Value::Num(pass as f64)),
        ("fail", Value::Num(fail as f64)),
        ("evidence", ev),
        ("status", s(status(pass, fail, ex.is_some(), work))),
        ("why", ex.map_or(Value::Null, |x| x.at("why").clone())),
    ]);
    Value::obj(kv)
}

fn cells(kinds: &[String], stacks: &[(String, Value)], ev: &Evidence, exs: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for kd in kinds {
        for (st, _) in stacks {
            let is = |e: &&Ev| e.kind.as_deref() == Some(kd) && e.stack.as_deref() == Some(st);
            let rs: Vec<&Ev> = ev.scores.iter().chain(&ev.live).filter(is).collect();
            let work = ev
                .demand
                .iter()
                .filter(|(k, s)| k.as_deref() == Some(kd) && s.as_deref() == Some(st))
                .count();
            let ex = excluded(exs, Some(kd), Some(st), None);
            out.push(row(
                vec![("kind", s(kd)), ("stack", s(st))],
                cell(&rs),
                ex,
                work,
            ));
        }
    }
    out
}

fn mode_rows(m: &Value, ev: &Evidence, exs: &[Value]) -> Vec<Value> {
    m.at("modes")
        .items()
        .iter()
        .map(Value::text)
        .map(|md| {
            let rs: Vec<&Ev> = match md.as_str() {
                "interactive" => ev.hand.iter().collect(),
                _ => ev
                    .live
                    .iter()
                    .filter(|e| e.modes.contains(&md.as_str()))
                    .collect(),
            };
            let ex = excluded(exs, None, None, Some(&md));
            row(vec![("mode", s(&md))], cell(&rs), ex, 1)
        })
        .collect()
}

/// jq's string interpolation of a non-string `.why // ""`.
fn text_or_empty(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        x => x.to_json(),
    }
}

/// UNRATED_ENDS from lib/end-reasons.conf beside the tools, the one copy every reader reads; an
/// unreadable one fails the matrix, since every unrated fail would read as the model's.
fn unrated_ends() -> Result<Vec<String>, String> {
    let f = crate::front::local()?.join("lib/end-reasons.conf");
    let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    let home = std::env::var("HOME").unwrap_or_default();
    let kv = agent_core::conf::kv(&text, &["UNRATED_ENDS"], &home);
    Ok(kv
        .get("UNRATED_ENDS")
        .map(|v| v.split_whitespace().map(String::from).collect())
        .unwrap_or_default())
}

/// Every task with its kind and scope: its row's type and area from one `notes row parse` of each
/// task's first line.
fn parsed_tasks(env: &Env) -> Result<Vec<Value>, (String, i32)> {
    let mut tasks = env.tasks(&[]).map_err(|e| (e, 2))?;
    if tasks.is_empty() {
        return Ok(tasks);
    }
    let short = || {
        (
            "canary matrix: notes row parse failed or answered short (an old notes? notes-bootstrap --build-only)".to_string(),
            1,
        )
    };
    let input: String = tasks
        .iter()
        .map(|t| {
            format!(
                "{}\n",
                t.at("task")
                    .as_str()
                    .unwrap_or("")
                    .split('\n')
                    .next()
                    .unwrap_or("")
            )
        })
        .collect();
    let out = (|| {
        let mut child = crate::spawn(
            Command::new("notes")
                .args(["row", "parse"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        )
        .ok()?;
        child.stdin.take()?.write_all(input.as_bytes()).ok()?;
        let o = child.wait_with_output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    })()
    .ok_or_else(short)?;
    let lines: Vec<&str> = out.split('\n').filter(|l| !l.is_empty()).collect();
    if lines.len() != tasks.len() {
        return Err(short());
    }
    for (t, l) in tasks.iter_mut().zip(lines) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.get(3) == Some(&"1") {
            let area = match f.get(1).copied().unwrap_or("") {
                "-" => Value::Null,
                a => s(a),
            };
            t.put("type", s(f[0]));
            t.put("area", area);
        }
    }
    Ok(tasks)
}

/// The done items since `since`, an array answer flattened; none when the command failed or
/// answered other than JSON.
fn done_items(env: &Env, since: &str) -> Option<Vec<Value>> {
    let mut words = env.done_items.clone();
    words.extend(["--keys", KEYS, "--since", since].map(String::from));
    let (rc, out) = sources_read::run(&words);
    if rc != 0 {
        return None;
    }
    let vals = json::slurp(&out, "done items").ok()?;
    Some(
        vals.into_iter()
            .flat_map(|v| match v {
                Value::Arr(a) => a,
                v => vec![v],
            })
            .collect(),
    )
}

/// The projects `items` name whose checkout (by the project map) is Forgejo-canonical.
fn forgejo(env: &Env, items: &[Value]) -> BTreeSet<String> {
    let ps: BTreeSet<&str> = items
        .iter()
        .filter_map(|i| i.at("project").as_str())
        .collect();
    let Some(Value::Obj(paths)) = read_json(&env.project_map).map(|m| m.at("paths").clone()) else {
        return BTreeSet::new();
    };
    let state = agent_core::forge::remote::state_dir();
    paths
        .iter()
        .filter_map(|(dir, p)| Some((dir, p.as_str()?)))
        .filter(|(dir, p)| ps.contains(p) && agent_core::forge::remote::canonical(dir, &state))
        .map(|(_, p)| p.to_string())
        .collect()
}

/// The newest outcome row of each session updated since `since`, in session order.
fn recent_outcomes(env: &Env, since: &str) -> Result<Vec<Value>, String> {
    let files = crate::outcomes::files(&env.outcomes_dir)?;
    let newest: BTreeMap<String, String> = crate::outcomes::newest(&files, None)?;
    Ok(newest
        .values()
        .filter_map(|t| json::parse(t))
        .filter(|o| o.at("updated").as_str().unwrap_or("") >= since)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_take_a_whole_number() {
        assert!(whole("30") && whole("1"));
        assert!(!whole("0") && !whole("07") && !whole("x") && !whole("") && !whole("-1"));
    }

    #[test]
    fn a_cells_newest_evidence_is_the_last_of_the_latest() {
        let ev = |v, at: &str, r: &str| Ev {
            kind: None,
            stack: None,
            modes: Vec::new(),
            v,
            at: at.into(),
            r#ref: s(r),
        };
        let rs = [
            ev(Some("pass"), "2026-10-26", "a"),
            ev(Some("fail"), "2026-10-27", "b"),
            ev(Some("pass"), "2026-10-27", "c"),
            ev(None, "2026-10-28", "d"),
        ];
        let refs: Vec<&Ev> = rs.iter().collect();
        let (pass, fail, newest) = cell(&refs);
        assert_eq!((pass, fail, newest), (2, 1, s("c")));
        assert_eq!(status(0, 0, false, 0), "no work");
        assert_eq!(status(0, 0, true, 3), "excluded");
    }
}
