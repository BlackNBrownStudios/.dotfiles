//! Intake admission's decisions: the admission log and its counts (the
//! `admission` verb), whether an add is a land step of work under way, a job item's checks, the
//! guards on `--row`, and what an add the queue does not take says and exits. Who may add at all is
//! admission.rs (`pull_ok`); the caller's signals, the project map and the notes filing are read by
//! the add's steps (add.rs, addsteps.rs), which pass their answers in.

use fleet_base::{clock, json};
use std::path::Path;

/// An add the board takes instead: nothing queued, exit 5.
pub const EX_HELD: i32 = 5; // mechanism: the exit contract agent-queue add's callers read
/// An add whose board row the board's intake refused (notes exit 6, AQ_EX_GATED).
pub const EX_GATED: i32 = 6; // mechanism: the exit contract agent-queue add's callers read

/// The one line every add the board takes instead prints first.
pub const BOARD_ONLY: &str = "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (agent-queue/docs/admission.md \"Admission\")";

/// The days the admission log and its counts keep; the `_7d` keys of `admission --json` name it.
pub const HELD_DAYS: i64 = 7; // mechanism: its JSON keys say 7d, so it was never a value to set

/// The UTC start of the window the log and its counts keep: `HELD_DAYS` before `now`.
pub fn since(now: i64) -> String {
    clock::utc_z(now.saturating_sub(HELD_DAYS * 86_400))
}

/// Each log line that parses, with its record.
fn records(log: &str) -> impl Iterator<Item = (&str, json::Value)> {
    log.lines()
        .filter_map(|l| json::parse(l).map(|v| (l.trim(), v)))
}

fn field(v: &json::Value, k: &str) -> String {
    v.get(k).map_or("null".into(), json::Value::to_json)
}

/// Whether the record is inside the window: its `at` a string not before `since`.
fn in_window(v: &json::Value, since: &str) -> bool {
    v.get("at")
        .and_then(json::Value::as_str)
        .is_some_and(|a| a >= since)
}

/// The log rewritten: the lines inside the window, then one new line.
pub fn log_rewrite(log: &str, since: &str, line: &[(&str, &str); 6]) -> String {
    let mut out = String::new();
    for (l, v) in records(log) {
        if in_window(&v, since) {
            out.push_str(l);
            out.push('\n');
        }
    }
    let body: Vec<String> = line
        .iter()
        .map(|(k, v)| format!("{}:{}", json::quote(k), json::quote(v)))
        .collect();
    out.push_str(&format!("{{{}}}\n", body.join(",")));
    out
}

/// The adds sent to the board inside the window (the board-only rule and those that wait on a board
/// gate), each counted once by project, slug and title however often its filer retried, and the land
/// steps let in as work under way, once by project and slug.
pub fn counts(log: &str, since: &str) -> (usize, usize) {
    let (mut boarded, mut underway) = (Vec::new(), Vec::new());
    for (_, v) in records(log).filter(|(_, v)| in_window(v, since)) {
        let why = v.get("why").and_then(json::Value::as_str).unwrap_or("");
        let (project, slug) = (field(&v, "project"), field(&v, "slug"));
        match why {
            "board-only" | "gated" => boarded.push((project, slug, field(&v, "title"))),
            "under-way" => underway.push((project, slug)),
            _ => {}
        }
    }
    boarded.sort();
    boarded.dedup();
    underway.sort();
    underway.dedup();
    (boarded.len(), underway.len())
}

/// The `admission` verb's line, or its JSON.
pub fn admission_line(runnable: u64, boarded: usize, underway: usize, as_json: bool) -> String {
    if as_json {
        format!("{{\"runnable\":{runnable},\"boarded_7d\":{boarded},\"underway_7d\":{underway}}}")
    } else {
        format!("admission: {runnable} can start now; {boarded} adds sent to the board and {underway} land steps let in as work under way in {HELD_DAYS} days")
    }
}

/// `pr_list`: the words of `v` (commas are spaces), each forge PR URL written
/// `<owner>/<repo>#<n>`, each word once in its first place.
pub fn pr_list(v: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in v.replace(',', " ").split_whitespace() {
        let w = pr_url(w);
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// One word with its first PR URL (`http[s]://<host>/<owner>/<repo>/pull[s]/<n>...`) written
/// `<owner>/<repo>#<n>`, the rest of the word past the URL dropped.
fn pr_url(w: &str) -> String {
    let mut from = 0;
    while let Some(i) = w[from..].find("http").map(|i| i + from) {
        let rest = &w[i..];
        let tail = rest
            .strip_prefix("https://")
            .or_else(|| rest.strip_prefix("http://"));
        if let Some(r) = tail.and_then(url_ref) {
            return format!("{}{r}", &w[..i]);
        }
        from = i + 4;
    }
    w.to_string()
}

/// `<host>/<owner>/<repo>/pull[s]/<n>...` -> `<owner>/<repo>#<n>`.
fn url_ref(s: &str) -> Option<String> {
    let mut p = s.splitn(5, '/');
    let (host, owner, repo, pull) = (p.next()?, p.next()?, p.next()?, p.next()?);
    let n: String = p.next()?.chars().take_while(char::is_ascii_digit).collect();
    let ok = !host.is_empty() && !owner.is_empty() && !repo.is_empty() && !n.is_empty();
    (ok && (pull == "pull" || pull == "pulls")).then(|| format!("{owner}/{repo}#{n}"))
}

/// The `<owner>/<repo>#<n>` refs in `s`, as `grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+'` finds
/// them: each as a byte range.
fn repo_refs(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let name = |c: u8| c.is_ascii_alphanumeric() || b"_.-".contains(&c);
    let run = |mut i: usize, f: &dyn Fn(u8) -> bool| {
        while i < b.len() && f(b[i]) {
            i += 1;
        }
        i
    };
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let owner = run(i, &name);
        let repo = if owner > i && b.get(owner) == Some(&b'/') {
            run(owner + 1, &name)
        } else {
            0
        };
        let n = if repo > owner + 1 && b.get(repo) == Some(&b'#') {
            run(repo + 1, &|c: u8| c.is_ascii_digit())
        } else {
            0
        };
        if n > repo + 1 && repo > 0 {
            out.push((i, n));
            i = n;
        } else {
            i += 1;
        }
    }
    out
}

/// Whether an add is a land step of work under way: a queue item's session (`item`) files the
/// landing of PRs still open, each of `land_step_refs` reading OPEN by `state`; an unread state is
/// not OPEN.
pub fn land_step(
    item: &str,
    title: &str,
    line: &str,
    pr: &str,
    mut state: impl FnMut(&str) -> String,
) -> bool {
    let refs = land_step_refs(title, line, pr);
    !item.is_empty() && !refs.is_empty() && refs.iter().all(|r| state(r) == "OPEN")
}

/// The PRs a land step lands: its `title` starts with the word land, and they are `pr` and each
/// `<owner>/<repo>#<n>` or forge URL on `line`. None when the title is not the word land, or `line`
/// has a bare `#7`, which names no repo. owners.rs `lands_pr` reads it for every owner check (the
/// shell asks `owner-check --land-steps`), and `fleet-bench prs` here, so a land step owns its PR there
/// as dispatch counts it, but for one queued behind a review of a PR it only waits for (`Item::awaits`).
pub fn land_step_refs(title: &str, line: &str, pr: &str) -> Vec<String> {
    let word = title
        .strip_prefix("land")
        .or_else(|| title.strip_prefix("Land"));
    if !word.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphabetic())) {
        return Vec::new();
    }
    let listed = pr_list(line).join(" ");
    let found = repo_refs(&listed);
    let mut bare = listed.clone();
    for (a, z) in found.iter().rev() {
        bare.replace_range(a..z, "");
    }
    if bare
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'#' && w[1].is_ascii_digit())
    {
        return Vec::new();
    }
    let mut refs = pr_list(pr);
    refs.extend(found.iter().map(|&(a, z)| listed[a..z].to_string()));
    refs
}

/// The PRs a land headline lands, not those it only names: the refs right after the word land, past any
/// "PR", "and" or "+" (`land o/r#1 and o/s#2 once o/t#3 merges` lands the first two). A review of one of
/// these never holds the step (hold.rs unmerged_review), or it would wait on its own merge.
pub fn land_objects(head: &str) -> Vec<String> {
    let mut out = Vec::new();
    if land_step_refs(head, head, "").is_empty() {
        return out;
    }
    let listed = pr_list(head).join(" ");
    for w in listed.split(' ').skip(1) {
        match repo_refs(w).first() {
            Some(&(0, z)) => {
                out.push(w[..z].to_string());
                if z < w.len() {
                    break;
                }
            }
            _ if ["pr", "prs", "and", "+", "&"].contains(&w.to_ascii_lowercase().as_str()) => {}
            _ => break,
        }
    }
    out
}

/// A `--mode job` add's command is one agentctl runner and its arguments, which `agentctl start
/// <runner> -- <args>` takes word for word. Refused: no command, a runner with no conf in
/// `conf_dir`, a KIND=call runner (its caller starts it), a KIND=persistent one (no run ends), one
/// that may run a model (EFFECT is not none: a job item runs no model session), a RESTART runner (a
/// retry has no args), and `--running`, since dispatch starts a job item and nothing works it.
pub fn job_check(run: &str, running: &str, conf_dir: &Path) -> Result<(), String> {
    let name = run.split(' ').next().unwrap_or("");
    if run.is_empty() {
        return Err("--mode job needs --run \"<runner> [args]\": the agentctl runner a dispatch pass starts with no model".into());
    }
    if !running.is_empty() {
        return Err("--mode job items are started by dispatch: no --running".into());
    }
    let named = name
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !named {
        return Err(format!(
            "--run starts with a runner name (agentctl list), not {name}"
        ));
    }
    let conf = conf_dir.join(format!("{name}.conf"));
    let Ok(text) = std::fs::read_to_string(&conf) else {
        return Err(format!(
            "--run names no agentctl runner: {name} has no {}",
            conf.display()
        ));
    };
    let home = agent_core::session::home();
    let mut kv = agent_core::conf::kv(
        &text,
        &["EFFECT", "KIND", "RESTART"],
        &home.to_string_lossy(),
    );
    let mut take = |k: &str| kv.remove(k).unwrap_or_default();
    let (eff, kind, rst) = (take("EFFECT"), take("KIND"), take("RESTART"));
    if kind == "call" {
        return Err(format!(
            "--run: {name} is KIND=call, started by its caller, not by a job item"
        ));
    }
    if kind == "persistent" {
        return Err(format!(
            "--run: {name} is KIND=persistent, which has no run end for the item to close on"
        ));
    }
    if eff != "none" {
        let e = if eff.is_empty() { "unset" } else { &eff };
        return Err(format!("--run: {name} has EFFECT={e}, and a job item runs no model: only an EFFECT=none runner"));
    }
    if !rst.is_empty() && rst != "no" {
        return Err(format!("--run: {name} has RESTART={rst}, and a restart runs with no arguments (the stop report removes them): only a RESTART=no runner"));
    }
    Ok(())
}

/// The `--mode` and `--run` of an add must agree. A job item's own words are its command, so it
/// needs no task beside it: Some(text) when the add has none.
pub fn job_admit(
    mode: &str,
    run: &str,
    running: &str,
    text: &str,
    conf_dir: &Path,
) -> Result<Option<String>, String> {
    match mode {
        "oneshot" | "plan" if !run.is_empty() => {
            return Err("--run is the command of a --mode job item".into())
        }
        "oneshot" | "plan" => {}
        "job" => job_check(run, running, conf_dir)?,
        m => return Err(format!("--mode is oneshot, plan or job, not {m}")),
    }
    let blank = text.chars().all(char::is_whitespace);
    Ok((mode == "job" && blank).then(|| format!("job: {run}")))
}

/// A job item is never filed as a board row: a row cannot carry `--run`, so it would turn into a
/// session, and a caller the queue turns away to the board would lose its command. It goes in only
/// from a caller the queue takes (`pulled`, pull_ok), and waits on queue items, never a board row.
pub fn job_keep_gates(mode: &str, pulled: bool, after_rows: &str) -> Result<(), String> {
    if mode != "job" {
        return Ok(());
    }
    if !pulled {
        return Err("--mode job goes straight into the queue only from the human (a terminal, a session they opened, the hub) or agent-land (an After deploy: step): a board row cannot carry --run".into());
    }
    if !after_rows.is_empty() {
        return Err(format!(
            "--mode job waits on queue items (--after <slug>), not on a board row ({after_rows})"
        ));
    }
    Ok(())
}

/// Whether `slug` is agent-land's After deploy: step (`after-deploy-<pr>-...`), not the `-fix` session a failed run of
/// one files (settleafter.rs job_fix).
pub fn deploy_step(slug: &str) -> bool {
    slug.starts_with("after-deploy-") && !slug.ends_with("-fix")
}

/// An `after-deploy-<pr>-...` slug is agent-land's After deploy: step, which goes in only as a deploy-step job: as a
/// session it took a slot for one command, and three oneshot ones filed before the deploy-cmd gate (ar-12004) still held
/// or took a session slot on 2026-12-29 (ar-12015). Exempt: the `-fix` session reap files with a failed job's output
/// (settleafter.rs job_fix).
pub fn deploy_job(slug: &str, mode: &str) -> Result<(), String> {
    if !deploy_step(slug) || mode == "job" {
        return Ok(());
    }
    Err(format!(
        "--slug {slug} is an After deploy: step, which goes in only as --mode job --run 'deploy-step {slug}'; a step no \
         command can check is a row (notes outbox add), never a session"
    ))
}

/// `--row` links a row already filed, so it shapes no new story and is no board pull.
pub fn row_guard(row: &str, epic_want: &str, from: &str) -> Result<(), String> {
    if row.is_empty() {
        return Ok(());
    }
    if !super::writers::row_shaped(row) {
        return Err(format!("--row is a row id, <code>-<N>, not {row}"));
    }
    if !epic_want.is_empty() {
        return Err("--epic and --want shape a new story; --row links a row already filed".into());
    }
    if from.starts_with("board:") || from == "trainee" {
        return Err(format!("--row is for an item not promoted from the board and not a trainee review, not --from {from}"));
    }
    Ok(())
}

/// The promote that starts `row`: on `board` (the agent board the row's code names, else the
/// add's project's) with that board's notes profile, since promote reads the board through both.
pub fn promote_cmd(board: &str, prof: &str, row: &str) -> String {
    let prof = if prof.is_empty() {
        String::new()
    } else {
        format!(" --profile {prof}")
    };
    format!("fleet-dispatch promote --project {board}{prof} --agent --row {row}")
}

/// `--row` is a session recording the row it works (`--running`), a link and not a promotion. Any
/// other add naming a row would start it, which is promote's alone (fleet-dispatch promote, the
/// Board's Start), so it queues nothing: the refusal naming that command, exit EX_HELD.
pub fn row_door(row: &str, running: &str, promote: &str) -> Option<String> {
    (!row.is_empty() && running.is_empty()).then(|| {
        format!("agent-queue: nothing queued: --row without --running would start board row {row}, and promote is that door: {promote}")
    })
}

/// An add whose own story row was refused (`gated`, file_story's) queues nothing: why, with notes'
/// own refusal line `why`, exit EX_GATED. The reason ends the line because callers keep only the
/// last one (dispatch's and agent-land's `last_line`, ar-11834).
pub fn story_refused(story: &str, slug: &str, why: &str) -> Option<String> {
    (story == "gated").then(|| {
        format!(
            "agent-queue: {slug} is not queued: the board's intake refused its row: {}",
            notes_said(why)
        )
    })
}

/// A second agent's review (`auto:validate`) whose row the board's intake refused still queues, with
/// no row: it is a landing's own gate, which admission never holds either (add.rs queue_holds), and
/// triage off (the runners hold) refuses every new row, so the author's PR could not land (ar-11834).
pub fn refused_row_queues(story: &str, from: &str) -> bool {
    story == "gated" && from == "auto:validate"
}

/// notes' refusal line, or what to say when it printed none.
fn notes_said(why: &str) -> &str {
    if why.trim().is_empty() {
        "notes gave no reason"
    } else {
        why.trim()
    }
}

/// What an add the queue does not take says once its board row was filed: lines for stderr, the
/// line for stdout every caller reads the row from, and the exit.
#[derive(Debug, PartialEq)]
pub struct Said {
    pub err: Vec<String>,
    pub out: Option<String>,
    pub rc: i32,
}

/// `#a #b` for the gate tags `a b`.
fn hashed(gates: &str) -> String {
    gates
        .split(' ')
        .filter(|g| !g.is_empty())
        .map(|g| format!("#{g}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// overflow_row's answer to file_story's `kept` (`inbox`, `gated`, `taken`, `<board>\t<profile>\t<id>`, or
/// empty when the project has no board): the row left un-started with its rank and brief, gated on
/// `gates` when it waits on any; a project with no board gets the command to run by hand and exit 1.
pub fn overflow_said(kept: &str, project: &str, name: &str, gates: &str, why: &str) -> Said {
    let g = hashed(gates);
    let why = notes_said(why);
    match kept {
        "inbox" => Said {
            err: vec![format!("agent-queue: {name} is no board row: notes sent it to the outbox (a session's follow-up, for inbox-triage) or to {project}'s Inbox (not ready for the board): {why}")],
            out: Some(format!("inboxed {name} -> inbox")),
            rc: 0,
        },
        "gated" => Said {
            err: vec![format!("agent-queue: nothing was filed or kept for {name}, so file it again tomorrow, or keep it with notes improve {project}; {project}'s board refused it: {why}")],
            out: None,
            rc: EX_GATED,
        },
        "taken" => Said {
            err: vec![format!("agent-queue: {name} is not held: its words name a row already started (above), and that row is not this add's")],
            out: None,
            rc: super::addcheck::EX_OWNED,
        },
        "" => Said {
            err: vec![format!(
                "agent-queue: {project} has no board row to file this on: notes ptask {project} --owner agent add \"<type(area): title> #size/s{}\"",
                if g.is_empty() { String::new() } else { format!(" {g}") }
            )],
            out: None,
            rc: 1,
        },
        k => {
            let mut f = k.split('\t');
            let (board, _, id) = (
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
            );
            let why = if g.is_empty() {
                format!("agent-queue: its board row {id} on {board} is left un-started with its rank and brief: dispatch promotes it as the queue drains")
            } else {
                format!("agent-queue: its board row {id} on {board} waits on {g}: dispatch promotes it once that clears")
            };
            let tail = if g.is_empty() {
                String::new()
            } else {
                format!(" ({g})")
            };
            Said {
                err: vec![why],
                out: Some(format!("held {name} -> {board}:{id}{tail}")),
                rc: 0,
            }
        }
    }
}

/// add_board_hold's route for an add with board row `row` (empty when none), `from`, `slug` and its
/// board gate tags `gates`. A row given and gated is gated on its board through `gate_row(<board>:<row>)`,
/// which answers the command to run by hand when notes did not take the tags. Ok: what to say; exit
/// EX_HELD when the row is left where it is or was gated, 0 when the caller files a new board row for it
/// (overflow_row, with the add's gates). Err: the refusal, when the gates did not go on the row.
pub fn board_hold(
    row: &str,
    from: &str,
    slug: &str,
    gates: &str,
    mut gate_row: impl FnMut() -> Result<String, String>,
) -> Result<Said, String> {
    let g = hashed(gates);
    let mut err = Vec::new();
    if gates.is_empty() {
        err.push(BOARD_ONLY.to_string());
    }
    let held = |err: Vec<String>, out: Option<String>| {
        Ok(Said {
            err,
            out,
            rc: EX_HELD,
        })
    };
    if row.is_empty() {
        if let Some(id) = from.strip_prefix("board:") {
            if !gates.is_empty() {
                return Err(format!(
                    "{slug} waits on {g}, so row {id} stays on the board until that clears"
                ));
            }
            err.push(format!(
                "agent-queue: its row {id} is left where it is: dispatch promotes it"
            ));
            return held(err, None);
        }
        if from == "trainee" && !gates.is_empty() {
            return Err(format!(
                "a {from} item waits on no gate: add it once {g} clears"
            ));
        }
        return Ok(Said {
            err,
            out: None,
            rc: 0,
        });
    }
    if gates.is_empty() {
        err.push(format!(
            "agent-queue: row {row} is left where it is: dispatch promotes it"
        ));
        return held(err, None);
    }
    match gate_row() {
        Ok(at) => {
            err.push(format!(
                "agent-queue: row {row} waits on {g}: dispatch promotes it once that clears"
            ));
            held(err, Some(format!("held {slug} -> {at} ({g})")))
        }
        Err(hint) => Err(format!(
            "row {row} did not take its gates, so nothing was held: {hint}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_its_window_and_counts_each_add_once() {
        let now = clock::iso_epoch("2026-12-08T12:00:00Z").unwrap();
        let s = since(now);
        assert_eq!(s, "2026-12-01T12:00:00Z");
        let old = r#"{"at":"2026-11-30T00:00:00Z","from":"x","project":"p","slug":"a","title":"t","why":"board-only"}"#;
        let a = r#"{"at":"2026-12-02T00:00:00Z","from":"x","project":"p","slug":"a","title":"t","why":"board-only"}"#;
        let a2 = r#"{"at":"2026-12-03T00:00:00Z","from":"y","project":"p","slug":"a","title":"t","why":"gated"}"#;
        let u = r#"{"at":"2026-12-03T00:00:00Z","from":"y","project":"p","slug":"b","title":"land #1","why":"under-way"}"#;
        let u2 = r#"{"at":"2026-12-04T00:00:00Z","from":"y","project":"p","slug":"b","title":"land #2","why":"under-way"}"#;
        let log = [old, a, "not json", a2, u, u2].join("\n");
        assert_eq!(counts(&log, &s), (1, 1), "retries count once");
        let lone = old.replace(r#""slug":"a""#, r#""slug":"z""#);
        assert_eq!(
            counts(&lone, &s),
            (0, 0),
            "a line past the window counts for nothing"
        );
        let line = [
            ("at", "2026-12-08T12:00:00Z"),
            ("from", "item:x"),
            ("project", "p"),
            ("slug", "c"),
            ("title", "say \"hi\"\tnow"),
            ("why", "board-only"),
        ];
        let out = log_rewrite(&log, &s, &line);
        let kept: Vec<&str> = out.lines().collect();
        assert_eq!(
            kept[..4],
            [a, a2, u, u2],
            "the old and the unreadable lines go"
        );
        assert_eq!(
            kept[4],
            r#"{"at":"2026-12-08T12:00:00Z","from":"item:x","project":"p","slug":"c","title":"say \"hi\"\tnow","why":"board-only"}"#
        );
        assert_eq!(counts(&out, &s), (2, 1));
    }

    #[test]
    fn the_admission_line_says_its_counts() {
        assert_eq!(
            admission_line(3, 2, 1, false),
            "admission: 3 can start now; 2 adds sent to the board and 1 land steps let in as work under way in 7 days"
        );
        assert_eq!(
            admission_line(3, 2, 1, true),
            r#"{"runnable":3,"boarded_7d":2,"underway_7d":1}"#
        );
    }

    // ar-1228
    #[test]
    fn pr_list_writes_each_url_as_its_ref_once() {
        assert_eq!(
            pr_list("o/r#1,https://github.com/o/r/pull/1 http://forge.x/a/b/pulls/9/files"),
            ["o/r#1", "a/b#9"]
        );
        assert_eq!(pr_list("(https://h/o/r/pull/3)"), ["(o/r#3"]);
        assert_eq!(
            pr_list("https://h/o/issues/3 x"),
            ["https://h/o/issues/3", "x"]
        );
    }

    #[test]
    fn land_step_refs_are_the_prs_a_land_headline_names() {
        assert_eq!(
            land_step_refs("Land PR o/r#1 (branch b)", "Land PR o/r#1 (branch b)", ""),
            ["o/r#1"]
        );
        assert_eq!(
            land_step_refs("land: the fix", "land https://git.h/o/r/pulls/3", "o/r#2"),
            ["o/r#2", "o/r#3"]
        );
        assert!(land_step_refs("landing o/r#1", "landing o/r#1", "").is_empty());
        assert!(land_step_refs("land #7 o/r#1", "land #7 o/r#1", "").is_empty());
    }

    #[test]
    fn land_objects_are_the_prs_landed_and_not_those_waited_for() {
        let at = |h: &str| land_objects(h).join(" ");
        assert_eq!(at("Land PR o/r#1 (branch b) once o/s#2 merges"), "o/r#1");
        assert_eq!(
            at("land: https://h/o/r/pull/1, o/s#2 and o/t#3 after o/u#4"),
            "o/r#1 o/s#2 o/t#3"
        );
        assert_eq!(at("land o/r#1: o/s#2 merges first"), "o/r#1");
        assert_eq!(at("land o/r#12"), "o/r#12");
        // NEGATIVE CONTROLS: a PR named after other words, a bare number and no land step.
        for h in [
            "land the private half once o/r#1 merges",
            "land #7 o/r#1",
            "landing o/r#1",
            "land",
            "",
        ] {
            assert_eq!(at(h), "", "{h}");
        }
    }

    #[test]
    fn a_land_step_names_only_open_prs_and_comes_from_an_item() {
        let open = |r: &str| if r.ends_with("#9") { "MERGED" } else { "OPEN" }.to_string();
        let step = |item, title, line, pr| land_step(item, title, line, pr, open);
        assert!(step("it", "land o/r#1", "land o/r#1", ""));
        assert!(step("it", "Land: the fix", "Land: the fix", "o/r#2"));
        assert!(step("it", "land", "land https://github.com/o/r/pull/3", ""));
        assert!(
            !step("", "land o/r#1", "land o/r#1", ""),
            "a hand add is no step"
        );
        assert!(
            !step("it", "landing o/r#1", "landing o/r#1", ""),
            "the word land"
        );
        assert!(
            !step("it", "land the fix", "land the fix", ""),
            "names no PR"
        );
        assert!(
            !step("it", "land #7", "land #7 o/r#1", ""),
            "a bare #7 names no repo"
        );
        assert!(
            !step("it", "land o/r#9", "land o/r#9 o/r#1", ""),
            "one is merged"
        );
        assert!(!step("it", "land", "land o/r#1", "o/r#9"), "--pr merged");
    }

    #[test]
    fn repo_refs_find_what_grep_finds() {
        let s = "a o/r#1 x/y#2z w/#3 /q#4 o.k/r-s_t#55";
        let got: Vec<&str> = repo_refs(s).iter().map(|&(a, z)| &s[a..z]).collect();
        assert_eq!(got, ["o/r#1", "x/y#2", "o.k/r-s_t#55"]);
    }

    fn conf(dir: &Path, name: &str, body: &str) {
        fleet_base::test_util::write(&dir.join(format!("{name}.conf")), body);
    }

    #[test]
    fn a_job_runs_one_runner_that_runs_no_model() {
        let s = fleet_base::test_util::Scratch::new("admit-job");
        let d = &s.0;
        conf(d, "ok", "KIND=oneshot\nEFFECT=\"none\"\nRESTART='no'\n");
        conf(d, "model", "EFFECT=read\n");
        conf(d, "unset", "KIND=oneshot\n");
        conf(d, "call", "KIND=call\nEFFECT=none\n");
        conf(d, "persist", "KIND=persistent\nEFFECT=none\n");
        conf(d, "retry", "EFFECT=none\nRESTART=on-failure\n");
        conf(d, "last", "EFFECT=read\nEFFECT=none\n");
        // read as the shell sources it, where a line-prefix scan saw `none # ...` or nothing
        conf(
            d,
            "noted",
            "EFFECT=none # runs no model\nexport RESTART=on-failure\n",
        );
        assert_eq!(job_check("ok --x y", "", d), Ok(()));
        assert_eq!(job_check("last", "", d), Ok(()), "the last line wins");
        let no = |run: &str, running: &str, want: &str| {
            let e = job_check(run, running, d).unwrap_err();
            assert!(e.contains(want), "{run}: {e}");
        };
        no("", "", "needs --run");
        no("ok", "1", "no --running");
        no("Bad", "", "not Bad");
        no("gone", "", "gone has no");
        no("call", "", "KIND=call");
        no("persist", "", "KIND=persistent");
        no("model", "", "EFFECT=read");
        no("unset", "", "EFFECT=unset");
        no("retry", "", "RESTART=on-failure");
        no("noted", "", "RESTART=on-failure");
    }

    #[test]
    fn mode_and_run_agree_and_a_bare_job_takes_its_command_as_text() {
        let s = fleet_base::test_util::Scratch::new("admit-mode");
        let d = &s.0;
        conf(d, "ok", "EFFECT=none\n");
        assert_eq!(job_admit("oneshot", "", "", "", d), Ok(None));
        assert_eq!(
            job_admit("job", "ok a", "", " \n", d),
            Ok(Some("job: ok a".into()))
        );
        assert_eq!(job_admit("job", "ok", "", "do it", d), Ok(None));
        assert!(job_admit("plan", "ok", "", "", d)
            .unwrap_err()
            .contains("--run is"));
        assert!(job_admit("cron", "", "", "", d)
            .unwrap_err()
            .contains("not cron"));
    }

    // ar-12015: after-deploy-2744-6747ef5-home-config and two more went in as oneshot and held a session slot.
    #[test]
    fn an_after_deploy_slug_goes_in_only_as_a_job() {
        let s = "after-deploy-2744-6747ef5-home-config";
        assert_eq!(deploy_job(s, "job"), Ok(()));
        for mode in ["oneshot", "plan"] {
            let e = deploy_job(s, mode).unwrap_err();
            assert!(
                e.contains(&format!("--mode job --run 'deploy-step {s}'")),
                "{e}"
            );
        }
        // NEGATIVE CONTROL: reap's session for a failed job and any other slug stay sessions
        assert_eq!(
            deploy_job("after-deploy-2744-6747ef5-home-conf-fix", "oneshot"),
            Ok(())
        );
        assert_eq!(deploy_job("ar-12015", "oneshot"), Ok(()));
        assert_eq!(deploy_job("after-merge-7-ansible", "oneshot"), Ok(()));
    }

    #[test]
    fn a_job_keeps_its_gates_in_the_queue() {
        assert_eq!(job_keep_gates("oneshot", false, "ar-1"), Ok(()));
        assert_eq!(job_keep_gates("job", true, ""), Ok(()));
        assert!(job_keep_gates("job", false, "")
            .unwrap_err()
            .contains("only from the human"));
        assert!(job_keep_gates("job", true, "ar-1")
            .unwrap_err()
            .contains("(ar-1)"));
    }

    #[test]
    fn the_row_guard_and_its_door() {
        assert_eq!(row_guard("", "x", "board:p:1"), Ok(()));
        assert_eq!(row_guard("ar-12", "", "human"), Ok(()));
        for bad in ["AR-1", "ar-", "ar", "-1", "ar-1x"] {
            assert!(
                row_guard(bad, "", "").unwrap_err().contains("<code>-<N>"),
                "{bad}"
            );
        }
        assert!(row_guard("ar-1", "e", "").unwrap_err().contains("--epic"));
        for from in ["board:p:ar-1", "trainee"] {
            assert!(row_guard("ar-1", "", from).is_err(), "{from}");
        }
        let cmd = promote_cmd("agent-runtime", "lab", "ar-1");
        assert_eq!(
            cmd,
            "fleet-dispatch promote --project agent-runtime --profile lab --agent --row ar-1"
        );
        assert_eq!(
            promote_cmd("p", "", "<id>"),
            "fleet-dispatch promote --project p --agent --row <id>"
        );
        assert!(row_door("ar-1", "", &cmd).unwrap().ends_with(&cmd));
        assert_eq!(row_door("ar-1", "1", &cmd), None, "a --running link");
        assert_eq!(row_door("", "", &cmd), None);
    }

    #[test]
    fn overflow_says_where_the_row_went() {
        let s = overflow_said(
            "agent-runtime\tlab\tar-9",
            "dotfiles",
            "x",
            "after/ar-1 night",
            "",
        );
        assert_eq!(
            s.out.as_deref(),
            Some("held x -> agent-runtime:ar-9 (#after/ar-1 #night)")
        );
        assert!(s.err[0].contains("waits on #after/ar-1 #night"));
        let s = overflow_said("p\t\tp-2", "p", "x", "", "");
        assert_eq!((s.out.as_deref(), s.rc), (Some("held x -> p:p-2"), 0));
        assert_eq!(
            overflow_said("inbox", "p", "x", "", "").out.as_deref(),
            Some("inboxed x -> inbox")
        );
        assert_eq!(overflow_said("gated", "p", "x", "", "").rc, EX_GATED);
        let s = overflow_said("taken", "p", "x", "at/2026-12-22/0900", "");
        assert_eq!((s.out, s.rc), (None, super::super::addcheck::EX_OWNED));
        let s = overflow_said("", "p", "x", "night", "");
        assert_eq!(s.rc, 1);
        assert!(s.err[0].ends_with("#size/s #night\""));
        assert_eq!(story_refused("p\tlab\tp-1", "x", ""), None);
    }

    #[test]
    fn only_a_review_queues_past_a_refused_row() {
        assert!(refused_row_queues("gated", "auto:validate"));
        // NEGATIVE CONTROL: any other add, and a review whose row was filed, keep their path.
        assert!(!refused_row_queues("gated", "human"));
        assert!(!refused_row_queues("gated", "auto:adopt"));
        assert!(!refused_row_queues("p\tlab\tp-1", "auto:validate"));
    }

    #[test]
    fn a_refusal_ends_on_notes_own_line_not_a_pointer_above() {
        // Callers keep only the last line (dispatch validate, agent-land), so the reason ends it (ar-11834).
        let why = "agent-runtime: the evidence gate needs a check: line";
        let msg = story_refused("gated", "x", why).unwrap();
        assert!(msg.ends_with(why), "{msg}");
        assert!(!msg.contains("above"), "{msg}");
        // NEGATIVE CONTROL: notes printed nothing, and the line says so instead of pointing above.
        let msg = story_refused("gated", "x", " ").unwrap();
        assert!(msg.ends_with("notes gave no reason"), "{msg}");
        for kept in ["gated", "inbox"] {
            let s = overflow_said(kept, "p", "x", "", why);
            assert!(s.err[0].ends_with(why), "{kept}: {:?}", s.err);
            assert!(!s.err[0].contains("above"), "{kept}: {:?}", s.err);
        }
    }

    #[test]
    fn a_board_hold_routes_by_row_and_from() {
        let never = || -> Result<String, String> { panic!("no row to gate") };
        let Ok(s) = board_hold("", "board:p:p-1", "x", "", never) else {
            panic!()
        };
        assert_eq!((s.err[0].as_str(), s.rc), (BOARD_ONLY, EX_HELD));
        assert!(
            matches!(board_hold("", "board:p:p-1", "x", "night", never), Err(m) if m.contains("row p:p-1 stays"))
        );
        assert!(board_hold("", "trainee", "x", "night", never).is_err());
        assert_eq!(
            board_hold("", "trainee", "x", "", never),
            Ok(Said {
                err: vec![BOARD_ONLY.into()],
                out: None,
                rc: 0
            })
        );
        assert_eq!(
            board_hold("", "item:y", "x", "night", never),
            Ok(Said {
                err: vec![],
                out: None,
                rc: 0
            }),
            "a gated add says no board-only line"
        );
        let Ok(s) = board_hold("ar-1", "human", "x", "", never) else {
            panic!()
        };
        assert!(s.err[1].contains("row ar-1 is left"));
        let Ok(s) = board_hold("ar-1", "human", "x", "night", || Ok("ar:ar-1".into())) else {
            panic!()
        };
        assert_eq!(s.out.as_deref(), Some("held x -> ar:ar-1 (#night)"));
        assert!(
            matches!(board_hold("ar-1", "human", "x", "night", || Err("notes ptask ...".into())), Err(m) if m.ends_with("notes ptask ..."))
        );
    }
}
