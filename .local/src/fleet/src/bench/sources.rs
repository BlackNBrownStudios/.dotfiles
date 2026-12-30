//! fleet-bench sources (sources_read.rs takes the reads): every claude-acct source over the last
//! queue window, and which source each session and each landed item spent from. `report` is
//! source_attr's object, `brief` is sources_json (that object without its per-session map) and
//! `table` is the table `sources` prints and the scorecard carries. Each prints what the jq it
//! replaced printed, byte for byte.
//!
//! Points and list dollars are VictoriaMetrics reads, since Prometheus keeps about 2 days and the
//! landed counts cover the whole window. Points are percent points of a source's own window: the
//! sum of every step's rise in its published used percent (a reset is a fall, so it adds nothing,
//! and the step it falls in loses what was spent after it). A pool's points hold its keys' spend,
//! so its landed counts its keys' items too. A session is on its harness's harnesses.json
//! `source`, or for claude and a harness with no source (claude-cloud) on its account (the outcome
//! row's config dir); an item on its agent's source, its `account:`, else its sessions'. An item
//! on none is counted by why: it names no session, none of its sessions has an outcome row yet (a
//! hand session's lands when it ends), or their rows name no account. A session's share of its
//! source's points is its share of the tokens all of that source's sessions in the window used: an
//! estimate, and the only per-session measure every harness records; tokens_total is the session's
//! whole life, so one that began before the window is over-weighted. Dollars: a Claude account's are
//! Claude Code's list-price cost counter by login email (null with no email), a dollar-capped
//! source's are its points of its budget (metered at the gateway), and a Codex or agy source's are
//! the sum of its priced sessions' outcome cost_usd: the harnesses.json price table, applied once
//! by agentctl-session-outcomes, which `agent-usage budget` sums too. Each part that cannot be read
//! is null.

use super::kpi::{dash, in_win, ratio, round_to, Obj};
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

type R<T> = Result<T, String>;

/// What sources_read.rs read. `None` is a read that failed (its command did not exit 0, or text that is no JSON
/// of the kind it reads), which the object's `read` says and the numbers it feeds read as null.
pub struct Inputs {
    pub now: i64,
    pub days: i64,
    /// BENCH_POINTS_STEP_MIN: the minutes between the samples a rise is summed over.
    pub step: i64,
    /// `claude-acct status --json`'s array.
    pub rows: Option<Vec<Value>>,
    /// Points by account, the earliest sample by account, list dollars by email, holds by source.
    pub pts: Option<Value>,
    pub first: Option<Value>,
    pub usd: Option<Value>,
    pub holds: Option<Value>,
    /// harnesses.json's `.harnesses | map_values(.source)`.
    pub harnesses: HashMap<String, Value>,
    /// The newest outcome row of each session, its text, by session id.
    pub outcomes: BTreeMap<String, String>,
    /// The done queue items of the window.
    pub items: Option<Vec<Value>>,
}

/// `jq -ce arrays`: the one array a reader printed; none when its text is no JSON or holds no
/// array, and none for several, which `--argjson` refused.
pub fn arrays(text: &str) -> Option<Vec<Value>> {
    let mut found = None;
    for r in json::stream(text) {
        if let Value::Arr(a) = r.ok()?.0 {
            found.replace(a).is_none().then_some(())?;
        }
    }
    found
}

/// `jq -ce objects`, as `arrays`.
pub fn object(text: &str) -> Option<Value> {
    let mut found = None;
    for r in json::stream(text) {
        let v = r.ok()?.0;
        if matches!(v, Value::Obj(_)) {
            found.replace(v).is_none().then_some(())?;
        }
    }
    found
}

/// harnesses.json's `.harnesses // {} | map_values(.source)`; nothing where jq cannot read it.
pub fn harnesses(f: &Path) -> HashMap<String, Value> {
    let Ok(text) = crate::outcomes::read(f) else {
        return HashMap::new();
    };
    let Some(Ok((v, _))) = json::stream(&text).next() else {
        return HashMap::new();
    };
    match v.or("harnesses", &Value::Obj(Vec::new())) {
        Value::Obj(kv)
            if kv
                .iter()
                .all(|(_, h)| matches!(h, Value::Obj(_) | Value::Null)) =>
        {
            kv.iter()
                .map(|(k, h)| (k.clone(), h.at("source").clone()))
                .collect()
        }
        _ => HashMap::new(),
    }
}

/// `sub("/+$"; "") | split("/") | last`: the last name of a path, none for a path of slashes.
fn last_segment(s: &str) -> Option<&str> {
    let t = s.trim_end_matches('/');
    if t.is_empty() {
        None
    } else {
        t.rsplit('/').next()
    }
}

fn ltrim_dot(s: &str) -> &str {
    s.strip_prefix('.').unwrap_or(s)
}

/// The key a claude row's config dir files it under: its last name less a leading dot, `claude`
/// for none (the default login).
fn dirkey(row: &Value) -> R<String> {
    match row.at("dir") {
        Value::Str(s) if !s.is_empty() => Ok(match last_segment(s) {
            Some(k) => ltrim_dot(k).to_string(),
            None => "null".into(),
        }),
        d if !d.truthy() || *d == super::vals::s("") => Ok("claude".into()),
        _ => Err("a source dir that is not a path".into()),
    }
}

/// `acct`'s key for an account value: `default` is `claude`, any other the last name of its path
/// less a leading dot.
fn acct_key(a: &Value) -> R<String> {
    match a {
        Value::Str(s) if s == "default" => Ok("claude".into()),
        Value::Str(s) => Ok(ltrim_dot(last_segment(s).unwrap_or("")).to_string()),
        v if !v.truthy() => Ok(String::new()),
        _ => Err("an account that is not a name".into()),
    }
}

/// The names that put a session or an item on a source.
struct Who<'a> {
    /// A claude row's config dir and name, each to its name.
    acct: HashMap<String, String>,
    harnesses: &'a HashMap<String, Value>,
}

impl Who<'_> {
    fn account(&self, a: &Value) -> R<Option<String>> {
        Ok(self.acct.get(&acct_key(a)?).cloned())
    }

    /// `$hs[$h] // (.account | acct)`: a harness with a source is on it, the rest on their account.
    fn harness(&self, h: &Value, account: &Value) -> R<Option<String>> {
        let Value::Str(name) = h else {
            return Err("a harness that is not a name".into());
        };
        match self.harnesses.get(name).filter(|v| v.truthy()) {
            Some(Value::Str(s)) => Ok(Some(s.clone())),
            Some(_) => Err("a harness source that is not a name".into()),
            None => self.account(account),
        }
    }

    /// A session row's source: its account for claude, else its harness's.
    fn on(&self, row: &Value) -> R<Option<String>> {
        let claude = super::vals::s("claude");
        let h = row.or("harness", &claude);
        if *h == claude {
            self.account(row.at("account"))
        } else {
            self.harness(h, row.at("account"))
        }
    }
}

/// An item's session ids.
fn sids(item: &Value) -> R<Vec<&str>> {
    match item.at("sessions") {
        Value::Str(s) => Ok(s.split(' ').filter(|x| !x.is_empty()).collect()),
        v if !v.truthy() => Ok(Vec::new()),
        _ => Err("an item whose sessions are not text".into()),
    }
}

/// A done item's source, or the reason it has none.
fn item_source(
    w: &Who,
    item: &Value,
    os: &BTreeMap<&str, Value>,
) -> R<(Option<String>, Option<&'static str>)> {
    let claude = super::vals::s("claude");
    let h = item.or("agent", &claude);
    let ids = sids(item)?;
    let src = if *h != claude {
        w.harness(h, item.at("account"))?
    } else if let Some(own) = w.account(item.at("account"))? {
        Some(own)
    } else {
        // the first of its sessions that has a source (every one is read, as the jq builds its list)
        let mut sessions = Vec::new();
        for id in &ids {
            if let Some(row) = os.get(id) {
                sessions.extend(w.on(row)?);
            }
        }
        sessions.into_iter().next()
    };
    if src.is_some() {
        return Ok((src, None));
    }
    let account = item.at("account");
    let why = if account.truthy() && *account != super::vals::s("") {
        "unknown_account"
    } else if ids.is_empty() {
        "no_session"
    } else if ids.iter().any(|id| os.contains_key(id)) {
        "no_account"
    } else {
        "no_outcome"
    };
    Ok((None, Some(why)))
}

/// A number a session row carries, `fallback` for none.
fn number(v: &Value, what: &str) -> R<f64> {
    v.as_f64().ok_or_else(|| format!("{what} is not a number"))
}

/// The sum of a source's values, added in the order they came as jq's `add` does.
fn add_to(m: &mut HashMap<String, f64>, k: &str, x: f64) {
    match m.get_mut(k) {
        Some(s) => *s += x,
        None => {
            m.insert(k.to_string(), x);
        }
    }
}

/// `$m[$k]`: a number the answer holds for a name, none for a missing one or an answer not read.
fn lookup(m: &Option<Value>, k: &str) -> R<Option<f64>> {
    match m.as_ref().map(|m| m.at(k)) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => number(v, "a VictoriaMetrics value").map(Some),
    }
}

fn round2(x: f64) -> f64 {
    round_to(x, 2).as_f64().unwrap_or(x)
}

/// A session of the window, with the source it ran on.
struct Ws {
    sid: String,
    src: String,
    w: f64,
    usd: Option<f64>,
}

/// The sessions updated in the window that have a source.
fn window_sessions(who: &Who, os: &BTreeMap<&str, Value>, since: i64, t: i64) -> R<Vec<Ws>> {
    let mut ws = Vec::new();
    for (sid, row) in os {
        if !in_win(row.at("updated_epoch"), since, t) {
            continue;
        }
        let Some(src) = who.on(row)? else { continue };
        let w = match row.at("tokens_total") {
            v if !v.truthy() => 0.0,
            v => number(v, "tokens_total")?,
        };
        let usd = match row.at("cost_usd") {
            Value::Null => None,
            v => Some(number(v, "cost_usd")?),
        };
        ws.push(Ws {
            sid: sid.to_string(),
            src,
            w,
            usd,
        });
    }
    Ok(ws)
}

/// Each session's source and its share of that source's points, by the tokens it used.
fn session_points(ws: &[Ws], pts: &Option<Value>) -> R<Obj> {
    let mut wsum = HashMap::new();
    for s in ws {
        add_to(&mut wsum, &s.src, s.w);
    }
    let mut sessions: Obj = Vec::new();
    for s in ws {
        let total = wsum.get(&s.src).copied().unwrap_or(0.0);
        let points = match lookup(pts, &s.src)? {
            Some(p) if total != 0.0 => Value::Num(p * s.w / total),
            _ => Value::Null,
        };
        let entry = Value::obj(vec![("source", super::vals::s(&s.src)), ("points", points)]);
        // the ids are the keys of a map, so none repeats
        sessions.push((s.sid.clone(), entry));
    }
    Ok(sessions)
}

/// The list dollars of each source's priced sessions.
fn priced_sums(ws: &[Ws]) -> HashMap<String, f64> {
    let mut priced = HashMap::new();
    for s in ws {
        if let Some(u) = s.usd {
            add_to(&mut priced, &s.src, u);
        }
    }
    priced
}

/// The landed items' sources (none for one on no source), and how many had each reason for none.
type Landed = (Vec<Option<String>>, BTreeMap<&'static str, f64>);

fn landed_items(who: &Who, items: &[Value], os: &BTreeMap<&str, Value>) -> R<Landed> {
    let mut landed = Vec::new();
    let mut why = BTreeMap::new();
    for item in items {
        if !matches!(item, Value::Obj(_) | Value::Null) {
            return Err("a queue item that is not an object".into());
        }
        if item.at("outcome") != &super::vals::s("landed") {
            continue;
        }
        let (src, reason) = item_source(who, item, os)?;
        landed.push(src);
        if let Some(r) = reason {
            *why.entry(r).or_insert(0.0) += 1.0;
        }
    }
    Ok((landed, why))
}

/// What a source spent, in dollars: its points of its budget, Claude Code's list cost by login
/// email, or its priced sessions' sum; none for any other kind or a part not read.
fn source_usd(i: &Inputs, r: &Value, p: Option<f64>, priced: Option<&f64>) -> R<Option<f64>> {
    let max = r.at("usd_max");
    let kind = r.at("kind").as_str();
    Ok(if *max != Value::Null {
        p.map(|p| number(max, "usd_max").map(|m| p * m / 100.0))
            .transpose()?
    } else if kind == Some("claude") {
        match (&i.usd, r.or("email", &super::vals::s("")).as_str()) {
            (Some(usd), Some(e)) if !e.is_empty() => Some(usd.at(e).as_f64().unwrap_or(0.0)),
            _ => None,
        }
    } else if matches!(kind, Some("codex" | "agy")) {
        priced.copied()
    } else {
        None
    })
}

/// What a point of a source buys: dollars, landed items, and its points per landed item; `l` is
/// none when the done items were not read.
fn per_point(d: Option<f64>, p: Option<f64>, l: Option<f64>) -> (Value, Value, Value) {
    let positive = p.unwrap_or(0.0) > 0.0;
    let usd = match (d, p) {
        (Some(d), Some(p)) if positive => Value::Num(round2(d / p)),
        _ => Value::Null,
    };
    let prs = match (l, p) {
        (Some(l), Some(p)) if positive => ratio(l, p),
        _ => Value::Null,
    };
    let points = match (l, p) {
        (Some(l), Some(p)) if l != 0.0 => Value::Num(round2(p / l)),
        _ => Value::Null,
    };
    (usd, prs, points)
}

/// One source's row: its points, dollars, landed count and what a point of it buys.
fn source_row(
    i: &Inputs,
    r: &Value,
    landed: &[Option<String>],
    priced: &HashMap<String, f64>,
    parent: &HashMap<&str, &Value>,
) -> R<Value> {
    let n = r.at("name").as_str().ok_or("a source with no name")?;
    let p = lookup(&i.pts, n)?.map(round2);
    let max = r.at("usd_max");
    let kind = r.at("kind").as_str();
    let d = source_usd(i, r, p, priced.get(n))?;
    let count = landed
        .iter()
        .filter(|s| match s {
            Some(s) => {
                s == n
                    || parent
                        .get(s.as_str())
                        .is_some_and(|p| **p == super::vals::s(n))
            }
            None => false,
        })
        .count() as f64;
    let l = i.items.is_some().then_some(count);
    let days = i.days as f64;
    let span = lookup(&i.first, n)?.map(|f| ((i.now as f64 - f) / 86400.0).min(days));
    let short = span.is_some_and(|s| s < days - i.step as f64 / 1440.0);
    let per = per_point(d, p, l);
    let hold = i.holds.as_ref().map(|h| h.at(n)).filter(|h| h.truthy());
    let usd_src = if *max != Value::Null {
        super::vals::s("gateway")
    } else if matches!(kind, Some("claude" | "codex" | "agy")) {
        super::vals::s("list")
    } else {
        Value::Null
    };
    Ok(Value::obj(vec![
        ("name", super::vals::s(n)),
        ("kind", r.at("kind").clone()),
        ("parent", r.at("parent").clone()),
        ("used", r.at("week_used").clone()),
        ("hold", hold.cloned().unwrap_or(Value::Null)),
        ("points", p.map_or(Value::Null, Value::Num)),
        (
            "points_days",
            span.map_or(Value::Null, |s| Value::Num(round2(s))),
        ),
        ("points_short", Value::Bool(short)),
        ("usd", d.map_or(Value::Null, |d| Value::Num(round2(d)))),
        ("usd_src", usd_src),
        ("landed", l.map_or(Value::Null, Value::Num)),
        ("usd_per_point", per.0),
        ("prs_per_point", per.1),
        ("points_per_pr", per.2),
    ]))
}

/// The claude rows' config dirs and names, each to its name.
fn who<'a>(rows: &[Value], harnesses: &'a HashMap<String, Value>) -> R<Who<'a>> {
    let mut acct = HashMap::new();
    for r in rows
        .iter()
        .filter(|r| r.at("kind") == &super::vals::s("claude"))
    {
        let name = r.at("name").as_str().ok_or("a source with no name")?;
        acct.insert(dirkey(r)?, name.to_string());
        acct.insert(name.to_string(), name.to_string());
    }
    Ok(Who { acct, harnesses })
}

/// source_attr's object over what sources_read.rs read; `Err` where its jq failed.
pub fn report(i: &Inputs) -> R<Value> {
    let none: Vec<Value> = Vec::new();
    let rows = i.rows.as_ref().unwrap_or(&none);
    if rows.iter().any(|r| !matches!(r, Value::Obj(_))) {
        return Err("a source that is not an object".into());
    }
    let who = who(rows, &i.harnesses)?;
    let mut os: BTreeMap<&str, Value> = BTreeMap::new();
    for (sid, text) in &i.outcomes {
        os.insert(
            sid,
            json::parse(text).ok_or("an outcome row that is not JSON")?,
        );
    }
    let ws = window_sessions(&who, &os, i.now - i.days * 86400, i.now)?;
    let sessions = session_points(&ws, &i.pts)?;
    let priced = priced_sums(&ws);
    let (landed, why) = landed_items(&who, i.items.as_deref().unwrap_or(&none), &os)?;
    let parent: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|r| Some((r.at("name").as_str()?, r.at("parent"))))
        .collect();
    let sources = (rows.iter())
        .map(|r| source_row(i, r, &landed, &priced, &parent))
        .collect::<R<Vec<_>>>()?;
    let read = |v: bool| Value::Bool(v);
    Ok(Value::obj(vec![
        ("days", Value::Num(i.days as f64)),
        (
            "read",
            Value::obj(vec![
                ("sources", read(i.rows.is_some())),
                ("points", read(i.pts.is_some())),
                ("points_start", read(i.first.is_some())),
                ("usd", read(i.usd.is_some())),
                ("holds", read(i.holds.is_some() && i.rows.is_some())),
                ("items", read(i.items.is_some())),
            ]),
        ),
        ("sessions", Value::Obj(sessions)),
        (
            "unattributed",
            i.items.as_ref().map_or(Value::Null, |_| {
                Value::Num(landed.iter().filter(|s| s.is_none()).count() as f64)
            }),
        ),
        (
            "unattributed_why",
            Value::Obj(
                why.into_iter()
                    .map(|(k, v)| (k.into(), Value::Num(v)))
                    .collect(),
            ),
        ),
        ("sources", Value::Arr(sources)),
    ]))
}

/// sources_json: the object less its sessions; `None` when the sources were unreadable.
pub fn brief(j: &Value) -> Option<Value> {
    if !j.at("read").at("sources").truthy() {
        return None;
    }
    match j {
        Value::Obj(kv) => Some(Value::Obj(
            kv.iter()
                .filter(|(k, _)| k != "sessions")
                .cloned()
                .collect(),
        )),
        _ => None,
    }
}

/// The lines that say a read failed, each with a blank line after it.
fn unread_notes(read: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut note = |text: &str| {
        out.push(text.to_string());
        out.push(String::new());
    };
    if !read.at("points").truthy() {
        note("- points: ? (VictoriaMetrics unreadable)");
    }
    if read.at("points").truthy() && !read.at("points_start").truthy() {
        note("- points window: ? (first-sample read failed, so a short series is not marked)");
    }
    if !read.at("holds").truthy() {
        note(
            "- holds: ? (fleet-dispatch provider-holds unreadable, so a held source reads as free)",
        );
    }
    if !read.at("items").truthy() {
        note("- landed: ? (the queue's done items unreadable, so no PR is counted)");
    }
    out
}

/// One source's line of the table; `days` is the window, which a short series is marked against.
fn table_row(s: &Value, days: &str) -> R<String> {
    // pd: a value, marked with the days its series covers when that is short of the window
    let pd = |v: String| {
        if v == "-" || !s.at("points_short").truthy() {
            v
        } else {
            format!("{v} ({}d of {days})", s.at("points_days").text())
        }
    };
    let used = match s.at("used") {
        Value::Null => "-".to_string(),
        v => format!("{}%", json::num(number(v, "used")?.floor())),
    };
    let hold = s.or("hold", &super::vals::s("-")).text();
    let usd = match s.at("usd") {
        Value::Null => "-".to_string(),
        u => {
            let text = format!("${} {}", u.text(), s.at("usd_src").text());
            if s.at("usd_src") == &super::vals::s("gateway") {
                pd(text)
            } else {
                text
            }
        }
    };
    let per_point = match s.at("usd_per_point") {
        Value::Null => "-".to_string(),
        v => pd(format!("${}", v.text())),
    };
    Ok(format!(
        "| {} | {} | {used} | {hold} | {} | {usd} | {} | {per_point} | {} | {} | {} |",
        s.at("name").text(),
        s.at("kind").text(),
        pd(dash(s.at("points"))),
        s.or("landed", &super::vals::s("?")).text(),
        pd(dash(s.at("prs_per_point"))),
        pd(dash(s.at("points_per_pr"))),
        s.or("parent", &super::vals::s("-")).text(),
    ))
}

/// The line that says how many landed items were on no source, and why.
fn unattributed_line(j: &Value) -> R<String> {
    let reasons: Vec<String> = match j.or("unattributed_why", &Value::Obj(Vec::new())) {
        Value::Obj(kv) => kv
            .iter()
            .map(|(k, v)| {
                let why = match k.as_str() {
                    "no_session" => "name no session",
                    "no_outcome" => {
                        "whose sessions have no outcome row yet (a hand session's lands when it ends)"
                    }
                    "no_account" => "whose sessions' outcome rows name no account",
                    "unknown_account" => "whose account is no source's",
                    other => other,
                };
                format!("{} {why}", v.text())
            })
            .collect(),
        _ => return Err("unattributed_why is not an object".into()),
    };
    Ok(format!(
        "- landed on no source: {} ({})",
        j.at("unattributed").text(),
        reasons.join(", ")
    ))
}

/// The table `sources` prints and the scorecard carries; `Err` where its jq failed.
pub fn table(j: &Value) -> R<String> {
    let days = j.at("days").text();
    let mut out = unread_notes(j.at("read"));
    out.push(
        "| Source | Kind | Used now | Hold | Points | Dollars | Landed | $ per point | PRs per point | Points per PR | Parent |"
            .into(),
    );
    out.push("|---|---|---|---|---|---|---|---|---|---|---|".into());
    for s in j.at("sources").items() {
        out.push(table_row(s, &days)?);
    }
    if json::cmp(j.at("unattributed"), &Value::Num(0.0)) == std::cmp::Ordering::Greater {
        out.push(String::new());
        out.push(unattributed_line(j)?);
    }
    Ok(out.iter().map(|l| l.clone() + "\n").collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn rows() -> Vec<Value> {
        json::stream(
            r#"[{"name":"main","kind":"claude","dir":"","email":"m@x","week_used":40.7,"usd_max":null,"parent":null},
 {"name":"bnb","kind":"claude","dir":"/h/.claude-bnb","email":"b@x","week_used":20,"usd_max":null,"parent":null},
 {"name":"codex","kind":"codex","dir":null,"email":null,"week_used":5,"usd_max":null,"parent":null},
 {"name":"lazer","kind":"litellm-team","dir":null,"email":null,"week_used":60,"usd_max":1000,"parent":null},
 {"name":"reserve","kind":"litellm-key","dir":null,"email":null,"week_used":50,"usd_max":200,"parent":"lazer"}]"#,
        )
        .next()
        .unwrap()
        .unwrap()
        .0
        .items()
        .to_vec()
    }

    fn done_items() -> Vec<Value> {
        json::stream(
            r#"{"slug":"a","account":"main","outcome":"landed"}
{"slug":"b","account":".claude-bnb","outcome":"landed"}
{"slug":"c","sessions":"s1","outcome":"landed"}
{"slug":"d","agent":"lazer-reserve","outcome":"landed"}
{"slug":"e","sessions":"s6","outcome":"landed"}
{"slug":"f","sessions":"gone","outcome":"landed"}
{"slug":"g","outcome":"landed"}
{"slug":"h","account":"nobody","outcome":"landed"}
{"slug":"i","account":"main","outcome":"failed"}"#,
        )
        .map(|r| r.unwrap().0)
        .collect()
    }

    fn inputs() -> Inputs {
        let t = 1_800_000_000;
        let row = |id: &str, extra: &str| {
            (
                id.to_string(),
                format!(
                    r#"{{"session_id":"{id}","updated_epoch":{},{extra}}}"#,
                    t - 3600
                ),
            )
        };
        Inputs {
            now: t,
            days: 7,
            step: 15,
            rows: Some(rows()),
            pts: Some(v(r#"{"main":10,"bnb":4,"reserve":5,"lazer":2}"#)),
            first: Some(v(&format!(
                r#"{{"main":{},"bnb":{}}}"#,
                t - 3 * 86400,
                t - 7 * 86400
            ))),
            usd: Some(v(r#"{"m@x":50,"b@x":30}"#)),
            holds: Some(v(r#"{"bnb":"until 5pm"}"#)),
            harnesses: [
                ("codex".to_string(), crate::bench::vals::s("codex")),
                (
                    "lazer-reserve".to_string(),
                    crate::bench::vals::s("reserve"),
                ),
                ("claude-cloud".to_string(), Value::Null),
            ]
            .into(),
            outcomes: [
                row("s1", r#""account":"claude-bnb","tokens_total":100"#),
                row("s2", r#""account":"claude","tokens_total":300"#),
                row("s3", r#""account":"claude","tokens_total":100"#),
                row(
                    "s4",
                    r#""harness":"codex","tokens_total":50,"cost_usd":3.5"#,
                ),
                row(
                    "s5",
                    r#""harness":"codex","tokens_total":50,"cost_usd":null"#,
                ),
                row("s6", r#""tokens_total":10"#),
            ]
            .into(),
            items: Some(done_items()),
        }
    }

    #[test]
    fn a_session_is_on_its_account_or_its_harness_source_and_takes_its_share_of_the_points() {
        let j = report(&inputs()).unwrap();
        assert_eq!(
            j.at("sessions").to_json(),
            r#"{"s1":{"source":"bnb","points":4},"s2":{"source":"main","points":7.5},"s3":{"source":"main","points":2.5},"s4":{"source":"codex","points":null},"s5":{"source":"codex","points":null}}"#
        );
    }

    #[test]
    fn an_item_is_on_its_agents_source_its_account_or_its_sessions_and_the_rest_are_counted_by_why()
    {
        let j = report(&inputs()).unwrap();
        assert_eq!(j.at("unattributed").to_json(), "4");
        assert_eq!(
            j.at("unattributed_why").to_json(),
            r#"{"no_account":1,"no_outcome":1,"no_session":1,"unknown_account":1}"#
        );
        let landed: Vec<String> = j
            .at("sources")
            .items()
            .iter()
            .map(|s| s.at("landed").to_json())
            .collect();
        // main (a), bnb (b and c), codex, lazer (its key reserve's d), reserve (d)
        assert_eq!(landed, ["1", "2", "0", "1", "1"]);
    }

    #[test]
    fn a_source_prices_its_points_by_its_kind() {
        let j = report(&inputs()).unwrap();
        let s = j.at("sources").items();
        assert_eq!(
            s[0].to_json(),
            r#"{"name":"main","kind":"claude","parent":null,"used":40.7,"hold":null,"points":10,"points_days":3,"points_short":true,"usd":50,"usd_src":"list","landed":1,"usd_per_point":5,"prs_per_point":0.1,"points_per_pr":10}"#
        );
        assert_eq!(s[1].at("hold").to_json(), r#""until 5pm""#);
        assert_eq!(s[1].at("points_short").to_json(), "false");
        // codex has no points: its dollars are its priced sessions', and no rate follows
        assert_eq!(s[2].at("usd").to_json(), "3.5");
        assert_eq!(s[2].at("usd_per_point").to_json(), "null");
        // a dollar-capped source's are its points of its budget
        assert_eq!(s[3].at("usd").to_json(), "20");
        assert_eq!(s[3].at("usd_src").to_json(), r#""gateway""#);
        assert_eq!(s[4].at("usd").to_json(), "10");
    }

    #[test]
    fn a_read_that_failed_reads_null_and_says_so() {
        let mut i = inputs();
        (i.pts, i.first, i.usd, i.holds) = (None, None, None, None);
        let j = report(&i).unwrap();
        assert_eq!(
            j.at("read").to_json(),
            r#"{"sources":true,"points":false,"points_start":false,"usd":false,"holds":false,"items":true}"#
        );
        let s = j.at("sources").items();
        assert_eq!(s[0].at("points").to_json(), "null");
        assert_eq!(s[0].at("usd").to_json(), "null");
        assert_eq!(s[0].at("points_short").to_json(), "false");
        i.rows = None;
        let j = report(&i).unwrap();
        assert_eq!(j.at("sources").to_json(), "[]");
        assert_eq!(brief(&j), None, "unreadable sources have no brief");
    }

    #[test]
    fn the_brief_drops_the_sessions_and_the_table_marks_a_short_series() {
        let j = report(&inputs()).unwrap();
        let b = brief(&j).unwrap();
        assert_eq!(b.at("sessions"), &Value::Null);
        let t = table(&b).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            lines[2],
            "| main | claude | 40% | - | 10 (3d of 7) | $50 list | 1 | $5 (3d of 7) | 0.1 (3d of 7) | 10 (3d of 7) | - |"
        );
        assert_eq!(
            lines[3],
            "| bnb | claude | 20% | until 5pm | 4 | $30 list | 2 | $7.5 | 0.5 | 2 | - |"
        );
        assert_eq!(
            lines[lines.len() - 1],
            "- landed on no source: 4 (1 whose sessions' outcome rows name no account, 1 whose sessions have no outcome row yet (a hand session's lands when it ends), 1 name no session, 1 whose account is no source's)"
        );
    }

    #[test]
    fn the_table_says_what_it_could_not_read() {
        let mut i = inputs();
        (i.pts, i.holds) = (None, None);
        let t = table(&report(&i).unwrap()).unwrap();
        assert!(t.starts_with(
            "- points: ? (VictoriaMetrics unreadable)\n\n- holds: ? (fleet-dispatch provider-holds unreadable, so a held source reads as free)\n\n| Source |"
        ), "{t}");
        let mut i = inputs();
        i.items = None;
        let j = report(&i).unwrap();
        assert_eq!(j.at("unattributed"), &Value::Null, "no count, not 0");
        let t = table(&j).unwrap();
        assert!(
            t.starts_with("- landed: ? (the queue's done items unreadable"),
            "{t}"
        );
        assert!(
            t.contains(
                "| main | claude | 40% | - | 10 (3d of 7) | $50 list | ? | $5 (3d of 7) | - | - | - |"
            ),
            "{t}"
        );
        let mut i = inputs();
        i.first = None;
        let t = table(&report(&i).unwrap()).unwrap();
        assert!(
            t.starts_with("- points window: ? (first-sample read failed"),
            "{t}"
        );
    }

    #[test]
    fn a_dir_or_account_that_is_no_name_fails_the_read() {
        let mut i = inputs();
        i.outcomes.insert(
            "s7".into(),
            r#"{"session_id":"s7","updated_epoch":1799999000,"account":5}"#.into(),
        );
        assert!(report(&i).is_err());
    }

    #[test]
    fn the_default_account_and_a_path_account_resolve_to_their_source() {
        assert_eq!(
            acct_key(&crate::bench::vals::s("default")).unwrap(),
            "claude"
        );
        assert_eq!(
            acct_key(&crate::bench::vals::s("/h/.claude-bnb/")).unwrap(),
            "claude-bnb"
        );
        assert_eq!(acct_key(&Value::Null).unwrap(), "");
        assert_eq!(dirkey(&v(r#"{"dir":"/"}"#)).unwrap(), "null");
        assert_eq!(dirkey(&v(r#"{"dir":""}"#)).unwrap(), "claude");
    }
}
