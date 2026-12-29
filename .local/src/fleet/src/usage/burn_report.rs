//! Burn's report from a merged transcript shard and priced fleet sessions.
use super::burn_sources::{self as src, members, text, Counters, Groups, Sources};
use super::requests::{rounded, Parts};
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
const MIX: [&str; 4] = ["investigate", "wait", "write", "reply"];
fn obj(rows: Vec<(&str, Value)>) -> Value {
    Value::obj(rows)
}
fn context_share(a: f64, b: f64) -> Value {
    if b != 0.0 {
        rounded(a / b, 3)
    } else {
        Value::Null
    }
}
fn optional(x: &str) -> Value {
    if x.is_empty() {
        Value::Null
    } else {
        Value::Str(x.into())
    }
}
pub(super) fn median(v: &[f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut x = v.to_vec();
    x.sort_by(f64::total_cmp);
    let k = x.len() / 2;
    Some(if x.len().is_multiple_of(2) {
        (x[k - 1] + x[k]) / 2.0
    } else {
        x[k]
    })
}
fn ordered(v: &Value, key: &str) -> Value {
    let mut rows = members(v).to_vec();
    rows.sort_by(|(a, x), (b, y)| y.at(key).f().total_cmp(&x.at(key).f()).then(a.cmp(b)));
    Value::Obj(rows)
}
fn fields(row: &Value, keys: &[&str]) -> Value {
    Value::Obj(
        keys.iter()
            .filter_map(|k| row.get(k).map(|v| ((*k).into(), v.clone())))
            .collect(),
    )
}
fn ordered_counters(acc: &Value, key: &str, sort: &str, fields_: &[&str]) -> Value {
    let rows = ordered(acc.at(key), sort);
    Value::Obj(
        members(&rows)
            .iter()
            .map(|(k, v)| (k.clone(), fields(v, fields_)))
            .collect(),
    )
}
fn cut(reg: &Groups, cost: &Value, priced: bool) -> Value {
    let names: BTreeSet<_> = reg
        .keys()
        .map(String::as_str)
        .chain(members(cost).iter().map(|(k, _)| k.as_str()))
        .collect();
    let mut rows = Vec::new();
    for key in names {
        let r = reg.get(key);
        let f = cost.at(key);
        let get = |k: &str| r.and_then(|r| r.get(k)).copied().unwrap_or(0.0);
        let price = |k: &str| {
            if priced {
                rounded(f.at(k).f(), 2)
            } else {
                Value::Null
            }
        };
        rows.push((
            key.into(),
            obj(vec![
                (
                    "sessions",
                    Value::Num(if priced {
                        f.at("sessions").f()
                    } else {
                        get("sessions")
                    }),
                ),
                ("cost_usd", price("usd")),
                ("measured", price("measured")),
                ("estimated", price("estimated")),
                ("billed_usd", rounded(get("cost_usd"), 2)),
                ("cache_read", Value::Num(get("cache_read"))),
                ("output", Value::Num(get("output"))),
            ]),
        ));
    }
    rows.sort_by(|(a, x), (b, y): &(String, Value)| {
        y.at("cost_usd")
            .f()
            .total_cmp(&x.at("cost_usd").f())
            .then_with(|| y.at("billed_usd").f().total_cmp(&x.at("billed_usd").f()))
            .then(a.cmp(b))
    });
    Value::Obj(rows)
}
fn first_context(v: &Value, origins: &BTreeMap<String, Vec<f64>>) -> Value {
    let mut values: Vec<_> = v.items().iter().map(Value::f).collect();
    values.sort_by(f64::total_cmp);
    let q = |p: f64| {
        values
            .get(((values.len() as f64 * p) as usize).min(values.len().saturating_sub(1)))
            .copied()
            .map(Value::Num)
            .unwrap_or(Value::Null)
    };
    let mut rows: Vec<_> = origins
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                obj(vec![
                    ("sessions", json::count(v.len())),
                    ("median", Value::Num(median(v).unwrap_or(0.0).trunc())),
                ]),
            )
        })
        .collect();
    rows.sort_by(|(a, x), (b, y)| {
        y.at("sessions")
            .f()
            .total_cmp(&x.at("sessions").f())
            .then(a.cmp(b))
    });
    obj(vec![
        ("sessions", json::count(values.len())),
        ("p10", q(0.1)),
        (
            "median",
            median(&values)
                .map(|v| Value::Num(v.trunc()))
                .unwrap_or(Value::Null),
        ),
        ("p90", q(0.9)),
        ("by_origin", Value::Obj(rows)),
    ])
}
fn fleet_hand(entry: &Value, first: &Value) -> bool {
    let entry = text(entry);
    let first = text(first);
    let command = first
        .trim_start()
        .strip_prefix("<command-message>")
        .and_then(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != ':')
                .next()
        })
        .unwrap_or("");
    let task = first.lines().any(|line| {
        !line.starts_with(char::is_whitespace)
            && agent_core::prefixes::typed_kind(line) == Some("task")
    });
    entry == "sdk-cli" || matches!(command, "fleet-lead" | "fleet-overseer" | "one-shot") || task
}
fn hand_to_compact(acc: &Value, start: f64, end: f64) -> Value {
    let (mut sessions, mut continued) = (0usize, 0usize);
    let (mut prompts, mut responses) = (Vec::new(), Vec::new());
    for (path, v) in members(acc.at("h2c")) {
        let row = v.items();
        if row.len() < 6 || path.contains("/subagents/") {
            continue;
        }
        let sid = std::path::Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if acc.at("meta").get(sid).is_none() {
            continue;
        }
        if fleet_hand(&row[4], &row[5]) {
            continue;
        }
        if row[3] == Value::Bool(true) {
            continued += 1;
            continue;
        }
        sessions += 1;
        if row[2].as_f64().is_some_and(|t| start <= t && t < end) {
            prompts.push(row[0].f());
            responses.push(row[1].f());
        }
    }
    prompts.sort_by(f64::total_cmp);
    responses.sort_by(f64::total_cmp);
    let med = |v: &Vec<f64>| {
        median(v)
            .map(|x| {
                if v.len().is_multiple_of(2) {
                    rounded(x, 1)
                } else {
                    Value::Num(x)
                }
            })
            .unwrap_or(Value::Null)
    };
    obj(vec![
        ("sessions", json::count(sessions)),
        ("compacted", json::count(prompts.len())),
        ("continued", json::count(continued)),
        ("prompts_median", med(&prompts)),
        ("responses_median", med(&responses)),
        (
            "prompts",
            Value::Arr(prompts.into_iter().map(Value::Num).collect()),
        ),
        (
            "responses",
            Value::Arr(responses.into_iter().map(Value::Num).collect()),
        ),
    ])
}
/// Join the transcript shard to registry bills, queue origins and merged PRs.
pub fn report(
    start: f64,
    end: f64,
    acc: &Value,
    cost: &Value,
    cost_error: Option<&str>,
    sort: &str,
) -> Value {
    let items = src::items(&agent_core::store::env_dir("AGENT_QUEUE_DIR", "queue"));
    let sources = Sources::read(start, end, &items);
    let passes = src::passes(&agent_core::store::env_dir(
        "FLEET_SHEPHERD_DIR",
        "shepherd",
    ));
    let roll = rollup(acc, cost, sort, &sources, &items, &passes);
    let context = members(acc.at("kind"))
        .iter()
        .map(|(_, v)| v.at("input").f() + v.at("cache_write").f() + v.at("cache_read").f())
        .sum();
    Report {
        start,
        end,
        acc,
        cost,
        error: cost_error,
        sources: &sources,
        items: &items,
        context,
        roll,
    }
    .json()
}
fn session_models(v: &Value) -> Value {
    let mut models = Counters::new();
    for (key, value) in members(v) {
        if key.starts_with("m:") || key.starts_with("s:") {
            *models.entry(key[2..].into()).or_default() += value.f();
        }
    }
    let mut models: Vec<_> = models.into_iter().collect();
    models.sort_by(|(_, a), (_, b)| b.total_cmp(a));
    Value::Obj(
        models
            .into_iter()
            .map(|(k, v)| (k, Value::Num(v)))
            .collect(),
    )
}
#[derive(Default)]
struct Tally {
    origins: Groups,
    first_origins: BTreeMap<String, Vec<f64>>,
    zero_ctx: f64,
    sess_ctx: f64,
}
fn tally_origin(tally: &mut Tally, origin: &str, v: &Value, c: Option<f64>, merged: bool) {
    let opus = |pre: &str| {
        members(v)
            .iter()
            .filter(|(k, _)| k.starts_with(pre) && k.contains("opus"))
            .map(|(_, v)| v.f())
            .sum()
    };
    for (key, value) in [
        ("sessions", 1.0),
        ("cost_usd", c.unwrap_or(0.0)),
        ("sessions_unpriced", if c.is_none() { 1.0 } else { 0.0 }),
        ("turns", v.at("turns").f() - v.at("subagent_turns").f()),
        (
            "context",
            v.at("context").f() - v.at("subagent_context").f(),
        ),
        ("opus_turns", opus("m:")),
    ] {
        src::add(&mut tally.origins, origin, key, value);
    }
    if !merged {
        src::add(
            &mut tally.origins,
            origin,
            "zero_merge_context",
            v.at("context").f() - v.at("subagent_context").f(),
        );
        tally.zero_ctx += v.at("context").f();
    }
    tally.sess_ctx += v.at("context").f();
    if v.at("first_turn_context").f() != 0.0 {
        tally
            .first_origins
            .entry(origin.into())
            .or_default()
            .push(v.at("first_turn_context").f());
    }
    if v.at("subagent_turns").f() != 0.0 {
        for (key, value) in [
            ("sessions", 1.0),
            ("turns", v.at("subagent_turns").f()),
            ("context", v.at("subagent_context").f()),
            ("opus_turns", opus("s:")),
        ] {
            src::add(&mut tally.origins, "subagent", key, value);
        }
    }
}
struct Roll {
    sessions: Vec<(String, Value)>,
    origin_rows: Vec<(String, Value)>,
    first_origins: BTreeMap<String, Vec<f64>>,
    zero_ctx: f64,
    sess_ctx: f64,
}
fn session_row(
    v: &Value,
    r: &Value,
    c: Option<f64>,
    origin: String,
    item: Option<&src::Item>,
    kind: Value,
    sp: Vec<Value>,
) -> Value {
    let project = text(r.at("project"));
    obj(vec![
        (
            "project",
            Value::Str(if project.is_empty() { "?" } else { project }.into()),
        ),
        ("cost_usd", c.map(|c| rounded(c, 2)).unwrap_or(Value::Null)),
        ("origin", Value::Str(origin)),
        ("kind", kind),
        (
            "item",
            item.map(|i| Value::Str(i.slug.clone()))
                .unwrap_or(Value::Null),
        ),
        (
            "size",
            item.map(|i| optional(&i.size)).unwrap_or(Value::Null),
        ),
        ("models", session_models(v)),
        ("subagent_turns", Value::Num(v.at("subagent_turns").f())),
        ("turns", Value::Num(v.at("turns").f())),
        ("context", Value::Num(v.at("context").f())),
        (
            "mix",
            obj(MIX.iter().map(|k| (*k, Value::Num(v.at(k).f()))).collect()),
        ),
        (
            "wait_share",
            context_share(v.at("wait_context").f(), v.at("context").f()),
        ),
        ("compactions", Value::Num(v.at("compactions").f())),
        ("first_turn_context", v.at("first_turn_context").clone()),
        (
            "cost_per_merged_pr",
            c.filter(|_| !sp.is_empty())
                .map(|c| rounded(c / sp.len() as f64, 2))
                .unwrap_or(Value::Null),
        ),
        ("merged_prs", Value::Arr(sp)),
    ])
}
fn origin_rows(origins: &Groups, priced: bool) -> Vec<(String, Value)> {
    let mut origin_rows: Vec<_> = origins
        .iter()
        .map(|(k, v)| (k.clone(), src::counters(v)))
        .collect();
    origin_rows.sort_by(|(a, x), (b, y)| {
        y.at("cost_usd")
            .f()
            .total_cmp(&x.at("cost_usd").f())
            .then_with(|| y.at("context").f().total_cmp(&x.at("context").f()))
            .then(a.cmp(b))
    });
    for (key, row) in &mut origin_rows {
        if key != "subagent" {
            if let Value::Obj(kv) = row {
                if let Some((_, v)) = kv.iter_mut().find(|(k, _)| k == "cost_usd") {
                    *v = if priced {
                        rounded(v.f(), 2)
                    } else {
                        Value::Null
                    };
                }
            }
        }
    }
    origin_rows
}
fn sort_sessions(sessions: &mut [(String, Value)], sort: &str) {
    let (primary, secondary) = match sort {
        "turns" => ("turns", "context"),
        "context" => ("context", "turns"),
        _ => ("cost_usd", "context"),
    };
    sessions.sort_by(|(_, a), (_, b)| {
        b.at(primary)
            .f()
            .total_cmp(&a.at(primary).f())
            .then_with(|| b.at(secondary).f().total_cmp(&a.at(secondary).f()))
    });
}
fn rollup(
    acc: &Value,
    cost: &Value,
    sort: &str,
    sources: &Sources,
    items: &[src::Item],
    passes: &BTreeSet<String>,
) -> Roll {
    let usd: BTreeMap<_, _> = cost
        .at("by_session")
        .items()
        .iter()
        .map(|r| (text(r.at("sid")), r.at("usd")))
        .collect();
    let mut sessions = Vec::new();
    let mut tally = Tally::default();
    for (sid, v) in members(acc.at("session")) {
        if v.at("turns").f() == 0.0 && v.at("compactions").f() == 0.0 {
            continue;
        }
        let r = sources.registry.get(sid).unwrap_or(&Value::Null);
        let sp: Vec<_> = sources
            .session_prs
            .get(sid)
            .into_iter()
            .flatten()
            .cloned()
            .map(Value::Str)
            .collect();
        let c = usd.get(sid.as_str()).and_then(|v| v.as_f64());
        let (origin, item) = src::origin(sid, acc.at("meta"), items, passes);
        tally_origin(&mut tally, &origin, v, c, !sp.is_empty());
        let kind = acc
            .at("meta")
            .at(sid)
            .items()
            .first()
            .cloned()
            .unwrap_or_else(|| Value::Str("subagent".into()));
        sessions.push((sid.clone(), session_row(v, r, c, origin, item, kind, sp)));
    }
    sort_sessions(&mut sessions, sort);
    let Tally {
        origins,
        first_origins,
        zero_ctx,
        sess_ctx,
    } = tally;
    let origin_rows = origin_rows(&origins, cost != &Value::Null);
    Roll {
        sessions,
        origin_rows,
        first_origins,
        zero_ctx,
        sess_ctx,
    }
}
fn request_parts(acc: &Value) -> (Value, Value) {
    let first = Parts::from_json(acc.at("first_parts"));
    let mut every = Parts::from_json(acc.at("every_parts")).summary(first.cpt());
    let mut kinds = members(acc.at("every_kind")).to_vec();
    kinds.sort_by(|(_, a), (_, b)| b.f().total_cmp(&a.f()));
    if let Value::Obj(kv) = &mut every {
        kv.push(("by_kind".into(), Value::Obj(kinds)));
        kv.push((
            "unrecorded".into(),
            Value::Num(acc.at("every_unrecorded").f()),
        ));
    }
    (first.summary(None), every)
}
fn kinds(acc: &Value) -> Value {
    let mut kinds = ordered_counters(
        acc,
        "kind",
        "cache_read",
        &["turns", "input", "output", "cache_write", "cache_read"],
    );
    if let Value::Obj(rows) = &mut kinds {
        for (k, v) in rows {
            if let Value::Obj(kv) = v {
                kv.push((
                    "sessions".into(),
                    Value::Num(acc.at("kind_files").at(k).len()),
                ));
            }
        }
    }
    kinds
}
fn turn_mix(acc: &Value) -> Value {
    let turns: f64 = members(acc.at("mix"))
        .iter()
        .map(|(_, v)| v.at("turns").f())
        .sum();
    obj(MIX
        .iter()
        .map(|k| {
            let v = acc.at("mix").at(k);
            (
                *k,
                obj(vec![
                    ("turns", Value::Num(v.at("turns").f())),
                    ("context", Value::Num(v.at("context").f())),
                    ("share", context_share(v.at("turns").f(), turns)),
                ]),
            )
        })
        .collect())
}
struct Report<'a> {
    start: f64,
    end: f64,
    acc: &'a Value,
    cost: &'a Value,
    error: Option<&'a str>,
    sources: &'a Sources,
    items: &'a [src::Item],
    context: f64,
    roll: Roll,
}
impl Report<'_> {
    fn window(&self) -> Value {
        let paths: BTreeSet<_> = members(self.acc.at("kind_files"))
            .iter()
            .flat_map(|(_, v)| v.items())
            .map(Value::text)
            .collect();
        obj(vec![
            (
                "start",
                Value::Str(crate::clock::local_minute(self.start as i64)),
            ),
            (
                "end",
                Value::Str(crate::clock::local_minute(self.end as i64)),
            ),
            ("transcripts", json::count(paths.len())),
        ])
    }
    fn cost(&self) -> Value {
        if self.cost == &Value::Null {
            return Value::Null;
        }
        let t = self.cost.at("total");
        obj(vec![
            ("usd", t.at("usd").clone()),
            ("measured", t.at("measured").clone()),
            ("estimated", t.at("estimated").clone()),
            (
                "estimated_token_share",
                self.cost.at("coverage").at("estimated_token_share").clone(),
            ),
        ])
    }
    fn head(&self) -> Value {
        let src = self.sources;
        let priced = self.cost != &Value::Null;
        obj(vec![
            ("window", self.window()),
            ("peers", self.acc.at("peers").clone()),
            ("cost", self.cost()),
            (
                "cost_error",
                self.error
                    .map(|s| Value::Str(s.into()))
                    .unwrap_or(Value::Null),
            ),
            ("fleet_cost", self.cost.clone()),
            (
                "registry",
                obj(vec![
                    ("sessions", json::count(src.sessions)),
                    ("cost_usd", rounded(src.cost, 2)),
                ]),
            ),
            (
                "by_account",
                cut(&src.accounts, self.cost.at("by_account"), priced),
            ),
            (
                "by_project",
                cut(&src.projects, self.cost.at("by_project"), priced),
            ),
            ("by_kind", kinds(self.acc)),
            (
                "by_model",
                ordered_counters(
                    self.acc,
                    "model",
                    "turns",
                    &["turns", "input", "output", "cache_write", "cache_read"],
                ),
            ),
            (
                "lanes",
                super::burn_lanes::lane_rows(self.acc.at("lanes"), self.cost.at("rates")),
            ),
            (
                "landed_tasks",
                super::burn_lanes::landed_tasks(self.items, &src.registry, self.start, self.end),
            ),
            (
                "work",
                if priced {
                    super::burn_lanes::work_rows(self.cost.at("by_session"), self.items)
                } else {
                    Value::Null
                },
            ),
            ("context_tokens", Value::Num(self.context)),
            ("merged_prs", json::count(src.prs)),
            ("per_merged_pr", self.per_pr()),
        ])
    }
    fn per_pr(&self) -> Value {
        let count = self.sources.prs;
        obj(vec![
            (
                "context",
                if count > 0 {
                    Value::Num((self.context / count as f64).floor())
                } else {
                    Value::Null
                },
            ),
            (
                "cost_usd",
                if count > 0 && self.cost != &Value::Null {
                    rounded(self.cost.at("total").at("usd").f() / count as f64, 2)
                } else {
                    Value::Null
                },
            ),
        ])
    }
    fn middle(&self) -> Value {
        let acc = self.acc;
        let roll = &self.roll;
        let (first, every) = request_parts(acc);
        obj(vec![
            (
                "zero_merge_context_share",
                context_share(roll.zero_ctx, roll.sess_ctx),
            ),
            (
                "first_turn_context",
                first_context(acc.at("first_ctx"), &roll.first_origins),
            ),
            ("first_request_parts", first),
            ("every_request_parts", every),
            (
                "waits",
                obj(vec![
                    ("calls", Value::Num(acc.at("wait_calls").f())),
                    ("context", Value::Num(acc.at("wait_ctx").f())),
                    ("share", context_share(acc.at("wait_ctx").f(), self.context)),
                ]),
            ),
            ("turn_mix", turn_mix(acc)),
            ("by_origin", Value::Obj(roll.origin_rows.clone())),
            ("by_session", Value::Obj(roll.sessions.clone())),
        ])
    }
    fn tail(&self) -> Value {
        let acc = self.acc;
        obj(vec![
            (
                "idle_wakes_by_trigger",
                ordered_counters(acc, "idle_wakes", "wakes", &["wakes", "cache_write"]),
            ),
            (
                "turns_by_trigger",
                ordered_counters(acc, "trigger", "context", &["turns", "context"]),
            ),
            ("compactions", Value::Num(acc.at("compactions").f())),
            (
                "hand_to_compact",
                hand_to_compact(acc, self.start, self.end),
            ),
            ("dream_runs_by_night", src::dreams(self.start, self.end)),
        ])
    }
    fn json(&self) -> Value {
        Value::Obj(
            [self.head(), self.middle(), self.tail()]
                .into_iter()
                .flat_map(|v| members(&v).to_vec())
                .collect(),
        )
    }
}
fn py(v: &Value) -> String {
    if v == &Value::Null {
        "None".into()
    } else {
        v.text()
    }
}
pub(super) fn grouped(x: f64, precision: usize) -> String {
    let raw = format!("{x:.precision$}");
    let (whole, frac) = raw.split_once('.').unwrap_or((&raw, ""));
    let sign = if whole.starts_with('-') { "-" } else { "" };
    let digits = whole.trim_start_matches('-');
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if precision > 0 {
        out.push('.');
        out.push_str(frac);
    }
    out
}
fn mega(v: &Value) -> String {
    v.as_f64()
        .map(|v| format!("{}M", grouped(v / 1e6, 1)))
        .unwrap_or_else(|| "-".into())
}
fn table(out: &mut String, title: &str, rows: &Value, cols: &[&str]) {
    writeln!(out, "{title}\n  name\t{}", cols.join("\t")).unwrap();
    for (name, r) in members(rows) {
        let cells: Vec<_> = cols
            .iter()
            .map(|k| match r.get(k) {
                Some(v) if v.as_f64().is_some() => grouped(v.f(), 0),
                Some(v) => py(v),
                None => "0".into(),
            })
            .collect();
        writeln!(out, "  {name}\t{}", cells.join("\t")).unwrap();
    }
    out.push('\n');
}
fn render_head(out: &mut String, r: &Value) {
    let w = r.at("window");
    let c = r.at("cost");
    writeln!(
        out,
        "burn {} -> {}  ({} transcripts with turns in the window)",
        text(w.at("start")),
        text(w.at("end")),
        w.at("transcripts").text()
    )
    .unwrap();
    writeln!(out, "{}\n", super::burn_peers::line(r.at("peers"))).unwrap();
    if c != &Value::Null {
        writeln!(
            out,
            "cost: about ${} (measured ${}, estimated ${}, {:.0}% of tokens estimated)",
            grouped(c.at("usd").f(), 0),
            grouped(c.at("measured").f(), 0),
            grouped(c.at("estimated").f(), 0),
            c.at("estimated_token_share").f() * 100.0
        )
        .unwrap();
    } else {
        writeln!(out, "cost: unknown ({})", text(r.at("cost_error"))).unwrap();
    }
    writeln!(
        out,
        "registry (billed sessions only): {} sessions, ${}",
        r.at("registry").at("sessions").text(),
        grouped(r.at("registry").at("cost_usd").f(), 0)
    )
    .unwrap();
    let usd = r
        .at("per_merged_pr")
        .at("cost_usd")
        .as_f64()
        .map(|v| format!("${}", grouped(v, 2)))
        .unwrap_or_else(|| "$?".into());
    writeln!(out, "context read {}; {} merged PRs, {} context and {} per merged PR; sessions that merged nothing hold {} of session context\n", mega(r.at("context_tokens")), r.at("merged_prs").text(), mega(r.at("per_merged_pr").at("context")), usd, py(r.at("zero_merge_context_share"))).unwrap();
}
/// A titled table of the first rows (all are in --json) over cols; a null cell reads `-`.
fn rows(out: &mut String, title: &str, rows: &[Value], cols: &[&str]) {
    const TOP: usize = 12; // mechanism: the text report's fixed shape, as the Python one printed it
    writeln!(
        out,
        "{title}, top {} of {}\n  {}",
        TOP.min(rows.len()),
        rows.len(),
        cols.join("\t")
    )
    .unwrap();
    for r in rows.iter().take(TOP) {
        let cells: Vec<_> = cols
            .iter()
            .map(|k| match r.at(k) {
                Value::Null => "-".to_string(),
                v => v.text(),
            })
            .collect();
        writeln!(out, "  {}", cells.join("\t")).unwrap();
    }
    out.push('\n');
}
fn render_tables(out: &mut String, r: &Value) {
    for (title, key, cols) in [
        (
            "by account (fleet cost; billed_usd is the registry)",
            "by_account",
            vec!["sessions", "cost_usd", "billed_usd", "cache_read", "output"],
        ),
        (
            "by project (fleet cost; billed_usd is the registry)",
            "by_project",
            vec!["sessions", "cost_usd", "billed_usd", "cache_read", "output"],
        ),
        (
            "by kind (transcripts)",
            "by_kind",
            vec![
                "sessions",
                "turns",
                "input",
                "output",
                "cache_write",
                "cache_read",
            ],
        ),
        (
            "by model (transcripts)",
            "by_model",
            vec!["turns", "input", "output", "cache_write", "cache_read"],
        ),
    ] {
        table(out, title, r.at(key), &cols);
    }
    render_cost_rows(out, r);
    table(
        out,
        "by origin (fleet cost; subagent row is its threads' tokens, their cost is in the parent's row)",
        r.at("by_origin"),
        &["sessions", "cost_usd", "turns", "context", "zero_merge_context", "opus_turns"],
    );
}
/// The cost breakdown tables: lanes, landed tasks and kinds of work (burn_lanes).
fn render_cost_rows(out: &mut String, r: &Value) {
    for (title, key, cols) in [
        (
            "by model, Claude Code version and thread (priced from tokens)",
            "lanes",
            vec![
                "model",
                "version",
                "thread",
                "replies",
                "usd",
                "usd_per_reply",
                "tool_chars_per_call",
            ],
        ),
        (
            "landed tasks by model and size (whole bill of their sessions)",
            "landed_tasks",
            vec![
                "model",
                "size",
                "tasks",
                "unpriced",
                "median_usd",
                "mean_usd",
                "usd",
            ],
        ),
        (
            "by kind of work",
            "work",
            vec!["project", "work", "sessions", "items", "usd"],
        ),
    ] {
        rows(out, title, r.at(key).items(), &cols);
    }
}
fn render_first(out: &mut String, r: &Value) {
    let f = r.at("first_turn_context");
    let origins = members(f.at("by_origin"))
        .iter()
        .map(|(k, v)| {
            format!(
                "{k} {} ({})",
                grouped(v.at("median").f(), 0),
                v.at("sessions").text()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(out, "first-turn context (main threads): median {}, p10 {}, p90 {} over {} sessions; by origin: {origins}", py(f.at("median")), py(f.at("p10")), py(f.at("p90")), f.at("sessions").text()).unwrap();
    let f = r.at("first_request_parts");
    if f.at("requests").f() > 0.0 {
        let parts = members(f.at("parts"))
            .iter()
            .filter(|(_, v)| v.at("share").f() >= 0.005)
            .map(|(k, v)| {
                format!(
                    "{k} {} ({:.0}%)",
                    grouped(v.at("mean_chars").f(), 0),
                    v.at("share").f() * 100.0
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "first request by part ({} sessions, {} chars a token): {parts}",
            f.at("requests").text(),
            py(f.at("chars_per_token"))
        )
        .unwrap();
        let tools = members(f.at("tools_mean_chars"))
            .iter()
            .map(|(k, v)| format!("{k} {}", grouped(v.f(), 0)))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            out,
            "  largest tools (mean chars over the requests that carry them): {tools}"
        )
        .unwrap();
    }
}
fn render_every(out: &mut String, r: &Value) {
    let f = r.at("every_request_parts");
    if f.at("requests").f() > 0.0 {
        let kinds = members(f.at("by_kind"))
            .iter()
            .map(|(k, v)| format!("{k} {}", grouped(v.f(), 0)))
            .collect::<Vec<_>>()
            .join(", ");
        let parts = members(f.at("parts"))
            .iter()
            .filter(|(_, v)| v.at("context_share").as_f64().is_some_and(|x| x >= 0.001))
            .map(|(k, v)| format!("{k} {:.1}%", v.at("context_share").f() * 100.0))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "every request by part ({} recorded: {kinds}; {} unrecorded), share of their context: {parts}", grouped(f.at("requests").f(), 0), grouped(f.at("unrecorded").f(), 0)).unwrap();
    }
    let waits = r.at("waits");
    writeln!(
        out,
        "wait-style calls: {}, context {} ({} of all)",
        grouped(waits.at("calls").f(), 0),
        mega(waits.at("context")),
        py(waits.at("share"))
    )
    .unwrap();
    let mix = members(r.at("turn_mix"))
        .iter()
        .map(|(k, v)| {
            format!(
                "{k} {} ({})",
                grouped(v.at("turns").f(), 0),
                py(v.at("share"))
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(out, "turn mix: {mix}").unwrap();
    let h = r.at("hand_to_compact");
    let med = if h.at("compacted").f() > 0.0 {
        format!(
            "median {} prompts, {} responses; ",
            py(h.at("prompts_median")),
            py(h.at("responses_median"))
        )
    } else {
        String::new()
    };
    writeln!(out, "compactions: {}\nhand sessions to first compaction: {med}{} of {} compacted ({} continuations left out)\n", r.at("compactions").text(), h.at("compacted").text(), h.at("sessions").text(), h.at("continued").text()).unwrap();
}
fn render_sessions(out: &mut String, r: &Value, top: usize, sort: &str) {
    writeln!(out, "by session (top {top} of {} by {sort}; cost is the session's in the window, billed or priced from its tokens)\n  session\tproject\torigin\tmodel\tcost_usd\tturns\tcontext\tinv/wait/write/reply\twait_share\tcompactions\tfirst_turn\tmerged_prs\tper_pr", members(r.at("by_session")).len()).unwrap();
    for (sid, v) in members(r.at("by_session")).iter().take(top) {
        let money = |key| {
            v.at(key)
                .as_f64()
                .map(|x| grouped(x, 2))
                .unwrap_or_else(|| "-".into())
        };
        let mix = MIX
            .iter()
            .map(|k| v.at("mix").at(k).text())
            .collect::<Vec<_>>()
            .join("/");
        let first = if v.at("first_turn_context").f() != 0.0 {
            v.at("first_turn_context").text()
        } else {
            "-".into()
        };
        writeln!(
            out,
            "  {}\t{}\t{}\t{}\t{}\t{}\t{}\t{mix}\t{}\t{}\t{first}\t{}\t{}",
            json::head(sid, 8),
            text(v.at("project")),
            text(v.at("origin")),
            members(v.at("models"))
                .first()
                .map(|(k, _)| k.as_str())
                .unwrap_or("-"),
            money("cost_usd"),
            v.at("turns").text(),
            mega(v.at("context")),
            py(v.at("wait_share")),
            v.at("compactions").text(),
            v.at("merged_prs").items().len(),
            money("cost_per_merged_pr")
        )
        .unwrap();
    }
    out.push('\n');
}
/// Human table output for the same report used by JSON callers.
pub fn render(r: &Value, top: usize, sort: &str) -> String {
    let mut out = String::new();
    render_head(&mut out, r);
    render_tables(&mut out, r);
    render_first(&mut out, r);
    render_every(&mut out, r);
    render_sessions(&mut out, r, top, sort);
    table(
        &mut out,
        "wakes after an idle gap over 1h, by trigger",
        r.at("idle_wakes_by_trigger"),
        &["wakes", "cache_write"],
    );
    table(
        &mut out,
        "turns by trigger",
        r.at("turns_by_trigger"),
        &["turns", "context"],
    );
    let nights = members(r.at("dream_runs_by_night"))
        .iter()
        .map(|(k, v)| format!("{k} {}", v.text()))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        out,
        "dream runs by night: {}",
        if nights.is_empty() { "none" } else { &nights }
    )
    .unwrap();
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_context_ties_order_by_origin_and_medians_truncate() {
        let origins = BTreeMap::from([
            ("run".into(), vec![8.0, 9.0]),
            ("plan".into(), vec![2.0, 3.0]),
        ]);
        let v = first_context(
            &Value::Arr(vec![
                Value::Num(8.0),
                Value::Num(9.0),
                Value::Num(2.0),
                Value::Num(3.0),
            ]),
            &origins,
        );
        assert_eq!(v.at("median"), &Value::Num(5.0));
        assert_eq!(members(v.at("by_origin"))[0].0, "plan");
        assert_eq!(v.at("by_origin").at("plan").at("median"), &Value::Num(2.0));
    }
    #[test]
    fn unavailable_fleet_cost_keeps_registry_bill_but_never_headline_dollars() {
        let groups = BTreeMap::from([(
            "a".into(),
            BTreeMap::from([("sessions".into(), 1.0), ("cost_usd".into(), 40.0)]),
        )]);
        let unknown = cut(&groups, &Value::Null, false);
        assert_eq!(unknown.at("a").at("cost_usd"), &Value::Null);
        assert_eq!(unknown.at("a").at("billed_usd"), &Value::Num(40.0));
        let cost = json::parse(r#"{"a":{"usd":4,"measured":4,"sessions":2}}"#).unwrap();
        assert_eq!(
            cut(&groups, &cost, true).at("a").at("cost_usd"),
            &Value::Num(4.0)
        );
    }
    #[test]
    fn hand_compaction_excludes_continuations_and_fleet_tasks() {
        let acc = json::parse(r#"{"meta":{"a":[],"b":[],"c":[]},"h2c":{"/p/a.jsonl":[3,4,50,false,"cli","hello"],"/p/b.jsonl":[9,9,50,true,"cli","hello"],"/p/c.jsonl":[9,9,50,false,"sdk-cli","hello"]}}"#).unwrap();
        let h = hand_to_compact(&acc, 0.0, 100.0);
        assert_eq!(h.at("sessions"), &Value::Num(1.0));
        assert_eq!(h.at("continued"), &Value::Num(1.0));
        assert_eq!(h.at("prompts_median"), &Value::Num(3.0));
        assert_eq!(
            hand_to_compact(&acc, 60.0, 100.0).at("compacted"),
            &Value::Num(0.0)
        );
    }
}
