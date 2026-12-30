//! The report as a table, one block per lane: what `judge-eval` prints without `--json`.

use crate::json::{head, num, sort_by, Value};

/// `-` for null, else the value as jq's `tostring` writes it.
fn n(v: &Value) -> String {
    if v.is_null() {
        "-".into()
    } else {
        v.text()
    }
}

/// A percent.
fn p(v: &Value) -> String {
    if v.is_null() {
        "-".into()
    } else {
        format!("{}%", v.text())
    }
}

/// Milliseconds as seconds to one decimal.
fn ms(v: &Value) -> String {
    match v.as_f64() {
        None => "-".into(),
        Some(x) => format!("{}s", num((x / 100.0).round() / 10.0)),
    }
}

/// Dollars to `d` decimals.
fn money(v: &Value, d: u32) -> String {
    let Some(x) = v.as_f64() else {
        return "-".into();
    };
    let m = 10f64.powi(d as i32);
    let c = (x * m).round();
    format!(
        "${}.{:0>w$}",
        num((c / m).floor()),
        num(c % m),
        w = d as usize
    )
}

/// Cut or padded on the right to `w` codepoints.
fn pad(s: &str, w: usize) -> String {
    let len = s.chars().count();
    if len >= w {
        head(s, w).to_string()
    } else {
        format!("{s}{}", " ".repeat(w - len))
    }
}

/// Padded on the left to `w` codepoints, never cut.
fn lpad(s: &str, w: usize) -> String {
    let len = s.chars().count();
    if len >= w {
        s.to_string()
    } else {
        format!("{}{s}", " ".repeat(w - len))
    }
}

/// `.[0:w]` of a value: a string's first codepoints, null as `null`.
fn cut(v: &Value, w: usize) -> String {
    match v.as_str() {
        Some(s) => head(s, w).to_string(),
        None => v.text(),
    }
}

/// One row of the rule table.
fn row(name: &str, s: &Value) -> String {
    let prec = s.at("precision");
    let interval = if prec.is_null() {
        String::new()
    } else {
        format!(
            " [{}-{}]",
            s.at("precision_lo").text(),
            s.at("precision_hi").text()
        )
    };
    format!(
        "  {}{}{}{}{}{}{}{}{}{}{}",
        pad(name, 15),
        lpad(&s.at("verdicts").text(), 6),
        lpad(&s.at("errors").text(), 5),
        lpad(&p(s.at("coverage")), 7),
        lpad(&s.at("scored").text(), 7),
        lpad(&format!("{}{interval}", p(prec)), 18),
        lpad(&p(s.at("recall")), 7),
        lpad(&p(s.at("false_defer_pct")), 8),
        lpad(&n(s.at("kappa")), 7),
        lpad(&ms(s.at("p95_ms")), 7),
        lpad(&money(s.at("cost_per_verdict"), 3), 7),
    )
}

/// The table of a whole report.
pub(crate) fn report(r: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    let scope = r.at("scope");
    let days = scope.at("days");
    out.push(format!(
        "scope: {} prompt{}",
        scope.at("prompt").text(),
        if days.truthy() {
            format!(", last {} days", days.text())
        } else {
            String::new()
        }
    ));
    let peers = r.at("peers");
    let (read, unread) = (peers.at("read").items(), peers.at("unread").entries());
    if !read.is_empty() || !unread.is_empty() {
        let read = if read.is_empty() {
            "none".to_string()
        } else {
            read.iter().map(Value::text).collect::<Vec<_>>().join(", ")
        };
        let not = if unread.is_empty() {
            String::new()
        } else {
            let l: Vec<String> = unread
                .iter()
                .map(|(h, w)| format!("{h} ({})", w.text()))
                .collect();
            format!(
                "; not read {}, so verdicts judged there read as under no prompt",
                l.join(", ")
            )
        };
        out.push(format!("peers: read {read}{not}"));
    }
    for a in r.at("agents").items() {
        out.push(String::new());
        // A reviewer runs on no prompt of ours and goes live nowhere: it reports, a human acts.
        let rv = a.str_at("score") == "review-fixed";
        let agent = a.at("agent").text();
        if rv {
            out.push(format!("{agent}  reviewer"));
        } else {
            let sha = a.str_at("prompt_sha");
            let sha = if sha.is_empty() {
                "none".to_string()
            } else {
                sha.split(' ')
                    .map(|x| head(x, 7))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let live: Vec<String> = a.at("live").items().iter().map(Value::text).collect();
            let live = match live.as_slice() {
                [one] if one == "*" => "every rule".to_string(),
                [] => "none".to_string(),
                l => l.join(", "),
            };
            out.push(format!("{agent}  prompt {sha}  live: {live}"));
        }
        out.push(format!("  truth: {}", a.at("truth").text()));
        let c = a.at("calls");
        out.push(format!(
            "  calls {}, {} failed, p50 {}, p95 {}, {}",
            c.at("n").text(),
            c.at("errors").text(),
            ms(c.at("p50_ms")),
            ms(c.at("p95_ms")),
            money(c.at("cost_usd"), 2)
        ));
        let t = a.at("total");
        if t.at("assumed").f() > 0.0 {
            out.push(format!(
                "  assumed {}, {} overridden",
                t.at("assumed").text(),
                t.at("assumed_overridden").text()
            ));
        }
        if t.at("verdicts").f() == 0.0 {
            out.push("  no verdicts in scope".into());
        } else {
            out.push(format!(
                "  {}{}{}{}{}{}{}{}{}{}{}{}",
                pad("rule", 15),
                lpad("verd", 6),
                lpad("err", 5),
                lpad("cover", 7),
                lpad("scored", 7),
                lpad("precision [95%]", 18),
                lpad("recall", 7),
                lpad("f-defer", 8),
                lpad("kappa", 7),
                lpad("p95", 7),
                lpad("$/v", 7),
                if rv { "" } else { "  live" }
            ));
            for x in a.at("rules").items() {
                let rule = x.at("rule");
                let name = if rule.as_str() == Some("") {
                    "(no rule)".to_string()
                } else {
                    rule.text()
                };
                let flag = if rv {
                    ""
                } else if x.at("live").truthy() {
                    "  live"
                } else {
                    "  shadow"
                };
                out.push(format!("{}{flag}", row(&name, x)));
            }
            out.push(row("all", t));
            // The share no human answer can label, and why: a lane mostly unscorable never earns a score.
            if t.at("unscorable").f() > 0.0 {
                let by = sort_by(t.at("unscorable_by").entries().to_vec(), |(k, v)| {
                    Value::Arr(vec![Value::Num(-v.f()), Value::Str(k.clone())])
                });
                let by: Vec<String> = by
                    .iter()
                    .map(|(k, v)| format!("{} {k}", v.text()))
                    .collect();
                out.push(format!(
                    "  unscorable {} of {} ({}%): {}",
                    t.at("unscorable").text(),
                    num(t.at("verdicts").f() - t.at("errors").f() - t.at("missed").f()),
                    t.at("unscorable_pct").text(),
                    by.join(", ")
                ));
            }
        }
        let misses = a.at("misses").items();
        if !misses.is_empty() {
            out.push("  wrong answers, newest first:".into());
            for m in misses {
                out.push(format!(
                    "    {}  {}  judge {}  truth {}  {}",
                    cut(m.at("id"), 24),
                    m.at("project").text(),
                    cut(m.at("judge"), 24),
                    cut(m.at("answer"), 24),
                    cut(m.at("question"), 60)
                ));
            }
        }
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_seconds_read_as_the_table_writes_them() {
        assert_eq!(money(&Value::Num(0.1234), 3), "$0.123");
        assert_eq!(money(&Value::Num(1.5), 2), "$1.50");
        assert_eq!(money(&Value::Num(0.0), 2), "$0.00");
        assert_eq!(money(&Value::Null, 2), "-");
        assert_eq!(ms(&Value::Num(1250.0)), "1.3s");
        assert_eq!(ms(&Value::Num(20000.0)), "20s");
    }

    #[test]
    fn a_name_is_cut_to_its_column_and_a_number_never_is() {
        assert_eq!(pad("abcdefghijklmnopq", 15), "abcdefghijklmno");
        assert_eq!(lpad("1234567", 6), "1234567");
        assert_eq!(lpad("12", 6), "    12");
    }
}
