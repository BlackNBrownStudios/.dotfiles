//! The due lines a check of its own raises: findings, the KPI to improve, an overdue phase, a
//! slow landing wait, an account out of usage, a process stuck on I/O.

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
    let Ok((open, _)) = crate::bench_store::findings::open_now() else {
        return vec![
            "finding: fleet-bench findings unreadable, so shared faults are unread".into(),
        ];
    };
    let mut lines = Vec::new();
    for f in open {
        let Some((id, key, text)) = finding(&f) else {
            continue;
        };
        if mark(ctx, &id, "escalated") != key {
            lines.push(format!(
                "finding {text}; then: fleet-sessions escalate {id} \"{key}\""
            ));
        }
    }
    lines
}

/// The mark id, the fact key and the words of an open finding `f`. None for one that is only a report, or
/// was counted once so far: its newest row is the one that opened its episode.
fn finding(f: &Value) -> Option<(String, String, String)> {
    if s(f.at("decision_class")) == "report"
        || cmp(f.at("epoch"), f.at("episode")) != Ordering::Greater
    {
        return None;
    }
    let (rule, scope) = (tostring(f.at("rule")), tostring(f.at("scope")));
    let class = tostring(f.at("decision_class"));
    let id = tsv(&format!("finding-{rule}-{scope}").replace('/', "-"));
    let key = tsv(&format!("{} {class}", tostring(f.at("fact"))));
    let cost = match or(f.at("cost"), "") {
        c if c.is_empty() => c,
        c => format!(" ({c})"),
    };
    let text = tsv(&format!(
        "{class}: {rule} {scope}: {}{cost}",
        tostring(f.at("conclusion"))
    ));
    Some((id, key, text))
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
/// `--landing-wait-min` or more, with how many wait: overdue_due leaves these rows out, so a
/// multi-hour landing wait had no line (ar-2525). Keyed by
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
        let Some(l) = max_by(&g, "wait_min")
            .filter(|l| fleet_base::json::at_least(l.at("wait_min"), ctx.landing_wait_min))
        else {
            continue;
        };
        let line = format!(
            "landing: {} longest wait {}{}{} {}m, {} waiting their landing turn",
            tostring(&project(&l)),
            tostring(l.at("target")),
            ptag(l),
            landing_pr(l),
            tostring(l.at("wait_min")),
            g.len()
        );
        out.push(line + "; then: read what holds the PR (its checks, the merge queue) and its session; when it is moving, fleet-shepherd skip this line naming it");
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
    let (capped, pick) = capped_of(&room);
    let mut out = account_lines(doc, &capped, &pick);
    out.extend(limit_panes(
        ctx,
        doc,
        &capped,
        &pick,
        |host, target, pane| {
            if host != "-" && !sys::hosts_ok(ctx) {
                return None;
            }
            sys::capture(ctx, host, sys::pane_server(target), pane)
        },
    ));
    out
}

/// The accounts out of usage in `claude-acct room --json`, `gateway` for the team budget, and the
/// account it picks to move to, "" for none.
fn capped_of(room: &Value) -> (Vec<String>, String) {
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
    (capped, or_empty(room.at("pick")))
}

/// The lines for the sessions on a capped account.
fn account_lines(doc: &Doc, capped: &[String], pick: &str) -> Vec<String> {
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
    out
}

/// The pane line: a session the account read leaves out, idle `--limit-idle` or more, whose last
/// six lines show the stop. A worker's pane is read on the worker (ar-8762). `screen` gives the text
/// of a pane from its host, target and pane id.
fn limit_panes(
    ctx: &Ctx,
    doc: &Doc,
    capped: &[String],
    pick: &str,
    screen: impl Fn(&str, &str, &str) -> Option<String>,
) -> Vec<String> {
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
        let Some(screen) = screen(sys::pane_host(target), target, &pane) else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

    fn val(text: &str) -> Value {
        fleet_base::json::parse(text).unwrap()
    }

    fn doc(text: &str) -> Doc {
        Doc {
            doc: val(text),
            fin: vec!["DONE".into()],
        }
    }

    fn on_ledger(name: &str) -> (Scratch, Ctx) {
        let d = Scratch::new(name);
        let c = ctx(&d.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        (d, c)
    }

    #[test]
    fn a_mark_is_every_line_of_its_field() {
        let (_d, c) = on_ledger("checks-mark");
        std::fs::write(c.ledger.join("s1"), "fact: a\nat: 1\nfactor: x\nfact: b\n").unwrap();
        assert_eq!(mark(&c, "s1", "fact"), "a\nb");
        assert_eq!(mark(&c, "s2", "fact"), "");
    }

    #[test]
    fn alt_skips_null_and_false_and_max_by_takes_the_last_of_the_greatest() {
        let (f, zero) = (Value::Bool(false), Value::Num(0.0));
        assert_eq!(alt(&[&Value::Null, &f, &zero]), &zero);
        assert_eq!(alt(&[&f]), &Value::Null);
        let (a, b, c) = (
            val(r#"{"k":2,"id":"a"}"#),
            val(r#"{"k":2,"id":"b"}"#),
            val(r#"{"k":1,"id":"c"}"#),
        );
        assert_eq!(max_by(&[&a, &b, &c], "k"), Some(&b));
        assert_eq!(max_by(&[], "k"), None);
    }

    const LATE: &str = r#""overdue":{"phase":"P2","name":"build","age_min":90,"expected_min":30,"escalate_min":60}"#;

    #[test]
    fn an_overdue_phase_is_nudged_once_then_escalated_once() {
        let (_d, c) = on_ledger("checks-overdue");
        let d = doc(&format!(
            r#"{{"sessions":[{{"target":"hub:a","pane":"%1","session_id":"s1","bucket":"WORKING",{LATE}}}]}}"#
        ));
        let line = "hub:a [%1] P2 'build' open 90m, expected 30m (-)";
        let marked = |text: &str| {
            std::fs::write(c.ledger.join("s1"), text).unwrap();
            overdue_due(&c, &d)
        };
        let ago = |min: i64| fleet_base::clock::utc_z(sys::now() - min * 60);
        assert_eq!(
            overdue_due(&c, &d),
            [format!(
                "overdue: {line}; then: fleet-sessions mark s1 \"overdue P2\""
            )]
        );
        assert_eq!(
            marked("fact: overdue P1\n").len(),
            1,
            "another phase's nudge does not count"
        );
        assert!(marked(&format!("fact: overdue P2\nat: {}\n", ago(50))).is_empty());
        assert_eq!(
            marked(&format!("fact: overdue P2\nat: {}\n", ago(61))),
            [format!("escalate overdue: {line}, nudged and not moved; then: fleet-sessions escalate s1 \"overdue P2\"")]
        );
        assert!(marked("escalated: overdue P2\n").is_empty());
    }

    #[test]
    fn a_workers_overdue_line_goes_through_say() {
        let (_d, c) = on_ledger("checks-overdue-worker");
        let d = doc(&format!(
            r#"{{"sessions":[{{"target":"asus@hub/x:1","pane":"%4","host":"asus","session_id":"s2","bucket":"WORKING",{LATE}}}]}}"#
        ));
        let out = overdue_due(&c, &d);
        assert_eq!(out.len(), 1);
        assert!(
            out[0].ends_with(
                "; then: fleet-shepherd say asus@hub/%4 --fact \"overdue P2\" \"<the nudge>\""
            ),
            "{}",
            out[0]
        );
    }

    #[test]
    fn overdue_is_for_a_row_that_can_take_a_nudge() {
        let row = |rest: &str| overdue_row(&val(&format!("{{{LATE},{rest}}}")));
        assert!(row(r#""bucket":"WORKING""#));
        assert!(row(r#""bucket":"NEEDS","reason":"asked, carrying on""#));
        assert!(!row(r#""bucket":"NEEDS","reason":"1 pending ask""#));
        assert!(!row(r#""bucket":"STALLED","reason":"carrying on""#));
        assert!(!row(r#""bucket":"WORKING","activity":"busy""#));
        assert!(!row(r#""bucket":"WORKING","labels":["stay"]"#));
        assert!(!overdue_row(&val(r#"{"bucket":"WORKING"}"#)));
    }

    #[test]
    fn an_unreadable_source_says_no_phase_is_checked() {
        let (_d, c) = on_ledger("checks-unread");
        let d = doc(&format!(
            r#"{{"unreadable":["gh","fleet-bench eta","overdue verdicts"],"sessions":[{{"target":"a","session_id":"s","bucket":"WORKING",{LATE}}}]}}"#
        ));
        assert_eq!(
            overdue_due(&c, &d),
            ["overdue: fleet-bench eta and overdue verdicts unreadable, so no phase is checked for overdue"]
        );
        assert_eq!(overdue_unread(&doc(r#"{"unreadable":["gh"]}"#)), None);
    }

    #[test]
    fn a_landing_wait_is_one_line_a_project_naming_its_longest() {
        let (_d, c) = on_ledger("checks-landing");
        let d = doc(r#"{"sessions":[
            {"target":"hub:a","bucket":"WORKING","project":"p","wait_min":120,"pr":5},
            {"target":"hub:b","bucket":"WORKING","project":"x","wait_project":"p","wait_min":130,"wait_repo":"o/r","wait_pr":7},
            {"target":"hub:c","bucket":"PARKED","project":"p","wait_min":900},
            {"target":"hub:d","bucket":"WORKING","project":"p","wait_min":900,"labels":["stay"]},
            {"target":"hub:e","bucket":"WORKING","project":"q","wait_min":119},
            {"target":"hub:f","bucket":"WORKING","wait_min":200},
            {"target":"hub:g","bucket":"WORKING","project":"p"}]}"#);
        let out = landing_due(&c, &d);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].starts_with(
            "landing: - longest wait hub:f 200m, 1 waiting their landing turn; then: "
        ));
        assert!(out[1].starts_with(
            "landing: p longest wait hub:b PR o/r#7 130m, 2 waiting their landing turn; then: "
        ));
    }

    #[test]
    fn a_landing_line_names_the_most_it_knows_of_the_pr() {
        let pr = |t: &str| landing_pr(&val(t));
        assert_eq!(pr(r#"{"wait_repo":"o/r","wait_pr":7,"pr":5}"#), " PR o/r#7");
        assert_eq!(pr(r#"{"wait_repo":"o/r","pr":5}"#), " gate in o/r");
        assert_eq!(pr(r#"{"wait_pr":7,"pr":5}"#), " PR #7");
        assert_eq!(pr(r#"{"pr":5}"#), " PR #5");
        assert_eq!(pr(r#"{"pr":"-"}"#), "");
        assert_eq!(pr("{}"), "");
    }

    #[test]
    fn the_team_budget_is_an_account_and_no_pick_is_none() {
        let room = val(
            r#"{"accounts":[{"name":"a","room":{"capped":true}},{"name":"b","room":{"capped":false}}],
            "sources":[{"kind":"litellm-team","room":{"capped":true}}],"pick":"b"}"#,
        );
        assert_eq!(
            capped_of(&room),
            (
                vec!["a".to_string(), "gateway".to_string()],
                "b".to_string()
            )
        );
        let open = val(
            r#"{"sources":[{"kind":"litellm-team","room":{}},{"kind":"other","room":{"capped":true}}]}"#,
        );
        assert_eq!(capped_of(&open), (Vec::new(), String::new()));
    }

    #[test]
    fn a_capped_accounts_sessions_move_or_wait_for_the_human() {
        let d = doc(r#"{"sessions":[
            {"target":"hub:a","pane":"%1","account":"x","activity":"idle"},
            {"target":"hub:b","account":"x","activity":"waiting"},
            {"target":"hub:c","account":"x","activity":"busy"},
            {"target":"hub:d","account":"x","activity":"idle","labels":["stay"]},
            {"target":"hub:e","account":"y","activity":"idle"},
            {"target":"hub:f","account":"z","activity":"busy"}]}"#);
        let capped = ["x".to_string(), "z".to_string()];
        let dialog = "limit: hub:b on x, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it";
        assert_eq!(
            account_lines(&d, &capped, "y"),
            [
                "limit: hub:a [%1] idle on x, out of usage; then: claude-acct move hub:a --to y",
                dialog
            ]
        );
        assert_eq!(
            account_lines(&d, &capped, ""),
            [
                dialog,
                "limit: x is out of usage and no account has room; then: tell the human once (3 live on it), and fleet-shepherd skip it"
            ]
        );
    }

    #[test]
    fn a_pane_stopped_on_a_limit_is_named_unless_the_human_has_it() {
        let (_d, c) = on_ledger("checks-panes");
        let stop = Some("You hit your weekly limit\n\n1\n2\n3\n4\n5\n");
        let lines = |row: &str, pick: &str, screen: Option<&str>| {
            let d = doc(&format!(r#"{{"sessions":[{{"target":"hub:a",{row}}}]}}"#));
            limit_panes(&c, &d, &["x".to_string()], pick, |_, _, _| {
                screen.map(str::to_string)
            })
        };
        let base = r#""pane":"%1","account":"y","idle_min":5"#;
        let named = ["limit: hub:a [%1] stopped on the usage limit"];
        assert_eq!(lines(base, "", stop), named);
        assert_eq!(
            lines(r#""pane":"%1","account":"y","idle_min":"5""#, "", stop),
            named
        );
        assert!(lines(base, "", None).is_empty(), "no screen, no line");
        assert!(
            lines(base, "", Some("weekly limit\n1\n2\n3\n4\n5\n6\n")).is_empty(),
            "above the last six lines"
        );
        assert!(lines(base, "", Some("all well\n")).is_empty());
        for off in [
            r#""pane":"%1","account":"y","idle_min":4"#,
            r#""pane":"%1","account":"x","idle_min":5"#,
            r#""account":"y","idle_min":5"#,
            r#""pane":"%1","idle_min":5,"labels":["stay"]"#,
            r#""pane":"%1","idle_min":5,"escalated":true"#,
            r#""pane":"%1","idle_min":5,"bucket":"NEEDS","reason":"1 pending ask""#,
        ] {
            assert!(lines(off, "", stop).is_empty(), "{off}");
        }
        let gateway = r#""pane":"%1","account":"gateway","idle_min":5"#;
        let budget = Some("Budget has been exceeded\n");
        assert!(
            lines(base, "", budget).is_empty(),
            "a gateway stop only on the gateway"
        );
        assert_eq!(lines(gateway, "", budget), named);
        assert_eq!(
            lines(gateway, "b", budget),
            ["limit: hub:a [%1] stopped on its gateway budget; then: claude-acct move hub:a --to b"]
        );
    }

    #[test]
    fn a_process_is_blocked_when_two_samples_hold_it() {
        let (_d, c) = on_ledger("checks-blocked");
        assert!(blocked_due(&c).is_empty());
        let (now, prev) = (c.ledger.join(".blocked"), c.ledger.join(".blocked.prev"));
        let row = |pid: &str| format!("{pid}\t3\tx\tnvim\thub\ts1\tname\ty\t/mnt/share\n");
        std::fs::write(&now, row("10") + &row("11")).unwrap();
        assert!(blocked_due(&c).is_empty(), "one sample is no walk");
        std::fs::write(&prev, row("11")).unwrap();
        let at = std::time::SystemTime::now();
        let stamp = |p: &std::path::Path, t| {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        stamp(&now, at);
        stamp(&prev, at - std::time::Duration::from_secs(600));
        assert_eq!(
            blocked_due(&c),
            ["blocked: pid 11 nvim, 3 threads on I/O at two samples 10m apart, hub session s1 (name), open /mnt/share"]
        );
    }

    #[test]
    fn a_finding_is_due_once_counted_twice_in_its_episode_unless_it_is_a_report() {
        let found = |class: &str, epoch: i64, cost: &str| {
            finding(&val(&format!(
                r#"{{"decision_class":"{class}","epoch":{epoch},"episode":5,"rule":"gh/rate","scope":"all","fact":"f1","conclusion":"over"{cost}}}"#
            )))
        };
        let due = |text: &str| {
            Some((
                "finding-gh-rate-all".to_string(),
                "f1 act".to_string(),
                text.to_string(),
            ))
        };
        assert_eq!(found("act", 6, ""), due("act: gh/rate all: over"));
        assert_eq!(
            found("act", 6, r#","cost":"2h""#),
            due("act: gh/rate all: over (2h)")
        );
        assert_eq!(found("act", 5, ""), None);
        assert_eq!(found("report", 6, ""), None);
    }
}
