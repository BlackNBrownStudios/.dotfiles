//! The report as a table, one block per lane: what `judge-eval` prints without `--json`.

use super::score::tern;
use crate::json::{head, num, sort_by, Value};

/// `-` for null, else the value as jq's `tostring` writes it.
fn n(v: &Value) -> String {
    tern(v.is_null(), "-".into(), v.text())
}

/// A percent.
fn p(v: &Value) -> String {
    tern(v.is_null(), "-".into(), format!("{}%", v.text()))
}

/// Milliseconds as seconds to one decimal.
fn ms(v: &Value) -> String {
    v.as_f64().map_or("-".into(), |x| {
        format!("{}s", num((x / 100.0).round() / 10.0))
    })
}

/// Dollars to `d` decimals.
fn money(v: &Value, d: u32) -> String {
    let Some(x) = v.as_f64() else {
        return "-".into();
    };
    let (m, w) = (10f64.powi(d as i32), d as usize);
    let c = (x * m).round();
    format!("${}.{:0>w$}", num((c / m).floor()), num(c % m))
}

/// Cut or padded on the right to `w` codepoints.
fn pad(s: &str, w: usize) -> String {
    format!("{:<w$}", head(s, w))
}

/// Padded on the left to `w` codepoints, never cut.
fn lpad(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}

/// `.[0:w]` of a value: a string's first codepoints, null as `null`.
fn cut(v: &Value, w: usize) -> String {
    v.as_str()
        .map_or_else(|| v.text(), |s| head(s, w).to_string())
}

/// The rule table's widths, by column.
const WIDTHS: [usize; 10] = [6, 5, 7, 7, 18, 7, 8, 7, 7, 7]; // mechanism: the bash table's columns

/// A row of the rule table: the name, then each cell padded to its column.
fn cells(name: &str, cells: [String; 10]) -> String {
    let row: String = cells.iter().zip(WIDTHS).map(|(c, w)| lpad(c, w)).collect();
    format!("  {}{row}", pad(name, 15))
}

/// One row of the rule table.
fn row(name: &str, s: &Value) -> String {
    let (prec, t) = (s.at("precision"), |k| s.at(k).text());
    let lo_hi = format!(" [{}-{}]", t("precision_lo"), t("precision_hi"));
    let interval = format!("{}{}", p(prec), tern(prec.is_null(), String::new(), lo_hi));
    let pc = |k| p(s.at(k));
    let (cover, recall, defer) = (pc("coverage"), pc("recall"), pc("false_defer_pct"));
    let (kappa, p95, cost) = (
        n(s.at("kappa")),
        ms(s.at("p95_ms")),
        money(s.at("cost_per_verdict"), 3),
    );
    cells(
        name,
        [
            t("verdicts"),
            t("errors"),
            cover,
            t("scored"),
            interval,
            recall,
            defer,
            kappa,
            p95,
            cost,
        ],
    )
}

/// The scope and peers lines that head a report.
fn header(r: &Value, out: &mut Vec<String>) {
    let (scope, peers) = (r.at("scope"), r.at("peers"));
    let days = scope.at("days");
    let last = tern(
        days.truthy(),
        format!(", last {} days", days.text()),
        String::new(),
    );
    out.push(format!("scope: {} prompt{last}", scope.at("prompt").text()));
    let (read, unread) = (peers.at("read").items(), peers.at("unread").entries());
    if read.is_empty() && unread.is_empty() {
        return;
    }
    let read = tern(
        read.is_empty(),
        "none".into(),
        read.iter().map(Value::text).collect::<Vec<_>>().join(", "),
    );
    let l: Vec<String> = unread
        .iter()
        .map(|(h, w)| format!("{h} ({})", w.text()))
        .collect();
    let why = ", so verdicts judged there read as under no prompt";
    let not = tern(
        unread.is_empty(),
        String::new(),
        format!("; not read {}{why}", l.join(", ")),
    );
    out.push(format!("peers: read {read}{not}"));
}

/// A lane's rule table with its total and why the unscorable are.
fn rules(a: &Value, rv: bool, out: &mut Vec<String>) {
    let t = a.at("total");
    let heads = [
        "verd",
        "err",
        "cover",
        "scored",
        "precision [95%]",
        "recall",
        "f-defer",
        "kappa",
        "p95",
        "$/v",
    ];
    out.push(cells("rule", heads.map(String::from)) + tern(rv, "", "  live"));
    for x in a.at("rules").items() {
        let rule = x.at("rule");
        let name = tern(rule.as_str() == Some(""), "(no rule)".into(), rule.text());
        let flag = tern(rv, "", tern(x.at("live").truthy(), "  live", "  shadow"));
        out.push(format!("{}{flag}", row(&name, x)));
    }
    out.push(row("all", t));
    // The share no human answer can label, and why: a lane mostly unscorable never earns a score.
    if t.at("unscorable").f() > 0.0 {
        let key =
            |(k, v): &(String, Value)| Value::Arr(vec![Value::Num(-v.f()), Value::Str(k.clone())]);
        let by = sort_by(t.at("unscorable_by").entries().to_vec(), key);
        let by: Vec<String> = by
            .iter()
            .map(|(k, v)| format!("{} {k}", v.text()))
            .collect();
        let of = num(t.at("verdicts").f() - t.at("errors").f() - t.at("missed").f());
        let (u, pct) = (t.at("unscorable").text(), t.at("unscorable_pct").text());
        out.push(format!(
            "  unscorable {u} of {of} ({pct}%): {}",
            by.join(", ")
        ));
    }
}

/// One lane's block: its prompt, truth, calls, rules and wrong answers.
fn lane(a: &Value, out: &mut Vec<String>) {
    out.push(String::new());
    // A reviewer runs on no prompt of ours and goes live nowhere: it reports, a human acts.
    let rv = a.str_at("score") == "review-fixed";
    let agent = a.at("agent").text();
    let sha = a.str_at("prompt_sha");
    let shas = sha
        .split(' ')
        .map(|x| head(x, 7))
        .collect::<Vec<_>>()
        .join(",");
    let sha = tern(sha.is_empty(), "none".into(), shas);
    let live: Vec<String> = a.at("live").items().iter().map(Value::text).collect();
    let live = match live.as_slice() {
        [one] if one == "*" => "every rule".to_string(),
        [] => "none".to_string(),
        l => l.join(", "),
    };
    out.push(tern(
        rv,
        format!("{agent}  reviewer"),
        format!("{agent}  prompt {sha}  live: {live}"),
    ));
    out.push(format!("  truth: {}", a.at("truth").text()));
    let (c, t) = (a.at("calls"), a.at("total"));
    let (p50, p95, cost) = (
        ms(c.at("p50_ms")),
        ms(c.at("p95_ms")),
        money(c.at("cost_usd"), 2),
    );
    let (calls, failed) = (c.at("n").text(), c.at("errors").text());
    out.push(format!(
        "  calls {calls}, {failed} failed, p50 {p50}, p95 {p95}, {cost}"
    ));
    if t.at("assumed").f() > 0.0 {
        let (n, over) = (t.at("assumed").text(), t.at("assumed_overridden").text());
        out.push(format!("  assumed {n}, {over} overridden"));
    }
    match t.at("verdicts").f() {
        0.0 => out.push("  no verdicts in scope".into()),
        _ => rules(a, rv, out),
    }
    let misses = a.at("misses").items();
    if !misses.is_empty() {
        out.push("  wrong answers, newest first:".into());
    }
    for m in misses {
        let (id, judge, truth) = (
            cut(m.at("id"), 24),
            cut(m.at("judge"), 24),
            cut(m.at("answer"), 24),
        );
        let (project, q) = (m.at("project").text(), cut(m.at("question"), 60));
        out.push(format!(
            "    {id}  {project}  judge {judge}  truth {truth}  {q}"
        ));
    }
}

/// The table of a whole report.
pub(crate) fn report(r: &Value) -> String {
    let mut out: Vec<String> = Vec::new();
    header(r, &mut out);
    for a in r.at("agents").items() {
        lane(a, &mut out);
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
