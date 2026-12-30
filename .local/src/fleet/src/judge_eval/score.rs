//! The scoring: every verdict row of every scored lane, labelled by its truth source, and the report
//! over a window. A port of the bash entry's JQ_EVAL, kept to its arithmetic (jq's doubles, its
//! `round`) and its key order, so `--json` reads as it did. The standard, each lane's truth and the
//! formulas: ~/.local/src/docs/judges.md.

use crate::json::{cmp, group_by, sort_by, Value};
use std::collections::{BTreeMap, HashMap};

/// What one run read, once however many windows it scores (collect.rs).
#[derive(Default)]
pub(crate) struct Sources {
    /// The ask files a judge ran on (`judge:` set).
    pub asks: Vec<Value>,
    /// The calls of the scored lanes: this machine's, the lease holders', the peers'.
    pub calls: Vec<Value>,
    /// fleet-dispatch's verdicts.jsonl.
    pub verdicts: Vec<Value>,
    /// The queue items from a board row (`agent-queue list --json --state all`).
    pub queue: Vec<Value>,
    /// The chain event log (`notes log --json --days 7`), the events a runner's row is scored by.
    pub ingest: Vec<Value>,
    /// The review lanes' verdict rows, labelled already (`review-findings label`).
    pub reviews: Vec<Value>,
    /// `{ask id: the one option its answer names}`.
    pub picks: HashMap<String, String>,
    /// `{lane: [each sha its PROMPT files have now]}`.
    pub shas: Value,
    /// `{read: [host], unread: {host: why}}`: the fleet peers whose calls were read.
    pub peers: Value,
    /// The sources that did not read, scored as empty: a KPI's reason leads with them.
    pub unread: Vec<String>,
}

/// The settings a scoring reads besides its sources.
pub(crate) struct Params {
    /// `(lane, its SCORE)`, every scored lane in byte order.
    pub src: Vec<(String, String)>,
    /// Seconds a runner's write stands before it counts as right.
    pub settle: f64,
    /// The live judge cells, `<type>@<level>`.
    pub live: Vec<String>,
    pub now: f64,
    /// A Sentinel probe's fix watermark, an epoch; 0 for none.
    pub wm: f64,
    /// JUDGE_HARD_STOPS, its words.
    pub hard: Vec<String>,
    /// UNRATED_ENDS.
    pub unrated: Vec<String>,
    /// JUDGE_LEVELS, narrowest first.
    pub levels: Vec<String>,
    /// AGENT_ASK_LIVE_BAR: the scored rows a lane's 7-day percent needs.
    pub bar: f64,
    /// The wrong answers a lane lists.
    pub nmiss: usize,
    /// The verdicts the answer judge's lane carries to the dashboards.
    pub nverdicts: usize,
}

/// The runner lanes, scored by the chain event log rather than a call of their own.
const RUNNERS: [&str; 3] = ["triage-untouched", "plan-dispatched", "sweep-untouched"];

/// `.key // ""` of a string field.
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.at(k).as_str().unwrap_or("")
}

/// `.key // ""` as a value: a string field, "" when it is null.
fn or_empty(v: &Value, k: &str) -> Value {
    match v.at(k) {
        Value::Null | Value::Bool(false) => Value::Str(String::new()),
        x => x.clone(),
    }
}

fn st(x: &str) -> Value {
    Value::Str(x.to_string())
}

fn n(x: f64) -> Value {
    Value::Num(x)
}

fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Null, Value::Num)
}

/// fmt.sh's JQ_EPOCH `epoch` on a value: null for null, "" or any non-string.
pub(crate) fn epoch(v: &Value) -> Option<f64> {
    v.as_str().and_then(crate::clock::epoch).map(|e| e as f64)
}

/// `pct($a; $b)`: a percent to one decimal, null when `b` is 0.
pub(crate) fn pct(a: f64, b: f64) -> Value {
    if b > 0.0 {
        n((a * 1000.0 / b).round() / 10.0)
    } else {
        Value::Null
    }
}

/// `quantile($q)`: the value at `floor((n - 1) * q)` of the sorted numbers, null for none.
fn quantile(mut v: Vec<f64>, q: f64) -> Value {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return Value::Null;
    }
    n(v[((v.len() - 1) as f64 * q).floor() as usize])
}

/// The Wilson score interval, 95%, for `k` right of `n`, in percent to one decimal.
fn wilson(k: f64, total: f64) -> (Value, Value) {
    if total == 0.0 {
        return (Value::Null, Value::Null);
    }
    let p = k / total;
    let z2 = 3.8416;
    let d = 1.0 + z2 / total;
    let c = (p + z2 / (2.0 * total)) / d;
    let h = ((p * (1.0 - p) / total) + z2 / (4.0 * total * total)).sqrt() * 1.96 / d;
    let lo = ((c - h) * 1000.0).round() / 10.0;
    let hi = ((c + h) * 1000.0).round() / 10.0;
    (
        n(if lo <= 0.0 { 0.0 } else { lo }),
        n(if hi > 100.0 { 100.0 } else { hi }),
    )
}

/// Cohen's kappa of a confusion matrix, to two decimals; null with no outcome or no chance term.
fn kappa(tp: f64, fp: f64, fn_: f64, tn: f64) -> Value {
    let total = tp + fp + fn_ + tn;
    if total == 0.0 {
        return Value::Null;
    }
    let po = (tp + tn) / total;
    let pe = ((tp + fp) * (tp + fn_) + (fn_ + tn) * (fp + tn)) / (total * total);
    if pe >= 1.0 {
        return Value::Null;
    }
    n((((po - pe) / (1.0 - pe)) * 100.0).round() / 100.0)
}

/// `bykey(f)`: the items grouped by a string key, each group in its first order.
fn bykey<'a>(
    items: impl IntoIterator<Item = &'a Value>,
    f: impl Fn(&Value) -> String,
) -> HashMap<String, Vec<&'a Value>> {
    let mut out: HashMap<String, Vec<&Value>> = HashMap::new();
    for v in items {
        out.entry(f(v)).or_default().push(v);
    }
    out
}

/// The first `<prefix><id>` after the start or a space in `text`, its id `[A-Za-z0-9_-]+`: jq's
/// `capture("(^|\\s)<prefix>(?<p>[A-Za-z0-9_-]+)").p`.
fn tag_after<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let id = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.match_indices(prefix).find_map(|(i, _)| {
        let starts = i == 0 || text[..i].chars().next_back().is_some_and(is_space);
        let rest = &text[i + prefix.len()..];
        let end = rest.find(|c: char| !id(c)).unwrap_or(rest.len());
        (starts && end > 0).then(|| &rest[..end])
    })
}

/// jq's `\s`.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
}

/// A word that stands alone in `text`: after the start or a space, before a space or the end.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(i, _)| {
        let before = i == 0 || text[..i].chars().next_back().is_some_and(is_space);
        let after = text[i + word.len()..].chars().next().is_none_or(is_space);
        before && after
    })
}

/// `#from/<something>` after the start or a space.
fn has_from(text: &str) -> bool {
    text.match_indices("#from/").any(|(i, _)| {
        let before = i == 0 || text[..i].chars().next_back().is_some_and(is_space);
        before && text[i + 6..].chars().next().is_some_and(|c| !is_space(c))
    })
}

/// SWEEP_ROW_RE: ask-sweep's file_row writes `<row>; asked MM-DD "<quote>"`.
pub(crate) fn sweep_quote(text: &str) -> bool {
    text.match_indices("; asked ").any(|(i, _)| {
        let b = &text.as_bytes()[i + 8..];
        b.len() >= 7
            && b[0].is_ascii_digit()
            && b[1].is_ascii_digit()
            && b[2] == b'-'
            && b[3].is_ascii_digit()
            && b[4].is_ascii_digit()
            && b[5] == b' '
            && b[6] == b'"'
    })
}

/// The words of a re-tag's `why`, empty ones dropped.
fn why_words(e: &Value) -> Vec<&str> {
    s(e, "why").split(' ').filter(|w| !w.is_empty()).collect()
}

/// A priority word, `+#high` or `-#low`.
fn prio_word(w: &str) -> bool {
    let Some(rest) = w.strip_prefix(['+', '-']).and_then(|r| r.strip_prefix('#')) else {
        return false;
    };
    matches!(rest, "urgent" | "high" | "normal" | "low")
}

/// A re-tag word of a pass that gates, sizes or labels a row: a priority, a size, `#plan`, `#go`,
/// a hold, an ordering, an at or nightly wait, an ask, a desk, a PR, or an added why label.
fn pass_word(w: &str) -> bool {
    if w.strip_prefix("+#why/").is_some_and(|r| !r.is_empty()) {
        return true;
    }
    let Some(rest) = w.strip_prefix(['+', '-']).and_then(|r| r.strip_prefix('#')) else {
        return false;
    };
    if matches!(rest, "urgent" | "high" | "normal" | "low" | "plan" | "go") {
        return true;
    }
    [
        "size/", "hold/", "after/", "at/", "nightly/", "ask/", "desk/", "pr/",
    ]
    .iter()
    .any(|p| rest.strip_prefix(p).is_some_and(|r| !r.is_empty()))
}

/// A re-tag that only changes the priority: a call of the priority pass, which is not scored.
fn prio_only(e: &Value) -> bool {
    let w = why_words(e);
    s(e, "action") == "tagged" && !w.is_empty() && w.iter().all(|x| prio_word(x))
}

/// A re-tag by a pass or session of only pass words; a human re-tag stays a touch.
fn pass_only(e: &Value) -> bool {
    if prio_only(e) {
        return true;
    }
    let w = why_words(e);
    s(e, "action") == "tagged"
        && !matches!(s(e, "by"), "" | "human")
        && !w.is_empty()
        && w.iter().all(|x| pass_word(x))
}

/// The verdict rows of every lane, and what each report reads of them, built once per run.
pub(crate) struct Build<'p> {
    p: &'p Params,
    peers: Value,
    shas: Value,
    /// The calls, each with its epoch (`e`).
    calls: Vec<Value>,
    /// The calls by id, the last of an id winning.
    call: HashMap<String, usize>,
    /// The first call under a lane's current prompt since the last call under another.
    since_sha: HashMap<String, f64>,
    /// Every row with its lane (`agent`) and epoch (`e`).
    lane: HashMap<String, Vec<Value>>,
    /// How many rows each call judged: one dispatch call judges many rows.
    share: HashMap<String, f64>,
}

impl<'p> Build<'p> {
    pub fn new(mut src: Sources, p: &'p Params) -> Build<'p> {
        let calls: Vec<Value> = std::mem::take(&mut src.calls)
            .into_iter()
            .map(|mut c| {
                let e = opt(epoch(c.at("at")));
                c.put("e", e);
                c
            })
            .collect();
        let call: HashMap<String, usize> = calls
            .iter()
            .enumerate()
            .map(|(i, c)| (c.at("id").text(), i))
            .collect();
        let mut b = Build {
            p,
            peers: src.peers.clone(),
            shas: src.shas.clone(),
            calls,
            call,
            since_sha: HashMap::new(),
            lane: HashMap::new(),
            share: HashMap::new(),
        };
        b.since_sha = b.since_sha();
        let rows = b.rows(&src);
        let mut all: Vec<Value> = rows
            .into_iter()
            .filter(|r| !r.at("agent").is_null())
            .map(|mut r| {
                let e = opt(epoch(r.at("at")));
                r.put("e", e);
                r
            })
            .collect();
        for r in &all {
            let jc = r.at("judge_call");
            if jc.as_str() != Some("") {
                *b.share.entry(jc.text()).or_default() += 1.0;
            }
        }
        for r in all.drain(..) {
            b.lane.entry(r.at("agent").text()).or_default().push(r);
        }
        b
    }

    /// A lane's SCORE, "" for none.
    fn src(&self, lane: &str) -> &str {
        self.p
            .src
            .iter()
            .find(|(l, _)| l == lane)
            .map_or("", |(_, s)| s.as_str())
    }

    /// The lane scored by a truth source: the first lane in byte order whose conf names it.
    fn by(&self, source: &str) -> Value {
        self.p
            .src
            .iter()
            .find(|(_, s)| s == source)
            .map_or(Value::Null, |(l, _)| st(l))
    }

    /// Whether prompt sha `sha` is one lane `a` runs now; a lane with none counts the calls that recorded none.
    fn current(&self, a: &str, sha: &str) -> bool {
        let l = self.shas.at(a).items();
        if l.is_empty() {
            sha.is_empty()
        } else {
            l.iter().any(|x| x.as_str() == Some(sha))
        }
    }

    fn call_of(&self, id: &str) -> Option<&Value> {
        self.call.get(id).map(|&i| &self.calls[i])
    }

    fn since_sha(&self) -> HashMap<String, f64> {
        let mut by: BTreeMap<String, Vec<(&str, f64)>> = BTreeMap::new();
        for c in &self.calls {
            let sha = s(c, "prompt_sha");
            if sha.is_empty() {
                continue;
            }
            if let Some(e) = c.at("e").as_f64() {
                by.entry(c.at("agent").text()).or_default().push((sha, e));
            }
        }
        let mut out = HashMap::new();
        for (a, cs) in by {
            let other = cs
                .iter()
                .filter(|(sha, _)| !self.current(&a, sha))
                .map(|x| x.1)
                .fold(None, |m: Option<f64>, e| Some(m.map_or(e, |m| m.max(e))));
            let since = cs
                .iter()
                .filter(|(sha, e)| self.current(&a, sha) && other.is_none_or(|o| *e > o))
                .map(|x| x.1)
                .fold(None, |m: Option<f64>, e| Some(m.map_or(e, |m| m.min(e))));
            if let Some(v) = since {
                out.insert(a, v);
            }
        }
        out
    }

    /// Every verdict row, before its lane and epoch are checked: the asks', dispatch's errors and
    /// rows, the triager's, the planner's, the sweep's and the reviewers'.
    fn rows(&self, src: &Sources) -> Vec<Value> {
        let mut out = self.ask_rows(src);
        out.extend(self.dispatch_rows(src));
        out.extend(self.runner_rows(src));
        out.extend(src.reviews.iter().cloned());
        out
    }

    /// One row per judged ask. The human label of an ask with options is the option its answer
    /// names (picks); a free-text ask keeps its answer unless a session typed it. An ask a standing
    /// order answered is the human word itself, not a verdict.
    fn ask_rows(&self, src: &Sources) -> Vec<Value> {
        let agent = self.by("ask-answers");
        let mut out = Vec::new();
        for a in &src.asks {
            if !s(a, "standing_order").is_empty()
                || s(a, "kind") == "approval"
                || (a.at("judge_rule").as_str() == Some("gate") && s(a, "judge_call").is_empty())
            {
                continue;
            }
            let judge = s(a, "judge");
            let kind = match judge {
                "human" => "defer",
                "error" => "error",
                _ => "answer",
            };
            let want = if judge == "take-recommend" {
                s(a, "recommend").to_string()
            } else {
                judge.strip_prefix("answer:").unwrap_or(judge).to_string()
            };
            let options = s(a, "options");
            let answer = a.at("answer");
            let human: Option<String> = match src.picks.get(&a.at("id").text()) {
                Some(p) => Some(p.clone()),
                None if !options.is_empty() || s(a, "answer").starts_with("in session:") => None,
                None => answer.as_str().map(str::to_string),
            };
            let status = a.at("status");
            let answered_by = a.at("answered_by");
            let is_hard = |k: &str| {
                let v = s(a, k);
                !v.is_empty() && self.p.hard.iter().any(|h| h == v)
            };
            let why: Option<String> = if status.as_str() != Some("answered") {
                Some(format!(
                    "{} unanswered",
                    if status.truthy() {
                        status.text()
                    } else {
                        "closed".into()
                    }
                ))
            } else if answered_by.truthy() && answered_by.as_str() != Some("human") {
                Some(format!("answered by the {}", answered_by.text()))
            } else if human.is_none() {
                Some(
                    if options.is_empty() {
                        "free text in session"
                    } else {
                        "answer naming no option"
                    }
                    .into(),
                )
            } else if kind == "answer" {
                None
            } else if s(a, "judge_rule") == "unclear-ask" {
                Some("unclear ask".into())
            } else if is_hard("judge_type") || is_hard("judge_rule") {
                Some("hard stop".into())
            } else if s(a, "judge_type").is_empty() {
                Some("untyped deferral".into())
            } else if s(a, "recommend").is_empty() {
                Some("no recommendation".into())
            } else {
                None
            };
            let live = answered_by.as_str() == Some("judge") && kind == "answer";
            let over = s(a, "judge_override");
            let lower = |x: &str| x.to_ascii_lowercase();
            let outcome = if kind == "error" {
                Value::Null
            } else if live {
                st(match over {
                    "" => "pending",
                    "kept" => "tp",
                    "none" => "unscorable",
                    _ => "fp",
                })
            } else if status.as_str() == Some("pending") {
                st("pending")
            } else if why.is_some() {
                st("unscorable")
            } else {
                let h = lower(human.as_deref().unwrap_or(""));
                st(if kind == "answer" {
                    if h == lower(&want) {
                        "tp"
                    } else {
                        "fp"
                    }
                } else if h == lower(s(a, "recommend")) {
                    "fn"
                } else {
                    "tn"
                })
            };
            let human_v = if answered_by.as_str() == Some("judge") {
                st(over)
            } else {
                match &human {
                    Some(h) => st(h),
                    None if answer.truthy() => answer.clone(),
                    None => st(""),
                }
            };
            let unscorable = if outcome.as_str() != Some("unscorable") {
                Value::Null
            } else if live {
                st("live answer not reviewed")
            } else {
                why.map_or(Value::Null, Value::Str)
            };
            out.push(Value::obj(vec![
                ("agent", agent.clone()),
                ("id", a.at("id").clone()),
                ("project", a.at("project").clone()),
                ("question", a.at("question").clone()),
                ("rule", or_empty(a, "judge_rule")),
                ("type", or_empty(a, "judge_type")),
                ("level", or_empty(a, "judge_level")),
                (
                    "level_raised",
                    Value::Bool(a.at("judge_level_raised").as_str() == Some("true")),
                ),
                (
                    "human_only",
                    Value::Bool(a.at("judge_human_only").as_str() == Some("true")),
                ),
                ("kind", st(kind)),
                ("live", Value::Bool(live)),
                (
                    "assumed",
                    Value::Bool(live && !s(a, "assume_at").is_empty()),
                ),
                ("want", Value::Str(want)),
                ("human", human_v),
                ("reason", or_empty(a, "judge_reason")),
                ("evidence", or_empty(a, "judge_evidence")),
                ("at", a.at("judged_at").clone()),
                ("answered_at", a.at("answered_at").clone()),
                ("judge_call", or_empty(a, "judge_call")),
                ("outcome", outcome),
                ("unscorable", unscorable),
            ]));
        }
        out
    }

    /// Dispatch: an error line is one verdict each (the row is judged again); otherwise the newest
    /// verdict per row, labelled by its queue item: done ok landed, done otherwise or a later
    /// `failed` line did not. A run that ended for a cause outside the model (UNRATED_ENDS) labels
    /// nothing. A `cleared` does not undo a failure, so the newest `failed` per row counts.
    fn dispatch_rows(&self, src: &Sources) -> Vec<Value> {
        let agent = self.by("dispatch-queue");
        let row_key = |v: &Value| format!("{}\u{0}{}", v.at("project").text(), v.at("key").text());
        let mut failed: HashMap<String, Option<f64>> = HashMap::new();
        for v in src.verdicts.iter().filter(|v| s(v, "verdict") == "failed") {
            failed.insert(row_key(v), epoch(v.at("at")));
        }
        // A row can have a shaping item and the work item queued after it: the verdict is labelled
        // by the first non-shaping item queued at or after it, else the newest non-shaping one.
        struct Item {
            q: Option<f64>,
            shaping: bool,
            value: String,
        }
        let mut items: HashMap<String, Vec<Item>> = HashMap::new();
        for v in src
            .queue
            .iter()
            .filter(|v| s(v, "from").starts_with("board:"))
        {
            let rest = if v.at("status").as_str() != Some("ok")
                && self.p.unrated.iter().any(|u| u == s(v, "end_reason"))
            {
                "unrated".to_string()
            } else {
                or_empty(v, "status").text()
            };
            let state = match v.at("state") {
                Value::Null => String::new(),
                x => x.text(),
            };
            items
                .entry(
                    s(v, "from")
                        .strip_prefix("board:")
                        .unwrap_or("")
                        .to_string(),
                )
                .or_default()
                .push(Item {
                    q: epoch(&or_empty(v, "queued")),
                    shaping: s(v, "tags").split(' ').any(|t| t == "shaping"),
                    value: format!("{state}/{rest}"),
                });
        }
        let item_for = |row: &str, at: f64| -> String {
            let l = items.get(row).map(Vec::as_slice).unwrap_or(&[]);
            let mut after: Vec<&Item> = l
                .iter()
                .filter(|i| !i.shaping && i.q.is_some_and(|q| q >= at))
                .collect();
            after.sort_by(|a, b| a.q.partial_cmp(&b.q).unwrap_or(std::cmp::Ordering::Equal));
            after
                .first()
                .copied()
                .or_else(|| l.iter().rfind(|i| !i.shaping))
                .map_or(String::new(), |i| i.value.clone())
        };
        let starts = self.starts(src);
        let mut out = Vec::new();
        for v in src.verdicts.iter().filter(|v| s(v, "verdict") == "error") {
            out.push(Value::obj(vec![
                ("agent", agent.clone()),
                ("id", v.at("key").clone()),
                ("project", v.at("project").clone()),
                ("question", v.at("key").clone()),
                ("rule", or_empty(v, "rule")),
                ("kind", st("error")),
                ("want", st("")),
                ("human", st("")),
                ("reason", or_empty(v, "reason")),
                ("at", v.at("at").clone()),
                ("judge_call", or_empty(v, "judge_call")),
                ("outcome", Value::Null),
            ]));
        }
        let runs: Vec<&Value> = src
            .verdicts
            .iter()
            .filter(|v| matches!(s(v, "verdict"), "dispatch" | "skip"))
            .collect();
        let at0 = |v: &Value| epoch(v.at("at")).unwrap_or(0.0);
        for r in group_by(runs, |v| {
            Value::Arr(vec![v.at("project").clone(), v.at("key").clone()])
        }) {
            let r = sort_by(r, |v| n(at0(v)));
            let v = *r.last().expect("a group has a row");
            let row = format!("{}:{}", v.at("project").text(), v.at("key").text());
            let vat = at0(v);
            let st_ = item_for(&row, vat);
            let fail = failed.get(&row_key(v)).copied().flatten().unwrap_or(-1.0) >= vat;
            let i = r
                .iter()
                .rposition(|x| s(x, "verdict") != "skip")
                .map_or(0, |i| i + 1);
            let skip0 = r.get(i).map_or(0.0, |x| at0(x));
            let hand = starts
                .by_row
                .get(&row)
                .into_iter()
                .flatten()
                .filter(|(by, e)| {
                    !matches!(by.as_str(), Some("dispatch" | "resume"))
                        && e.is_some_and(|e| e >= skip0)
                })
                .filter_map(|(_, e)| *e)
                .fold(None, |m: Option<f64>, e| Some(m.map_or(e, |m| m.min(e))));
            let skip = s(v, "verdict") == "skip";
            let outcome = if skip {
                if self.p.now - skip0 < self.p.settle {
                    "pending"
                } else if hand.is_some() {
                    "fn"
                } else {
                    "tn"
                }
            } else if fail || st_.starts_with("done/failed") || st_.starts_with("done/cancelled") {
                "fp"
            } else if st_ == "done/ok" {
                "tp"
            } else {
                "pending"
            };
            let human = if fail {
                "failed".to_string()
            } else if skip && hand.is_some() {
                "started by hand".to_string()
            } else {
                st_
            };
            out.push(Value::obj(vec![
                ("agent", agent.clone()),
                ("id", v.at("key").clone()),
                ("project", v.at("project").clone()),
                ("question", v.at("key").clone()),
                ("rule", or_empty(v, "rule")),
                ("kind", st(if skip { "defer" } else { "answer" })),
                ("want", st("start")),
                ("human", Value::Str(human)),
                ("reason", or_empty(v, "reason")),
                ("at", v.at("at").clone()),
                ("answered_at", Value::Null),
                ("judge_call", or_empty(v, "judge_call")),
                ("outcome", st(outcome)),
            ]));
        }
        out
    }

    /// Every start of a queue item, keyed by its board row and by the row's id, with who started it.
    fn starts(&self, src: &Sources) -> Starts {
        let mut st = Starts::default();
        for v in src.queue.iter().filter(|v| !v.at("started").is_null()) {
            let key = match v.at("row") {
                Value::Null => match v.at("from") {
                    Value::Str(f) => f.strip_prefix("board:").unwrap_or(f).to_string(),
                    x => x.text(),
                },
                x => x.text(),
            };
            let e = epoch(v.at("started"));
            let id = key.rsplit(':').next().unwrap_or("").to_string();
            st.by_row
                .entry(key)
                .or_default()
                .push((v.at("by").clone(), e));
            st.by_id.entry(id).or_default().push(e);
        }
        st
    }

    /// The triager's, the planner's and the sweep's rows, from the chain event log.
    fn runner_rows(&self, src: &Sources) -> Vec<Value> {
        let p = self.p;
        let ev: Vec<Value> = src
            .ingest
            .iter()
            .filter_map(|v| {
                let e = epoch(v.at("ts"))?;
                let mut v = v.clone();
                v.put("e", n(e));
                Some(v)
            })
            .collect();
        let ef = |v: &Value| v.at("e").f();
        let plans: BTreeMap<String, Vec<&Value>> = {
            let mut m: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
            for v in ev.iter().filter(|v| s(v, "action") == "planned") {
                m.entry(v.at("id").text()).or_default().push(v);
            }
            m
        };
        // The planner writes in the minute up to its `planned` record on the row, and those writes touch nothing.
        let planner = |id: &str, e: f64| {
            plans
                .get(id)
                .is_some_and(|l| l.iter().any(|pv| ef(pv) - 60.0 <= e && e <= ef(pv)))
        };
        // Split rows, by the row they were split from: #of/<id> in the text of an added row, or
        // +#of/<id> in a re-tag; a -#of/<id> moves the row away, so it splits nothing.
        let mut kids: HashMap<String, Vec<(Value, f64)>> = HashMap::new();
        for v in ev
            .iter()
            .filter(|v| matches!(s(v, "action"), "added" | "tagged"))
        {
            let text = if s(v, "action") == "added" {
                s(v, "text")
            } else {
                ""
            };
            if let Some(par) = tag_after(text, "#of/").or_else(|| tag_after(s(v, "why"), "+#of/")) {
                kids.entry(par.to_string())
                    .or_default()
                    .push((v.at("id").clone(), ef(v)));
            }
        }
        // A dup is a later line joined to the row: it repeats the row, so it corrects nothing.
        let touch = bykey(
            ev.iter().filter(|v| {
                matches!(s(v, "action"), "edited" | "dropped" | "rehomed" | "tagged")
                    && !pass_only(v)
            }),
            |v| v.at("id").text(),
        );
        let mut slugs: HashMap<String, Vec<String>> = HashMap::new();
        for v in src
            .queue
            .iter()
            .filter(|v| !v.at("slug").is_null() && s(v, "from").starts_with("board:"))
        {
            let id = s(v, "from").rsplit(':').next().unwrap_or("").to_string();
            slugs.entry(id).or_default().push(v.at("slug").text());
        }
        // A session line is filed on the lane its writer tagged, so a dispatch drop of one is the
        // dispatch lane's call on the work, not on the filing; the triage row's own session shaping
        // or closing it is the work going on, though its rehome still corrects the filing.
        let session_line = |f: &Value| has_word(s(f, "text"), "#agent") && has_from(s(f, "text"));
        let dispatch_drop =
            |t: &Value| s(t, "action") == "dropped" && s(t, "by") == "fleet-dispatch";
        let own = |t: &Value, f: &Value| {
            let b = s(t, "by");
            let fid = f.at("id").text();
            s(t, "action") != "rehomed"
                && !b.is_empty()
                && (b == fid || slugs.get(&fid).is_some_and(|l| l.iter().any(|x| x == b)))
        };
        // A row a runner wrote is right when nothing edits, drops, moves or re-tags it for the
        // settle window, writes by the planner aside; each stays pending until its window ends.
        let untouched = |f: &Value, source: &str| -> Value {
            let tr = source == "triage-untouched";
            let sl = tr && session_line(f);
            let fid = f.at("id").text();
            let fe = ef(f);
            let t = touch.get(&fid).and_then(|l| {
                l.iter().copied().find(|t| {
                    let te = ef(t);
                    te > fe
                        && te <= fe + p.settle
                        && !planner(&fid, te)
                        && !(sl && dispatch_drop(t))
                        && !(tr && own(t, f))
                })
            });
            let to = s(f, "to");
            Value::obj(vec![
                ("agent", self.by(source)),
                ("id", f.at("id").clone()),
                (
                    "project",
                    if to.is_empty() {
                        f.at("from").clone()
                    } else {
                        f.at("to").clone()
                    },
                ),
                ("question", or_empty(f, "text")),
                ("rule", st("")),
                ("kind", st("answer")),
                ("want", st("untouched")),
                (
                    "human",
                    match t {
                        None => st(""),
                        Some(t) => Value::Str(format!(
                            "{}{}",
                            t.at("action").text(),
                            if s(t, "by").is_empty() {
                                String::new()
                            } else {
                                format!(" by {}", t.at("by").text())
                            }
                        )),
                    },
                ),
                ("reason", st("")),
                ("at", f.at("ts").clone()),
                ("answered_at", t.map_or(Value::Null, |t| t.at("ts").clone())),
                ("judge_call", st("")),
                (
                    "outcome",
                    st(if p.now - fe < p.settle {
                        "pending"
                    } else if t.is_some() {
                        "fp"
                    } else {
                        "tp"
                    }),
                ),
            ])
        };
        // A row the sweep model filed carries its quote; a row it sends to the outbox comes back as
        // a filed event by inbox-triage, and the quote marks it a sweep row.
        let sweep_row = |f: &Value| sweep_quote(s(f, "text")) && !s(f, "text").contains("#of/");
        let mut out: Vec<Value> = ev
            .iter()
            .filter(|f| {
                s(f, "action") == "filed"
                    && match f.at("by") {
                        Value::Null | Value::Bool(false) => true,
                        Value::Str(b) => matches!(b.as_str(), "" | "human" | "inbox-triage"),
                        _ => false,
                    }
                    && !sweep_row(f)
            })
            .map(|f| untouched(f, "triage-untouched"))
            .collect();
        // Plan: right when the planned row (or a row split from it in the same run) starts before
        // any re-split: a later plan, or a row split from it by someone else after it.
        let starts = self.starts(src);
        let mut planrows = Vec::new();
        for (pid, l) in &plans {
            let pv = l
                .iter()
                .copied()
                .reduce(|a, b| if ef(b) < ef(a) { b } else { a })
                .expect("a plan group has a row");
            let pe = ef(pv);
            let mine = kids.get(pid).map(Vec::as_slice).unwrap_or(&[]);
            let mut ids = vec![pv.at("id").text()];
            ids.extend(
                mine.iter()
                    .filter(|(_, e)| planner(pid, *e))
                    .map(|(id, _)| id.text()),
            );
            let min = |it: &mut dyn Iterator<Item = f64>| {
                it.fold(None, |m: Option<f64>, e| Some(m.map_or(e, |m| m.min(e))))
            };
            let go = min(&mut ids
                .iter()
                .flat_map(|i| starts.by_id.get(i).into_iter().flatten())
                .filter_map(|e| *e)
                .filter(|e| *e >= pe));
            let resplit = min(&mut l.iter().map(|x| ef(x)).filter(|e| *e > pe).chain(
                mine.iter()
                    .filter(|(_, e)| *e > pe && !planner(pid, *e))
                    .map(|(_, e)| *e),
            ));
            let wrong = resplit.is_some_and(|r| go.is_none_or(|g| r < g));
            planrows.push(Value::obj(vec![
                ("agent", self.by("plan-dispatched")),
                ("id", pv.at("id").clone()),
                ("project", or_empty(pv, "from")),
                ("question", or_empty(pv, "text")),
                ("rule", st("")),
                ("kind", st("answer")),
                ("want", st("started whole")),
                (
                    "human",
                    st(if wrong {
                        "re-split"
                    } else if go.is_some() {
                        "started"
                    } else {
                        ""
                    }),
                ),
                ("reason", or_empty(pv, "why")),
                ("at", pv.at("ts").clone()),
                ("answered_at", Value::Null),
                ("judge_call", st("")),
                (
                    "outcome",
                    st(if wrong {
                        "fp"
                    } else if go.is_some() {
                        "tp"
                    } else {
                        "pending"
                    }),
                ),
            ]));
        }
        out.extend(planrows);
        out.extend(
            ev.iter()
                .filter(|f| matches!(s(f, "action"), "added" | "filed") && sweep_row(f))
                .map(|f| untouched(f, "sweep-untouched")),
        );
        out
    }

    /// The counts and rates of a set of rows.
    fn stats(&self, r: &[&Value]) -> Value {
        let count = |f: &dyn Fn(&Value) -> bool| r.iter().filter(|v| f(v)).count() as f64;
        let is = |v: &Value, k: &str, w: &str| v.at(k).as_str() == Some(w);
        let yes = |v: &Value, k: &str| v.at(k) == &Value::Bool(true);
        let verdicts = r.len() as f64;
        let errors = count(&|v| is(v, "kind", "error"));
        let answered = count(&|v| is(v, "kind", "answer"));
        let live_answered = count(&|v| yes(v, "live"));
        let human_only = count(&|v| yes(v, "human_only"));
        let missed = count(&|v| is(v, "kind", "miss"));
        let unscorable = count(&|v| is(v, "outcome", "unscorable"));
        let [tp, fp, fn_, tn] = ["tp", "fp", "fn", "tn"].map(|o| count(&|v| is(v, "outcome", o)));
        let by: Vec<(String, Value)> = group_by(
            r.iter()
                .filter(|v| is(v, "outcome", "unscorable"))
                .map(|v| v.at("unscorable").clone())
                .collect(),
            |x| x.clone(),
        )
        .into_iter()
        .map(|g| (g[0].text(), n(g.len() as f64)))
        .collect();
        let (lo, hi) = wilson(tp, tp + fp);
        // Each verdict carries its share of its call: one dispatch call judges many rows.
        let j: Vec<(&Value, &str)> = r
            .iter()
            .filter_map(|v| {
                let jc = v.at("judge_call").as_str()?;
                self.call_of(jc).map(|c| (c, jc))
            })
            .collect();
        let d: Vec<f64> = j
            .iter()
            .filter_map(|(c, _)| c.at("duration_ms").as_f64())
            .collect();
        let cost = if j.is_empty() {
            Value::Null
        } else {
            let sum = j
                .iter()
                .map(|(c, jc)| {
                    c.at("cost_usd").as_f64().unwrap_or(0.0)
                        / self.share.get(*jc).copied().unwrap_or(0.0)
                })
                .fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a + x)))
                .unwrap_or(0.0);
            n((sum / j.len() as f64 * 10000.0).round() / 10000.0)
        };
        Value::obj(vec![
            ("verdicts", n(verdicts)),
            ("errors", n(errors)),
            ("answered", n(answered)),
            ("live_answered", n(live_answered)),
            ("human_only", n(human_only)),
            (
                "human_only_live",
                n(count(&|v| yes(v, "human_only") && yes(v, "live"))),
            ),
            ("assumed", n(count(&|v| yes(v, "assumed")))),
            (
                "assumed_overridden",
                n(count(&|v| yes(v, "assumed") && is(v, "outcome", "fp"))),
            ),
            ("deferred", n(count(&|v| is(v, "kind", "defer")))),
            ("missed", n(missed)),
            ("pending", n(count(&|v| is(v, "outcome", "pending")))),
            ("unscorable", n(unscorable)),
            ("unscorable_by", Value::Obj(by)),
            ("tp", n(tp)),
            ("fp", n(fp)),
            ("fn", n(fn_)),
            ("tn", n(tn)),
            ("scored", n(tp + fp + fn_ + tn)),
            ("coverage", pct(answered, verdicts - errors - missed)),
            (
                "unscorable_pct",
                pct(unscorable, verdicts - errors - missed),
            ),
            ("live_pct", pct(live_answered, verdicts - errors)),
            ("precision", pct(tp, tp + fp)),
            ("recall", pct(tp, tp + fn_)),
            ("false_defer_pct", pct(fn_ - missed, fn_ - missed + tn)),
            ("kappa", kappa(tp, fp, fn_, tn)),
            ("precision_lo", lo),
            ("precision_hi", hi),
            ("p50_ms", quantile(d.clone(), 0.5)),
            ("p95_ms", quantile(d, 0.95)),
            ("cost_per_verdict", cost),
        ])
    }

    /// One row of the verdict list: what the judge said, and what became of it in plain words.
    fn listed(v: &Value) -> Value {
        let live = v.at("live").truthy();
        let outcome = v.at("outcome").as_str().unwrap_or("");
        let said = if s(v, "kind") == "error" {
            "error"
        } else if live {
            "answered"
        } else if s(v, "kind") == "answer" {
            "would answer"
        } else {
            "passed"
        };
        let you = if outcome == "pending" {
            st("pending")
        } else if live && outcome == "tp" {
            st("kept")
        } else if live && s(v, "human") == "none" {
            st("not reviewed")
        } else {
            v.at("human").clone()
        };
        let score = match outcome {
            "tp" | "tn" => "right",
            "fp" => "wrong",
            "fn" => "needless",
            "pending" => "pending",
            _ => "-",
        };
        let mut o = v.fields(&[
            "id",
            "project",
            "question",
            "rule",
            "type",
            "level",
            "level_raised",
            "human_only",
        ]);
        for (k, x) in [
            ("call", v.at("judge_call").clone()),
            ("judge", v.at("want").clone()),
            ("reason", v.at("reason").clone()),
            ("evidence", v.at("evidence").clone()),
            ("said", st(said)),
            ("you", you),
            ("score", st(score)),
            ("at", v.at("e").clone()),
        ] {
            o.put(k, x);
        }
        o
    }

    /// The report over the last `days` days (None for all of them), of the lanes `want` under the
    /// current prompt unless `any`.
    pub fn report(&self, want: &[String], any: bool, days: Option<u64>) -> Value {
        let p = self.p;
        let mut since = days.map(|d| p.now - d as f64 * 86400.0);
        if p.wm > 0.0 && since.is_none_or(|x| x < p.wm) {
            since = Some(p.wm);
        }
        let in_window = |e: Option<f64>| since.is_none_or(|x| e.is_some_and(|e| e >= x));
        let inscope = |ag: &str, v: &Value| {
            let e = v.at("e").as_f64();
            let jc = s(v, "judge_call");
            let sc = self.src(ag);
            in_window(e)
                && (any
                    || self.current(ag, self.call_of(jc).map_or("", |c| s(c, "prompt_sha")))
                    || (jc.is_empty()
                        && RUNNERS.contains(&sc)
                        && self.since_sha.get(ag).is_some_and(|x| e.is_some_and(|e| e >= *x)))
                    // A reviewer has no prompt of ours to cut at: every finding counts.
                    || sc == "review-fixed")
        };
        let empty: Vec<Value> = Vec::new();
        let mut agents = Vec::new();
        for ag in want {
            let every = self.lane.get(ag).unwrap_or(&empty);
            let mine: Vec<&Value> = every.iter().filter(|v| inscope(ag, v)).collect();
            let cl: Vec<&Value> = self
                .calls
                .iter()
                .filter(|c| {
                    c.at("agent").as_str() == Some(ag)
                        && in_window(c.at("e").as_f64())
                        && (any || self.current(ag, s(c, "prompt_sha")))
                })
                .collect();
            let sc = self.src(ag);
            let lv: Vec<String> = match sc {
                "ask-answers" => p.live.clone(),
                "dispatch-queue" => vec!["*".into()],
                _ => Vec::new(),
            };
            // The word a score cell puts after its percent; a lane with no counted outcome has none.
            let lb = match sc {
                "ask-answers" => Some("agree"),
                "dispatch-queue" => Some("merged"),
                "triage-untouched" | "sweep-untouched" => Some("untouched"),
                "plan-dispatched" => Some("dispatched"),
                "review-fixed" => Some("fixed"),
                _ => None,
            };
            let mut total = self.stats(&mine);
            if sc == "review-fixed" {
                total.put("kappa", Value::Null);
            } else {
                total.put("recall", Value::Null);
            }
            let rules: Vec<Value> = group_by(mine.clone(), |v| v.at("rule").clone())
                .into_iter()
                .map(|g| {
                    let rl = g[0].at("rule").clone();
                    // jq's `$rl + "@"`: null + "@" is "@".
                    let pre = format!(
                        "{}@",
                        if rl.is_null() {
                            String::new()
                        } else {
                            rl.text()
                        }
                    );
                    let mut o = self.stats(&g);
                    o.put("rule", rl);
                    o.put(
                        "live",
                        Value::Bool(lv.iter().any(|x| x == "*" || x.starts_with(&pre))),
                    );
                    o.put("recall", Value::Null);
                    o
                })
                .collect();
            let rules = sort_by(rules, |r| n(-r.at("verdicts").f()));
            let when = |v: &Value| {
                let a = v.at("answered_at");
                epoch(if a.truthy() { a } else { v.at("at") })
            };
            let misses: Vec<Value> = sort_by(
                mine.iter()
                    .filter(|v| s(v, "outcome") == "fp")
                    .copied()
                    .collect(),
                |v| n(-when(v).unwrap_or(0.0)),
            )
            .into_iter()
            .take(p.nmiss)
            .map(|v| {
                let mut o = v.fields(&["id", "project", "question"]);
                o.put("judge", v.at("want").clone());
                o.put("reason", v.at("reason").clone());
                o.put("answer", v.at("human").clone());
                o.put("rule", v.at("rule").clone());
                o.put("answered_at", opt(when(v)));
                o
            })
            .collect();
            let truth = match sc {
                "ask-answers" => "the human answer to the ask, and the review of a live answer (kept or another option; none is not scored)".to_string(),
                "dispatch-queue" => "the queue item a dispatched row became: done ok landed, failed or cancelled did not; a skip is a false defer when the row is then started by hand".to_string(),
                "triage-untouched" => format!("the chain event log: a filed row is right when nothing edits, drops, moves or re-tags it for {}h", crate::json::num(p.settle / 3600.0)),
                "plan-dispatched" => "the chain event log and the queue: a planned row is right when it starts before anyone re-splits it".to_string(),
                "sweep-untouched" => format!("the chain event log: a row the sweep model filed is right when nothing edits, drops, moves or re-tags it for {}h", crate::json::num(p.settle / 3600.0)),
                "review-fixed" => "the findings record against git: a finding is right when its lines change before the PR merges or a fix or revert commit changes them within the window after; a fix or revert of a line the PR added that no finding flagged is a miss".to_string(),
                "unrecorded" => "not recorded: the lane leaves no counted outcome, so only its calls show".to_string(),
                _ => format!("unknown SCORE {}: judges.md lists the truth sources", st(sc).to_json()),
            };
            let durs: Vec<f64> = cl
                .iter()
                .filter_map(|c| c.at("duration_ms").as_f64())
                .collect();
            let cost: f64 = cl
                .iter()
                .map(|c| c.at("cost_usd").as_f64().unwrap_or(0.0))
                .sum();
            let calls = Value::obj(vec![
                ("n", n(cl.len() as f64)),
                (
                    "errors",
                    n(cl.iter()
                        .filter(|c| {
                            let ex = c.at("exit");
                            (ex.truthy() && ex.as_f64() != Some(0.0))
                                || c.at("is_error") == &Value::Bool(true)
                        })
                        .count() as f64),
                ),
                ("p50_ms", quantile(durs.clone(), 0.5)),
                ("p95_ms", quantile(durs, 0.95)),
                ("cost_usd", n((cost * 10000.0).round() / 10000.0)),
            ]);
            // What the human reads rather than a score, so every prompt counts: a policy change must
            // not empty the list or reset the week. score_7d is the week as the Workers score cell
            // and the day-log rollup show it, a percent only from AGENT_ASK_LIVE_BAR rows.
            let week: Vec<&Value> = every
                .iter()
                .filter(|v| v.at("e").as_f64().unwrap_or(0.0) >= p.now - 7.0 * 86400.0)
                .collect();
            let wk = self.stats(&week);
            let (tp, nn, pend) = (
                wk.at("tp").f(),
                wk.at("tp").f() + wk.at("fp").f(),
                wk.at("pending").f(),
            );
            let bar = crate::json::num(p.bar);
            let prec = wk.at("precision").clone();
            let score_7d = Value::obj(vec![
                ("window", st("7d")),
                ("right", n(tp)),
                ("n", n(nn)),
                ("pending", n(pend)),
                (
                    "value",
                    if lb.is_some() && nn >= p.bar {
                        prec.clone()
                    } else {
                        Value::Null
                    },
                ),
                (
                    "text",
                    Value::Str(match lb {
                        None => "-".into(),
                        Some(_) if nn < p.bar => format!("n<{bar}"),
                        Some(l) => format!(
                            "{}% {l}",
                            prec.as_f64()
                                .map_or("null".into(), |x| crate::json::num(x.round()))
                        ),
                    }),
                ),
                (
                    "title",
                    Value::Str(match lb {
                        None => format!("{sc}: no counted outcome"),
                        Some(_) => format!(
                            "7d, {} of {} right, {} pending, {sc}{}",
                            crate::json::num(tp),
                            crate::json::num(nn),
                            crate::json::num(pend),
                            if nn < p.bar {
                                format!("; a percent at {bar} rows")
                            } else {
                                String::new()
                            }
                        ),
                    }),
                ),
            ]);
            let mut o = Value::obj(vec![
                ("agent", st(ag)),
                (
                    "prompt_sha",
                    st(&self
                        .shas
                        .at(ag)
                        .items()
                        .iter()
                        .map(|x| x.text())
                        .collect::<Vec<_>>()
                        .join(" ")),
                ),
                ("score", st(sc)),
                ("truth", Value::Str(truth)),
                ("live", Value::Arr(lv.iter().map(|x| st(x)).collect())),
                ("calls", calls),
                ("total", total),
                ("rules", Value::Arr(rules)),
                ("misses", Value::Arr(misses)),
                ("week", wk),
                ("score_7d", score_7d),
            ]);
            if sc == "ask-answers" {
                let listed: Vec<Value> = sort_by(
                    every
                        .iter()
                        .filter(|v| since.is_none_or(|x| v.at("e").as_f64().unwrap_or(0.0) >= x))
                        .collect(),
                    |v| n(-v.at("e").as_f64().unwrap_or(0.0)),
                )
                .into_iter()
                .take(p.nverdicts)
                .map(Self::listed)
                .collect();
                o.put("verdicts", Value::Arr(listed));
                o.put("cells", Value::Arr(self.cells(&mine, &lv)));
            }
            agents.push(o);
        }
        Value::obj(vec![
            ("at", n(p.now)),
            (
                "scope",
                Value::obj(vec![
                    ("prompt", st(if any { "any" } else { "current" })),
                    ("days", days.map_or(Value::Null, |d| n(d as f64))),
                ]),
            ),
            // The fleet peers whose calls of the every-node lanes were read, and each one that was not, with why.
            ("peers", self.peers.clone()),
            ("agents", Value::Arr(agents)),
        ])
    }

    /// One cell per type and impact level, in scope: what a promotion is weighed on. A live cell
    /// counts only reviewed answers (`audited`), never silence.
    fn cells(&self, mine: &[&Value], lv: &[String]) -> Vec<Value> {
        let rows: Vec<&Value> = mine
            .iter()
            .filter(|v| s(v, "kind") != "error")
            .copied()
            .collect();
        let cells: Vec<Value> = group_by(rows, |v| {
            Value::Arr(vec![v.at("type").clone(), v.at("level").clone()])
        })
        .into_iter()
        .map(|g| {
            let (t, l) = (g[0].at("type").clone(), g[0].at("level").clone());
            let cell = format!("{}@{}", t.text(), l.text());
            let mut o = self.stats(&g);
            o.put("type", t);
            o.put("level", l);
            o.put(
                "live",
                Value::Bool(lv.iter().any(|x| x == "*" || *x == cell)),
            );
            o.put(
                "audited",
                n(g.iter()
                    .filter(|v| v.at("live").truthy() && matches!(s(v, "outcome"), "tp" | "fp"))
                    .count() as f64),
            );
            o.put(
                "level_raised_pct",
                pct(
                    g.iter().filter(|v| v.at("level_raised").truthy()).count() as f64,
                    g.len() as f64,
                ),
            );
            o
        })
        .collect();
        let rank = |c: &Value| {
            let l = c.at("level");
            n(self
                .p
                .levels
                .iter()
                .position(|x| l.as_str() == Some(x))
                .map_or(-1.0, |i| i as f64))
        };
        let mut keyed: Vec<(Value, Value)> = cells
            .into_iter()
            .map(|c| (Value::Arr(vec![c.at("type").clone(), rank(&c)]), c))
            .collect();
        keyed.sort_by(|a, b| cmp(&a.0, &b.0));
        keyed.into_iter().map(|(_, c)| c).collect()
    }
}

/// Every start of a queue item: by its board row with who started it, and by the row's id.
#[derive(Default)]
struct Starts {
    by_row: HashMap<String, Vec<(Value, Option<f64>)>>,
    by_id: HashMap<String, Vec<Option<f64>>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(json: &str) -> Value {
        crate::json::parse(json).unwrap()
    }

    #[test]
    fn the_formulas_give_jqs_numbers_and_null_where_there_is_no_denominator() {
        assert_eq!(pct(2.0, 3.0).to_json(), "66.7");
        assert_eq!(pct(1.0, 0.0), Value::Null);
        let (lo, hi) = wilson(4.0, 5.0);
        assert_eq!((lo.to_json(), hi.to_json()), ("37.6".into(), "96.4".into()));
        // clamped at both ends
        assert_eq!(wilson(0.0, 3.0).0.to_json(), "0");
        assert_eq!(wilson(3.0, 3.0).1.to_json(), "100");
        assert_eq!(wilson(0.0, 0.0), (Value::Null, Value::Null));
        assert_eq!(kappa(2.0, 1.0, 1.0, 2.0).to_json(), "0.33");
        // negative control: all one outcome has no chance term
        assert_eq!(kappa(3.0, 0.0, 0.0, 0.0), Value::Null);
        assert_eq!(quantile(vec![30.0, 10.0, 20.0], 0.5).to_json(), "20");
        assert_eq!(quantile(vec![], 0.95), Value::Null);
    }

    #[test]
    fn a_tag_or_word_counts_only_where_it_stands_alone() {
        assert_eq!(tag_after("row #of/ar-12 #go", "#of/"), Some("ar-12"));
        assert_eq!(tag_after("row x#of/ar-12", "#of/"), None);
        assert_eq!(tag_after("row #of/ ", "#of/"), None);
        assert!(has_word("a #plan b", "#plan"));
        assert!(!has_word("a #planned b", "#plan"));
        assert!(has_from("x #from/inbox"));
        assert!(!has_from("x #from/ y"));
        assert!(sweep_quote(r#"fix it; asked 12-29 "the quote""#));
        assert!(!sweep_quote(r#"fix it; asked 12-2 "the quote""#));
    }

    #[test]
    fn a_retag_of_pass_words_by_a_pass_is_no_touch_and_a_humans_is() {
        let pass = ev(r##"{"action":"tagged","by":"inbox-triage","why":"+#high +#size/s"}"##);
        assert!(pass_only(&pass));
        let human = ev(r##"{"action":"tagged","by":"human","why":"+#high +#size/s"}"##);
        assert!(!pass_only(&human));
        // a priority alone is the priority pass's, whoever made it
        let prio = ev(r##"{"action":"tagged","by":"human","why":"-#low +#high"}"##);
        assert!(prio_only(&prio) && pass_only(&prio));
        // negative control: a word no pass writes keeps it a touch
        let other = ev(r##"{"action":"tagged","by":"inbox-triage","why":"+#high +#idea"}"##);
        assert!(!pass_only(&other));
        assert!(!pass_word("+#size/") && pass_word("+#why/x") && !pass_word("#high"));
    }
}
