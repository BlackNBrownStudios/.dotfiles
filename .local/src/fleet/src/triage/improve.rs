//! improve's choices, from the KPI object, the effect ledger and the board as read: which KPI is
//! next, whether one may be claimed, which tagged rows claim theirs, and how a row closed. No reads
//! here; mod.rs makes them.

use super::ledger;
use crate::bench::vals::s;
use fleet_base::json::{self, Value};

/// Never picked. board_days and board_open: a session whose job is shrinking the board would delete
/// rows the human filled on purpose. systems_no_skill is report-only, as a system with no skill yet is
/// a gap to read, not a red. The churn_* rows are report-only too: a row filed to bring runtime merges
/// down is itself runtime churn, and the runtime-churn watch is what reports them.
const NEVER: [&str; 3] = ["board_days", "board_open", "systems_no_skill"];

/// The KPI furthest past its threshold that no live claim and no outbox line (`waiting`) owns, as
/// {kpi, value, threshold, bound, last}; None when none is.
pub fn pick(k: &Value, e: &[Value], waiting: &[String]) -> Option<Value> {
    let owned: Vec<String> = ledger::live(e)
        .iter()
        .map(|c| c.at("kpi").text())
        .chain(waiting.iter().cloned())
        .collect();
    let due: Vec<(f64, &str, &Value)> = k
        .entries()
        .iter()
        .filter(|(name, v)| {
            v.str_at("status") == "past"
                && !NEVER.contains(&name.as_str())
                && !name.starts_with("churn_")
                && !owned.contains(name)
        })
        .map(|(name, v)| (ledger::gap(v), name.as_str(), v))
        .collect();
    let (_, name, v) = json::sort_by(due, |(g, ..)| Value::Num(-g))
        .into_iter()
        .next()?;
    Some(Value::obj(vec![
        ("kpi", s(name)),
        ("value", v.at("7d").clone()),
        ("threshold", v.at("threshold").clone()),
        ("bound", v.at("bound").clone()),
        ("last", ledger::last_verdict(e, name)),
    ]))
}

/// `kpi` as {kpi, value, threshold, bound}, or why it may not be claimed: it must be past its
/// threshold and unclaimed. One subject may claim each KPI its lever moves.
pub fn target(k: &Value, kpi: &str, e: &[Value], waiting: &[String]) -> Result<Value, String> {
    let v = k.at(kpi);
    if v.is_null() {
        return Err(format!("no KPI named {kpi}"));
    }
    if v.str_at("status") != "past" {
        return Err(format!(
            "{kpi} is not past its threshold ({})",
            v.at("status").text()
        ));
    }
    if let Some(c) = ledger::live(e)
        .into_iter()
        .find(|c| c.at("kpi").as_str() == Some(kpi))
    {
        return Err(format!(
            "{kpi} is already claimed by {}",
            c.at("subject").text()
        ));
    }
    if waiting.iter().any(|w| w == kpi) {
        return Err(format!("a row tagged #kpi/{kpi} waits in the outbox; fleet-triage improve claims it once inbox-triage gives it an id"));
    }
    Ok(Value::obj(vec![
        ("kpi", s(kpi)),
        ("value", v.at("7d").clone()),
        ("threshold", v.at("threshold").clone()),
        ("bound", v.at("bound").clone()),
    ]))
}

/// The baseline a row's own `check: kpi <kpi> from <v> ` detail gives; Err for a number jq's
/// tonumber refuses, which ends the whole adoption as the jq did.
fn baseline(details: &Value, kpi: &str) -> Result<Option<Value>, ()> {
    let lead = format!("check: kpi {kpi} from ");
    for d in details.items() {
        let Some(rest) = d.as_str().and_then(|d| d.strip_prefix(&lead)) else {
            continue;
        };
        let sign = usize::from(rest.starts_with('-'));
        let run = rest[sign..]
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .map_or(rest.len(), |i| i + sign);
        if run > sign && rest[run..].starts_with(' ') {
            return json::tonumber(&rest[..run]).map(Some).ok_or(());
        }
    }
    Ok(None)
}

/// A board row id, `^[a-z]+-[0-9]+$`.
fn row_id(id: &str) -> bool {
    id.split_once('-').is_some_and(|(a, n)| {
        !a.is_empty()
            && a.bytes().all(|b| b.is_ascii_lowercase())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// improve_adopt's claims, each {subject, kpi, value, threshold, bound}: for each KPI past its
/// threshold that no live claim owns, a row of this fleet's board lane (`board`, agent, `profile`)
/// the feed tags #kpi/<k> and no claim has named, an open row before a closed one, then the newest.
/// The baseline is the row's own `check: kpi <k> from <v>` detail; an open row without one starts from
/// the 7d value now, and a closed one without one is left: its fix already moved the number. A dup
/// is left too. Why: ar-11979, three passes each filed a cost_per_pr row to the outbox and none was
/// claimed, so the improve line stayed due and tripped shepherd-stuck.
pub fn adopt(feed: &Value, k: &Value, e: &[Value], board: &str, profile: &str) -> Vec<Value> {
    let seen: Vec<String> = e
        .iter()
        .map(|v| format!("{} {}", v.at("subject").text(), v.at("kpi").text()))
        .collect();
    let owned: Vec<Value> = ledger::live(e)
        .iter()
        .map(|c| c.at("kpi").clone())
        .collect();
    let rows = feed.at("rows").items().iter().map(|r| (r, true));
    let done = feed.at("done").items().iter().map(|r| (r, false));
    let mut found = Vec::new();
    for (r, default_open) in rows.chain(done) {
        if !in_lane(r, board, profile) {
            continue;
        }
        // `{open: true} + .`: a row's own open wins
        let open = r.get("open").cloned().unwrap_or(Value::Bool(default_open));
        match row_claims(r, &open, k, &owned, &seen) {
            Ok(c) => found.extend(c),
            Err(()) => return Vec::new(),
        }
    }
    newest_per_kpi(found, k)
}

/// A row adopt may take: on this fleet's board lane, no dup, a plain row id.
fn in_lane(r: &Value, board: &str, profile: &str) -> bool {
    r.str_at("project") == board
        && r.str_at("owner") == "agent"
        && r.str_at("profile") == profile
        && r.at("dup").is_null()
        && row_id(r.str_at("id"))
}

/// One adoptable row and the 7d value its claim starts from: (open, row number, kpi, id, value).
type Found = (Value, f64, String, String, Value);

/// The claims one row's #kpi/<k> tags make; Err when a baseline is not a number (adopt claims none).
fn row_claims(
    r: &Value,
    open: &Value,
    k: &Value,
    owned: &[Value],
    seen: &[String],
) -> Result<Vec<Found>, ()> {
    let id = r.str_at("id");
    let n = id
        .rsplit('-')
        .next()
        .and_then(|n| n.parse::<f64>().ok())
        .unwrap_or(0.0);
    let mut out = Vec::new();
    for tag in r.at("tags").items() {
        let Some(kpi) = tag.as_str().and_then(|t| t.strip_prefix("kpi/")) else {
            continue;
        };
        if k.at(kpi).str_at("status") != "past"
            || owned.contains(&s(kpi))
            || seen.contains(&format!("{id} {kpi}"))
        {
            continue;
        }
        let from = baseline(r.at("details"), kpi)?;
        if from.is_none() && !open.truthy() {
            continue;
        }
        let value = from.unwrap_or_else(|| k.at(kpi).at("7d").clone());
        out.push((open.clone(), n, kpi.to_string(), id.to_string(), value));
    }
    Ok(out)
}

/// Sorted by [open, n], the last row found for each KPI, as its claim.
fn newest_per_kpi(found: Vec<Found>, k: &Value) -> Vec<Value> {
    let found = json::sort_by(found, |(open, n, ..)| {
        Value::Arr(vec![open.clone(), Value::Num(*n)])
    });
    let mut by_kpi: Vec<(String, Value)> = Vec::new();
    for (_, _, kpi, id, value) in found {
        let c = Value::obj(vec![
            ("subject", s(&id)),
            ("kpi", s(&kpi)),
            ("value", value),
            ("threshold", k.at(&kpi).at("threshold").clone()),
            ("bound", k.at(&kpi).at("bound").clone()),
        ]);
        json::put_key(&mut by_kpi, &kpi, c);
    }
    by_kpi.into_iter().map(|(_, c)| c).collect()
}

/// The KPIs an outbox listing tags #kpi/<k> for, sorted, one each.
pub fn waiting(outbox: &str) -> Vec<String> {
    let mut out: Vec<String> = outbox
        .match_indices("#kpi/")
        .filter_map(|(i, lead)| {
            let rest = &outbox[i + lead.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The days of notes log the claims' closes need: back to a day before the oldest, 1 with none.
pub fn close_days(claims: &[Value], now: i64) -> i64 {
    claims
        .iter()
        .map(|c| c.at("at").f())
        .reduce(f64::min)
        .map_or(1, |oldest| {
            ((now as f64 - oldest) / 86400.0).floor() as i64 + 2
        })
}

/// The board rows whose close the feed is asked for: the claims' subjects that are no queue item.
pub fn close_ids(claims: &[Value]) -> Vec<String> {
    let mut ids: Vec<String> = claims
        .iter()
        .map(|c| c.at("subject").text())
        .filter(|s| !s.starts_with("item:"))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// improve_closes: the notes-log lines, then for a row the log has no close for, its close from
/// the feed (`notes board --json --id`, whose marker holds every close however it was made). Why:
/// ar-579 and ar-596 closed with no log line, so their claims never got a verdict and held the cap
/// (ar-4768). A row with an open copy has not closed (a reopened row's old close stays in its
/// version note). A feed close is a date, so it is read as that day's end, which never starts the
/// verdict wait early.
pub fn closes(log: Vec<Value>, feed: &Value) -> Vec<Value> {
    let logged: Vec<Value> = log
        .iter()
        .filter(|l| matches!(l.str_at("action"), "done" | "dropped" | "dup"))
        .map(|l| l.at("id").clone())
        .collect();
    let rows = feed.at("rows").items();
    let reopened: Vec<&Value> = rows
        .iter()
        .filter(|r| r.at("state") != &s("done"))
        .map(|r| r.at("id"))
        .collect();
    let mut out = log;
    for r in rows {
        let id = r.at("id");
        if r.at("state") != &s("done")
            || r.at("closed").is_null()
            || logged.contains(id)
            || reopened.contains(&id)
        {
            continue;
        }
        let marker = r.str_at("marker");
        let action = if marker.starts_with("dropped") || marker.contains(" dropped") {
            "dropped"
        } else if r.at("dup").truthy() {
            "dup"
        } else {
            "done"
        };
        let why = match r.at("prs").items().last() {
            Some(pr) => Value::Str(format!("pr:{}", pr.text())),
            None => Value::Null,
        };
        out.push(Value::obj(vec![
            ("id", id.clone()),
            (
                "ts",
                Value::Str(format!("{}T23:59:59Z", r.at("closed").text())),
            ),
            ("action", s(action)),
            ("why", why),
        ]));
    }
    out
}

/// improve's plain line: `<kpi> 7d <v> past <bound> <threshold>[, last <subject> <verdict>]`.
pub fn pick_line(p: &Value) -> String {
    let last = p.at("last");
    let tail = if last.truthy() {
        format!(
            ", last {} {}",
            last.at("subject").text(),
            last.at("verdict").text()
        )
    } else {
        String::new()
    };
    format!(
        "{} 7d {} past {} {}{tail}",
        p.at("kpi").text(),
        p.at("value").text(),
        p.at("bound").text(),
        p.at("threshold").text()
    )
}

/// The check a filed row carries as its detail line, read `days` after its PR lands.
pub fn check_detail(t: &Value, days: &str) -> String {
    format!(
        "check: kpi {} from {} ({} {}), read {days}d after the PR lands; kpi-thresholds is not edited",
        t.at("kpi").text(),
        t.at("value").text(),
        t.at("bound").text(),
        t.at("threshold").text()
    )
}

/// What `improve claim` takes: a row id (ar-N) or item:<slug>.
pub fn subject_ok(subject: &str) -> bool {
    match subject.strip_prefix("item:") {
        Some(slug) => {
            slug.bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && slug
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }
        None => row_id(subject),
    }
}

/// The id notes printed for an added row: the first `<!-- id:<prefix>-<n>` of its output.
pub fn added_id(out: &str) -> Option<String> {
    out.match_indices("<!-- id:").find_map(|(i, lead)| {
        let rest = &out[i + lead.len()..];
        let dash = rest.find(|c: char| !c.is_ascii_lowercase())?;
        if dash == 0 || !rest[dash..].starts_with('-') {
            return None;
        }
        let tail = &rest[dash + 1..];
        let digits = tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
        (digits > 0).then(|| rest[..dash + 1 + digits].to_string())
    })
}

/// improve list's rows: the live claims with their age and whether their work is open, how many
/// are, and the newest 20 verdicts.
pub fn list_rows(e: &[Value], closes: &[Value], now: i64) -> Value {
    let open: Vec<Value> = ledger::open_live(closes, e)
        .iter()
        .map(|c| c.at("subject").clone())
        .collect();
    let live: Vec<Value> = ledger::live(e)
        .into_iter()
        .map(|mut c| {
            let age = ((now as f64 - c.at("at").f()) / 86400.0).floor();
            let is_open = open.contains(c.at("subject"));
            c.put("age_d", Value::Num(age));
            c.put("open", Value::Bool(is_open));
            c
        })
        .collect();
    let verdicts: Vec<&Value> = e.iter().filter(|v| v.str_at("type") == "verdict").collect();
    let mut verdicts = json::sort_by(verdicts, |v| v.at("at").clone());
    verdicts.reverse();
    verdicts.truncate(20);
    Value::obj(vec![
        ("live", Value::Arr(live)),
        ("open_n", Value::Num(open.len() as f64)),
        (
            "verdicts",
            Value::Arr(verdicts.into_iter().cloned().collect()),
        ),
    ])
}

/// improve list's text from its rows.
pub fn list_text(rows: &Value) -> String {
    let live = rows.at("live").items();
    let mut out = format!(
        "live claims: {}, {} on open work\n",
        live.len(),
        rows.at("open_n").text()
    );
    for c in live {
        out.push_str(&format!(
            "  {} {} from {} ({} {}), {}d{}\n",
            c.at("subject").text(),
            c.at("kpi").text(),
            c.at("from").text(),
            c.at("bound").text(),
            c.at("threshold").text(),
            c.at("age_d").text(),
            if c.at("open").truthy() {
                ""
            } else {
                ", closed: waits for its verdict"
            }
        ));
    }
    out.push_str("verdicts:\n");
    let dash = s("-");
    for v in rows.at("verdicts").items() {
        let pr = v.at("pr");
        out.push_str(&format!(
            "  {} {} {} {} -> {}{}\n",
            v.at("subject").text(),
            v.at("kpi").text(),
            v.at("verdict").text(),
            v.at("from").text(),
            v.or("after", &dash).text(),
            if pr.truthy() {
                format!(" (pr:{})", pr.text())
            } else {
                String::new()
            }
        ));
    }
    out
}
