//! The scoring: every verdict row of every scored lane, labelled by its truth source, and the report
//! over a window. A port of the bash entry's JQ_EVAL, kept to its arithmetic (jq's doubles, its
//! `round`) and its key order, so `--json` reads as it did. The standard, each lane's truth and the
//! formulas: ~/.local/src/docs/judges.md.

use crate::text::is_space;
use fleet_base::json::{field as s, group_by, n, num_or_null as opt, sort_by, text as st, Value};
use std::cmp::Ordering::Equal;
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
    /// The queue's end lists: which ends and cancels label nothing.
    pub ends: crate::queue::moveverbs::Ends,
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
pub(super) const RUNNERS: [&str; 3] = ["triage-untouched", "plan-dispatched", "sweep-untouched"];

/// `.key // ""` as a value: a string field, "" when it is null.
fn or_empty(v: &Value, k: &str) -> Value {
    match v.at(k) {
        Value::Null | Value::Bool(false) => st(""),
        x => x.clone(),
    }
}

/// jq's `if c then a else b end`, for the short choices a row is made of.
pub(super) fn tern<T>(c: bool, a: T, b: T) -> T {
    if c {
        a
    } else {
        b
    }
}

/// The items of `it` that pass `f`.
pub(super) fn keep<T>(it: impl IntoIterator<Item = T>, f: impl FnMut(&T) -> bool) -> Vec<T> {
    it.into_iter().filter(f).collect()
}

/// `f` over `it`.
pub(super) fn map<T, U>(it: impl IntoIterator<Item = T>, f: impl FnMut(T) -> U) -> Vec<U> {
    it.into_iter().map(f).collect()
}

/// The numbers at `key` of some objects, skipping the rest.
fn nums<'a>(it: impl IntoIterator<Item = &'a Value>, key: &str) -> Vec<f64> {
    it.into_iter().filter_map(|v| v.at(key).as_f64()).collect()
}

/// Copy fields of `v` into `o`: each word of `pairs` is `key=field`, or `key` for both; a trailing
/// `?` copies `.field // ""`.
fn copy(o: &mut Value, v: &Value, pairs: &str) {
    for w in pairs.split(' ') {
        let (w, empty) = w.strip_suffix('?').map_or((w, false), |w| (w, true));
        let (k, f) = w.split_once('=').unwrap_or((w, w));
        o.put(k, tern(empty, or_empty(v, f), v.at(f).clone()));
    }
}

/// The smallest of some numbers, None for none.
pub(super) fn least(it: impl IntoIterator<Item = f64>) -> Option<f64> {
    it.into_iter().reduce(f64::min)
}

/// fmt.sh's JQ_EPOCH `epoch` on a value: null for null, "" or any non-string.
fn jq_epoch(v: &Value) -> Option<f64> {
    v.as_str()
        .and_then(fleet_base::clock::epoch)
        .map(|e| e as f64)
}

/// `pct($a; $b)`: a percent to one decimal, null when `b` is 0.
pub(crate) fn pct(a: f64, b: f64) -> Value {
    tern(b > 0.0, n((a * 1000.0 / b).round() / 10.0), Value::Null)
}

/// `quantile($q)`: the value at `floor((n - 1) * q)` of the sorted numbers, null for none.
fn quantile(mut v: Vec<f64>, q: f64) -> Value {
    v.sort_by(f64::total_cmp);
    opt(v
        .get(((v.len().max(1) - 1) as f64 * q).floor() as usize)
        .copied())
}

/// The Wilson score interval, 95%, for `k` right of `n`, in percent to one decimal.
fn wilson(k: f64, total: f64) -> (Value, Value) {
    if total == 0.0 {
        return (Value::Null, Value::Null);
    }
    let (p, z2) = (k / total, 3.8416);
    let d = 1.0 + z2 / total;
    let c = (p + z2 / (2.0 * total)) / d;
    let h = ((p * (1.0 - p) / total) + z2 / (4.0 * total * total)).sqrt() * 1.96 / d;
    let at = |x: f64| ((x * 1000.0).round() / 10.0).min(100.0);
    let lo = at(c - h);
    (n(tern(lo <= 0.0, 0.0, lo)), n(at(c + h)))
}

/// Cohen's kappa of a confusion matrix, to two decimals; null with no outcome or no chance term.
fn kappa(tp: f64, fp: f64, fn_: f64, tn: f64) -> Value {
    let total = tp + fp + fn_ + tn;
    let po = (tp + tn) / total;
    let pe = ((tp + fp) * (tp + fn_) + (fn_ + tn) * (fp + tn)) / (total * total);
    let k = (((po - pe) / (1.0 - pe)) * 100.0).round() / 100.0;
    tern(total == 0.0 || pe >= 1.0, Value::Null, n(k))
}

/// `bykey(f)`: the items grouped by a string key, each group in its first order.
fn bykey<T>(
    items: impl IntoIterator<Item = T>,
    f: impl Fn(&T) -> String,
) -> BTreeMap<String, Vec<T>> {
    let mut out: BTreeMap<String, Vec<T>> = BTreeMap::new();
    for v in items {
        out.entry(f(&v)).or_default().push(v);
    }
    out
}

/// Each place `word` starts after the start of `text` or a space, with the text after it.
fn after_space<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = &'a str> {
    text.match_indices(word)
        .filter(|(i, _)| *i == 0 || text[..*i].chars().next_back().is_some_and(is_space))
        .map(move |(i, _)| &text[i + word.len()..])
}

/// The first `<prefix><id>` after the start or a space in `text`, its id `[A-Za-z0-9_-]+`: jq's
/// `capture("(^|\\s)<prefix>(?<p>[A-Za-z0-9_-]+)").p`.
fn tag_after<'a>(text: &'a str, prefix: &'a str) -> Option<&'a str> {
    let id = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    after_space(text, prefix).find_map(|rest| {
        let end = rest.find(|c: char| !id(c)).unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    })
}

/// A word that stands alone in `text`: after the start or a space, before a space or the end.
fn has_word(text: &str, word: &str) -> bool {
    after_space(text, word).any(|r| r.chars().next().is_none_or(is_space))
}

/// `#from/<something>` after the start or a space.
fn has_from(text: &str) -> bool {
    after_space(text, "#from/").any(|r| r.chars().next().is_some_and(|c| !is_space(c)))
}

/// SWEEP_ROW_RE: ask-sweep's file_row writes `<row>; asked MM-DD "<quote>"`.
pub(crate) fn sweep_quote(text: &str) -> bool {
    text.match_indices("; asked ").any(|(i, _)| {
        let b = &text.as_bytes()[i + 8..];
        b.len() >= 7
            && b.iter()
                .zip(b"00-00 \"")
                .all(|(c, w)| tern(*w == b'0', c.is_ascii_digit(), c == w))
    })
}

/// A re-tag word `+#<rest>` or `-#<rest>`, its rest.
fn tag_rest(w: &str) -> Option<&str> {
    w.strip_prefix(['+', '-']).and_then(|r| r.strip_prefix('#'))
}

/// A priority word, `+#high` or `-#low`.
fn prio_word(w: &str) -> bool {
    matches!(tag_rest(w), Some("urgent" | "high" | "normal" | "low"))
}

/// A re-tag word of a pass that gates, sizes or labels a row: a priority, a size, `#plan`, `#go`,
/// a hold, an ordering, an at or nightly wait, an ask, a desk, a PR, a green build, or an added why label.
fn pass_word(w: &str) -> bool {
    let prefixed = |r: &str| {
        [
            "size/", "hold/", "after/", "at/", "nightly/", "ask/", "desk/", "pr/", "ci/",
        ]
        .iter()
        .any(|p| r.strip_prefix(p).is_some_and(|r| !r.is_empty()))
    };
    w.strip_prefix("+#why/").is_some_and(|r| !r.is_empty())
        || prio_word(w)
        || matches!(tag_rest(w), Some("plan" | "go"))
        || tag_rest(w).is_some_and(prefixed)
}

/// A re-tag of words all of one kind, `+#high -#low`.
fn retag_of(e: &Value, word: fn(&str) -> bool) -> bool {
    let w: Vec<&str> = s(e, "why").split(' ').filter(|w| !w.is_empty()).collect();
    s(e, "action") == "tagged" && !w.is_empty() && w.into_iter().all(word)
}

/// A re-tag that only changes the priority: a call of the priority pass, which is not scored.
fn prio_only(e: &Value) -> bool {
    retag_of(e, prio_word)
}

/// A re-tag by a pass or session of only pass words; a human re-tag stays a touch.
fn pass_only(e: &Value) -> bool {
    prio_only(e) || (!matches!(s(e, "by"), "" | "human") && retag_of(e, pass_word))
}

/// A value with its epoch (`e`) from its `key`.
fn with_e(mut v: Value, key: &str) -> Value {
    let e = opt(jq_epoch(v.at(key)));
    v.put("e", e);
    v
}

type Rows<'a> = BTreeMap<String, Vec<&'a Value>>;

/// Every start of a queue item: by its board row, and by the row's id.
fn starts(src: &Sources) -> (Rows<'_>, Rows<'_>) {
    let row = |v: &&Value| match (v.at("row"), v.at("from")) {
        (Value::Null, Value::Str(f)) => f.strip_prefix("board:").unwrap_or(f).to_string(),
        (Value::Null, x) | (x, _) => x.text(),
    };
    let started = || src.queue.iter().filter(|v| !v.at("started").is_null());
    let id = |v: &&Value| row(v).rsplit(':').next().unwrap_or("").to_string();
    (bykey(started(), row), bykey(started(), id))
}

/// The epoch an event was stamped with by `with_e`.
fn ef(v: &Value) -> f64 {
    v.at("e").f()
}

/// Whether a write to row `id` at `e` is the planner's: it writes in the minute up to its
/// `planned` record on the row, and those writes touch nothing.
fn planner(plans: &Rows, id: &str, e: f64) -> bool {
    let near = |pv: &&Value| ef(pv) - 60.0 <= e && e <= ef(pv);
    plans.get(id).is_some_and(|l| l.iter().any(near))
}

/// What became of the ask `a`'s verdict: a live answer by its review, else the human answer `h`
/// against the judge's `want`, or for a deferral against the recommendation.
fn outcome(a: &Value, kind: &str, live: bool, unscored: bool, h: &str, want: &str) -> &'static str {
    let same = |x: &str| h.eq_ignore_ascii_case(x);
    let reviewed = match s(a, "judge_override") {
        "" => "pending",
        "kept" => "tp",
        "none" => "unscorable",
        _ => "fp",
    };
    match () {
        _ if kind == "error" => "",
        _ if live => reviewed,
        _ if s(a, "status") == "pending" => "pending",
        _ if unscored => "unscorable",
        _ if kind == "answer" => tern(same(want), "tp", "fp"),
        _ => tern(same(s(a, "recommend")), "fn", "tn"),
    }
}

/// Whether `e` falls in the window that starts at `since`.
fn within(since: Option<f64>, e: Option<f64>) -> bool {
    since.is_none_or(|x| e.is_some_and(|e| e >= x))
}

/// The word a score cell puts after its percent (a lane with no counted outcome has none), and the
/// truth the lane `sc` is scored against; `hours` the settle time.
fn truth(sc: &str, hours: String) -> (Option<&'static str>, String) {
    match sc {
        "ask-answers" => (Some("agree"), "the human answer to the ask, and the review of a live answer (kept or another option; none is not scored)".to_string()),
        "dispatch-queue" => (Some("merged"), "the queue item a dispatched row became: done ok landed, failed or cancelled did not, except a cancel for a reason outside the row (a hold, an ask, other work), which is not scored; a skip is a false defer when the row is then started by hand".to_string()),
        "triage-untouched" => (Some("untouched"), format!("the chain event log: a filed row is right when nothing edits, drops, moves or re-tags it for {hours}h")),
        "plan-dispatched" => (Some("dispatched"), "the chain event log and the queue: a planned row is right when it starts before anyone re-splits it".to_string()),
        "sweep-untouched" => (Some("untouched"), format!("the chain event log: a row the sweep model filed is right when nothing edits, drops, moves or re-tags it for {hours}h")),
        "review-fixed" => (Some("fixed"), "the findings record against git: a finding is right when its lines change before the PR merges or a fix or revert commit changes them within the window after; a fix or revert of a line the PR added that no finding flagged is a miss".to_string()),
        "unrecorded" => (None, "not recorded: the lane leaves no counted outcome, so only its calls show".to_string()),
        _ => (None, format!("unknown SCORE {}: judges.md lists the truth sources", st(sc).to_json())),
    }
}

/// The call stats of a lane's calls `cl`.
fn calls(cl: &[&Value]) -> Value {
    let durs = nums(cl.iter().copied(), "duration_ms");
    let cost: f64 = nums(cl.iter().copied(), "cost_usd").iter().sum();
    let failed = |c: &&&Value| {
        (c.at("exit").truthy() && c.at("exit").as_f64() != Some(0.0))
            || c.at("is_error") == &Value::Bool(true)
    };
    Value::obj(vec![
        ("n", n(cl.len() as f64)),
        ("errors", n(cl.iter().filter(failed).count() as f64)),
        ("p50_ms", quantile(durs.clone(), 0.5)),
        ("p95_ms", quantile(durs, 0.95)),
        ("cost_usd", n((cost * 10000.0).round() / 10000.0)),
    ])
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
        let calls = map(std::mem::take(&mut src.calls), |c| with_e(c, "at"));
        let call = HashMap::from_iter(map(calls.iter().enumerate(), |(i, c)| {
            (c.at("id").text(), i)
        }));
        let (peers, shas) = (src.peers.clone(), src.shas.clone());
        let (since_sha, lane, share) = Default::default();
        let mut b = Build {
            p,
            peers,
            shas,
            calls,
            call,
            since_sha,
            lane,
            share,
        };
        b.since_sha = b.since_sha();
        for r in keep(b.rows(&src), |r| !r.at("agent").is_null()) {
            let jc = r.at("judge_call");
            if jc.as_str() != Some("") {
                *b.share.entry(jc.text()).or_default() += 1.0;
            }
            let lane = b.lane.entry(r.at("agent").text()).or_default();
            lane.push(with_e(r, "at"));
        }
        b
    }

    /// A lane's SCORE, "" for none.
    fn src(&self, lane: &str) -> &str {
        let hit = self.p.src.iter().find(|(l, _)| l == lane);
        hit.map_or("", |(_, s)| s.as_str())
    }

    /// The lane scored by a truth source: the first lane in byte order whose conf names it.
    fn by(&self, source: &str) -> Value {
        let hit = self.p.src.iter().find(|(_, s)| s == source);
        hit.map_or(Value::Null, |(l, _)| st(l))
    }

    /// Whether prompt sha `sha` is one lane `a` runs now; a lane with none counts the calls that recorded none.
    fn current(&self, a: &str, sha: &str) -> bool {
        let l = self.shas.at(a).items();
        l.iter().any(|x| x.as_str() == Some(sha)) || (l.is_empty() && sha.is_empty())
    }

    fn call_of(&self, id: &str) -> Option<&Value> {
        self.call.get(id).map(|&i| &self.calls[i])
    }

    fn since_sha(&self) -> HashMap<String, f64> {
        let has = |c: &&Value| !s(c, "prompt_sha").is_empty() && c.at("e").as_f64().is_some();
        let mut out = HashMap::new();
        for (a, cs) in bykey(keep(&self.calls, has), |c| c.at("agent").text()) {
            let (cur, e) = (
                |c: &&&Value| self.current(&a, s(c, "prompt_sha")),
                |c: &&Value| c.at("e").f(),
            );
            let other = cs.iter().filter(|c| !cur(c)).map(e).reduce(f64::max);
            let mine = cs.iter().filter(cur).map(e);
            out.extend(
                least(mine.filter(|x| other.is_none_or(|o| *x > o))).map(|v| (a.clone(), v)),
            );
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
        let gate = |a: &Value| s(a, "judge_rule") == "gate" && s(a, "judge_call").is_empty();
        let ordered = |a: &Value| !s(a, "standing_order").is_empty() || s(a, "kind") == "approval";
        map(keep(&src.asks, |a| !(ordered(a) || gate(a))), |a| {
            self.ask_row(a, src, &agent)
        })
    }

    /// One ask's verdict row; `agent` the ask lane.
    fn ask_row(&self, a: &Value, src: &Sources, agent: &Value) -> Value {
        let [judge, options, rec, over] =
            ["judge", "options", "recommend", "judge_override"].map(|k| s(a, k));
        let kind = tern(
            judge == "human",
            "defer",
            tern(judge == "error", "error", "answer"),
        );
        let bare = judge.strip_prefix("answer:").unwrap_or(judge);
        let want = tern(judge == "take-recommend", rec, bare);
        let answer = a.at("answer");
        let human: Option<String> = match src.picks.get(&a.at("id").text()) {
            Some(p) => Some(p.clone()),
            None if !options.is_empty() || s(a, "answer").starts_with("in session:") => None,
            None => answer.as_str().map(str::to_string),
        };
        let by = a.at("answered_by");
        let why = self.why(a, kind, &human);
        let live = by.as_str() == Some("judge") && kind == "answer";
        let h = human.as_deref().unwrap_or("");
        let outcome = st(outcome(a, kind, live, !why.is_empty(), h, want));
        let outcome = tern(kind == "error", Value::Null, outcome);
        let human_v = match &human {
            _ if by.as_str() == Some("judge") => st(over),
            Some(h) => st(h),
            None => tern(answer.truthy(), answer.clone(), st("")),
        };
        let unscorable = match () {
            _ if outcome.as_str() != Some("unscorable") => Value::Null,
            _ if live => st("live answer not reviewed"),
            _ => tern(why.is_empty(), Value::Null, Value::Str(why)),
        };
        let flag = |k| Value::Bool(a.at(k).as_str() == Some("true"));
        let assumed = Value::Bool(live && !s(a, "assume_at").is_empty());
        let mut o = a.fields(&["id", "project", "question"]);
        let pairs = "rule=judge_rule? type=judge_type? level=judge_level? reason=judge_reason?";
        copy(&mut o, a, pairs);
        copy(
            &mut o,
            a,
            "evidence=judge_evidence? at=judged_at answered_at judge_call?",
        );
        for (k, v) in [
            ("agent", agent.clone()),
            ("level_raised", flag("judge_level_raised")),
            ("human_only", flag("judge_human_only")),
            ("kind", st(kind)),
            ("live", Value::Bool(live)),
            ("assumed", assumed),
            ("want", st(want)),
            ("human", human_v),
            ("outcome", outcome),
            ("unscorable", unscorable),
        ] {
            o.put(k, v);
        }
        o
    }

    /// Why the ask `a` cannot be scored, "" when it can; `human` its human answer.
    fn why(&self, a: &Value, kind: &str, human: &Option<String>) -> String {
        let (status, by, rec) = (a.at("status"), a.at("answered_by"), s(a, "recommend"));
        let hard = |k| !s(a, k).is_empty() && self.p.hard.iter().any(|h| h == s(a, k));
        let closed = tern(status.truthy(), status.text(), "closed".into());
        let free = tern(
            s(a, "options").is_empty(),
            "free text in session",
            "answer naming no option",
        );
        match () {
            _ if status.as_str() != Some("answered") => format!("{closed} unanswered"),
            _ if by.truthy() && by.as_str() != Some("human") => {
                format!("answered by the {}", by.text())
            }
            _ if human.is_none() => free.into(),
            _ if kind == "answer" => String::new(),
            _ if s(a, "judge_rule") == "unclear-ask" => "unclear ask".into(),
            _ if hard("judge_type") || hard("judge_rule") => "hard stop".into(),
            _ if s(a, "judge_type").is_empty() => "untyped deferral".into(),
            _ if rec.is_empty() => "no recommendation".into(),
            _ => String::new(),
        }
    }

    /// A dispatch row's verdict: its lane, row and judge's fields, then what it says and became.
    fn dispatch_row(&self, v: &Value, kind: &str, human: &str, outcome: Value) -> Value {
        let mut o = Value::obj(vec![
            ("agent", self.by("dispatch-queue")),
            ("kind", st(kind)),
            ("want", st(tern(kind == "error", "", "start"))),
            ("human", st(human)),
            ("answered_at", Value::Null),
            ("outcome", outcome),
        ]);
        copy(
            &mut o,
            v,
            "id=key project question=key rule? reason? at judge_call?",
        );
        o
    }

    /// Dispatch: an error line is one verdict each (the row is judged again); otherwise the newest
    /// verdict per row, labelled by its queue item: done ok landed, done otherwise or a later
    /// `failed` line did not. A run that ended for a cause outside the model (UNRATED_ENDS), or
    /// an item cancelled for a reason outside the row (OUTSIDE_RETURNS, OUTSIDE_CANCELS), labels nothing. A `cleared` does not undo a failure, so the newest `failed` per row counts.
    fn dispatch_rows(&self, src: &Sources) -> Vec<Value> {
        let verdict = |w: &'static str| move |v: &&Value| s(v, "verdict") == w;
        let row_of = |v: &Value| format!("{}:{}", v.at("project").text(), v.at("key").text());
        let fails = keep(&src.verdicts, verdict("failed"));
        let failed: HashMap<_, _> =
            HashMap::from_iter(map(fails, |v| (row_of(v), jq_epoch(v.at("at")))));
        // A row can have a shaping item and the work item queued after it (item_for).
        let boards = keep(&src.queue, |v| s(v, "from").starts_with("board:"));
        let items = bykey(boards, |v| s(v, "from")[6..].to_string());
        let (by_row, _) = starts(src);
        let errs = keep(&src.verdicts, verdict("error"));
        let mut out = map(errs, |v| self.dispatch_row(v, "error", "", Value::Null));
        let runs = keep(&src.verdicts, |v| {
            matches!(s(v, "verdict"), "dispatch" | "skip")
        });
        let at0 = |v: &Value| jq_epoch(v.at("at")).unwrap_or(0.0);
        let pk = |v: &&Value| Value::Arr(vec![v.at("project").clone(), v.at("key").clone()]);
        for r in group_by(runs, pk) {
            let r = sort_by(r, |v| n(at0(v)));
            let v = *r.last().expect("a group has a row");
            let (row, vat) = (row_of(v), at0(v));
            let st_ = self.item_for(&items, &row, vat);
            let fail = failed.get(&row).copied().flatten().unwrap_or(-1.0) >= vat;
            let ran = r.iter().rposition(|x| s(x, "verdict") != "skip");
            let skip0 = r.get(ran.map_or(0, |i| i + 1)).map_or(0.0, |x| at0(x));
            let by_hand = |x: &&&Value| !matches!(x.at("by").as_str(), Some("dispatch" | "resume"));
            let hand = by_row.get(&row).into_iter().flatten().filter(by_hand);
            let hand = hand.filter_map(|x| jq_epoch(x.at("started")));
            let hand = least(hand.filter(|e| *e >= skip0));
            let skip = s(v, "verdict") == "skip";
            let fresh = self.p.now - skip0 < self.p.settle;
            let bad = fail
                || ["done/failed", "done/cancelled"]
                    .iter()
                    .any(|p| st_.starts_with(p));
            let outcome = match () {
                _ if skip => tern(fresh, "pending", tern(hand.is_some(), "fn", "tn")),
                _ if bad => "fp",
                _ => tern(st_ == "done/ok", "tp", "pending"),
            };
            let by_hand = tern(skip && hand.is_some(), "started by hand", &st_);
            let (kind, human) = (tern(skip, "defer", "answer"), tern(fail, "failed", by_hand));
            out.push(self.dispatch_row(v, kind, human, st(outcome)));
        }
        out
    }

    /// The `state/status` of the queue item a dispatch verdict at `at` on `row` is labelled by: the
    /// first non-shaping item queued at or after it, else the newest non-shaping one.
    fn item_for(&self, items: &Rows, row: &str, at: f64) -> String {
        let l = items.get(row).map(Vec::as_slice).unwrap_or(&[]);
        let shaping = |i: &&&Value| s(i, "tags").split(' ').any(|t| t == "shaping");
        let work = || l.iter().filter(|i| !shaping(i));
        let q = |i: &&&Value| jq_epoch(&or_empty(i, "queued"));
        let first = work()
            .filter(|i| q(i).is_some_and(|q| q >= at))
            .min_by(|a, b| q(a).partial_cmp(&q(b)).unwrap_or(Equal));
        first
            .or_else(|| work().next_back())
            .map_or(String::new(), |v| {
                let ends = &self.p.ends;
                let unrated = match s(v, "status") {
                    "ok" => false,
                    "cancelled" if ends.outside_cancel(s(v, "return_class"), s(v, "cancel_as")) => {
                        true
                    }
                    _ => ends.unrated_end(s(v, "end_reason")),
                };
                let state = tern(v.at("state").is_null(), String::new(), v.at("state").text());
                let status = tern(unrated, "unrated".into(), or_empty(v, "status").text());
                format!("{state}/{status}")
            })
    }

    /// A runner's verdict row: what it wrote, what it wants of it, and what became of it.
    fn runner_row(&self, f: &Value, source: &str, human: Value, extra: [Value; 4]) -> Value {
        let [project, reason, answered_at, outcome] = extra;
        let want = tern(source == "plan-dispatched", "started whole", "untouched");
        Value::obj(vec![
            ("agent", self.by(source)),
            ("id", f.at("id").clone()),
            ("project", project),
            ("question", or_empty(f, "text")),
            ("rule", st("")),
            ("kind", st("answer")),
            ("want", st(want)),
            ("human", human),
            ("reason", reason),
            ("at", f.at("ts").clone()),
            ("answered_at", answered_at),
            ("judge_call", st("")),
            ("outcome", outcome),
        ])
    }

    /// The triager's, the planner's and the sweep's rows, from the chain event log.
    fn runner_rows(&self, src: &Sources) -> Vec<Value> {
        let dated = keep(&src.ingest, |v| jq_epoch(v.at("ts")).is_some());
        let ev = map(dated, |v| with_e(v.clone(), "ts"));
        let plans = bykey(keep(&ev, |v| s(v, "action") == "planned"), |v| {
            v.at("id").text()
        });
        let mut out = self.untouched_rows(src, &ev, &plans);
        out.extend(self.plan_rows(src, &ev, &plans));
        out
    }

    /// The rows triage and the sweep model filed, each scored by `untouched`.
    fn untouched_rows(&self, src: &Sources, ev: &[Value], plans: &Rows) -> Vec<Value> {
        // A dup is a later line joined to the row: it repeats the row, so it corrects nothing.
        let touched = |v: &&Value| {
            matches!(s(v, "action"), "edited" | "dropped" | "rehomed" | "tagged") && !pass_only(v)
        };
        let touch = bykey(keep(ev, touched), |v| v.at("id").text());
        let queued = keep(&src.queue, |v| {
            !v.at("slug").is_null() && s(v, "from").starts_with("board:")
        });
        let tail = |v: &&Value| s(v, "from").rsplit(':').next().unwrap_or("").to_string();
        let slugs = bykey(queued, tail);
        let ctx = [&touch, &slugs, plans];
        // A row the sweep model filed carries its quote; a row it sends to the outbox comes back as
        // a filed event by inbox-triage, and the quote marks it a sweep row.
        let sweep_row = |f: &Value| sweep_quote(s(f, "text")) && !s(f, "text").contains("#of/");
        let by_ok = |f: &Value| {
            matches!(
                or_empty(f, "by").as_str(),
                Some("" | "human" | "inbox-triage")
            )
        };
        let filed = keep(ev, |f| {
            s(f, "action") == "filed" && by_ok(f) && !sweep_row(f)
        });
        let mut out = map(filed, |f| self.untouched(f, "triage-untouched", ctx));
        let swept = keep(ev, |f| {
            matches!(s(f, "action"), "added" | "filed") && sweep_row(f)
        });
        out.extend(
            swept
                .into_iter()
                .map(|f| self.untouched(f, "sweep-untouched", ctx)),
        );
        out
    }

    /// A row a runner wrote is right when nothing edits, drops, moves or re-tags it for the settle
    /// window, writes by the planner aside; each stays pending until its window ends.
    fn untouched(&self, f: &Value, source: &str, [touch, slugs, plans]: [&Rows; 3]) -> Value {
        // A session line is filed on the lane its writer tagged, so a dispatch drop of one is the
        // dispatch lane's call on the work, not on the filing; the triage row's own session shaping
        // or closing it is the work going on, though its rehome still corrects the filing.
        let session_line = |f: &Value| has_word(s(f, "text"), "#agent") && has_from(s(f, "text"));
        let dispatch_drop =
            |t: &Value| s(t, "action") == "dropped" && s(t, "by") == "fleet-dispatch";
        let own = |t: &Value, fid: &str| {
            let b = s(t, "by");
            let slug = |l: &Vec<&Value>| l.iter().any(|x| x.at("slug").text() == b);
            s(t, "action") != "rehomed"
                && !b.is_empty()
                && (b == fid || slugs.get(fid).is_some_and(slug))
        };
        let (p, tr) = (self.p, source == "triage-untouched");
        let (sl, fid, fe) = (tr && session_line(f), f.at("id").text(), ef(f));
        let within = |e: f64| e > fe && e <= fe + p.settle && !planner(plans, &fid, e);
        let hit = |t: &&Value| within(ef(t)) && !(sl && dispatch_drop(t)) && !(tr && own(t, &fid));
        let t = touch.get(&fid).and_then(|l| l.iter().copied().find(hit));
        let said = |t: &Value| keep([s(t, "action"), s(t, "by")], |w| !w.is_empty()).join(" by ");
        let human = st(&t.map_or(String::new(), said));
        let project = tern(s(f, "to").is_empty(), f.at("from"), f.at("to")).clone();
        let later = tern(t.is_some(), "fp", "tp");
        let outcome = st(tern(p.now - fe < p.settle, "pending", later));
        let answered = t.map_or(Value::Null, |t| t.at("ts").clone());
        self.runner_row(f, source, human, [project, st(""), answered, outcome])
    }

    /// Plan: right when the planned row (or a row split from it in the same run) starts before any
    /// re-split: a later plan, or a row split from it by someone else after it.
    fn plan_rows(&self, src: &Sources, ev: &[Value], plans: &Rows) -> Vec<Value> {
        // Split rows, by the row they were split from: #of/<id> in the text of an added row, or
        // +#of/<id> in a re-tag; a -#of/<id> moves the row away, so it splits nothing.
        fn parent(v: &Value) -> Option<&str> {
            tag_after(tern(s(v, "action") == "added", s(v, "text"), ""), "#of/")
                .or_else(|| tag_after(s(v, "why"), "+#of/"))
        }
        let split = keep(ev, |v| matches!(s(v, "action"), "added" | "tagged"));
        let kids = split.into_iter().filter_map(|v| Some((parent(v)?, v)));
        let kids = bykey(kids, |x| x.0.to_string());
        let (_, by_id) = starts(src);
        let planner = |id: &str, e: f64| planner(plans, id, e);
        map(plans, |(pid, l)| {
            let pv = l.iter().min_by(|a, b| ef(a).total_cmp(&ef(b)));
            let (pv, mine) = (*pv.expect("a plan group has a row"), kids.get(pid));
            let (pe, mine) = (ef(pv), mine.map(Vec::as_slice).unwrap_or(&[]));
            let here = mine
                .iter()
                .filter(|(_, k)| planner(pid, ef(k)))
                .map(|x| x.1);
            let ids = map(std::iter::once(pv).chain(here), |v| v.at("id").text());
            let go = ids.iter().flat_map(|i| by_id.get(i).into_iter().flatten());
            let go = go.filter_map(|v| jq_epoch(v.at("started")));
            let go = least(go.filter(|e| *e >= pe));
            let later = keep(map(mine, |x| ef(x.1)), |e| *e > pe && !planner(pid, *e));
            let resplit = least(l.iter().map(|x| ef(x)).filter(|e| *e > pe).chain(later));
            let wrong = resplit.is_some_and(|r| go.is_none_or(|g| r < g));
            let human = st(tern(wrong, "re-split", tern(go.is_some(), "started", "")));
            let outcome = st(tern(wrong, "fp", tern(go.is_some(), "tp", "pending")));
            let (from, why) = (or_empty(pv, "from"), or_empty(pv, "why"));
            let extra = [from, why, Value::Null, outcome];
            self.runner_row(pv, "plan-dispatched", human, extra)
        })
    }

    /// The counts and rates of a set of rows.
    fn stats(&self, r: &[&Value]) -> Value {
        let count = |f: &dyn Fn(&Value) -> bool| r.iter().filter(|v| f(v)).count() as f64;
        let is = |v: &Value, k: &str, w: &str| v.at(k).as_str() == Some(w);
        let yes = |v: &Value, k: &str| v.at(k) == &Value::Bool(true);
        let verdicts = r.len() as f64;
        let [errors, answered, missed] =
            ["error", "answer", "miss"].map(|k| count(&|v| is(v, "kind", k)));
        let [live, human_only, assumed] =
            ["live", "human_only", "assumed"].map(|k| count(&|v| yes(v, k)));
        let [tp, fp, fn_, tn, unscorable] =
            ["tp", "fp", "fn", "tn", "unscorable"].map(|o| count(&|v| is(v, "outcome", o)));
        let unread = keep(r.iter(), |v| is(v, "outcome", "unscorable"));
        let unread = map(unread, |v| v.at("unscorable").clone());
        let count_of = |g: Vec<Value>| (g[0].text(), n(g.len() as f64));
        let by = map(group_by(unread, |x| x.clone()), count_of);
        let (lo, hi) = wilson(tp, tp + fp);
        let (d, cost) = self.call_cost(r);
        let unscored = verdicts - errors - missed;
        let hol = count(&|v| yes(v, "human_only") && yes(v, "live"));
        let overridden = count(&|v| yes(v, "assumed") && is(v, "outcome", "fp"));
        Value::obj(vec![
            ("verdicts", n(verdicts)),
            ("errors", n(errors)),
            ("answered", n(answered)),
            ("live_answered", n(live)),
            ("human_only", n(human_only)),
            ("human_only_live", n(hol)),
            ("assumed", n(assumed)),
            ("assumed_overridden", n(overridden)),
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
            ("coverage", pct(answered, unscored)),
            ("unscorable_pct", pct(unscorable, unscored)),
            ("live_pct", pct(live, verdicts - errors)),
            ("precision", pct(tp, tp + fp)),
            ("recall", pct(tp, tp + fn_)),
            ("false_defer_pct", pct(fn_ - missed, fn_ - missed + tn)),
            ("kappa", kappa(tp, fp, fn_, tn)),
            ("precision_lo", lo),
            ("precision_hi", hi),
            ("p50_ms", quantile(d.clone(), 0.5)),
            ("p95_ms", quantile(d, 0.95)),
            ("cost_per_verdict", cost.unwrap_or(Value::Null)),
        ])
    }

    /// The durations of the judge calls of rows `r`, and the mean cost per verdict. Each verdict
    /// carries its share of its call: one dispatch call judges many rows.
    fn call_cost(&self, r: &[&Value]) -> (Vec<f64>, Option<Value>) {
        let j: Vec<(&Value, &str)> = r
            .iter()
            .filter_map(|v| {
                v.at("judge_call")
                    .as_str()
                    .and_then(|jc| Some((self.call_of(jc)?, jc)))
            })
            .collect();
        let d = nums(j.iter().map(|x| x.0), "duration_ms");
        let share = |(c, jc): &(&Value, &str)| {
            c.at("cost_usd").as_f64().unwrap_or(0.0) / self.share.get(*jc).copied().unwrap_or(0.0)
        };
        let cost = j.iter().map(share).reduce(|a, x| a + x);
        (
            d,
            cost.map(|sum| n((sum / j.len() as f64 * 10000.0).round() / 10000.0)),
        )
    }

    /// One row of the verdict list: what the judge said, and what became of it in plain words.
    fn listed(v: &Value) -> Value {
        let (live, outcome, kind) = (v.at("live").truthy(), s(v, "outcome"), s(v, "kind"));
        let would = tern(kind == "answer", "would answer", "passed");
        let said = tern(kind == "error", "error", tern(live, "answered", would));
        let you = match () {
            _ if outcome == "pending" => st("pending"),
            _ if live && outcome == "tp" => st("kept"),
            _ if live && s(v, "human") == "none" => st("not reviewed"),
            _ => v.at("human").clone(),
        };
        let score = match outcome {
            "tp" | "tn" => "right",
            "fp" => "wrong",
            "fn" => "needless",
            "pending" => "pending",
            _ => "-",
        };
        let keys = "id project question rule type level level_raised human_only";
        let mut o = v.fields(&keys.split(' ').collect::<Vec<_>>());
        copy(&mut o, v, "call=judge_call judge=want reason evidence");
        o.put("said", st(said));
        o.put("you", you);
        o.put("score", st(score));
        o.put("at", v.at("e").clone());
        o
    }

    /// The report over the last `days` days (None for all of them), of the lanes `want` under the
    /// current prompt unless `any`.
    pub fn report(&self, want: &[String], any: bool, days: Option<u64>) -> Value {
        let p = self.p;
        let span = days.map(|d| p.now - d as f64 * 86400.0);
        let since = [span, (p.wm > 0.0).then_some(p.wm)]
            .into_iter()
            .flatten()
            .reduce(f64::max);
        let scope = Value::obj(vec![
            ("prompt", st(tern(any, "any", "current"))),
            ("days", days.map_or(Value::Null, |d| n(d as f64))),
        ]);
        Value::obj(vec![
            ("at", n(p.now)),
            ("scope", scope),
            // The fleet peers whose calls of the every-node lanes were read, and each one that was not, with why.
            ("peers", self.peers.clone()),
            (
                "agents",
                Value::Arr(map(want, |ag| self.agent(ag, any, since))),
            ),
        ])
    }

    /// Whether the verdict `v` of lane `ag` is scored: in the window, and under the current prompt
    /// unless `any`.
    fn in_scope(&self, ag: &str, v: &Value, any: bool, since: Option<f64>) -> bool {
        let (e, jc, sc) = (v.at("e").as_f64(), s(v, "judge_call"), self.src(ag));
        within(since, e)
            && (any
                || self.current(ag, self.call_of(jc).map_or("", |c| s(c, "prompt_sha")))
                || (jc.is_empty() && RUNNERS.contains(&sc) && self.since_sha.get(ag).is_some_and(|x| e.is_some_and(|e| e >= *x)))
                // A reviewer has no prompt of ours to cut at: every finding counts.
                || sc == "review-fixed")
    }

    /// The report of one lane.
    fn agent(&self, ag: &String, any: bool, since: Option<f64>) -> Value {
        let p = self.p;
        let every = self.lane.get(ag).map_or(&[][..], Vec::as_slice);
        let mine = keep(every.iter(), |v| self.in_scope(ag, v, any, since));
        let mine_call = |c: &&Value| {
            c.at("agent").as_str() == Some(ag)
                && within(since, c.at("e").as_f64())
                && (any || self.current(ag, s(c, "prompt_sha")))
        };
        let sc = self.src(ag);
        let lv: Vec<String> = match sc {
            "ask-answers" => p.live.clone(),
            "dispatch-queue" => vec!["*".into()],
            _ => Vec::new(),
        };
        let (lb, truth) = truth(sc, fleet_base::json::num(p.settle / 3600.0));
        let mut total = self.stats(&mine);
        total.put(tern(sc == "review-fixed", "kappa", "recall"), Value::Null);
        // What the human reads rather than a score, so every prompt counts: a policy change must
        // not empty the list or reset the week.
        let week = keep(every.iter(), |v| {
            v.at("e").as_f64().unwrap_or(0.0) >= p.now - 7.0 * 86400.0
        });
        let wk = self.stats(&week);
        let sha = fleet_base::json::texts(self.shas.at(ag)).join(" ");
        let mut o = Value::obj(vec![
            ("agent", st(ag)),
            ("prompt_sha", st(&sha)),
            ("score", st(sc)),
            ("truth", Value::Str(truth)),
            ("live", Value::Arr(lv.iter().map(|x| st(x)).collect())),
            ("calls", calls(&keep(&self.calls, mine_call))),
            ("total", total),
            ("rules", Value::Arr(self.rules(&mine, &lv))),
            ("misses", Value::Arr(self.misses(&mine))),
            ("week", wk.clone()),
            ("score_7d", self.score_7d(&wk, sc, lb)),
        ]);
        if sc == "ask-answers" {
            let e0 = |v: &&Value| v.at("e").as_f64().unwrap_or(0.0);
            let listed = keep(every.iter(), |v| since.is_none_or(|x| e0(v) >= x));
            let listed = sort_by(listed, |v| n(-e0(v)));
            let listed = map(listed.into_iter().take(p.nverdicts), Self::listed);
            o.put("verdicts", Value::Arr(listed));
            o.put("cells", Value::Arr(self.cells(&mine, &lv)));
        }
        o
    }

    /// The stats of each rule, most verdicts first.
    fn rules(&self, mine: &[&Value], lv: &[String]) -> Vec<Value> {
        let rule = |g: Vec<&Value>| {
            let rl = g[0].at("rule").clone();
            // jq's `$rl + "@"`: null + "@" is "@".
            let pre = format!("{}@", tern(rl.is_null(), String::new(), rl.text()));
            let live = Value::Bool(lv.iter().any(|x| x == "*" || x.starts_with(&pre)));
            let mut o = self.stats(&g);
            o.put("rule", rl);
            o.put("live", live);
            o.put("recall", Value::Null);
            o
        };
        let rules = map(group_by(mine.to_vec(), |v| v.at("rule").clone()), rule);
        sort_by(rules, |r| n(-r.at("verdicts").f()))
    }

    /// The newest wrong verdicts, `nmiss` of them.
    fn misses(&self, mine: &[&Value]) -> Vec<Value> {
        let at = |v: &Value| v.at("answered_at").clone();
        let when = |v: &Value| jq_epoch(&tern(at(v).truthy(), at(v), v.at("at").clone()));
        let missed = keep(mine.iter().copied(), |v| s(v, "outcome") == "fp");
        let missed = sort_by(missed, |v| n(-when(v).unwrap_or(0.0)));
        let miss = |v: &Value| {
            let mut o = v.fields(&["id", "project", "question"]);
            copy(&mut o, v, "judge=want reason answer=human rule");
            o.put("answered_at", opt(when(v)));
            o
        };
        map(missed.into_iter().take(self.p.nmiss), miss)
    }

    /// The week as the Workers score cell and the day-log rollup show it, a percent only from
    /// AGENT_ASK_LIVE_BAR rows; `lb` the word after the percent.
    fn score_7d(&self, wk: &Value, sc: &str, lb: Option<&str>) -> Value {
        let [tp, fp, pend] = ["tp", "fp", "pending"].map(|k| wk.at(k).f());
        let (nn, num) = (tp + fp, fleet_base::json::num);
        let (bar, few, prec) = (num(self.p.bar), nn < self.p.bar, wk.at("precision").clone());
        let short = tern(few, format!("; a percent at {bar} rows"), String::new());
        let pc = prec.as_f64().map_or("null".into(), |x| num(x.round()));
        let [tp_, nn_, pend_] = [tp, nn, pend].map(num);
        let title = format!("7d, {tp_} of {nn_} right, {pend_} pending, {sc}{short}");
        let (text, title) = match lb {
            None => ("-".to_string(), format!("{sc}: no counted outcome")),
            Some(l) => (tern(few, format!("n<{bar}"), format!("{pc}% {l}")), title),
        };
        let value = tern(lb.is_some() && !few, prec, Value::Null);
        Value::obj(vec![
            ("window", st("7d")),
            ("right", n(tp)),
            ("n", n(nn)),
            ("pending", n(pend)),
            ("value", value),
            ("text", Value::Str(text)),
            ("title", Value::Str(title)),
        ])
    }

    /// One cell per type and impact level, in scope: what a promotion is weighed on. A live cell
    /// counts only reviewed answers (`audited`), never silence.
    fn cells(&self, mine: &[&Value], lv: &[String]) -> Vec<Value> {
        let rows = keep(mine.iter().copied(), |v| s(v, "kind") != "error");
        let cell = |g: Vec<&Value>| {
            let (t, l) = (g[0].at("type").clone(), g[0].at("level").clone());
            let name = format!("{}@{}", t.text(), l.text());
            let tf = |v: &&&Value| v.at("live").truthy() && matches!(s(v, "outcome"), "tp" | "fp");
            let audited = g.iter().filter(tf).count() as f64;
            let raised = g.iter().filter(|v| v.at("level_raised").truthy()).count() as f64;
            let live = Value::Bool(lv.iter().any(|x| x == "*" || *x == name));
            let mut o = self.stats(&g);
            o.put("type", t);
            o.put("level", l);
            o.put("live", live);
            o.put("audited", n(audited));
            o.put("level_raised_pct", pct(raised, g.len() as f64));
            o
        };
        let tl = |v: &&Value| Value::Arr(vec![v.at("type").clone(), v.at("level").clone()]);
        let rank = |c: &Value| {
            self.p
                .levels
                .iter()
                .position(|x| c.at("level").as_str() == Some(x))
        };
        let key = |c: &Value| {
            Value::Arr(vec![
                c.at("type").clone(),
                n(rank(c).map_or(-1.0, |i| i as f64)),
            ])
        };
        sort_by(map(group_by(rows, tl), cell), key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(json: &str) -> Value {
        fleet_base::json::parse(json).unwrap()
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

    /// ar-12120: a hold or an ask that sent a started item back counted as a wrong start.
    #[test]
    fn a_cancel_for_a_reason_outside_the_row_scores_no_start() {
        let ends = include_str!("../../../../lib/end-reasons.conf");
        let p = Params {
            src: vec![("dispatch-judge".into(), "dispatch-queue".into())],
            settle: 0.0,
            live: vec![],
            now: 0.0,
            wm: 0.0,
            hard: vec![],
            ends: crate::queue::moveverbs::Ends::parse(ends),
            levels: vec![],
            bar: 0.0,
            nmiss: 0,
            nverdicts: 0,
        };
        let verdict = |w: &str, at: &str| {
            ev(&format!(
                r#"{{"verdict":"{w}","project":"p","key":"r","at":"{at}"}}"#
            ))
        };
        let start = verdict("dispatch", "2026-12-29T00:00:00Z");
        let outcome = |item: &str, verdicts: Vec<Value>| {
            let src = Sources {
                verdicts,
                queue: vec![ev(&format!(
                    r#"{{"from":"board:p:r","state":"done",{item}}}"#
                ))],
                ..Sources::default()
            };
            let rows = Build::new(Sources::default(), &p).dispatch_rows(&src);
            rows[0].at("outcome").text()
        };
        let class = |c: &str| {
            format!(r#""status":"cancelled","end_reason":"returned","return_class":"{c}""#)
        };
        let drop = |a: &str| format!(r#""status":"cancelled","cancel_as":"{a}""#);
        for c in ["ask", "wait", "chain", "upstream", "dead"] {
            assert_eq!(outcome(&class(c), vec![start.clone()]), "pending", "{c}");
        }
        for a in ["done", "duplicate"] {
            assert_eq!(outcome(&drop(a), vec![start.clone()]), "pending", "{a}");
        }
        // negative controls: the row was the reason, or none was recorded, or the item failed
        for c in ["shaped", "dropped", "hand"] {
            assert_eq!(outcome(&class(c), vec![start.clone()]), "fp", "{c}");
        }
        for item in [
            drop("moot").as_str(),
            r#""status":"cancelled""#,
            r#""status":"failed","return_class":"wait""#,
        ] {
            assert_eq!(outcome(item, vec![start.clone()]), "fp", "{item}");
        }
        assert_eq!(outcome(r#""status":"ok""#, vec![start.clone()]), "tp");
        // a later failed line stands whatever the item says
        let failed = verdict("failed", "2026-12-29T01:00:00Z");
        assert_eq!(outcome(&class("wait"), vec![start.clone(), failed]), "fp");
    }
}
