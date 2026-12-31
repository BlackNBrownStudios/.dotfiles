//! The cost check: a reply or a landed task against what the same kind of model cost on clean days, whichever model
//! ran then, so a new model is compared from its first day. A day that trips is no baseline for a later one.
use super::load;
use fleet_base::json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
};

const MIN_CLEAN: usize = 3; // mechanism: the fewest days whose median one odd day cannot set

/// The bands, set from the replay of 2026-12-03 to 12-22 (ar-11619): `kblab usage tokens check --cost`.
#[derive(Default)]
pub(super) struct Bands {
    /// Percent a lane's cost per reply may rise.
    pub reply: f64,
    /// Percent a landed task's median may rise; its clean days spread wider than a reply's.
    pub task: f64,
    /// Percent of a lane's cost that may be cache rewritten with no pause: 0 to 1 before the bug, 14 to 46 during it.
    pub rewrite: f64,
    /// Replies a lane needs in the day to be compared.
    pub replies: f64,
    /// Landed tasks a model and size need in the day to be compared.
    pub tasks: f64,
    /// Clean days the baseline median takes.
    pub days: usize,
    /// The first day a baseline may use: set it to accept a new normal.
    pub from: String,
}

/// One compared number of one day: its value and what it is made of.
#[derive(Default, Clone)]
struct Point {
    value: f64,
    n: f64,
    /// Dollars a reply by part (input, output, cache read, each cause of a cache write).
    parts: BTreeMap<String, f64>,
    /// Dollars by "<model> <version>".
    models: BTreeMap<String, f64>,
    /// "<model> <version>" -> dollars of cache rewritten with no pause.
    rewrites: BTreeMap<String, f64>,
}

/// opus of claude-opus-5-5: what a model and the one it replaced share.
fn family(model: &str) -> &str {
    model
        .strip_prefix("claude-")
        .and_then(|m| m.split('-').next())
        .unwrap_or(model)
}

fn top(m: &BTreeMap<String, f64>) -> Option<(&str, f64)> {
    m.iter()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(k, v)| (k.as_str(), *v))
}

/// A day's lanes by "<family> <thread>", its models and versions summed, those with enough replies.
fn replies(day: &Value, min: f64) -> BTreeMap<String, Point> {
    let mut out: BTreeMap<String, Point> = BTreeMap::new();
    for row in day.at("lanes").items() {
        let (model, Some(usd)) = (row.str_at("model"), row.at("usd").as_f64()) else {
            continue;
        };
        let p = out
            .entry(format!("{} {}", family(model), row.str_at("thread")))
            .or_default();
        let id = format!("{model} {}", row.str_at("version"));
        p.value += usd;
        p.n += row.at("replies").f();
        *p.models.entry(id.clone()).or_default() += usd;
        let rates = day.at("fleet_cost").at("rates").at(model);
        for (part, label) in [
            ("input", "uncached input"),
            ("output", "output"),
            ("cache_read", "context read back"),
        ] {
            *p.parts.entry(label.into()).or_default() +=
                rates.at(part).f() * row.at(part).f() / 1e6;
        }
        for (cause, c) in row.at("cache_write_by_cause").entries() {
            let usd = c.at("usd").f();
            let label = match cause.as_str() {
                "prefix_change" => "cache rewritten with no pause".to_string(),
                "tail" => "new text added to the context".to_string(),
                other => format!("cache written on {}", other.replace('_', " ")),
            };
            *p.parts.entry(label).or_default() += usd;
            if cause == "prefix_change" {
                *p.rewrites.entry(id.clone()).or_default() += usd;
            }
        }
    }
    out.retain(|_, p| p.n >= min && p.value > 0.0);
    for p in out.values_mut() {
        p.value /= p.n;
        p.parts.values_mut().for_each(|v| *v /= p.n);
    }
    out
}

/// The median of `(value, weight)` pairs: the value at which half the weight lies on each side.
fn weighted_median(mut v: Vec<(f64, f64)>) -> f64 {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = v.iter().map(|(_, w)| w).sum::<f64>() / 2.0;
    let mut seen = 0.0;
    for (value, w) in &v {
        seen += w;
        if seen >= half {
            return *value;
        }
    }
    0.0
}

/// A day's small landed tasks by "<family> size s": the median of its models' medians, weighted by their tasks, so one
/// task of a model the family rarely ran cannot move it (2026-12-29: one sonnet-5-6 task at $12.63 beside 27 at $1.14
/// read as a $1.55 mean, ar-11819). The other sizes are not alike enough to compare: on 12-10 a medium task rose 72%
/// while a reply cost the same. Every family is returned; the caller compares only those with enough tasks.
fn tasks(day: &Value) -> BTreeMap<String, Point> {
    let mut out: BTreeMap<String, Point> = BTreeMap::new();
    let mut medians: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for row in day
        .at("landed_tasks")
        .items()
        .iter()
        .filter(|r| r.str_at("size") == "s")
    {
        let (n, Some(usd)) = (row.at("tasks").f(), row.at("median_usd").as_f64()) else {
            continue;
        };
        let model = row.str_at("model");
        let key = format!("{} size s", family(model));
        let p = out.entry(key.clone()).or_default();
        p.n += n;
        *p.models.entry(model.into()).or_default() += usd * n;
        medians.entry(key).or_default().push((usd, n));
    }
    for (key, v) in medians {
        if let Some(p) = out.get_mut(&key) {
            p.value = weighted_median(v);
        }
    }
    out
}

#[derive(Default)]
struct Clean {
    points: VecDeque<Point>,
    tripped: usize,
}

#[derive(Default)]
struct Judged {
    worse: Vec<String>,
    said: Vec<String>,
    /// The lanes and task kinds with a finding: the day is no baseline for them, and only for them, so a dearer opus
    /// task does not cost the opus subagent lane its clean day (2026-12-29: 4 of 4 lost that way, ar-11819).
    tripped: BTreeSet<String>,
}

fn cents(usd: f64) -> String {
    format!("{:.1} cents", usd * 100.0)
}

/// What rose: the part of a reply that grew most, and the model now against the one the clean days ran.
fn why(now: &Point, clean: &VecDeque<Point>) -> String {
    let was = |part: &str| {
        clean
            .iter()
            .map(|p| p.parts.get(part).copied().unwrap_or(0.0))
            .sum::<f64>()
            / clean.len() as f64
    };
    let rises: BTreeMap<String, f64> = now
        .parts
        .iter()
        .map(|(k, v)| (k.clone(), v - was(k)))
        .collect();
    let mut out = String::new();
    if let Some((part, by)) = top(&rises).filter(|(_, by)| *by > 0.0) {
        out.push_str(&format!(", the largest part {part}, up {}", cents(by)));
    }
    let id = |p: &Point| {
        top(&p.models)
            .map(|(m, _)| m.to_string())
            .unwrap_or_default()
    };
    let (new, old) = (id(now), clean.back().map(id).unwrap_or_default());
    let model = |s: &str| s.split(' ').next().unwrap_or("").to_string();
    if model(&new) == model(&old) {
        out.push_str(&format!(", on {new}"));
    } else {
        out.push_str(&format!(", on {new}, which replaced {old}"));
    }
    out
}

impl Judged {
    fn trip(&mut self, key: &str, text: String) {
        self.worse.push(text);
        self.tripped.insert(key.to_string());
    }

    /// Cache rewritten with no pause is a fault at any price, so it needs no baseline.
    fn rewrites(&mut self, key: &str, p: &Point, limit: f64) {
        let share = 100.0 * p.rewrites.values().sum::<f64>() / (p.value * p.n);
        if share > limit {
            let who = top(&p.rewrites).map(|(m, _)| m).unwrap_or("?");
            self.trip(key, format!("{key}: {share:.0}% of its cost is cache rewritten with no pause to explain it (limit {limit:.0}%), most on {who}"));
        }
    }

    /// The day's value against the median of the clean days.
    fn compare(&mut self, key: &str, unit: &Unit, p: &Point, c: &Clean) {
        let (name, money) = (format!("{key} {}", unit.name), unit.money);
        let med = agent_core::median(&c.points.iter().map(|p| p.value).collect::<Vec<_>>())
            .filter(|_| c.points.len() >= MIN_CLEAN);
        let Some(med) = med else {
            if c.tripped >= MIN_CLEAN {
                self.worse.push(format!("{name}: no clean baseline to compare with, {} tripped (fix the cause, or accept the new cost with TOKENS_BASELINE_FROM)", c.tripped));
            } else {
                self.said.push(format!(
                    "{name} {} (baseline {} days)",
                    money(p.value),
                    c.points.len()
                ));
            }
            return;
        };
        let pct = 100.0 * (p.value - med) / med;
        let text = format!(
            "{name} {} against {} on clean days ({pct:+.0}%)",
            money(p.value),
            money(med)
        );
        if pct > unit.band {
            self.trip(key, text + &(unit.of)(p, &c.points));
        } else {
            self.said.push(text);
        }
    }
}

/// How a reply and a landed task differ: the name, the band, the money format and what a rise is made of.
struct Unit {
    name: &'static str,
    band: f64,
    money: fn(f64) -> String,
    of: fn(&Point, &VecDeque<Point>) -> String,
}

/// Judge one day against the clean days before it.
fn judge(day: &Value, clean: &BTreeMap<String, Clean>, b: &Bands) -> Judged {
    let mut j = Judged::default();
    let none = Clean::default();
    let reply = Unit {
        name: "reply",
        band: b.reply,
        money: cents,
        of: why,
    };
    for (key, p) in replies(day, b.replies) {
        j.rewrites(&key, &p, b.rewrite);
        j.compare(&key, &reply, &p, clean.get(&key).unwrap_or(&none));
    }
    let task = Unit {
        name: "landed task",
        band: b.task,
        money: |v| format!("${v:.2}"),
        of: |p, _| format!(", {} landed", p.n),
    };
    for (key, p) in tasks(day) {
        if p.n < b.tasks {
            j.said.push(format!(
                "{key} landed task: {} landed, not compared under {}",
                p.n, b.tasks
            ));
        } else {
            j.compare(&key, &task, &p, clean.get(&key).unwrap_or(&none));
        }
    }
    j
}

/// The day's cost and sessions, and the kind of work that grew most against the median of the days before.
fn volume(days: &[Value], day: &Value) -> String {
    let work = |d: &Value| -> BTreeMap<String, f64> {
        d.at("work")
            .items()
            .iter()
            .map(|r| {
                (
                    format!("{} {}", r.str_at("project"), r.str_at("work")),
                    r.at("usd").f(),
                )
            })
            .collect()
    };
    let before: Vec<_> = days.iter().map(work).collect();
    let rises: BTreeMap<String, f64> = work(day)
        .into_iter()
        .map(|(k, v)| {
            let was = agent_core::median(
                &before
                    .iter()
                    .map(|d| d.get(&k).copied().unwrap_or(0.0))
                    .collect::<Vec<_>>(),
            );
            (k, v - was.unwrap_or(0.0))
        })
        .collect();
    let total = day.at("fleet_cost").at("total");
    let mut out = format!(
        "the day: ${:.0} over {} sessions",
        total.at("usd").f(),
        total.at("sessions").f()
    );
    if let Some((k, by)) = top(&rises).filter(|(_, by)| *by > 0.0 && !before.is_empty()) {
        out.push_str(&format!(", the largest rise {k}, up ${by:.0}"));
    }
    out
}

/// Models with enough replies to compare and no price, so the check never reads clear on what it did not see.
fn unpriced(day: &Value, min: f64) -> Option<String> {
    let mut n: BTreeMap<&str, f64> = BTreeMap::new();
    for row in day
        .at("lanes")
        .items()
        .iter()
        .filter(|r| r.at("usd").as_f64().is_none())
    {
        *n.entry(row.str_at("model")).or_default() += row.at("replies").f();
    }
    let names: Vec<_> = n
        .iter()
        .filter(|(_, n)| **n >= min)
        .map(|(m, n)| format!("{m} ({n} replies)"))
        .collect();
    (!names.is_empty()).then(|| format!("no price for {}, so not compared", names.join(", ")))
}

/// Every snapshot since `from` is replayed, so a day is clean or not by the days before it, however long a rise lasts.
pub(super) fn check(files: &[PathBuf], newest: &Value, b: &Bands) -> (i32, String) {
    let date = newest.at("date").text();
    let end = files.len().saturating_sub(1);
    let days: Vec<_> = files[..end]
        .iter()
        .filter_map(|p| load(p))
        .filter(|d| !d.at("lanes").items().is_empty() && d.str_at("date") >= b.from.as_str())
        .collect();
    if newest.at("lanes").items().is_empty() {
        // A day every reader and peer answered for and the bill counts no session on is idle (2026-12-27); otherwise
        // an empty breakdown after the first one is a failed read. The bill prices the same scan, so an unread peer
        // (in errors) can zero it too.
        if newest.at("fleet_cost").at("total").at("sessions").as_f64() == Some(0.0)
            && newest.at("errors").items().is_empty()
        {
            return (
                0,
                format!("{date}: no session that day, nothing to compare"),
            );
        }
        return (
            if days.is_empty() { 0 } else { 2 },
            format!("{date}: no cost by model in this snapshot"),
        );
    }
    let mut clean: BTreeMap<String, Clean> = BTreeMap::new();
    for day in &days {
        let tripped = judge(day, &clean, b).tripped;
        let landed = tasks(day).into_iter().filter(|(_, p)| p.n >= b.tasks);
        for (key, p) in replies(day, b.replies).into_iter().chain(landed) {
            let out = tripped.contains(&key);
            let c = clean.entry(key).or_default();
            if out {
                c.tripped += 1;
                continue;
            }
            c.points.push_back(p);
            if c.points.len() > b.days {
                c.points.pop_front();
            }
        }
    }
    let mut j = judge(newest, &clean, b);
    let blind = unpriced(newest, b.replies);
    let code = if blind.is_some() { 2 } else { 0 };
    j.said.splice(0..0, blind.clone());
    if j.worse.is_empty() {
        return (code, format!("{date}: {}", j.said.join("; ")));
    }
    j.worse.extend(blind);
    let recent = &days[days.len().saturating_sub(b.days)..];
    (
        1,
        format!("{date}: {}; {}", j.worse.join("; "), volume(recent, newest)),
    )
}
