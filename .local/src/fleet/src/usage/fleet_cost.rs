//! `agent-usage fleet-cost [--days 1|--since T] [--before DATE] [--json]`: the one estimate of what
//! the whole fleet spent. Billed sessions keep their billed cost, the rest are priced from their
//! transcript tokens at per-token rates fitted to the billed ones, and every figure says which it is.
//! `burn` prices its report through [`price`] too.
//!
//! The rates: a least-squares fit, per model, of each billed session's dollars on its tokens by type
//! (Prometheus, the last `FIT_HOURS`), scored on held-out sessions. A model the window had too few
//! billed tokens to fit is priced at the rate the newest token snapshot fitted (`TOKENS_DIR`).
//! Calls a transcript never records (helper Haiku, compaction) show as billed sessions costing more
//! than their tokens price to; unbilled sessions get that share as its own `helper_usd` line.
//! Non-Claude harnesses come from their session outcomes, and the gateway's metered line is the
//! only API cash.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::hash::Hash;
use std::path::{Path, PathBuf};

use super::burn_report::grouped;
use super::burn_sources::{self as src, Item};
use super::requests::rounded;
use fleet_base::json::{self, Value};

const USAGE: &str = "fleet-cost [--days 1|--since T] [--before DATE] [--json]";
const TOKEN_TYPES: [&str; 4] = ["input", "output", "cache_read", "cache_write"];
const PROM_TOKEN_TYPES: [(&str, &str); 4] = [
    ("input", "input"),
    ("output", "output"),
    ("cacheRead", "cache_read"),
    ("cacheCreation", "cache_write"),
];
const PROM_COST: &str = "claude_code_cost_usage_USD_total";
const PROM_TOKENS: &str = "claude_code_token_usage_tokens_total";
/// The priced sessions the rates come from.
// mechanism: the fit's sample, a day of billed sessions; no operator picks it
const FIT_HOURS: f64 = 24.0;
/// Half are held out to score the fit.
// mechanism: the fewest sessions a held-out half can score
const FIT_MIN_SESSIONS: usize = 6;
// mechanism: below this many priced tokens a fit is noise
const FIT_MIN_MTOK: f64 = 5.0;
/// A fit that misses its held-out sessions by more prices nothing.
// limit(fact): a fit this far off is no fact about the price, and no work waits on it
const FIT_MAX_ERROR_PCT: f64 = 5.0;
/// opencode providers that reach the gateway.
const GATEWAY_PROVIDERS: [&str; 3] = ["litellm", "go", "gateway"];
/// An origin billed less than this says nothing about its helper share.
// mechanism: the smallest bill a helper share is read from
const HELPER_MIN_BILLED: f64 = 5.0;
/// An outcomes file older than the window this much holds no row a session booked from.
// mechanism: the oldest outcomes file a window's sessions can book from
const BASELINE_LOOKBACK: f64 = 35.0 * 86400.0;
/// How far back a session's pre-window total is looked for.
const PROM_LOOKBACK: &str = "7d";
/// Newest token snapshots read for carried rates; each one keeps the rows it carried.
// mechanism: two weeks of daily snapshots covers a model idle that long
const CARRY_SNAPSHOTS: usize = 14;
/// The one unfit reason a carried rate may fill in for.
const CARRY_UNFIT: &str = "too few priced tokens";
/// A guard on a hung store, not a tuning. measured: 0.7s max over two 7d-window VictoriaMetrics
/// reads (2026-12-15).
pub(super) const PROM_TIMEOUT: &str = "40";

/// A map in first-insertion order: the float sums and the first label seen follow it, so the
/// figures do not move with a hash seed.
struct Ordered<K, V> {
    at: HashMap<K, usize>,
    items: Vec<(K, V)>,
}

impl<K, V> Default for Ordered<K, V> {
    fn default() -> Self {
        Self {
            at: HashMap::new(),
            items: Vec::new(),
        }
    }
}

impl<K: Eq + Hash + Clone, V> Ordered<K, V> {
    fn get(&self, k: &K) -> Option<&V> {
        self.at.get(k).map(|&i| &self.items[i].1)
    }
    fn entry_or(&mut self, k: &K, new: impl FnOnce() -> V) -> &mut V {
        let i = match self.at.get(k) {
            Some(&i) => i,
            None => {
                self.items.push((k.clone(), new()));
                self.at.insert(k.clone(), self.items.len() - 1);
                self.items.len() - 1
            }
        };
        &mut self.items[i].1
    }
    /// A new key goes last; an existing one keeps its place and takes the value.
    fn insert(&mut self, k: K, v: V) {
        match self.at.get(&k) {
            Some(&i) => self.items[i].1 = v,
            None => {
                self.at.insert(k.clone(), self.items.len());
                self.items.push((k, v));
            }
        }
    }
    fn values(&self) -> impl Iterator<Item = &V> {
        self.items.iter().map(|(_, v)| v)
    }
}

impl<K: Eq + Hash + Clone, V: Default> Ordered<K, V> {
    fn entry(&mut self, k: &K) -> &mut V {
        self.entry_or(k, V::default)
    }
}

/// Python's truth, which the outcomes and registry rows were written to be read by.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::Num(n) | Value::Lit(n, _) => *n != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::Arr(a) => !a.is_empty(),
        Value::Obj(o) => !o.is_empty(),
        Value::Bool(true) => true,
    }
}

fn label<'a>(sample: &'a Value, key: &str) -> Option<&'a str> {
    sample.at("metric").at(key).as_str()
}

/// A sample's value: Prometheus writes it as a string.
fn value(sample: &Value) -> f64 {
    match sample.at("value").items().get(1) {
        Some(Value::Str(s)) => s.parse().unwrap_or(0.0),
        Some(v) => v.f(),
        None => 0.0,
    }
}

/// A model name without a trailing `[...]` tag; none is `?`.
fn clean_model(m: Option<&str>) -> String {
    let m = m.filter(|m| !m.is_empty()).unwrap_or("?");
    match m.find('[') {
        Some(i) if m.ends_with(']') => m[..i].to_string(),
        _ => m.to_string(),
    }
}

/// The last path part of a directory, as `basename(cwd.rstrip("/"))`.
fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The Claude login a transcript path is under: `/.claude-personal/projects/...` -> `claude-personal`.
fn login(transcript: &str) -> Option<&str> {
    transcript.match_indices("/.").find_map(|(i, _)| {
        let rest = &transcript[i + 2..];
        let name = &rest[..rest.find('/')?];
        (name.starts_with("claude") && rest[name.len()..].starts_with("/projects/")).then_some(name)
    })
}

/// Prometheus, or VictoriaMetrics for a window older than Prometheus's history.
#[derive(Default)]
struct Prom {
    from: Option<f64>,
}

impl Prom {
    /// One instant query at `at`, for a window starting at `since`: one starting inside Prometheus's
    /// history (about a week) reads Prometheus, which every fleet host reaches; an older one reads
    /// VictoriaMetrics (two years). Either store down is an error, never the other.
    fn query(&mut self, query: &str, at: f64, since: f64) -> Result<Vec<Value>, String> {
        let from = match self.from {
            Some(f) => f,
            None => {
                let r = read(
                    false,
                    "min(prometheus_tsdb_lowest_timestamp_seconds)",
                    fleet_base::clock::now_f64(),
                )?;
                let f = r
                    .first()
                    .and_then(|s| match s.at("value").items().get(1) {
                        Some(Value::Str(t)) => t.parse::<f64>().ok(),
                        _ => None,
                    })
                    .ok_or("Prometheus did not answer: its history start")?;
                *self.from.insert(f)
            }
        };
        read(since < from, query, at)
    }
}

fn read(vm: bool, query: &str, at: f64) -> Result<Vec<Value>, String> {
    let t = (at as i64).to_string();
    let body = if vm {
        agent_core::prom::vm_for(query, Some(&t), PROM_TIMEOUT)
    } else {
        agent_core::prom::q_for(query, Some(&t), PROM_TIMEOUT)
    };
    body.ok()
        .and_then(|b| json::parse(&b))
        .and_then(|v| match v.at("data").at("result") {
            Value::Arr(a) => Some(a.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            let name = if vm { "VictoriaMetrics" } else { "Prometheus" };
            format!("{name} did not answer: {}", json::head(query, 60))
        })
}

type Tokens = [f64; 4];
type Samples = Ordered<String, Vec<(String, Tokens, f64)>>;

/// Least squares over (x, y) with no negative rate: drop the most negative column and re-solve.
fn solve(rows: &[(Tokens, f64)]) -> Option<Tokens> {
    let mut active: Vec<usize> = (0..4)
        .filter(|&i| rows.iter().any(|(x, _)| x[i] != 0.0))
        .collect();
    while !active.is_empty() {
        let n = active.len();
        let mut m: Vec<Vec<f64>> = active
            .iter()
            .map(|&i| {
                let mut row: Vec<f64> = active
                    .iter()
                    .map(|&j| rows.iter().map(|(x, _)| x[i] * x[j]).sum())
                    .collect();
                row.push(rows.iter().map(|(x, y)| x[i] * y).sum());
                row
            })
            .collect();
        for c in 0..n {
            let mut piv = c;
            for r in c + 1..n {
                if m[r][c].abs() > m[piv][c].abs() {
                    piv = r;
                }
            }
            if m[piv][c].abs() < 1e-9 {
                return None;
            }
            m.swap(c, piv);
            let pivot = m[c].clone();
            for (r, row) in m.iter_mut().enumerate() {
                if r != c {
                    let f = row[c] / pivot[c];
                    for (a, b) in row.iter_mut().zip(&pivot) {
                        *a -= f * b;
                    }
                }
            }
        }
        let sol: Vec<f64> = (0..n).map(|i| m[i][n] / m[i][i]).collect();
        let min = sol.iter().copied().fold(f64::INFINITY, f64::min);
        if min >= 0.0 {
            let mut rates = [0.0; 4];
            for (&i, &v) in active.iter().zip(&sol) {
                rates[i] = v;
            }
            return Some(rates);
        }
        let worst = sol.iter().position(|&v| v == min)?;
        active.remove(worst);
    }
    None
}

fn priced(rates: &Tokens, x: &Tokens) -> f64 {
    rates.iter().zip(x).map(|(r, v)| r * v).sum()
}

/// {model: [(session, Mtok by type, usd)]} -> ({model: rate row}, {model: why it has none}).
fn fit_rates(samples: Samples) -> (Ordered<String, Value>, HashMap<String, String>) {
    let mut rates = Ordered::default();
    let mut unfit = HashMap::new();
    for (model, mut rows) in samples.items {
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| {
                    a.1.iter()
                        .zip(&b.1)
                        .map(|(x, y)| x.total_cmp(y))
                        .find(|o| o.is_ne())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.2.total_cmp(&b.2))
        });
        let pairs: Vec<(Tokens, f64)> = rows.into_iter().map(|(_, x, y)| (x, y)).collect();
        let mtok: f64 = pairs.iter().map(|(x, _)| x.iter().sum::<f64>()).sum();
        if pairs.len() < FIT_MIN_SESSIONS || mtok < FIT_MIN_MTOK {
            unfit.insert(model, CARRY_UNFIT.to_string());
            continue;
        }
        let train: Vec<_> = pairs.iter().step_by(2).copied().collect();
        let held: Vec<_> = pairs.iter().skip(1).step_by(2).copied().collect();
        let spent: f64 = held.iter().map(|(_, y)| y).sum();
        let err = solve(&train).filter(|_| spent > 0.0).map(|trial| {
            (held.iter().map(|(x, _)| priced(&trial, x)).sum::<f64>() - spent).abs() / spent * 100.0
        });
        let Some((err, fit)) = err
            .filter(|e| *e <= FIT_MAX_ERROR_PCT)
            .and_then(|e| Some((e, solve(&pairs)?)))
        else {
            unfit.insert(model, "the fit missed its held-out sessions".into());
            continue;
        };
        // no rate for a type is unknown, and would price that type at $0
        if let Some(i) = fit.iter().position(|&v| v <= 0.0) {
            unfit.insert(model, format!("no billed {} tokens to fit", TOKEN_TYPES[i]));
            continue;
        }
        let mut row: Vec<(&str, Value)> = TOKEN_TYPES
            .iter()
            .zip(fit)
            .map(|(t, v)| (*t, rounded(v, 4)))
            .collect();
        row.push(("sessions", json::count(pairs.len())));
        row.push(("fit_error_pct", rounded(err, 2)));
        rates.insert(model, Value::obj(row));
    }
    (rates, unfit)
}

/// {model: rate row plus `from`, the day it was fitted} from the newest token snapshot that fitted
/// each model. A per-token price belongs to the model, not the day, so a window with too few billed
/// sessions to fit is priced at the last fitted rate instead of not at all.
fn carried_rates(dir: &Path) -> Ordered<String, Value> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            let b = n.as_bytes();
            b.len() == 15 && b[0] != b'.' && b[4] == b'-' && b[7] == b'-' && n.ends_with(".json")
        })
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    let mut out = Ordered::default();
    for name in names.iter().take(CARRY_SNAPSHOTS) {
        let Some(doc) = std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|t| json::parse(&t))
        else {
            continue;
        };
        let Value::Obj(rates) = doc.at("fleet_cost").at("rates") else {
            continue;
        };
        for (model, row) in rates {
            let whole = matches!(row, Value::Obj(_))
                && TOKEN_TYPES.iter().all(|t| row.at(t).as_f64().is_some());
            if !whole || out.get(model).is_some() {
                continue;
            }
            // a row carried into that snapshot keeps the day it was fitted
            let mut row = row.clone();
            if !truthy(row.at("from")) {
                row.put("from", json::text(&name[..10]));
            }
            out.insert(model.clone(), row);
        }
    }
    out
}

/// What the rates are fitted to: each billed session's cost and tokens by model.
fn price_samples(prom: &mut Prom, at: f64) -> Result<Samples, String> {
    let since = at - FIT_HOURS * 3600.0;
    let q = |by: &str, metric: &str| {
        format!("sum by (session_id, model{by})(max_over_time({metric}[{FIT_HOURS}h]))")
    };
    let key = |s: &Value| {
        (
            label(s, "session_id").unwrap_or("").to_string(),
            clean_model(label(s, "model")),
        )
    };
    let mut cost: Ordered<(String, String), f64> = Ordered::default();
    for s in prom.query(&q("", PROM_COST), at, since)? {
        cost.insert(key(&s), value(&s));
    }
    let mut toks: Ordered<(String, String), Tokens> = Ordered::default();
    for s in prom.query(&q(", type", PROM_TOKENS), at, since)? {
        let kind = PROM_TOKEN_TYPES
            .iter()
            .find(|(p, _)| Some(*p) == label(&s, "type"));
        if let Some((_, kind)) = kind {
            let i = TOKEN_TYPES.iter().position(|t| t == kind).unwrap_or(0);
            toks.entry(&key(&s))[i] += value(&s) / 1e6;
        }
    }
    let mut out = Samples::default();
    for ((sid, model), usd) in cost.items {
        if let Some(t) = toks
            .get(&(sid.clone(), model.clone()))
            .filter(|_| usd > 0.0)
        {
            out.entry(&model).push((sid, *t, usd));
        }
    }
    Ok(out)
}

type Measured = Ordered<(String, String), (f64, Option<String>)>;

/// {(session, model): (usd spent inside the window, runner label)}. A counter's window maximum less
/// its last value before the window: `increase` loses the first sample of a short session.
fn measured_in_window(prom: &mut Prom, start: f64, end: f64) -> Result<Measured, String> {
    let secs = (end - start) as i64;
    let key = |s: &Value| {
        (
            label(s, "session_id").unwrap_or("").to_string(),
            clean_model(label(s, "model")),
        )
    };
    let now = prom.query(
        &format!(
            "sum by (session_id, model, agentctl_runner)(max_over_time({PROM_COST}[{secs}s]))"
        ),
        end,
        start,
    )?;
    let mut before: HashMap<(String, String), f64> = HashMap::new();
    for s in prom.query(
        &format!(
            "sum by (session_id, model)(max_over_time({PROM_COST}[{PROM_LOOKBACK}] offset {secs}s))"
        ),
        end,
        start,
    )? {
        before.insert(key(&s), value(&s));
    }
    let mut out = Measured::default();
    // one session can carry several runner labels; what came before comes off once
    for s in &now {
        let (usd, runner) = out.entry(&key(s));
        *usd += value(s);
        if runner.is_none() {
            *runner = label(s, "agentctl_runner")
                .filter(|r| !r.is_empty())
                .map(String::from);
        }
    }
    for (k, (usd, _)) in out.items.iter_mut() {
        *usd = (*usd - before.get(k).copied().unwrap_or(0.0)).max(0.0);
    }
    Ok(out)
}

/// {session: (runner, account)} from agentctl's call records, the newest of a session's winning.
fn runner_calls(dir: &Path) -> HashMap<String, (Option<String>, String)> {
    let (text, why) = crate::rotated::text(&dir.join("calls.jsonl"));
    if let Some(why) = why {
        eprintln!(
            "fleet-cost: the call log does not read whole, so a session may lack its runner: {why}"
        );
    }
    let mut out = HashMap::new();
    for r in text.lines().filter_map(json::parse) {
        let Some(sid) = r.at("session_id").as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let agent = r
            .at("agent")
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let account = base(src::text(r.at("account")))
            .trim_start_matches('.')
            .to_string();
        out.insert(sid.to_string(), (agent, account));
    }
    out
}

/// One by_session row: what one session cost in the window, on which models, and who it was.
struct Row {
    sid: Value,
    measured: f64,
    estimated: f64,
    origin: String,
    harness: Value,
    agent: Value,
    account: Value,
    project: Value,
    title: Value,
    item: Value,
    models: Vec<(String, f64)>,
    tokens: Value,
    /// a non-Claude harness's row names its provider
    provider: Value,
}

impl Row {
    fn usd(&self) -> f64 {
        self.measured + self.estimated
    }
    fn value(&self) -> Value {
        let mut models: Vec<_> = self.models.iter().filter(|(_, v)| *v > 0.0).collect();
        models.sort_by(|a, b| a.0.cmp(&b.0));
        let mut row = vec![
            ("sid", self.sid.clone()),
            ("usd", rounded(self.usd(), 3)),
            ("measured", rounded(self.measured, 3)),
            ("estimated", rounded(self.estimated, 3)),
            ("origin", json::text(&self.origin)),
            ("harness", self.harness.clone()),
            ("agent", self.agent.clone()),
            ("account", self.account.clone()),
            ("project", self.project.clone()),
            ("title", self.title.clone()),
            ("item", self.item.clone()),
            (
                "models",
                Value::Obj(
                    models
                        .into_iter()
                        .map(|(m, v)| (m.clone(), rounded(*v, 3)))
                        .collect(),
                ),
            ),
            ("tokens", self.tokens.clone()),
        ];
        if truthy(&self.provider) {
            row.push(("provider", self.provider.clone()));
        }
        Value::obj(row)
    }
}

/// An outcomes row's dollars by model: its own split, else its whole cost on its models joined
/// (`a+b`), since there is nothing to split them by. A `<synthetic>` or other `<...>` name is no
/// model. Only `usd` of the row's cost is booked, split in the row's proportions.
fn outcome_models(r: &Value, usd: f64) -> Vec<(String, f64)> {
    let real = |m: &str| !m.is_empty() && !m.starts_with('<');
    let mut split: Vec<(String, f64)> = r
        .at("cost_by_model")
        .entries()
        .iter()
        .filter(|(m, v)| real(m) && v.f() > 0.0)
        .map(|(m, v)| (m.clone(), v.f()))
        .collect();
    if split.is_empty() {
        let names: BTreeSet<&str> = r
            .at("models")
            .items()
            .iter()
            .filter_map(Value::as_str)
            .filter(|m| real(m))
            .collect();
        if !names.is_empty() {
            let names: Vec<&str> = names.into_iter().collect();
            split.push((names.join("+"), r.at("cost_usd").f()));
        }
    }
    let whole: f64 = split.iter().map(|(_, v)| v).sum();
    split
        .into_iter()
        .map(|(m, v)| (m, v * usd / whole))
        .collect()
}

#[derive(Default)]
struct Harness {
    usd: f64,
    sessions: usize,
    priced: usize,
    sources: BTreeSet<String>,
}

/// Each non-Claude, non-gateway session's newest outcomes row before `end`: (those in the window,
/// those before it).
fn latest_rows(
    files: &[PathBuf],
    start: f64,
    end: f64,
) -> (Ordered<String, Value>, Ordered<String, Value>) {
    let mut newest: Ordered<String, Value> = Ordered::default();
    let mut before: Ordered<String, Value> = Ordered::default();
    for f in files {
        for r in src::lines(f) {
            let at = r.at("updated_epoch").f();
            let harness = src::text(r.at("harness"));
            let gateway = GATEWAY_PROVIDERS.contains(&src::text(r.at("provider")));
            if harness.is_empty() || harness.starts_with("claude") || gateway || at >= end {
                continue;
            }
            let seen = if at >= start {
                &mut newest
            } else {
                &mut before
            };
            let sid = r.at("session_id").to_json();
            if seen
                .get(&sid)
                .is_none_or(|old| at >= old.at("updated_epoch").f())
            {
                seen.insert(sid, r);
            }
        }
    }
    (newest, before)
}

/// A harness session's row: `d` dollars, estimated, and the tokens since its row `was` before the
/// window.
fn harness_row(r: &Value, was: Option<&Value>, harness: &str, d: f64) -> Row {
    Row {
        sid: r.at("session_id").clone(),
        measured: 0.0,
        estimated: d,
        origin: if truthy(r.at("runner")) {
            "runner"
        } else {
            "interactive"
        }
        .into(),
        harness: json::text(harness),
        agent: r.at("agent").clone(),
        account: Value::Null,
        project: r.at("project").clone(),
        title: r.at("title").clone(),
        item: Value::Null,
        models: outcome_models(r, d),
        tokens: match r.at("tokens_total") {
            Value::Null => Value::Null,
            t => Value::Num((t.f() - was.map_or(0.0, |b| b.at("tokens_total").f())).max(0.0)),
        },
        provider: r.at("provider").clone(),
    }
}

/// Every non-Claude harness from its session outcomes, tagged by its price source. An outcomes row
/// is its session's running total, so a session books what it spent in [start, end): its newest row
/// in the window less its newest row before it, never the whole total again on each day it updates.
/// Sessions that went through the gateway are left out: its metered line already has their dollars.
/// A session with tokens and no price gets no row (never a $0 one) and is listed as unpriced instead;
/// a session with no new spend gets no row either. A session's per-model split is the row's
/// proportions scaled to the delta: approximate when the delta went to a model the earlier rows did
/// not. A baseline is read from files up to BASELINE_LOOKBACK old.
fn other_harnesses(
    start: f64,
    end: f64,
    root: &Path,
) -> (Ordered<String, Harness>, Vec<Row>, Vec<Value>) {
    let files = super::jsonl_under(root, |_| true, |m| m >= start - BASELINE_LOOKBACK);
    let (newest, before) = latest_rows(&files, start, end);
    let mut out: Ordered<String, Harness> = Ordered::default();
    let (mut rows, mut unpriced) = (Vec::new(), Vec::new());
    for (key, r) in &newest.items {
        let was = before.get(key);
        let base = was.map_or(0.0, |b| b.at("cost_usd").f());
        let delta = r.at("cost_usd").as_f64().map(|c| (c - base).max(0.0));
        // priced before the window and no new spend (or no price now): booked already
        if base > 0.0 && delta.is_none_or(|d| d == 0.0) {
            continue;
        }
        let harness = src::text(r.at("harness")).to_string();
        let b = out.entry(&harness);
        b.sessions += 1;
        if let Some(d) = delta {
            b.usd += d;
            b.priced += 1;
            let source = src::text(r.at("cost_src"));
            b.sources
                .insert(if source.is_empty() { "harness" } else { source }.into());
        }
        let sid = r.at("session_id");
        let total = r.at("tokens_total");
        if truthy(sid) && delta.unwrap_or(0.0) > 0.0 {
            // priced from a table or the harness's own sum: estimated, as in total
            let d = delta.unwrap_or(0.0);
            rows.push(harness_row(r, was, &harness, d));
        } else if truthy(sid) && base <= 0.0 && r.at("cost_usd").f() <= 0.0 && total.f() > 0.0 {
            unpriced.push(Value::obj(vec![
                ("sid", sid.clone()),
                ("harness", json::text(&harness)),
                ("provider", r.at("provider").clone()),
                ("tokens", total.clone()),
            ]));
        }
    }
    (out, rows, unpriced)
}

#[derive(Default)]
struct Session {
    measured: f64,
    estimated: f64,
    priced: f64,
    /// a model it used has no rate
    partial: bool,
    runner: Option<String>,
    models: Ordered<String, f64>,
    tokens: f64,
}

#[derive(Default)]
struct Bucket {
    measured: f64,
    estimated: f64,
    sessions: usize,
    sessions_measured: usize,
    tokens: f64,
}

impl Bucket {
    fn add(&mut self, measured: f64, estimated: f64) {
        self.measured += measured;
        self.estimated += estimated;
        self.sessions += 1;
        self.sessions_measured += usize::from(measured > 0.0);
    }
}

/// A cut's rows, dearest first, each to the cent.
fn cut_rows(cut: &Ordered<String, Bucket>, tokens: bool) -> Value {
    let mut rows: Vec<(&String, f64, &Bucket)> = cut
        .items
        .iter()
        .map(|(k, b)| (k, rounded(b.measured + b.estimated, 2).f(), b))
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    Value::Obj(
        rows.into_iter()
            .map(|(k, _, b)| {
                let mut row = vec![
                    ("usd", rounded(b.measured + b.estimated, 2)),
                    ("measured", rounded(b.measured, 2)),
                    ("estimated", rounded(b.estimated, 2)),
                    ("sessions", json::count(b.sessions)),
                    ("sessions_measured", json::count(b.sessions_measured)),
                ];
                if tokens {
                    row.push(("tokens", Value::Num(b.tokens)));
                }
                (k.clone(), Value::obj(row))
            })
            .collect(),
    )
}

/// The rates a window prices with: the fitted ones, then each carried one the window could not fit.
struct Rates {
    fitted: Ordered<String, Value>,
    carried: Ordered<String, Value>,
    unfit: HashMap<String, String>,
    all: Ordered<String, Value>,
}

impl Rates {
    fn read(prom: &mut Prom, end: f64) -> Result<Rates, String> {
        let (fitted, unfit) = fit_rates(price_samples(prom, end)?);
        // only a model the window had too little to fit is carried; a fit tried and rejected stays unpriced
        let mut carried = carried_rates(&agent_core::store::env_dir("TOKENS_DIR", "token-usage"));
        carried.items.retain(|(m, _)| {
            fitted.get(m).is_none() && unfit.get(m).is_none_or(|u| u == CARRY_UNFIT)
        });
        let mut all = Ordered::default();
        for (m, r) in fitted.items.iter().chain(&carried.items) {
            all.insert(m.clone(), r.clone());
        }
        Ok(Rates {
            fitted,
            carried,
            unfit,
            all,
        })
    }

    /// `tokens` (a {type: n} row) at `model`'s rate, None when it has none.
    fn usd(&self, model: &str, tokens: &Value) -> Option<f64> {
        let r = self.all.get(&model.to_string())?;
        Some(
            TOKEN_TYPES
                .iter()
                .map(|k| r.at(k).f() * tokens.at(k).f() / 1e6)
                .sum(),
        )
    }
}

/// The models the gateway bills: a name the direct bills also fit is direct traffic, whatever the
/// gateway calls its own routes.
fn gateway_models(
    prom: &mut Prom,
    end: f64,
    fitted: &Ordered<String, Value>,
) -> Result<BTreeSet<String>, String> {
    Ok(prom
        .query("sum by (model)(litellm_spend_metric_total)", end, end)?
        .iter()
        .filter_map(|s| label(s, "model"))
        .filter(|m| fitted.get(&m.to_string()).is_none())
        .map(String::from)
        .collect())
}

/// The Claude sessions of the window: billed dollars from the bills, estimated ones from the
/// transcript tokens of the sessions with no bill.
#[derive(Default)]
struct Tally {
    sess: Ordered<String, Session>,
    by_model: Ordered<String, Bucket>,
    unpriced: Ordered<String, (f64, BTreeSet<String>)>,
    gateway_sessions: BTreeSet<String>,
    tokens_all: f64,
    tokens_est: f64,
}

impl Tally {
    fn billed(&mut self, measured: &Measured, gateway: &BTreeSet<String>) {
        for ((sid, model), (usd, runner)) in &measured.items {
            if *usd > 0.0 && !gateway.contains(model) {
                let s = self.sess.entry(sid);
                s.measured += usd;
                *s.models.entry(model) += usd;
                if s.runner.is_none() {
                    s.runner.clone_from(runner);
                }
                self.by_model.entry(model).measured += usd;
            }
        }
    }

    fn tokens(&mut self, acc: &Value, rates: &Rates, gateway: &BTreeSet<String>) {
        let mut tok: Ordered<(String, String), &Value> = Ordered::default();
        for t in acc.at("tok").items() {
            if let [sid, model, counts, ..] = t.items() {
                tok.insert((sid.text(), src::text(model).to_string()), counts);
            }
        }
        for ((sid, raw), t) in &tok.items {
            let model = clean_model(Some(raw));
            let n: f64 = TOKEN_TYPES.iter().map(|k| t.at(k).f()).sum();
            self.tokens_all += n;
            let s = self.sess.entry(sid);
            if gateway.contains(&model) {
                // metered: its dollars are the gateway line
                self.gateway_sessions.insert(sid.clone());
                continue;
            }
            let usd = rates.usd(&model, t);
            s.priced += usd.unwrap_or(0.0);
            s.partial |= usd.is_none();
            s.tokens += n;
            if s.measured > 0.0 {
                continue;
            }
            self.tokens_est += n;
            match usd {
                None => {
                    let u = self.unpriced.entry(&model);
                    u.0 += n;
                    u.1.insert(sid.clone());
                }
                Some(usd) => {
                    s.estimated += usd;
                    *s.models.entry(&model) += usd;
                    self.by_model.entry(&model).estimated += usd;
                }
            }
        }
    }
}

/// What names a session: its runner's call records, the queue items, the shepherd's passes and
/// the session registry.
struct Lookup {
    calls: HashMap<String, (Option<String>, String)>,
    items: Vec<Item>,
    passes: BTreeSet<String>,
    registry: HashMap<String, Value>,
}

impl Lookup {
    fn read() -> Lookup {
        let mut registry = HashMap::new();
        for last in src::registry_files(&agent_core::store::env_dir("SESS_ROOT", "sessions")) {
            registry.extend(last);
        }
        Lookup {
            calls: runner_calls(&agent_core::paths::state_dir(
                "AGENTCTL_STATE_DIR",
                "agentctl",
            )),
            items: src::items(&agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue")),
            passes: src::passes(&agent_core::store::env_dir(
                "FLEET_SHEPHERD_DIR",
                "shepherd",
            )),
            registry,
        }
    }
}

/// The cuts of the Claude sessions, their rows, and per origin the billed dollars and what their
/// tokens price to, for the helper share.
#[derive(Default)]
struct Cuts {
    by_origin: Ordered<String, Bucket>,
    by_runner: Ordered<String, Bucket>,
    by_account: Ordered<String, Bucket>,
    by_session: Vec<Row>,
    billed: Ordered<String, f64>,
    priced_by: Ordered<String, f64>,
}

/// One session's origin, the item it ran for, its runner name and its account.
fn attribution<'a>(
    sid: &str,
    s: &Session,
    meta: &Value,
    look: &'a Lookup,
) -> (String, Option<&'a Item>, String, String) {
    let named = look
        .items
        .iter()
        .any(|i| i.sessions.iter().any(|x| x == sid));
    let (origin, it) = if meta.get(sid).is_some() || named {
        src::origin(sid, meta, &look.items, &look.passes)
    } else {
        (
            if s.runner.is_some() {
                "runner"
            } else {
                "interactive"
            }
            .to_string(),
            None,
        )
    };
    let call = look.calls.get(sid);
    let name = if look.passes.contains(sid) {
        "shepherd".to_string()
    } else {
        call.and_then(|c| c.0.clone())
            .or_else(|| s.runner.clone())
            .unwrap_or_else(|| "unattributed".into())
    };
    let reg = look.registry.get(sid).unwrap_or(&Value::Null);
    let account = login(src::text(reg.at("transcript")))
        .map(String::from)
        .or_else(|| call.map(|c| c.1.clone()).filter(|a| !a.is_empty()))
        .unwrap_or_else(|| "unknown".into());
    (origin, it, name, account)
}

fn cuts(tally: &Tally, meta: &Value, look: &Lookup) -> Cuts {
    let mut c = Cuts::default();
    let no_item = Item::default();
    for (sid, s) in &tally.sess.items {
        let (origin, it, name, account) = attribution(sid, s, meta, look);
        let attended = matches!(origin.as_str(), "runner" | "shepherd");
        c.by_origin.entry(&origin).add(s.measured, s.estimated);
        c.by_account.entry(&account).add(s.measured, s.estimated);
        if attended {
            c.by_runner.entry(&name).add(s.measured, s.estimated);
        }
        // a session that cost nothing has no row, never a $0 one
        if s.measured + s.estimated > 0.0 {
            let i = it.unwrap_or(&no_item);
            let cwd = meta.at(sid).items().get(1).map_or("", src::text);
            let agent = if attended {
                name
            } else if !i.tmux.is_empty() {
                i.tmux.clone()
            } else {
                base(cwd).to_string()
            };
            let reg = look.registry.get(sid).unwrap_or(&Value::Null);
            let harness = reg.at("harness");
            c.by_session.push(Row {
                sid: json::text(sid),
                measured: s.measured,
                estimated: s.estimated,
                origin: origin.clone(),
                harness: if truthy(harness) {
                    harness.clone()
                } else {
                    json::text("claude")
                },
                agent: json::str_or_null(&agent),
                account: json::text(&account),
                project: if i.project.is_empty() {
                    reg.at("project").clone()
                } else {
                    json::text(&i.project)
                },
                title: reg.at("title").clone(),
                item: it.map_or(Value::Null, |i| json::text(&i.slug)),
                models: s.models.items.clone(),
                tokens: Value::Num(s.tokens),
                provider: Value::Null,
            });
        }
        if s.measured > 0.0 && s.priced > 0.0 && !s.partial {
            *c.billed.entry(&origin) += s.measured;
            *c.priced_by.entry(&origin) += s.priced;
        }
    }
    c
}

/// Calls a transcript never records (helper Haiku, compaction) show as billed sessions costing
/// more than their transcript tokens price to. Unbilled sessions get that share as its own line,
/// with the range the origins' mix allows: (the share, the top of its range).
fn helper_share(c: &Cuts) -> (f64, f64) {
    let share = if c.priced_by.items.is_empty() {
        0.0
    } else {
        (c.billed.values().sum::<f64>() / c.priced_by.values().sum::<f64>() - 1.0).max(0.0)
    };
    let top = c
        .billed
        .items
        .iter()
        .filter(|(_, b)| *b >= HELPER_MIN_BILLED)
        .map(|(o, b)| b / c.priced_by.get(o).copied().unwrap_or(0.0) - 1.0)
        .fold(0.0, f64::max);
    (share, top)
}

/// The non-Claude harness lines and the gateway's metered one, and the harness lines' dollars.
fn other_cut(
    harnesses: &Ordered<String, Harness>,
    gateway: f64,
    gateway_sessions: usize,
) -> (Value, f64) {
    let mut other = Value::Obj(Vec::new());
    let mut priced = 0.0;
    for (k, h) in &harnesses.items {
        let usd = rounded(h.usd, 2);
        // a price table or the harness's own sum, never a bill
        priced += usd.f();
        let sources: Vec<&str> = h.sources.iter().map(String::as_str).collect();
        other.put(
            k,
            Value::obj(vec![
                ("usd", usd),
                ("sessions", json::count(h.sessions)),
                ("priced", json::count(h.priced)),
                ("source", json::str_or_null(&sources.join(","))),
            ]),
        );
    }
    other.put(
        "gateway",
        Value::obj(vec![
            ("usd", rounded(gateway, 2)),
            ("sessions", json::count(gateway_sessions)),
            ("priced", json::count(gateway_sessions)),
            ("source", json::text("metered")),
        ]),
    );
    (other, priced)
}

/// By project: the session rows grouped, so a project row is the sum of its sessions' rows.
fn by_project(rows: &[Row]) -> Ordered<String, Bucket> {
    let mut out: Ordered<String, Bucket> = Ordered::default();
    for r in rows {
        let key = if truthy(&r.project) {
            r.project.text()
        } else {
            "?".into()
        };
        let b = out.entry(&key);
        b.add(r.measured, r.estimated);
        b.tokens += r.tokens.f();
    }
    out
}

fn unpriced_value(tally: &Tally, rates: &Rates) -> Value {
    Value::Obj(
        tally
            .unpriced
            .items
            .iter()
            .map(|(m, (n, sids))| {
                let why = rates
                    .unfit
                    .get(m)
                    .map_or("no billed sessions", String::as_str);
                (
                    m.clone(),
                    Value::obj(vec![
                        ("tokens", Value::Num(*n)),
                        ("sessions", json::count(sids.len())),
                        ("why", json::text(why)),
                    ]),
                )
            })
            .collect(),
    )
}

fn coverage_value(tally: &Tally) -> Value {
    let billed: Vec<&Session> = tally.sess.values().filter(|s| s.measured > 0.0).collect();
    let n = tally.sess.items.len();
    Value::obj(vec![
        ("tokens", Value::Num(tally.tokens_all)),
        ("tokens_estimated", Value::Num(tally.tokens_est)),
        (
            "estimated_token_share",
            if tally.tokens_all != 0.0 {
                rounded(tally.tokens_est / tally.tokens_all, 4)
            } else {
                Value::Null
            },
        ),
        ("sessions", json::count(n)),
        ("sessions_estimated", json::count(n - billed.len())),
        ("sessions_billed", json::count(billed.len())),
        (
            "sessions_billed_no_transcript",
            json::count(billed.iter().filter(|s| s.tokens == 0.0).count()),
        ),
    ])
}

/// The window's dollars, each to the cent: billed Claude, the gateway, estimated Claude, its helper
/// share and the other harnesses.
struct Totals {
    measured: f64,
    gateway: f64,
    estimated: f64,
    helper: f64,
    helper_top: f64,
    other: f64,
}

fn total_value(t: &Totals, rows: &[Row]) -> Value {
    let usd = t.measured + t.gateway + t.estimated + t.helper + t.other;
    let session_usd: f64 = rows.iter().map(Row::usd).sum();
    Value::obj(vec![
        ("usd", rounded(usd, 2)),
        ("measured", rounded(t.measured + t.gateway, 2)),
        ("claude_measured", rounded(t.measured, 2)),
        ("estimated", rounded(t.estimated + t.helper + t.other, 2)),
        ("helper_usd", rounded(t.helper, 2)),
        (
            "helper_range",
            Value::Arr(vec![
                Value::Num(0.0),
                rounded(t.estimated * t.helper_top, 2),
            ]),
        ),
        // Who bills it: API cash is the gateway's metered line, the only dollars a meter bills
        // (whose allowance pays it is the budget ledger's paid_by). Subscription burn is the rest,
        // the list-price value of work on the Claude logins and the flat-plan harnesses.
        ("cash", rounded(t.gateway, 2)),
        (
            "burn",
            rounded(rounded(usd, 2).f() - rounded(t.gateway, 2).f(), 2),
        ),
        // The session rows' count and tokens, and the dollars no row carries (the gateway's
        // metered line, the helper estimate, a harness line with no session id).
        ("sessions", json::count(rows.len())),
        (
            "tokens",
            Value::Num(rows.iter().map(|r| r.tokens.f()).sum()),
        ),
        ("unattributed", rounded(usd - session_usd, 2)),
    ])
}

/// The result's head: its window, when it was read, and the rates it priced at.
fn header(start: f64, end: f64, rates: &Rates, tally: &Tally) -> Vec<(&'static str, Value)> {
    let now = fleet_base::clock::now();
    let rates_from = rates
        .carried
        .items
        .iter()
        .filter(|(m, _)| tally.by_model.get(m).is_some_and(|b| b.estimated > 0.0))
        .map(|(m, r)| (m.clone(), r.at("from").clone()))
        .collect();
    vec![
        ("schema", Value::Num(1.0)),
        (
            "window",
            Value::obj(vec![
                (
                    "start",
                    json::text(&fleet_base::clock::local_is(start as i64)),
                ),
                ("end", json::text(&fleet_base::clock::local_is(end as i64))),
            ]),
        ),
        ("as_of", json::text(&fleet_base::clock::local_is(now))),
        ("as_of_epoch", Value::Num(now as f64)),
        ("rates", Value::Obj(rates.all.items.clone())),
        ("rates_from", Value::Obj(rates_from)),
    ]
}

/// The fleet's cost over [start, end) for the transcript shard `acc` (burn_scan's): billed sessions
/// keep their billed cost, the rest are priced from their tokens. An error names the store that did
/// not answer.
pub(super) fn price(acc: &Value, start: f64, end: f64) -> Result<Value, String> {
    let mut prom = Prom::default();
    let rates = Rates::read(&mut prom, end)?;
    let measured = measured_in_window(&mut prom, start, end)?;
    let gateway_models = gateway_models(&mut prom, end, &rates.fitted)?;
    let mut tally = Tally::default();
    tally.billed(&measured, &gateway_models);
    tally.tokens(acc, &rates, &gateway_models);
    let mut c = cuts(&tally, acc.at("meta"), &Lookup::read());
    let (share, helper_top) = helper_share(&c);
    let window = format!(
        "sum(increase(litellm_spend_metric_total[{}s]))",
        (end - start) as i64
    );
    let gateway: f64 = prom.query(&window, end, start)?.iter().map(value).sum();
    let outcomes = agent_core::store::env_dir("OUTCOMES_ROOT", "outcomes");
    let (harnesses, other_rows, mut other_unpriced) = other_harnesses(start, end, &outcomes);
    c.by_session.extend(other_rows);
    let (other, priced_other) = other_cut(&harnesses, gateway, tally.gateway_sessions.len());
    let estimated: f64 = tally.sess.values().map(|s| s.estimated).sum();
    let totals = Totals {
        measured: tally.sess.values().map(|s| s.measured).sum(),
        gateway,
        estimated,
        helper: estimated * share,
        helper_top,
        other: priced_other,
    };
    let by_project = by_project(&c.by_session);
    let total = total_value(&totals, &c.by_session);
    c.by_session.sort_by(|a, b| {
        b.usd()
            .total_cmp(&a.usd())
            .then_with(|| a.sid.text().cmp(&b.sid.text()))
    });
    other_unpriced.sort_by_key(|r| r.at("sid").text());
    let mut out = header(start, end, &rates, &tally);
    out.extend(vec![
        ("unpriced", unpriced_value(&tally, &rates)),
        ("coverage", coverage_value(&tally)),
        ("total", total),
        ("by_origin", cut_rows(&c.by_origin, false)),
        ("by_runner", cut_rows(&c.by_runner, false)),
        ("by_account", cut_rows(&c.by_account, false)),
        ("by_model", cut_rows(&tally.by_model, false)),
        ("by_project", cut_rows(&by_project, true)),
        ("other_harness", other),
        // Every session the window priced, dearest first, to the tenth of a cent so short calls
        // keep a row. Their sum is the total less the gateway's metered line and the helper
        // estimate, which no session can be charged with.
        (
            "by_session",
            Value::Arr(c.by_session.iter().map(Row::value).collect()),
        ),
        // Non-Claude sessions with tokens and no price: spend unknown, never $0.
        ("unpriced_sessions", Value::Arr(other_unpriced)),
    ]);
    Ok(Value::obj(out))
}

/// Which fleet peers' transcripts the scan read, and why each other one is unread.
fn peers_line(peers: &Value) -> String {
    let read: Vec<&str> = peers.at("read").items().iter().map(src::text).collect();
    let mut unread: Vec<_> = peers.at("unread").entries().iter().collect();
    unread.sort_by(|a, b| a.0.cmp(&b.0));
    let unread: Vec<String> = unread
        .iter()
        .map(|(h, why)| format!("{h}: {}", why.text()))
        .collect();
    let read = if read.is_empty() {
        "none".into()
    } else {
        read.join(", ")
    };
    let mut out = format!("peers read: {read}");
    if !unread.is_empty() {
        let _ = write!(
            out,
            "  (unread, their sessions count by bill only: {})",
            unread.join("; ")
        );
    }
    out
}

/// The render's tail: the helper estimate, each carried rate, and each model with no price.
fn notes(d: &Value) -> String {
    let t = d.at("total");
    let g0 = |v: &Value| grouped(v.f(), 0);
    let g2 = |v: &Value| grouped(v.f(), 2);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "  {:<14} ${:>9}  estimated, range $0 to ${}",
        "helper calls",
        g2(t.at("helper_usd")),
        g2(&t
            .at("helper_range")
            .items()
            .get(1)
            .cloned()
            .unwrap_or(Value::Null))
    );
    for (m, day) in d.at("rates_from").entries() {
        let _ = writeln!(
            out,
            "  {m} priced at the rate fitted on {} (none fitted in this window)",
            day.text()
        );
    }
    for (m, u) in d.at("unpriced").entries() {
        let _ = writeln!(
            out,
            "  unpriced {m}: {} tokens in {} sessions ({})",
            g0(u.at("tokens")),
            u.at("sessions").text(),
            u.at("why").text()
        );
    }
    out
}

fn render(d: &Value) -> String {
    let (t, c) = (d.at("total"), d.at("coverage"));
    let g0 = |v: &Value| grouped(v.f(), 0);
    let g2 = |v: &Value| grouped(v.f(), 2);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "fleet cost {} to {}: about ${} (API cash ${}, subscription burn ${}; ${} measured, ${} estimated)",
        d.at("window").at("start").text(),
        d.at("window").at("end").text(),
        g0(t.at("usd")),
        g0(t.at("cash")),
        g0(t.at("burn")),
        g0(t.at("measured")),
        g0(t.at("estimated")),
    );
    if let Some(share) = c.at("estimated_token_share").as_f64() {
        let _ = writeln!(
            out,
            "{:.0}% of tokens estimated: {} of {} sessions have no cost telemetry",
            share * 100.0,
            c.at("sessions_estimated").text(),
            c.at("sessions").text()
        );
    }
    let _ = writeln!(
        out,
        "{} of {} billed sessions have no transcript here or on a peer read",
        c.at("sessions_billed_no_transcript").text(),
        c.at("sessions_billed").text()
    );
    out.push_str(&peers_line(d.at("peers")));
    out.push('\n');
    for (k, v) in d.at("by_origin").entries() {
        let _ = writeln!(
            out,
            "  {k:<14} ${:>9}  {:>4} sessions, ${} measured",
            g2(v.at("usd")),
            v.at("sessions").text(),
            g2(v.at("measured"))
        );
    }
    for (k, v) in d.at("other_harness").entries() {
        let source = v.at("source").as_str().unwrap_or("unpriced");
        let _ = writeln!(out, "  {k:<14} ${:>9}  {source}", g2(v.at("usd")));
    }
    out.push_str(&notes(d));
    out
}

pub fn run(args: &[String]) -> i32 {
    let a = match super::args(args, &["--days", "--since", "--before"], &["--json"]) {
        Ok(a) => a,
        Err(code) => return code,
    };
    if !a.what.is_empty() {
        return super::usage(USAGE);
    }
    let (start, end) = match super::burn::window(&a, "1") {
        Ok(w) => w,
        Err(e) => {
            eprintln!("agent-usage fleet-cost: {e}");
            return 2;
        }
    };
    let peers = super::burn_peers::start(start, end);
    let mut acc = match super::burn_scan::scan(&super::projects_root(), start, end) {
        Ok(acc) => acc,
        Err(e) => {
            eprintln!("agent-usage fleet-cost: {e}");
            return 1;
        }
    };
    peers.finish(&mut acc);
    let mut cost = match price(&acc, start, end) {
        Ok(cost) => cost,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    cost.put("peers", acc.at("peers").clone());
    super::put(&if a.has("--json") {
        cost.to_json() + "\n"
    } else {
        render(&cost)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_name_loses_its_tag_and_none_is_a_question_mark() {
        assert_eq!(clean_model(Some("claude-opus-4-6[1m]")), "claude-opus-4-6");
        assert_eq!(clean_model(Some("plain")), "plain");
        assert_eq!(clean_model(Some("")), "?");
        assert_eq!(clean_model(None), "?");
    }

    #[test]
    fn a_login_is_the_claude_dir_before_projects() {
        assert_eq!(
            login("/home/u/.claude-personal/projects/p/s.jsonl"),
            Some("claude-personal")
        );
        assert_eq!(login("/home/u/.claude/projects/p/s.jsonl"), Some("claude"));
        assert_eq!(login("/home/u/.codex/projects/p"), None);
        assert_eq!(login("/home/u/.claude/other/p"), None);
    }

    #[test]
    fn solve_recovers_rates_and_drops_a_negative_column() {
        let rates = [3.0, 15.0, 0.3, 3.75];
        let rows: Vec<(Tokens, f64)> = [
            [1.0, 0.1, 5.0, 0.2],
            [0.5, 0.3, 9.0, 0.1],
            [2.0, 0.2, 1.0, 0.6],
            [0.1, 0.9, 3.0, 0.3],
            [1.5, 0.4, 7.0, 0.9],
        ]
        .iter()
        .map(|x| (*x, priced(&rates, x)))
        .collect();
        let got = solve(&rows).unwrap();
        for (g, r) in got.iter().zip(rates) {
            assert!((g - r).abs() < 1e-6, "{got:?}");
        }
        // a column whose best fit is negative goes to zero, never below
        let skew: Vec<(Tokens, f64)> = vec![
            ([1.0, 1.0, 0.0, 0.0], 1.0),
            ([2.0, 1.0, 0.0, 0.0], 3.0),
            ([3.0, 1.0, 0.0, 0.0], 5.0),
        ];
        let got = solve(&skew).unwrap();
        assert!(got.iter().all(|v| *v >= 0.0), "{got:?}");
        assert_eq!(got[1], 0.0);
    }

    #[test]
    fn too_few_sessions_is_the_unfit_a_carried_rate_fills() {
        let mut s = Samples::default();
        s.entry(&"m".to_string())
            .push(("a".into(), [1.0, 1.0, 1.0, 1.0], 1.0));
        let (rates, unfit) = fit_rates(s);
        assert!(rates.items.is_empty());
        assert_eq!(unfit["m"], CARRY_UNFIT);
    }

    #[test]
    fn outcome_models_scale_the_split_or_join_the_names() {
        let r =
            json::parse(r#"{"cost_by_model":{"a":3,"<synthetic>":5,"b":1},"cost_usd":4}"#).unwrap();
        assert_eq!(
            outcome_models(&r, 2.0),
            vec![("a".into(), 1.5), ("b".into(), 0.5)]
        );
        let r = json::parse(r#"{"models":["y","x","<s>"],"cost_usd":4}"#).unwrap();
        assert_eq!(outcome_models(&r, 1.0), vec![("x+y".into(), 1.0)]);
    }
}
