//! retro's reads, with no I/O: the verdict on each live claim whose subject closed (improve_check),
//! the guard rows of the lessons the fleet keeps relearning (retro_guard_rows), and the KPIs whose
//! find-the-cause row stays open (retro_retire). retro_run.rs reads the stores and writes the rows.

use crate::bench::kpi::moved;
use fleet_base::json::{self, Value};

/// What a verdict compares: the clock, the days a close waits before its KPI is read
/// (BENCH_EFFECT_DAYS) and the relative move inside which a KPI is flat (BENCH_EFFECT_FLAT).
pub struct Effect {
    pub now: i64,
    pub days: i64,
    pub flat: f64,
}

/// The direction a claim's bound gives `move`: lower is better under a max.
fn dir(bound: &Value) -> i8 {
    if bound.as_str() == Some("max") {
        -1
    } else {
        1
    }
}

/// The KPI's 7d value in the kpi object, null when it has none.
fn seven_day<'a>(k: &'a Value, kpi: &Value) -> &'a Value {
    k.at(&kpi.text()).at("7d")
}

/// The epoch the done items are read from: a day before the oldest live claim, since a claim made
/// at landing may follow its item's close.
pub fn items_from(claims: &[Value], now: i64) -> i64 {
    claims
        .iter()
        .map(|c| c.at("at").f())
        .reduce(f64::min)
        .map_or(now, |t| t.floor() as i64)
        - 86400
}

/// The first `pr:<token>` in a row close's why, the token running to a space or `;`.
fn why_pr(why: &str) -> Option<String> {
    why.match_indices("pr:").find_map(|(i, _)| {
        let tok: String = why[i + 3..]
            .chars()
            .take_while(|c| *c != ' ' && *c != ';')
            .collect();
        (!tok.is_empty()).then_some(tok)
    })
}

/// How the claim's subject last closed: {at, pr}, None while it is open. An item closes when it moves
/// to done or is cancelled, its pr as the log has it; a row when it is done, dropped or a dup, its pr
/// the `pr:` of the close's why. A row close's bare `pr:N` becomes the `<owner/repo>#N` of each done
/// item that worked the row and names it, joined by "or", so the find-the-cause row names a repo
/// (ar-8315). Err names a close whose ts is not a time, as jq's fromdate failed the read.
fn last_close(
    c: &Value,
    closes: &[Value],
    items: &[Value],
) -> Result<Option<(i64, Value)>, String> {
    let subject = c.str_at("subject");
    let slug = subject.strip_prefix("item:");
    let mut found: Vec<(i64, Value)> = closes
        .iter()
        .filter(|l| match slug {
            Some(s) => {
                l.str_at("item") == s
                    && ((l.str_at("action") == "item-moved" && l.str_at("to") == "done")
                        || l.str_at("action") == "item-cancelled")
            }
            None => {
                l.str_at("id") == subject
                    && matches!(l.str_at("action"), "done" | "dropped" | "dup")
            }
        })
        .map(|l| {
            let ts = l.str_at("ts");
            let at = fleet_base::clock::epoch(ts)
                .ok_or_else(|| format!("a close's ts {ts:?} is not a time"))?;
            let pr = match slug {
                Some(_) => json::truthy_or_null(l.at("pr")),
                None => why_pr(l.str_at("why")).map_or(Value::Null, Value::Str),
            };
            Ok((at, pr))
        })
        .collect::<Result<_, String>>()?;
    found.sort_by_key(|(at, _)| *at);
    let Some((at, pr)) = found.pop() else {
        return Ok(None);
    };
    let bare = pr
        .as_str()
        .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let named = match (bare, slug) {
        (Some(n), None) => named_pr(n, subject, items),
        _ => None,
    };
    Ok(Some((at, named.map_or(pr, Value::Str))))
}

/// A row close's bare PR number as the `<owner/repo>#N` of each done item that worked `subject` and
/// names it, sorted and joined by " or "; None when no item names it.
fn named_pr(n: &str, subject: &str, items: &[Value]) -> Option<String> {
    let tail = format!("#{n}");
    let mut named: Vec<String> = items
        .iter()
        .filter(|i| i.str_at("row").rsplit(':').next() == Some(subject))
        .flat_map(|i| {
            json::truthy_text(i.at("pr"))
                .split(' ')
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|p| p.ends_with(&tail))
        .collect();
    named.sort();
    named.dedup();
    (!named.is_empty()).then(|| named.join(" or "))
}

/// improve_check's verdicts, one per live claim that is due, in the claims' order: a close with no PR
/// is unproven; one with a PR `days` or more ago is improved, flat or regressed by the KPI's 7d value
/// now against the claim's; an open subject, a close not yet due and a KPI with no value give none.
/// Err when a close's ts is not a time.
pub fn verdicts(
    claims: &[Value],
    closes: &[Value],
    items: &[Value],
    k: &Value,
    e: &Effect,
) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for c in claims {
        let Some((at, pr)) = last_close(c, closes, items)? else {
            continue;
        };
        if let Some(v) = verdict(c, at, pr, e, k) {
            out.push(v);
        }
    }
    Ok(out)
}

/// One claim's verdict from its last close at `at` with `pr`; None when not due or no KPI value.
fn verdict(c: &Value, at: i64, pr: Value, e: &Effect, k: &Value) -> Option<Value> {
    let (verdict, after) = if pr.is_null() {
        ("unproven", Value::Null)
    } else if e.now < at + e.days * 86400 {
        return None;
    } else {
        let a = seven_day(k, c.at("kpi")).clone();
        match moved(c.at("from"), &a, dir(c.at("bound")), e.flat) {
            "-" => return None,
            m => (m, a),
        }
    };
    Some(Value::obj(vec![
        ("type", Value::Str("verdict".into())),
        ("at", Value::Num(e.now as f64)),
        ("kpi", c.at("kpi").clone()),
        ("subject", c.at("subject").clone()),
        ("from", c.at("from").clone()),
        ("pr", pr),
        ("bound", c.at("bound").clone()),
        ("threshold", c.at("threshold").clone()),
        ("verdict", Value::Str(verdict.into())),
        ("after", after),
    ]))
}

/// The find-the-cause row a regressed verdict files: its text and its check line. A PR with no repo
/// says so, since a bare number names no proof the PR moved the KPI.
pub fn cause_row(v: &Value, days: &str) -> (String, String) {
    let pr = v.at("pr").text();
    let pr = if pr.contains('#') {
        pr
    } else {
        format!("PR {pr} (repo unknown)")
    };
    let (kpi, after) = (v.at("kpi").text(), v.at("after").text());
    (
        format!(
            "fix(kpi): find why {kpi} went from {} to {after} after {pr}; revert it only if it is the cause #kpi/{kpi} #high #size/s",
            v.at("from").text()
        ),
        format!(
            "check: kpi {kpi} from {after} ({} {}), read {days}d after the PR lands; kpi-thresholds is not edited",
            v.at("bound").text(),
            v.at("threshold").text()
        ),
    )
}

/// The claim a find-the-cause row makes on its KPI, from the value it regressed to.
pub fn cause_claim(v: &Value) -> Value {
    Value::obj(vec![
        ("kpi", v.at("kpi").clone()),
        ("value", v.at("after").clone()),
        ("threshold", v.at("threshold").clone()),
        ("bound", v.at("bound").clone()),
    ])
}

/// The outcome part of a pass that checked `verdicts`.
pub fn tally(verdicts: &[Value]) -> String {
    let count = |w: &str| verdicts.iter().filter(|v| v.str_at("verdict") == w).count();
    let (imp, flt, reg) = (count("improved"), count("flat"), count("regressed"));
    format!(
        "{} checked: {imp} improved, {flt} flat, {reg} regressed, {} unproven",
        verdicts.len(),
        verdicts.len() - imp - flt - reg
    )
}

/// One guard row: its key (`check(lesson): guard <hash>:`), its text and its priority.
#[derive(Debug, PartialEq)]
pub struct Guard {
    pub key: String,
    pub text: String,
    pub priority: &'static str,
}

impl Guard {
    /// The row as board_upsert reads it: key TAB text TAB priority.
    pub fn line(&self) -> String {
        format!("{}\t{}\t{}", self.key, self.text, self.priority)
    }
}

/// A field as jq's `@tsv` writes it.
fn cell(v: &Value) -> String {
    json::tsv_cell(v).unwrap_or_default()
}

/// Whether `v` is at least `min` in jq's order (a string is above every number).
/// The first 8 hex digits of the text's sha1, the hash a guard key carries.
fn hash8(text: &str) -> String {
    fleet_base::sha1::hex(text.as_bytes())[..8].to_string()
}

/// `#high` at twice the floor (jq's order, so a string count is past any floor), else `#low`.
fn priority(n: &Value, min: i64) -> &'static str {
    if json::at_least(n, min * 2) {
        "#high"
    } else {
        "#low"
    }
}

/// retro_guard_rows: one row per lesson the dream sweep found again in `seen_min` or more sweeps (its
/// seen marker; a lesson with a sig is measured by its sig alone, so one lesson never has two rows),
/// then one per lesson whose sig hit in `recur_min` or more of the newest outcome rows. The text up to
/// its first ", " is the row's title, so a ", " in the claim is written "; ". Err when `doc` (the
/// lessons' `--seen` JSON) lacks its lessons or seen markers; the bool is its `unread`: a lesson file
/// did not read, so the rows are those of the lessons that did.
pub fn guard_rows(
    doc: &Value,
    outcomes: &[Value],
    seen_min: i64,
    recur_min: i64,
) -> Result<(Vec<Guard>, bool), ()> {
    if !doc.at("lessons").truthy() || !doc.at("seen").truthy() {
        return Err(());
    }
    let sigs = doc.at("lessons").items();
    let mut rows = Vec::new();
    for s in doc.at("seen").items() {
        if !json::at_least(s.at("seen"), seen_min)
            || sigs.iter().any(|g| g.at("claim") == s.at("claim"))
        {
            continue;
        }
        let (title, file) = (cell(s.at("title")), cell(s.at("file")));
        let key = format!(
            "check(lesson): guard {}:",
            hash8(&format!("{file} {title}"))
        );
        rows.push(Guard {
            text: format!(
                "{key} lesson \"{}\" was found again in {} dream sweeps, from {file}, last {}; make it a hook, test or lint, then delete the lesson",
                cell(s.at("claim")).replace(", ", "; "),
                cell(s.at("seen")),
                cell(s.at("last"))
            ),
            key,
            priority: priority(s.at("seen"), seen_min),
        });
    }
    for s in sigs {
        let sig = s.at("sig").text();
        let n = outcomes
            .iter()
            .filter(|o| json::cmp(o.at("lesson_hits").at(&sig), &Value::Num(0.0)).is_gt())
            .count();
        if (n as i64) < recur_min {
            continue;
        }
        let key = format!("check(lesson): guard {}:", hash8(&cell(s.at("sig"))));
        rows.push(Guard {
            text: format!(
                "{key} lesson \"{}\" recurred in {n} sessions, from {}, written {}; make it a hook, test or lint, then delete the lesson",
                cell(s.at("claim")).replace(", ", "; "),
                cell(&Value::Str(format!("{}.md", s.at("project").text()))),
                cell(s.at("since"))
            ),
            key,
            priority: priority(&Value::Num(n as f64), recur_min),
        });
    }
    Ok((rows, doc.at("unread").truthy()))
}

/// The `kpi:<kpi>` causes whose find-the-cause row stays open: each KPI's newest regressed verdict
/// whose 7d value now is not back to its from (move reads neither flat nor improved).
pub fn kpi_keep(regressed: &[Value], k: &Value, flat: f64) -> Vec<String> {
    json::group_by(regressed.to_vec(), |v| v.at("kpi").clone())
        .into_iter()
        .filter_map(|g| {
            let newest = g.iter().fold(None::<&Value>, |m, v| match m {
                Some(m) if json::cmp(v.at("at"), m.at("at")).is_lt() => Some(m),
                _ => Some(v),
            })?;
            let a = seven_day(k, newest.at("kpi"));
            match moved(newest.at("from"), a, dir(newest.at("bound")), flat) {
                "flat" | "improved" => None,
                _ => Some(format!("kpi:{}", newest.at("kpi").text())),
            }
        })
        .collect()
}
