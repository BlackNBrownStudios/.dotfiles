//! The start and queue.sh's depth 1 that read an item or a row (plan P216): the harness a start
//! runs, the units it holds, the restart of a started row, the lane record of a pick, the session
//! item a failed job files, a doc+ask row's brief, and why a pick round stopped. The tmux, ssh and
//! agent-queue writes around them stay bash.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table); an item op reads the item on stdin:
//! start-opens [--harness H --origin O]   `<harness>\x1f<origin>` a start of the item records, each the caller's word, else its default (startfresh.rs)
//! item-units                             the run units the item's start holds: 2 for heavy, else 1 (queue.sh, hosts.sh)
//! pick-stop --why W --started N [--unrouted 1 --no-room T --full 1 --falls 1]   `<act>\x1f<why>` of a round no pick could add to; stdin the NO_ROUTE entries (queue.sh pick_stop)
//! no-route-list                          the NO_ROUTE entries on stdin as one clause, the first three and a count of the rest (queue.sh)

use super::op::{text_out, Ops};
use super::start::handoff_line;
use super::{key_text, shell_text};
use fleet_base::call::{emit, need, Call};
use fleet_base::json::{self, Value};
use fleet_store::store::caller::Caller;

/// The handoff line of a start on a parked PR, only when the handoff was agent-land's (`awaiting:`,
/// agent-queue handoff --await): a fix or land brief reads it after the comments. A plain handoff's
/// note is not a lander's or a fix-ci session's plan, and `handoff:` outlives the run it was written for.
pub(crate) fn awaiting_line(it: &Value) -> Option<String> {
    // A PR its merge queue dropped reads green, so "re-run the landing" is the one thing its fix session must not do.
    let dropped =
        key_text(it, "pr_owner") == "fix" && key_text(it, "fix_tries").ends_with(" queue");
    if key_text(it, "awaiting").is_empty() || dropped {
        None
    } else {
        handoff_line(it)
    }
}

/// The `origin:` a start records when its caller names none: `hand` only for the human, since it lends
/// the session their trust (agent-core caller.rs). An agent's own start, or one whose caller cannot be
/// read, is a `run`.
pub(super) fn start_origin(caller: &Caller) -> &'static str {
    if caller.human() {
        "hand"
    } else {
        "run"
    }
}

/// The harness a start with no --harness runs (a hand start, or a run pass that routed the item to
/// claude): its agent when that is a pin (core.sh item_pinned: neither claude nor claude-cloud, nor
/// the harness a route recorded), else claude. One a routed start recorded is no pin (ar-5957
/// failed 5 passes in a row relaunching the trainee its ladder had spent, ar-5747). The harness the
/// item's worker names (stage_worker.rs) comes first: it is laid only on an item with no pin.
pub fn start_harness(it: &Value) -> String {
    let worker = super::stage_worker::harness(it);
    if !worker.is_empty() {
        return worker;
    }
    let claude = Value::Str("claude".into());
    let agent = it.or("agent", &claude);
    let routed = it.or("routed", &Value::Null);
    let routed = if routed.truthy() {
        routed.clone()
    } else {
        Value::Str(String::new())
    };
    let pinned =
        *agent != claude && *agent != Value::Str("claude-cloud".into()) && *agent != routed;
    if pinned {
        shell_text(it.at("agent"))
    } else {
        "claude".to_string()
    }
}

/// The run units a start of the item holds (pace.sh weight_units of its weight): heavy is 2, any
/// other weight or none 1.
pub fn item_units(it: &Value) -> u32 {
    if key_text(it, "weight") == "heavy" {
        2
    } else {
        1
    }
}

/// How a started row's own item (slug `id`) stands for a fresh start of the row: Ok(`<id>
/// <status>`) when it closed cancelled or failed and no live item works the row, or closed ok with
/// no PR on a repeat start; else Err(why), naming the live item to start or the state that bars a
/// second item. `active` is None when the queue could not be read: read as empty, it would file a
/// second item beside a live one.
pub fn row_restart(
    project: &str,
    id: &str,
    it: &Value,
    active: Option<&[Value]>,
    repeat: bool,
) -> Result<String, String> {
    let state = match it.at("state") {
        Value::Str(s) => s.clone(),
        _ => String::new(),
    };
    let status = key_text(it, "status");
    let st = if status.is_empty() {
        state
    } else {
        format!("{state} {status}")
    };
    let Some(active) = active else {
        return Err(format!("row {id} is started and its queue item {id} is {st}, but the queue could not be read to see what works the row"));
    };
    let row = Value::Str(format!("{project}:{id}"));
    let slug = Value::Str(id.to_string());
    let live: Vec<String> = active
        .iter()
        .filter(|a| matches!(a, Value::Obj(_)) && *a.at("row") == row && *a.at("slug") != slug)
        .map(|a| shell_text(a.at("slug")))
        .collect();
    if !live.is_empty() {
        let live = live.join(" ");
        return Err(format!("row {id} is started, its queue item {id} is {st}, and queue item {live} works it: fleet-dispatch start --item {live}"));
    }
    let barred = || {
        format!("row {id} is started and its queue item {id} is {st}, so no fresh item is filed")
    };
    match st.as_str() {
        "done cancelled" | "done failed" => Ok(format!("{id} {}", &st[5..])),
        "done ok" if repeat && key_text(it, "pr").is_empty() => Ok(format!("{id} ok")),
        _ => Err(barred()),
    }
}

/// The lane record of a start's pick (lanepick.rs).
#[derive(Debug, PartialEq)]
pub struct LaneRoute {
    pub lane: String,
    pub by: String,
    pub picked: String,
    pub class: String,
}

/// A pick's record: its lane, by (rule when it names none), the picked model (its `model`, else
/// `dispatch_model`) and the verdict's class. `over` (lane, by, model) lays a trainee or eval record
/// over the verdict, which then gives only its class. None with no verdict and nothing laid over it.
pub(crate) fn lane_route(verdict: &Value, over: Option<(&str, &str, &str)>) -> Option<LaneRoute> {
    let class = key_text(verdict, "class");
    let (lane, by, picked) = match over {
        Some((l, b, m)) => (l.to_string(), b.to_string(), m.to_string()),
        None if *verdict == Value::Null => return None,
        None => {
            let picked = verdict.or("model", verdict.at("dispatch_model"));
            let by = verdict.or("by", &Value::Null);
            let by = if by.truthy() {
                shell_text(by)
            } else {
                "rule".into()
            };
            (shell_text(verdict.at("lane")), by, shell_text(picked))
        }
    };
    Some(LaneRoute {
        lane,
        by,
        picked,
        class,
    })
}

/// What a failed job's session item is filed with (jobs.rs); the slug is the job's own.
pub struct JobFix {
    pub project: String,
    pub priority: String,
    pub slug: String,
    pub tags: String,
    pub task: String,
}

/// The session item a failed job files (JOB_FAIL=session): its project, priority (high when it
/// has none), slug and tags less at: (that hold was the job's), and the task: the job's own under
/// [`failed_title`], why it is the session's, and the run's last output when any.
pub(crate) fn job_fail_item(it: &Value, runner: &str, ended: &str, output: &str) -> JobFix {
    let slug = shell_text(it.at("slug"));
    let tags = match it.or("tags", &Value::Null) {
        Value::Str(t) => t
            .split(' ')
            .filter(|t| !t.is_empty() && !fleet_store::queue::gatetag::is_time(t))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let priority = it.or("priority", &Value::Null);
    let priority = if priority.truthy() {
        shell_text(priority)
    } else {
        "high".into()
    };
    let own = key_text(it, "task");
    let (title, rest) = own.split_at(own.find('\n').unwrap_or(own.len()));
    let mut task = format!("{}{rest}\n\nIts job item {slug} (runner {runner}) ended {ended}, so it is yours: find why, fix it, run the step and prove what it changed.", failed_title(title, &slug));
    if !output.is_empty() {
        task += &format!(
            "\nThe run's output, last 40 lines:\n{}",
            drop_diff_lines(output)
        );
    }
    JobFix {
        project: shell_text(it.at("project")),
        priority,
        slug,
        tags,
        task,
    }
}

/// The job's title with its slug ahead of the words, after the `type(area): ` when it has one. Why: the
/// board cuts a row's title to 80 characters, so the after-merge jobs of two merges, whose titles differ
/// only in the PR at their end, got one title: while the first one's -fix ran, the second's joined its
/// row and was refused, and its apply had no owner (home-config#2952, ar-13421).
fn failed_title(title: &str, slug: &str) -> String {
    match title.split_once(": ") {
        Some((kind, words)) if !kind.contains(' ') => format!("{kind}: {slug} failed: {words}"),
        _ => format!("{slug} failed: {title}"),
    }
}

/// A line with its leading color codes (CSI sequences) cut; None when one is cut short, so the
/// caller treats the line as unreadable.
fn uncolored(line: &str) -> Option<&str> {
    let mut l = line;
    while let Some(rest) = l.strip_prefix("\x1b[") {
        let params = rest
            .bytes()
            .take_while(|b| (0x20..=0x3f).contains(b))
            .count();
        match rest.as_bytes().get(params) {
            Some(0x40..=0x7e) => l = &rest[params + 1..],
            _ => return None,
        }
    }
    (!l.contains('\x1b')).then_some(l)
}

/// The output less every line that can quote a changed file: inside a diff block (from a
/// `--- `/`+++ ` header pair or an `@@` hunk line to the first line that is not diff syntax) every
/// body line, context included; outside one every line starting + or -; and any line whose color
/// codes do not parse. Headers and hunk lines stay, and one line in place of the first dropped says
/// how many went. Why: an after-merge --check --diff prints a templated secret on a diff line or as
/// context beside one, and the -fix task is filed on the queue and read by a session; a templated
/// password has no shape a pattern scrub could match, so the whole line goes (ar-10715).
fn drop_diff_lines(output: &str) -> String {
    let lines: Vec<Option<&str>> = output.split('\n').map(uncolored).collect();
    let header = |i: usize| {
        let (cur, next) = (lines[i], lines.get(i + 1).copied().flatten());
        let pair = |a: Option<&str>, b: Option<&str>| {
            a.is_some_and(|a| a.starts_with("--- ")) && b.is_some_and(|b| b.starts_with("+++ "))
        };
        pair(cur, next) || (i > 0 && pair(lines[i - 1], cur))
    };
    let (mut in_diff, mut kept, mut dropped, mut first) = (false, Vec::new(), 0, None);
    for (i, (raw, line)) in output.split('\n').zip(&lines).enumerate() {
        let drop = match line {
            None => true,
            Some(_) if header(i) => {
                in_diff = true;
                false
            }
            Some(l) if l.starts_with("@@") => {
                in_diff = true;
                false
            }
            Some(l) if in_diff && (l.is_empty() || l.starts_with([' ', '+', '-', '\\'])) => true,
            Some(l) => {
                in_diff = false;
                l.starts_with(['+', '-'])
            }
        };
        if drop {
            dropped += 1;
            first.get_or_insert(kept.len());
        } else {
            kept.push(raw.to_string());
        }
    }
    if let Some(at) = first {
        kept.insert(at, format!("[{dropped} diff lines dropped: a --diff can print a templated secret; re-run the step's check where it runs to read them]"));
    }
    kept.join("\n")
}

/// A doc+ask row's brief (kinds.json `exit: doc+ask`): it ends on a doc and an ask, never a PR.
pub struct DocAsk<'a> {
    pub slug: &'a str,
    pub kind: &'a str,
    pub project: &'a str,
    pub profile: &'a str,
    pub lane: &'a str,
    pub key: &'a str,
    /// The project's summary.md path (`notes projects`), whose dir holds the docs/ dir; empty for none.
    pub summary: &'a str,
}

pub(crate) fn doc_ask_brief(d: &DocAsk) -> Vec<String> {
    let docs = if d.summary.is_empty() {
        "the docs/ dir beside the project summary.md".to_string()
    } else {
        let dir = d.summary.rsplit_once('/').map_or(d.summary, |(dir, _)| dir);
        format!("{dir}/docs")
    };
    let (slug, key, project) = (d.slug, d.key, d.project);
    let flag = if matches!(d.lane, "" | "agent") {
        " --owner agent"
    } else {
        ""
    };
    let pf = if d.profile.is_empty() {
        String::new()
    } else {
        format!(" --profile {}", d.profile)
    };
    let from = if key.is_empty() {
        String::new()
    } else {
        format!(", promoted from the board row \"{key}\"")
    };
    let close = if key.is_empty() {
        String::new()
    } else {
        format!("; notes{pf} ptask {project}{flag} done \"{key}\" --proof doc:<doc path>")
    };
    vec![
        format!("This is agent-queue item {slug}{from}, a {} row: it ends on a doc and an ask, never a PR, a merge or a publish.", d.kind),
        format!("Write the doc under {docs}, then file one agent-ask post for the decision it leads to, with --options, --recommend and a --context that names the doc."),
        format!("Then, in the same turn: agent-queue set {slug} report=<doc path> ask=<ask id>{close}; agent-queue move {slug} done --status ok; then /wind-down auto."),
        "That ask is the deliverable, not a wait: once the item holds both, the shepherd reads this session as done.".to_string(),
    ]
}

/// The items no source with room took (NO_ROUTE) as one clause: the first three and a count of the rest.
pub fn no_route_list(entries: &[&str]) -> String {
    let mut parts: Vec<String> = entries.iter().take(3).map(|e| e.to_string()).collect();
    if entries.len() > 3 {
        parts.push(format!("{} more", entries.len() - 3));
    }
    parts.join(", ")
}

/// What a pick round that started nothing more does with why (PICK_WHY): `say` it, settle the pass
/// `noop`, hold it as a `checkout` cmd_run goes on past, or settle it `held` (held_settle).
#[derive(Debug, PartialEq)]
pub enum Stop {
    Say,
    Noop,
    Checkout,
    Held,
}

/// pick_stop's facts: the pick's why, the items no source took (NO_ROUTE), and the round's state.
pub struct PickStop<'a> {
    pub why: &'a str,
    /// This start_items call left an item unrouted (unrouted=1), so its NO_ROUTE leads the reason.
    pub unrouted: bool,
    pub no_room: &'a str,
    pub no_route: &'a [&'a str],
    pub started: i64,
    /// Every item is too heavy for the units left (PICK_FULL): a full fleet, not a block.
    pub full: bool,
    /// cmd_run goes on to the board (HELD_FALLS_THROUGH) and settles the pass there.
    pub falls: bool,
}

/// Why a round no pick could add to stopped, and what the pass does with it. An item no source
/// with room took never reaches pick_item, so when this call left one the reason leads with them and
/// the pass is held, as start_items settles one that held only those. A full fleet stays NOOP even so,
/// since fleet-liveness reads BLOCKED as a stall. No checkout here holds by design: cmd_run goes on
/// to the board for another project's row, and a pass that starts none is NOOP. Why: from 17:07 to
/// 22:35 on 2026-12-18 about 94 claude-only items waited on account room while every pass read a
/// green NOOP naming one item with no checkout here (ar-4554).
pub fn pick_stop(p: &PickStop) -> (Stop, String) {
    let why = if p.unrouted {
        let room = if p.no_room.is_empty() {
            String::new()
        } else {
            format!("{}, so ", p.no_room)
        };
        format!(
            "{room}no source with room takes {}; and {}",
            no_route_list(p.no_route),
            p.why
        )
    } else {
        p.why.to_string()
    };
    let act = if p.started > 0 {
        Stop::Say
    } else if p.full {
        Stop::Noop
    } else if why == p.why && p.why.starts_with("no checkout here") {
        if p.falls {
            Stop::Checkout
        } else {
            Stop::Noop
        }
    } else {
        Stop::Held
    };
    (act, why)
}

/// The lines on stdin, the empty ones dropped: `printf '%s\n' "${arr[@]}"` of an empty array is one.
fn stdin_lines(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.is_empty()).collect()
}

fn on(c: &Call, flag: &str) -> bool {
    c.flag(flag) == Some("1")
}

fn pick_stop_op(c: &Call) -> Result<i32, String> {
    let text = c.stdin_text()?;
    let no_route = stdin_lines(&text);
    let started = need(c, "--started")?;
    let p = PickStop {
        why: need(c, "--why")?,
        unrouted: on(c, "--unrouted"),
        no_room: c.flag("--no-room").unwrap_or(""),
        no_route: &no_route,
        started: started
            .parse()
            .map_err(|_| format!("pick-stop: --started {started} is not a whole number"))?,
        full: on(c, "--full"),
        falls: on(c, "--falls"),
    };
    let (act, why) = pick_stop(&p);
    let act = match act {
        Stop::Say => "say",
        Stop::Noop => "noop",
        Stop::Checkout => "checkout",
        Stop::Held => "held",
    };
    emit(format!("{act}\x1f{why}"));
    Ok(0)
}

pub(crate) const OPS: &Ops = &[
    ("start-opens", &["--harness", "--origin"], 0, |c| {
        // jq -e read a text that is no JSON as no pin
        let it = json::parse(c.stdin_text()?.trim()).unwrap_or(Value::Null);
        let said = |k: &str| c.flag(k).filter(|v| !v.is_empty()).map(String::from);
        let harness = said("--harness").unwrap_or_else(|| start_harness(&it));
        let origin = said("--origin").unwrap_or_else(|| start_origin(&Caller::load()).into());
        emit(format!("{harness}\x1f{origin}"));
        Ok(0)
    }),
    ("item-units", &[], 0, |c| {
        // jq read a text that is no JSON as no weight: one unit, never none
        let it = json::parse(c.stdin_text()?.trim()).unwrap_or(Value::Null);
        emit(item_units(&it).to_string());
        Ok(0)
    }),
    (
        "pick-stop",
        &[
            "--why",
            "--started",
            "--unrouted",
            "--no-room",
            "--full",
            "--falls",
        ],
        0,
        pick_stop_op,
    ),
    ("no-route-list", &[], 0, |c| {
        let text = c.stdin_text()?;
        Ok(text_out(&no_route_list(&stdin_lines(&text))))
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn awaiting_line_is_the_handoff_line_only_of_an_item_that_awaits() {
        let aw = awaiting_line(&v(r#"{"handoff":"/n.md","awaiting":"o/r#5"}"#)).unwrap();
        assert!(aw.starts_with("An earlier run of this item left o/r#5 to its checks"));
        // NEGATIVE CONTROL: a plain handoff, or an await with no handoff note, gives none
        assert_eq!(awaiting_line(&v(r#"{"handoff":"/n.md"}"#)), None);
        let dropped =
            r#"{"handoff":"/n.md","awaiting":"o/r#5","pr_owner":"fix","fix_tries":"1 abc queue"}"#;
        assert_eq!(awaiting_line(&v(dropped)), None);
        assert_eq!(awaiting_line(&v(r#"{"awaiting":"o/r#5"}"#)), None);
    }

    #[test]
    fn a_start_is_a_hand_one_only_when_the_human_ran_it() {
        let of = |c: &str| start_origin(&Caller::parse(c));
        assert_eq!(of(r#"{"kind":"human"}"#), "hand");
        for c in [
            r#"{"kind":"session","claude":true}"#,
            r#"{"kind":"machine"}"#,
            "",
        ] {
            assert_eq!(of(c), "run", "{c}");
        }
    }

    #[test]
    fn start_harness_is_the_pinned_agent_else_claude() {
        assert_eq!(start_harness(&v(r#"{"agent":"codex"}"#)), "codex");
        assert_eq!(
            start_harness(&v(r#"{"agent":"qwen","routed":"codex"}"#)),
            "qwen"
        );
        // NEGATIVE CONTROL: claude, claude-cloud, a routed agent and no agent all start claude
        for it in [
            r#"{"agent":"claude"}"#,
            r#"{"agent":"claude-cloud"}"#,
            r#"{"agent":"codex","routed":"codex"}"#,
            r#"{"agent":null}"#,
            "{}",
        ] {
            assert_eq!(start_harness(&v(it)), "claude", "{it}");
        }
        assert_eq!(start_harness(&Value::Null), "claude");
    }

    #[test]
    fn item_units_is_two_for_heavy_and_one_for_any_other_weight() {
        assert_eq!(item_units(&v(r#"{"weight":"heavy"}"#)), 2);
        // NEGATIVE CONTROL: light, none or another word is one unit
        assert_eq!(item_units(&v(r#"{"weight":"light"}"#)), 1);
        assert_eq!(item_units(&v("{}")), 1);
        assert_eq!(item_units(&v(r#"{"weight":"Heavy"}"#)), 1);
    }

    fn closed(st: &str, extra: &str) -> Value {
        let (state, status) = st.split_once(' ').unwrap_or((st, ""));
        v(&format!(
            r#"{{"slug":"ar-1","state":"{state}","status":"{status}"{extra}}}"#
        ))
    }

    #[test]
    fn row_restart_files_afresh_only_a_closed_failed_or_cancelled_item_no_live_item_works() {
        let none: &[Value] = &[];
        assert_eq!(
            row_restart("p", "ar-1", &closed("done failed", ""), Some(none), false).unwrap(),
            "ar-1 failed"
        );
        assert_eq!(
            row_restart(
                "p",
                "ar-1",
                &closed("done cancelled", ""),
                Some(none),
                false
            )
            .unwrap(),
            "ar-1 cancelled"
        );
        // a repeat start takes an ok item with no PR, never one with a PR
        assert_eq!(
            row_restart("p", "ar-1", &closed("done ok", ""), Some(none), true).unwrap(),
            "ar-1 ok"
        );
        let e = row_restart(
            "p",
            "ar-1",
            &closed("done ok", r#","pr":"o/r#2""#),
            Some(none),
            true,
        )
        .unwrap_err();
        assert_eq!(
            e,
            "row ar-1 is started and its queue item ar-1 is done ok, so no fresh item is filed"
        );
        // NEGATIVE CONTROL: an ok item on a first start, a running one, a live twin and an unread queue all refuse
        assert!(row_restart("p", "ar-1", &closed("done ok", ""), Some(none), false).is_err());
        let run = v(r#"{"slug":"ar-1","state":"running"}"#);
        assert_eq!(
            row_restart("p", "ar-1", &run, Some(none), true).unwrap_err(),
            "row ar-1 is started and its queue item ar-1 is running, so no fresh item is filed"
        );
        let act = [
            v(r#"{"slug":"ar-1","row":"p:ar-1"}"#),
            v(r#"{"slug":"ar-1-b","row":"p:ar-1"}"#),
            v(r#"{"slug":"x","row":"q:ar-1"}"#),
            v("7"),
        ];
        assert_eq!(
            row_restart("p", "ar-1", &closed("done failed", ""), Some(&act), false).unwrap_err(),
            "row ar-1 is started, its queue item ar-1 is done failed, and queue item ar-1-b works it: fleet-dispatch start --item ar-1-b"
        );
        assert_eq!(
            row_restart("p", "ar-1", &closed("done failed", ""), None, false).unwrap_err(),
            "row ar-1 is started and its queue item ar-1 is done failed, but the queue could not be read to see what works the row"
        );
    }

    #[test]
    fn lane_route_reads_the_verdict_or_lays_a_trainee_or_eval_record_over_it() {
        let verdict = v(r#"{"lane":"fast","by":"model","model":"sonnet","class":"docs"}"#);
        assert_eq!(
            lane_route(&verdict, None).unwrap(),
            LaneRoute {
                lane: "fast".into(),
                by: "model".into(),
                picked: "sonnet".into(),
                class: "docs".into(),
            }
        );
        let bare = v(r#"{"lane":"fast","dispatch_model":"haiku"}"#);
        assert_eq!(
            lane_route(&bare, None).unwrap(),
            LaneRoute {
                lane: "fast".into(),
                by: "rule".into(),
                picked: "haiku".into(),
                class: "".into(),
            }
        );
        // a trainee record keeps the verdict's class; an eval one has none
        assert_eq!(
            lane_route(&verdict, Some(("trainee", "rule", "qwen"))).unwrap(),
            LaneRoute {
                lane: "trainee".into(),
                by: "rule".into(),
                picked: "qwen".into(),
                class: "docs".into(),
            }
        );
        assert_eq!(
            lane_route(&Value::Null, Some(("eval", "human", "m"))).unwrap(),
            LaneRoute {
                lane: "eval".into(),
                by: "human".into(),
                picked: "m".into(),
                class: "".into(),
            }
        );
        // NEGATIVE CONTROL: no verdict and nothing laid over it logs nothing
        assert_eq!(lane_route(&Value::Null, None), None);
    }

    #[test]
    fn job_fail_item_keeps_the_job_s_task_and_tags_less_at_and_adds_its_output() {
        let it = v(
            r#"{"slug":"deploy-1","project":"web","tags":"deploy at:2026-12-01T10:00 x","task":"Run it\n"}"#,
        );
        let fix = job_fail_item(&it, "deploy-step", "failed", "line 1\nline 2");
        let head = [&fix.project, &fix.priority, &fix.slug, &fix.tags];
        assert_eq!(head, ["web", "high", "deploy-1", "deploy x"]);
        assert_eq!(fix.task, "deploy-1 failed: Run it\n\nIts job item deploy-1 (runner deploy-step) ended failed, so it is yours: find why, fix it, run the step and prove what it changed.\nThe run's output, last 40 lines:\nline 1\nline 2");
        // NEGATIVE CONTROL: no output adds no output section; its own priority is kept
        let quiet = job_fail_item(
            &v(r#"{"slug":"j","project":"p","priority":"low"}"#),
            "r",
            "with no run record",
            "",
        );
        assert_eq!((quiet.priority.as_str(), quiet.tags.as_str()), ("low", ""));
        assert!(quiet.task.starts_with("j failed: \n\nIts job item j"));
        assert!(!quiet.task.contains("last 40 lines"));
    }

    #[test]
    fn failed_jobs_whose_titles_differ_only_at_the_end_differ_in_the_board_s_80_characters() {
        let title = |n: u32| {
            let it = format!(
                r#"{{"slug":"after-merge-928dc4d-{n}-home-config","project":"home-config","task":"check(deploy): apply ansible at master to the hosts that run roles: all, by apps/ansible-runner/README.md (left by kblack0610/home-config#{n})\n\nRoles: all"}}"#
            );
            let task = job_fail_item(&v(&it), "deploy-step", "failed", "").task;
            assert!(task.contains("\n\nRoles: all\n\nIts job item"), "{task}");
            task.chars().take(80).collect::<String>()
        };
        assert!(
            title(2952).starts_with("check(deploy): after-merge-928dc4d-2952-home-config failed: ")
        );
        assert_ne!(title(2951), title(2952));
    }

    #[test]
    fn job_fail_item_drops_diff_body_lines_that_can_hold_a_templated_secret() {
        // as an after-merge ansible --check --diff prints a changed template: a secret on a changed
        // line, as context beside one, as a body line that looks like a header, behind color codes
        let output = "TASK [app : env file] ***\n--- before: /etc/app/env\n+++ after: /etc/app/env\n@@ -1,4 +1,4 @@\n DB_PASS=context-s3cret\n-DB_HOST=old\n+DB_HOST=db\n---token=removed-s3cret\n+++key=added-s3cret\n\\ No newline at end of file\n\x1b[0;32m+API_KEY=colored-s3cret\x1b[0m\n\x1b[K\x1b[0;32m+ERASED=erase-s3cret\n\x1b[1K+NO_M=nom-s3cret\nfatal: [tools]: FAILED! => changed";
        let fix = job_fail_item(
            &v(r#"{"slug":"d","project":"p"}"#),
            "deploy-step",
            "failed",
            output,
        );
        for secret in [
            "context-s3cret",
            "removed-s3cret",
            "added-s3cret",
            "colored-s3cret",
            "erase-s3cret",
            "nom-s3cret",
        ] {
            assert!(!fix.task.contains(secret), "{secret} leaked: {}", fix.task);
        }
        let tail = fix.task.split("last 40 lines:\n").nth(1).unwrap();
        assert_eq!(tail, "TASK [app : env file] ***\n--- before: /etc/app/env\n+++ after: /etc/app/env\n@@ -1,4 +1,4 @@\n[9 diff lines dropped: a --diff can print a templated secret; re-run the step's check where it runs to read them]\nfatal: [tools]: FAILED! => changed");
        // a +/- line outside any diff block (a set -x trace expands variables) goes too
        assert_eq!(drop_diff_lines("+ curl -u me:trace-s3cret\nerror: exit 2"), "[1 diff lines dropped: a --diff can print a templated secret; re-run the step's check where it runs to read them]\nerror: exit 2");
        // NEGATIVE CONTROL: output with no diff or +/- line is kept whole, with no dropped line
        let plain = "PLAY RECAP ***\n  host : ok=3 changed=1\nerror: exit 2";
        assert_eq!(drop_diff_lines(plain), plain);
    }

    #[test]
    fn doc_ask_brief_names_the_docs_dir_and_the_row_close() {
        let d = DocAsk {
            slug: "s1",
            kind: "research",
            project: "web",
            profile: "",
            lane: "agent",
            key: "ar-9",
            summary: "/lab/web/summary.md",
        };
        let b = doc_ask_brief(&d);
        assert_eq!(b.len(), 4);
        assert_eq!(b[0], "This is agent-queue item s1, promoted from the board row \"ar-9\", a research row: it ends on a doc and an ask, never a PR, a merge or a publish.");
        assert!(b[1].starts_with("Write the doc under /lab/web/docs, then"));
        assert!(b[2].contains("ask=<ask id>; notes ptask web --owner agent done \"ar-9\" --proof doc:<doc path>; agent-queue move s1"));
        let human = doc_ask_brief(&DocAsk {
            profile: "home",
            lane: "human",
            ..d
        });
        assert!(human[2].contains("; notes --profile home ptask web done \"ar-9\""));
        // NEGATIVE CONTROL: no row key and no summary name no row and the default dir
        let bare = doc_ask_brief(&DocAsk {
            key: "",
            summary: "",
            ..d
        });
        assert!(bare[0].starts_with("This is agent-queue item s1, a research row"));
        assert!(bare[1].contains("under the docs/ dir beside the project summary.md,"));
        assert!(bare[2].contains("ask=<ask id>; agent-queue move s1 done"));
    }

    #[test]
    fn no_route_list_names_three_and_counts_the_rest() {
        assert_eq!(no_route_list(&["a", "b"]), "a, b");
        assert_eq!(no_route_list(&["a", "b", "c", "d", "e"]), "a, b, c, 2 more");
        // NEGATIVE CONTROL: none is nothing, and three is no count
        assert_eq!(no_route_list(&[]), "");
        assert_eq!(no_route_list(&["a", "b", "c"]), "a, b, c");
    }

    fn stop(why: &str) -> PickStop<'_> {
        PickStop {
            why,
            unrouted: false,
            no_room: "",
            no_route: &[],
            started: 0,
            full: false,
            falls: false,
        }
    }

    // ar-4554: NO_ROUTE is the pass's, so an item an earlier start in the pass left unrouted must not
    // turn the main fill's checkout hold BLOCKED; only an item this start_items call left unrouted does.
    // (Moved from fleet_dispatch_run_part9.bats, which sourced queue.sh.)
    #[test]
    fn pick_stop_names_and_settles_only_the_items_its_own_call_left_unrouted() {
        let route = ["t1 (codex: over its pace)"];
        let why = "no checkout here for web: fix-web";
        let earlier = PickStop {
            no_route: &route,
            ..stop(why)
        };
        assert_eq!(pick_stop(&earlier), (Stop::Noop, why.to_string()));
        let own = PickStop {
            unrouted: true,
            ..earlier
        };
        assert_eq!(
            pick_stop(&own),
            (Stop::Held, "no source with room takes t1 (codex: over its pace); and no checkout here for web: fix-web".to_string())
        );
        let room = PickStop {
            no_room: "claude: no account has room",
            ..own
        };
        assert!(pick_stop(&room)
            .1
            .starts_with("claude: no account has room, so no source with room takes t1"));
    }

    #[test]
    fn pick_stop_says_after_a_start_noops_a_full_fleet_and_holds_the_rest() {
        assert_eq!(
            pick_stop(&PickStop {
                started: 1,
                ..stop("x")
            })
            .0,
            Stop::Say
        );
        assert_eq!(
            pick_stop(&PickStop {
                full: true,
                ..stop("x")
            })
            .0,
            Stop::Noop
        );
        assert_eq!(
            pick_stop(&PickStop {
                falls: true,
                ..stop("no checkout here for a")
            })
            .0,
            Stop::Checkout
        );
        // NEGATIVE CONTROL: any other why with nothing started holds the pass
        assert_eq!(pick_stop(&stop("account over its pace")).0, Stop::Held);
        assert_eq!(
            pick_stop(&PickStop {
                falls: true,
                ..stop("account over its pace")
            })
            .0,
            Stop::Held
        );
    }
}
