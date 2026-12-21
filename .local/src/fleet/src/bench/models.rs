//! fleet-bench models (lib/kpi.sh models_json): the queue items finished in the window and the
//! model-lane runs, joined to the sessions' outcomes, as one row per model, run type and (by
//! --by) class, role or lane; and the tables the scorecard cuts from those rows (models_section,
//! trainee_section, parity_kpi). Each prints what the jq it replaced printed, byte for byte.
//!
//! The run-type profiles (run-types.json) provide the harness keys and lists used here.
//! A mode's `item_match` is a jq filter, so bash (models_items) tags each item with `canary` first.
//! `lane_runs` (crate::lane_runs) is the fold lib/lane-runs.jq holds, shared with fleet-dispatch's rollup.

use super::board;
use super::items::sids;
use super::kpi::{put, round_to, Obj};
use crate::clock::epoch;
use crate::dispatch::trainee::kind_ok;
use crate::json::{self, count, Value};
use crate::lane_runs::lane_runs;
use agent_core::transcript::model_alias as alias;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

fn text(s: &str) -> Value {
    Value::Str(s.into())
}

fn opt(s: &Option<String>) -> Value {
    s.as_deref().map_or(Value::Null, text)
}

fn cut(x: f64, places: i32) -> Value {
    round_to(x, places)
}

/// models_json's own `ratio`: 2 places, null over none.
fn ratio(a: f64, b: f64) -> Value {
    if b > 0.0 {
        cut(a / b, 2)
    } else {
        Value::Null
    }
}

/// The Wilson 95% interval of `k` in `n`, {lo, hi} to 2 places.
pub(super) fn wilson(k: f64, n: f64) -> Value {
    if n == 0.0 || k > n {
        return Value::Null;
    }
    let z2 = 3.8416;
    let p = k / n;
    let d = 1.0 + z2 / n;
    let c = (p + z2 / (2.0 * n)) / d;
    let h = 1.96 * ((p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt()) / d;
    let lo = round_to(f64::max(c - h, 0.0), 2);
    let hi = round_to(f64::min(c + h, 1.0), 2);
    Value::Obj(vec![("lo".into(), lo), ("hi".into(), hi)])
}

/// The harness profiles: the default type, each harness's type and
/// each harness type's harness list.
pub struct RunTypes {
    default: String,
    of: HashMap<String, String>,
    harnesses: Vec<(String, Value)>,
}

impl RunTypes {
    pub fn load(f: &Path) -> Result<RunTypes, String> {
        let j = board::first(f)?;
        let Value::Obj(types) = j.at("run_types") else {
            return Err(format!("{}: no run_types", f.display()));
        };
        let default = types
            .iter()
            .find(|(_, t)| t.at("default").truthy())
            .map(|(k, _)| k.clone())
            .ok_or_else(|| format!("{}: no default run type", f.display()))?;
        let mut of = HashMap::new();
        let mut harnesses = Vec::new();
        for (k, t) in types {
            if t.at("kind").as_str() != Some("harness") {
                continue;
            }
            for h in t.at("harnesses").items() {
                if let Some(h) = h.as_str() {
                    of.insert(h.to_string(), k.clone());
                }
            }
            harnesses.push((k.clone(), t.at("harnesses").clone()));
        }
        Ok(RunTypes {
            default,
            of,
            harnesses,
        })
    }

    /// `run_type_of($h)`: the default for none, `unprofiled` for a harness no profile takes.
    fn of(&self, h: &Value) -> &str {
        match h {
            Value::Null | Value::Bool(false) => &self.default,
            Value::Str(s) if s.is_empty() => &self.default,
            Value::Str(s) => self.of.get(s.as_str()).map_or("unprofiled", String::as_str),
            _ => "unprofiled",
        }
    }

    /// `run_type`: a record's own key, from `.harness` or else `.agent`.
    fn row(&self, v: &Value) -> &str {
        self.of(v.or("harness", v.at("agent")))
    }

    /// `run_type_harnesses[$h] // []`.
    fn harnesses(&self, h: &str) -> Value {
        match self.harnesses.iter().rev().find(|(k, _)| k == h) {
            Some((_, v)) if v.truthy() => v.clone(),
            _ => Value::Arr(vec![]),
        }
    }
}

/// The lowercase owner/repo#N a row names (a Forgejo repo also carries its host).
fn itemkey(v: &Value) -> String {
    let repo = v.at("repo").as_str().unwrap_or("");
    let parts: Vec<&str> = if repo.is_empty() {
        vec![]
    } else {
        repo.split('/').collect()
    };
    let tail = &parts[parts.len().saturating_sub(2)..];
    format!(
        "{}#{}",
        tail.join("/").to_ascii_lowercase(),
        v.at("number").text()
    )
}

/// A lowercase owner/repo#N key under the slug its repo moved to, so a
/// PR recorded under two slugs of a moved repo is one key (ar-9451).
fn canon(k: &str, mv: &Value) -> String {
    let (repo, n) = k.split_at(k.find('#').unwrap_or(k.len()));
    let to = mv.at(repo).as_str().unwrap_or(repo);
    format!("{}{n}", to.to_ascii_lowercase())
}

/// Every PR an item names (`pr` and `prs`, owner/repo#N or a pull URL), as
/// lowercase owner/repo#N; a bare number names no repo, so it credits nothing.
fn prkeys(v: &Value) -> Vec<String> {
    let all = [v.at("pr"), v.at("prs")]
        .iter()
        .filter_map(|x| x.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    scan(&all)
}

/// `scan("([a-z0-9_.-]+/[a-z0-9_.-]+)(?:#|/pulls?/)([0-9]+)")` as `owner/repo#N`, leftmost and
/// non-overlapping. A name cannot hold a `/` or `#`, so each name is its whole run.
fn scan(t: &str) -> Vec<String> {
    let b = t.as_bytes();
    let class =
        |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'.' | b'-');
    let run = |mut i: usize, f: &dyn Fn(u8) -> bool| {
        while i < b.len() && f(b[i]) {
            i += 1;
        }
        i
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let a_end = run(i, &class);
        let hit = (|| {
            if a_end == i || b.get(a_end) != Some(&b'/') {
                return None;
            }
            let b_end = run(a_end + 1, &class);
            if b_end == a_end + 1 {
                return None;
            }
            let rest = &b[b_end..];
            let sep = if rest.starts_with(b"#") {
                1
            } else if rest.starts_with(b"/pull/") {
                6
            } else if rest.starts_with(b"/pulls/") {
                7
            } else {
                return None;
            };
            let d_end = run(b_end + sep, &|c| c.is_ascii_digit());
            (d_end > b_end + sep).then_some((b_end, d_end, sep))
        })();
        match hit {
            Some((b_end, d_end, sep)) => {
                out.push(format!("{}#{}", &t[i..b_end], &t[b_end + sep..d_end]));
                i = d_end;
            }
            None => i += 1,
        }
    }
    out
}

fn is_landed(v: &Value) -> bool {
    v.at("outcome").as_str() == Some("landed")
}

fn canary(v: &Value) -> bool {
    v.at("canary").truthy()
}

/// `metered`: the item carries a gateway cost.
fn metered(v: &Value) -> bool {
    let g = v.at("gateway_cost_usd");
    g.truthy() && g.as_str() != Some("")
}

fn gateway_cost(v: &Value) -> Result<f64, String> {
    let g = v.at("gateway_cost_usd");
    g.as_f64()
        .or_else(|| g.as_str().and_then(|s| s.parse().ok()))
        .ok_or_else(|| format!("gateway_cost_usd {} is no number", g.to_json()))
}

/// `finished_since($t)`: no finished stamp is in every window.
fn finished_since(v: &Value, t: i64) -> bool {
    match v.at("finished") {
        Value::Null => true,
        Value::Str(s) => epoch(s).is_some_and(|e| e >= t),
        _ => false,
    }
}

type Pair = (
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// A queue item and the cell it counts in.
struct It<'a> {
    v: &'a Value,
    sids: Vec<&'a str>,
    key: Pair,
}

/// A model-lane run, as `$rs` carries it.
struct Run<'a> {
    v: &'a Value,
    h: String,
    ran: Option<String>,
    lane: String,
    r: String,
}

struct Ctx<'a> {
    rt: &'a RunTypes,
    o: HashMap<&'a str, &'a Value>,
    rix: HashMap<String, &'a Value>,
    cix: HashMap<String, &'a Value>,
    moved: &'a Value,
    sp: HashMap<&'a str, &'a Value>,
    cl: bool,
    ln: bool,
    rl: bool,
}

fn entries(v: &Value) -> HashMap<&str, &Value> {
    match v {
        Value::Obj(kv) => kv.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        _ => HashMap::new(),
    }
}

impl<'a> Ctx<'a> {
    /// `$o[.]`
    fn orow(&self, sid: &str) -> &'a Value {
        self.o.get(sid).copied().unwrap_or(&Value::Null)
    }

    /// `$rix[.lane_run // ""]`: the run of the item's `lane_run=`.
    fn lane_run(&self, v: &Value) -> &'a Value {
        let k = v.or("lane_run", &text("")).text();
        self.rix.get(&k).copied().unwrap_or(&Value::Null)
    }

    /// `own($h)`: the item sessions pair `h` ran itself; a session of the default run type on an
    /// item of another type is the reviewer or lander it handed off to.
    fn own<'s>(&self, h: &str, ids: &[&'s str]) -> Vec<&'s str> {
        ids.iter()
            .copied()
            .filter(|sid| {
                let sh = self.orow(sid).at("harness");
                let handed_off = sh.truthy()
                    && sh.as_str() != Some("")
                    && self.rt.of(sh) == self.rt.default
                    && h != self.rt.default;
                !handed_off
            })
            .collect()
    }

    /// The model the item's sessions spent most on, else the one they list most.
    fn spent_most(&self, ids: &[&str]) -> Option<String> {
        let rows: Vec<&Value> = ids
            .iter()
            .map(|s| self.orow(s))
            .filter(|r| r.truthy())
            .collect();
        let mut usd: BTreeMap<&str, f64> = BTreeMap::new();
        for r in &rows {
            if let Value::Obj(kv) = r.at("cost_by_model") {
                for (k, x) in kv {
                    let spent = json::cmp(x, &Value::Num(0.0)).is_gt();
                    if spent && !k.starts_with('<') {
                        *usd.entry(k).or_insert(0.0) += x.as_f64().unwrap_or(0.0);
                    }
                }
            }
        }
        let mut best: Option<(&str, f64)> = None;
        for (k, u) in &usd {
            if best.is_none_or(|(_, b)| *u >= b) {
                best = Some((k, *u));
            }
        }
        if let Some((k, _)) = best {
            return Some(k.to_string());
        }
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &rows {
            for m in r.at("models").items() {
                if let Some(m) = m.as_str().filter(|m| !m.starts_with('<')) {
                    *seen.entry(m).or_insert(0) += 1;
                }
            }
        }
        let mut best: Option<(&str, usize)> = None;
        for (k, n) in &seen {
            if best.is_none_or(|(_, b)| *n >= b) {
                best = Some((k, *n));
            }
        }
        best.map(|(k, _)| k.to_string())
    }

    /// `cls`: the class a session outcome row carries, else the one model-lane logged for the run.
    fn cls(&self, v: &Value, ids: &[&str]) -> String {
        match ids
            .iter()
            .map(|s| self.orow(s).at("class"))
            .find(|c| c.truthy())
        {
            Some(c) => format!(
                "{}/{}",
                c.or("kind", &text("untyped")).text(),
                c.or("size", &text("-")).text()
            ),
            None => {
                let c = self.lane_run(v).at("class");
                if c.truthy() {
                    c.text()
                } else {
                    "unclassed".into()
                }
            }
        }
    }

    /// `item_role`: the system on the item's outcome rows, else the role its lane run logged.
    fn role(&self, v: &Value, ids: &[&str]) -> String {
        let sys = ids
            .iter()
            .filter_map(|s| self.orow(s).at("system").as_str())
            .find(|s| !s.is_empty());
        let logged = self
            .lane_run(v)
            .at("role")
            .as_str()
            .filter(|s| !s.is_empty());
        sys.or(logged).unwrap_or("_unscoped").to_string()
    }

    fn annotate(&self, v: &'a Value) -> It<'a> {
        let ids = sids(v);
        let m = v
            .at("model")
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| self.spent_most(&ids))
            .map_or_else(|| "unrecorded".to_string(), |m| alias(&m));
        let key = (
            Some(m),
            self.rt.row(v).to_string(),
            self.cl.then(|| self.cls(v, &ids)),
            self.rl.then(|| self.role(v, &ids)),
            self.ln.then(|| {
                let l = self.lane_run(v).at("lane");
                if l.truthy() {
                    l.text()
                } else {
                    "unrouted".into()
                }
            }),
        );
        It { v, sids: ids, key }
    }

    /// `cost_of($its; $h)`: the metered dollars, plus the list price of the sessions of the
    /// unmetered items the pair ran itself (each session once).
    fn cost_of(&self, its: &[&It], h: &str) -> Result<f64, String> {
        let mut gateway = 0.0;
        for x in its.iter().filter(|x| metered(x.v)) {
            gateway += gateway_cost(x.v)?;
        }
        let mut ids: Vec<&str> = its
            .iter()
            .filter(|x| !metered(x.v))
            .flat_map(|x| self.own(h, &x.sids))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let list: f64 = ids
            .iter()
            .map(|s| self.orow(s).at("cost_usd").as_f64().unwrap_or(0.0))
            .fold(0.0, |a, b| a + b);
        Ok(gateway + list)
    }

    /// `escape($o)`: whether a session outcome row read one of the item's PRs merged, once its
    /// revert window had passed, and whether that PR was reverted or rewritten by a fix naming it.
    fn escape(&self, it: &It) -> (bool, bool, bool) {
        let pk = prkeys(it.v);
        let (mut seen, mut reverted, mut fixed) = (false, false, false);
        for sid in &it.sids {
            for pr in self.orow(sid).at("prs").items() {
                if pr.at("state").as_str() == Some("MERGED")
                    && pr.at("final").truthy()
                    && pk.contains(&itemkey(pr))
                {
                    seen = true;
                    reverted |= pr.at("reverted").truthy();
                    fixed |= pr.at("fixed").truthy();
                }
            }
        }
        (seen, reverted, fixed)
    }
}

/// What models_json reads.
pub struct Inputs<'a> {
    pub rt: &'a RunTypes,
    /// models_items' cut of the queue items, each tagged with `canary`.
    pub items: &'a [Value],
    /// outcomes_latest's `{session_id: row}`.
    pub outcomes: &'a Value,
    /// model-lane's run log and its voids, as written.
    pub lane_log: &'a str,
    pub voids: &'a str,
    pub ci: &'a [Value],
    /// ci_moved's map: lowercase old slug -> the slug its repo moved to (null: none moved).
    pub moved: &'a Value,
    /// source_attr's `.sessions`: `{session_id: {points}}`.
    pub sessions: &'a Value,
    pub by: &'a str,
    pub now: i64,
    pub days: &'a Value,
    pub escape_days: &'a Value,
    pub qday: i64,
    pub eday: i64,
}

/// One id a run row may be keyed by (`INDEX(.id)` keys on its tostring).
fn id_key(v: &Value) -> String {
    v.at("id").text()
}

fn voided(voids: &str) -> HashSet<String> {
    voids
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)) && v.at("id").truthy())
        .map(|v| id_key(&v))
        .collect()
}

fn ci_index<'a>(ci: &'a [Value], mv: &Value) -> HashMap<String, &'a Value> {
    ci.iter()
        .filter(|c| matches!(c, Value::Obj(_)) && c.at("repo").truthy() && c.at("number").truthy())
        .map(|c| (canon(&itemkey(c), mv), c))
        .collect()
}

/// The model-lane runs in the window and not voided, each with its harness, alias, lane and role.
fn run_rows<'a>(
    i: &Inputs,
    runs: &'a [Value],
    vix: &HashSet<String>,
    irole: &HashMap<String, &str>,
    since: i64,
) -> Vec<Run<'a>> {
    let unrouted = text("unrouted");
    runs.iter()
        .filter(|r| {
            !vix.contains(&id_key(r))
                && r.at("ts")
                    .as_str()
                    .and_then(epoch)
                    .is_some_and(|e| e >= since)
        })
        .map(|r| {
            let item = r.or("item", &text("")).text();
            let role = irole
                .get(&item)
                .map(|s| s.to_string())
                .or_else(|| r.at("role").truthy().then(|| r.at("role").text()))
                .unwrap_or_else(|| "_unscoped".into());
            Run {
                v: r,
                h: i.rt.row(r).to_string(),
                ran: r.at("ran").truthy().then(|| alias(&r.at("ran").text())),
                lane: r.or("lane", &unrouted).text(),
                r: role,
            }
        })
        .collect()
}

/// `$firsts`: the first rated run of each item on any pair (eval lane left out), so an item a
/// trainee had rejected is a miss for the trainee pair and no first success for the run that landed it.
fn first_rated<'b, 'a>(rs: &'b [Run<'a>]) -> Vec<&'b Run<'a>> {
    let mut by_item: HashMap<String, usize> = HashMap::new();
    let mut firsts: Vec<&Run> = Vec::new();
    for x in rs
        .iter()
        .filter(|x| x.v.at("outcome").truthy() && x.lane != "eval")
    {
        let k = x.v.or("item", x.v.at("id"));
        let k = match k.as_f64() {
            Some(n) => format!("n{}", json::num(n)),
            None => k.to_json(),
        };
        match by_item.get(&k) {
            Some(&at) => {
                if json::cmp(x.v.at("ts"), firsts[at].v.at("ts")).is_lt() {
                    firsts[at] = x;
                }
            }
            None => {
                by_item.insert(k, firsts.len());
                firsts.push(x);
            }
        }
    }
    firsts
}

/// Every pair that has an item, and with no class split every pair that has a run.
fn pair_set(ctx: &Ctx, items: &[&It], rs: &[Run]) -> BTreeSet<Pair> {
    let mut pairs: BTreeSet<Pair> = items.iter().map(|x| x.key.clone()).collect();
    if !ctx.cl {
        pairs.extend(rs.iter().map(|x| {
            (
                x.ran.clone(),
                x.h.clone(),
                None,
                ctx.rl.then(|| x.r.clone()),
                ctx.ln.then(|| x.lane.clone()),
            )
        }));
    }
    pairs
}

/// The items a model ran: a start stamped its model, a session worked it, or the gateway metered
/// it. One none of these marks (returned before it started, dropped as done by another PR, worked
/// by a script such as a merge train) ran on no model, so it is in no pairing, where `unrecorded`
/// would read it as a model the record lost.
fn ran(items: &[Value]) -> impl Iterator<Item = &Value> {
    items.iter().filter(|v| {
        v.at("model").as_str().is_some_and(|m| !m.is_empty()) || !sids(v).is_empty() || metered(v)
    })
}

pub fn models_json(i: &Inputs) -> Result<Value, String> {
    let bys: Vec<&str> = i.by.split(',').collect();
    let since = i.now - (i.days.as_f64().unwrap_or(0.0) as i64) * 86400;
    let runs = lane_runs(i.lane_log);
    let rix: HashMap<String, &Value> = runs.iter().map(|r| (id_key(r), r)).collect();
    let ctx = Ctx {
        rt: i.rt,
        o: entries(i.outcomes),
        rix,
        cix: ci_index(i.ci, i.moved),
        moved: i.moved,
        sp: entries(i.sessions),
        cl: bys.contains(&"class"),
        ln: bys.contains(&"lane"),
        rl: bys.contains(&"role"),
    };
    let every: Vec<It> = ran(i.items).map(|v| ctx.annotate(v)).collect();
    let all: Vec<&It> = every
        .iter()
        .filter(|x| finished_since(x.v, i.qday))
        .collect();
    let elanded: Vec<&It> = every
        .iter()
        .filter(|x| finished_since(x.v, i.eday) && is_landed(x.v) && !canary(x.v))
        .collect();
    let cancelled = |x: &&&It| x.v.at("outcome").as_str() == Some("cancelled");
    let done: Vec<&It> = all.iter().filter(|x| !cancelled(x)).copied().collect();
    let ret: Vec<&It> = all
        .iter()
        .filter(|x| cancelled(x) && x.v.at("end_reason").as_str() == Some("returned"))
        .copied()
        .collect();
    let irole: HashMap<String, &str> = every
        .iter()
        .filter(|x| x.v.at("slug").truthy())
        .filter_map(|x| Some((x.v.at("slug").text(), x.key.3.as_deref()?)))
        .collect();
    let rs = run_rows(i, &runs, &voided(i.voids), &irole, since);
    let firsts = first_rated(&rs);
    let both: Vec<&It> = done.iter().chain(&ret).copied().collect();
    let cells = Cells {
        done: &done,
        ret: &ret,
        elanded: &elanded,
        rs: &rs,
        firsts: &firsts,
    };
    let mut models = Vec::new();
    for p in &pair_set(&ctx, &both, &rs) {
        models.push(row(&ctx, p, &cells)?);
    }
    Ok(Value::Obj(vec![
        ("days".into(), i.days.clone()),
        ("escape_days".into(), i.escape_days.clone()),
        ("models".into(), Value::Arr(models)),
    ]))
}

struct Cells<'a, 'b> {
    done: &'b [&'a It<'a>],
    ret: &'b [&'a It<'a>],
    elanded: &'b [&'a It<'a>],
    rs: &'b [Run<'a>],
    firsts: &'b [&'b Run<'a>],
}

fn nf(x: usize) -> f64 {
    x as f64
}

/// One pair's row of the models table.
fn row(ctx: &Ctx, p: &Pair, c: &Cells) -> Result<Value, String> {
    let h = p.1.as_str();
    let ia: Vec<&It> = c.done.iter().filter(|x| x.key == *p).copied().collect();
    let it: Vec<&It> = ia.iter().filter(|x| !canary(x.v)).copied().collect();
    let li: Vec<&It> = it.iter().filter(|x| is_landed(x.v)).copied().collect();
    let mut o = item_fields(ctx, p, c, &ia, &it, &li);
    o.extend(run_fields(ctx, p, c));
    o.extend(cost_fields(ctx, h, &ia, &it)?);
    o.extend(ci_fields(ctx, &li));
    o.extend(points_fields(ctx, h, &li));
    escape_fields(&mut o, ctx, p, c);
    shape_fields(&mut o, ctx, p);
    Ok(Value::Obj(o))
}

/// The pair's items and the outcomes they ended on, up to `fix_small`.
fn item_fields(ctx: &Ctx, p: &Pair, c: &Cells, ia: &[&It], it: &[&It], li: &[&It]) -> Obj {
    let landed = li.len();
    let with = |o: &str| {
        it.iter()
            .filter(|x| x.v.at("outcome").as_str() == Some(o))
            .count()
    };
    let (no_pr, failed, unrated) = (with("no-pr"), with("failed"), with("unrated"));
    let returned = c.ret.iter().filter(|x| x.key == *p && !canary(x.v)).count();
    let ln_n = landed + no_pr + failed;
    let fix = |k: &str| {
        li.iter()
            .filter(|x| x.v.at("review_fix").as_str() == Some(k))
            .count()
    };
    vec![
        ("model".into(), opt(&p.0)),
        ("run_type".into(), text(&p.1)),
        ("harnesses".into(), ctx.rt.harnesses(&p.1)),
        ("done".into(), count(it.len())),
        ("canary".into(), count(ia.len() - it.len())),
        ("returned".into(), count(returned)),
        ("landed".into(), count(landed)),
        ("no_pr".into(), count(no_pr)),
        ("landed_rate".into(), ratio(nf(landed), nf(ln_n))),
        ("landed_n".into(), count(ln_n)),
        ("landed_ci".into(), wilson(nf(landed), nf(ln_n))),
        ("failed".into(), count(failed)),
        ("unrated".into(), count(unrated)),
        ("fix_none".into(), count(fix("none"))),
        ("fix_small".into(), count(fix("small"))),
    ]
}

/// The pair's model-lane runs, `runs` to `first_attempt_ci`.
fn run_fields(ctx: &Ctx, p: &Pair, c: &Cells) -> Obj {
    let mine = |x: &&Run| {
        !ctx.cl
            && x.ran == p.0
            && x.h == p.1
            && (!ctx.rl || p.3.as_deref() == Some(x.r.as_str()))
            && (!ctx.ln || p.4.as_deref() == Some(x.lane.as_str()))
    };
    let r: Vec<&Run> = c.rs.iter().filter(mine).collect();
    let rated = r.iter().filter(|x| x.v.at("outcome").truthy()).count();
    let redo = r
        .iter()
        .filter(|x| x.v.at("outcome").as_str() == Some("redo"))
        .count();
    let first: Vec<&Run> = c.firsts.iter().copied().filter(mine).collect();
    let first_ok = first
        .iter()
        .filter(|x| x.v.at("outcome").as_str() == Some("ok"))
        .count();
    vec![
        ("runs".into(), count(r.len())),
        (
            "approved".into(),
            count(
                r.iter()
                    .filter(|x| x.v.at("outcome").as_str() == Some("ok"))
                    .count(),
            ),
        ),
        ("rated".into(), count(rated)),
        ("redo".into(), count(redo)),
        ("redo_rate".into(), ratio(nf(redo), nf(rated))),
        ("first_attempt_ok".into(), count(first_ok)),
        ("first_attempt_n".into(), count(first.len())),
        (
            "first_attempt_rate".into(),
            ratio(nf(first_ok), nf(first.len())),
        ),
        (
            "first_attempt_ci".into(),
            wilson(nf(first_ok), nf(first.len())),
        ),
    ]
}

/// Cost, how many landed items it prices and where the prices come from.
fn cost_fields(ctx: &Ctx, h: &str, ia: &[&It], it: &[&It]) -> Result<Obj, String> {
    let priced_items: Vec<(bool, bool, Option<&str>)> = ia
        .iter()
        .map(|x| {
            let source = if metered(x.v) {
                Some("gateway")
            } else if ctx
                .own(h, &x.sids)
                .iter()
                .any(|s| !matches!(ctx.orow(s).at("cost_usd"), Value::Null))
            {
                Some("list")
            } else {
                None
            };
            (is_landed(x.v), canary(x.v), source)
        })
        .collect();
    let cost = ctx.cost_of(ia, h)?;
    let src: BTreeSet<&str> = priced_items.iter().filter_map(|x| x.2).collect();
    let priced = priced_items
        .iter()
        .filter(|x| x.0 && x.2.is_some() && !x.1)
        .count();
    let defaulted = h != ctx.rt.default;
    Ok(vec![
        (
            "cost_usd".into(),
            if defaulted && src.is_empty() {
                Value::Null
            } else {
                cut(cost, 2)
            },
        ),
        ("priced".into(), count(priced)),
        (
            "cost_per_pr".into(),
            if priced > 0 {
                cut(ctx.cost_of(it, h)? / nf(priced), 2)
            } else {
                Value::Null
            },
        ),
        (
            "source".into(),
            text(if src.len() > 1 {
                "mixed"
            } else {
                src.iter().next().copied().unwrap_or("-")
            }),
        ),
    ])
}

/// The CI rows of the PRs the pair landed.
fn ci_fields(ctx: &Ctx, li: &[&It]) -> Obj {
    let mut keys: Vec<String> = li
        .iter()
        .flat_map(|x| prkeys(x.v))
        .map(|k| canon(&k, ctx.moved))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let cr: Vec<&Value> = keys
        .iter()
        .filter_map(|k| ctx.cix.get(k).copied())
        .collect();
    let ran: Vec<&&Value> = cr
        .iter()
        .filter(|x| json::cmp(x.or("gate_runs", &Value::Num(0.0)), &Value::Num(0.0)).is_gt())
        .collect();
    let fp = ran
        .iter()
        .filter(|x| x.at("gate_red") == &Value::Num(0.0))
        .count();
    let ci_red: f64 = cr
        .iter()
        .map(|x| x.or("ci_red", &Value::Num(0.0)).as_f64().unwrap_or(0.0))
        .fold(0.0, |a, b| a + b);
    vec![
        ("ci_prs".into(), count(cr.len())),
        ("ci_red_per_pr".into(), ratio(ci_red, nf(cr.len()))),
        ("first_pass_share".into(), ratio(nf(fp), nf(ran.len()))),
        ("first_pass_n".into(), count(ran.len())),
        ("first_pass_ci".into(), wilson(nf(fp), nf(ran.len()))),
    ]
}

/// The points the pair's own sessions earned on its landed items.
fn points_fields(ctx: &Ctx, h: &str, li: &[&It]) -> Obj {
    let mut own_ids: Vec<&str> = li.iter().flat_map(|x| ctx.own(h, &x.sids)).collect();
    own_ids.sort_unstable();
    own_ids.dedup();
    let points = |s: &str| ctx.sp.get(s).map_or(&Value::Null, |r| r.at("points"));
    let pt: f64 = own_ids
        .iter()
        .map(|s| points(s))
        .filter(|v| v.truthy())
        .map(|v| v.as_f64().unwrap_or(0.0))
        .fold(0.0, |a, b| a + b);
    let pointed = li
        .iter()
        .filter(|x| {
            ctx.own(h, &x.sids)
                .iter()
                .any(|s| !matches!(points(s), Value::Null))
        })
        .count();
    vec![
        (
            "points".into(),
            if pointed > 0 { cut(pt, 2) } else { Value::Null },
        ),
        (
            "points_per_pr".into(),
            if pointed > 0 {
                cut(pt / nf(pointed), 2)
            } else {
                Value::Null
            },
        ),
    ]
}

/// The escape cells: landed items of the pair that were reverted or named-fixed.
fn escape_fields(o: &mut Obj, ctx: &Ctx, p: &Pair, c: &Cells) {
    let esc: Vec<(bool, bool)> = c
        .elanded
        .iter()
        .filter(|x| x.key == *p)
        .map(|x| ctx.escape(x))
        .filter(|e| e.0)
        .map(|e| (e.1, e.2))
        .collect();
    let escaped = esc.iter().filter(|e| e.0 || e.1).count();
    let en = esc.len();
    for (k, v) in [
        ("escaped", count(escaped)),
        ("escaped_n", count(en)),
        (
            "escaped_rate",
            if en > 0 {
                cut(nf(escaped) / nf(en), 2)
            } else {
                Value::Null
            },
        ),
        ("escaped_ci", wilson(nf(escaped), nf(en))),
        ("reverts", count(esc.iter().filter(|e| e.0).count())),
        ("fixed", count(esc.iter().filter(|e| e.1).count())),
    ] {
        put(o, k, v);
    }
}

/// The class, role and lane keys of a split row, and the run cells a class split has none of.
fn shape_fields(o: &mut Obj, ctx: &Ctx, p: &Pair) {
    if ctx.cl {
        put(o, "class", opt(&p.2));
        for k in ["runs", "approved", "rated", "redo", "redo_rate"] {
            put(o, k, Value::Null);
        }
    }
    if ctx.rl {
        put(o, "role", opt(&p.3));
    }
    if ctx.ln {
        put(o, "lane", opt(&p.4));
    }
}

/// `ci_cell`: a rate, its interval and its n for a table cell, as `0.4 (0.12-0.77, n 5)`.
pub(super) fn ci_cell(r: &Value, ci: &Value, n: &Value) -> String {
    if matches!(r, Value::Null) {
        return "-".into();
    }
    let mut s = r.text();
    if ci.truthy() {
        s += &format!(
            " ({}-{}, n {})",
            ci.at("lo").text(),
            ci.at("hi").text(),
            n.text()
        );
    }
    s
}

/// The table's `d`: `-` for null.
fn dash(v: &Value) -> String {
    if matches!(v, Value::Null) {
        "-".into()
    } else {
        v.text()
    }
}

/// `-.k`, as jq negates a number; none for anything else.
fn neg(v: &Value) -> Result<Value, String> {
    v.as_f64()
        .map(|x| Value::Num(-x))
        .ok_or_else(|| format!("{} cannot be negated", v.to_json()))
}

/// `.models | sort_by(keys)`, stable, over the rows `pick` keeps.
fn sorted(
    j: &Value,
    pick: impl Fn(&Value) -> bool,
    keys: impl Fn(&Value) -> Result<Vec<Value>, String>,
) -> Result<Vec<&Value>, String> {
    let mut rows = Vec::new();
    for r in j.at("models").items().iter().filter(|r| pick(r)) {
        rows.push((Value::Arr(keys(r)?), r));
    }
    rows.sort_by(|a, b| json::cmp(&a.0, &b.0));
    Ok(rows.into_iter().map(|(_, r)| r).collect())
}

/// models_section's rows, one a line: `by` (a comma list) adds the class, role and lane cells in
/// that order, and class drops Redo, which model-lane counts with no class.
pub fn table(j: &Value, by: &str) -> Result<String, String> {
    let bys: Vec<&str> = by.split(',').collect();
    let mut out = String::new();
    let rows = sorted(
        j,
        |_| true,
        |r| {
            Ok(vec![
                r.at("class").clone(),
                r.at("role").clone(),
                r.at("lane").clone(),
                neg(r.at("done"))?,
            ])
        },
    )?;
    for r in rows {
        out += &table_row(r, &bys);
    }
    Ok(out)
}

/// One model's line of the table.
fn table_row(r: &Value, bys: &[&str]) -> String {
    let mut out = String::new();
    out += "| ";
    for dim in ["class", "role", "lane"] {
        if bys.contains(&dim) {
            out += &format!("{} | ", r.at(dim).text());
        }
    }
    let usd = |k: &str| match r.at(k) {
        Value::Null => "-".to_string(),
        v => format!("${}", v.text()),
    };
    let redo = if bys.contains(&"class") {
        String::new()
    } else {
        format!("{} | ", r.at("redo").text())
    };
    let ci_red = match r.at("ci_red_per_pr") {
        Value::Null => "-".to_string(),
        v => format!("{} (n {})", v.text(), r.at("ci_prs").text()),
    };
    out += &format!(
        "{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {}{} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
        r.at("model").text(),
        r.at("run_type").text(),
        r.at("done").text(),
        r.at("canary").text(),
        r.at("returned").text(),
        r.at("landed").text(),
        r.at("no_pr").text(),
        r.at("unrated").text(),
        ci_cell(r.at("landed_rate"), r.at("landed_ci"), r.at("landed_n")),
        r.at("failed").text(),
        redo,
        ci_cell(r.at("first_attempt_rate"), r.at("first_attempt_ci"), r.at("first_attempt_n")),
        ci_cell(r.at("escaped_rate"), r.at("escaped_ci"), r.at("escaped_n")),
        usd("cost_usd"),
        usd("cost_per_pr"),
        r.at("source").text(),
        ci_red,
        ci_cell(r.at("first_pass_share"), r.at("first_pass_ci"), r.at("first_pass_n")),
        dash(r.at("points")),
        dash(r.at("points_per_pr")),
    );
    out
}

/// trainee_section's pool and floor lines, from `fleet-dispatch trainee-pool`; none when it has no floor.
pub fn trainee_pool(p: &Value) -> Option<String> {
    let floor = p.at("floor");
    if !floor.truthy() {
        return None;
    }
    let mut s = format!(
        "- Pool: {} of {} open agent-board rows",
        p.at("eligible").text(),
        p.at("rows").text()
    );
    if let Some(top) = p.at("refused").items().first() {
        s += &format!(
            ", most turned away: {} ({})",
            top.at("why").text(),
            top.at("count").text()
        );
    }
    s += &format!("\n- Floor now: {}", floor.at("state").text());
    if floor.at("why") != &text("") {
        s += &format!(", {}", floor.at("why").text());
    }
    Some(s + "\n")
}

/// One `trainee <class> <pair>: <verdict>` line of `model-lane score --dry`, as nearest_promotion reads it.
struct Verdict<'a> {
    class: &'a str,
    pair: &'a str,
    why: String,
    clear: bool,
    refused: bool,
    holds: usize,
}

fn verdict(line: &str) -> Option<Verdict<'_>> {
    let (class, rest) = line.strip_prefix("trainee ")?.split_once(' ')?;
    let (kind, size) = class.split_once('/')?;
    if kind.is_empty() || size.is_empty() || !kind.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let (pair, v) = rest.split_once(": ")?;
    if pair.is_empty() || pair.contains(' ') {
        return None;
    }
    let clear = v.starts_with("would promote");
    if !clear && !v.starts_with("stays") {
        return None;
    }
    let why = v
        .strip_prefix("stays sent back: ")
        .or_else(|| v.strip_prefix("stays: "))
        .unwrap_or(v)
        .to_string();
    Some(Verdict {
        class,
        pair,
        refused: !clear && why.contains("harnesses.json"),
        holds: if clear { 0 } else { why.split("; ").count() },
        why,
        clear,
    })
}

/// trainee_section's nearest-promotion line, from `model-lane score --dry`'s output (`out`): the one
/// pair and class failing the fewest bars, each bar as model-lane words it (a `; ` clause is one bar),
/// ties to the class then the pair. A harness refusal is no bar and ranks after every pair failing
/// bars. A class whose kind (the word before its `/`) `kinds` (kinds.json's text, None with no
/// registry) bars to trainees, by the rule dispatch applies (trainee::kind_ok), is no pair the floor
/// can feed: its sample cannot grow, so its line is dropped (ar-10653). Lines that name a verdict and
/// parse as none read `?`, never "no pair".
pub fn nearest_promotion(out: &str, kinds: Option<&str>) -> String {
    let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("trainee ")).collect();
    let all: Vec<Verdict> = lines.iter().filter_map(|l| verdict(l)).collect();
    // a verdict line that parses as none: the `?` case (a "no classed work" line is no verdict)
    let unparsed = lines
        .iter()
        .filter(|l| {
            (l.contains(": stays") || l.contains(": would promote"))
                && !l.ends_with(": stays: no classed trainee work yet")
                && verdict(l).is_none()
        })
        .count();
    if kinds.is_some_and(|k| json::parse(k.trim()).is_none()) {
        return "- Nearest to promotion: ? (kinds.json unreadable)\n".into();
    }
    let mut rows: Vec<&Verdict> = all
        .iter()
        .filter(|r| kind_ok(kinds, r.class.split('/').next().unwrap_or("")))
        .collect();
    rows.sort_by(|a, b| {
        (a.refused, a.holds, a.class, a.pair).cmp(&(b.refused, b.holds, b.class, b.pair))
    });
    let head = "- Nearest to promotion: ";
    match rows.first() {
        Some(n) if n.clear => format!(
            "{head}{} {} clears every bar, so the next `model-lane score` promotes it\n",
            n.pair, n.class
        ),
        Some(n) if n.refused => format!(
            "{head}none; every pair with classed work is refused ({}: {})\n",
            n.pair, n.why
        ),
        Some(n) => format!("{head}{} {}, held by: {}\n", n.pair, n.class, n.why),
        None if unparsed > 0 => {
            format!("{head}? (model-lane score --dry trainee lines unreadable)\n")
        }
        None if !all.is_empty() => format!(
            "{head}no feedable pair waits (every class with a verdict is of a kind no trainee is offered)\n"
        ),
        None => format!("{head}no trainee pair waits on a promotion bar\n"),
    }
}

/// trainee_section's pair rows, from models `--by lane`; none when no pair ran in lane trainee.
pub fn trainee_pairs(j: &Value) -> Result<Option<String>, String> {
    let rows = sorted(
        j,
        |r| r.at("lane").as_str() == Some("trainee"),
        |r| {
            Ok(vec![
                neg(r.at("runs"))?,
                r.at("run_type").clone(),
                r.at("model").clone(),
            ])
        },
    )?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        rows.iter()
            .map(|r| {
                format!(
                    "| {}:{} | {} | {} | {} | {} | {} | {} |\n",
                    r.at("run_type").text(),
                    r.at("model").text(),
                    r.at("runs").text(),
                    r.at("approved").text(),
                    r.at("redo").text(),
                    r.at("landed").text(),
                    r.at("fix_none").text(),
                    r.at("fix_small").text(),
                )
            })
            .collect(),
    ))
}

/// parity_kpi: one `parity_bad_gap_<run type>_<model>` per pair of a run type other than the
/// default with a done item in either models window, `j` the queue window's report (7d) and `wide`
/// the 28-day one (null when unread): in each window its non-landing share less the default type's
/// own over that window, null under `min` done items. `n`, `bad_rate` and `claude_rate` are the
/// 7d window's.
pub fn parity(j: &Value, wide: &Value, min: f64, rt: &RunTypes) -> Value {
    let (narrow, wide) = (gaps(j, min, rt), gaps(wide, min, rt));
    let mut o: Obj = Vec::new();
    for key in narrow.iter().chain(&wide).map(|g| &g.key) {
        if o.iter().any(|(k, _)| k == key) {
            continue;
        }
        let of = |w: &[Gap]| w.iter().rev().find(|g| &g.key == key).cloned();
        let (n7, n28) = (of(&narrow), of(&wide));
        let mut v = Vec::new();
        if let Some(g) = &n7 {
            v.push(("n".into(), g.n.clone()));
            v.push(("bad_rate".into(), g.bad.clone()));
            v.push(("claude_rate".into(), g.base.clone()));
        }
        let gap = |g: Option<Gap>| g.map_or(Value::Null, |g| g.gap);
        v.push(("7d".into(), gap(n7)));
        v.push(("28d".into(), gap(n28)));
        put(&mut o, key, Value::Obj(v));
    }
    Value::Obj(o)
}

/// One pair's reading over one models window.
#[derive(Clone)]
struct Gap {
    key: String,
    n: Value,
    bad: Value,
    base: Value,
    gap: Value,
}

/// Every pair of a run type other than the default with a done item in a models report, read
/// against that report's default type.
fn gaps(j: &Value, min: f64, rt: &RunTypes) -> Vec<Gap> {
    let models = j.at("models").items();
    let num = |r: &Value, k: &str| r.at(k).as_f64().unwrap_or(0.0);
    let base: Vec<&Value> = models
        .iter()
        .filter(|r| r.at("run_type").as_str() == Some(&rt.default))
        .collect();
    let done: f64 = base.iter().map(|r| num(r, "done")).sum();
    let cr = (done != 0.0).then(|| 1.0 - base.iter().map(|r| num(r, "landed")).sum::<f64>() / done);
    let rate = |x: f64| cut(x, 3);
    models
        .iter()
        .filter(|r| r.at("run_type").as_str() != Some(&rt.default) && num(r, "done") > 0.0)
        .map(|r| {
            let mut key = String::from("parity_bad_gap_");
            let mut gap = false;
            for c in format!("{}_{}", r.at("run_type").text(), r.at("model").text()).chars() {
                if c.is_ascii_alphanumeric() {
                    key.push(c.to_ascii_lowercase());
                    gap = false;
                } else if !gap {
                    key.push('_');
                    gap = true;
                }
            }
            let b = 1.0 - num(r, "landed") / num(r, "done");
            Gap {
                key,
                n: r.at("done").clone(),
                bad: rate(b),
                base: cr.map_or(Value::Null, rate),
                gap: match cr {
                    Some(cr) if num(r, "done") >= min => rate(b - cr),
                    _ => Value::Null,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_nearest_promotion_skips_a_class_no_trainee_is_offered() {
        let kinds = r#"{"fix":{},"check":{"human_only":true},"perf":{"trainee":false}}"#;
        let check = "trainee check/- agy:neon: stays: landed 1 < 5; rated 0 < 10\n";
        let fix = "trainee fix/s agy:neon: stays: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10\n";
        let near = |out: &str, k: Option<&str>| nearest_promotion(out, k);
        // a barred class at 2 held bars does not beat the open class at 3
        assert_eq!(
            near(&format!("{check}{fix}"), Some(kinds)),
            "- Nearest to promotion: agy:neon fix/s, held by: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10\n"
        );
        // negative control: with no registry the 2-bar class is the nearest
        assert_eq!(
            near(&format!("{check}{fix}"), None),
            "- Nearest to promotion: agy:neon check/-, held by: landed 1 < 5; rated 0 < 10\n"
        );
        // trainee:false bars a kind too, and only barred lines say no feedable pair waits
        assert!(
            near(check, Some(kinds)).starts_with("- Nearest to promotion: no feedable pair waits")
        );
        assert!(
            near("trainee perf/s a:b: stays: landed 0 < 5\n", Some(kinds))
                .contains("no feedable pair")
        );
    }

    #[test]
    fn the_nearest_promotion_ranks_and_words_every_verdict() {
        let near = |out: &str| nearest_promotion(out, None);
        let out = "opus feat/- claude:sonnet: stays: landed 1 < 5\n\
trainee nim:nemotron: 63 runs\n\
trainee chore/s nim:nemotron: stays: landed 0 < 5; rated 2 < 10; CI runs on its PRs 0 < 10\n\
trainee fix/s nim:nemotron: stays: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10\n\
trainee fix/m nim:nemotron: promoted 2026-12-01\n\
trainee opencode-go:glm: stays: no classed trainee work yet\n";
        assert_eq!(
            near(out),
            "- Nearest to promotion: nim:nemotron fix/s, held by: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10\n"
        );
        assert_eq!(
            near("trainee fix/s a:b: would promote (all bars clear)\ntrainee feat/s c:d: stays: landed 1 < 5\n"),
            "- Nearest to promotion: a:b fix/s clears every bar, so the next `model-lane score` promotes it\n"
        );
        // a harness refusal ranks after a pair failing bars, and alone it reads none
        let refused = "trainee fix/s ocfree:x: stays: no end_reason (harnesses.json), so ends cannot be told\n";
        assert!(near(&format!(
            "{refused}trainee feat/s agy:h: stays: landed 1 < 5; rated 2 < 10\n"
        ))
        .contains("agy:h feat/s, held by: landed 1 < 5; rated 2 < 10"));
        assert!(near(refused).starts_with(
            "- Nearest to promotion: none; every pair with classed work is refused (ocfree:x: "
        ));
        // verdicts in a shape that parses as none read ?, never "no pair"
        assert_eq!(
            near("trainee fix agy:h: stays: landed 1 < 5\n"),
            "- Nearest to promotion: ? (model-lane score --dry trainee lines unreadable)\n"
        );
        // a registry that does not read says so, never that no pair is feedable
        assert_eq!(
            nearest_promotion("trainee fix/s a:b: stays: landed 1 < 5\n", Some("{broken")),
            "- Nearest to promotion: ? (kinds.json unreadable)\n"
        );
        assert_eq!(
            near("trainee opencode-go:glm: stays: no classed trainee work yet\n"),
            "- Nearest to promotion: no trainee pair waits on a promotion bar\n"
        );
    }

    #[test]
    fn a_pr_is_scanned_from_an_owner_repo_number_or_a_pull_url() {
        let all = |s: &str| scan(&s.to_ascii_lowercase());
        assert_eq!(all("o/r#1 x/y#22"), ["o/r#1", "x/y#22"]);
        assert_eq!(all("https://github.com/Own/re.po/pull/7"), ["own/re.po#7"]);
        assert_eq!(all("o/r/pulls/9, #5, 12"), ["o/r#9"]);
        assert_eq!(all("no/slash#"), Vec::<String>::new());
        assert_eq!(all("github.com/o/r#3"), ["o/r#3"]);
        assert_eq!(all("o/r#1#2"), ["o/r#1"]);
    }

    #[test]
    fn a_pr_key_is_the_last_two_repo_parts_lowercased() {
        assert_eq!(
            itemkey(&v(r#"{"repo":"Host/Own/Re","number":5}"#)),
            "own/re#5"
        );
        assert_eq!(itemkey(&v(r#"{"repo":"re","number":"5"}"#)), "re#5");
        assert_eq!(itemkey(&v(r#"{"number":5}"#)), "#5");
        let it = v(r#"{"pr":"o/r#1","prs":"https://x/O/R/pull/2 junk","slug":"s"}"#);
        assert_eq!(prkeys(&it), ["o/r#1", "o/r#2"]);
        assert_eq!(prkeys(&v(r#"{"pr":7,"prs":null}"#)), Vec::<String>::new());
    }

    #[test]
    fn a_pr_key_is_canon_under_the_slug_its_repo_moved_to() {
        let mv = v(r#"{"old/r":"New/R"}"#);
        assert_eq!(canon("old/r#5", &mv), "new/r#5");
        assert_eq!(canon("o/r#5", &mv), "o/r#5");
        assert_eq!(canon("old/r#5", &Value::Null), "old/r#5");
        let ci = [v(r#"{"repo":"Old/R","number":5,"ci_red":1}"#)];
        assert!(ci_index(&ci, &mv).contains_key("new/r#5"));
    }

    #[test]
    fn a_refused_that_is_no_array_leaves_the_pool_line_without_its_clause() {
        let p = json::parse(
            r#"{"floor":{"state":"open","why":""},"eligible":1,"rows":2,"refused":{"why":"x","count":3}}"#,
        )
        .unwrap();
        assert_eq!(
            trainee_pool(&p).as_deref(),
            Some("- Pool: 1 of 2 open agent-board rows\n- Floor now: open\n")
        );
    }

    #[test]
    fn a_wilson_interval_is_two_places_and_none_without_trials() {
        // jq -nc 'wilson(3; 10), wilson(0; 5), wilson(5; 5), wilson(1; 0), wilson(6; 5)'
        assert_eq!(wilson(3.0, 10.0).to_json(), r#"{"lo":0.11,"hi":0.6}"#);
        assert_eq!(wilson(0.0, 5.0).to_json(), r#"{"lo":0,"hi":0.43}"#);
        assert_eq!(wilson(5.0, 5.0).to_json(), r#"{"lo":0.57,"hi":1}"#);
        assert_eq!(wilson(1.0, 0.0).to_json(), "null");
        assert_eq!(wilson(6.0, 5.0).to_json(), "null");
    }

    #[test]
    fn the_run_log_folds_to_one_row_per_id_in_first_line_order() {
        let log = [
            r#"{"id":"a","ts":"1","rated":"2026-01-01"}"#,
            r#"torn {"#,
            r#"{"id":"b","ts":"2"}"#,
            r#"{"id":"a","ts":"1","rated":"2026-01-02","outcome":"ok"}"#,
            r#"{"id":"b","ts":"2","outcome":"redo"}"#,
            r#"{"id":"b","ts":"2"}"#,
            r#"{"id":"c"}"#,
            r#"[1]"#,
        ]
        .join("\n");
        let got: Vec<String> = lane_runs(&log).iter().map(Value::to_json).collect();
        assert_eq!(
            got,
            [
                r#"{"id":"a","ts":"1","rated":"2026-01-02","outcome":"ok"}"#,
                r#"{"id":"b","ts":"2","outcome":"redo"}"#,
            ]
        );
    }

    fn rt() -> RunTypes {
        let j = r#"{"run_types":{
            "claude":{"kind":"harness","harnesses":["claude","lazer"],"default":true},
            "codex":{"kind":"harness","harnesses":["codex"],"default":false},
            "canary":{"kind":"mode","harnesses":[],"default":false}}}"#;
        let d = crate::test_util::Scratch::new("bench-models-rt");
        crate::test_util::write(&d.0.join("rt.json"), j);
        RunTypes::load(&d.0.join("rt.json")).unwrap()
    }

    #[test]
    fn a_run_type_is_the_harness_s_profile() {
        let rt = rt();
        assert_eq!(rt.row(&v(r#"{"harness":"codex"}"#)), "codex");
        assert_eq!(rt.row(&v(r#"{"agent":"lazer"}"#)), "claude");
        assert_eq!(rt.row(&v(r#"{}"#)), "claude");
        assert_eq!(rt.row(&v(r#"{"harness":"mystery"}"#)), "unprofiled");
        assert_eq!(rt.harnesses("codex").to_json(), r#"["codex"]"#);
        assert_eq!(rt.harnesses("canary").to_json(), "[]");
    }

    fn inputs<'a>(
        rt: &'a RunTypes,
        items: &'a [Value],
        o: &'a Value,
        by: &'a str,
        log: &'a str,
        days: &'a Value,
        sa: &'a Value,
    ) -> Inputs<'a> {
        Inputs {
            rt,
            items,
            outcomes: o,
            lane_log: log,
            voids: "",
            ci: &[],
            moved: &Value::Null,
            sessions: sa,
            by,
            now: 1_796_000_000,
            days,
            escape_days: days,
            qday: 1_796_000_000 - 7 * 86400,
            eday: 1_796_000_000 - 7 * 86400,
        }
    }

    #[test]
    fn a_pair_counts_its_items_runs_and_costs() {
        let rt = rt();
        let items: Vec<Value> = [
            r#"{"slug":"a","model":"claude-opus-4-1","harness":"claude","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s1 s2","pr":"o/r#1","review_fix":"none","lane_run":"r1"}"#,
            r#"{"slug":"b","model":"claude-opus-4-1","outcome":"failed","finished":"2026-12-01T00:00:00Z","sessions":"s3","gateway_cost_usd":"0.5"}"#,
            r#"{"slug":"c","model":"gpt","harness":"codex","outcome":"no-pr","finished":"2026-12-02T00:00:00Z","sessions":"s4"}"#,
            r#"{"slug":"d","model":"gpt","harness":"codex","outcome":"cancelled","end_reason":"returned","finished":"2026-12-02T00:00:00Z"}"#,
            r#"{"slug":"e","model":"opus","outcome":"landed","finished":"2026-12-02T00:00:00Z","canary":true}"#,
        ]
        .iter()
        .map(|s| v(s))
        .collect();
        let o = v(
            r#"{"s1":{"cost_usd":1.25,"harness":"claude"},"s2":{"cost_usd":0.5,"harness":"claude"},"s4":{"cost_usd":2,"harness":"claude"}}"#,
        );
        let log = r#"{"id":"r1","ts":"2026-12-01T00:00:00Z","ran":"claude-opus-4-1","outcome":"ok","lane":"trial","item":"a"}"#;
        let days = v("28");
        let sa = v(r#"{"s1":{"points":4.5}}"#);
        let j = models_json(&inputs(&rt, &items, &o, "", log, &days, &sa)).unwrap();
        assert_eq!(
            j.to_json(),
            concat!(
                r#"{"days":28,"escape_days":28,"models":["#,
                r#"{"model":"gpt","run_type":"codex","harnesses":["codex"],"done":1,"canary":0,"returned":1,"landed":0,"no_pr":1,"landed_rate":0,"landed_n":1,"landed_ci":{"lo":0,"hi":0.79},"failed":0,"unrated":0,"fix_none":0,"fix_small":0,"runs":0,"approved":0,"rated":0,"redo":0,"redo_rate":null,"first_attempt_ok":0,"first_attempt_n":0,"first_attempt_rate":null,"first_attempt_ci":null,"cost_usd":null,"priced":0,"cost_per_pr":null,"source":"-","ci_prs":0,"ci_red_per_pr":null,"first_pass_share":null,"first_pass_n":0,"first_pass_ci":null,"points":null,"points_per_pr":null,"escaped":0,"escaped_n":0,"escaped_rate":null,"escaped_ci":null,"reverts":0,"fixed":0},"#,
                r#"{"model":"opus","run_type":"claude","harnesses":["claude","lazer"],"done":2,"canary":1,"returned":0,"landed":1,"no_pr":0,"landed_rate":0.5,"landed_n":2,"landed_ci":{"lo":0.09,"hi":0.91},"failed":1,"unrated":0,"fix_none":1,"fix_small":0,"runs":1,"approved":1,"rated":1,"redo":0,"redo_rate":0,"first_attempt_ok":1,"first_attempt_n":1,"first_attempt_rate":1,"first_attempt_ci":{"lo":0.21,"hi":1},"cost_usd":2.25,"priced":1,"cost_per_pr":2.25,"source":"mixed","ci_prs":0,"ci_red_per_pr":null,"first_pass_share":null,"first_pass_n":0,"first_pass_ci":null,"points":4.5,"points_per_pr":4.5,"escaped":0,"escaped_n":0,"escaped_rate":null,"escaped_ci":null,"reverts":0,"fixed":0}]}"#
            )
        );
    }

    #[test]
    fn an_item_no_model_ran_is_in_no_pairing_and_a_lost_model_is_unrecorded() {
        let rt = rt();
        let items: Vec<Value> = [
            r#"{"slug":"a","model":"opus","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s1"}"#,
            r#"{"slug":"b","outcome":"cancelled","end_reason":"returned","finished":"2026-12-01T00:00:00Z"}"#,
            r#"{"slug":"c","outcome":"unrated","finished":"2026-12-01T00:00:00Z"}"#,
            r#"{"slug":"d","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s2"}"#,
            r#"{"slug":"e","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s3"}"#,
            r#"{"slug":"f","outcome":"no-pr","finished":"2026-12-01T00:00:00Z","gateway_cost_usd":"0.2"}"#,
        ]
        .iter()
        .map(|s| v(s))
        .collect();
        let o = v(r#"{"s3":{"cost_by_model":{"claude-sonnet-5-5":1}}}"#);
        let days = v("28");
        let j = models_json(&inputs(&rt, &items, &o, "", "", &days, &v("{}"))).unwrap();
        let rows: Vec<String> = j
            .at("models")
            .items()
            .iter()
            .map(|r| format!("{}:{}", r.at("model").text(), r.at("done").text()))
            .collect();
        assert_eq!(rows, ["opus:1", "sonnet:1", "unrecorded:2"]);
    }

    #[test]
    fn a_parity_gap_reads_each_window_on_its_own_items_and_baseline() {
        let w = |rows: &str| v(&format!(r#"{{"models":[{rows}]}}"#));
        let claude = |done: u32, landed: u32| {
            format!(r#"{{"run_type":"claude","model":"opus","done":{done},"landed":{landed}}}"#)
        };
        let pair = |m: &str, done: u32, landed: u32| {
            format!(r#"{{"run_type":"codex","model":"{m}","done":{done},"landed":{landed}}}"#)
        };
        // sol: 4 done in 7d, under min 10; 12 in 28d. mini: only in 28d. idle: no done in either.
        let d7 = w(&[claude(10, 10), pair("sol", 4, 1), pair("idle", 0, 0)].join(","));
        let d28 = w(&[
            claude(40, 30),
            pair("sol", 12, 6),
            pair("mini", 10, 10),
            pair("idle", 0, 0),
        ]
        .join(","));
        assert_eq!(
            parity(&d7, &d28, 10.0, &rt()).to_json(),
            r#"{"parity_bad_gap_codex_sol":{"n":4,"bad_rate":0.75,"claude_rate":0,"7d":null,"28d":0.25},"parity_bad_gap_codex_mini":{"7d":null,"28d":-0.25}}"#
        );
        // an unread 28d report reads every 28d gap null and keeps the 7d pairs
        assert_eq!(
            parity(&d7, &Value::Null, 4.0, &rt()).to_json(),
            r#"{"parity_bad_gap_codex_sol":{"n":4,"bad_rate":0.75,"claude_rate":0,"7d":0.75,"28d":null}}"#
        );
    }
}
