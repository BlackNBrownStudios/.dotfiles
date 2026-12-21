//! fleet-bench findings (verbs.rs): conclusions that want a decision, reached by rules over counted
//! facts, and what answered them. The `findings-run` op and the verbs read the files (the Prometheus
//! snapshots sample.sh gathers, the merge rows, the progress tail, the findings and responses stores,
//! Sentinel's watch states); these compute over them.

use super::vals::{kv_json, opt, round1};
use super::watch;
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

fn num_of(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// jq's `tonumber` on a string: `None` where it fails (a space, a hex, a word other than inf or
/// infinity) or reads `nan`; an overflow is an infinity, as jq reads it.
fn tonum(s: &str) -> Option<f64> {
    let digits = s
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b));
    let word = s.strip_prefix(['+', '-']).unwrap_or(s).to_ascii_lowercase();
    (!s.is_empty() && (digits || word == "inf" || word == "infinity"))
        .then(|| s.parse::<f64>().ok())
        .flatten()
        .filter(|x| !x.is_nan())
}

/// `units`: `?` for null, else `round1`.
fn units(x: Option<f64>) -> String {
    x.map_or("?".into(), |x| json::num(round1(x)))
}

/// `to_entries[]` of `. // {}`: an object's pairs, none for anything else.
fn entries(v: &Value) -> &[(String, Value)] {
    match v {
        Value::Obj(kv) => kv,
        _ => &[],
    }
}

/// jq's comparison of a value with a number (`.epoch > $t` and the like).
fn vs_num(v: &Value, x: f64) -> Ordering {
    json::cmp(v, &Value::Num(x))
}

/// The seconds between the snapshots an evaluation reads: the sampler's cadence, so "on 2 samples" holds
/// on replay.
pub const SAMPLE_S: i64 = 600; // mechanism: the sampler timer's cadence, which a replay has to match

/// The series whose absence turns rules off: a rule whose series is missing cannot fire, so it must not
/// read as healthy. cc:pool_oldest_wait_seconds is left out: it is only there while something waits.
pub const REQUIRED_SERIES: [&str; 6] = [
    "cc:host_load1",
    "cc:host_cores",
    "cc:host_cpu_busy_ratio",
    "cc:pool_waiting",
    "cc:pool_busy",
    "cc:pool_slots",
];

/// The finding_* bars before kpi-thresholds: finding_live_floor is one session for the 2h, less one
/// missed sampler tick (11 of 12 samples). Starting points set from the 10-29 replay; a
/// kpi-thresholds `finding_<name>=<number>` line overrides any of them.
pub const DEFAULTS: &str = r#"{"finding_pool_wait_s":3600,"finding_pool_idle_share":0.75,"finding_pool_admitted_share":0.5,"finding_merge_ratio":0.5,"finding_demand_ratio":0.7,"finding_merge_floor_h":2,"finding_live_floor":0.9,"finding_host_load_per_core":2,"finding_clear_min":60,"finding_human_after_min":60}"#;

/// The finding_* bars: DEFAULTS under kpi-thresholds, as `finding_limits` prints them.
pub struct Limits {
    pool_wait_s: f64,
    pool_idle_share: f64,
    pool_admitted_share: f64,
    merge_ratio: f64,
    demand_ratio: f64,
    merge_floor_h: f64,
    live_floor: f64,
    host_load_per_core: f64,
    clear_min: f64,
    human_after_min: f64,
}

impl Limits {
    pub fn parse(s: &str) -> Result<Limits, String> {
        Limits::of(&json::parse(s).ok_or("--limits is not JSON")?)
    }

    /// The bars of a `limits` object; Err names the first that is no number.
    pub fn of(v: &Value) -> Result<Limits, String> {
        let f = |k: &str| {
            num_of(v.at(&format!("finding_{k}")))
                .ok_or(format!("--limits has no number finding_{k}"))
        };
        Ok(Limits {
            pool_wait_s: f("pool_wait_s")?,
            pool_idle_share: f("pool_idle_share")?,
            pool_admitted_share: f("pool_admitted_share")?,
            merge_ratio: f("merge_ratio")?,
            demand_ratio: f("demand_ratio")?,
            merge_floor_h: f("merge_floor_h")?,
            live_floor: f("live_floor")?,
            host_load_per_core: f("host_load_per_core")?,
            clear_min: f("clear_min")?,
            human_after_min: f("human_after_min")?,
        })
    }

    /// `$l.finding_clear_min * 60`: how long a finding outlives its last firing.
    fn clear_s(&self) -> f64 {
        self.clear_min * 60.0
    }
}

/// finding_limits: DEFAULTS with each `finding_<a-z_>=<number>` line of `kpi` (kpi_lines' text of
/// kpi-thresholds) over it, in the default's place or after them; a value that is no number (null in
/// kv_json) keeps the default.
pub fn kpi_limits(kpi: &str) -> Value {
    let bar = |l: &&str| {
        let key = l.split('=').next().unwrap_or_default();
        l.contains('=')
            && key.strip_prefix("finding_").is_some_and(|n| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            })
    };
    let lines: String = kpi
        .split('\n')
        .filter(bar)
        .map(|l| format!("{l}\n"))
        .collect();
    let mut out = json::parse(DEFAULTS).expect("DEFAULTS is JSON");
    for (k, v) in entries(&kv_json(&lines)) {
        if *v != Value::Null {
            out.put(k, v.clone());
        }
    }
    out
}

/// finding_facts: everything the rules read, as one object. `prom` is the three snapshots, now
/// and one and two samples back (null when unreadable), and any other count fails it; `merges` the merge_rows text ("!project"
/// for one unread); `progress` the session samples. Demand is the time average of live sessions,
/// so a straggler on an empty project is not a full load. A sample that is no object, or a live
/// one with no project, fails it, as jq's `.epoch` and `from_entries` did.
pub fn facts(
    t: i64,
    prom: Vec<Value>,
    merges: &str,
    progress: impl IntoIterator<Item = Result<Value, String>>,
) -> Result<Value, String> {
    if prom.len() != 3 {
        return Err(format!("prom: {} snapshots, not 3", prom.len()));
    }
    let (unfetched, merged) = merge_facts(merges)?;
    let mut live: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for p in progress {
        let p = p?;
        if !matches!(p, Value::Obj(_) | Value::Null) {
            return Err("progress: a sample is not an object".into());
        }
        let (e, bucket) = (p.at("epoch"), p.at("bucket").as_str());
        let inside = vs_num(e, (t - 86400) as f64).is_gt() && vs_num(e, t as f64).is_le();
        if inside && matches!(bucket, Some("WORKING" | "STALLED")) {
            let proj = p
                .at("project")
                .as_str()
                .ok_or("progress: a live sample has no project")?;
            live.entry(proj.to_string()).or_default().push(e.clone());
        }
    }
    let avg = |es: &[Value], span: i64| {
        let n = es
            .iter()
            .filter(|e| vs_num(e, (t - span) as f64).is_gt())
            .count();
        Value::Num(n as f64 * SAMPLE_S as f64 / span as f64)
    };
    let live = live
        .iter()
        .map(|(k, es)| {
            let v = Value::obj(vec![("avg_24h", avg(es, 86400)), ("avg_2h", avg(es, 7200))]);
            (k.clone(), v)
        })
        .collect();
    Ok(Value::obj(vec![
        ("t", Value::Num(t as f64)),
        ("prom", Value::Arr(prom)),
        ("unfetched", Value::Arr(unfetched)),
        ("merges", merged),
        ("live", Value::Obj(live)),
    ]))
}

/// The merge_rows text as `[unfetched projects]` and `{project: [merge epochs]}`, projects in order.
fn merge_facts(text: &str) -> Result<(Vec<Value>, Value), String> {
    let mut unfetched = Vec::new();
    let mut merged: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let mut cols = line.split('\t');
        let proj = cols.next().unwrap_or_default();
        if let Some(name) = proj.strip_prefix('!') {
            unfetched.push(Value::Str(name.into()));
            continue;
        }
        let at = cols
            .next()
            .and_then(tonum)
            .ok_or(format!("merges: {line:?} has no merge epoch"))?;
        merged.entry(proj.into()).or_default().push(Value::Num(at));
    }
    let merged = merged
        .into_iter()
        .map(|(k, v)| (k, Value::Arr(v)))
        .collect();
    Ok((unfetched, Value::Obj(merged)))
}

/// One finding row: `{rule, scope, decision_class, evidence: {numbers, window, source},
/// conclusion, cost}`; `ev` is the evidence's numbers, window and source.
fn row(
    rule: &str,
    scope: String,
    class: &str,
    ev: (Value, &str, &str),
    why: String,
    cost: String,
) -> Value {
    let (numbers, window, source) = ev;
    Value::obj(vec![
        ("rule", Value::Str(rule.into())),
        ("scope", Value::Str(scope)),
        ("decision_class", Value::Str(class.into())),
        (
            "evidence",
            Value::obj(vec![
                ("numbers", numbers),
                ("window", Value::Str(window.into())),
                ("source", Value::Str(source.into())),
            ]),
        ),
        ("conclusion", Value::Str(why)),
        ("cost", Value::Str(cost)),
    ])
}

/// finding_blind: one unstamped row for a source no rule could read.
pub fn blind(scope: &str, source: &str, conclusion: &str) -> Value {
    let ev = (Value::obj(vec![]), "now", source);
    row(
        "blind",
        scope.into(),
        "report",
        ev,
        conclusion.into(),
        String::new(),
    )
}

/// finding_rows: one row per rule firing now over `f` (finding_facts). Pure: the same facts give
/// the same rows. `required` is REQUIRED_SERIES.
pub fn rows(f: &Value, l: &Limits, required: &[&str]) -> Vec<Value> {
    let mut out = Vec::new();
    for u in f.at("unfetched").items() {
        let u = u.text();
        let why = format!("merges for {u} unreadable (no mapped repo, or the fetch failed), so throughput-drop is off for it");
        out.push(blind(&format!("merges:{u}"), "git log", &why));
    }
    let p = f.at("prom").items();
    let snap = |i: usize| p.get(i).unwrap_or(&Value::Null);
    let a = snap(0);
    if *a == Value::Null {
        let why = "prometheus unreadable, so starved and host-overload are off";
        out.push(blind("prom", "prometheus", why));
    } else {
        for r in required {
            if *a.at(r) == Value::Null {
                let why = format!("{r} is missing, so the rules that read it are off");
                out.push(blind(&format!("prom:{r}"), "prometheus", &why));
            }
        }
        out.extend(starved(a, l));
        out.extend(host_overload([a, snap(1), snap(2)], l));
    }
    out.extend(throughput_drop(f, l));
    out
}

/// Busy over slots, either unread.
#[derive(Clone, Copy)]
struct Slots {
    u: Option<f64>,
    s: Option<f64>,
}

impl Slots {
    /// `$k.u / $k.s < $share`, false when either is unread or there are no slots.
    fn under(self, share: f64) -> bool {
        matches!((self.u, self.s), (Some(u), Some(s)) if s > 0.0 && u / s < share)
    }
}

/// One pool that has waited past its bar: what its starved row reads. A pool whose own
/// cc:pool_slots is 0 is switched off (a scale set at maxRunners 0, Unity off 2026-11-29): no job
/// in it can start, so its row is a report that says so, with the pool's own slots, never the
/// fleet slots read as demand (ar-7201: 0/580) and never the human's after the hour (stamp).
struct Pool<'a> {
    name: &'a str,
    wait: f64,
    waiting: f64,
    repos: Value,
    /// The slots that can take the waiting jobs, when the reader could tell: the other slots of
    /// the pool may lack their labels, so its total busy/slots says nothing about those jobs.
    ms: Option<f64>,
    mu: Option<f64>,
    mr: Option<f64>,
    want: Option<String>,
    unread: bool,
    s: Option<f64>,
    own: Slots,
    off: bool,
    k: Slots,
    /// The scale sets holding the labels and their job pods running and Pending (hub ci
    /// --pool-match): an ARC set registers no runner, so its matching slots read 0/0 while its
    /// pods run and wait (ar-8796: 5 running, 5 Pending). Unread pods leave `pods` None.
    scale: Scale,
}

/// What `hub ci --pool-match` says of the scale sets holding a pool's labels.
struct Scale {
    sets: Option<String>,
    pods: Option<f64>,
    pending: Option<f64>,
}

impl Scale {
    fn read(a: &Value, name: &str) -> Scale {
        let at = |k: &str| num_of(a.at(k).at(name));
        Scale {
            sets: pool_keys(a.at("cc:pool_match_sets"), name)
                .into_iter()
                .next(),
            pods: at("cc:pool_match_pods"),
            pending: at("cc:pool_match_pending"),
        }
    }
}

impl Pool<'_> {
    /// A scale set holds the labels, no registered runner does, and the set has pods running or
    /// Pending: its runners are those pods, so the matching slots and runners (0) say nothing,
    /// and a wait is capacity on the nodes. Registered runners with the labels (parked or
    /// offline) keep the admission read, whatever pods the set runs beside them.
    fn pod_backed(&self) -> bool {
        let sc = &self.scale;
        self.mr.unwrap_or(0.0) == 0.0
            && sc.sets.is_some()
            && sc.pods.unwrap_or(0.0) + sc.pending.unwrap_or(0.0) > 0.0
    }

    /// A scale set holds the labels, no registered runner does, and the set started no pod for
    /// the waiting jobs (both counts read, both 0): nothing runs them, which is not capacity.
    fn set_idle(&self) -> bool {
        let sc = &self.scale;
        self.mr.unwrap_or(0.0) == 0.0
            && sc.sets.is_some()
            && sc.pods == Some(0.0)
            && sc.pending == Some(0.0)
    }
}

/// The repos whose jobs wait in a pool, null when unread.
fn repos_of(a: &Value, name: &str) -> Value {
    let repos: Vec<Value> = pool_keys(a.at("cc:pool_waiting_repo"), name)
        .into_iter()
        .map(Value::Str)
        .collect();
    if repos.is_empty() {
        Value::Null
    } else {
        Value::Arr(repos)
    }
}

/// `[keys[] | select(startswith(pool + "/")) | ltrimstr(pool + "/")]` of `v // {}`, keys sorted.
fn pool_keys(v: &Value, pool: &str) -> Vec<String> {
    let lead = format!("{pool}/");
    let mut ks: Vec<String> = entries(v)
        .iter()
        .filter_map(|(k, _)| k.strip_prefix(&lead).map(str::to_string))
        .collect();
    ks.sort_unstable();
    ks.dedup();
    ks
}

/// The fleet slots: the pools cc:pool_slots lists; pool="gates" has a busy row and no slots
/// (ar-1836). The fleet sum counts slots no job of the kind can take (2026-12-01: unity read
/// 22/640 with 12 slots of its own, hc-1457), so it stands in only for a pool with no slots row.
fn fleet_slots(a: &Value) -> Slots {
    let ps = entries(a.at("cc:pool_slots"));
    if ps.is_empty() {
        return Slots { u: None, s: None };
    }
    let busy = entries(a.at("cc:pool_busy"))
        .iter()
        .filter(|(k, _)| k != "gates")
        .filter_map(|(_, v)| num_of(v));
    let slots = ps.iter().filter_map(|(_, v)| num_of(v));
    Slots {
        u: Some(total(busy).unwrap_or(0.0)),
        s: total(slots),
    }
}

/// jq's `add` over numbers: their sum, null for none.
fn total(xs: impl Iterator<Item = f64>) -> Option<f64> {
    xs.fold(None, |acc, x| Some(acc.unwrap_or(0.0) + x))
}

/// own_slots: with no matching slots read, a starved pool reads its own slots and the jobs of
/// its kind running; the fleet's only when it has no slots row.
fn pool_of<'a>(
    a: &Value,
    name: &'a str,
    wait: &Value,
    fleet: Slots,
    l: &Limits,
) -> Option<Pool<'a>> {
    let wait = num_of(wait).filter(|w| *w >= l.pool_wait_s)?;
    let waiting = num_of(a.at("cc:pool_waiting").at(name)).unwrap_or(0.0);
    if waiting <= 0.0 {
        return None;
    }
    let at = |k: &str| num_of(a.at(k).at(name));
    let (ms, mu, mr) = (
        at("cc:pool_match_slots"),
        at("cc:pool_match_busy"),
        at("cc:pool_match_runners"),
    );
    let s = at("cc:pool_slots");
    let own = match s {
        Some(s) => Slots {
            u: Some(at("cc:pool_busy").unwrap_or(0.0)),
            s: Some(s),
        },
        None => fleet,
    };
    let off = s == Some(0.0);
    let k = if !off && ms.is_some() && mu.is_some() {
        Slots { u: mu, s: ms }
    } else {
        own
    };
    Some(Pool {
        name,
        wait,
        waiting,
        repos: repos_of(a, name),
        ms,
        mu,
        mr,
        want: pool_keys(a.at("cc:pool_match_labels"), name)
            .into_iter()
            .next(),
        unread: ms.is_none() && *a.at("cc:pool_match_unread") != Value::Null,
        s,
        own,
        off,
        k,
        scale: Scale::read(a, name),
    })
}

/// What binds a starved pool. A pool or fleet total covers hosts that cannot take the job, so it
/// never decides labels: only the matching slots do. capacity when the slots that fit are full;
/// labels when slots sit free, none can take the job, or the jobs carry no pool label (pool
/// "other": pinned to one host, say), so more sessions add no demand to it; admission when the
/// slots that fit are full but most runners with the labels are parked or offline (2026-11-18: a
/// playground gate waited 4h41m on 3 admitted of about 13 Unity runners, read as demand, ar-3132).
/// A slot runs every kind its caps take, so the kind can fill fewer slots than are taken
/// (ar-3729): a low share with no match read is unread, never labels. A scale set that holds
/// the labels with pods placed or Pending is capacity, whatever its registered runners read
/// (ar-8796).
fn bind_of(p: &Pool, l: &Limits) -> &'static str {
    let ms = p.ms.is_some();
    let none_fit = ms && p.k.s == Some(0.0) && p.mr == Some(0.0);
    if p.off {
        "off"
    } else if p.pod_backed() {
        "capacity"
    } else if p.name == "other"
        || none_fit
        || (ms && p.mu.is_some() && p.k.under(l.pool_idle_share))
    {
        "labels"
    } else if matches!((p.ms, p.mr), (Some(s), Some(r)) if r > 0.0 && s / r < l.pool_admitted_share)
    {
        "admission"
    } else {
        "capacity"
    }
}

/// Jobs pinned to a host (a host-<name> label) wait on the slots of that host by choice: with
/// those all busy, no label or admission is wrong.
fn pinned(p: &Pool) -> bool {
    let full = matches!((p.ms, p.mu), (Some(s), Some(u)) if s > 0.0 && u >= s);
    let want = p.want.as_deref().unwrap_or_default();
    p.name == "other"
        && full
        && !want.is_empty()
        && want
            .split(" | ")
            .all(|s| s.starts_with("host-") || s.contains(",host-"))
}

fn pool_numbers(p: &Pool) -> Value {
    let mut n = Value::obj(vec![
        ("waiting", Value::Num(p.waiting)),
        ("busy", opt(p.k.u)),
        ("slots", opt(p.k.s)),
        ("oldest_s", Value::Num(p.wait)),
    ]);
    if p.ms.is_some() {
        let (bk, sk) = if p.s.is_none() {
            ("fleet_busy", "fleet_slots")
        } else {
            ("pool_busy", "pool_slots")
        };
        n.put(bk, opt(p.own.u));
        n.put(sk, opt(p.own.s));
        n.put("labels", p.want.clone().map_or(Value::Null, Value::Str));
        n.put("runners", opt(p.mr));
        if p.pod_backed() {
            n.put("sets", p.scale.sets.clone().map_or(Value::Null, Value::Str));
            n.put("pods", opt(p.scale.pods));
            n.put("pending", opt(p.scale.pending));
        }
    } else if p.unread {
        n.put("match_unread", Value::Num(1.0));
    }
    n
}

/// What the slots matching a starved pool's jobs say binds it.
fn bind_why(p: &Pool, bind: &str, l: &Limits) -> String {
    if pinned(p) {
        "the jobs are pinned to a host, so the slots of the pin bind, not the pool".to_string()
    } else if bind == "labels" {
        "admission or labels bind, not capacity".to_string()
    } else if bind == "admission" {
        let (ms, mr) = (opt(p.ms).text(), opt(p.mr).text());
        format!("only {ms} of the {mr} runners with its labels take jobs, the rest parked or offline: admission or host health binds, not demand")
    } else if p.ms.is_none() && p.s.is_some_and(|s| s > 0.0) && p.k.under(l.pool_idle_share) {
        format!("its own jobs hold {} of its {} slots; jobs of other kinds may hold the rest, or labels bind, unread", units(p.k.u), units(p.k.s))
    } else {
        let whose = if p.ms.is_some() {
            "matching slots'"
        } else {
            "pool's"
        };
        format!("demand is over the {whose} capacity")
    }
}

/// A scale set holds the labels and runs pods: the pods are its runners.
fn pod_conclusion(p: &Pool) -> String {
    let (sets, want) = (
        p.scale.sets.as_deref().unwrap_or("?"),
        p.want.as_deref().unwrap_or("?"),
    );
    let held = if sets == want {
        String::new()
    } else {
        format!(", held by {sets}")
    };
    let why = match p.scale.pending {
        Some(n) if n > 0.0 => format!("{} runner pods placed, {} Pending for node room (cpu, memory or a tree): the nodes' capacity binds", units(p.scale.pods), units(Some(n))),
        _ => format!("{} runner pods placed, none Pending: the nodes have room, so what keeps the rest of the jobs waiting (the set's maxRunners, its listener, pods still starting) is unread", units(p.scale.pods)),
    };
    format!(
        "oldest job waited {} for {want}{held}: {why}, not admission or labels",
        agent_core::fmt::dur_secs(p.wait)
    )
}

/// A scale set holds the labels but started no pod: its listener or admission binds.
fn idle_conclusion(p: &Pool) -> String {
    format!(
        "oldest job waited {} for {}: its scale set {} started no pods, so its listener or admission binds, not capacity",
        agent_core::fmt::dur_secs(p.wait),
        p.want.as_deref().unwrap_or("?"),
        p.scale.sets.as_deref().unwrap_or("?")
    )
}

fn pool_conclusion(p: &Pool, bind: &str, l: &Limits) -> String {
    if p.off {
        return format!("pool off, {} jobs queued: its scale set max is 0, so none can start; switched off, not short of capacity", json::num(p.waiting));
    }
    if p.pod_backed() {
        return pod_conclusion(p);
    }
    if p.set_idle() {
        return idle_conclusion(p);
    }
    let mut c = format!(
        "oldest job waited {} with {}/{} slots busy",
        agent_core::fmt::dur_secs(p.wait),
        units(p.k.u),
        units(p.k.s)
    );
    if p.unread {
        c += " (the slots matching its labels unread)";
    }
    if p.s.is_none() && p.ms.is_none() {
        c += " in the fleet (the pool has no slots row)";
    }
    if p.ms.is_some() {
        let whose = if p.s.is_none() {
            "in the fleet"
        } else {
            "in the pool"
        };
        let want = p.want.as_deref().unwrap_or("?");
        c += &format!(
            " among those matching its labels ({want}), {}/{} {whose}",
            units(p.own.u),
            units(p.own.s)
        );
    }
    c += ": ";
    c += &bind_why(p, bind, l);
    c
}

/// starved: a pool whose oldest job waited past finding_pool_wait_s, with what binds it.
fn starved(a: &Value, l: &Limits) -> Vec<Value> {
    let fleet = fleet_slots(a);
    let mut out = Vec::new();
    for (name, wait) in entries(a.at("cc:pool_oldest_wait_seconds")) {
        let Some(p) = pool_of(a, name, wait, fleet, l) else {
            continue;
        };
        let bind = bind_of(&p, l);
        let class = if p.off { "report" } else { "shepherd" };
        let ev = (pool_numbers(&p), "now", "cc:pool_*");
        let why = pool_conclusion(&p, bind, l);
        let mut r = row(
            "starved",
            format!("pool:{name}"),
            class,
            ev,
            why,
            format!("{} jobs waiting", json::num(p.waiting)),
        );
        r.put("repos", p.repos);
        r.put("bind", Value::Str(bind.into()));
        out.push(r);
    }
    out
}

/// host-overload: a host whose load per core is over its bar on all three samples.
fn host_overload(snaps: [&Value; 3], l: &Limits) -> Vec<Value> {
    let mut out = Vec::new();
    for (h, v) in entries(snaps[0].at("cc:host_load1")) {
        let Some(n) = num_of(snaps[0].at("cc:host_cores").at(h)).filter(|n| *n > 0.0) else {
            continue;
        };
        let over = |s: &Value| {
            num_of(s.at("cc:host_load1").at(h)).is_some_and(|x| x / n >= l.host_load_per_core)
        };
        let Some(v) = num_of(v) else { continue };
        if !snaps.iter().all(|s| over(s)) {
            continue;
        }
        let per = round1(v / n);
        let numbers = Value::obj(vec![
            ("load", Value::Num(v)),
            ("cores", Value::Num(n)),
            ("per_core", Value::Num(per)),
        ]);
        let ev = (numbers, "3 samples", "cc:host_load1, cc:host_cores");
        let why = format!(
            "load {} on {} cores for 20m ({}x)",
            json::num(round1(v)),
            json::num(n),
            json::num(per)
        );
        out.push(row(
            "host-overload",
            h.clone(),
            "report",
            ev,
            why,
            String::new(),
        ));
    }
    out
}

/// throughput-drop: a project merging under half its 24h rate in the last 2h while its sessions
/// still work, so something between gate and merge binds.
fn throughput_drop(f: &Value, l: &Limits) -> Vec<Value> {
    let t = num_of(f.at("t")).unwrap_or(0.0);
    let unfetched = f.at("unfetched").items();
    let mut out = Vec::new();
    for (proj, e) in entries(f.at("merges")) {
        if unfetched.iter().any(|u| u.as_str() == Some(proj)) {
            continue;
        }
        let d = f.at("live").at(proj);
        let rate = |span: f64, per: f64| {
            let n = e
                .items()
                .iter()
                .filter_map(num_of)
                .filter(|x| *x > t - span && *x <= t)
                .count();
            n as f64 / per
        };
        let (base, now) = (rate(86400.0, 24.0), rate(7200.0, 2.0));
        let (Some(a2), Some(a24)) = (num_of(d.at("avg_2h")), num_of(d.at("avg_24h"))) else {
            continue;
        };
        if !(base >= l.merge_floor_h
            && now < l.merge_ratio * base
            && a2 >= l.live_floor
            && a2 >= l.demand_ratio * a24)
        {
            continue;
        }
        let numbers = Value::obj(vec![
            ("merges_h_2h", Value::Num(now)),
            ("merges_h_24h", Value::Num(round1(base))),
            ("live_2h", Value::Num(round1(a2))),
            ("live_24h", Value::Num(round1(a24))),
        ]);
        let ev = (
            numbers,
            "2h against 24h",
            "git log --first-parent, progress.jsonl",
        );
        let (b, l2, l24) = (
            json::num(round1(base)),
            json::num(round1(a2)),
            json::num(round1(a24)),
        );
        let why = format!("merges {}/h against {b}/h with sessions still working ({l2} live, usual {l24}): something between gate and merge binds", json::num(now));
        let cost = format!(
            "{} merges behind in 2h",
            json::num(((base - now) * 2.0).round())
        );
        out.push(row("throughput-drop", proj.clone(), "human", ev, why, cost));
    }
    out
}

/// The newest row of each `[rule, scope]` among `rows`, in jq's `group_by` order (the last of
/// equal epochs, as `max_by` keeps it).
fn newest_each<'a>(rows: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    // `[.rule, .scope]` compared as jq compares the pair, without building it
    let key = |a: &Value, b: &Value| {
        json::cmp(a.at("rule"), b.at("rule")).then_with(|| json::cmp(a.at("scope"), b.at("scope")))
    };
    let mut rs: Vec<&Value> = rows.collect();
    rs.sort_by(|a, b| key(a, b));
    let mut out: Vec<&Value> = Vec::new();
    for r in rs {
        match out.last_mut() {
            Some(last) if key(last, r).is_eq() => {
                if json::cmp(r.at("epoch"), last.at("epoch")).is_ge() {
                    *last = r;
                }
            }
            _ => out.push(r),
        }
    }
    out
}

/// finding_stamp: `rows` with their epoch, time and episode. An episode is the time a rule first
/// fired for a scope, and it outlives a gap shorter than finding_clear_min, so a rule that
/// flickers is one episode and a recurrence is a new one; `prior` is the findings store. A
/// starved or overloaded scope still firing after finding_human_after_min goes to the human, a
/// pool that is off never.
pub fn stamp(rows: Vec<Value>, prior: &[Value], t: i64, l: &Limits) -> Vec<Value> {
    let tf = t as f64;
    let recent = prior.iter().filter(|r| {
        vs_num(r.at("epoch"), tf).is_lt() && vs_num(r.at("epoch"), tf - l.clear_s()).is_ge()
    });
    let last: HashMap<String, &Value> = newest_each(recent)
        .into_iter()
        .map(|r| {
            (
                format!("{}/{}", r.at("rule").text(), r.at("scope").text()),
                r,
            )
        })
        .collect();
    let at = clock::local_iso(t);
    rows.into_iter()
        .map(|mut r| {
            let (rule, scope) = (r.at("rule").text(), r.at("scope").text());
            let ep = last
                .get(&format!("{rule}/{scope}"))
                .map(|p| p.at("episode"))
                .filter(|e| e.truthy())
                .cloned()
                .unwrap_or(Value::Num(tf));
            let fact = format!("{rule} {scope} @{}", ep.text());
            r.put("epoch", Value::Num(tf));
            r.put("at", Value::Str(at.clone()));
            r.put("episode", ep.clone());
            r.put("fact", Value::Str(fact));
            let paged = matches!(rule.as_str(), "starved" | "host-overload")
                && r.at("bind").as_str() != Some("off");
            if paged && num_of(&ep).is_some_and(|e| tf - e >= l.human_after_min * 60.0) {
                r.put("decision_class", Value::Str("human".into()));
            }
            r
        })
        .collect()
}

/// findings_open: the newest row of each finding still inside its episode, worst class first. A
/// store nobody has evaluated since `last` (findings.last, 0 for never) says so first, because its
/// emptiness is not health.
pub fn open(store: &[Value], t: i64, last: i64, l: &Limits) -> Vec<Value> {
    let mut out = Vec::new();
    if t - last > l.clear_s().floor() as i64 {
        let since = if last == 0 {
            "ever".to_string()
        } else {
            clock::local_hm(last)
        };
        let why = format!("no evaluation since {since}, so this list is not current");
        out = stamp(vec![blind("sampler", "findings.last", &why)], store, t, l);
    }
    let tf = t as f64;
    let mut rows: Vec<&Value> =
        newest_each(store.iter().filter(|r| vs_num(r.at("epoch"), tf).is_le()))
            .into_iter()
            .filter(|r| num_of(r.at("epoch")).is_some_and(|e| tf - e <= l.clear_s()))
            .collect();
    let rank = |r: &Value| {
        let class = match r.at("decision_class").as_str() {
            Some("human") => Value::Num(0.0),
            Some("shepherd") => Value::Num(1.0),
            Some("report") => Value::Num(2.0),
            _ => Value::Null,
        };
        Value::Arr(vec![class, r.at("episode").clone()])
    };
    rows.sort_by(|a, b| json::cmp(&rank(a), &rank(b)));
    out.extend(rows.into_iter().cloned());
    out
}

/// The first of `rows` with the least epoch (`min_by(.epoch)`), its epoch; null when none.
fn first_epoch<'a>(rows: impl Iterator<Item = &'a Value>) -> Value {
    // Iterator::min_by keeps the first of equal minima, as jq's does
    rows.min_by(|a, b| json::cmp(a.at("epoch"), b.at("epoch")))
        .map_or(Value::Null, |r| r.at("epoch").clone())
}

/// loop_episodes: one object per finding episode begun since `since` and seen on two samples or
/// more (one is noise, as fleet-lead reads it), report class left out: when it reached class
/// human, its responses, minutes from the episode to its first response that is not a page,
/// whether it still fires, and dark. A response whose fact is no string fails it, as jq's
/// `from_entries` did.
pub fn loop_episodes(
    findings: &[Value],
    responses: &[Value],
    t: i64,
    since: i64,
    l: &Limits,
) -> Result<Vec<Value>, String> {
    let tf = t as f64;
    let mut resp: HashMap<&str, Vec<&Value>> = HashMap::new();
    for r in responses
        .iter()
        .filter(|r| vs_num(r.at("epoch"), tf).is_le())
    {
        let fact = r
            .at("fact")
            .as_str()
            .ok_or("responses: a response names no fact")?;
        resp.entry(fact).or_default().push(r);
    }
    let mut eps: Vec<&Value> = findings
        .iter()
        .filter(|f| {
            f.at("decision_class").as_str() != Some("report")
                && vs_num(f.at("episode"), since as f64).is_ge()
                && vs_num(f.at("epoch"), tf).is_le()
        })
        .collect();
    eps.sort_by(|a, b| json::cmp(a.at("fact"), b.at("fact")));
    let mut out = Vec::new();
    for g in eps
        .chunk_by(|a, b| a.at("fact") == b.at("fact"))
        .filter(|g| g.len() > 1)
    {
        out.push(episode(g, resp.get(g[0].at("fact").text().as_str()), tf, l));
    }
    Ok(out)
}

/// One episode's loop object from its rows `g` and the responses to its fact.
fn episode(g: &[&Value], rs: Option<&Vec<&Value>>, t: f64, l: &Limits) -> Value {
    let mut rs: Vec<&Value> = rs.cloned().unwrap_or_default();
    let human = first_epoch(
        g.iter()
            .copied()
            .filter(|r| r.at("decision_class").as_str() == Some("human")),
    );
    let acted = first_epoch(
        rs.iter()
            .copied()
            .filter(|r| r.at("action").as_str() != Some("paged")),
    );
    // Iterator::max_by keeps the last of equal maxima, as jq's does
    let last = g
        .iter()
        .max_by(|a, b| json::cmp(a.at("epoch"), b.at("epoch")))
        .map_or(Value::Null, |r| r.at("epoch").clone());
    rs.sort_by(|a, b| json::cmp(a.at("epoch"), b.at("epoch")));
    let first = g[0];
    let first_min = match (num_of(&acted), num_of(first.at("episode"))) {
        (Some(a), Some(e)) => Value::Num(((a - e) / 60.0).round()),
        _ => Value::Null,
    };
    let dark = human != Value::Null && acted == Value::Null;
    let open = num_of(&last).is_some_and(|e| t - e <= l.clear_s());
    Value::obj(vec![
        ("fact", first.at("fact").clone()),
        ("rule", first.at("rule").clone()),
        ("scope", first.at("scope").clone()),
        ("episode", first.at("episode").clone()),
        ("last", last),
        ("open", Value::Bool(open)),
        ("human_at", human),
        (
            "responses",
            Value::Arr(rs.iter().map(|r| r.at("action").clone()).collect()),
        ),
        ("first_response_min", first_min),
        ("dark", Value::Bool(dark)),
    ])
}

/// health_rows' join: `parts` (sentinel-manifest parts, one a line) and `tags` (`watch TAB part TAB
/// state` lines, the state already read STALE, UNKNOWN, TRIP/Q or PENDING by the bash) as `part TAB
/// verdict TAB watch=STATE, ...` per part in its order, the worst reading deciding (a STALE or UNKNOWN
/// reading counts as ERROR; a watch with no reading yet shows beside its part but does not cover it,
/// and one Sentinel has not had time to read, PENDING, makes it PENDING only when every watch of the
/// part is: an unread watch past its window outranks it, so it never hides a real gap), then `! TAB
/// watch TAB name` for a `flows:` name that is no part.
pub fn health_rows(parts: &str, tags: &str) -> String {
    const NAMES: [&str; 6] = ["PENDING", "UNCOVERED", "OK", "TRIP/Q", "TRIP", "ERROR"];
    let order: Vec<&str> = parts.split_terminator('\n').collect();
    let mut list: HashMap<&str, String> = HashMap::new();
    let mut worst: HashMap<&str, usize> = HashMap::new();
    let mut stale = Vec::new();
    for line in tags.split_terminator('\n') {
        let mut f = line.split('\t');
        let (w, p, s) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        if !order.contains(&p) {
            stale.push(format!("!\t{w}\t{p}"));
            continue;
        }
        let l = list.entry(p).or_default();
        *l += &format!("{}{w}={s}", if l.is_empty() { "" } else { ", " });
        let r = match s {
            "ERROR" | "STALE" | "UNKNOWN" => 5,
            "TRIP" => 4,
            "TRIP/Q" => 3,
            "OK" => 2,
            "PENDING" => 0,
            _ => 1,
        };
        let m = worst.entry(p).or_default();
        *m = (*m).max(r);
    }
    let mut out = String::new();
    for p in order.iter().filter(|p| !p.is_empty()) {
        let name = NAMES[worst.get(p).copied().unwrap_or(1)];
        out += &format!("{p}\t{name}\t{}\n", list.get(p).map_or("-", String::as_str));
    }
    stale.iter().for_each(|s| out += &format!("{s}\n"));
    out
}

/// health_rows' PENDING rule over its `tags` lines: a watch with no reading yet (`new`) is PENDING while
/// Sentinel's state is younger than that watch's stale window (watch::is_stale, the same rule as a
/// reading). The state began at the oldest `<watch>.since` in `state` of a watch these lines name (a
/// deleted watch's leftover file would pin it old); watch-companion-loop writes `.since` only on a state
/// change, so on a dir weeks old it is weeks old. A lease holder that starts on an empty dir reads every
/// watch once in name order: fleet-health-coverage ran 10 minutes into such a sweep and named 16 parts
/// with live watches unprobed (2026-12-17, ar-10182). watch-companion-loop writes `.since` beside every
/// reading, so with no `.since` and no reading in the lines the state has not begun: it began `now`.
pub fn pending_tags(tags: &str, watches: &str, state: &str, now: i64) -> String {
    let since = |w: &str| {
        crate::text::cat(format!("{state}/{w}.since")).and_then(|s| s.parse::<i64>().ok())
    };
    let lines: Vec<Vec<&str>> = tags
        .split_terminator('\n')
        .map(|l| l.split('\t').collect())
        .collect();
    let unread = lines.iter().all(|f| f.get(2) == Some(&"new"));
    let began = lines
        .iter()
        .filter_map(|f| since(f[0]))
        .min()
        .or(unread.then_some(now));
    let mut out = String::new();
    for f in &lines {
        let mut f = f.clone();
        let young = began.is_some_and(|b| {
            !watch::is_stale(&format!("{watches}/{}.yaml", f[0]), &b.to_string(), now)
        });
        if f.get(2) == Some(&"new") && young {
            f[2] = "PENDING";
        }
        out += &format!("{}\n", f.join("\t"));
    }
    out
}

/// `fleet-bench health --coverage` over health_rows' rows: each UNCOVERED part and each `flows:` name
/// that is no part (the watch trips on them), else one `unreadable:` line per PENDING part, which
/// watch-companion-loop reads as UNKNOWN: "not read yet" never hides a real gap.
pub fn health_coverage(rows: &str) -> String {
    let (mut gaps, mut wait) = (String::new(), String::new());
    for line in rows.split_terminator('\n') {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["!", w, name, ..] => gaps += &format!("stale flows name: {w} names {name}\n"),
            [part, "UNCOVERED", ..] => gaps += &format!("{part}\n"),
            [part, "PENDING", list, ..] => {
                wait += &format!(
                    "unreadable: {part}: no reading yet from {list} since Sentinel's state began\n"
                )
            }
            _ => {}
        }
    }
    if gaps.is_empty() {
        wait
    } else {
        gaps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
    }

    fn lim() -> Limits {
        Limits::parse(DEFAULTS).expect("the defaults parse")
    }

    fn rule_scopes(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{} {}", r.at("rule").text(), r.at("scope").text()))
            .collect()
    }

    #[test]
    fn tonum_reads_what_jq_tonumber_reads() {
        for (s, want) in [
            ("1", Some(1.0)),
            ("2.5", Some(2.5)),
            ("1e2", Some(100.0)),
            ("+1", Some(1.0)),
            (".5", Some(0.5)),
            ("", None),
            ("1 ", None),
            ("1e", None),
            ("0x10", None),
            ("nan", None),
            ("1e400", Some(f64::INFINITY)),
            ("-Infinity", Some(f64::NEG_INFINITY)),
            ("inf", Some(f64::INFINITY)),
            ("infx", None),
        ] {
            assert_eq!(tonum(s), want, "{s:?}");
        }
    }

    #[test]
    fn kpi_limits_lay_each_finding_line_that_is_a_number_over_the_defaults() {
        let kpi = "finding_clear_min=30\nfinding_demand_ratio=x\nfinding_a1=3\nfinding_=1\n\
                   finding_new=1\nother_bar=5\nfinding_human_after_min\nfinding_merge_ratio=0.25=9\n";
        let l = kpi_limits(kpi);
        assert_eq!(l.at("finding_clear_min"), &Value::Num(30.0));
        assert_eq!(l.at("finding_demand_ratio"), &Value::Num(0.7), "no number");
        assert_eq!(
            l.at("finding_merge_ratio"),
            &Value::Num(0.25),
            "a second = dropped"
        );
        assert_eq!(l.at("finding_new"), &Value::Num(1.0));
        assert_eq!(l.at("finding_human_after_min"), &Value::Num(60.0), "no =");
        for k in ["finding_a1", "finding_", "other_bar"] {
            assert_eq!(l.at(k), &Value::Null, "{k} is no finding bar");
        }
        let keys: Vec<&str> = entries(&l).iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys[8], "finding_clear_min",
            "an override keeps the default's place"
        );
        assert_eq!(
            keys[10], "finding_new",
            "a new bar comes after the defaults"
        );
        assert_eq!(kpi_limits("").to_json(), v(DEFAULTS).to_json());
        assert!(
            Limits::of(&kpi_limits("")).is_ok(),
            "the defaults hold every bar"
        );
        assert!(Limits::parse("{}").is_err(), "a missing bar fails");
    }

    #[test]
    fn facts_take_three_snapshots_and_average_live_sessions_per_project() {
        let progress = [
            v(r#"{"epoch":1799999400,"project":"a","bucket":"WORKING"}"#),
            v(r#"{"epoch":1799990000,"project":"a","bucket":"STALLED"}"#),
            v(r#"{"epoch":1799999400,"project":"b","bucket":"DONE"}"#),
            v(r#"{"epoch":1700000000,"project":"c","bucket":"WORKING"}"#),
        ];
        let none = || vec![Value::Null; 3];
        assert!(
            facts(T, vec![Value::Null; 2], "", ok(&[])).is_err(),
            "a missing snapshot"
        );
        let f = facts(T, none(), "!x\na\t1799990000\n", ok(&progress)).expect("facts");
        assert_eq!(f.at("prom").to_json(), "[null,null,null]");
        assert_eq!(f.at("unfetched").to_json(), r#"["x"]"#);
        assert_eq!(f.at("merges").to_json(), r#"{"a":[1799990000]}"#);
        let a = f.at("live").at("a");
        assert_eq!(a.at("avg_24h"), &Value::Num(2.0 * 600.0 / 86400.0));
        assert_eq!(
            a.at("avg_2h"),
            &Value::Num(600.0 / 7200.0),
            "the 10000s-old sample is outside 2h"
        );
        assert_eq!(
            f.at("live").at("b"),
            &Value::Null,
            "a DONE sample is not live"
        );
        assert!(facts(T, none(), "a\tnot-a-time\n", ok(&[])).is_err());
        assert!(facts(T, none(), "", ok(&[v("1")])).is_err());
        let nameless = v(r#"{"epoch":1799999400,"bucket":"WORKING"}"#);
        assert!(facts(T, none(), "", ok(&[nameless])).is_err());
    }

    fn ok(vs: &[Value]) -> Vec<Result<Value, String>> {
        vs.iter().cloned().map(Ok).collect()
    }

    /// Three snapshots with one host at `loads` over 16 cores, and every required series.
    fn snaps(loads: [f64; 3]) -> Value {
        let s = |x: f64| {
            format!(
                r#"{{"cc:host_load1":{{"h":{x}}},"cc:host_cores":{{"h":16}},"cc:host_cpu_busy_ratio":{{}},"cc:pool_waiting":{{}},"cc:pool_busy":{{}},"cc:pool_slots":{{}}}}"#
            )
        };
        v(&format!(
            "[{},{},{}]",
            s(loads[0]),
            s(loads[1]),
            s(loads[2])
        ))
    }

    #[test]
    fn rows_say_blind_for_what_they_cannot_read_and_fire_host_overload_on_3_samples() {
        let req = ["cc:host_load1", "cc:pool_slots", "cc:none"];
        let f = v(
            r#"{"t":1800000000,"prom":[null,null,null],"unfetched":["x"],"merges":{},"live":{}}"#,
        );
        let r = rows(&f, &lim(), &req);
        assert_eq!(rule_scopes(&r), ["blind merges:x", "blind prom"]);
        assert_eq!(r[1].at("decision_class").as_str(), Some("report"));
        let mut f = v(r#"{"t":1800000000,"unfetched":[],"merges":{},"live":{}}"#);
        f.put("prom", snaps([40.0, 33.0, 32.0]));
        let r = rows(&f, &lim(), &req);
        assert_eq!(rule_scopes(&r), ["blind prom:cc:none", "host-overload h"]);
        assert_eq!(
            r[1].at("conclusion").text(),
            "load 40 on 16 cores for 20m (2.5x)"
        );
        f.put("prom", snaps([40.0, 33.0, 31.0]));
        assert_eq!(
            rule_scopes(&rows(&f, &lim(), &req)),
            ["blind prom:cc:none"],
            "one sample under"
        );
    }

    /// ar-8796: arc-unity-test read 0/0 matching slots with 5 runner pods placed and 5 Pending.
    #[test]
    fn a_scale_set_with_pods_placed_or_pending_is_capacity_not_a_labels_fault() {
        let snap = |pods: u32, pending: u32| {
            v(&format!(
                r#"{{"cc:pool_waiting":{{"unity":3}},"cc:pool_oldest_wait_seconds":{{"unity":3960}},"cc:pool_slots":{{"unity":12}},"cc:pool_busy":{{"unity":5}},"cc:pool_match_slots":{{"unity":0}},"cc:pool_match_busy":{{"unity":0}},"cc:pool_match_runners":{{"unity":0}},"cc:pool_match_labels":{{"unity/arc-unity-test":1}},"cc:pool_match_sets":{{"unity/arc-unity-test":1}},"cc:pool_match_pods":{{"unity":{pods}}},"cc:pool_match_pending":{{"unity":{pending}}}}}"#
            ))
        };
        let one = |a: &Value| {
            let r = starved(a, &lim());
            assert_eq!(r.len(), 1, "{r:?}");
            (r[0].at("bind").text(), r[0].at("conclusion").text())
        };
        assert_eq!(
            one(&snap(5, 5)),
            ("capacity".into(), "oldest job waited 1h06m for arc-unity-test: 5 runner pods placed, 5 Pending for node room (cpu, memory or a tree): the nodes' capacity binds, not admission or labels".into())
        );
        assert_eq!(
            one(&snap(5, 0)).1,
            "oldest job waited 1h06m for arc-unity-test: 5 runner pods placed, none Pending: the nodes have room, so what keeps the rest of the jobs waiting (the set's maxRunners, its listener, pods still starting) is unread, not admission or labels"
        );
        let idle = one(&snap(0, 0));
        assert_eq!(idle.0, "labels", "no pod runs its jobs");
        assert_eq!(
            idle.1,
            "oldest job waited 1h06m for arc-unity-test: its scale set arc-unity-test started no pods, so its listener or admission binds, not capacity"
        );
        // Registered runners hold the labels (6 of 40 take jobs) beside a set's pod: admission.
        let parked = v(
            r#"{"cc:pool_waiting":{"unity":3},"cc:pool_oldest_wait_seconds":{"unity":3960},"cc:pool_slots":{"unity":12},"cc:pool_busy":{"unity":5},"cc:pool_match_slots":{"unity":6},"cc:pool_match_busy":{"unity":6},"cc:pool_match_runners":{"unity":40},"cc:pool_match_labels":{"unity/arc-unity-test":1},"cc:pool_match_sets":{"unity/arc-unity-test":1},"cc:pool_match_pods":{"unity":1},"cc:pool_match_pending":{"unity":0}}"#,
        );
        assert_eq!(
            one(&parked).0,
            "admission",
            "parked runners are not masked by a pod"
        );
    }

    #[test]
    fn stamp_keeps_an_episode_through_a_short_gap_and_hands_a_long_one_to_the_human() {
        let prior = [
            v(r#"{"epoch":1799999400,"rule":"starved","scope":"pool:a","episode":1799996000}"#),
            v(r#"{"epoch":1799990000,"rule":"starved","scope":"pool:b","episode":1799990000}"#),
            v(r#"{"epoch":1799999400,"rule":"starved","scope":"pool:c","episode":1799990000}"#),
        ];
        let row = |s: &str, bind: &str| {
            v(&format!(
                r#"{{"rule":"starved","scope":"{s}","decision_class":"shepherd","bind":"{bind}"}}"#
            ))
        };
        let r = stamp(
            vec![
                row("pool:a", "capacity"),
                row("pool:b", "capacity"),
                row("pool:c", "off"),
            ],
            &prior,
            T,
            &lim(),
        );
        let got: Vec<String> = r
            .iter()
            .map(|r| format!("{} {}", r.at("fact").text(), r.at("decision_class").text()))
            .collect();
        assert_eq!(
            got,
            [
                "starved pool:a @1799996000 human",
                "starved pool:b @1800000000 shepherd",
                "starved pool:c @1799990000 shepherd",
            ],
            "a: 4000s on, past the hour; b: last fired past the clear window; c: an off pool never pages"
        );
        assert_eq!(r[0].at("epoch"), &Value::Num(T as f64));
        assert_eq!(r[0].at("at").text(), clock::local_iso(T));
    }

    #[test]
    fn open_lists_the_newest_row_of_each_live_finding_worst_class_first() {
        let store = [
            v(
                r#"{"epoch":1799999000,"rule":"blind","scope":"prom","decision_class":"report","episode":1799990000}"#,
            ),
            v(
                r#"{"epoch":1799998000,"rule":"starved","scope":"pool:a","decision_class":"shepherd","episode":1799998000}"#,
            ),
            v(
                r#"{"epoch":1799999400,"rule":"starved","scope":"pool:a","decision_class":"human","episode":1799998000}"#,
            ),
            v(
                r#"{"epoch":1799990000,"rule":"starved","scope":"pool:old","decision_class":"human","episode":1799990000}"#,
            ),
            v(
                r#"{"epoch":1800000600,"rule":"starved","scope":"pool:later","decision_class":"human","episode":1800000600}"#,
            ),
        ];
        let r = open(&store, T, T, &lim());
        assert_eq!(rule_scopes(&r), ["starved pool:a", "blind prom"]);
        assert_eq!(
            r[0].at("decision_class").as_str(),
            Some("human"),
            "the newest row of pool:a"
        );
        let r = open(&store, T, 0, &lim());
        assert_eq!(rule_scopes(&r)[0], "blind sampler");
        assert_eq!(
            r[0].at("conclusion").text(),
            "no evaluation since ever, so this list is not current"
        );
        let r = open(&[], T, T - 3601, &lim());
        let want = format!(
            "no evaluation since {}, so this list is not current",
            clock::local_hm(T - 3601)
        );
        assert_eq!(r[0].at("conclusion").text(), want);
        assert!(
            open(&[], T, T - 3600, &lim()).is_empty(),
            "an hour is inside the clear window"
        );
    }

    #[test]
    fn a_loop_episode_that_reached_the_human_with_only_pages_is_dark() {
        let f = |e: i64, c: &str, s: &str| {
            v(&format!(
                r#"{{"epoch":{e},"rule":"starved","scope":"{s}","episode":1799990000,"decision_class":"{c}","fact":"starved {s} @1799990000"}}"#
            ))
        };
        let findings = [
            f(1799990000, "shepherd", "pool:a"),
            f(1799996000, "human", "pool:a"),
            f(1799990000, "shepherd", "pool:b"),
            f(1799999400, "human", "pool:b"),
            f(1799990000, "human", "pool:one"),
            f(1799990000, "report", "pool:r"),
            f(1799996000, "report", "pool:r"),
        ];
        let responses = [
            v(r#"{"epoch":1799997000,"fact":"starved pool:a @1799990000","action":"paged"}"#),
            v(r#"{"epoch":1799999000,"fact":"starved pool:b @1799990000","action":"filed-row"}"#),
            v(r#"{"epoch":1799998000,"fact":"starved pool:b @1799990000","action":"paged"}"#),
        ];
        let eps = loop_episodes(&findings, &responses, T, T - 86400, &lim()).expect("episodes");
        let got: Vec<String> = eps.iter().map(Value::to_json).collect();
        assert_eq!(
            got,
            [
                r#"{"fact":"starved pool:a @1799990000","rule":"starved","scope":"pool:a","episode":1799990000,"last":1799996000,"open":false,"human_at":1799996000,"responses":["paged"],"first_response_min":null,"dark":true}"#,
                r#"{"fact":"starved pool:b @1799990000","rule":"starved","scope":"pool:b","episode":1799990000,"last":1799999400,"open":true,"human_at":1799999400,"responses":["paged","filed-row"],"first_response_min":150,"dark":false}"#,
            ],
            "one sample is noise and a report never loops"
        );
        let bad = [v(r#"{"epoch":1799997000,"fact":1,"action":"paged"}"#)];
        assert!(loop_episodes(&findings, &bad, T, T - 86400, &lim()).is_err());
    }

    #[test]
    fn health_rows_join_parts_to_their_worst_reading_and_list_stale_names() {
        let parts = "A\nB\nC\nD\nE\nF\n";
        let tags = "w1\tA\tOK\nw2\tA\tTRIP\nw3\tB\tnew\nw4\tGhost\tOK\nw5\tC\tSTALE\nw6\tD\tTRIP/Q\nw7\tD\tOK\nw8\tF\tUNKNOWN\nw9\tF\tOK\n";
        assert_eq!(
            health_rows(parts, tags),
            "A\tTRIP\tw1=OK, w2=TRIP\nB\tUNCOVERED\tw3=new\nC\tERROR\tw5=STALE\nD\tTRIP/Q\tw6=TRIP/Q, w7=OK\nE\tUNCOVERED\t-\nF\tERROR\tw8=UNKNOWN, w9=OK\n!\tw4\tGhost\n"
        );
        assert_eq!(health_rows("A\n", ""), "A\tUNCOVERED\t-\n");
        // A watch Sentinel has not had time to read leaves its part PENDING, below any reading it has.
        // One unread watch past its window beside a pending one is a real gap: D reads UNCOVERED, either order.
        let tags = "w1\tA\tPENDING\nw2\tB\tPENDING\nw3\tB\tOK\nw4\tC\tPENDING\nw5\tC\tTRIP\nw6\tD\tnew\nw7\tD\tPENDING\nw8\tE\tPENDING\nw9\tE\tnew\n";
        assert_eq!(
            health_rows("A\nB\nC\nD\nE\nF\n", tags),
            "A\tPENDING\tw1=PENDING\nB\tOK\tw2=PENDING, w3=OK\nC\tTRIP\tw4=PENDING, w5=TRIP\nD\tUNCOVERED\tw6=new, w7=PENDING\nE\tUNCOVERED\tw8=PENDING, w9=new\nF\tUNCOVERED\t-\n"
        );
        let rows = "A\tPENDING\tw1=PENDING\nB\tOK\tw3=OK\n";
        assert_eq!(
            health_coverage(rows),
            "unreadable: A: no reading yet from w1=PENDING since Sentinel's state began\n"
        );
        // A real gap or a stale name trips, and a pending part does not hide it.
        let rows = format!("{rows}C\tUNCOVERED\t-\n!\tw9\tGhost\n");
        assert_eq!(
            health_coverage(&rows),
            "C\nstale flows name: w9 names Ghost\n"
        );
        assert_eq!(health_coverage("A\tOK\tw1=OK\n"), "");
    }

    #[test]
    fn pending_tags_reads_an_unread_watch_pending_only_inside_its_window_on_a_young_state() {
        use crate::test_util::{write, Scratch};
        let d = Scratch::new("pending-tags");
        let (w, st) = (d.0.join("watches"), d.0.join("state"));
        let (ws, ss) = (w.to_str().unwrap(), st.to_str().unwrap());
        write(&w.join("hourly.yaml"), "interval: 1h\n");
        write(&w.join("fast.yaml"), "interval: 5m\n");
        let now = 1_000_000;
        // Nothing read and no .since: the state begins now, so every watch is PENDING.
        assert_eq!(
            pending_tags("hourly\tA\tnew\nfast\tB\tnew\n", ws, ss, now),
            "hourly\tA\tPENDING\nfast\tB\tPENDING\n"
        );
        let tags = "hourly\tA\tnew\nfast\tB\tnew\nread\tC\tOK\n";
        // A reading with no .since is no start Sentinel wrote, so every `new` stands.
        assert_eq!(pending_tags(tags, ws, ss, now), tags);
        // The state began 20 minutes ago: inside the hourly watch's 3h window, past the 5m one's 15m.
        write(&st.join("read.since"), &(now - 1200).to_string());
        assert_eq!(
            pending_tags(tags, ws, ss, now),
            "hourly\tA\tPENDING\nfast\tB\tnew\nread\tC\tOK\n"
        );
        // A leftover .since of a watch no line names does not pin the start old.
        write(&st.join("retired.since"), &(now - 86_400 * 30).to_string());
        assert_eq!(
            pending_tags(tags, ws, ss, now),
            "hourly\tA\tPENDING\nfast\tB\tnew\nread\tC\tOK\n"
        );
        // A state a day old: nothing is pending.
        write(&st.join("fast.since"), &(now - 86_400).to_string());
        assert_eq!(pending_tags(tags, ws, ss, now), tags);
    }
}
