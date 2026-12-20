//! `fleet-bench pipeline`'s text and three of its `--check` kinds, over the snapshot `json` builds
//! (chain.sh's `cmd_pipeline` and `pipeline_check`). Each keeps the jq it replaced: a field jq
//! interpolates is shown as jq shows it, a padded column never cuts its value.

use crate::json::{cmp, head, join_cell, num, Value};
use std::cmp::Ordering;

/// cmd_pipeline's `m`: minutes as days, hours or minutes, "-" for none.
fn m(v: &Value) -> String {
    match v.as_f64() {
        None if matches!(v, Value::Null) => "-".into(),
        Some(x) if x >= 1440.0 => format!("{}d", num((x / 144.0).round() / 10.0)),
        Some(x) if x >= 60.0 => format!("{}h", num((x / 6.0).round() / 10.0)),
        _ => format!("{}m", v.text()),
    }
}

/// cmd_pipeline's `c`: a count, "-" for none.
fn c(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        v => v.text(),
    }
}

/// `.step // .stage`.
fn id(r: &Value) -> &Value {
    r.or("step", r.at("stage"))
}

fn joined(v: &Value, sep: &str) -> String {
    v.items()
        .iter()
        .map(join_cell)
        .collect::<Vec<_>>()
        .join(sep)
}

/// `to_entries | map("\(.key) \(.value)") | join(", ")`, none for null or `{}`.
fn counts(v: &Value) -> Option<String> {
    match v {
        Value::Obj(kv) if !kv.is_empty() => Some(
            kv.iter()
                .map(|(k, v)| format!("{k} {}", v.text()))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
}

fn gt(a: &Value, b: &Value) -> bool {
    cmp(a, b) == Ordering::Greater
}

/// One step or stage row of the table.
fn row(r: &Value) -> String {
    let name = format!("{}         ", c_raw(id(r)));
    format!(
        "{} {:>5} {:>9} {:>5} {:>7} {:>11} {:>11} {:>10} {:>5} {:>7}",
        head(&name, 8),
        c(r.at("wip")),
        m(r.at("age_p50_min")),
        m(r.at("age_p90_min")),
        m(r.at("oldest_min")),
        format!("{}/{}", c(r.at("in_1h")), c(r.at("out_1h"))),
        format!("{}/{}", c(r.at("in_24h")), c(r.at("out_24h"))),
        m(r.at("dwell_p50_min")),
        m(r.at("dwell_p90_min")),
        m(r.at("bound")),
    )
}

/// `null + "   "` is the spaces alone.
fn c_raw(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        v => v.text(),
    }
}

fn gates(g: &Value) -> Option<String> {
    if matches!(g, Value::Null) {
        return Some("dispatch gates: the chain event log is unreadable".into());
    }
    if g.len() == 0.0 {
        return None;
    }
    let zero = Value::Num(0.0);
    let each = g.items().iter().map(|x| {
        let mut s = format!("{} {} held", x.at("gate").text(), x.at("held").text());
        if gt(x.at("held"), &zero) {
            s += &format!(" oldest {}", m(x.at("oldest_min")));
        }
        if gt(x.at("ended_24h"), &zero) {
            s += &format!(
                ", {} waits ended 24h p50 {} p90 {}",
                x.at("ended_24h").text(),
                m(x.at("wait_p50_min")),
                m(x.at("wait_p90_min"))
            );
        }
        s
    });
    Some(format!(
        "dispatch gates: {}",
        each.collect::<Vec<_>>().join("; ")
    ))
}

fn promote(p: &Value) -> String {
    if matches!(p, Value::Null) {
        return "promote 24h: the chain event log is unreadable".into();
    }
    let mut s = format!(
        "promote 24h: {} promoted, {} held, {} refused",
        p.at("promoted").text(),
        p.at("held").text(),
        p.at("refused").text()
    );
    if !matches!(p.at("last_min"), Value::Null) {
        s += &format!(", last {} ago", m(p.at("last_min")));
    }
    if p.at("holder").truthy() {
        s += &format!(", lease holder {}", p.at("holder").text());
    }
    s += &format!(
        "; queued {} against a low water of {}",
        c(p.at("queued")),
        c(p.at("low_water"))
    );
    if p.at("why_top").len() > 0.0 {
        let most = p.at("why_top").items().iter().map(|w| {
            let t = |k| w.at(k).text();
            format!("{} {}: {}", t("action"), t("n"), t("why"))
        });
        s += &format!("; most: {}", most.collect::<Vec<_>>().join("; "));
    }
    s
}

fn mix(x: &Value, out: &mut Vec<String>) {
    if matches!(x, Value::Null) {
        out.push("mix: unreadable".into());
        return;
    }
    let zero = Value::Num(0.0);
    let classes = x.at("classes").items().iter().map(|k| {
        let t = |f| k.at(f).text();
        format!(
            "{} {} ({}% of {}%)",
            t("name"),
            t("started"),
            k.or("pct", &zero).text(),
            t("share")
        )
    });
    out.push(format!(
        "mix ({}), started in {}d against share: {}",
        if x.at("on").truthy() { "on" } else { "off" },
        x.at("window_days").text(),
        classes.collect::<Vec<_>>().join(", ")
    ));
    let starved = x.at("starved");
    out.push(if starved.len() > 0.0 {
        format!(
            "starved: {}, runnable and none started in {}d",
            joined(starved, ", "),
            x.at("starve_days").text()
        )
    } else {
        "starved: none".into()
    });
}

/// cmd_pipeline's table and lines over one snapshot with its `mix`, newline-ended.
pub fn text(pl: &Value) -> String {
    let steps = pl.at("steps").items();
    let all: Vec<&Value> = steps.iter().chain(pl.at("stages").items()).collect();
    let mut out = vec![
        "step       wip   age p50   p90  oldest   in/out 1h  in/out 24h  dwell p50   p90   bound"
            .to_string(),
    ];
    out.extend(all.iter().map(|r| row(r)));
    out.push(String::new());
    verdicts(pl, steps, &all, &mut out);
    growth(&all, &mut out);
    counts_24h(pl, &mut out);
    mix(pl.at("mix"), &mut out);
    out.join("\n") + "\n"
}

/// The bottleneck, headline, score and blocked lines.
fn verdicts(pl: &Value, steps: &[Value], all: &[&Value], out: &mut Vec<String>) {
    let b = pl.at("bottleneck");
    out.push(if b.truthy() {
        format!(
            "bottleneck: {}, age p90 {} against a bound of {} ({}x)",
            b.at("step").text(),
            m(b.at("age_p90_min")),
            m(b.at("bound")),
            b.at("ratio").text()
        )
    } else {
        "bottleneck: none, every step with a bound is inside it".into()
    });
    let h = pl.at("headline");
    out.push(if h.truthy() {
        format!("headline: {}", h.at("text").text())
    } else {
        "headline: none, no step is stopped or past its bound".into()
    });
    let score = all.iter().map(|r| {
        let i = id(r).text();
        if r.at("verdict") == &Value::Str("-".into()) {
            return format!("{i} -");
        }
        let pct = match r.at("score").as_f64() {
            Some(s) => format!("{}% ", num((s * 100.0).round())),
            None => String::new(),
        };
        format!("{i} {pct}{}", r.at("verdict").text())
    });
    out.push(format!("score: {}", score.collect::<Vec<_>>().join(", ")));
    for s in steps.iter().filter(|s| s.at("blocked").truthy()) {
        out.push(format!(
            "blocked at {}: {}",
            s.at("step").text(),
            s.at("blocked").text()
        ));
    }
}

/// The steps whose input outran their output over 24h, and those with problems.
fn growth(all: &[&Value], out: &mut Vec<String>) {
    let done = Value::Str("done".into());
    let growing: Vec<String> = all
        .iter()
        .filter(|r| {
            !matches!(r.at("in_24h"), Value::Null)
                && r.at("step") != &done
                && gt(r.at("in_24h"), r.at("out_24h"))
        })
        .map(|r| {
            format!(
                "{} +{}",
                id(r).text(),
                num(r.at("in_24h").f() - r.at("out_24h").f())
            )
        })
        .collect();
    if !growing.is_empty() {
        out.push(format!("growing over 24h: {}", growing.join(", ")));
    }
    let zero = Value::Num(0.0);
    let problems: Vec<String> = all
        .iter()
        .filter(|r| gt(r.or("problems_n", &zero), &zero))
        .map(|r| format!("{} {}", id(r).text(), r.at("problems_n").text()))
        .collect();
    if !problems.is_empty() {
        out.push(format!("problems over 24h: {}", problems.join(", ")));
    }
}

/// Drift, doors, the day's outcomes, loops, exits, the dispatch gates and promotions.
fn counts_24h(pl: &Value, out: &mut Vec<String>) {
    let zero = Value::Num(0.0);
    let dash = Value::Str("-".into());
    out.push(format!(
        "drift: {} queue items the record and the queue folders place apart (it sees queue items from {})",
        c(pl.at("drift")),
        pl.or("items_since", &dash).text()
    ));
    let doors = pl.at("doors_24h");
    out.push(if matches!(doors, Value::Null) {
        "doors 24h: the chain event log is unreadable".into()
    } else if doors.len() == 0.0 {
        "doors 24h: nothing filed".into()
    } else {
        let each = doors.items().iter().map(|d| {
            let plus = if gt(d.at("lines"), &zero) {
                format!(" +{}", d.at("lines").text())
            } else {
                String::new()
            };
            format!("{} {}{plus}", d.at("door").text(), d.at("rows").text())
        });
        format!(
            "doors 24h (rows filed, + inbox lines): {}",
            each.collect::<Vec<_>>().join(", ")
        )
    });
    let o = pl.at("out_24h");
    if !matches!(o, Value::Null) {
        let t = |k| o.at(k).text();
        out.push(format!(
            "out 24h: merged {}, done {}, dup {}, moved {}, dropped {}",
            t("merged"),
            t("done"),
            t("dup"),
            t("moved"),
            t("dropped")
        ));
    }
    if let Some(l) = counts(pl.at("loops")) {
        out.push(format!("loops 24h: {l}"));
    }
    if let Some(l) = counts(pl.at("exits")) {
        out.push(format!("exits 24h: {l}"));
    }
    let stages = pl.at("stages").items();
    let named = |n: &str| {
        let n = Value::Str(n.into());
        stages.iter().filter(move |s| s.at("stage") == &n)
    };
    out.extend(named("dispatch").filter_map(|s| gates(s.at("gates"))));
    out.extend(named("promote").map(|s| promote(s.at("promote_24h"))));
}

/// `--check age`: the queued step's line, "" when inside its bound; none without a queued step.
pub fn check_age(pl: &Value) -> Vec<String> {
    let q = Value::Str("queued".into());
    pl.at("steps")
        .items()
        .iter()
        .filter(|s| s.at("step") == &q)
        .map(|s| {
            let (a, b) = (s.at("age_p90_min"), s.at("bound"));
            match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) if x > y => format!(
                    "queued age p90 {}m is past its bound of {}m",
                    a.text(),
                    b.text()
                ),
                _ => String::new(),
            }
        })
        .collect()
}

/// `--check mix`: the starved classes while the mix is on, "" otherwise; none when `starved` is
/// not an array.
pub fn check_mix(x: &Value) -> Option<String> {
    let starved = x.at("starved");
    if !matches!(starved, Value::Arr(_)) {
        return None;
    }
    Some(if starved.len() > 0.0 && x.at("on").truthy() {
        format!(
            "starved: {} (runnable, none started in {}d)",
            joined(starved, ", "),
            x.at("starve_days").text()
        )
    } else {
        String::new()
    })
}

/// `--check chain-lag`: the urgent and high classes whose handoff p90 over 24h is past
/// `chain_handoff_p90_max` (60 unset), "" when none is; none without `chain.h24`.
pub fn check_lag(stats: &Value, lim: &Value) -> Option<String> {
    let Value::Obj(h24) = stats.at("chain").at("h24") else {
        return None;
    };
    let bound = match lim.at("chain_handoff_p90_max") {
        b @ (Value::Num(_) | Value::Lit(..)) => b.clone(),
        _ => Value::Num(60.0),
    };
    let late: Vec<String> = h24
        .iter()
        .filter(|(k, v)| (k == "urgent" || k == "high") && gt(v.at("p90"), &bound))
        .map(|(k, v)| {
            format!(
                "{k} p90 {}m over {} handoffs",
                v.at("p90").text(),
                v.at("n").text()
            )
        })
        .collect();
    Some(if late.is_empty() {
        String::new()
    } else {
        format!(
            "chain handoff over 24h is past its bound of {}m: {}",
            bound.text(),
            late.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn minutes_read_as_jq_wrote_them() {
        assert_eq!(m(&Value::Null), "-");
        assert_eq!(m(&v("5")), "5m");
        assert_eq!(m(&v("90")), "1.5h");
        assert_eq!(m(&v("2880")), "2d");
        assert_eq!(m(&v("1500")), "1d");
    }

    #[test]
    fn table_pads_without_cutting() {
        let pl = v(
            r#"{"steps":[{"step":"queued","wip":3,"age_p90_min":90,"bound":60,"in_24h":5,"out_24h":2,"verdict":"slow","score":0.456,"problems_n":2,"blocked":"held"}],
            "stages":[{"stage":"promote","in_24h":1,"out_24h":1,"verdict":"-","promote_24h":{"promoted":1,"held":0,"refused":0,"last_min":null,"holder":null,"queued":4,"low_water":2,"why_top":[{"action":"hold","n":2,"why":"gate"}]}},
              {"stage":"dispatch","gates":[{"gate":"load","held":2,"oldest_min":30,"ended_24h":0}]}],
            "bottleneck":null,"headline":{"text":"queued stopped"},"drift":0,"doors_24h":[],"out_24h":null,"loops":{},"exits":{"done":2},"mix":null}"#,
        );
        let want = "step       wip   age p50   p90  oldest   in/out 1h  in/out 24h  dwell p50   p90   bound
queued       3         -  1.5h       -         -/-         5/2          -     -      1h
promote      -         -     -       -         -/-         1/1          -     -       -
dispatch     -         -     -       -         -/-         -/-          -     -       -

bottleneck: none, every step with a bound is inside it
headline: queued stopped
score: queued 46% slow, promote -, dispatch null
blocked at queued: held
growing over 24h: queued +3
problems over 24h: queued 2
drift: 0 queue items the record and the queue folders place apart (it sees queue items from -)
doors 24h: nothing filed
exits 24h: done 2
dispatch gates: load 2 held oldest 30m
promote 24h: 1 promoted, 0 held, 0 refused; queued 4 against a low water of 2; most: hold 2: gate
mix: unreadable
";
        assert_eq!(text(&pl), want);
    }

    #[test]
    fn checks_keep_their_empty_and_none() {
        assert_eq!(check_age(&v(r#"{"steps":[]}"#)), Vec::<String>::new());
        assert_eq!(
            check_age(&v(
                r#"{"steps":[{"step":"queued","age_p90_min":30,"bound":60}]}"#
            )),
            vec![""]
        );
        assert_eq!(
            check_age(&v(
                r#"{"steps":[{"step":"queued","age_p90_min":90,"bound":60}]}"#
            )),
            vec!["queued age p90 90m is past its bound of 60m"]
        );
        assert_eq!(check_mix(&v(r#"{"starved":null}"#)), None);
        assert_eq!(
            check_mix(&v(r#"{"starved":["low"],"on":false}"#)).unwrap(),
            ""
        );
        assert_eq!(
            check_mix(&v(
                r#"{"starved":["low","normal"],"on":true,"starve_days":3}"#
            ))
            .unwrap(),
            "starved: low, normal (runnable, none started in 3d)"
        );
        let stats = v(
            r#"{"chain":{"h24":{"urgent":{"p90":90,"n":3},"low":{"p90":900,"n":1},"high":{"p90":20,"n":2}}}}"#,
        );
        assert_eq!(
            check_lag(&stats, &v("{}")).unwrap(),
            "chain handoff over 24h is past its bound of 60m: urgent p90 90m over 3 handoffs"
        );
        assert_eq!(
            check_lag(&stats, &v(r#"{"chain_handoff_p90_max":120}"#)).unwrap(),
            ""
        );
        assert_eq!(check_lag(&v("{}"), &v("{}")), None);
    }
}
