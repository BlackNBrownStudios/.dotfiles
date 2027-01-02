//! fleet-bench epics' idle fields and the epic_idle_h chain KPI (native/epics_run.rs gathers
//! its reads): how long each open epic has sat still and what holds it. Why: ar-8003's
//! head sat six days behind an ask parked behind another ask, and no watch paged (plan
//! pasted-content-id-d60e-it-swift-panda, P2).
//!
//! Each epic gains:
//! - `last_moved`: the newest move across its rows (a row start, merge or close in the chain record,
//!   one of its items starting, going to review or finishing, the answer of an ask they wait on);
//!   null when none is seen.
//! - `idle_h`: whole hours since last_moved, else since the epic was filed or the record starts,
//!   whichever is later.
//! - `idle_counts`: the epic is open and not landed, holds an open agent row and no item runs on
//!   any of its rows, and its head waits on no time still ahead: the epics epic_idle_h grades. A
//!   human row waits on the human by design; a time gate is a set wait.
//! - `head`: the open agent row filed first (oldest since, then lowest number).
//! - `blocked_by`: the steps from head to its cause: `after <row or item>` hops (an after/ row of
//!   another project too, found by its id), then an open ask, a hold, an item in review (with the
//!   merge ask or the second agent's validate item it waits on), the queue's own hold, a queue
//!   position, a gate tag, a row the human owns (`owner human`) or `no owner`; five hops at most.
//!   An after/ or ask/ tag whose row closed or whose ask was answered holds nothing.
//!
//! and the object gains `idle_sources {items, feed, asks, moves, read}`.

use super::orphans;
use crate::ask::list::COLUMNS;
use agent_core::at_gate::At;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue::asks::item_asks;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// One ask as the idle fields read it.
pub struct Ask {
    status: String,
    answered: Option<i64>,
    parked: Option<i64>,
}

/// Every ask in `agent-ask list --all`'s lines, by id.
pub fn asks(tsv: &str) -> HashMap<String, Ask> {
    let col = |n| {
        COLUMNS
            .iter()
            .position(|c| *c == n)
            .expect("an ask list column")
    };
    let (id, st, ans, park) = (
        col("id"),
        col("status"),
        col("answered_at"),
        col("parked_until"),
    );
    tsv.lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|f| f.len() > st && !f[id].is_empty())
        .map(|f| {
            let at = |i: usize| f.get(i).copied().and_then(clock::epoch);
            let a = Ask {
                status: f[st].into(),
                answered: at(ans),
                parked: at(park),
            };
            (f[id].to_string(), a)
        })
        .collect()
}

/// The chain record's moves: the epoch it starts at and each row's newest start, merge or close.
pub struct Moves {
    start: Option<i64>,
    last: Value,
}

/// The record's moves; `None` when it cannot be read.
pub fn moves(ingest: &Path) -> Option<Moves> {
    let mut first = String::new();
    BufReader::new(File::open(ingest).ok()?)
        .read_line(&mut first)
        .ok()?;
    let start =
        json::parse(first.trim_end()).and_then(|v| v.at("ts").as_str().and_then(clock::epoch));
    let last = json::parse(&orphans::row_last(ingest, &["started", "merged", "done"]))?;
    Some(Moves { start, last })
}

/// What the idle fields read; a source that could not be read is `None`.
pub struct Inputs {
    pub t: i64,
    pub items: Option<Vec<Value>>,
    pub feed: Option<Value>,
    pub asks: Option<HashMap<String, Ask>>,
    pub moves: Option<Moves>,
}

const GATES: [&str; 9] = [
    "hold/", "ask/", "after/", "at/", "pr/", "rbw/", "nightly/", "ci/", "outbox/",
];

/// The ask ids of a row's `ask/<id>/...` gate tags.
fn tag_asks<'g>(g: &'g [&str]) -> impl Iterator<Item = String> + 'g {
    g.iter()
        .filter_map(|t| t.strip_prefix("ask/"))
        .map(|t| t.split('/').next().unwrap_or("").to_string())
}

fn rank(i: &Value) -> u8 {
    match i.str_at("state") {
        "running" => 3,
        "review" => 2,
        "queued" => 1,
        _ => 0,
    }
}

/// The number an id ends in after its last `-`, 0 with none.
fn id_order(id: &str) -> i64 {
    let d = id.rfind('-').map_or("", |i| &id[i + 1..]);
    d.parse()
        .ok()
        .filter(|_| d.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or(0)
}

/// When the `at/` tag or queue hold (either spelling) that `step` leads with opens, a clock one on the day
/// of `t`; `None` for any other step, and for one that never opens.
fn at_ep(step: &str, t: i64) -> Option<i64> {
    let at = At::tag(step.split([' ', ',']).next()?)?;
    clock::local_epoch(&at.minute(&clock::local_day(t)))
}

/// The joins every epic reads: the board rows and the queue items, keyed.
struct Ctx<'a> {
    t: i64,
    asks: &'a HashMap<String, Ask>,
    /// the board feed's rows by `<project>:<id>`
    rows: HashMap<String, &'a Value>,
    /// the items not done, by slug, and the queued ones in queue order
    active: HashMap<&'a str, &'a Value>,
    queued: Vec<&'a str>,
    /// every item by slug
    all: HashMap<&'a str, &'a Value>,
    /// the most advanced item not done on each `<project>:<id>` row
    on_row: HashMap<&'a str, &'a Value>,
}

impl<'a> Ctx<'a> {
    fn new(t: i64, items: &'a [Value], rows: &'a [Value], asks: &'a HashMap<String, Ask>) -> Self {
        let mut c = Ctx {
            t,
            asks,
            rows: HashMap::new(),
            active: HashMap::new(),
            queued: Vec::new(),
            all: HashMap::new(),
            on_row: HashMap::new(),
        };
        for r in rows {
            c.rows.insert(
                format!("{}:{}", r.at("project").text(), r.at("id").text()),
                r,
            );
        }
        for i in items {
            c.all.insert(i.str_at("slug"), i);
            if i.str_at("state") == "done" {
                continue;
            }
            c.active.insert(i.str_at("slug"), i);
            if i.str_at("state") == "queued" {
                c.queued.push(i.str_at("slug"));
            }
            let row = i.str_at("row");
            if row.contains(':') && c.on_row.get(row).is_none_or(|o| rank(i) > rank(o)) {
                c.on_row.insert(row, i);
            }
        }
        c
    }

    /// The row's gate tags: hold/, ask/, after/, at/, pr/, rbw/, nightly/, ci/, outbox/.
    fn gates(&self, k: &str) -> Vec<&'a str> {
        let tags = self
            .rows
            .get(k)
            .map_or(&[][..], |r| r.at("tags_cased").items());
        tags.iter()
            .filter_map(Value::as_str)
            .filter(|t| GATES.iter().any(|g| t.starts_with(g)))
            .collect()
    }

    /// The key of an after/ gate's row: in project `p`, else the one row of another project with
    /// that id (mkt-57 waits after db-722, a dodginballs row); an id two projects share holds none.
    fn after_key(&self, p: &str, id: &str) -> Option<String> {
        let k = format!("{p}:{id}");
        if self.rows.contains_key(&k) {
            return Some(k);
        }
        let mut m = self
            .rows
            .keys()
            .filter(|k| k.split_once(':').is_some_and(|(_, x)| x == id));
        let (a, b) = (m.next(), m.next());
        a.filter(|_| b.is_none()).cloned()
    }

    /// `ask <id>`, with `, parked to MM-DD HH:MM` while it is parked, for a pending or stale ask.
    fn ask_open(&self, id: &str) -> Option<String> {
        let a = self
            .asks
            .get(id)
            .filter(|a| a.status == "pending" || a.status == "stale")?;
        let park = a.parked.filter(|&p| p > self.t).map(|p| {
            format!(
                ", parked to {}",
                clock::local_minute(p)[5..].replace('T', " ")
            )
        });
        Some(format!("ask {id}{}", park.unwrap_or_default()))
    }

    /// The open asks the row keyed `k` and its item wait on, by id.
    fn waits(&self, k: &str, i: Option<&Value>) -> Vec<String> {
        let mut ids: Vec<String> = tag_asks(&self.gates(k)).collect();
        ids.extend(i.map(item_asks).unwrap_or_default());
        ids.sort();
        ids.dedup();
        ids.iter().filter_map(|id| self.ask_open(id)).collect()
    }

    /// The steps from the row keyed `<project>:<id>` to what holds it, none for a row that is not
    /// open and has no item: a running item, a hold, review, an open ask, or an after hop.
    fn cause(&self, k: &str, n: u32) -> Vec<String> {
        let (r, i) = (self.rows.get(k).copied(), self.on_row.get(k).copied());
        if r.is_none() && i.is_none() {
            return Vec::new();
        }
        let (p, g) = (k.split(':').next().unwrap_or(""), self.gates(k));
        let holds: Vec<String> = g
            .iter()
            .filter_map(|t| t.strip_prefix("hold/"))
            .map(|h| format!("hold {h}"))
            .collect();
        let wait = self.waits(k, i);
        let after = g
            .iter()
            .filter_map(|t| t.strip_prefix("after/"))
            .find_map(|x| Some((x, self.after_key(p, x)?)));
        let (st, slug, hold) = i.map_or(("", "", ""), |i| {
            (i.str_at("state"), i.str_at("slug"), i.str_at("hold"))
        });
        let qafter = hold
            .strip_prefix("after ")
            .and_then(|h| h.split([' ', ',']).next())
            .filter(|x| !x.is_empty());
        let hop = |step: String, next: &str| {
            let rest = if n > 0 && next.contains(':') {
                self.cause(next, n - 1)
            } else {
                Vec::new()
            };
            [vec![step], rest].concat()
        };
        if st == "running" {
            vec![format!("running {slug}")]
        } else if !holds.is_empty() {
            holds
        } else if let Some(i) = i.filter(|_| st == "review") {
            self.review_steps(i, wait)
        } else if !wait.is_empty() {
            wait
        } else if let Some(q) = qafter {
            hop(
                format!("after {q}"),
                self.active.get(q).map_or("", |x| x.str_at("row")),
            )
        } else if let Some((a, next)) = after {
            hop(format!("after {a}"), &next)
        } else {
            vec![self.rest(r, i, &g)]
        }
    }

    /// An item in review: `review <slug> (<pr>)`, then the open asks it waits on (a merge ask among
    /// them), then its second agent's check.
    fn review_steps(&self, i: &Value, wait: Vec<String>) -> Vec<String> {
        let pr = Some(i.at("pr"))
            .filter(|v| v.truthy())
            .map_or(String::new(), |v| format!(" ({})", v.text()));
        let head = format!("review {}{pr}", i.str_at("slug"));
        let mut v = vec![head];
        v.extend(wait);
        v.extend(self.validate_step(i));
        v
    }

    /// `queued <slug>, #<place> of <all queued>`.
    fn queue_pos(&self, slug: &str) -> String {
        let pos = self
            .queued
            .iter()
            .position(|x| *x == slug)
            .map_or(0, |x| x + 1);
        format!("queued {slug}, #{pos} of {}", self.queued.len())
    }

    /// The step a review item's second-agent check adds: the item its `validate:` names, else a
    /// live `validate` item filed `after:` it (the link chain_local reads too); a queued one by its
    /// place, since its own hold only points back at the review.
    fn validate_step(&self, review: &Value) -> Option<String> {
        let slug = review.str_at("slug");
        let linked = |v: &&Value| {
            v.str_at("after") == slug && v.str_at("tags").split(' ').any(|t| t == "validate")
        };
        let by_after = || {
            let vs = self.active.values().copied().filter(linked);
            vs.min_by(|a, b| a.str_at("slug").cmp(b.str_at("slug")))
        };
        let v = self
            .active
            .get(review.str_at("validate"))
            .copied()
            .or_else(by_after)?;
        let vs = v.str_at("slug");
        Some(match v.str_at("state") {
            "queued" => self.queue_pos(vs),
            st => format!("{st} {vs}"),
        })
    }

    /// The cause of a row nothing above holds: the queue's own hold, its queue position, a human
    /// owner, a gate tag, or no owner.
    fn rest(&self, r: Option<&Value>, i: Option<&Value>, g: &[&str]) -> String {
        let (st, slug, hold) = i.map_or(("", "", ""), |i| {
            (i.str_at("state"), i.str_at("slug"), i.str_at("hold"))
        });
        let owner = r
            .map(|r| r.at("owner"))
            .filter(|o| o.truthy())
            .map_or("agent".into(), Value::text);
        let gate = g
            .iter()
            .find(|t| !t.starts_with("after/") && !t.starts_with("ask/"));
        if !hold.is_empty() {
            hold.into()
        } else if st == "queued" {
            self.queue_pos(slug)
        } else if owner != "agent" {
            format!("owner {owner}")
        } else {
            gate.map_or("no owner".into(), |t| t.to_string())
        }
    }

    /// The newest move across an epic's rows and items: a row's start, merge or close, an item's
    /// start, review or finish, an answer to an ask they wait on (a merge ask's approval too).
    fn last_moved(
        &self,
        p: &str,
        rows: &[String],
        its: &[&Value],
        moves: Option<&Moves>,
    ) -> Option<i64> {
        let key = |id: &String| format!("{p}:{id}");
        let mut seen: Vec<i64> = rows
            .iter()
            .filter_map(|id| moves?.last.at(&key(id)).as_f64())
            .map(|x| x as i64)
            .collect();
        let times = its.iter().flat_map(|i| {
            ["started", "review", "finished"].map(|k| i.at(k).as_str().and_then(clock::epoch))
        });
        seen.extend(times.flatten());
        let row_asks = rows
            .iter()
            .flat_map(|id| tag_asks(&self.gates(&key(id))).collect::<Vec<_>>());
        let asks = its.iter().flat_map(|i| item_asks(i)).chain(row_asks);
        seen.extend(asks.filter_map(|id| self.asks.get(&id)?.answered));
        seen.into_iter().max()
    }

    /// When an epic with no move seen starts idling: the later of the day it was filed and the
    /// day the chain record starts.
    fn idle_from(&self, k: &str, moves: Option<&Moves>) -> Option<i64> {
        let filed = self
            .rows
            .get(k)
            .map(|r| r.str_at("since"))
            .filter(|d| !d.is_empty());
        let filed = filed.and_then(|d| clock::epoch(&format!("{}T00:00:00", json::head(d, 10))));
        [filed, moves.and_then(|m| m.start)]
            .into_iter()
            .flatten()
            .max()
    }

    /// One epic's idle fields, in the order they are added.
    fn fields(&self, p: &str, e: &Value, moves: Option<&Moves>) -> Vec<(&'static str, Value)> {
        let key = |id: &str| format!("{p}:{id}");
        let rows: Vec<String> = e
            .at("rows")
            .items()
            .iter()
            .map(|r| r.at("id").text())
            .collect();
        let open = e
            .at("rows")
            .items()
            .iter()
            .filter(|r| r.str_at("state") != "done");
        let agent: Vec<String> = open
            .map(|r| r.at("id").text())
            .filter(|id| {
                self.rows
                    .get(&key(id))
                    .is_some_and(|r| r.str_at("owner") == "agent")
            })
            .collect();
        let its: Vec<&Value> = e
            .at("items")
            .items()
            .iter()
            .filter_map(|x| self.all.get(x.str_at("slug")).copied())
            .collect();
        let last = self.last_moved(p, &rows, &its, moves);
        let since = |id: &str| self.rows.get(&key(id)).map_or("", |r| r.str_at("since"));
        let head = agent.iter().min_by_key(|id| (since(id), id_order(id)));
        let from = last.or_else(|| self.idle_from(&key(&e.at("id").text()), moves));
        let blocked = head.map_or(Vec::new(), |h| self.cause(&key(h), 5));
        let step = e.str_at("step");
        let counts = e.str_at("state") == "open"
            && step != "landed"
            && step != "verified"
            && !agent.is_empty()
            && !its.iter().any(|i| i.str_at("state") == "running")
            && blocked.last().and_then(|l| at_ep(l, self.t)).unwrap_or(0) <= self.t;
        let num = |x: Option<i64>| x.map_or(Value::Null, |x| Value::Num(x as f64));
        vec![
            ("last_moved", num(last)),
            ("idle_h", num(from.map(|f| (self.t - f).div_euclid(3600)))),
            ("idle_counts", Value::Bool(counts)),
            ("head", head.map_or(Value::Null, |h| Value::Str(h.clone()))),
            (
                "blocked_by",
                Value::Arr(blocked.into_iter().map(Value::Str).collect()),
            ),
        ]
    }
}

/// `.key` of an object as a mutable array, none for anything else.
fn arr_mut<'v>(v: &'v mut Value, key: &str) -> &'v mut [Value] {
    match v {
        Value::Obj(kv) => match kv.iter_mut().rev().find(|(k, _)| k == key) {
            Some((_, Value::Arr(a))) => a,
            _ => &mut [],
        },
        _ => &mut [],
    }
}

/// epics_json's object with each epic's idle fields and `idle_sources`.
pub fn annotate(ej: &mut Value, inp: &Inputs) {
    let no_asks = HashMap::new();
    let items = inp.items.as_deref().unwrap_or(&[]);
    let rows = inp.feed.as_ref().map_or(&[][..], |f| f.at("rows").items());
    let c = Ctx::new(inp.t, items, rows, inp.asks.as_ref().unwrap_or(&no_asks));
    for p in arr_mut(ej, "projects") {
        let name = p.at("project").text();
        for e in arr_mut(p, "epics") {
            for (k, v) in c.fields(&name, e, inp.moves.as_ref()) {
                e.put(k, v);
            }
        }
    }
    let read =
        inp.items.is_some() && inp.feed.is_some() && inp.asks.is_some() && inp.moves.is_some();
    let b = Value::Bool;
    let src = vec![
        ("items", b(!items.is_empty())),
        ("feed", b(!rows.is_empty())),
        ("asks", b(inp.asks.is_some())),
        ("moves", b(inp.moves.is_some())),
        ("read", b(read)),
    ];
    ej.put("idle_sources", Value::obj(src));
}

/// The epics epic_idle_h grades, with their project.
fn counted(ej: &Value) -> impl Iterator<Item = (String, &Value)> {
    let ps = ej.at("projects").items().iter();
    ps.flat_map(|p| {
        p.at("epics")
            .items()
            .iter()
            .map(move |e| (p.at("project").text(), e))
    })
    .filter(|(_, e)| e.at("idle_counts").truthy())
}

/// `epic_idle_h=<the most idle hours of a counted epic, 0 with none>`, `?` when a source could not
/// be read.
pub fn chain_line(ej: &Value) -> String {
    if !ej.at("idle_sources").at("read").truthy() {
        return "epic_idle_h=?\n".into();
    }
    let most = counted(ej)
        .map(|(_, e)| e.at("idle_h").as_f64().unwrap_or(0.0))
        .fold(0.0, f64::max);
    format!("epic_idle_h={}\n", json::num(most))
}

/// `RED epic <project>/<id>: head <row>, blocked by <steps>` for each counted epic idle past
/// `bound` hours. The line keys a red (chain_verbs.rs check), so it holds no hours, queue position or park
/// date.
pub fn reds(ej: &Value, bound: f64) -> String {
    let past = counted(ej).filter(|(_, e)| e.at("idle_h").as_f64().unwrap_or(0.0) > bound);
    past.map(|(p, e)| {
        let steps = e
            .at("blocked_by")
            .items()
            .iter()
            .map(|v| v.text().split(", ").next().unwrap_or("").to_string());
        let by = steps.collect::<Vec<_>>().join(" -> ");
        format!(
            "RED epic {p}/{}: head {}, blocked by {by}\n",
            e.at("id").text(),
            e.at("head").text()
        )
    })
    .collect()
}

/// The asks named in `blocked_by` of each counted epic idle past `bound` hours, as
/// `agent_core::store::epic_idle_file` keeps them: one per ask with the epic idle longest, ordered by
/// ask id. `None` when a source could not be read. An ask holding such an epic holds work, so the
/// needs pager pages it.
pub fn ask_holds(ej: &Value, bound: f64, t: i64) -> Option<Value> {
    if !ej.at("idle_sources").at("read").truthy() {
        return None;
    }
    let mut by_ask: BTreeMap<String, (String, f64)> = BTreeMap::new();
    for (_, e) in counted(ej) {
        let h = e.at("idle_h").as_f64().unwrap_or(0.0);
        if h <= bound {
            continue;
        }
        let steps = e.at("blocked_by").items().iter().filter_map(Value::as_str);
        for id in steps.filter_map(|s| s.strip_prefix("ask ")?.split(',').next()) {
            if by_ask.get(id).is_none_or(|(_, most)| h > *most) {
                by_ask.insert(id.to_string(), (e.at("id").text(), h));
            }
        }
    }
    let holds = by_ask.into_iter().map(|(ask, (epic, h))| {
        Value::obj(vec![
            ("ask", Value::Str(ask)),
            ("epic", Value::Str(epic)),
            ("idle_h", Value::Num(h)),
        ])
    });
    Some(Value::obj(vec![
        ("at", Value::Num(t as f64)),
        ("holds", Value::Arr(holds.collect())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_blocking_an_epic_idle_past_the_bound_is_held_once_with_the_longest_idle() {
        let doc = |read: bool| {
            json::parse(&format!(
                r#"{{"idle_sources":{{"read":{read}}},"projects":[{{"project":"p","epics":[
               {{"id":"e1","idle_h":182,"idle_counts":true,"blocked_by":["after x","ask Mht, parked to 12-30 09:00"]}},
               {{"id":"e2","idle_h":200,"idle_counts":true,"blocked_by":["ask Mht"]}},
               {{"id":"e3","idle_h":300,"idle_counts":false,"blocked_by":["ask Off"]}},
               {{"id":"e4","idle_h":24,"idle_counts":true,"blocked_by":["ask Fresh"]}},
               {{"id":"e5","idle_h":90,"idle_counts":true,"blocked_by":["review r1 (o/r#1)"]}}]}}]}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            ask_holds(&doc(true), 24.0, 7).unwrap().to_json(),
            r#"{"at":7,"holds":[{"ask":"Mht","epic":"e2","idle_h":200}]}"#
        );
        // A read that failed is no empty list.
        assert!(ask_holds(&doc(false), 24.0, 7).is_none());
    }

    #[test]
    fn at_ep_reads_a_tag_and_a_queue_hold_and_nothing_else() {
        let t = clock::local_epoch("2027-01-10T12:00").unwrap();
        let on = |s: &str| clock::local_epoch(s);
        assert_eq!(at_ep("at/2027-01-12/0900", t), on("2027-01-12T09:00"));
        assert_eq!(at_ep("at:2027-01-12T09:30", t), on("2027-01-12T09:30"));
        assert_eq!(at_ep("at/1300", t), on("2027-01-10T13:00"));
        // A tag with no hour never opens, so it waits for no time: the row is stuck, not scheduled.
        assert_eq!(at_ep("at/2027-01-12", t), None);
        assert_eq!(at_ep("ask pNWnAJ", t), None);
        assert_eq!(at_ep("at/soon", t), None);
    }

    #[test]
    fn id_order_is_the_number_after_the_last_dash() {
        assert_eq!(id_order("ar-8003"), 8003);
        assert_eq!(id_order("gm-12x"), 0);
        assert_eq!(id_order("plain"), 0);
    }
}
