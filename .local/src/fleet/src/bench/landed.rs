//! fleet-bench landed (gathered by native/reds/gather.rs landed_verb): every queue item of a
//! project finished ok with a PR in the last N days, each tagged with what it is, where its row
//! came from and what it was for, then scored by those three. Each prints what the jq it
//! replaced printed, byte for byte.
//!
//! kind is the item's type (the row grammar's, which agent-queue add records), else `plan phase`
//! for an item of a plan chain, else `untyped`. source is its board row's (`row_source`, the rule
//! inflow counts by; `no row`). target is the first that holds: kpi (a claim in effect.jsonl names
//! its row or `item:<slug>`, or the row carried `#kpi/`), red, requested (`#requested` or
//! `#why/requested`), `why/<reason>` (the last `#why/` the row carried), else the ask behind the item
//! (`Asks`: its plan's other phases' rows, then what filed it: the human is requested, a board row or
//! an item is that one's target, a session is session), none. The row's tags are folded from its
//! ingest events in order: the text an add or file wrote, then each tagged event's `+#` and `-#`,
//! and the board line a start, run, done, edit, unstart or reopen wrote (a row inbox-triage filed
//! carries its `#why/` and priority only there: its filed event holds the line as the outbox wrote
//! it, ar-8777). Tags only ever add from such a line.

use super::churn::set;
use super::events::{id_num, row_source};
use super::items::{self, Outcomes};
use super::kpi::{ratio, round_to};
use fleet_base::json::{self, Value};
use std::collections::HashMap;
use std::fmt::Write as _;

/// The actions of the events that say where a row came from or what it is for: added, filed,
/// tagged, and those whose board line a row's tags are also read from.
const ACTIONS: [&str; 9] = [
    "added",
    "filed",
    "tagged",
    "started",
    "running",
    "done",
    "edited",
    "unstarted",
    "reopened",
];

/// The chain event log's events of `ACTIONS` with an id and a from, one a line.
pub fn events(log: &str) -> Vec<Value> {
    let needles: Vec<String> = ACTIONS
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    log.split('\n')
        .filter(|l| needles.iter().any(|n| l.contains(n.as_str())))
        .filter_map(json::parse)
        .filter(|e| matches!(e, Value::Obj(_)) && set(e.at("id")) && set(e.at("from")))
        .collect()
}

/// What the report reads.
pub struct Inputs<'a> {
    pub project: &'a str,
    pub days: i64,
    pub now: i64,
    pub items: &'a [Value],
    pub events: &'a [Value],
    pub outcomes: &'a Outcomes,
    /// effect.jsonl's claims and verdicts
    pub effect: &'a [Value],
    pub reds: HashMap<String, Value>,
    pub reds_read: bool,
}

type Class = fn(u8) -> bool;

/// Every `<lead>(why/[a-z-]+|kpi/[a-z0-9_]+|requested)\b` in `text`, as jq's `scan` finds them: the
/// tag, after `lead`, in order, none overlapping.
fn tags(text: &str, lead: &str) -> Vec<String> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    // `\b` at `end`: a word character on one side only
    let boundary =
        |end: usize| word(text[..end].chars().next_back()) != word(text[end..].chars().next());
    let classes: [(&str, Class); 3] = [
        ("why/", |c| c.is_ascii_lowercase() || c == b'-'),
        ("kpi/", |c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'
        }),
        ("requested", |_| false),
    ];
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    'scan: while i < b.len() {
        if text.is_char_boundary(i) && text[i..].starts_with(lead) {
            let at = i + lead.len();
            for (pre, class) in classes {
                if !text[at..].starts_with(pre) {
                    continue;
                }
                let from = at + pre.len();
                let run = if pre == "requested" {
                    0
                } else {
                    b[from..].iter().take_while(|&&c| class(c)).count()
                };
                // the longest run whose end is a word edge; `requested` has no run to give back
                let lens: Vec<usize> = if pre == "requested" {
                    vec![0]
                } else {
                    (1..=run).rev().collect()
                };
                if let Some(len) = lens.into_iter().find(|len| boundary(from + len)) {
                    out.push(text[at..from + len].to_string());
                    i = from + len;
                    continue 'scan;
                }
            }
        }
        i += 1;
    }
    out
}

/// `. - $drop + $add`: the tags without any of `drop`, then `add` appended.
fn swap(have: Vec<String>, drop: &[String], add: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = have.into_iter().filter(|t| !drop.contains(t)).collect();
    out.extend(add);
    out
}

/// The tags a row carries now, folded from its events, oldest first.
fn fold(evs: &[&Value]) -> Vec<String> {
    let mut sorted = evs.to_vec();
    sorted.sort_by(|a, b| json::cmp(a.at("ts"), b.at("ts")));
    let mut have = Vec::new();
    for e in sorted {
        let text = |k: &str| e.or(k, &Value::Null).as_str().unwrap_or("").to_string();
        have = if e.at("action").as_str() == Some("tagged") {
            let why = text("why");
            let (add, drop) = (tags(&why, "+#"), tags(&why, "-#"));
            let mut gone = drop;
            gone.extend(add.iter().cloned());
            swap(have, &gone, add)
        } else {
            let add = tags(&text("text"), "#");
            swap(have, &add.clone(), add)
        };
    }
    have
}

/// `.id | sub("-[0-9]+$"; "")`.
fn series_id(id: &str) -> &str {
    match (id.rsplit_once('-'), id_num(id)) {
        (Some((head, _)), Some(_)) => head,
        _ => id,
    }
}

/// `tonumber?` of a queue value: a number as it is, a string that is one, nothing else.
fn tonumber(v: &Value) -> Option<Value> {
    match v {
        Value::Num(_) | Value::Lit(..) => Some(v.clone()),
        Value::Str(s) => json::parse(s).filter(|n| n.as_f64().is_some()),
        _ => None,
    }
}

/// The sum of a per-row dollar figure, a row without one counting 0.
fn sum(rows: &[&Row], f: impl Fn(&Row) -> Option<f64>) -> f64 {
    rows.iter()
        .map(|r| f(r).unwrap_or(0.0))
        .fold(0.0, |a, b| a + b)
}

/// A landed item as the report scores it.
struct Row<'a> {
    item: &'a Value,
    row: Option<String>,
    kind: String,
    source: Value,
    target: String,
    cost: Option<Value>,
    work_min: Value,
    reverted: bool,
    kpis: Vec<(Value, Value)>,
    red: Option<Value>,
}

impl Row<'_> {
    fn to_value(&self) -> Value {
        let s = |t: &str| Value::Str(t.to_string());
        Value::Obj(vec![
            ("slug".into(), self.item.at("slug").clone()),
            ("row".into(), self.row.as_deref().map_or(Value::Null, s)),
            ("pr".into(), self.item.at("pr").clone()),
            ("finished".into(), self.item.at("finished").clone()),
            ("kind".into(), s(&self.kind)),
            ("source".into(), self.source.clone()),
            ("target".into(), s(&self.target)),
            ("cost_usd".into(), self.cost.clone().unwrap_or(Value::Null)),
            ("work_min".into(), self.work_min.clone()),
            ("reverted".into(), Value::Bool(self.reverted)),
            (
                "kpis".into(),
                Value::Arr(
                    self.kpis
                        .iter()
                        .map(|(k, v)| {
                            Value::Obj(vec![
                                ("kpi".into(), k.clone()),
                                ("verdict".into(), v.clone()),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("red".into(), self.red.clone().unwrap_or(Value::Null)),
        ])
    }

    fn dollars(&self) -> Option<f64> {
        self.cost.as_ref().and_then(Value::as_f64)
    }
}

/// The groups of `rows` by `key`, in jq's `group_by` order.
fn group<'a, 'b>(
    rows: &'b [Row<'a>],
    key: impl Fn(&Row) -> Value,
) -> Vec<(Value, Vec<&'b Row<'a>>)> {
    let mut keyed: Vec<(Value, &Row)> = rows.iter().map(|r| (key(r), r)).collect();
    keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
    let mut out: Vec<(Value, Vec<&Row>)> = Vec::new();
    for (k, r) in keyed {
        match out.last_mut() {
            Some((last, g)) if *last == k => g.push(r),
            _ => out.push((k, vec![r])),
        }
    }
    out
}

/// `score($k)`: the rows grouped by one field, most landed first.
fn score(i: &Inputs, rows: &[Row], field: &str, key: impl Fn(&Row) -> Value, total: f64) -> Value {
    let n = rows.len() as f64;
    let mut groups = group(rows, key);
    groups.sort_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then_with(|| json::cmp(&a.0, &b.0))
    });
    let count =
        |g: &[&Row], f: &dyn Fn(&Row) -> bool| Value::Num(g.iter().filter(|r| f(r)).count() as f64);
    let verdicts = |g: &[&Row], v: &str| {
        Value::Num(
            g.iter()
                .flat_map(|r| r.kpis.iter())
                .filter(|k| k.1.as_str() == Some(v))
                .count() as f64,
        )
    };
    Value::Arr(
        groups
            .iter()
            .map(|(k, g)| {
                let c = sum(g, |r| r.dollars());
                let read = |f: Value| if i.reds_read { f } else { Value::Null };
                Value::Obj(vec![
                    (field.to_string(), k.clone()),
                    ("landed".into(), Value::Num(g.len() as f64)),
                    ("share".into(), ratio(g.len() as f64, n)),
                    ("cost_usd".into(), round_to(c, 2)),
                    ("cost_share".into(), ratio(c, total)),
                    ("priced".into(), count(g, &|r| r.cost.is_some())),
                    ("held".into(), count(g, &|r| !r.reverted)),
                    ("reverted".into(), count(g, &|r| r.reverted)),
                    (
                        "kpi_claims".into(),
                        Value::Num(g.iter().map(|r| r.kpis.len()).sum::<usize>() as f64),
                    ),
                    ("kpi_improved".into(), verdicts(g, "improved")),
                    ("kpi_regressed".into(), verdicts(g, "regressed")),
                    ("kpi_pending".into(), verdicts(g, "pending")),
                    ("reds".into(), count(g, &|r| r.red.is_some())),
                    (
                        "reds_fixed".into(),
                        read(count(g, &|r| {
                            r.red.as_ref().and_then(Value::as_str) == Some("fixed")
                        })),
                    ),
                    (
                        "reds_back".into(),
                        read(count(g, &|r| r.red.as_ref().is_some_and(items::red_again))),
                    ),
                ])
            })
            .collect(),
    )
}

/// `$p`'s earliest added, filed or tagged event day (`.ts[0:10] | min` over them): null when one
/// has no ts, and an error for one whose ts is not a string.
fn began(ev: &[Value]) -> Result<Value, String> {
    let mut days = Vec::new();
    let mut missing = false;
    let dated = ev
        .iter()
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed" | "tagged")));
    for e in dated {
        match e.at("ts") {
            Value::Null => missing = true,
            Value::Str(s) => days.push(s.chars().take(10).collect::<String>()),
            _ => return Err("an ingest event's ts is not a string".into()),
        }
    }
    if missing {
        return Ok(Value::Null);
    }
    Ok(days.into_iter().min().map_or(Value::Null, Value::Str))
}

/// The `owner:id` board row a queue item works: its row, else the `board:` it came from; none
/// for an item with neither, as jq's `rowkey` is empty then (so a select on it drops the item).
fn rowkey(it: &Value) -> Option<String> {
    match it.at("row") {
        r if r.truthy() => Some(r.text()),
        _ => it
            .at("from")
            .as_str()
            .and_then(|f| f.strip_prefix("board:"))
            .map(str::to_string),
    }
}

/// What a row's tags say it is for: kpi, requested, or its last `why/`; none when they say nothing.
fn tag_target(tags: &[String]) -> Option<String> {
    let why = tags.iter().rfind(|t| t.starts_with("why/"));
    if tags.iter().any(|t| t.starts_with("kpi/")) {
        Some("kpi".into())
    } else if tags.iter().any(|t| t == "requested")
        || why.map(String::as_str) == Some("why/requested")
    {
        Some("requested".into())
    } else {
        why.cloned()
    }
}

/// The ask behind an item whose own row names no target (ar-8068): the other phases of its plan by
/// their rows, then what filed it. Reads tags and kpi claims on a row id only, never red.
struct Asks<'a> {
    items: &'a [&'a Value],
    by: &'a HashMap<String, Vec<&'a Value>>,
    claims: &'a [&'a Value],
}

impl Asks<'_> {
    /// A row key's kpi claim or tags as a target, none when it names none.
    fn row_target(&self, rk: &str) -> Option<String> {
        let rid = rk.split(':').nth(1);
        if rid.is_some() && self.claims.iter().any(|c| c.at("subject").as_str() == rid) {
            return Some("kpi".into());
        }
        tag_target(&fold(self.by.get(rk).map_or(&[][..], Vec::as_slice)))
    }

    fn of_row(&self, it: &Value) -> Option<String> {
        let rk = rowkey(it).filter(|rk| !rk.is_empty())?;
        self.row_target(&rk)
    }

    /// An item's plan, then what filed it; `d` bounds the climb through boards and items.
    fn ask_target(&self, it: &Value, d: u32) -> Option<String> {
        if let Some(t) = self.of_row(it) {
            return Some(t);
        }
        let plan = it.at("plan");
        if plan.truthy() {
            let phase = self
                .items
                .iter()
                .filter(|o| o.at("plan") == plan)
                .find_map(|o| self.of_row(o));
            if phase.is_some() {
                return phase;
            }
        }
        let from = it
            .at("from")
            .as_str()
            .filter(|_| it.at("from").truthy())
            .unwrap_or("");
        if from == "human" {
            Some("requested".into())
        } else if let Some(k) = from.strip_prefix("board:") {
            let filer = by_first(self.by.get(k).map_or(&[][..], Vec::as_slice));
            self.row_target(k).or_else(|| {
                if d == 0 {
                    return None;
                }
                self.items
                    .iter()
                    .filter(|o| {
                        o.at("slug") != it.at("slug")
                            && rowkey(o).is_some_and(|rk| rk == k || *o.at("slug") == filer)
                    })
                    .find_map(|o| self.ask_target(o, d - 1))
            })
        } else if let Some(slug) = from.strip_prefix("item:").filter(|_| d > 0) {
            self.items
                .iter()
                .filter(|o| o.at("slug").as_str() == Some(slug))
                .find_map(|o| self.ask_target(o, d - 1))
        } else if from == "session" {
            Some("session".into())
        } else {
            None
        }
    }
}

/// `.by` of the first added or filed event of a row, in the order the log holds them.
fn by_first(evs: &[&Value]) -> Value {
    evs.iter()
        .find(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .map_or(Value::Null, |e| e.at("by").clone())
}

/// The lowest id number the record minted per project and id prefix: a triage file can carry the
/// id of another board.
fn logged_ids(events: &[Value]) -> Result<HashMap<String, Option<f64>>, String> {
    let mut logged: HashMap<String, Option<f64>> = HashMap::new();
    for e in events
        .iter()
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
    {
        let id = e
            .at("id")
            .as_str()
            .ok_or("an ingest event's id is not a string")?;
        let low = logged
            .entry(format!("{}:{}", e.at("from").text(), series_id(id)))
            .or_default();
        *low = match (*low, id_num(id)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    Ok(logged)
}

/// The effect rows of one type that name a subject and a kpi.
fn effect_of<'a>(effect: &'a [Value], kind: &str) -> Vec<&'a Value> {
    effect
        .iter()
        .filter(|e| {
            e.at("subject").truthy() && e.at("kpi").truthy() && e.at("type").as_str() == Some(kind)
        })
        .collect()
}

/// The newest verdict of each `<subject> <kpi>`.
fn verdicts(effect: &[Value]) -> HashMap<String, &Value> {
    let mut vs = effect_of(effect, "verdict");
    let key = |e: &Value| Value::Arr(vec![e.at("subject").clone(), e.at("kpi").clone()]);
    vs.sort_by(|a, b| json::cmp(&key(a), &key(b)));
    let mut verdict: HashMap<String, &Value> = HashMap::new();
    let mut at = 0;
    while at < vs.len() {
        let end = (at..vs.len())
            .find(|&j| key(vs[j]) != key(vs[at]))
            .unwrap_or(vs.len());
        let mut g = vs[at..end].to_vec();
        g.sort_by(|a, b| json::cmp(a.at("at"), b.at("at")));
        let last = g[g.len() - 1];
        verdict.insert(
            format!("{} {}", last.at("subject").text(), last.at("kpi").text()),
            last.at("verdict"),
        );
        at = end;
    }
    verdict
}

/// What every row of one report reads.
struct Ctx<'a> {
    i: &'a Inputs<'a>,
    by: HashMap<String, Vec<&'a Value>>,
    logged: HashMap<String, Option<f64>>,
    claims: Vec<&'a Value>,
    verdict: HashMap<String, &'a Value>,
}

/// The first added or filed event of a row, oldest by ts.
fn first_event<'a>(evs: &[&'a Value]) -> Option<&'a Value> {
    let mut a: Vec<&Value> = evs
        .iter()
        .copied()
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .collect();
    a.sort_by(|x, y| json::cmp(x.at("ts"), y.at("ts")));
    a.first().copied()
}

/// A red item: its red tag, a `red(` task, or a reds row.
fn is_red(it: &Value, red_out: Option<&Value>) -> bool {
    let text = |k: &str| it.or(k, &Value::Null).as_str().unwrap_or("").to_string();
    text("tags").split(' ').any(|t| t == "red")
        || text("task").starts_with("red(")
        || red_out.is_some_and(|o| o != &Value::Null)
}

/// The item's type, else `plan phase` for a plan's phase, else `untyped`.
fn kind_of(it: &Value) -> String {
    if set(it.at("type")) {
        it.at("type").text()
    } else if set(it.at("plan")) {
        "plan phase".into()
    } else {
        "untyped".into()
    }
}

/// Dollars: the gateway's figure beats the list price.
fn cost_of(it: &Value) -> Option<Value> {
    [it.at("gateway_cost_usd"), it.at("cost_usd")]
        .into_iter()
        .filter(|v| **v != Value::Null && **v != Value::Str(String::new()))
        .filter_map(tonumber)
        .next()
}

impl<'a> Ctx<'a> {
    fn new(i: &'a Inputs<'a>) -> Result<Ctx<'a>, String> {
        let mut by: HashMap<String, Vec<&Value>> = HashMap::new();
        for e in i.events {
            by.entry(format!("{}:{}", e.at("from").text(), e.at("id").text()))
                .or_default()
                .push(e);
        }
        Ok(Ctx {
            i,
            by,
            logged: logged_ids(i.events)?,
            claims: effect_of(i.effect, "claim"),
            verdict: verdicts(i.effect),
        })
    }

    /// The kpi claims that name the row's id or the item, each with its newest verdict.
    fn kpis(&self, it: &Value, rid: Option<&str>) -> Vec<(Value, Value)> {
        let subject = format!("item:{}", it.at("slug").text());
        let mut kc: Vec<&Value> = self
            .claims
            .iter()
            .copied()
            .filter(|c| {
                rid.is_some_and(|r| c.at("subject").as_str() == Some(r))
                    || c.at("subject").as_str() == Some(subject.as_str())
            })
            .collect();
        kc.sort_by(|a, b| json::cmp(a.at("kpi"), b.at("kpi")));
        kc.dedup_by(|b, a| a.at("kpi") == b.at("kpi"));
        kc.iter()
            .map(|c| {
                let key = format!("{} {}", c.at("subject").text(), c.at("kpi").text());
                let v = self.verdict.get(&key).filter(|v| v.truthy());
                (
                    c.at("kpi").clone(),
                    v.map_or(Value::Str("pending".into()), |v| (*v).clone()),
                )
            })
            .collect()
    }

    /// The board row's source: `no row`, else `row_source`.
    fn source(&self, rk: &str, first: Option<&Value>) -> Result<Value, String> {
        if rk.is_empty() {
            return Ok(Value::Str("no row".into()));
        }
        let mut parts = rk.split(':');
        let (rp, rid) = (parts.next().unwrap_or(""), parts.next());
        let rid = rid.ok_or("a queue item's row has no id")?;
        let key = format!("{}:{}", rp, series_id(rid));
        let low = self.logged.get(&key).copied().flatten().unwrap_or(0.0);
        Ok(row_source(
            first,
            &Value::Null,
            low,
            &Value::Str(rid.into()),
        ))
    }

    /// The item as the report scores it.
    fn row(&self, it: &'a Value, asks: &Asks) -> Result<Row<'a>, String> {
        let i = self.i;
        let rk = rowkey(it).unwrap_or_default();
        let rid = rk.split(':').nth(1);
        let evs = self.by.get(&rk).map_or(&[][..], Vec::as_slice);
        let tags = fold(evs);
        let kpis = self.kpis(it, rid);
        let red_out = it.at("slug").as_str().and_then(|s| i.reds.get(s));
        let isred = is_red(it, red_out);
        let pk = items::prkeys(it);
        let reverted = items::sids(it).iter().any(|s| {
            i.outcomes
                .get(s)
                .is_some_and(|o| items::reverted(o.at("prs").items(), &pk))
        });
        let target = if !kpis.is_empty() || tags.iter().any(|t| t.starts_with("kpi/")) {
            "kpi".to_string()
        } else if isred {
            "red".into()
        } else {
            tag_target(&tags)
                .or_else(|| asks.ask_target(it, 2))
                .unwrap_or_else(|| "none".into())
        };
        Ok(Row {
            item: it,
            source: self.source(&rk, first_event(evs))?,
            row: (!rk.is_empty()).then_some(rk),
            kind: kind_of(it),
            target,
            cost: cost_of(it),
            work_min: tonumber(it.or("work_min", &Value::Str(String::new())))
                .unwrap_or(Value::Null),
            reverted,
            kpis,
            red: isred.then(|| {
                red_out
                    .filter(|o| o.truthy())
                    .cloned()
                    .unwrap_or(Value::Str("unread".into()))
            }),
        })
    }
}

/// The report. An item whose row or an ingest event the jq could not read fails it.
pub fn report(i: &Inputs) -> Result<Value, String> {
    let since = i.now - i.days * 86400;
    let began = began(i.events)?;
    let ctx = Ctx::new(i)?;
    let objs = items::objects(i.items)?;
    let asks = Asks {
        items: &objs,
        by: &ctx.by,
        claims: &ctx.claims,
    };
    let mut rows = Vec::new();
    for &it in &objs {
        let finished = items::ep(it.at("finished"));
        if it.at("project").as_str() == Some(i.project)
            && items::landed(it)
            && finished.is_some_and(|f| f >= since && f <= i.now)
        {
            rows.push(ctx.row(it, &asks)?);
        }
    }
    let total = sum(&rows.iter().collect::<Vec<_>>(), |r| r.dollars());
    let by_field = |f: &str, key: &dyn Fn(&Row) -> Value| score(i, &rows, f, key, total);
    Ok(Value::Obj(vec![
        ("project".into(), Value::Str(i.project.into())),
        ("days".into(), Value::Num(i.days as f64)),
        ("ingest_since".into(), began),
        ("landed".into(), Value::Num(rows.len() as f64)),
        ("cost_usd".into(), round_to(total, 2)),
        (
            "priced".into(),
            Value::Num(rows.iter().filter(|r| r.cost.is_some()).count() as f64),
        ),
        ("reds_read".into(), Value::Bool(i.reds_read)),
        (
            "by_kind".into(),
            by_field("kind", &|r| Value::Str(r.kind.clone())),
        ),
        (
            "by_source".into(),
            by_field("source", &|r| r.source.clone()),
        ),
        (
            "by_target".into(),
            by_field("target", &|r| Value::Str(r.target.clone())),
        ),
        (
            "rows".into(),
            Value::Arr(rows.iter().map(Row::to_value).collect()),
        ),
    ]))
}

fn c(a: &Value, b: &Value) -> String {
    if b.as_f64() == Some(0.0) {
        "-".into()
    } else {
        format!("{}/{}", a.text(), b.text())
    }
}

/// A group's table row cells after its name.
fn cells(g: &Value) -> String {
    let at = |k: &str| g.at(k);
    let kpi = if at("kpi_claims").as_f64() == Some(0.0) {
        "-".to_string()
    } else {
        format!(
            "{} ({} improved, {} regressed, {} pending)",
            at("kpi_claims").text(),
            at("kpi_improved").text(),
            at("kpi_regressed").text(),
            at("kpi_pending").text()
        )
    };
    let reds = if at("reds").as_f64() == Some(0.0) {
        "-".to_string()
    } else if at("reds_fixed") == &Value::Null {
        format!("{} (?)", at("reds").text())
    } else {
        format!(
            "{} ({} fixed, {} red again)",
            at("reds").text(),
            at("reds_fixed").text(),
            at("reds_back").text()
        )
    };
    let share = |k: &str| {
        if at(k).truthy() {
            at(k).text()
        } else {
            "-".into()
        }
    };
    format!(
        "{} | {} | ${} | {} | {} | {} | {}",
        at("landed").text(),
        share("share"),
        at("cost_usd").text(),
        share("cost_share"),
        c(at("held"), at("landed")),
        kpi,
        reds
    )
}

/// The report as `fleet-bench landed` prints it, one table per split.
pub fn table(j: &Value) -> String {
    let since = if j.at("ingest_since").truthy() {
        j.at("ingest_since").text()
    } else {
        "nowhere".into()
    };
    let mut out = format!(
        "landed {}: {} items finished ok with a PR in the last {} days, ${} ({} priced). Source reads the chain event log, which starts {}: a row filed before it is pre-log.\n",
        j.at("project").text(), j.at("landed").text(), j.at("days").text(), j.at("cost_usd").text(), j.at("priced").text(), since
    );
    for (field, name, rows) in [
        ("kind", "Kind", "by_kind"),
        ("source", "Source", "by_source"),
        ("target", "Target", "by_target"),
    ] {
        let _ = write!(out, "\nBy {name}:\n\n| {} | Landed | Share | Cost | Cost share | Held | KPI claims | Reds |\n|---|---|---|---|---|---|---|---|\n", name.to_ascii_lowercase());
        for g in j.at(rows).items() {
            let _ = writeln!(out, "| {} | {} |", g.at(field).text(), cells(g));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    fn vals(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| json::parse(l).unwrap()).collect()
    }

    #[test]
    fn tags_are_the_why_kpi_and_requested_marks_with_their_word_edge() {
        assert_eq!(
            tags("fix #why/upkeep #high #requested", "#"),
            ["why/upkeep", "requested"]
        );
        assert_eq!(
            tags("+#why/fault +#kpi/ask_x -#requested", "+#"),
            ["why/fault", "kpi/ask_x"]
        );
        assert_eq!(tags("#why/up- #requestedx #kpi/aB", "#"), ["why/up"]);
        assert_eq!(tags("no tag #why/", "#"), Vec::<String>::new());
    }

    #[test]
    fn the_newest_reason_is_the_one_a_row_carries() {
        let ev = vals(&[
            r#"{"action":"added","ts":"2026-11-20T10:01:00","text":"x #requested"}"#,
            r#"{"action":"tagged","ts":"2026-11-20T10:02:00","why":"+#why/upkeep +#high"}"#,
            r#"{"action":"tagged","ts":"2026-11-20T10:03:00","why":"+#why/fault -#requested"}"#,
        ]);
        let refs: Vec<&Value> = ev.iter().collect();
        assert_eq!(fold(&refs), ["why/upkeep", "why/fault"]);
    }

    #[test]
    fn id_numbers_and_series_ride_the_last_dash() {
        assert_eq!(id_num("ar-12"), Some(12.0));
        assert_eq!(id_num("hc-x"), None);
        assert_eq!(id_num("a-1-23"), Some(23.0));
        assert_eq!(series_id("a-1-23"), "a-1");
        assert_eq!(series_id("hc-x"), "hc-x");
    }

    #[test]
    fn a_row_is_sourced_by_its_first_event_else_by_where_its_id_falls() {
        let ev = |s: &str| json::parse(s).unwrap();
        let src = |f: Option<&Value>, l: f64, id: &str| {
            row_source(f, &Value::Null, l, &Value::Str(id.into())).to_json()
        };
        assert_eq!(src(None, 5.0, "ar-2"), r#""pre-log""#);
        assert_eq!(src(None, 5.0, "ar-7"), r#""unrecorded""#);
        assert_eq!(src(None, 5.0, "hc-x"), r#""unrecorded""#);
        assert_eq!(
            src(Some(&ev(r#"{"origin":"plan"}"#)), 0.0, "a-1"),
            r#""plan""#
        );
        assert_eq!(
            src(
                Some(&ev(
                    r##"{"by":"inbox-triage","text":"#agent #from/dream x"}"##
                )),
                0.0,
                "a-1"
            ),
            r#""from: dream""#
        );
        assert_eq!(
            src(Some(&ev(r##"{"by":"x","text":"#from/ab"}"##)), 0.0, "a-1"),
            r#""from: item or session""#
        );
        assert_eq!(
            src(Some(&ev(r##"{"by":"x","text":"#from/ "}"##)), 0.0, "a-1"),
            r#""triage: no #from""#
        );
        assert_eq!(
            src(
                Some(&ev(r#"{"by":"ab12cd34","why":"self-check"}"#)),
                0.0,
                "a-1"
            ),
            r#""self-check""#
        );
        assert_eq!(src(Some(&ev(r#"{"by":""}"#)), 0.0, "a-1"), r#""human""#);
        assert_eq!(
            src(Some(&ev(r#"{"by":"ab12cd34"}"#)), 0.0, "a-1"),
            r#""session""#
        );
        assert_eq!(
            src(Some(&ev(r#"{"by":"c7e6e068x"}"#)), 0.0, "a-1"),
            r#""c7e6e068x""#
        );
    }

    #[test]
    fn events_keep_the_rows_that_say_where_a_row_came_from() {
        let log = [
            r#"{"action":"added","from":"p","id":"p-1","ts":"2026-11-20"}"#,
            r#"{"action":"merged","from":"p","id":"p-1"}"#,
            r#"{"action":"filed","from":"","id":"p-2"}"#,
            r#"{"action":"tagged","from":"p","id":"p-1"#,
            r#"{"action":"tagged","from":"p","id":"p-3","why":"+#high"}"#,
            r#"{"action":"started","from":"p","id":"p-4","ts":"2026-11-19"}"#,
            r#"{"action":"moved","from":"p","id":"p-5"}"#,
        ]
        .join("\n");
        let ids: Vec<String> = events(&log).iter().map(|e| e.at("id").text()).collect();
        assert_eq!(ids, ["p-1", "p-3", "p-4"]);
    }

    #[test]
    fn a_triage_filed_row_takes_its_why_from_the_board_line_a_later_event_wrote() {
        let ev = vals(&[
            r#"{"action":"filed","from":"p","id":"p-1","ts":"2026-11-20T10:01:00","text":"fix(x): a line"}"#,
            r##"{"action":"started","from":"p","id":"p-1","ts":"2026-11-19T10:02:00","text":"fix(x): a line #why/fault"}"##,
        ]);
        let evs: Vec<&Value> = ev.iter().collect();
        assert_eq!(fold(&evs), ["why/fault"]);
        assert_eq!(
            began(&ev).unwrap().to_json(),
            r#""2026-11-20""#,
            "the record begins at its first added, filed or tagged event, never a start"
        );
    }

    #[test]
    fn each_landed_item_is_scored_by_kind_source_and_target() {
        let s = Scratch::new("bench-landed");
        let o = Outcomes::load(&s.0).unwrap();
        let t = 1_796_741_527;
        let items = vals(&[
            r#"{"slug":"a","project":"p","outcome":"landed","finished":"2026-12-08T10:00:00Z","type":"fix","row":"p:p-10","cost_usd":"3"}"#,
            r#"{"slug":"b","project":"p","outcome":"landed","finished":"2026-12-08T10:00:00Z","type":"feat","row":"p:p-11","cost_usd":"2"}"#,
            r#"{"slug":"e","project":"p","outcome":"landed","finished":"2026-12-08T10:00:00Z","task":"chore: x"}"#,
            r#"{"slug":"k","project":"p","outcome":"landed","finished":"2026-10-01T10:00:00Z","row":"p:p-10"}"#,
            r#"{"slug":"i","project":"q","outcome":"landed","finished":"2026-12-08T10:00:00Z"}"#,
            r#"{"slug":"g","project":"p","outcome":"failed","finished":"2026-12-08T10:00:00Z"}"#,
        ]);
        let ev = vals(&[
            r##"{"action":"filed","from":"p","id":"p-10","ts":"2026-11-20T10:11:00","by":"inbox-triage","text":"#agent #from/dream fix"}"##,
            r#"{"action":"added","from":"p","id":"p-11","ts":"2026-11-20T10:12:00","by":"c7e6e068","origin":"plan"}"#,
        ]);
        let eff = vals(&[r#"{"type":"claim","subject":"p-11","kpi":"board_open"}"#]);
        let reds = items::reds_by_slug(&vals(&[r#"{"slug":"a","outcome":"fixed"}"#]));
        let i = Inputs {
            project: "p",
            days: 14,
            now: t,
            items: &items,
            events: &ev,
            outcomes: &o,
            effect: &eff,
            reds,
            reds_read: true,
        };
        let j = report(&i).unwrap();
        let rows: Vec<String> = j
            .at("rows")
            .items()
            .iter()
            .map(|r| {
                [
                    "slug", "kind", "source", "target", "cost_usd", "reverted", "red",
                ]
                .map(|k| r.at(k).to_json())
                .join(",")
            })
            .collect();
        assert_eq!(
            rows,
            [
                r#""a","fix","from: dream","red",3,false,"fixed""#,
                r#""b","feat","plan","kpi",2,false,null"#,
                r#""e","untyped","no row","none",null,false,null"#,
            ]
        );
        assert_eq!(j.at("ingest_since").to_json(), r#""2026-11-20""#);
        assert_eq!(j.at("cost_usd").to_json(), "5");
        assert!(table(&j).contains(
            "| feat | 1 | 0.333 | $2 | 0.4 | 1/1 | 1 (0 improved, 0 regressed, 1 pending) | - |"
        ));
    }

    #[test]
    fn an_item_with_no_tag_of_its_own_takes_the_ask_behind_it() {
        // (slug, its fields, the target it takes)
        let cases = [
            ("c", r#""row":"p:p-12""#, "why/fault"),
            ("d", r#""plan":"/p.md","row":"p:p-13""#, "requested"),
            (
                "l",
                r#""plan":"/p.md","row":"p:p-14","from":"session""#,
                "requested",
            ),
            ("m", r#""row":"p:p-15","from":"human""#, "requested"),
            ("n", r#""row":"p:p-16","from":"session""#, "session"),
            ("o", r#""from":"board:p:p-12""#, "why/fault"),
            ("p", r#""from":"auto:adopt""#, "none"),
            ("q", r#""plan":"/q.md","row":"p:p-17""#, "requested"),
            ("r", r#""plan":"/q.md","row":"p:p-18""#, "requested"),
            ("s", r#""plan":"/q.md","row":"p:p-19""#, "requested"),
            ("t", r#""row":"p:p-20","from":"item:m""#, "requested"),
            ("u", r#""row":"p:p-21","from":"board:p:p-17""#, "requested"),
        ];
        let ev = vals(&[
            r##"{"action":"added","from":"p","id":"p-12","ts":"2026-11-20T10:11:00","by":"x","text":"#why/fault a fix"}"##,
            r##"{"action":"added","from":"p","id":"p-13","ts":"2026-11-20T10:12:00","by":"human","text":"a phase #requested"}"##,
            r##"{"action":"added","from":"p","id":"p-19","ts":"2026-11-20T10:13:00","by":"human","text":"a phase #requested"}"##,
        ]);
        assert_targets(&cases, &ev);
    }

    #[test]
    fn a_board_filer_with_no_row_of_its_own_is_never_the_ask_behind_the_line() {
        // w filed p-22 but works no row, so the climb from p-22 skips it, as jq's empty rowkey does
        let cases = [
            ("v", r#""from":"board:p:p-22""#, "none"),
            ("w", r#""from":"human""#, "requested"),
        ];
        let ev = vals(&[
            r##"{"action":"added","from":"p","id":"p-22","ts":"2026-11-20T10:14:00","by":"w","text":"a line"}"##,
        ]);
        assert_targets(&cases, &ev);
    }

    /// Each case (slug, its fields, the target it takes) as a landed item of project p, reported
    /// over the events `ev`.
    fn assert_targets(cases: &[(&str, &str, &str)], ev: &[Value]) {
        let s = Scratch::new("bench-landed-ask");
        let o = Outcomes::load(&s.0).unwrap();
        let items: Vec<Value> = cases
            .iter()
            .map(|(slug, extra, _)| {
                let done = r#""project":"p","outcome":"landed","finished":"2026-12-08T10:00:00Z""#;
                json::parse(&format!(r#"{{"slug":"{slug}",{done},{extra}}}"#)).unwrap()
            })
            .collect();
        let i = Inputs {
            project: "p",
            days: 14,
            now: 1_796_741_527,
            items: &items,
            events: ev,
            outcomes: &o,
            effect: &[],
            reds: HashMap::new(),
            reds_read: true,
        };
        let j = report(&i).unwrap();
        let got: Vec<(String, String)> = j
            .at("rows")
            .items()
            .iter()
            .map(|r| (r.at("slug").text(), r.at("target").text()))
            .collect();
        let want: Vec<(String, String)> = cases
            .iter()
            .map(|c| (c.0.to_string(), c.2.to_string()))
            .collect();
        assert_eq!(got, want);
    }
}
