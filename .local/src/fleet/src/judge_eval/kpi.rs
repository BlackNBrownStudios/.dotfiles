//! `judge-eval kpi`: the judge KPIs over 7 and 28 days for fleet-bench, as comms-lint kpi gives its
//! own: `{kpi: {"7d": v, "28d": v, why: {window: reason}}}`. Both windows are scored from one read of
//! the sources and one build of the verdicts; a null window's reason is in the KPI's `why`.

use super::score::{pct, Build};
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
    let mut out: Vec<(String, K)> = Vec::new();
    let agents = r.at("agents").items();
    out.push((
        "judge_errors".into(),
        if agents.is_empty() {
            K::Why("no judge ran".into())
        } else {
            K::N(
                agents
                    .iter()
                    .map(|a| {
                        if a.str_at("score") == "unrecorded" {
                            a.at("calls").at("errors").f()
                        } else {
                            t(a, "errors")
                        }
                    })
                    .sum(),
            )
        },
    ));
    let precision = lanes(r, &["ask-answers", "dispatch-queue"])
        .flat_map(|a| a.at("rules").items())
        .filter(|x| x.at("tp").f() + x.at("fp").f() >= KPI_LABELS)
        .filter_map(|x| x.at("precision").as_f64())
        .fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.min(p))));
    out.push((
        "judge_precision".into(),
        precision.map_or_else(
            || K::Why(format!("no rule has {} scored verdicts", num(KPI_LABELS))),
            K::N,
        ),
    ));
    let ask = lanes(r, &["ask-answers"]).next();
    let judged = |a: &Value| t(a, "verdicts") - t(a, "errors");
    let share = |x: f64, of: f64| (x * 1000.0 / of).round() / 10.0;
    out.push((
        "ask_answered_pct".into(),
        match ask {
            Some(a) => pct_k(a.at("total").at("live_pct").clone(), || {
                "no judged ask".into()
            }),
            None => K::Why("no judged ask".into()),
        },
    ));
    // The share of human-only verdicts the judge answered itself: never, by the rule and the flag
    // check in live_answer, so any one is a trip.
    out.push((
        "judge_human_only_live_pct".into(),
        match ask {
            Some(a) if t(a, "human_only") > 0.0 => {
                K::N(share(t(a, "human_only_live"), t(a, "human_only")))
            }
            _ => K::Why("no human-only verdict".into()),
        },
    ));
    // The share of judged asks a human-stop rule sent to the human; read, no bar of its own.
    out.push((
        "ask_human_only_pct".into(),
        match ask {
            Some(a) if judged(a) > 0.0 => K::N(share(t(a, "human_only"), judged(a))),
            _ => K::Why("no judged ask".into()),
        },
    ));
    out.push((
        "ask_unclear_pct".into(),
        match ask {
            Some(a) if judged(a) > 0.0 => {
                let u: f64 = a
                    .at("rules")
                    .items()
                    .iter()
                    .filter(|x| x.at("rule").as_str() == Some("unclear-ask"))
                    .map(|x| x.at("verdicts").f())
                    .sum();
                K::N(share(u, judged(a)))
            }
            _ => K::Why("no judged ask".into()),
        },
    ));
    out.push((
        "dispatch_false_defer_pct".into(),
        match lanes(r, &["dispatch-queue"]).next() {
            None => K::Why("no dispatch judge".into()),
            Some(a) => {
                let d = t(a, "fn") + t(a, "tn");
                if d >= KPI_LABELS {
                    pct_k(a.at("total").at("false_defer_pct").clone(), || {
                        "no dispatch judge".into()
                    })
                } else {
                    K::Why(few(d, "scored defers", KPI_LABELS))
                }
            }
        },
    ));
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
    let cut = if ur > 0.0 {
        format!(
            "unread: {} findings or clean reviews in git or the PR store; ",
            num(ur)
        )
    } else {
        String::new()
    };
    let sum = |k: &str| rv.iter().map(|a| t(a, k)).sum::<f64>();
    let (tp, fp, fn_) = (sum("tp"), sum("fp"), sum("fn"));
    let pooled = |of: f64, what: &str| {
        if of >= KPI_LABELS {
            pct_k(pct(tp, of), String::new)
        } else {
            K::Why(format!("{cut}{}", few(of, what, KPI_LABELS)))
        }
    };
    out.push((
        "review_precision".into(),
        pooled(tp + fp, "scored findings"),
    ));
    out.push(("review_recall".into(), pooled(tp + fn_, "scored fixes")));
    // A runner lane scores from AGENT_ASK_LIVE_BAR rows: below it a single miss swings the number.
    for a in lanes(
        r,
        &["triage-untouched", "plan-dispatched", "sweep-untouched"],
    ) {
        let n = t(a, "tp") + t(a, "fp");
        let pending = t(a, "pending");
        let v = if n >= need {
            pct_k(a.at("total").at("precision").clone(), String::new)
        } else {
            K::Why(format!(
                "{}{}",
                few(n, "scored runs", need),
                if pending > 0.0 {
                    format!(", {} pending", num(pending))
                } else {
                    String::new()
                }
            ))
        };
        crate::json::put_key(
            &mut out,
            &format!("runner_score_{}", a.str_at("agent").replace('-', "_")),
            v,
        );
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
        .filter(|u| (u.as_str() == "review labels") == review)
        .cloned()
        .collect();
    if key.starts_with("ask_") || key.starts_with("judge_") {
        let mut hosts: Vec<&str> = peers
            .at("unread")
            .entries()
            .iter()
            .map(|(h, _)| h.as_str())
            .collect();
        hosts.sort();
        l.extend(hosts.into_iter().map(|h| format!("peer calls ({h})")));
    }
    if l.is_empty() {
        return String::new();
    }
    l.sort();
    format!("unread: {}; ", l.join(", "))
}

/// The KPIs of both windows, every scored lane under any prompt.
pub(crate) fn kpis(
    b: &Build,
    lanes: &[String],
    unread: &[String],
    peers: &Value,
    need: f64,
) -> Value {
    let x = k(&b.report(lanes, true, Some(7)), need);
    let mut y = k(&b.report(lanes, true, Some(28)), need);
    let mut out = Vec::new();
    for (key, v7) in x {
        let v28 = y
            .iter()
            .position(|(k, _)| *k == key)
            .map(|i| y.remove(i).1)
            .unwrap_or(K::Why(String::new()));
        let un = unread_of(&key, unread, peers);
        let mut o = Vec::new();
        let mut why = Vec::new();
        for (w, v) in [("7d", v7), ("28d", v28)] {
            match v {
                K::N(n) => o.push((w.to_string(), Value::Num(n))),
                K::Why(s) => {
                    o.push((w.to_string(), Value::Null));
                    why.push((w.to_string(), Value::Str(format!("{un}{s}"))));
                }
            }
        }
        if !why.is_empty() {
            o.push(("why".into(), Value::Obj(why)));
        }
        out.push((key, Value::Obj(o)));
    }
    Value::Obj(out)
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
