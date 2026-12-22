//! The due lines a check of its own raises: findings, the KPI to improve, an overdue phase, a
//! slow landing queue, a held critical path, an account out of usage, a process stuck on I/O.

use super::rows::{ask_wait, kept, move_cmd, or, or_empty, ptag, s, say_ref, tostring, tsv, Doc};
use super::{sys, Ctx};
use fleet_base::clock::epoch_of;
use fleet_base::json::{cmp, group_by, values, Value};
use std::cmp::Ordering;

/// The `<field>: ` lines of the ledger's file for `id`, joined as `sed -n 's/^<field>: //p'` prints them.
fn mark(ctx: &Ctx, id: &str, field: &str) -> String {
    let pre = format!("{field}: ");
    let body = sys::slurp(&ctx.ledger.join(id));
    body.lines()
        .filter_map(|l| l.strip_prefix(pre.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `a // b // ...`: the first value that is neither null nor false.
fn alt<'a>(vals: &[&'a Value]) -> &'a Value {
    vals.iter()
        .copied()
        .find(|v| !matches!(v, Value::Null | Value::Bool(false)))
        .unwrap_or(&Value::Null)
}

/// `v >= min` in jq's order.
fn at_least(v: &Value, min: i64) -> bool {
    cmp(v, &Value::Num(min as f64)) != Ordering::Less
}

/// `max_by(.k)`: the last of the greatest, as jq picks.
fn max_by<'a>(rows: &[&'a Value], k: &str) -> Option<&'a Value> {
    rows.iter().copied().reduce(|m, r| {
        if cmp(r.at(k), m.at(k)) == Ordering::Less {
            m
        } else {
            r
        }
    })
}

/// A shared fault fleet-bench found that no pass has escalated; a line naming it unreadable when
/// it fails, so silence never reads as no fault.
pub fn findings_due(ctx: &Ctx) -> Vec<String> {
    let out = sys::run(sys::cmd(&["fleet-bench", "findings", "--json"]));
    if out.rc != 0 {
        return vec![
            "finding: fleet-bench findings unreadable, so shared faults are unread".into(),
        ];
    }
    let mut lines = Vec::new();
    for f in values(&out.out) {
        if s(f.at("decision_class")) == "report"
            || cmp(f.at("epoch"), f.at("episode")) != Ordering::Greater
        {
            continue;
        }
        let class = tostring(f.at("decision_class"));
        let id = tsv(&format!(
            "finding-{}-{}",
            tostring(f.at("rule")),
            tostring(f.at("scope"))
        )
        .replace('/', "-"));
        let key = tsv(&format!("{} {class}", tostring(f.at("fact"))));
        let cost = or(f.at("cost"), "");
        let cost = if cost.is_empty() {
            cost
        } else {
            format!(" ({cost})")
        };
        let text = format!(
            "{class}: {} {}: {}{cost}",
            tostring(f.at("rule")),
            tostring(f.at("scope")),
            tostring(f.at("conclusion"))
        );
        if mark(ctx, &id, "escalated") != key {
            lines.push(format!(
                "finding {}; then: fleet-sessions escalate {id} \"{key}\"",
                tsv(&text)
            ));
        }
    }
    lines
}

/// The KPI furthest past its threshold that no live row owns (`fleet-triage improve`), so a pass
/// files a defined row with a check, or claims the row or plan that owns it. No measured value is
/// on the line, so its due key (receipts.rs) holds while the number moves. Silent when fleet-triage fails:
/// findings_due already names fleet-bench unreadable.
pub fn improve_due() -> Vec<String> {
    let out = sys::run(sys::cmd(&["fleet-triage", "improve", "--json"]));
    if out.rc != 0 {
        return Vec::new();
    }
    values(&out.out)
        .iter()
        .map(|p| {
            let kpi = tostring(p.at("kpi"));
            let last = p.at("last");
            let last = if last.truthy() {
                format!(", last {} {}", tostring(last.at("subject")), tostring(last.at("verdict")))
            } else {
                String::new()
            };
            format!(
                "improve: {kpi} past {} {}, no live row{last}; then: fleet-triage improve file {kpi} \"<defined fix>\", or claim {kpi} <id> when a row or plan already owns it",
                tostring(p.at("bound")),
                tostring(p.at("threshold"))
            )
        })
        .collect()
}

/// A row whose `overdue` verdict is set (sessions/tick.rs overdue holds the rule) and that can
/// take a nudge now: WORKING, or NEEDS carrying on past its question, not mid-turn, not kept. No
/// other line looks at a WORKING row (2026-11-03: agent-53 sat 22h at 0/4). The phase is the fact,
/// so it is nudged once, and once that nudge is the verdict's escalate_min old with the phase
/// unmoved, it goes to the human, once.
pub fn overdue_due(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    if let Some(line) = overdue_unread(doc) {
        return vec![line];
    }
    let now = sys::now();
    let mut out = Vec::new();
    for r in doc.sessions().iter().filter(|r| overdue_row(r)) {
        let v = r.at("overdue");
        let (sid, key) = (
            tsv(&tostring(r.at("session_id"))),
            tsv(&format!("overdue {}", tostring(v.at("phase")))),
        );
        let line = tsv(&format!(
            "{}{} {} '{}' open {}m, expected {}m ({})",
            tostring(r.at("target")),
            ptag(r),
            tostring(v.at("phase")),
            tostring(v.at("name")),
            tostring(v.at("age_min")),
            tostring(v.at("expected_min")),
            or(v.at("basis"), "-")
        ));
        if mark(ctx, &sid, "escalated") == key {
            continue;
        }
        if mark(ctx, &sid, "fact") == key {
            let at = epoch_of(&mark(ctx, &sid, "at"));
            let esc = tostring(v.at("escalate_min")).parse::<i64>().ok();
            if let (Some(at), Some(esc)) = (at, esc) {
                if (now - at) / 60 >= esc {
                    out.push(format!("escalate overdue: {line}, nudged and not moved; then: fleet-sessions escalate {sid} \"{key}\""));
                }
            }
        } else if !or_empty(r.at("host")).is_empty() {
            // A worker's session: say types the message and marks the key once it was sent.
            out.push(format!(
                "overdue: {line}; then: fleet-shepherd say {} --fact \"{key}\" \"<the nudge>\"",
                tsv(&say_ref(r))
            ));
        } else {
            out.push(format!(
                "overdue: {line}; then: fleet-sessions mark {sid} \"{key}\""
            ));
        }
    }
    out
}

/// The line that says no phase is checked, when a source the overdue verdict needs is unreadable.
fn overdue_unread(doc: &Doc) -> Option<String> {
    let gone: Vec<String> = doc
        .doc
        .at("unreadable")
        .items()
        .iter()
        .filter_map(|u| {
            u.as_str()
                .filter(|u| matches!(*u, "fleet-bench eta" | "overdue verdicts"))
                .map(str::to_string)
        })
        .collect();
    (!gone.is_empty()).then(|| {
        format!(
            "overdue: {} unreadable, so no phase is checked for overdue",
            gone.join(" and ")
        )
    })
}

fn overdue_row(r: &Value) -> bool {
    let carrying = s(r.at("bucket")) == "NEEDS" && s(r.at("reason")).ends_with("carrying on");
    !matches!(r.at("overdue"), Value::Null)
        && s(r.at("activity")) != "busy"
        && !kept(r)
        && (s(r.at("bucket")) == "WORKING" || carrying)
}

/// A line per project whose longest landing wait (fleet-sessions' wait_min) is
/// `--landing-wait-min` or more, with how many wait and who holds the slot: overdue_due leaves
/// these rows out, so a multi-hour wait behind a stuck slot holder had no line (ar-2525). Keyed by
/// the project (its due key), the project of the worktree the gate runs in (ar-9013, ar-10111).
pub fn landing_due(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let rows: Vec<&Value> = doc
        .sessions()
        .iter()
        .filter(|r| {
            s(r.at("bucket")) != "PARKED" && !matches!(r.at("wait_min"), Value::Null) && !kept(r)
        })
        .collect();
    let project = |r: &&Value| {
        alt(&[
            r.at("wait_project"),
            r.at("project"),
            &Value::Str("-".into()),
        ])
        .clone()
    };
    let mut out = Vec::new();
    for g in group_by(rows, project) {
        let Some(l) =
            max_by(&g, "wait_min").filter(|l| at_least(l.at("wait_min"), ctx.landing_wait_min))
        else {
            continue;
        };
        let depth = g
            .iter()
            .filter_map(|r| r.at("landing_queue").as_f64())
            .reduce(f64::max);
        let slot = g
            .iter()
            .map(|r| r.at("landing_slot"))
            .find(|v| matches!(v, Value::Arr(a) if !a.is_empty()));
        let mut line = format!(
            "landing: {} longest wait {}{}{} {}m, {} waiting their landing turn",
            tostring(&project(&l)),
            tostring(l.at("target")),
            ptag(l),
            landing_pr(l),
            tostring(l.at("wait_min")),
            g.len()
        );
        if let Some(slot) = slot {
            let held: Vec<String> = slot
                .items()
                .iter()
                .map(|p| format!("#{}", tostring(p)))
                .collect();
            line += &format!(", {} in the landing slot", held.join(", "));
        }
        if let Some(d) = depth {
            line += &format!(", {} PRs in the landing queue", fleet_base::json::num(d));
        }
        out.push(line + "; then: read what holds the landing slot and its session; when it is moving, fleet-shepherd skip this line naming it");
    }
    out
}

fn landing_pr(l: &Value) -> String {
    let (repo, pr) = (l.at("wait_repo"), l.at("wait_pr"));
    let set = |v: &Value| !matches!(v, Value::Null);
    if set(repo) && set(pr) {
        format!(" PR {}#{}", tostring(repo), tostring(pr))
    } else if set(repo) {
        format!(" gate in {}", tostring(repo))
    } else if set(pr) {
        format!(" PR #{}", tostring(pr))
    } else if or(l.at("pr"), "-") != "-" {
        format!(" PR #{}", tostring(l.at("pr")))
    } else {
        String::new()
    }
}

/// A line per session whose held PR is the critical path of #high or #urgent rows, once it has
/// waited `--critical-min`: its gate's wait, else its idle time. Its bucket reads WORKING, so the
/// rows behind it had no line (ar-3761). The bump names the PR body's `Item:` slug, else the
/// session's item; a PR the slot refused points at the holder (ar-3596); an item already urgent
/// gets no bump, a no-op two passes ran as the answer (ar-10113). Keyed by target and PR.
pub fn critical_due(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let mut out = Vec::new();
    for r in doc.sessions().iter().filter(|r| {
        !matches!(r.at("critical"), Value::Null) && s(r.at("bucket")) != "PARKED" && !kept(r)
    }) {
        let zero = Value::Num(0.0);
        let w = alt(&[r.at("wait_min"), r.at("idle_min"), &zero]);
        if !at_least(w, ctx.critical_min) {
            continue;
        }
        let c = r.at("critical");
        let place = tostring(c.at("place"));
        let Some(then) = critical_then(r, &place) else {
            continue;
        };
        let rows: Vec<String> = c
            .at("rows")
            .items()
            .iter()
            .map(|x| {
                if matches!(x, Value::Null) {
                    String::new()
                } else {
                    tostring(x)
                }
            })
            .collect();
        let how = if matches!(r.at("wait_min"), Value::Null) {
            "idle"
        } else {
            "waited"
        };
        out.push(format!(
            "critical: {}{} PR #{} {place}, {how} {}m; {} wait on it; then: {then}",
            tostring(r.at("target")),
            ptag(r),
            tostring(r.at("pr")),
            tostring(w),
            rows.join(", ")
        ));
    }
    out
}

/// What a critical line asks; None for a refused place that names no holder.
fn critical_then(r: &Value, place: &str) -> Option<String> {
    let c = r.at("critical");
    let item = |d: &str| {
        tostring(alt(&[
            c.at("item"),
            r.at("item").at("slug"),
            &Value::Str(d.into()),
        ]))
    };
    let waiting = place.starts_with("about") || place.starts_with("waiting");
    if waiting && s(c.at("item_priority")) == "urgent" {
        return Some(format!("{} is already urgent, so a bump moves nothing: read what holds the landing slot; if it is not moving, take its landing over from its worktree, and when it is moving, fleet-shepherd skip this line naming it", item("its item")));
    }
    if waiting {
        let (ci, slug) = (c.at("item"), r.at("item").at("slug"));
        let set = |v: &Value| !matches!(v, Value::Null | Value::Bool(false));
        let note = if set(ci) && set(slug) && cmp(ci, slug) != Ordering::Equal {
            format!(" (the PR body's Item: line names {}, not this session's item {}, so the bump targets the PR's)", tostring(ci), tostring(slug))
        } else {
            String::new()
        };
        return Some(format!("agent-queue bump {} urgent (gate-line.py seats an urgent item first from its next poll; read the place next pass), or take its landing over from its worktree{note}", item("<its item>")));
    }
    if let Some(rest) = place.strip_prefix("behind the slot holder #") {
        let h = rest.rsplit('#').next().unwrap_or(rest);
        if h.is_empty() || !h.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some(format!("read #{h}, the PR whose landing slot refused this one: if it is not moving, take its landing over from its worktree; the refused PR runs its Checks again once it lets go"));
    }
    Some(
        "read what holds the slot; if it is not moving, take its landing over from its worktree"
            .into(),
    )
}

/// The usage-limit stop a pane shows, matched on its last 6 lines (the skill's step 1 names them);
/// the gateway's 429 only on a gateway session.
const LIMIT_RE: &str = "weekly limit|usage limit|hit your .*limit|/login";
const GATEWAY_LIMIT_RE: &str = "Budget has been exceeded";

/// What a pass moves off an account out of usage (`room.capped` in `claude-acct room --json`; for
/// `gateway` the team budget): an idle session to the account it picks, one in a dialog listed for
/// the human, and with no room anywhere a line per capped account. A session the read does not
/// cover still gets the pane line, since only the pane says it stopped; an escalated row and one
/// waiting on its own ask are the human's, so they get none.
pub fn limit_due(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let room = fleet_base::json::parse(&sys::tool(crate::acct::TOOL.call(&["room", "--json"])).out)
        .unwrap_or(Value::Null);
    let mut capped: Vec<String> = room
        .at("accounts")
        .items()
        .iter()
        .filter(|a| a.at("room").at("capped").truthy())
        .map(|a| tostring(a.at("name")))
        .collect();
    if room
        .at("sources")
        .items()
        .iter()
        .any(|x| s(x.at("kind")) == "litellm-team" && x.at("room").at("capped").truthy())
    {
        capped.push("gateway".into());
    }
    let pick = match room.at("pick") {
        Value::Null | Value::Bool(false) => String::new(),
        v => tostring(v),
    };
    let account = |r: &Value| or_empty(r.at("account"));
    let on: Vec<&Value> = doc
        .sessions()
        .iter()
        .filter(|r| !kept(r) && capped.contains(&account(r)))
        .collect();
    let mut out = Vec::new();
    for r in on
        .iter()
        .filter(|r| s(r.at("activity")) == "idle" && !pick.is_empty())
    {
        out.push(format!(
            "limit: {}{} idle on {}, out of usage; then: {} --to {pick}",
            tostring(r.at("target")),
            ptag(r),
            tostring(r.at("account")),
            move_cmd(r)
        ));
    }
    for r in on.iter().filter(|r| s(r.at("activity")) == "waiting") {
        out.push(format!("limit: {}{} on {}, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it", tostring(r.at("target")), ptag(r), tostring(r.at("account"))));
    }
    if pick.is_empty() {
        for g in group_by(on, |r| r.at("account").clone())
            .iter()
            .filter(|g| g.iter().any(|r| s(r.at("activity")) == "idle"))
        {
            out.push(format!("limit: {} is out of usage and no account has room; then: tell the human once ({} live on it), and fleet-shepherd skip it", tostring(g[0].at("account")), g.len()));
        }
    }
    out.extend(limit_panes(ctx, doc, &capped, &pick));
    out
}

/// The pane line: a session the account read leaves out, idle `--limit-idle` or more, whose last
/// six lines show the stop. A worker's pane is read on the worker (ar-8762).
fn limit_panes(ctx: &Ctx, doc: &Doc, capped: &[String], pick: &str) -> Vec<String> {
    let idle = |r: &Value| match r.at("idle_min") {
        Value::Str(t) => t.trim().parse::<f64>().unwrap_or(0.0),
        v => v.as_f64().unwrap_or(0.0),
    };
    let plain = fleet_base::ere::Ere::icase(LIMIT_RE);
    let gate = fleet_base::ere::Ere::icase(&format!("{LIMIT_RE}|{GATEWAY_LIMIT_RE}"));
    let mut out = Vec::new();
    for r in doc.sessions() {
        let (target, pane, account) = (
            s(r.at("target")),
            or_empty(r.at("pane")),
            or_empty(r.at("account")),
        );
        if kept(r)
            || capped.contains(&account)
            || idle(r) < ctx.limit_idle as f64
            || r.at("escalated").truthy()
            || ask_wait(r)
            || pane.is_empty()
        {
            continue;
        }
        let host = sys::pane_host(target);
        if host != "-" && !sys::hosts_ok(ctx) {
            continue;
        }
        let Some(screen) = sys::capture(ctx, host, sys::pane_server(target), &pane) else {
            continue;
        };
        let tail: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
        let re = if account == "gateway" { &gate } else { &plain };
        if !tail[tail.len().saturating_sub(6)..]
            .iter()
            .any(|l| re.is_match(l))
        {
            continue;
        }
        out.push(if account == "gateway" && !pick.is_empty() {
            format!(
                "limit: {target} [{pane}] stopped on its gateway budget; then: {} --to {pick}",
                move_cmd(r)
            )
        } else {
            format!("limit: {target} [{pane}] stopped on the usage limit")
        });
    }
    out
}

/// A `blocked:` line per process stuck on I/O in this pass's sample and the last one: one sample
/// is an editor reading a font, two are a walk of a network share (2026-10-29). The time is the gap
/// between the samples (their mtimes), never "for": a process age read "for 1092m" (ar-3070).
pub fn blocked_due(ctx: &Ctx) -> Vec<String> {
    let (now, prev) = (
        ctx.ledger.join(".blocked"),
        ctx.ledger.join(".blocked.prev"),
    );
    let (cur, old) = (sys::slurp(&now), sys::slurp(&prev));
    if cur.is_empty() || old.is_empty() {
        return Vec::new();
    }
    let mtime = |p: &std::path::Path| {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).map_or(0, |m| m.mtime())
    };
    let gap = (mtime(&now) - mtime(&prev)) / 60;
    let seen: std::collections::HashSet<&str> = old
        .lines()
        .map(|l| l.split('\t').next().unwrap_or(""))
        .collect();
    cur.lines()
        .filter(|l| seen.contains(l.split('\t').next().unwrap_or("")))
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i - 1).copied().unwrap_or("");
            format!(
                "blocked: pid {} {}, {} threads on I/O at two samples {gap}m apart, {} session {} ({}), open {}",
                at(1), at(4), at(2), at(5), at(6), at(7), at(9)
            )
        })
        .collect()
}
