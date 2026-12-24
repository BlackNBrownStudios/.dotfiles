//! The cost breakdown of burn, so a dearer day names its cause: what a reply cost, how much tool
//! output a call returned and why cache was written, by model, Claude Code version and thread
//! (`lanes`); what a landed task cost, by model and size (`landed_tasks`); and what each kind of
//! work cost (`work`). The lanes are read from the transcripts burn scans, a peer's included.
use super::burn_scan::timestamp;
use super::burn_sources::{add, members, text, Groups, Item};
use super::requests::rounded;
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) type Lanes = Groups;
const TOKENS: [(&str, &str); 4] = [
    ("input", "input_tokens"),
    ("output", "output_tokens"),
    ("cache_write", "cache_creation_input_tokens"),
    ("cache_read", "cache_read_input_tokens"),
];
/// claude-recall's tool_output.py CW_CAUSES, in its order.
const CW_CAUSES: [&str; 6] = [
    "start",
    "subagent_start",
    "compaction",
    "idle_expiry",
    "prefix_change",
    "tail",
];
/// A reply that reads back under this share of the context before it rewrote the prefix.
const MISS_SHARE: f64 = 0.5; // mechanism: the miss test of claude-recall cache_write_cause, so both class a reply alike

/// Why a reply wrote cache (tool_output.py cache_write_cause): a transcript's first reply, the
/// first after a compaction, a miss after an idle gap past the cache TTL or without one, or the
/// tail, the new turn's own content.
fn cause(
    turn: usize,
    sub: bool,
    compacted: bool,
    read: f64,
    prev_ctx: f64,
    gap: f64,
    ttl: f64,
) -> &'static str {
    if turn == 1 {
        if sub {
            "subagent_start"
        } else {
            "start"
        }
    } else if compacted {
        "compaction"
    } else if prev_ctx != 0.0 && read < MISS_SHARE * prev_ctx {
        if gap > ttl {
            "idle_expiry"
        } else {
            "prefix_change"
        }
    } else {
        "tail"
    }
}

/// Tool result content: a string, or text blocks joined (claude-recall base.py result_text).
fn result_chars(b: &Value) -> usize {
    match b.at("content") {
        Value::Arr(items) => items
            .iter()
            .map(|x| text(x.at("text")).chars().count())
            .sum(),
        Value::Str(s) => s.chars().count(),
        Value::Null => 0,
        other => other.text().chars().count(),
    }
}

/// One transcript's replies and tool results, added to lanes["<model> <version> <main|subagent>"].
/// It reads every record, since a reply's cache-write cause depends on the reply before it, and
/// counts those in the window.
pub(super) struct LaneScan {
    sub: bool,
    window: (f64, f64),
    seen: BTreeSet<String>,
    lane_of_call: HashMap<String, String>,
    replies: usize,
    prev_ctx: f64,
    prev_t: f64,
    ttl: f64,
    compacted: bool,
}
impl LaneScan {
    pub(super) fn new(path: &str, window: (f64, f64)) -> Self {
        Self {
            sub: path.contains("/subagents/"),
            window,
            seen: BTreeSet::new(),
            lane_of_call: HashMap::new(),
            replies: 0,
            prev_ctx: 0.0,
            prev_t: 0.0,
            ttl: 300.0,
            compacted: false,
        }
    }
    pub(super) fn see(&mut self, d: &Value, lanes: &mut Lanes) {
        match text(d.at("type")) {
            "system" if d.at("subtype").text().contains("compact") => self.compacted = true,
            "user" | "assistant" => self.turn(d, lanes),
            _ => {}
        }
    }
    fn turn(&mut self, d: &Value, lanes: &mut Lanes) {
        let msg = d.at("message");
        let blocks = msg.at("content").items();
        let now = timestamp(text(d.at("timestamp"))).unwrap_or(0.0);
        let in_win = self.window.0 <= now && now < self.window.1;
        if text(d.at("type")) == "user" {
            if in_win {
                self.results(blocks, lanes);
            }
            return;
        }
        let Some(lane) = lane_name(d, self.sub) else {
            return;
        };
        // a reply's calls can sit on lines after the one carrying its usage
        for b in blocks.iter().filter(|b| text(b.at("type")) == "tool_use") {
            self.lane_of_call
                .insert(text(b.at("id")).into(), lane.clone());
        }
        let mid = match text(msg.at("id")) {
            "" => text(d.at("requestId")),
            id => id,
        };
        if mid.is_empty() || !self.seen.insert(mid.into()) {
            return;
        }
        let u = msg.at("usage");
        if u.len() != 0.0 {
            self.reply(u, now, in_win.then_some((lanes, lane.as_str())));
        }
    }
    /// A user record's tool results, added to the lane of the reply that made each call.
    fn results(&self, blocks: &[Value], lanes: &mut Lanes) {
        for b in blocks
            .iter()
            .filter(|b| text(b.at("type")) == "tool_result")
        {
            if let Some(lane) = self.lane_of_call.get(text(b.at("tool_use_id"))) {
                add(lanes, lane, "tool_results", 1.0);
                add(lanes, lane, "tool_chars", result_chars(b) as f64);
            }
        }
    }
    /// One reply's usage: its cache-write cause, from the reply before it, and its tokens, added
    /// to its lane when it is in the window.
    fn reply(&mut self, u: &Value, now: f64, to: Option<(&mut Lanes, &str)>) {
        let n = TOKENS.map(|(k, f)| (k, u.at(f).f()));
        self.replies += 1;
        let gap = if self.prev_t != 0.0 {
            now - self.prev_t
        } else {
            0.0
        };
        let why = cause(
            self.replies,
            self.sub,
            self.compacted,
            n[3].1,
            self.prev_ctx,
            gap,
            self.ttl,
        );
        if n[2].1 != 0.0 {
            let long = u.at("cache_creation").at("ephemeral_1h_input_tokens").f() != 0.0;
            self.ttl = if long { 3600.0 } else { 300.0 };
        }
        self.prev_ctx = n[0].1 + n[2].1 + n[3].1;
        if now != 0.0 {
            self.prev_t = now;
        }
        self.compacted = false;
        if let Some((lanes, lane)) = to {
            for (k, v) in n {
                add(lanes, lane, k, v);
            }
            add(lanes, lane, "replies", 1.0);
            add(lanes, lane, &format!("cw_replies:{why}"), 1.0);
            add(lanes, lane, &format!("cw_tokens:{why}"), n[2].1);
        }
    }
}

/// An assistant record's lane, "<model> <version> <main|subagent>"; none for a synthetic reply.
fn lane_name(d: &Value, sub: bool) -> Option<String> {
    let model = match text(d.at("message").at("model")) {
        "" => "?",
        m => m.split('[').next().unwrap_or(m),
    };
    if model == "<synthetic>" {
        return None;
    }
    let version = match text(d.at("version")) {
        "" => "?",
        v => v,
    };
    Some(format!(
        "{model} {version} {}",
        if sub { "subagent" } else { "main" }
    ))
}

fn round_int(x: f64) -> Value {
    Value::Num(x.round_ties_even())
}
fn or_null(x: Option<Value>) -> Value {
    x.unwrap_or(Value::Null)
}

/// The lanes as rows, dearest first. A reply is priced from its tokens at the window's fitted
/// rates whether or not its session was billed; a model with no rate has usd null, never $0.
pub(super) fn lane_rows(lanes: &Value, rates: &Value) -> Value {
    let mut rows: Vec<Value> = members(lanes)
        .iter()
        .map(|(lane, c)| lane_row(lane, c, rates))
        .collect();
    rows.sort_by(|a, b| {
        let key = |r: &Value| (r.at("usd").as_f64().unwrap_or(0.0), r.at("replies").f());
        let ((ua, ra), (ub, rb)) = (key(a), key(b));
        ub.total_cmp(&ua).then(rb.total_cmp(&ra)).then_with(|| {
            ["model", "version", "thread"]
                .map(|k| text(a.at(k)))
                .cmp(&["model", "version", "thread"].map(|k| text(b.at(k))))
        })
    });
    Value::Arr(rows)
}

/// One lane's row: its tokens, cost, tool output per call and cache writes by cause.
fn lane_row(lane: &str, c: &Value, rates: &Value) -> Value {
    let mut parts = lane.rsplitn(3, ' ');
    let (thread, version) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let model = parts.next().unwrap_or("");
    let rate = rates.at(model);
    let rate = (!members(rate).is_empty()).then_some(rate);
    let usd = rate.map(|r| {
        TOKENS
            .iter()
            .map(|(k, _)| r.at(k).f() * c.at(k).f())
            .sum::<f64>()
            / 1e6
    });
    let replies = c.at("replies").f();
    let calls = c.at("tool_results").f();
    let mut row = Value::obj(vec![
        ("model", Value::Str(model.into())),
        ("version", Value::Str(version.into())),
        ("thread", Value::Str(thread.into())),
        ("replies", Value::Num(replies)),
    ]);
    for (k, _) in TOKENS {
        row.put(k, Value::Num(c.at(k).f()));
    }
    row.put("usd", or_null(usd.map(|u| rounded(u, 2))));
    row.put(
        "usd_per_reply",
        or_null(
            usd.filter(|_| replies != 0.0)
                .map(|u| rounded(u / replies, 4)),
        ),
    );
    row.put("tool_results", Value::Num(calls));
    row.put("tool_chars", Value::Num(c.at("tool_chars").f()));
    row.put(
        "tool_chars_per_call",
        or_null((calls != 0.0).then(|| round_int(c.at("tool_chars").f() / calls))),
    );
    row.put("cache_write_by_cause", cause_rows(c, rate));
    row
}

/// A lane's cache writes by cause, each cause it saw in CW_CAUSES order, priced at the write rate.
fn cause_rows(c: &Value, rate: Option<&Value>) -> Value {
    Value::Obj(
        CW_CAUSES
            .iter()
            .filter(|k| c.at(&format!("cw_replies:{k}")).f() != 0.0)
            .map(|k| {
                let tokens = c.at(&format!("cw_tokens:{k}")).f();
                let usd = rate.map(|r| rounded(r.at("cache_write").f() * tokens / 1e6, 2));
                let row = Value::obj(vec![
                    ("replies", Value::Num(c.at(&format!("cw_replies:{k}")).f())),
                    ("tokens", Value::Num(tokens)),
                    ("usd", or_null(usd)),
                ]);
                (k.to_string(), row)
            })
            .collect(),
    )
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// What a landed task cost by the model that did most of it and its size. A task is a queue item
/// finished in the window with outcome landed; its cost is the whole bill of every session it
/// names, a session several items name split between them. A task with an unbilled session is
/// counted in `unpriced`, never costed short.
pub(super) fn landed_tasks(
    items: &[Item],
    registry: &BTreeMap<String, Value>,
    start: f64,
    end: f64,
) -> Value {
    let unique = |it: &Item| it.sessions.iter().cloned().collect::<BTreeSet<_>>();
    let mut sharers: BTreeMap<String, f64> = BTreeMap::new();
    for it in items {
        for s in unique(it) {
            *sharers.entry(s).or_default() += 1.0;
        }
    }
    let mut groups = TaskGroups::new();
    for it in items {
        let finished = it.finished.unwrap_or(0.0);
        if it.outcome != "landed"
            || it.sessions.is_empty()
            || !(start <= finished && finished < end)
        {
            continue;
        }
        let (model, usd) = task_cost(&unique(it), registry, &sharers);
        let size = if it.size.is_empty() {
            "none"
        } else {
            it.size.as_str()
        };
        let g = groups.entry((model, size.into())).or_default();
        match usd {
            Some(u) => g.0.push(u),
            None => g.1 += 1,
        }
    }
    group_rows(groups)
}

/// A task's model, the first of the sorted names with the most dollars, and its cost: each of
/// its sessions' bill split between the items that name it, none when one has no bill.
fn task_cost(
    sessions: &BTreeSet<String>,
    registry: &BTreeMap<String, Value>,
    sharers: &BTreeMap<String, f64>,
) -> (String, Option<f64>) {
    let (mut usd, mut models) = (Some(0.0), BTreeMap::<String, f64>::new());
    for sid in sessions {
        let r = registry.get(sid).unwrap_or(&Value::Null);
        let share = sharers[sid];
        let c = r.at("cost_usd").as_f64().filter(|c| *c != 0.0);
        usd = usd.zip(c).map(|(u, c)| u + c / share);
        let by_model: Vec<(String, f64)> = if members(r.at("cost_by_model")).is_empty() {
            match r.at("models") {
                Value::Arr(m) => m.iter().map(|m| (m.text(), 0.0)).collect(),
                m => members(m).iter().map(|(k, _)| (k.clone(), 0.0)).collect(),
            }
        } else {
            members(r.at("cost_by_model"))
                .iter()
                .map(|(k, v)| (k.clone(), v.f()))
                .collect()
        };
        for (m, v) in by_model {
            *models
                .entry(m.split('[').next().unwrap_or("").into())
                .or_default() += v / share;
        }
    }
    let model = models
        .iter()
        .fold(None::<(&String, f64)>, |best, (m, v)| match best {
            Some((_, b)) if *v <= b => best,
            _ => Some((m, *v)),
        })
        .map_or("?".to_string(), |(m, _)| m.clone());
    (model, usd)
}

type TaskGroups = BTreeMap<(String, String), (Vec<f64>, usize)>;

/// The task groups as rows, dearest first.
fn group_rows(groups: TaskGroups) -> Value {
    let mut rows: Vec<(f64, Value)> = groups
        .into_iter()
        .map(|((model, size), (usd, unpriced))| {
            let total = rounded(usd.iter().sum(), 2);
            let row = Value::obj(vec![
                ("model", Value::Str(model)),
                ("size", Value::Str(size)),
                ("tasks", json::count(usd.len())),
                ("unpriced", json::count(unpriced)),
                ("usd", total.clone()),
                (
                    "median_usd",
                    or_null(super::burn_report::median(&usd).map(|m| rounded(m, 2))),
                ),
                ("mean_usd", or_null(mean(&usd).map(|m| rounded(m, 2)))),
            ]);
            (total.f(), row)
        })
        .collect();
    // groups iterate by (model, size), so a stable sort on dollars keeps that order on ties
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    Value::Arr(rows.into_iter().map(|(_, r)| r).collect())
}

/// What each kind of work cost: the fleet cost's session rows by project and their queue item's
/// type, or by origin for a session with no item. The rows add up to the session rows' sum.
pub(super) fn work_rows(by_session: &Value, items: &[Item]) -> Value {
    let types: HashMap<&str, &str> = items
        .iter()
        .map(|it| (it.slug.as_str(), it.kind.as_deref().unwrap_or("untyped")))
        .collect();
    let mut rows: BTreeMap<(String, String), (f64, usize, BTreeSet<String>)> = BTreeMap::new();
    for s in by_session.items() {
        let slug = text(s.at("item"));
        let or = |v: &str| {
            if v.is_empty() {
                "?".to_string()
            } else {
                v.to_string()
            }
        };
        let work = if slug.is_empty() {
            format!("no item: {}", or(text(s.at("origin"))))
        } else {
            types.get(slug).copied().unwrap_or("untyped").to_string()
        };
        let b = rows.entry((or(text(s.at("project"))), work)).or_default();
        b.0 += s.at("usd").f();
        b.1 += 1;
        if !slug.is_empty() {
            b.2.insert(slug.into());
        }
    }
    let mut out: Vec<(f64, Value)> = rows
        .into_iter()
        .map(|((project, work), (usd, sessions, slugs))| {
            let usd = rounded(usd, 2);
            let row = Value::obj(vec![
                ("project", Value::Str(project)),
                ("work", Value::Str(work)),
                ("usd", usd.clone()),
                ("sessions", json::count(sessions)),
                ("items", json::count(slugs.len())),
            ]);
            (usd.f(), row)
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    Value::Arr(out.into_iter().map(|(_, r)| r).collect())
}

/// An item's kind of work: its `type:` stamp, else the type its body's first line names
/// ("fix(ci): ..."), as `[a-z]+`, an optional `(scope)` and `!`, then `: `.
pub(super) fn item_kind(stamp: &str, body: &str) -> Option<String> {
    if !stamp.is_empty() {
        return Some(stamp.into());
    }
    let word = body.bytes().take_while(u8::is_ascii_lowercase).count();
    let mut rest = &body[word..];
    if word == 0 {
        return None;
    }
    if let Some(scope) = rest.strip_prefix('(') {
        let close = scope.find([')', '\n'])?;
        if !scope[close..].starts_with(')') {
            return None;
        }
        rest = &scope[close + 1..];
    }
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    rest.starts_with(": ").then(|| body[..word].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_names_its_kind_only_in_the_commit_form() {
        assert_eq!(item_kind("check", "fix: x").as_deref(), Some("check"));
        for (body, want) in [
            ("fix(ci): t\n", Some("fix")),
            ("feat!: t", Some("feat")),
            ("refactor(a b)!: t", Some("refactor")),
            ("fix(ci: t", None),
            ("fix(c\ni): t", None),
            ("Fix: t", None),
            ("fix:t", None),
            ("", None),
        ] {
            assert_eq!(item_kind("", body).as_deref(), want, "{body}");
        }
    }

    #[test]
    fn a_reply_writes_cache_for_its_start_a_compaction_a_miss_or_its_tail() {
        assert_eq!(cause(1, false, true, 0.0, 9.0, 0.0, 300.0), "start");
        assert_eq!(
            cause(1, true, false, 0.0, 0.0, 0.0, 300.0),
            "subagent_start"
        );
        assert_eq!(cause(2, false, true, 0.0, 9.0, 0.0, 300.0), "compaction");
        assert_eq!(
            cause(2, false, false, 4.0, 10.0, 301.0, 300.0),
            "idle_expiry"
        );
        assert_eq!(
            cause(2, false, false, 4.0, 10.0, 300.0, 300.0),
            "prefix_change"
        );
        assert_eq!(cause(2, false, false, 5.0, 10.0, 9999.0, 300.0), "tail");
        assert_eq!(cause(2, false, false, 0.0, 0.0, 9999.0, 300.0), "tail");
    }

    #[test]
    fn work_splits_by_item_type_and_by_origin_without_one() {
        let items = vec![
            Item {
                slug: "a".into(),
                kind: Some("fix".into()),
                ..Item::default()
            },
            Item {
                slug: "b".into(),
                ..Item::default()
            },
        ];
        let by_session = json::parse(
            r#"[{"usd":1.5,"item":"a","project":"p"},{"usd":2,"item":"b","project":"p"},
                {"usd":0.5,"item":"a","project":"p"},{"usd":3,"origin":"runner"}]"#,
        )
        .unwrap();
        let rows = work_rows(&by_session, &items);
        let got: Vec<_> = rows
            .items()
            .iter()
            .map(|r| {
                format!(
                    "{} {} {} {} {}",
                    text(r.at("project")),
                    text(r.at("work")),
                    r.at("usd").text(),
                    r.at("sessions").text(),
                    r.at("items").text()
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                "? no item: runner 3.0 1 0",
                "p fix 2.0 2 1",
                "p untyped 2.0 1 1"
            ]
        );
    }
}
