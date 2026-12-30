//! `judge-eval kpi`: the judge KPIs over 7 and 28 days for fleet-bench, as comms-lint kpi gives its
//! own: `{kpi: {"7d": v, "28d": v, why: {window: reason}}}`. Both windows are scored from one read of
//! the sources and one build of the verdicts; a null window's reason is in the KPI's `why`.

use super::score::{least, pct, tern, Build};
use crate::json::{num, Value};

/// judge_precision counts only rules with this many scored answers, and a false-defer percent only
/// lanes with this many scored defers: below it one miss swings 10+ points.
const KPI_LABELS: f64 = 10.0; // mechanism: judges.md's floor, null under 10 scored

/// A KPI value: a number, or the reason there is none.
enum K {
    N(f64),
    Why(String),
}

/// "no <of>", or how many there are under the bar a score needs.
fn few(n: f64, of: &str, bar: f64) -> String {
    if n == 0.0 {
        format!("no {of}")
    } else {
        format!("{} {of}, under the {} a score needs", num(n), num(bar))
    }
}

fn pct_k(v: Value, why: impl FnOnce() -> String) -> K {
    v.as_f64().map_or_else(|| K::Why(why()), K::N)
}

/// The lanes of a report scored by one of `scores`.
fn lanes<'a>(r: &'a Value, scores: &'a [&str]) -> impl Iterator<Item = &'a Value> {
    r.at("agents")
        .items()
        .iter()
        .filter(move |a| scores.contains(&a.str_at("score")))
}

/// The KPIs of one window's report, in their order.
fn k(r: &Value, need: f64) -> Vec<(String, K)> {
    let t = |a: &Value, k: &str| a.at("total").at(k).f();
    let why = |s: &str| K::Why(s.into());
    let mut out: Vec<(String, K)> = Vec::new();
    let mut put = |k: &str, v: K| out.push((k.into(), v));
    let agents = r.at("agents").items();
    let unrec = |a: &Value| a.str_at("score") == "unrecorded";
    let err = |a: &Value| tern(unrec(a), a.at("calls").at("errors").f(), t(a, "errors"));
    let errs = K::N(agents.iter().map(err).sum());
    put(
        "judge_errors",
        tern(agents.is_empty(), why("no judge ran"), errs),
    );
    let precision = least(
        lanes(r, &["ask-answers", "dispatch-queue"])
            .flat_map(|a| a.at("rules").items())
            .filter(|x| x.at("tp").f() + x.at("fp").f() >= KPI_LABELS)
            .filter_map(|x| x.at("precision").as_f64()),
    );
    let few_rules = || K::Why(format!("no rule has {} scored verdicts", num(KPI_LABELS)));
    put("judge_precision", precision.map_or_else(few_rules, K::N));
    let ask = lanes(r, &["ask-answers"]).next();
    let judged = |a: &Value| t(a, "verdicts") - t(a, "errors");
    let share = |x: f64, of: f64| K::N((x * 1000.0 / of).round() / 10.0);
    let no_ask = || why("no judged ask");
    let live = |a: &Value| {
        pct_k(a.at("total").at("live_pct").clone(), || {
            "no judged ask".into()
        })
    };
    put("ask_answered_pct", ask.map_or_else(no_ask, live));
    // The share of human-only verdicts the judge answered itself: never, by the rule and the flag
    // check in live_answer, so any one is a trip.
    let human = ask.filter(|a| t(a, "human_only") > 0.0);
    let human_live = |a: &Value| share(t(a, "human_only_live"), t(a, "human_only"));
    put(
        "judge_human_only_live_pct",
        human.map_or_else(|| why("no human-only verdict"), human_live),
    );
    // The share of judged asks a human-stop rule sent to the human; read, no bar of its own.
    let asked = ask.filter(|a| judged(a) > 0.0);
    put(
        "ask_human_only_pct",
        asked.map_or_else(no_ask, |a| share(t(a, "human_only"), judged(a))),
    );
    let rules = |a: &Value, rule: &str| {
        let it = a.at("rules").items().iter();
        it.filter(|x| x.str_at("rule") == rule)
            .map(|x| x.at("verdicts").f())
            .sum::<f64>()
    };
    let unclear = |a: &Value| share(rules(a, "unclear-ask"), judged(a));
    put("ask_unclear_pct", asked.map_or_else(no_ask, unclear));
    let d = |a: &Value| t(a, "fn") + t(a, "tn");
    let defer = |a: &Value| a.at("total").at("false_defer_pct").clone();
    let no_dispatch = || "no dispatch judge".to_string();
    let false_defer = match lanes(r, &["dispatch-queue"]).next() {
        None => K::Why(no_dispatch()),
        Some(a) if d(a) >= KPI_LABELS => pct_k(defer(a), no_dispatch),
        Some(a) => K::Why(few(d(a), "scored defers", KPI_LABELS)),
    };
    put("dispatch_false_defer_pct", false_defer);
    // Every reviewer pooled: of their scored findings how many were fixed, and of the fixes how many
    // they flagged. A finding, or a review with none, whose git or PR store read failed is not
    // scored, so a slow run can look like a short record.
    let rv: Vec<&Value> = lanes(r, &["review-fixed"]).collect();
    let ur: f64 = rv
        .iter()
        .flat_map(|a| a.at("total").at("unscorable_by").entries())
        .filter(|(k, _)| k.starts_with("unread: "))
        .map(|(_, v)| v.f())
        .sum();
    let cut = format!(
        "unread: {} findings or clean reviews in git or the PR store; ",
        num(ur)
    );
    let cut = tern(ur > 0.0, cut, String::new());
    let sum = |k: &str| rv.iter().map(|a| t(a, k)).sum::<f64>();
    let (tp, fp, fn_) = (sum("tp"), sum("fp"), sum("fn"));
    let pooled = |of: f64, what: &str| {
        let few = K::Why(format!("{cut}{}", few(of, what, KPI_LABELS)));
        tern(of >= KPI_LABELS, pct_k(pct(tp, of), String::new), few)
    };
    put("review_precision", pooled(tp + fp, "scored findings"));
    put("review_recall", pooled(tp + fn_, "scored fixes"));
    // A runner lane scores from AGENT_ASK_LIVE_BAR rows: below it a single miss swings the number.
    for a in lanes(
        r,
        &["triage-untouched", "plan-dispatched", "sweep-untouched"],
    ) {
        let (n, pending) = (t(a, "tp") + t(a, "fp"), t(a, "pending"));
        let more = tern(
            pending > 0.0,
            format!(", {} pending", num(pending)),
            String::new(),
        );
        let few = K::Why(format!("{}{more}", few(n, "scored runs", need)));
        let v = tern(
            n >= need,
            pct_k(a.at("total").at("precision").clone(), String::new),
            few,
        );
        let key = format!("runner_score_{}", a.str_at("agent").replace('-', "_"));
        crate::json::put_key(&mut out, &key, v);
    }
    out
}

/// What a KPI reads that did not read, leading its reason: the review labels are the review KPIs'
/// alone, the fleet peers have calls of the ask judge alone, and every other source may be behind
/// any other judge.
fn unread_of(key: &str, unread: &[String], peers: &Value) -> String {
    let review = key.starts_with("review_");
    let mut l: Vec<String> = unread
        .iter()
        .filter(|u| (*u == "review labels") == review)
        .cloned()
        .collect();
    if key.starts_with("ask_") || key.starts_with("judge_") {
        l.extend(
            peers
                .at("unread")
                .entries()
                .iter()
                .map(|(h, _)| format!("peer calls ({h})")),
        );
    }
    l.sort();
    tern(
        l.is_empty(),
        String::new(),
        format!("unread: {}; ", l.join(", ")),
    )
}

/// The KPIs of both windows, every scored lane under any prompt.
pub(crate) fn kpis(b: &Build, ls: &[String], unread: &[String], peers: &Value, need: f64) -> Value {
    let mut y = k(&b.report(ls, true, Some(28)), need);
    let one = |(key, v7): (String, K)| {
        let i = y.iter().position(|(k, _)| *k == key);
        let v28 = i.map_or(K::Why(String::new()), |i| y.remove(i).1);
        let un = unread_of(&key, unread, peers);
        let (mut o, mut why) = (Vec::new(), Vec::new());
        for (w, v) in [("7d", v7), ("28d", v28)] {
            let mut null = |s| {
                why.push((w.to_string(), Value::Str(format!("{un}{s}"))));
                Value::Null
            };
            o.push((
                w.to_string(),
                match v {
                    K::N(n) => Value::Num(n),
                    K::Why(s) => null(s),
                },
            ));
        }
        if !why.is_empty() {
            o.push(("why".into(), Value::Obj(why)));
        }
        (key, Value::Obj(o))
    };
    Value::Obj(
        k(&b.report(ls, true, Some(7)), need)
            .into_iter()
            .map(one)
            .collect(),
    )
}

/// `kpi` without `--json`: `<kpi>\t7d <v>\t28d <v>`, `-` for none.
pub(crate) fn text(kpis: &Value) -> String {
    let v = |x: &Value| if x.truthy() { x.text() } else { "-".into() };
    kpis.entries()
        .iter()
        .map(|(k, o)| format!("{k}\t7d {}\t28d {}\n", v(o.at("7d")), v(o.at("28d"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_is_none_or_a_count_under_the_bar() {
        assert_eq!(few(0.0, "scored runs", 5.0), "no scored runs");
        assert_eq!(
            few(3.0, "scored runs", 5.0),
            "3 scored runs, under the 5 a score needs"
        );
    }

    #[test]
    fn an_unread_source_leads_only_the_reasons_it_can_be_behind() {
        let peers = crate::json::parse(r#"{"read":[],"unread":{"box-b":"x"}}"#).unwrap();
        let un = ["queue".to_string(), "review labels".to_string()];
        assert_eq!(
            unread_of("review_recall", &un, &peers),
            "unread: review labels; "
        );
        assert_eq!(
            unread_of("ask_answered_pct", &un, &peers),
            "unread: peer calls (box-b), queue; "
        );
        assert_eq!(unread_of("runner_score_x", &un, &peers), "unread: queue; ");
        assert_eq!(
            unread_of("runner_score_x", &[], &peers),
            "",
            "nothing unread leads nothing"
        );
    }
}
