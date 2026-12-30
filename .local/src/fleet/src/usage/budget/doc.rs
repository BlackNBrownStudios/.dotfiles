//! The budget document: the month's list-price work, the lines, totals, the split by project and
//! lane, and the reasons `check` trips on, which the file carries as `needs`.

use std::path::Path;

use super::read::Line;
use super::{r2, Now, UNATTRIBUTED};
use fleet_base::json::{self, Value};

pub(super) const SCHEMA: f64 = 2.0; // mechanism: the file format hub-core reads
const UNREAD_SECS: i64 = 86_400; // mechanism: a day of failures is a login gone, not a blip; the watch pages on it
/// About one heavy merge day of Actions (set for Actions pace, 2026-09-28).
const PACE_SLACK_USD: f64 = 15.0; // mechanism: ported unchanged from agent-usage-budget.py
const CAP_WARN: f64 = 0.9; // limit(cost): warn before the system refuses at its cap

/// (project, lane) -> dollars, in the order first seen.
pub(super) type Cells = Vec<((String, String), f64)>;

fn add<K: PartialEq>(into: &mut Vec<(K, f64)>, k: K, usd: f64) {
    match into.iter_mut().find(|(have, _)| *have == k) {
        Some(slot) => slot.1 += usd,
        None => into.push((k, usd)),
    }
}

/// This month's list-price work from the daily token-usage snapshots of the finished days.
#[derive(Default)]
pub(super) struct Work {
    /// Dollars per payer key (the account dir name, or a harness).
    pub by: Vec<(String, f64)>,
    pub covered: usize,
    pub due: i64,
    /// Per payer key, the (project, lane) cells its sessions ran.
    pub cells: Vec<(String, Cells)>,
    pub split_days: usize,
}

pub(super) fn list_work(dir: &Path, now: &Now) -> Work {
    let (y, m, d) = now.date();
    let mut w = Work {
        due: d - 1,
        ..Work::default()
    };
    let prefix = format!("{y:04}-{m:02}-");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        .collect();
    files.sort();
    let due = format!("{:02}", w.due);
    for name in files {
        if name.get(8..10).unwrap_or("") > due.as_str() {
            continue; // a day the month has not finished yet
        }
        let Some(snap) = std::fs::read_to_string(dir.join(&name))
            .ok()
            .and_then(|t| json::parse(&t))
        else {
            continue;
        };
        let fc = snap.get("fleet_cost").unwrap_or(&Value::Null);
        if !matches!(fc.get("by_account"), Some(Value::Obj(_))) {
            continue;
        }
        w.covered += 1;
        for (k, v) in fc
            .at("by_account")
            .entries()
            .iter()
            .chain(fc.at("other_harness").entries())
        {
            add(&mut w.by, k.clone(), v.at("usd").as_f64().unwrap_or(0.0));
        }
        let sessions = fc.at("by_session").items();
        w.split_days += usize::from(!sessions.is_empty());
        for r in sessions {
            add_session(&mut w.cells, r);
        }
    }
    w
}

/// One session's list-price dollars onto its payer's (project, lane) cell.
fn add_session(cells: &mut Vec<(String, Cells)>, r: &Value) {
    let usd = r.at("usd").as_f64().unwrap_or(0.0);
    if usd == 0.0 {
        return;
    }
    let key = [r.str_at("account"), r.str_at("harness")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("unknown"); // codex sessions carry no account
    let proj = match r.str_at("project") {
        "" | "_unscoped" => UNATTRIBUTED,
        p => p,
    };
    let lane = Some(r.str_at("origin"))
        .filter(|o| !o.is_empty())
        .unwrap_or(UNATTRIBUTED);
    let at = match cells.iter().position(|(k, _)| k == key) {
        Some(i) => i,
        None => {
            cells.push((key.to_string(), Vec::new()));
            cells.len() - 1
        }
    };
    add(&mut cells[at].1, (proj.to_string(), lane.to_string()), usd);
}

/// Each counted line's cash on (project, lane), unrounded: a subscription by its account's share
/// of the month's work, a github line by repository, any other on its ledger project and lane.
pub(super) fn split(
    lines: &[Line],
    work: &Work,
    payer: &dyn Fn(&str) -> String,
    project_of: &dyn Fn(&str) -> String,
) -> Cells {
    let mut out = Cells::new();
    for x in lines.iter().filter(|x| x.counted()) {
        let spent = x.spent.unwrap_or(0.0);
        let b = &x.bill;
        if b.kind == "subscription" {
            let key = payer(&b.reference);
            let none = Cells::new();
            let mine = work
                .cells
                .iter()
                .find(|(k, _)| *k == key)
                .map_or(&none, |(_, c)| c);
            let total: f64 = mine.iter().map(|(_, v)| v).sum();
            if total <= 0.0 {
                add(&mut out, (UNATTRIBUTED.into(), UNATTRIBUTED.into()), spent);
                continue;
            }
            for (cell, usd) in mine {
                add(&mut out, cell.clone(), spent * usd / total);
            }
        } else if !x.by_repo.is_empty() {
            let lane = b.lane.clone().unwrap_or_else(|| b.kind.clone());
            for (repo, usd) in &x.by_repo {
                add(&mut out, (project_of(repo), lane.clone()), *usd);
            }
        } else {
            let cell = (
                b.project.clone().unwrap_or_else(|| UNATTRIBUTED.into()),
                b.lane.clone().unwrap_or_else(|| b.kind.clone()),
            );
            add(&mut out, cell, spent);
        }
    }
    out
}

/// Cents per project (axis 0) or lane (axis 1), largest first, the rounding remainder on the
/// largest so the rows sum to `total`.
pub(super) fn rollup(cells: &Cells, axis: usize, total: f64) -> Value {
    let mut by: Vec<(String, f64)> = Vec::new();
    for ((project, lane), usd) in cells {
        add(
            &mut by,
            if axis == 0 { project } else { lane }.clone(),
            *usd,
        );
    }
    let mut rows: Vec<(String, f64)> = by
        .into_iter()
        .map(|(k, v)| (k, r2(v)))
        .filter(|(_, v)| *v != 0.0)
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    if !rows.is_empty() {
        let sum: f64 = rows.iter().map(|(_, v)| v).sum();
        rows[0].1 = r2(rows[0].1 + total - sum);
    }
    Value::Arr(
        rows.into_iter()
            .map(|(k, v)| Value::obj(vec![("name", Value::Str(k)), ("usd", Value::Num(v))]))
            .collect(),
    )
}

/// unread_since on each unread line: kept from the previous budget file when that line was
/// unread there too, else now.
pub(super) fn carry_unread(lines: &mut [Line], prev: Option<&Value>, now: &Now) {
    let prev = prev.map(|p| p.at("lines").items()).unwrap_or(&[]);
    for x in lines.iter_mut().filter(|x| x.status == "unread") {
        let before = prev
            .iter()
            .rev()
            .find(|p| p.str_at("name") == x.bill.name)
            .map(|p| p.str_at("unread_since"))
            .filter(|s| !s.is_empty());
        x.unread_since = Some(before.map_or_else(|| now.iso(), str::to_string));
    }
}

fn opt_str(v: &Option<String>) -> Value {
    v.as_ref().map_or(Value::Null, |s| Value::Str(s.clone()))
}

fn line_value(x: &Line, now: &Now) -> Value {
    use super::ledger::Fee;
    let b = &x.bill;
    let mut v = Value::obj(vec![
        ("name", Value::Str(b.name.clone())),
        ("kind", Value::Str(b.kind.clone())),
        (
            "usd_month",
            match b.fee {
                Fee::Usd(f) => Value::Num(f),
                Fee::Metered => Value::Str("-".into()),
                Fee::Unknown => Value::Str("?".into()),
            },
        ),
        ("ref", Value::Str(b.reference.clone())),
        ("paid_by", opt_str(&b.paid_by)),
        ("project", opt_str(&b.project)),
        ("lane", opt_str(&b.lane)),
        ("account", opt_str(&b.account)),
        ("budget", opt_str(&b.budget)),
        ("cap", json::num_or_null(x.cap)),
        ("spent", json::num_or_null(x.spent)),
        ("projected", json::num_or_null(x.projected)),
        ("list_usd", json::num_or_null(x.list_usd)),
        ("status", Value::Str(x.status.into())),
        ("note", Value::Str(x.note.clone())),
    ]);
    if x.off_calendar {
        v.put("off_calendar", Value::Bool(true));
    }
    if !x.products.is_empty() {
        let products = x
            .products
            .iter()
            .map(|(k, cap, spent)| {
                let p = Value::obj(vec![
                    ("cap", Value::Num(*cap)),
                    ("spent", Value::Num(*spent)),
                ]);
                (k.clone(), p)
            })
            .collect();
        v.put("products", Value::Obj(products));
    }
    if let Some(since) = &x.unread_since {
        v.put("unread_since", Value::Str(since.clone()));
    }
    let renews = b.renews.map(|day| now.next_renewal(day));
    v.put("renews_on", opt_str(&renews));
    v
}

/// The month's totals over the lines we pay: spent and projected over the counted ones.
fn totals(ours: &[&Line], ok: &[&&Line], spent: f64) -> Value {
    let sum = |v: Vec<Option<f64>>| Value::Num(r2(v.into_iter().flatten().sum()));
    Value::obj(vec![
        ("spent", Value::Num(spent)),
        ("projected", sum(ok.iter().map(|x| x.projected).collect())),
        ("caps", sum(ours.iter().map(|x| x.cap).collect())),
        ("list_usd", sum(ours.iter().map(|x| x.list_usd).collect())),
    ])
}

/// The lines someone else pays, by name, payer and spend.
fn others_pay(lines: &[Line]) -> Value {
    Value::Arr(
        lines
            .iter()
            .filter(|x| x.bill.paid_by.is_some())
            .map(|x| {
                Value::obj(vec![
                    ("name", Value::Str(x.bill.name.clone())),
                    ("paid_by", opt_str(&x.bill.paid_by)),
                    ("spent", json::num_or_null(x.spent)),
                ])
            })
            .collect(),
    )
}

/// The document `--json` prints and `--write` keeps.
pub(super) fn document(lines: &[Line], work: &Work, cells: &Cells, now: &Now) -> Value {
    let ours: Vec<&Line> = lines.iter().filter(|x| x.bill.paid_by.is_none()).collect();
    let ok: Vec<&&Line> = ours.iter().filter(|x| x.counted()).collect();
    let spent = r2(ok.iter().filter_map(|x| x.spent).sum());
    let (y, m, d) = now.date();
    let names = |keep: &dyn Fn(&Line) -> bool| {
        Value::Arr(
            ours.iter()
                .filter(|x| keep(x))
                .map(|x| Value::Str(x.bill.name.clone()))
                .collect(),
        )
    };
    let mut doc = Value::obj(vec![
        ("schema", Value::Num(SCHEMA)),
        ("month", Value::Str(format!("{y:04}-{m:02}"))),
        ("as_of", Value::Str(now.iso())),
        ("as_of_epoch", Value::Num(now.epoch as f64)),
        ("day", Value::Num(d as f64)),
        ("days", Value::Num(now.days_in_month() as f64)),
        (
            "elapsed",
            Value::Num(agent_core::fmt::round_to(now.frac(), 4)),
        ),
        (
            "list_days",
            Value::obj(vec![
                ("covered", Value::Num(work.covered as f64)),
                ("due", Value::Num(work.due as f64)),
                ("split", Value::Num(work.split_days as f64)),
            ]),
        ),
        ("total", totals(&ours, &ok, spent)),
        (
            "partial",
            names(&|x| matches!(x.status, "unread" | "unpriced")),
        ),
        ("others_pay", others_pay(lines)),
        ("by_project", rollup(cells, 0, spent)),
        ("by_lane", rollup(cells, 1, spent)),
        (
            "lines",
            Value::Arr(lines.iter().map(|x| line_value(x, now)).collect()),
        ),
    ]);
    let needs = reasons(&doc, now);
    doc.put(
        "needs",
        Value::Arr(needs.into_iter().map(Value::Str).collect()),
    );
    doc
}

/// One line's reasons: unread past a day, a product or cap ahead of pace, or projected past
/// its cap when nothing is ahead of pace.
fn line_reasons(x: &Value, el: f64, day: &str, now: &Now) -> Vec<String> {
    let money = |v: f64| super::show::money(Some(v));
    let name = x.str_at("name");
    let mut why = Vec::new();
    let since = x.str_at("unread_since");
    if x.str_at("status") == "unread" && !since.is_empty() {
        let old = fleet_base::clock::iso_epoch(since).is_some_and(|t| now.epoch - t > UNREAD_SECS);
        if old {
            why.push(format!(
                "{name} unread since {}: {}",
                json::head(since, 16),
                x.str_at("note")
            ));
        }
    }
    let subscription = x.str_at("kind") == "subscription";
    let cap = x.at("cap").as_f64().filter(|c| *c != 0.0);
    let mut ahead: Vec<String> = Vec::new();
    for (who, cap, spent) in paced_caps(x, name, cap, subscription) {
        let limit = (cap * el + PACE_SLACK_USD).min(CAP_WARN * cap);
        if spent > limit {
            ahead.push(format!(
                "{who} {} is ahead of pace: past {} of its {} cap on day {day}",
                money(spent),
                money(limit),
                money(cap)
            ));
        }
    }
    let projected = x.at("projected").as_f64().unwrap_or(0.0);
    if let Some(cap) = cap.filter(|c| ahead.is_empty() && !subscription && projected > *c) {
        ahead.push(format!(
            "{name} projects to {} this month, past its {} cap",
            money(projected),
            money(cap)
        ));
    }
    why.extend(ahead);
    why
}

/// The (who, cap, spent) a line is paced on: each product, else the line's own cap; none for a
/// subscription or a line whose spend covers another window.
fn paced_caps(
    x: &Value,
    name: &str,
    cap: Option<f64>,
    subscription: bool,
) -> Vec<(String, f64, f64)> {
    if x.at("off_calendar").truthy() {
        return Vec::new(); // its spend covers another window; the calendar share would misjudge its pace
    }
    let mut caps: Vec<(String, f64, f64)> = x
        .at("products")
        .entries()
        .iter()
        .map(|(k, v)| {
            let n = |f| v.at(f).as_f64().unwrap_or(0.0);
            (format!("{name} {k}"), n("cap"), n("spent"))
        })
        .collect();
    if caps.is_empty() && !subscription {
        if let (Some(c), Some(s)) = (cap, x.at("spent").as_f64()) {
            caps.push((name.to_string(), c, s));
        }
    }
    caps
}

/// What `check` trips on in one budget, other than its age; the file carries them as `needs`,
/// which the Costs Budget tab shows, so the tab and the watch say the same thing. Fixed fees are
/// never a trigger: they are spent whole.
pub(super) fn reasons(d: &Value, now: &Now) -> Vec<String> {
    let el = d.at("elapsed").as_f64().unwrap_or(0.0);
    let day = d.at("day").text();
    let mut why = Vec::new();
    for x in d.at("lines").items() {
        if !x.at("paid_by").truthy() {
            why.extend(line_reasons(x, el, &day, now));
        }
    }
    why
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(rows: &[(&str, &str, f64)]) -> Cells {
        rows.iter()
            .map(|(p, l, u)| ((p.to_string(), l.to_string()), *u))
            .collect()
    }

    #[test]
    fn a_rollup_sums_to_the_total_with_the_remainder_on_the_largest() {
        let c = cells(&[
            ("a", "x", 10.004),
            ("b", "x", 20.004),
            ("a", "y", 0.002),
            ("z", "y", 0.001),
        ]);
        let rows = rollup(&c, 0, 30.02);
        assert_eq!(
            rows.to_json(),
            r#"[{"name":"b","usd":20.01},{"name":"a","usd":10.01}]"#
        );
        assert_eq!(rollup(&Cells::new(), 1, 5.0).to_json(), "[]");
    }

    fn doc(lines: &str, elapsed: f64) -> Value {
        json::parse(&format!(
            r#"{{"elapsed":{elapsed},"day":11,"lines":{lines}}}"#
        ))
        .unwrap()
    }

    fn now() -> Now {
        Now::at("2026-11-11T00:00:00-08:00").unwrap()
    }

    #[test]
    fn a_product_over_pace_trips_and_one_under_it_does_not() {
        let line = |spent: f64| {
            format!(
                r#"[{{"name":"gh","kind":"github","cap":220,"spent":{spent},"projected":0,"products":{{"actions":{{"cap":220,"spent":{spent}}}}}}}]"#
            )
        };
        assert_eq!(
            reasons(&doc(&line(100.0), 1.0 / 3.0), &now()),
            ["gh actions $100 is ahead of pace: past $88 of its $220 cap on day 11"]
        );
        assert!(reasons(&doc(&line(80.0), 1.0 / 3.0), &now()).is_empty());
    }

    #[test]
    fn a_projection_past_the_cap_trips_but_not_a_fee_or_someone_elses_bill() {
        let x = |kind: &str, paid: &str| {
            format!(
                r#"[{{"name":"n","kind":"{kind}","cap":600,"spent":100,"projected":650,"paid_by":{paid}}}]"#
            )
        };
        assert_eq!(
            reasons(&doc(&x("aws", "null"), 0.34), &now()),
            ["n projects to $650 this month, past its $600 cap"]
        );
        assert!(reasons(&doc(&x("subscription", "null"), 0.34), &now()).is_empty());
        assert!(reasons(&doc(&x("aws", "\"lazer\""), 0.34), &now()).is_empty());
    }

    #[test]
    fn an_unread_line_trips_only_after_a_day() {
        let x = |since: &str| {
            format!(
                r#"[{{"name":"do","kind":"digitalocean","status":"unread","unread_since":"{since}","note":"doctl failed"}}]"#
            )
        };
        assert!(reasons(&doc(&x("2026-11-10T01:00:00-08:00"), 0.3), &now()).is_empty());
        assert_eq!(
            reasons(&doc(&x("2026-11-09T23:00:00-08:00"), 0.3), &now()),
            ["do unread since 2026-11-09T23:00: doctl failed"]
        );
    }
}
