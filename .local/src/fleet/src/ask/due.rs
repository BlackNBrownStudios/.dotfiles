//! The due pass: judge the pending asks again, answer the armed ones whose wait is up, close what
//! no one will answer, and the hand verbs that recommend or add a line to an ask, plus the one park
//! (the human's, from agent-web). Each op
//! returns what it printed on stdout and its exit; what the bash printed on stderr goes to stderr.

use super::sys::{self, fm_drop, fm_set, Env, Opt};
use super::{
    answer, board, check, consent, delay, err, floor, judge, learn, list, prs, relay, route,
    session, Say,
};
use crate::store::set;
use crate::store::text::oneline;
use agent_core::asks::{files, Ask, Scope};
use fleet_base::{clock, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What an op printed on stdout, and its exit.
pub type Out = (String, i32);

const DAY: i64 = 86_400; // mechanism: seconds

/// The first non-empty line of `key`: what the awk readers took, which let a later line replace an
/// empty first one.
fn first<'a>(a: &'a Ask, key: &str) -> &'a str {
    a.all(key).into_iter().find(|v| !v.is_empty()).unwrap_or("")
}

/// Every ask file in `scope` with its ask, in path order.
pub(super) fn all_files(env: &Env, scope: Scope) -> Vec<(PathBuf, Ask)> {
    let mut v: Vec<(PathBuf, Ask)> = files(&env.root, scope)
        .into_iter()
        .filter_map(|f| Ask::read(&f).map(|a| (f, a)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The open asks (`ask_open_files`), in path order.
fn open_files(env: &Env) -> Vec<(PathBuf, Ask)> {
    let mut v = all_files(env, Scope::All);
    v.retain(|(_, a)| judge::open(a));
    v
}

fn drop_arm(file: &Path, more: &[&str]) {
    let mut keys = vec!["assume_at", "assume_answer"];
    keys.extend_from_slice(more);
    fm_drop(file, &keys);
}

/// The cheap tests of `check::settle` first: most asks have no check, and the settle reads the queue.
fn check_settle(env: &Env, file: &Path, ask: &Ask, keep_err: bool) -> bool {
    if ask.get("status") != "pending" || ask.get("check").is_empty() || ask.get("host").is_empty() {
        return false;
    }
    check::settle(env, file, keep_err)
}

/// Answer `id` as the judge (delivery, the board row, the resume); whether it took.
fn answer_as_judge(env: &Env, id: &str, ans: &str, keep_err: bool) -> bool {
    answer::answer(env, "judge", id, &[ans.to_string()], !keep_err) == 0
}

/// Judge the pending ask in `file` again (behind the guard when a reason is given) and act on the
/// verdict. Says the settle, `routed`, `answered <x>`, `armed <x>` or `yours`.
pub fn rejudge(env: &Env, file: &Path, guard: Option<&str>) -> String {
    let id = env.ask(file).get("id").to_string();
    let rc = match guard {
        Some(reason) => judge::guarded(env, file, reason),
        None => {
            let exe = fleet_base::checkout::own_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "agent-ask".into());
            sys::run(
                &[&exe, "store", "judge", "--", &id],
                &Opt {
                    quiet: true,
                    mute: true,
                    ..Opt::default()
                },
            )
            .code
        }
    };
    // A judge that did not run (its budget, or switched off) acts on no verdict, not even a kept one.
    if rc == env.ctx.n("EX_BUDGET", 75) as i32 {
        return "yours".into();
    }
    if let Some(settled) = route::settle_by_verdict(env, file) {
        return settled;
    }
    if route::reroute_action(env, file) {
        return "routed".into();
    }
    let cells = delay::live(env);
    let ask = env.ask(file);
    if let Some(ans) = delay::live_answer(&cells, &ask) {
        if !delay::due(env, &cells, file, &ask, &ans) {
            return format!("armed {ans}");
        }
        if answer_as_judge(env, &id, &ans, false) {
            return format!("answered {ans}");
        }
    }
    "yours".into()
}

/// Whether the pending ask `a` carries a verdict the judge answers now with no wait, yet no one
/// answered it: its post died between the verdict and the answer, or `agent-ask judge` wrote it
/// (that verb only records). An armed ask is the armed pass's.
fn left_live(cells: &delay::Live, a: &Ask) -> bool {
    a.get("status") == "pending"
        && a.get("assume_at").is_empty()
        && delay::live_answer(cells, a).is_some()
        && cells.ask_wait(a).is_some_and(|w| w <= 0)
}

/// The key `rejudge_missed` stamps on a left-live ask it judges again: one try an ask, as a timeout
/// gets one more (AGAIN), so an answer that keeps failing never costs a judge call every pass.
const LIVE_RETRIED: &str = "judge_live_retried";

/// A left-live ask `rejudge_missed` has not tried yet.
fn live_untried(cells: &delay::Live, a: &Ask) -> bool {
    a.get(LIVE_RETRIED).is_empty() && left_live(cells, a)
}

/// Judge once more one pending ask a pass that has no verdict to stand on: one whose judge call the
/// guard ended (a second timeout is not tried again), one never judged, because its call met the
/// judge's budget or the judge was off at post, and one whose verdict is live with no wait but was
/// left pending (`left_live`), once (`LIVE_RETRIED`). That last one is judged again, not answered
/// from the verdict it keeps: the verdict may predate the cell going live or a new recommendation
/// (ar-8709). Its answer is typed into the asker's pane as an armed one is, so a session in a dialog
/// keeps it for the next pass, and a guard that ends its call puts the kept verdict back. The ask
/// least recently written goes first, and one its call leaves unjudged is touched to the back, so
/// one never holds the rest. One written inside the guard plus its kill wait is skipped: its post's
/// own judge call or answer may still run, and two calls on one ask race. One ask a pass, so the
/// pass stays inside its unit's time.
pub fn rejudge_missed(env: &Env) {
    // A switched-off judge keeps the verdict it has, so the first such ask would be picked every pass.
    if env.runner_off("ask-judge") {
        return;
    }
    let ripe =
        env.now() - env.ctx.n("AGENT_ASK_JUDGE_TIMEOUT", 30) - env.ctx.n("JUDGE_KILL_WAIT", 5);
    let (timed, again) = (env.ctx.s("TIMED_OUT"), env.ctx.s("AGAIN"));
    let cells = delay::live(env);
    let now = env.now() as u64;
    let mut unjudged: Vec<(i64, PathBuf, Ask)> = open_files(env)
        .into_iter()
        .filter(|(_, a)| a.all("judge").iter().all(|j| *j == "error") || live_untried(&cells, a))
        .filter_map(|(f, a)| {
            let m = std::fs::metadata(&f).ok()?.modified().ok()?;
            let t = m.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some((t, f, a))
        })
        .collect();
    unjudged.sort_by(|x, y| (x.0, &x.1).cmp(&(y.0, &y.1)));
    for (m, f, a) in unjudged {
        if a.parked(now) {
            continue;
        }
        let (why, was_live) = (a.get("judge_reason"), live_untried(&cells, &a));
        let reason = if a.get("judge").is_empty() || was_live {
            if m >= ripe {
                continue;
            }
            // A left-live ask gets the second try's reason, so an error verdict is never tried again.
            judge::timed_out_reason(env, was_live)
        } else if why.starts_with(timed) && !why.ends_with(again) {
            judge::timed_out_reason(env, true)
        } else {
            continue;
        };
        if was_live {
            // A session in a dialog holds its ask; the next one in line may go this pass.
            if rejudge_live(env, &cells, &f, &a, &reason) {
                return;
            }
            continue;
        }
        rejudge(env, &f, Some(&reason));
        // Still no verdict (a budget stop, a judge that wrote none): the back of the line next pass.
        if env.ask(&f).get("judge").is_empty() {
            sys::run(&["touch", "--", &f.to_string_lossy()], &Opt::quiet());
        }
        return;
    }
}

/// Judge again, once, the left-live ask `a` in `file`, under the guard with `reason`, and say how it
/// ended. Its answer is typed into the asker's pane, so a session in a dialog (or one whose panel
/// row cannot be read) keeps it for the next pass: false then, with nothing called. A call the guard ends, or
/// one that writes no verdict, puts the verdict the ask kept back, so it never reads as a timeout at post.
fn rejudge_live(env: &Env, cells: &delay::Live, file: &Path, a: &Ask, reason: &str) -> bool {
    let id = a.get("id");
    if in_dialog_or_unknown(id, a.get("claude_session")) {
        return false;
    }
    let kept = judge::verdict_text(env, a);
    // An unwritten stamp would let the ask be picked, and its judge called, every pass.
    if !fm_set(file, &[(LIVE_RETRIED, &env.now_iso())]) {
        eprintln!("agent-ask: {id} held: its judge_live_retried stamp could not be written");
        return false;
    }
    let said = rejudge(env, file, Some(reason));
    let after = env.ask(file);
    let timed_out = after.get("judge") == "error" && after.get("judge_reason") == reason;
    let none = after.get("judge").is_empty();
    if (timed_out || none) && after.get("status") == "pending" {
        judge::verdict_put(env, file, &kept);
    }
    let left = if said.starts_with("answered ") {
        "answered by the judge"
    } else if timed_out {
        "left with the human: the judge call timed out, so its verdict stays as it was"
    } else if none {
        "left with the human: the judge wrote no verdict (a budget stop or a failed call), so its verdict stays as it was"
    } else if left_live(cells, &after) {
        "left with the human: the judge's answer did not take"
    } else {
        "acted on its new verdict"
    };
    eprintln!("agent-ask: {id} {said}: its live verdict was left pending, judged again and {left}");
    true
}

/// Judge every pending ask in `scope` (`--all` or a project) again and answer or arm the live ones.
/// One row a pending ask: `project id said rule reason`.
pub fn sweep(env: &Env, scope: &str) -> Out {
    let mut out = String::new();
    let scope = if scope == "--all" {
        Scope::All
    } else {
        Scope::Project(scope)
    };
    let now = env.now() as u64;
    for (f, ask) in all_files(env, scope) {
        if ask.get("status") != "pending" {
            continue;
        }
        let id = ask.get("id").to_string();
        if check_settle(env, &f, &ask, false) {
            let a = env.ask(&f);
            out += &format!(
                "{}\t{id}\tanswered check\tcheck\t{}\n",
                ask.get("project"),
                a.get("judge_reason")
            );
            continue;
        }
        if ask.parked(now) {
            continue;
        }
        let said = rejudge(env, &f, None);
        let a = env.ask(&f);
        out += &format!(
            "{}\t{id}\t{said}\t{}\t{}\n",
            a.get("project"),
            a.get("judge_rule"),
            a.get("judge_reason")
        );
    }
    (out, 0)
}

/// Fire every armed ask whose wait has passed. The verdict is read again first, and anything that
/// moved it inside the window drops the arm; a session in a dialog stays armed for the next pass.
pub fn assume_due(env: &Env) -> Out {
    let mut out = String::new();
    let now = env.now();
    for (f, a) in open_files(env) {
        if delay::has_check(&a) {
            check_settle(env, &f, &a, true);
        }
    }
    let live = delay::live(env);
    for (f, _) in open_files(env) {
        let ask = env.ask(&f);
        let armed = first(&ask, "assume_at");
        if armed.is_empty() {
            continue;
        }
        let due = clock::epoch_of(armed);
        if due.is_none_or(|d| d > now) {
            continue;
        }
        let id = ask.get("id").to_string();
        let ans = delay::live_answer(&live, &ask);
        if ans.as_deref() != Some(ask.get("assume_answer")) {
            drop_arm(&f, &[]);
            env.changed();
            eprintln!("agent-ask: {id} not assumed: its verdict moved or it took a check inside the window, so it stays with the human");
            continue;
        }
        let ans = ans.unwrap_or_default();
        // An arm whose answer could take the human's work off the queue is theirs: the next judge
        // pass holds it for them, so it never fires in between.
        if let Some(floor) = floor::human_cancel(env, &f, Some(&ans)) {
            drop_arm(&f, &[]);
            env.changed();
            eprintln!("agent-ask: {id} not assumed: it could take {floor} off the queue, work the human asked for, so it stays with the human");
            continue;
        }
        // A read that did not run cannot say the session is out of a dialog: hold the arm, never type into it.
        if in_dialog_or_unknown(&id, ask.get("claude_session")) {
            continue;
        }
        answer_as_judge(env, &id, &ans, true);
    }
    super::rowclose::settle_released(env);
    out += &expire(env, false).0;
    learn::standing_pass(env);
    // Last, so a stalled call never holds expiry.
    rejudge_missed(env);
    (out, 0)
}

/// Whether the asker's session sits in a dialog, or the panel could not say: either holds the arm.
fn in_dialog_or_unknown(id: &str, sid: &str) -> bool {
    match session::live_row(sid) {
        // agent-panel list could not be read, so the session may sit in a dialog.
        Err(session::UNSEEN) => {
            eprintln!("agent-ask: {id} not assumed yet: agent-panel list failed, so its session is unseen and may sit in a dialog");
            true
        }
        Err(_) => {
            eprintln!("agent-ask: {id} held: the workers' panel read failed, so it cannot tell a dialog from none");
            true
        }
        Ok(Some(row)) => row.in_dialog(),
        Ok(None) => false,
    }
}

/// After an override on this live answer, take its cell (`<type>@<level>`) out of the live set when
/// precision over the cell's last AGENT_ASK_LIVE_BAR live answers is under
/// AGENT_ASK_DEMOTE_PRECISION, once there are AGENT_ASK_DEMOTE_MIN of them. Pages once and files
/// one board row; both are best-effort.
pub fn demote_check(env: &Env, file: &Path) {
    let ask = env.ask(file);
    let (rule, level, id) = (ask.get("judge_rule"), ask.get("judge_level"), ask.get("id"));
    if rule.is_empty()
        || delay::never_demoted(env).iter().any(|t| t == rule)
        || delay::live(env).wait(rule, level).is_none()
    {
        return;
    }
    let (bar, min, precision) = (
        env.ctx.n("AGENT_ASK_LIVE_BAR", 30),
        env.ctx.n("AGENT_ASK_DEMOTE_MIN", 10),
        env.ctx.n("AGENT_ASK_DEMOTE_PRECISION", 85),
    );
    let (n, over) = reviewed(env, rule, level, bar);
    if n < min || (n - over) * 100 >= n * precision {
        return;
    }
    let why = format!("{over} of its last {n} live answers overridden, under {precision}%");
    demote(env, rule, level, id, &why);
}

/// The cell's reviewed live answers (kept or overridden; silence is not a review) over its last
/// `bar`: how many, and how many of them overridden.
fn reviewed(env: &Env, rule: &str, level: &str, bar: i64) -> (i64, i64) {
    // As "<answered_at> <0|1 overridden>", newest last.
    let mut rows: Vec<String> = Vec::new();
    for a in learn::all(env) {
        let ov = first(&a, "judge_override");
        let when = match first(&a, "answered_at") {
            "" => first(&a, "judge_override_at"),
            w => w,
        };
        if a.all("standing_order").is_empty()
            && !ov.is_empty()
            && ov != "none"
            && first(&a, "judge_rule") == rule
            && first(&a, "judge_level") == level
            && !when.is_empty()
        {
            rows.push(format!("{when} {}", u8::from(ov != "kept")));
        }
    }
    rows.sort();
    let window = &rows[rows.len().saturating_sub(bar.max(0) as usize)..];
    let over = window.iter().filter(|r| r.ends_with(" 1")).count() as i64;
    (window.len() as i64, over)
}

/// Take the cell out of the live set: its line in the demoted file, one page, one board row.
fn demote(env: &Env, rule: &str, level: &str, id: &str, why: &str) {
    let cell = format!("{rule}@{level}");
    let demoted = env.ctx.s("AGENT_ASK_DEMOTED");
    if let Some(dir) = Path::new(demoted).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = format!("{cell}\t{}\toverride on ask {id}: {why}\n", env.now_iso());
    {
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(demoted)
            .and_then(|mut f| f.write_all(line.as_bytes()));
    }
    let quiet = Opt {
        quiet: true,
        mute: true,
        ..Opt::default()
    };
    sys::run(
        &[
            "agent-notify",
            "-p",
            "high",
            "-t",
            "Judge demoted",
            &format!("The ask judge no longer answers {rule} asks at level {level}: {why}. A board row says how to undo it."),
        ],
        &quiet,
    );
    sys::run(
        &[
            "notes",
            "ptask",
            env.ctx.s("AGENT_ASK_JUDGE_BOARD"),
            "--owner",
            "agent",
            "add",
            &format!("check(judge): ask-judge {cell} went back to shadow after the override on ask {id} ({why}); re-promote by deleting its line in {demoted}, or lower or drop the {rule} row in DELAY_RULES in ask-judge.conf by PR #size/s"),
            "--origin",
            "agent-ask",
        ],
        &quiet,
    );
}

/// Each of `pairs` (`KEY`, default) from park.conf (`KEY=value` lines), else the environment, else
/// the default; an empty value is none.
fn park_conf(env: &Env, pairs: &[(&str, &str)]) -> Vec<String> {
    let text = std::fs::read_to_string(env.ctx.s("AGENT_ASK_PARK_CONF")).unwrap_or_default();
    let keys: Vec<&str> = pairs.iter().map(|(k, _)| *k).collect();
    let mut kv = agent_core::conf::kv(&text, &keys, &fleet_base::var("HOME"));
    pairs
        .iter()
        .map(|(k, d)| {
            let v = kv.remove(*k).unwrap_or_else(|| fleet_base::var(k));
            if v.is_empty() {
                d.to_string()
            } else {
                v
            }
        })
        .collect()
}

/// The days PARK_DAYS (`<priority>=<days>` words) gives `priority`, else its `normal` entry, else 7.
fn park_days(table: &str, priority: &str) -> String {
    let days: HashMap<&str, &str> = table
        .split_whitespace()
        .map(|kv| kv.split_once('=').unwrap_or((kv, kv)))
        .collect();
    let given = |k: &str| days.get(k).copied().filter(|v| !v.is_empty());
    given(if priority.is_empty() {
        "normal"
    } else {
        priority
    })
    .or_else(|| given("normal"))
    .unwrap_or("7")
    .to_string()
}

/// The priority of the queue item the ask holds, else of its `task:` item, else normal.
fn ask_priority(env: &Env, ask: &Ask) -> String {
    let id = ask.get("id");
    let held = env
        .queue()
        .holds
        .iter()
        .find(|(_, a, _)| a == id)
        .map(|(slug, _, _)| slug.as_str());
    let slug = held.unwrap_or(ask.get("task"));
    if slug.is_empty() {
        return "normal".into();
    }
    queue_item(env, slug)
        .and_then(|v| {
            v.get("priority")
                .and_then(|p| p.as_str().map(str::to_string))
        })
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "normal".into())
}

/// When a park ends: PARK_DAYS for the ask's priority.
fn park_end(env: &Env, ask: &Ask) -> Result<String, (String, i32)> {
    let table = park_conf(env, &[("PARK_DAYS", "")]).remove(0);
    let days = park_days(&table, &ask_priority(env, ask));
    let days = match days.parse::<u32>() {
        Ok(n) if n > 0 && days.bytes().all(|b| b.is_ascii_digit()) => i64::from(n),
        _ => {
            return Err((
                format!(
                    "park: PARK_DAYS gives '{days}', not a whole number of days ({})",
                    env.ctx.s("AGENT_ASK_PARK_CONF")
                ),
                2,
            ))
        }
    };
    Ok(clock::utc_z(env.now() + days * 86_400))
}

/// Park the pending ask `id` for its PARK_DAYS: the human's park from agent-web (`hub::park`), no
/// CLI verb; expire's idle park calls it too. The exit.
pub(crate) fn park_with(env: &Env, id: &str, say: Say) -> i32 {
    let Some(f) = env.find(id) else {
        say(format!("agent-ask: no ask '{id}'"));
        return 1;
    };
    let ask = env.ask(&f);
    if ask.get("status") != "pending" {
        say(format!(
            "agent-ask: {id} is {}; only a pending ask parks",
            ask.get("status")
        ));
        return 1;
    }
    let at = match park_end(env, &ask) {
        Ok(at) => at,
        Err((m, rc)) => {
            say(m);
            return rc;
        }
    };
    // A parked ask is out of the judge's way too: an arm would answer it while the human is away.
    // A park by hand is the human's own, so it drops expire's idle mark.
    drop_arm(&f, &["parked_by"]);
    fm_set(&f, &[("parked_until", &at), ("parked_at", &env.now_iso())]);
    env.changed();
    say(format!(
        "parked {id} until {}",
        clock::epoch_of(&at).map_or(String::new(), clock::local_day_hm)
    ));
    0
}

pub fn unpark(env: &Env, words: &[String]) -> Out {
    (String::new(), unpark_to(env, words, &mut err))
}

/// Unpark ask `words[0]`, each line said through `say`; the exit.
pub(crate) fn unpark_to(env: &Env, words: &[String], say: Say) -> i32 {
    let Some(id) = words.first().filter(|s| !s.is_empty()) else {
        say("usage: agent-ask unpark <id>".into());
        return 2;
    };
    let Some(f) = env.find(id) else {
        say(format!("agent-ask: no ask '{id}'"));
        return 1;
    };
    unpark_file(env, &f);
    say(format!("unparked {id}"));
    0
}

fn unpark_file(env: &Env, f: &Path) {
    fm_drop(f, &["parked_until", "parked_at", "parked_by"]);
    env.changed();
}

/// The one board row `text` names, `<code>-<n>` with a tracker code, as a whole word. None for no
/// row, or for two different ones.
pub(super) fn row_named(codes: &[String], text: &str) -> Option<String> {
    let mut rows = rows_named(codes, text);
    (rows.len() == 1).then(|| rows.remove(0))
}

/// The tracker codes row ids carry (`ar`, `ucp`): project-map `codes`, none when the map cannot be
/// read.
pub(super) fn project_codes() -> Vec<String> {
    project_map::cached().map_or_else(Vec::new, |r| r.codes())
}

/// Every board row `text` names (`row_named`'s words), each once, in order.
pub(super) fn rows_named(codes: &[String], text: &str) -> Vec<String> {
    let chars: Vec<char> = format!(" {text} ").chars().collect();
    let edge = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let mut found: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let lead_ok = !(chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.' | '-'));
        let hit = lead_ok
            .then(|| {
                codes.iter().find_map(|code| {
                    let rest = &chars[i + 1..];
                    let c: Vec<char> = code.chars().collect();
                    if rest.len() <= c.len() || rest[..c.len()] != c[..] || rest[c.len()] != '-' {
                        return None;
                    }
                    let digits = rest[c.len() + 1..]
                        .iter()
                        .take_while(|d| d.is_ascii_digit())
                        .count();
                    let end = i + 1 + c.len() + 1 + digits;
                    let trail = *chars.get(end)?;
                    (digits > 0 && !edge(trail)).then(|| {
                        let n: String = chars[i + 1 + c.len() + 1..end].iter().collect();
                        (format!("{code}-{n}"), end)
                    })
                })
            })
            .flatten();
        match hit {
            Some((id, end)) => {
                if !found.contains(&id) {
                    found.push(id);
                }
                i = end;
            }
            None => i += 1,
        }
    }
    found
}

/// For each board row an answered ask's question names, the newest answer the human gave on it (by
/// the human, or empty in a legacy file; never the judge, a hold or an agent): `(epoch, ask id,
/// said)`. Any answer time `date` cannot read drops the whole read, as the one `date -f` did.
fn row_answers(env: &Env, codes: &[String]) -> HashMap<String, (i64, String, String)> {
    let mut found: Vec<(String, i64, String, String)> = Vec::new();
    for (_, a) in all_files(env, Scope::All) {
        if !a.all("status").contains(&"answered") {
            continue;
        }
        let (by, at) = (a.get("answered_by"), a.get("answered_at"));
        let dated = at.len() > 4
            && at.as_bytes()[..4].iter().all(u8::is_ascii_digit)
            && at.as_bytes()[4] == b'-';
        if !(by.is_empty() || by == "human") || !dated {
            continue;
        }
        let Some(row) = row_named(codes, first(&a, "question")) else {
            continue;
        };
        let Some(epoch) = clock::epoch_of(at) else {
            return HashMap::new();
        };
        found.push((
            row,
            epoch,
            first(&a, "id").to_string(),
            first(&a, "answer").to_string(),
        ));
    }
    let mut best: HashMap<String, (i64, String, String)> = HashMap::new();
    for (row, epoch, id, said) in found {
        if epoch > best.get(&row).map_or(0, |b| b.0) {
            best.insert(row, (epoch, id, said));
        }
    }
    best
}

/// The queue item `slug` as `agent-queue show --json` prints it; None when the queue shows none.
pub(super) fn queue_item(env: &Env, slug: &str) -> Option<json::Value> {
    let r = sys::run(
        &sys::with(env.ctx.s("AGENT_ASK_QUEUE_CMD"), &["show", slug, "--json"]),
        &Opt::quiet(),
    );
    r.ok().then(|| json::parse(&r.out)).flatten()
}

/// `(finished epoch, pr)` of the queue item that works board row `row`, when it landed; None when it
/// did not. A `finished` stamp jq's `fromdateiso8601` cannot read is 0.
fn landing(env: &Env, row: &str) -> Option<(i64, String)> {
    let v = queue_item(env, row)?;
    if v.get("outcome").map(json::Value::text).as_deref() != Some("landed") {
        return None;
    }
    let fin = v.get("finished").map(json::Value::text).unwrap_or_default();
    let at = if fin.len() == 20 && fin.ends_with('Z') {
        clock::stamp_epoch(&fin).unwrap_or(0)
    } else {
        0
    };
    Some((at, v.get("pr").map(json::Value::text).unwrap_or_default()))
}

/// Whether the question says today or tonight: the word, and the epoch it is moot from, the end of
/// the day it was posted on, or `hours` after it was posted when that is later.
fn dated_due(question: &str, born: i64, hours: i64) -> Option<(String, i64)> {
    let word = dated_word(question)?;
    let due = clock::next_midnight(born)?;
    Some((word, due.max(born + hours * 3600)))
}

fn dated_word(question: &str) -> Option<String> {
    const WORDS: [&str; 7] = [
        "todays",
        "today",
        "tonights",
        "tonight",
        "this morning",
        "this afternoon",
        "this evening",
    ];
    let chars: Vec<char> = format!(" {} ", question.to_lowercase()).chars().collect();
    let plain = |c: char| !c.is_ascii_lowercase();
    for i in 0..chars.len() {
        if !plain(chars[i]) {
            continue;
        }
        for w in WORDS {
            let w: Vec<char> = w.chars().collect();
            let end = i + 1 + w.len();
            if chars.get(i + 1..end) == Some(&w[..]) && chars.get(end).is_some_and(|c| plain(*c)) {
                let word: String = w.iter().collect();
                return Some(word.strip_suffix('s').unwrap_or(&word).to_string());
            }
        }
    }
    None
}

/// Close what no one will answer, with no model, each pass from assume-due. One line an ask it acts
/// on, `<project> <id> <action> <reason>`; with `dry` it only prints them.
///   - A question that names a board row the human answered an ask on after it was posted is
///     cancelled as a duplicate of that answer, when no live session waits on it.
///   - An ask whose question names only PRs that have all merged or closed, the last after it was
///     posted, is cancelled as moot, a live session's too: that session is done waiting.
///   - An audit whose row's queue item landed after it was posted is cancelled as moot.
///   - An ask whose task row was dropped, with no hand-off and no open row gated on it, is
///     cancelled as moot, the drop's words its evidence.
///   - An ask that says today or tonight is cancelled once that day has ended and DATED_HOURS have
///     passed since it was posted, unless a live session waits on it or it has a resume of its own.
///   - An audit unreviewed after AUDIT_HOURS is cancelled: it ends as silence.
///   - An ask past IDLE_DAYS that no live session, no queue item and no open board row waits on is
///     parked, marked `parked_by: idle`; back from that park and still idle, it is cancelled.
///   - An ask the system parked (`parked_by: idle`, or `batch` on an ask parked before the batch park went) that an open board row is now gated on
///     is unparked; a hand park, which drops the mark, is left.
///
/// A parked ask is otherwise left until it is back and an ask with a check is left to check_settle, unless its
/// task row was dropped; one with a resume command of its own is never idle: the answer starts work.
pub fn expire(env: &Env, dry: bool) -> Out {
    let mut rules = match Expiry::load(env) {
        Ok(r) => r,
        Err(rc) => return (String::new(), rc),
    };
    let now = env.now();
    let mut out = String::new();
    for (f, ask) in open_files(env) {
        if ask.get("status") != "pending" {
            continue;
        }
        let parked = ask.parked(now as u64);
        let Some(born) = clock::epoch_of(ask.get("created")) else {
            continue;
        };
        let id = ask.get("id").to_string();
        if parked && rules.unpark_gated(env, &ask, &f, dry, &mut out) {
            continue;
        }
        // unheld: no queue item waits on it, read from a queue that answered. free: unheld with no
        // check, which is check_settle's. A dropped task row settles a parked ask and one with a
        // check too: no check passes and no park ends for work no one will do (aL02rA waited on a
        // tablet check after the human dropped hc-1609, ar-10072).
        let queue = env.queue();
        let unheld = queue.read && !queue.waits(&id);
        let free = unheld && ask.get("check").is_empty();
        let mut moot = if free && !parked {
            rules.moot(env, &ask, born)
        } else if unheld {
            Moot {
                dropped: rules.dropped(env, &ask),
                ..Moot::default()
            }
        } else {
            Moot::default()
        };
        if moot.session_keeps() && any_session(env, &ask) {
            moot = Moot::default();
        }
        if parked && !moot.any() {
            continue;
        }
        let Some((act, why)) = rules.action(env, &ask, moot, (born, now), free) else {
            continue;
        };
        out += &format!("{}\t{id}\t{act}\t{why}\n", ask.get("project"));
        if dry {
            continue;
        }
        if act == "park" {
            if park_with(env, &id, &mut |_| {}) == 0 {
                fm_set(&f, &[("parked_by", "idle")]);
            }
        } else {
            env.closed("cancelled", &id, &why);
        }
    }
    (out, 0)
}

/// Whether any session the ask names runs; a registry that cannot be listed cannot say none is
/// alive, so it reads as one that is.
fn any_session(env: &Env, a: &Ask) -> bool {
    env.sessions(a)
        .iter()
        .any(|s| session::alive(s).unwrap_or(true))
}

/// What makes a pending ask moot: every PR it names done (how each ended), a board row the human answered since (`row`, ask id, said), an
/// audit whose row landed (`row`, pr), the row its task works dropped (`row`, the drop's words), or
/// the day its question named passing (the word).
#[derive(Default)]
struct Moot {
    prs: Option<String>,
    row: Option<(String, String, String)>,
    landed: Option<(String, String)>,
    dropped: Option<(String, String)>,
    dated: Option<String>,
}

impl Moot {
    fn any(&self) -> bool {
        self.prs.is_some()
            || self.row.is_some()
            || self.landed.is_some()
            || self.dropped.is_some()
            || self.dated.is_some()
    }

    /// Whether a live session that waits on the ask keeps it open. Not once its PRs are all done: an
    /// idle session stays alive for days, and its question is over (ar-12903).
    fn session_keeps(&self) -> bool {
        self.any() && self.prs.is_none()
    }
}

/// expire's thresholds, and what it reads once for the whole pass.
struct Expiry {
    audit_h: i64,
    idle_d: i64,
    dated_h: i64,
    codes: Vec<String>,
    answers: HashMap<String, (i64, String, String)>,
    prs: prs::Store,
    landed_rows: HashMap<String, Option<(i64, String)>>,
    /// Each task row read this pass: the drop's words when it is dropped with no hand-off.
    dropped_rows: HashMap<String, Option<String>>,
    /// The asks an open board row is gated on, read once a pass when a drop needs it; None inside
    /// when the board could not be read.
    open_gates: Option<Option<HashSet<String>>>,
    reopen: String,
}

impl Expiry {
    /// Read the settings; the exit when one is not a whole number.
    fn load(env: &Env) -> Result<Expiry, i32> {
        let conf = park_conf(
            env,
            &[
                ("AUDIT_HOURS", "24"),
                ("IDLE_DAYS", "3"),
                ("DATED_HOURS", "12"),
            ],
        );
        let whole = |s: &str, zero: bool| {
            !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit())
                && (zero && s == "0" || !s.starts_with('0'))
        };
        if !(whole(&conf[0], false) && whole(&conf[1], false) && whole(&conf[2], true)) {
            eprintln!(
                "agent-ask expire: AUDIT_HOURS, IDLE_DAYS and DATED_HOURS are whole numbers ({})",
                env.ctx.s("AGENT_ASK_PARK_CONF")
            );
            return Err(2);
        }
        let n = |s: &String| s.parse::<i64>().unwrap_or(0);
        let codes = project_codes();
        let answers = if codes.is_empty() {
            HashMap::new()
        } else {
            row_answers(env, &codes)
        };
        Ok(Expiry {
            audit_h: n(&conf[0]),
            idle_d: n(&conf[1]),
            dated_h: n(&conf[2]),
            codes,
            answers,
            prs: prs::Store::default(),
            landed_rows: HashMap::new(),
            dropped_rows: HashMap::new(),
            open_gates: None,
            reopen: env.ctx.s("REOPEN_RESUME").to_string(),
        })
    }

    /// Why a free ask no one needs is moot, if it is.
    fn moot(&mut self, env: &Env, ask: &Ask, born: i64) -> Moot {
        let mut m = Moot::default();
        let question = ask.get("question");
        m.prs = self.prs.settled(question, ask.get("repo"), born);
        if m.prs.is_some() {
            return m;
        }
        let named = if self.codes.is_empty() {
            None
        } else {
            row_named(&self.codes, question)
        };
        let answered = named.as_ref().and_then(|r| {
            self.answers
                .get(r)
                .filter(|a| a.0 > born)
                .map(|a| (r.clone(), a.1.clone(), a.2.clone()))
        });
        if answered.is_some() {
            m.row = answered;
            return m;
        }
        let landed_rows = &mut self.landed_rows;
        let landed = named
            .as_ref()
            .filter(|_| !ask.get("audit_of").is_empty())
            .and_then(|r| {
                landed_rows
                    .entry(r.clone())
                    .or_insert_with(|| landing(env, r))
                    .clone()
                    .filter(|(at, _)| *at > born)
                    .map(|(_, pr)| (r.clone(), pr))
            });
        if landed.is_some() {
            m.landed = landed;
            return m;
        }
        m.dropped = self.dropped(env, ask);
        if m.dropped.is_none() && (ask.get("resume").is_empty() || ask.get("resume") == self.reopen)
        {
            let now = env.now();
            m.dated = dated_due(question, born, self.dated_h)
                .filter(|(_, due)| now >= *due)
                .map(|(word, _)| word);
        }
        m
    }

    /// The row the ask's task works and the drop's words, when the human or a review dropped that
    /// row, the drop handed its work to no other row, and no open row is gated on the ask: no one
    /// waits on the answer. A done row is no such proof: an asker that landed its part may still
    /// wait on the rest (one-shot's blocked mode), so only a drop counts.
    fn dropped(&mut self, env: &Env, ask: &Ask) -> Option<(String, String)> {
        if self.codes.is_empty() {
            return None;
        }
        let row = board::task_row(env, &self.codes, ask.get("task"))?;
        let (codes, notes) = (&self.codes, env.ctx.s("AGENT_ASK_NOTES_CMD"));
        let why = self
            .dropped_rows
            .entry(row.clone())
            .or_insert_with(|| board::row_dropped(notes, codes, &row))
            .clone()?;
        (!self.gated(env, ask)?).then_some((row, why))
    }

    /// Unparks an ask the system parked that an open board row is now gated on, with its line in
    /// `out`: the row waits on an answer the park hides (vsxdd9, batch-parked to 12-20 under a gated
    /// row, ar-10221). A system park carries `parked_by` (idle; batch on an old one); a hand park, the human's
    /// own, drops it and is left.
    fn unpark_gated(
        &mut self,
        env: &Env,
        ask: &Ask,
        f: &Path,
        dry: bool,
        out: &mut String,
    ) -> bool {
        if ask.get("parked_by").is_empty() || self.gated(env, ask) != Some(true) {
            return false;
        }
        *out += &format!(
            "{}\t{}\tunpark\tan open board row is gated on it, so the park would hide that row's blocker\n",
            ask.get("project"),
            ask.get("id")
        );
        if !dry {
            unpark_file(env, f);
        }
        true
    }

    /// Whether an open board row is gated on the ask; None when the board could not be read. The
    /// board is read once a pass, and only when some ask needs it.
    fn gated(&mut self, env: &Env, ask: &Ask) -> Option<bool> {
        let notes = env.ctx.s("AGENT_ASK_NOTES_CMD");
        let gates = self
            .open_gates
            .get_or_insert_with(|| board::open_gates(notes))
            .as_ref()?;
        Some(gates.contains(&ask.get("id").to_lowercase()))
    }

    /// What to do with the ask, and why: `cancel` or `park`; None to leave it. `(born, now)`.
    fn action(
        &mut self,
        env: &Env,
        ask: &Ask,
        moot: Moot,
        (born, now): (i64, i64),
        free: bool,
    ) -> Option<(&'static str, String)> {
        let age = now - born;
        if let Some(why) = moot_reason(moot, born) {
            return Some(("cancel", why));
        }
        if !ask.get("audit_of").is_empty() {
            return (age >= self.audit_h * 3600).then(|| {
                (
                    "cancel",
                    format!(
                        "expired: an audit unreviewed after {}h scores as silence",
                        self.audit_h
                    ),
                )
            });
        }
        if age < self.idle_d * DAY {
            return None;
        }
        // A resume command of its own is work the answer starts, whether or not a session waits.
        let resume = ask.get("resume");
        if !(resume.is_empty() || resume == self.reopen) || !free || any_session(env, ask) {
            return None;
        }
        // A row gated on it waits on the answer: a park would hide the row's blocker and a cancel
        // leave the row waiting on nothing. A board that cannot be read parks and closes nothing.
        if self.gated(env, ask) != Some(false) {
            return None;
        }
        Some(if ask.get("parked_by") == "idle" {
            (
                "cancel",
                format!(
                    "closed: unanswered {}d with no session waiting; post again only when a later step changes the question",
                    age / DAY
                ),
            )
        } else {
            (
                "park",
                format!("idle {}d with no session waiting", age / DAY),
            )
        })
    }
}

/// Why an ask is moot, when the PRs it names, the sheet row or the landed work it asked about already settled it.
fn moot_reason(moot: Moot, born: i64) -> Option<String> {
    if let Some(ends) = moot.prs {
        return Some(format!("moot: {ends} after this was asked"));
    }
    if let Some((r, aid, said)) = moot.row {
        return Some(format!(
            "duplicate of {aid}: the human answered \"{said}\" on row {r} after this was asked"
        ));
    }
    if let Some((r, pr)) = moot.landed {
        let pr = if pr.is_empty() {
            String::new()
        } else {
            format!(" ({pr})")
        };
        return Some(format!("moot: row {r} landed{pr} after this was asked"));
    }
    if let Some((r, why)) = moot.dropped {
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(" ({why})")
        };
        return Some(format!(
            "moot: row {r} was dropped{why}, so nothing waits on this answer"
        ));
    }
    moot.dated.map(|word| {
        format!(
            "expired: it asked about {word} on {}, which has passed",
            clock::local_day(born)
        )
    })
}

/// Set the option an ask's asker recommends, and why.
pub fn recommend(env: &Env, words: &[String]) -> Out {
    let (id, opt) = (
        words.first().map_or("", String::as_str),
        words.get(1).map_or("", String::as_str),
    );
    if id.is_empty() || opt.is_empty() {
        eprintln!("usage: agent-ask recommend <id> <option> [why...]");
        return (String::new(), 2);
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), 1);
    };
    let ask = env.ask(&f);
    if let Some(why) = consent::fixed(&ask) {
        eprintln!("agent-ask recommend: {why}");
        return (String::new(), 2);
    }
    let options = ask.get("options").to_string();
    if !format!("|{options}|").contains(&format!("|{opt}|")) {
        eprintln!("agent-ask recommend: '{opt}' is not one of '{options}'");
        return (String::new(), 2);
    }
    let why = words[2..].join(" ");
    fm_set(&f, &[("recommend", opt)]);
    // A why belongs to the option it argued for, so a new recommendation replaces or clears it.
    fm_set(&f, &[("recommend_why", &oneline(&why))]);
    // The asker changed its mind, and an `answer:` verdict would not notice at the deadline.
    let now = env.ask(&f);
    if now.get("status") == "pending" && !now.get("assume_at").is_empty() {
        drop_arm(&f, &[]);
    }
    let shown = if why.is_empty() {
        String::new()
    } else {
        format!(" ({why})")
    };
    eprintln!("recommend {id}: {opt}{shown}");
    (String::new(), 0)
}

/// Append one line to a pending ask's context, " - <text>", under the ask's lock, so a later item
/// joins an open ask. Exit 1, nothing written, when the ask is gone or not pending; 2 on a bad
/// call; 3 when the write failed.
pub fn line(env: &Env, words: &[String]) -> Out {
    let id = words.first().map_or("", String::as_str);
    let text = oneline(&words.get(1..).unwrap_or_default().join(" "));
    if id.is_empty() || id.starts_with('-') || text.is_empty() {
        eprintln!("usage: agent-ask line <id> <text...>");
        return (String::new(), 2);
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), 1);
    };
    if let Some(why) = consent::fixed(&env.ask(&f)) {
        eprintln!("agent-ask line: {why}");
        return (String::new(), 2);
    }
    let rc = set::locked(&f, false, || {
        let a = env.ask(&f);
        if a.get("status") != "pending" {
            return Ok(1);
        }
        let context = format!("{} - {text}", a.get("context"));
        let pairs = [("context".to_string(), context)];
        Ok(if set::set_fields(&f, &pairs, true).is_ok() {
            0
        } else {
            3
        })
    })
    .unwrap_or(3);
    match rc {
        0 => env.changed(),
        3 => eprintln!("agent-ask: could not write {id}; nothing added"),
        _ => eprintln!("agent-ask: {id} is not pending; nothing added"),
    }
    (String::new(), rc)
}

/// The ids in the batch file's second column.
fn batch_ids(batch: &str) -> Vec<String> {
    ids_of(&std::fs::read_to_string(batch).unwrap_or_default())
}

/// `cut -f2` of the batch text: a line with no tab prints whole.
fn ids_of(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split('\t').nth(1).unwrap_or(l))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

/// `cut -f2-` of the batch file.
fn batch_rows(batch: &str) -> String {
    rows_of(&std::fs::read_to_string(batch).unwrap_or_default())
}

/// `cut -f2-` of the batch text: a line with no tab prints whole.
fn rows_of(text: &str) -> String {
    text.lines()
        .map(|l| format!("{}\n", l.split_once('\t').map_or(l, |(_, rest)| rest)))
        .collect()
}

/// The day's batch of what is waiting on the human: the pending asks the judge could answer at
/// self, repo or fleet reach. A batch from today prints as it is; otherwise today's is cut, and an
/// ask stays in each day's batch until answered. `--take` answers each pending pick with its
/// recommendation, and no approval or ask that takes something away.
pub fn batch(env: &Env, words: &[String]) -> Out {
    let file = env.ctx.s("AGENT_ASK_BATCH");
    let today = clock::local_day(env.now());
    match words.first().map(String::as_str) {
        Some("--take") => {
            batch_take(env, file);
            return (String::new(), 0);
        }
        Some("") | None => {}
        Some(_) => {
            eprintln!("usage: agent-ask batch [--take]");
            return (String::new(), 2);
        }
    }
    let first_day = std::fs::read_to_string(file).ok().and_then(|t| {
        t.lines()
            .next()
            .map(|l| l.split('\t').next().unwrap_or("").to_string())
    });
    if first_day.as_deref() == Some(today.as_str()) {
        return (batch_rows(file), 0);
    }
    // An ask store that cannot be read lists nothing; that must not replace the batch with an empty one.
    if std::fs::read_dir(&env.root).is_err() && Path::new(file).exists() {
        eprintln!("agent-ask batch: cannot read the asks; the last batch stands");
        return (String::new(), 1);
    }
    if let Some(dir) = Path::new(file).parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return (String::new(), 1);
        }
    }
    let text = batch_cut(env, &today);
    if agent_core::files::replace(Path::new(file), text).is_err() {
        return (String::new(), 1);
    }
    eprintln!("agent-ask batch: cut today's batch");
    (batch_rows(file), 0)
}

/// Answer each pending pick of the batch with its recommendation, as the caller (the `answer`
/// verb's own guards): the human's take answers as the human, a session's as an agent.
fn batch_take(env: &Env, file: &str) {
    // The caller is one for the whole batch: read it once, at the first pick taken.
    let mut caller = None;
    for id in &batch_ids(file) {
        let Some(f) = env.find(id) else { continue };
        let a = env.ask(&f);
        if a.get("status") != "pending" {
            continue;
        }
        // Judged again since the batch was cut, it may be one the briefing no longer lists.
        let row = list::row(&a, &list::Filter::default(), env.now() as u64);
        if !row.is_some_and(|r| list::batched(&r)) {
            eprintln!("agent-ask batch: {id} left the batch since it was cut; answer it by name");
            continue;
        }
        // An approval is batched, never taken in bulk: it is answered by naming it.
        if a.get("kind") == "approval" {
            eprintln!("agent-ask batch: {id} is an approval; answer it by name");
            continue;
        }
        // Nor is a cut: what takes something away is the human's own call (hub-core `Ask::bulk_takes`).
        if a.get("judge_rule") == "takes-away" {
            eprintln!("agent-ask batch: {id} takes something away; answer it by name");
            continue;
        }
        let rec = a.get("recommend");
        if rec.is_empty() {
            eprintln!("agent-ask batch: {id} has no recommendation; left for its card");
            continue;
        }
        let c = caller.get_or_insert_with(crate::store::caller::Caller::load);
        relay::cli_as(env, c, &[id.clone(), rec.to_string()]);
    }
    eprintln!("agent-ask batch: took the recommendation on each pending pick");
}

/// How a decision sheet's question opens: fleet-dispatch writes it (`SHEET_OPTS`, `src/dispatch/sheet.rs`).
/// relay.rs reads an answer to one by it; agent_ask_standing_batch.bats fails when the two drift.
pub(crate) const SHEET_Q: &str = "Decision sheet:";

/// Today's batch rows, `<day> TAB id TAB project TAB recommend TAB question`: each pending ask the
/// judge levelled below critical, that is no audit. An approval is listed but never answered.
fn batch_cut(env: &Env, today: &str) -> String {
    let rows = list::rows(
        &env.root,
        Scope::All,
        &list::Filter {
            want: list::Want::Pending,
            ..list::Filter::default()
        },
        env.now() as u64,
    );
    let mut text = String::new();
    for r in rows {
        let c: Vec<&str> = r.split('\t').collect();
        let col = |i: usize| c.get(i - 1).copied().unwrap_or("");
        if list::batched(&r) {
            let q: String = col(6)
                .chars()
                .map(|ch| if matches!(ch, '\t' | '\n') { ' ' } else { ch })
                .take(300)
                .collect();
            text += &format!("{today}\t{}\t{}\t{}\t{q}\n", col(1), col(2), col(11));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes() -> Vec<String> {
        vec!["ar".into(), "hc".into()]
    }

    #[test]
    fn a_question_names_one_row_as_a_whole_word() {
        let named = |t: &str| row_named(&codes(), t);
        assert_eq!(named("is ar-8089 done?"), Some("ar-8089".into()));
        assert_eq!(named("(hc-820)"), Some("hc-820".into()));
        assert_eq!(named("ar-5 and ar-5 again"), Some("ar-5".into()));
        assert_eq!(named("ar-5 and ar-6"), None);
        assert_eq!(named("nothing here"), None);
        assert_eq!(named("bar-5"), None);
        assert_eq!(named("ar-5x"), None);
        assert_eq!(named("ar-5-b"), None);
        assert_eq!(named("ar-5x ar-6"), Some("ar-6".into()));
    }

    #[test]
    fn a_batch_line_with_no_tab_prints_whole_as_cut_does() {
        let text = "2026-12-09\tab1\tp\trec\tq\ntabless\n2026-12-09\t\tp\n";
        assert_eq!(ids_of(text), vec!["ab1", "tabless"]);
        assert_eq!(rows_of(text), "ab1\tp\trec\tq\ntabless\n\tp\n");
    }

    #[test]
    fn a_dated_question_names_its_word() {
        assert_eq!(dated_word("Keys for today?"), Some("today".into()));
        assert_eq!(dated_word("today's keys"), Some("today".into()));
        assert_eq!(dated_word("Ship todays build"), Some("today".into()));
        assert_eq!(dated_word("this evening, ok?"), Some("this evening".into()));
        assert_eq!(dated_word("a holiday"), None);
        assert_eq!(dated_word("todayish"), None);
    }

    #[test]
    fn a_live_wait_0_verdict_left_pending_is_picked_and_nothing_else() {
        let cell = |level: &str, wait| delay::Cell {
            rule: "t".into(),
            level: level.into(),
            wait,
        };
        let cells = delay::Live {
            delay: vec![cell("repo", 0), cell("fleet", 30)],
            ..delay::Live::default()
        };
        let ask = |extra: &str| {
            Ask::parse(&format!(
                "status: pending\njudge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\n{extra}"
            ))
        };
        assert!(left_live(&cells, &ask("")));
        assert!(live_untried(&cells, &ask("")));
        // One try an ask: once stamped, the pass leaves it with the human.
        assert!(!live_untried(
            &cells,
            &ask("judge_live_retried: 2026-12-10T10:00:00-0800\n")
        ));
        assert!(!left_live(&cells, &Ask::parse("status: pending\njudge: take-recommend\njudge_rule: t\njudge_level: fleet\nrecommend: a\n")));
        assert!(!left_live(
            &cells,
            &ask("assume_at: 2026-12-09T10:00:00-0800\n")
        ));
        assert!(!left_live(&cells, &ask("judge_human_only: true\n")));
        assert!(!left_live(&cells, &Ask::parse("status: answered\njudge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\n")));
        assert!(!left_live(
            &cells,
            &Ask::parse(
                "status: pending\njudge: human\njudge_rule: t\njudge_level: repo\nrecommend: a\n"
            )
        ));
    }

    #[test]
    fn park_days_falls_back_to_normal_then_seven() {
        assert_eq!(park_days("high=2 normal=5", "high"), "2");
        assert_eq!(park_days("high=2 normal=5", "low"), "5");
        assert_eq!(park_days("high=2", "low"), "7");
        assert_eq!(park_days("", ""), "7");
    }

    /// An env over a scratch store holding pending ask `id` in `demo`, PARK_DAYS from `conf`.
    fn park_env(s: &fleet_base::test_util::Scratch, conf: &str) -> Env {
        use fleet_base::test_util::{logging_stub, write};
        write(
            &s.0.join("asks/demo/A1.md"),
            "id: A1\nproject: demo\nstatus: pending\nquestion: go?\n",
        );
        write(
            &s.0.join("asks/demo/D1.md"),
            "id: D1\nproject: demo\nstatus: answered\nquestion: done?\n",
        );
        write(&s.0.join("park.conf"), conf);
        let (conf, queue) = (s.0.join("park.conf"), logging_stub(&s.0, 0, ""));
        Env::for_test(
            s.0.join("asks"),
            &[
                ("AGENT_ASK_PARK_CONF", conf.to_str().unwrap()),
                ("AGENT_ASK_QUEUE_CMD", &queue),
            ],
        )
    }

    #[test]
    fn park_conf_reads_the_file_then_the_environment_then_the_default() {
        let s = fleet_base::test_util::Scratch::new("park-conf");
        let env = park_env(&s, "PARK_DAYS=\"high=3 low=9\" # days\nIDLE_DAYS=\n");
        let got = park_conf(
            &env,
            &[("PARK_DAYS", ""), ("IDLE_DAYS", "3"), ("P9_NONE", "x")],
        );
        assert_eq!(got, ["high=3 low=9", "3", "x"]);
        std::fs::remove_file(s.0.join("park.conf")).unwrap();
        assert_eq!(park_conf(&env, &[("IDLE_DAYS", "3")]), ["3"]);
    }

    #[test]
    fn park_with_parks_a_pending_ask_for_its_park_days_and_refuses_the_rest() {
        let s = fleet_base::test_util::Scratch::new("park");
        let env = park_env(&s, "PARK_DAYS=\"normal=3\"\n");
        let said = |id: &str, env: &Env| {
            let mut lines = Vec::new();
            let rc = park_with(env, id, &mut |l| lines.push(l));
            (rc, lines.join("\n"))
        };
        // A park drops a judge arm: an arm would answer the ask while the human is away.
        fm_set(
            &s.0.join("asks/demo/A1.md"),
            &[
                ("assume_answer", "fix"),
                ("assume_at", "2099-01-01T00:00:00-0800"),
            ],
        );
        let (rc, _) = said("A1", &env);
        assert_eq!(rc, 0);
        let parked = Ask::parse(&std::fs::read_to_string(s.0.join("asks/demo/A1.md")).unwrap());
        assert!(parked.parked(env.now() as u64));
        assert_eq!(parked.get("status"), "pending");
        assert!(parked.get("assume_answer").is_empty() && parked.get("assume_at").is_empty());
        let days =
            (clock::epoch_of(parked.get("parked_until")).unwrap() - env.now() + DAY / 2) / DAY;
        assert_eq!(days, 3);
        let (rc, said_out) = said("D1", &env);
        assert_eq!(rc, 1);
        assert!(said_out.contains("only a pending ask parks"), "{said_out}");
        assert_eq!(said("NOPE", &env).0, 1);
        let s2 = fleet_base::test_util::Scratch::new("park-bad");
        let bad = park_env(&s2, "PARK_DAYS=\"normal=abc\"\n");
        let (rc, said_out) = said("A1", &bad);
        assert_eq!(rc, 2);
        assert!(
            said_out.contains("not a whole number of days"),
            "{said_out}"
        );
    }

    #[test]
    fn expire_withdraws_an_ask_once_every_pr_it_names_merged_or_closed_and_keeps_an_open_ones() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("expire-prs");
        let ask = |id: &str, created: &str, more: &str| {
            write(
                &s.0.join(format!("asks/demo/{id}.md")),
                &format!("id: {id}\nproject: demo\nstatus: pending\ncreated: {created}\n{more}\n"),
            )
        };
        let (before, after) = ("2026-12-30T10:00:00-0800", "2026-12-31T10:00:00-0800");
        ask("A1merged", before, "question: PR o/r#1 is green; retry it?");
        ask("A2closed", before, "question: Land r#2 past its gate?");
        ask("A3both", before, "question: #1 or #2 first?\nrepo: o/r");
        // NEGATIVE CONTROLS: an open PR, one of two open, a bare number with no repo, a question
        // asked once its PR was in, one a queue item waits on, one the human parked
        ask("B1open", before, "question: Merge o/r#3?");
        ask("B2half", before, "question: Fold o/r#3 into o/r#1?");
        ask("B3bare", before, "question: Merge #1?");
        ask("B4later", after, "question: o/r#1 is in; restart the hub?");
        ask("B5held", before, "question: Merge o/r#1 now?");
        ask(
            "B6parked",
            before,
            "question: Merge o/r#1 later?\nparked_until: 2999-01-01T00:00:00Z",
        );
        write(&s.0.join("park.conf"), "IDLE_DAYS=99999\n");
        let env = || {
            Env::for_test(
                s.0.join("asks"),
                &[
                    (
                        "AGENT_ASK_PARK_CONF",
                        s.0.join("park.conf").to_str().unwrap(),
                    ),
                    ("AGENT_ASK_QUEUE_CMD", "aq"),
                ],
            )
        };
        let rows = r#"[
            {"number":1,"state":"MERGED","merged_at":"2026-12-31T01:00:00Z","closed_at":"2026-12-31T01:00:00Z"},
            {"number":2,"state":"CLOSED","merged_at":null,"closed_at":"2026-12-31T02:00:00Z"},
            {"number":3,"state":"OPEN","merged_at":null,"closed_at":null}]"#;
        let held = "item\tB5held\tapprove\n";
        // A store that is behind answers with its rows and exit 1: nothing is withdrawn on it.
        {
            let sh = Script::new();
            sh.ok("aq ask-holds", held)
                .ok("schedules-sync repos", r#"[{"repo":"o/r"}]"#)
                .on("schedules-sync prs o/r --state all", 1, rows, "");
            assert_eq!(expire(&env(), false), (String::new(), 0));
        }
        let sh = Script::new();
        sh.ok("aq ask-holds", held)
            .ok("schedules-sync repos", r#"[{"repo":"o/r"}]"#)
            .ok("schedules-sync prs o/r --state all", rows);
        let (out, rc) = expire(&env(), false);
        assert_eq!(rc, 0);
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            [
                "demo\tA1merged\tcancel\tmoot: o/r#1 merged after this was asked",
                "demo\tA2closed\tcancel\tmoot: o/r#2 closed after this was asked",
                "demo\tA3both\tcancel\tmoot: o/r#1 merged, o/r#2 closed after this was asked",
            ]
        );
        assert_eq!(sh.count("schedules-sync prs"), 1, "one read a repo a pass");
        let status = |id: &str| {
            Ask::read(&s.0.join(format!("asks/demo/{id}.md")))
                .unwrap()
                .get("status")
                .to_string()
        };
        for id in ["A1merged", "A2closed", "A3both"] {
            assert_eq!(status(id), "cancelled", "{id}");
        }
        for id in [
            "B1open", "B2half", "B3bare", "B4later", "B5held", "B6parked",
        ] {
            assert_eq!(status(id), "pending", "{id}");
        }
    }

    #[test]
    fn a_live_session_keeps_a_moot_ask_open_unless_its_prs_are_done() {
        let dated = Moot {
            dated: Some("today".into()),
            ..Moot::default()
        };
        let prs = Moot {
            prs: Some("o/r#1 merged".into()),
            ..Moot::default()
        };
        assert!(dated.session_keeps());
        assert!(!prs.session_keeps());
        assert!(!Moot::default().session_keeps());
    }
}
