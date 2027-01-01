//! agent-ask, all of it: `main` is the tool. The read verbs (`list`, `count`, `show`, `decision`,
//! `answer-names`, `resumable`, `dropped`, `successor`) run here on agent-core's `Ask`, the one reader of an ask file; every
//! other verb is a `store` op of the same name (`STORE_VERBS`), so a verb and its op are one code
//! path. `--help` prints `usage.txt`; the design behind the verbs is `.config/agent-ask/README.md`.
//! `store` is also callable by name (`agent-ask store <op> [-- words]`, what the tests read); its
//! ops beyond the verbs (a bare `--` before the words ends the flags):
//! - `parked FILE`: exit 0 when FILE's `parked_until` is still ahead, else 1.
//! - `named-options OPTIONS TEXT`: each option of `a|b|c` the text names, one a line.
//! - `unset [--held] FILE KEY...`: remove those keys' lines in one locked rewrite; `--held`: the
//!   caller holds the project's lock already.
//! - `queue-changed`: touch the store's `.changed` marker.
//!
//! A call the op does not know exits EX_USAGE; a verb's usage error exits 2 (EX_BAD_CALL).

use super::{list, state, EX_BAD_CALL, EX_MISSING};
use crate::store::drop;
use agent_core::asks::{self, find, named_options, Ask, Scope};
use agent_core::now_secs;
use fleet_base::call::{Call, EX_USAGE};
use fleet_base::clock;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The read verbs that run here, not through a `store` op.
const VERBS: &[(&str, crate::front::Verb)] = &[
    ("list", list_verb),
    ("count", count_verb),
    ("show", show_verb),
    ("decision", decision_verb),
    ("answer-names", answer_names_verb),
    ("resumable", resumable_verb),
    ("dropped", dropped_verb),
    ("successor", successor_verb),
    ("typed", typed_verb),
    ("harness-prefixes", harness_prefixes_verb),
    ("launch-ready", launch_ready_verb),
];

/// The project the current directory belongs to: what a call with no project names.
fn here() -> String {
    let cwd =
        std::env::current_dir().map_or_else(|_| ".".into(), |p| p.to_string_lossy().into_owned());
    project_map::project_for_path(&cwd)
}

fn print(out: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(out.as_bytes());
}

/// The scope a project key names: `--all`, else that project's directory.
fn scope_of(key: &str) -> Scope<'_> {
    if key == "--all" {
        Scope::All
    } else {
        Scope::Project(key)
    }
}

/// A `list` call's arguments: the project key (empty: the caller's) and the filter.
fn parse_list(args: &[String], now: i64) -> Result<(String, list::Filter), String> {
    let (mut key, mut f, mut since) = (String::new(), list::Filter::default(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pending" => f.want = list::Want::Pending,
            "--parked" => f.want = list::Want::Parked,
            "--open" => f.want = list::Want::Open,
            "--answered" => f.want = list::Want::Answered,
            "--undelivered" => f.undelivered = true,
            "--since" => since = Some(it.next().ok_or("--since needs a value")?.as_str()),
            k => key = k.to_string(),
        }
    }
    f.cutoff = since.and_then(|s| list::cutoff(s, now));
    Ok((key, f))
}

fn list_rows(
    root: &Path,
    args: &[String],
    here: impl Fn() -> String,
    now: i64,
) -> Result<String, String> {
    let (mut key, f) = parse_list(args, now)?;
    if key.is_empty() {
        key = here();
    }
    let rows = list::rows(root, scope_of(&key), &f, now.max(0) as u64);
    Ok(rows.iter().map(|r| format!("{r}\n")).collect())
}

/// What `list --all` prints: every ask of every project.
pub fn list_all() -> Result<String, String> {
    list_rows(&asks::root(), &["--all".into()], here, clock::now())
}

/// What `list --all --open` prints: every open ask of every project.
pub fn list_open() -> Result<String, String> {
    let all = ["--all".into(), "--open".into()];
    list_rows(&asks::root(), &all, here, clock::now())
}

fn list_verb(args: &[String]) -> i32 {
    match list_rows(&asks::root(), args, here, clock::now()) {
        Ok(out) => {
            print(&out);
            0
        }
        Err(e) => {
            eprintln!("agent-ask: list: {e}");
            EX_BAD_CALL
        }
    }
}

/// The count of pending asks (a parked one left out) of the project `key` names.
fn pending_count(root: &Path, key: &str, now: u64) -> usize {
    let f = list::Filter {
        want: list::Want::Pending,
        ..list::Filter::default()
    };
    list::rows(root, scope_of(key), &f, now).len()
}

/// Home's Question count, the one every surface shows, `?` when it cannot be read (ar-4395).
fn fleet_figure() -> String {
    fleet_base::output(
        std::process::Command::new("hub-figure")
            .arg("needs_question")
            .stderr(std::process::Stdio::null()),
    )
    .ok()
    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "?".into())
}

fn count_verb(args: &[String]) -> i32 {
    let key = args
        .first()
        .cloned()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(here);
    if key == "--all" {
        println!("{}", fleet_figure());
    } else {
        println!("{}", pending_count(&asks::root(), &key, now_secs()));
    }
    0
}

/// The ask `args[0]` names, or the exit code and message of a call that names none.
fn ask_named(root: &Path, args: &[String], usage: &str) -> Result<(PathBuf, Ask), (i32, String)> {
    let id = args
        .first()
        .filter(|i| !i.is_empty())
        .ok_or((EX_BAD_CALL, format!("usage: agent-ask {usage} <id>")))?;
    let path = find(root, id).ok_or_else(|| (EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    let ask = Ask::read(&path).ok_or_else(|| (EX_MISSING, format!("agent-ask: no ask '{id}'")))?;
    Ok((path, ask))
}

fn show_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (path, _) = ask_named(root, args, "show")?;
    std::fs::read(&path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| (EX_MISSING, format!("agent-ask: {}: {e}", path.display())))
}

/// The human's answer on one line, empty for an ask they have not answered: merges and sign-offs rest
/// on it, so no other answerer's prints. `--brief` after the id prints whoever's answer stands
/// (`brief_line`), empty for an ask not answered.
fn decision_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (_, ask) = ask_named(root, args, "decision")?;
    let brief = match args.get(1..).unwrap_or_default() {
        [] => false,
        [flag] if flag == "--brief" => true,
        _ => {
            return Err((
                EX_BAD_CALL,
                "usage: agent-ask decision <id> [--brief]".into(),
            ))
        }
    };
    Ok(if brief && ask.get("status") == "answered" {
        format!("{}\n", brief_line(&ask))
    } else if !brief && by_human(&ask) {
        format!("{}\n", ask.decision_line(ask.get("answer")))
    } else {
        String::new()
    })
}

/// The line that tells a queue item what the ask that released it was answered, and by whom. Any
/// answer releases an item, the judge's too, and no session is left to hear it but the item's next
/// (ar-10766).
fn brief_line(ask: &Ask) -> String {
    let (said, by) = standing_answer(ask);
    let who = match by {
        "human" => "The human already decided this".to_string(),
        "agent" => "Another agent session, not the human, answered this".to_string(),
        "hold" => "The action it waited on is done, which answered this".to_string(),
        by => format!("The {by}, not the human, answered this"),
    };
    let line = ask.decision_line(said);
    format!("{who} in ask {}, so follow it: {line}", ask.get("id"))
}

/// The answer that stands on an answered ask and who gave it: the human's latest over the judge's or
/// a hold's (`human_answer`; an ask from before that field has only `judge_override`, whose `kept`
/// and `none` can also be an option's name), else the ask's own. An empty `answered_by` is the
/// human's (legacy).
fn standing_answer(ask: &Ask) -> (&str, &str) {
    let beside = ask.get("human_answer");
    if !beside.is_empty() {
        return (beside, "human");
    }
    match (ask.get("answered_by"), ask.get("judge_override")) {
        ("judge", over) if !matches!(over, "" | "kept" | "none") => (over, "human"),
        ("", _) => (ask.get("answer"), "human"),
        (by, _) => (ask.get("answer"), by),
    }
}

/// The human's decision on ask `id` as `decision` prints it, empty for one they have not answered
/// or one that cannot be read.
pub(crate) fn human_decision(root: &Path, id: &str) -> String {
    decision_in(root, &[id.to_string()]).unwrap_or_default()
}

/// The brief's line for ask `id` as `decision --brief` prints it: whoever's answer stands and who gave
/// it, empty for one not answered or one that cannot be read.
#[cfg_attr(not(feature = "front"), allow(dead_code))]
pub(crate) fn brief_decision(root: &Path, id: &str) -> String {
    decision_in(root, &[id.to_string(), "--brief".to_string()]).unwrap_or_default()
}

/// The human's own words on ask `id`, None for one they have not answered or one that cannot be read.
pub(crate) fn human_answer(root: &Path, id: &str) -> Option<String> {
    let (_, ask) = ask_named(root, &[id.to_string()], "decision").ok()?;
    by_human(&ask).then(|| ask.get("answer").to_string())
}

fn by_human(ask: &Ask) -> bool {
    ask.get("status") == "answered" && matches!(ask.get("answered_by"), "" | "human")
}

/// Each option the answer names, one a line; nothing for an ask with no options or no answer.
fn answer_names_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (_, ask) = ask_named(root, args, "answer-names")?;
    Ok(ask
        .answer_names()
        .iter()
        .map(|o| format!("{o}\n"))
        .collect())
}

fn finish(r: Result<String, (i32, String)>) -> i32 {
    match r {
        Ok(out) => {
            print(&out);
            0
        }
        Err((code, msg)) => {
            eprintln!("{msg}");
            code
        }
    }
}

fn show_verb(args: &[String]) -> i32 {
    finish(show_in(&asks::root(), args))
}

/// `successor <id>`: the ask that took over from an ask for one protected change once its PR changed
/// (consent::successor), empty while there is none; exit 1 when the ask is no such ask.
fn successor_in(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let (_, old) = ask_named(root, args, "successor")?;
    // Asked of no ask first, so any other ask is refused before every ask on file is read.
    super::consent::successor(&[], &old)
        .map_err(|why| (1, format!("agent-ask successor: {why}")))?;
    let held: Vec<Ask> = asks::files(root, Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .collect();
    let to = super::consent::successor(&held, &old).map_err(|why| (1, why))?;
    Ok(to.map_or_else(String::new, |id| format!("{id}\n")))
}

fn successor_verb(args: &[String]) -> i32 {
    finish(successor_in(&asks::root(), args))
}

fn decision_verb(args: &[String]) -> i32 {
    finish(decision_in(&asks::root(), args))
}

fn answer_names_verb(args: &[String]) -> i32 {
    finish(answer_names_in(&asks::root(), args))
}

/// `id TAB project TAB resume TAB answer` for each answered ask of the project `args[0]` names
/// (`--all`: every project; none: the caller's) whose `resume` has not run yet: the queue a
/// headless producer drains, the only thing that turns an answer into an action. All three are
/// needed: `status: answered` (not cancelled or pending), a `resume` (an ask with nothing to re-run
/// is a question, not a gate) and no `resumed_at` (`mark-resumed` stamps it; an ask written before
/// that key existed reads as not yet run, which is why this verb exists).
fn resumable_in(root: &Path, args: &[String], here: impl Fn() -> String) -> String {
    let key = args
        .first()
        .filter(|k| !k.is_empty())
        .cloned()
        .unwrap_or_else(here);
    asks::files(root, scope_of(&key))
        .iter()
        .filter_map(|p| Ask::read(p))
        .filter(|a| {
            a.get("status") == "answered"
                && !a.get("resume").is_empty()
                && a.get("resumed_at").is_empty()
        })
        .map(|a| {
            let f = |k| a.get(k);
            format!(
                "{}\t{}\t{}\t{}\n",
                f("id"),
                f("project"),
                f("resume"),
                f("answer")
            )
        })
        .collect()
}

fn resumable_verb(args: &[String]) -> i32 {
    print(&resumable_in(&asks::root(), args, here));
    0
}

/// `closed_at TAB by TAB reason TAB id TAB project TAB question` for each dropped ask of the
/// project `args[0]` names (`--all`: every project; none: the caller's), newest first: the store
/// contract's `dropped` (a drop stores `status: cancelled`; `restore` takes one back). An ask
/// dropped before `closed_by` existed reads `-`.
fn dropped_in(root: &Path, args: &[String], here: impl Fn() -> String) -> String {
    let key = args
        .first()
        .filter(|k| !k.is_empty())
        .cloned()
        .unwrap_or_else(here);
    // Each row leads with `closed_at`, so sorting the rows sorts by the drop's time.
    let mut rows: Vec<String> = asks::files(root, scope_of(&key))
        .iter()
        .filter_map(|p| Ask::read(p))
        .filter(|a| a.get("status") == "cancelled")
        .map(|a| {
            let by = a.get("closed_by");
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                a.get("closed_at"),
                if by.is_empty() { "-" } else { by },
                a.get("closed_reason"),
                a.get("id"),
                a.get("project"),
                a.get("question")
            )
        })
        .collect();
    rows.sort_by(|a, b| b.cmp(a));
    rows.concat()
}

fn dropped_verb(args: &[String]) -> i32 {
    print(&dropped_in(&asks::root(), args, here));
    0
}

/// `typed <text...>`: exit 0 when the tables say the text is not the human typing (a prompt the
/// fleet types or a notice the harness submits: what `settle-session` checks), 1 when neither
/// does, 2 with the reason on stderr when a table has no entries.
fn typed_verb(args: &[String]) -> i32 {
    use agent_core::prefixes as p;
    let table = args.first().map(String::as_str);
    let text = if matches!(table, Some("--fleet" | "--harness")) {
        args[1..].join(" ")
    } else {
        args.join(" ")
    };
    let read = match table {
        Some("--fleet") => p::fleet_typed_checked(&text),
        Some("--harness") => p::harness_text_checked(&text),
        _ => p::typed_by_fleet(&text),
    };
    match read {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

/// `harness-prefixes`: the harness-notice table as a compact JSON array, for a jq reader; exit 1
/// and nothing when it has no entries.
fn harness_prefixes_verb(_args: &[String]) -> i32 {
    match agent_core::prefixes::harness_prefixes_json() {
        Some(json) => {
            print(&format!("{json}\n"));
            0
        }
        None => 1,
    }
}

/// `launch-ready <harnesses.json> <harness> <mode>`: the text the harness's pane shows once <mode> is
/// on (empty when it has none to wait for), rc 0; rc 2 with the reason on stdout when the map cannot
/// say. The harness contract test reads the map by it; a start calls `agent_core::launch_ready` itself.
fn launch_ready_verb(args: &[String]) -> i32 {
    let [map, harness, mode] = args else {
        eprintln!("usage: agent-ask launch-ready <harnesses.json> <harness> <permission mode>");
        return EX_BAD_CALL;
    };
    match agent_core::launch_ready::launch_ready(map, harness, mode) {
        Ok(text) => {
            print(&text);
            0
        }
        Err(why) => {
            print(&why);
            2
        }
    }
}

/// A state op's end: its message on stderr, and its exit.
pub(super) fn said(r: state::Said) -> i32 {
    let (code, msg) = match r {
        Ok(msg) => (0, msg),
        Err(e) => e,
    };
    if !msg.is_empty() {
        eprintln!("{msg}");
    }
    code
}

/// `id TAB option` for each row of `id TAB options TAB answer` whose answer names exactly one of
/// the options (an answer typed in a session has its `in session: ` stamp dropped first).
pub(crate) fn picks(rows: &str) -> String {
    let mut out = String::new();
    for row in rows.lines() {
        let mut cells = row.splitn(3, '\t');
        let (Some(id), Some(options), Some(answer)) = (cells.next(), cells.next(), cells.next())
        else {
            continue;
        };
        let answer = answer.strip_prefix("in session: ").unwrap_or(answer);
        if let [one] = named_options(options, answer).as_slice() {
            out.push_str(&format!("{id}\t{one}\n"));
        }
    }
    out
}

/// The one thing a `store` op produced: its stdout, and its exit code.
type Out = (String, i32);

fn dispatch(c: &Call) -> Result<Out, String> {
    let lines = |v: Vec<String>| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    match c.op.as_str() {
        "parked" => {
            let ask = Ask::read(Path::new(c.word(0, "a file")?));
            Ok((
                String::new(),
                i32::from(!ask.is_some_and(|a| a.parked(now_secs()))),
            ))
        }
        "named-options" => {
            let (options, text) = (c.word(0, "options")?, c.word(1, "text")?);
            Ok((lines(named_options(options, text)), 0))
        }
        "unset" => {
            let file = c.word(0, "a file")?;
            let keys = &c.words[1..];
            let held = c.flag("--held").is_some();
            Ok(match drop::drop_keys(Path::new(file), keys, held) {
                Ok(()) => (String::new(), 0),
                Err(e) => {
                    eprintln!("agent-ask: store: unset {file}: {e}");
                    (String::new(), EX_MISSING)
                }
            })
        }
        // The answer and delivery state have their own tables; the last owns the error for an
        // unknown op.
        _ => state_op(c),
    }
}

/// The op's first word, an ask id; empty when none was given (the op says its usage).
fn id_word(c: &Call) -> &str {
    c.words.first().map_or("", String::as_str)
}

/// The ops that write an ask's answer state (state.rs).
fn state_op(c: &Call) -> Result<Out, String> {
    let root = asks::root();
    let now = clock::now();
    match c.op.as_str() {
        "mark-resumed" => Ok((
            String::new(),
            said(state::mark_resumed(&root, id_word(c), now)),
        )),
        "delivery-seen" => Ok((String::new(), said(state::delivery_seen(&root, id_word(c))))),
        "queue-changed" => {
            state::queue_changed(&root);
            Ok((String::new(), 0))
        }
        _ => super::ops::table(c),
    }
}

/// The verbs that are a `store` op of the same name, given the words after the verb as the op's
/// words (`store <verb> -- <words>`), so a word that opens with `--` stays the op's to read.
const STORE_VERBS: &[&str] = &[
    "post",
    "card",
    "check",
    "trace",
    "target",
    "reopen-on-answer",
    "reopen",
    "answer",
    "return",
    "said",
    "paused",
    "drop",
    "restore",
    "edit",
    "released",
    "settle-session",
    "unpark",
    "recommend",
    "line",
    "judge",
    "precedents",
    "standing",
    "batch",
    "sweep",
    "assume-due",
    "expire",
    "deliver",
    "wait-delivered",
    "delivery-seen",
    "mark-resumed",
];

/// The verbs that write nothing, so they start no store sync (`sync_after`); the native read
/// verbs start none either.
const READ_VERBS: &[&str] = &[
    "card",
    "capability-keys",
    "live-sessions",
    "titles",
    "trace",
    "precedents",
    "-h",
    "--help",
    "help",
];

const USAGE: &str = include_str!("usage.txt");

/// agent-ask's `main`: `--version`, `store`, the read verbs, the verbs that are `store` ops, the
/// three that call a shared lib or the registry, and help. A bare call lists.
pub fn main(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return list_verb(&[]);
    };
    if verb == "store" {
        return store(rest);
    }
    // A hook that must never fail its prompt: it syncs only when it settled (settlehook.rs).
    if verb == "settle-hook" {
        return super::settlehook::settle_hook(rest);
    }
    if let Some((_, f)) = VERBS.iter().find(|(name, _)| name == verb) {
        return f(rest);
    }
    let known = STORE_VERBS.contains(&verb.as_str()) || READ_VERBS.contains(&verb.as_str());
    if !known {
        eprintln!("agent-ask: unknown command '{verb}'");
        eprint!("{USAGE}");
        return 1;
    }
    let code = match verb.as_str() {
        "-h" | "--help" | "help" => {
            print(USAGE);
            0
        }
        "capability-keys" => capability_keys(),
        "live-sessions" => live_sessions(),
        "titles" => titles(),
        _ => {
            let mut op = vec![verb.clone(), "--".to_string()];
            op.extend_from_slice(rest);
            store(&op)
        }
    };
    if !READ_VERBS.contains(&verb.as_str()) {
        crate::store::sync_after(&asks::root());
    }
    code
}

/// The keys of capabilities.md's human-only table, one a line (fleet-bench triage reads them).
fn capability_keys() -> i32 {
    let ctx = match super::sys::Ctx::load(&[]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agent-ask: {e}");
            return EX_BAD_CALL;
        }
    };
    let doc = std::path::Path::new(ctx.s("AGENT_ASK_CAPABILITIES_DOC"));
    for k in agent_core::capabilities::keys(doc) {
        print(&format!("{k}\n"));
    }
    0
}

/// The Claude session ids running now, one a line: the questions panel marks the rest dead.
fn live_sessions() -> i32 {
    let rows = match agent_core::live::rows() {
        Ok(rows) => rows,
        Err(e) => {
            eprintln!("agent-ask: the session registry cannot be listed: {e}");
            return 2;
        }
    };
    let ids = agent_core::live::ids(&rows);
    if !ids.is_empty() {
        print(&(ids.join("\n") + "\n"));
    }
    0
}

/// Claude session ids on stdin -> `id TAB title` for each the session registry has a title for.
fn titles() -> i32 {
    let mut ids = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut ids) {
        eprintln!("agent-ask: titles: stdin: {e}");
        return EX_BAD_CALL;
    }
    let ids: Vec<&str> = ids.lines().filter(|l| !l.is_empty()).collect();
    match super::session::titles(&ids) {
        Ok(rows) => {
            print(
                &rows
                    .iter()
                    .map(|(id, t)| format!("{id}\t{t}\n"))
                    .collect::<String>(),
            );
            0
        }
        Err(e) => {
            eprintln!("agent-ask: titles: {e}");
            EX_BAD_CALL
        }
    }
}

/// The flags of the `store` ops that take no value.
const SWITCHES: &[&str] = &["--held"];

pub fn store(args: &[String]) -> i32 {
    match Call::parse(args, SWITCHES).and_then(|c| dispatch(&c)) {
        Ok((out, code)) => {
            print(&out);
            code
        }
        Err(e) => {
            eprintln!("agent-ask: store: {e}");
            EX_USAGE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn seed(s: &Scratch) -> PathBuf {
        let root = s.0.join("asks");
        write(
            &root.join("demo/A1.md"),
            "id: A1\nproject: demo\nstatus: pending\nquestion: ok?\noptions: a|b\n",
        );
        write(
            &root.join("demo/A2.md"),
            "id: A2\nproject: demo\nstatus: answered\nquestion: go?\noptions: approve|hold\noption_notes: ship it|wait\nanswer: Approve.\nanswered_by: human\n",
        );
        write(&root.join("other/B1.md"), "id: B1\nproject: other\nstatus: pending\nquestion: x?\nparked_until: 2999-01-01T00:00:00Z\n");
        write(&root.join("demo/notes.txt"), "not an ask");
        root
    }

    fn ids(out: &str) -> Vec<&str> {
        out.lines().filter_map(|l| l.split('\t').next()).collect()
    }

    #[test]
    fn list_takes_the_project_the_flags_and_the_callers_project_by_default() {
        let s = Scratch::new("ask-list");
        let root = seed(&s);
        let now = clock::now();
        let go = |a: &[&str]| list_rows(&root, &args(a), || "demo".into(), now).unwrap();
        let mut all = ids(&go(&["--all"]))
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        all.sort();
        assert_eq!(all, ["A1", "A2", "B1"]);
        assert_eq!(ids(&go(&[])).len(), 2, "no key: the caller's project");
        assert_eq!(ids(&go(&["other"])), ["B1"]);
        assert_eq!(ids(&go(&["--all", "--pending"])), ["A1"], "B1 is parked");
        assert_eq!(ids(&go(&["--all", "--parked"])), ["B1"]);
        assert_eq!(ids(&go(&["demo", "--answered"])), ["A2"]);
        assert_eq!(go(&["nobody"]), "", "no such project: no output");
        assert!(list_rows(&root, &args(&["--since"]), || "demo".into(), now).is_err());
    }

    #[test]
    fn count_is_the_pending_asks_with_a_parked_one_left_out() {
        let s = Scratch::new("ask-count");
        let root = seed(&s);
        assert_eq!(pending_count(&root, "demo", now_secs()), 1);
        assert_eq!(pending_count(&root, "other", now_secs()), 0);
        assert_eq!(pending_count(&root, "--all", now_secs()), 1);
        assert_eq!(pending_count(&root, "nobody", now_secs()), 0);
        write(
            &root.join("demo/A3.md"),
            "id: A3\nproject: demo\nstatus: cancelled\nquestion: no?\n",
        );
        write(&root.join("demo/A4.md"), "id: A4\nproject: demo\nstatus: pending\nquestion: lapsed?\nparked_until: 2000-01-01T00:00:00Z\n");
        assert_eq!(
            pending_count(&root, "demo", now_secs()),
            2,
            "a cancelled ask is out, a park past its date is back"
        );
    }

    #[test]
    fn show_decision_and_answer_names_read_the_one_ask() {
        let s = Scratch::new("ask-read");
        let root = seed(&s);
        assert!(show_in(&root, &args(&["A1"]))
            .unwrap()
            .starts_with("id: A1\n"));
        assert_eq!(show_in(&root, &args(&[])).unwrap_err().0, 2);
        assert_eq!(
            show_in(&root, &args(&["nope"])).unwrap_err(),
            (1, "agent-ask: no ask 'nope'".into())
        );
        assert_eq!(
            decision_in(&root, &args(&["A2"])).unwrap(),
            "go? Answer: Approve. (ship it)\n"
        );
        assert_eq!(
            decision_in(&root, &args(&["A1"])).unwrap(),
            "",
            "not answered"
        );
        assert_eq!(answer_names_in(&root, &args(&["A2"])).unwrap(), "approve\n");
        assert_eq!(
            answer_names_in(&root, &args(&["A1"])).unwrap(),
            "",
            "no answer"
        );
        assert_eq!(answer_names_in(&root, &args(&[])).unwrap_err().0, 2);
    }

    #[test]
    fn successor_names_the_newer_ask_for_the_prs_change_and_refuses_any_other_ask() {
        let s = Scratch::new("ask-successor");
        let root = seed(&s);
        let ask = |id: &str, at: &str, hex: &str| {
            write(
                &root.join(format!("demo/{id}.md")),
                &format!("id: {id}\nproject: demo\nkind: approval\nstatus: pending\ncreated: {at}\ncontext: A protected file is one an agent may change only with your yes, because. (change {hex} of o/r#8)\n"),
            )
        };
        ask("P1", "2026-12-30T08:00:00-0800", "aaaaaaaaaaaa");
        assert_eq!(successor_in(&root, &args(&["P1"])).unwrap(), "", "none yet");
        ask("P2", "2026-12-30T08:19:30-0800", "bbbbbbbbbbbb");
        assert_eq!(successor_in(&root, &args(&["P1"])).unwrap(), "P2\n");
        assert_eq!(successor_in(&root, &args(&["P2"])).unwrap(), "");
        assert_eq!(successor_in(&root, &args(&["A1"])).unwrap_err().0, 1);
        assert_eq!(successor_in(&root, &args(&["nope"])).unwrap_err().0, 1);
        assert_eq!(successor_in(&root, &args(&[])).unwrap_err().0, 2);
    }

    /// Every way an ask stands answered, by the id its test names it.
    fn answered_asks(root: &Path) {
        let judge = "status: answered\nanswered_by: judge\nanswer: a\n";
        let by = |who: &str| judge.replace("judge", who);
        let over = |more: &str| format!("{judge}judge_override: {more}\n");
        for (id, state) in [
            ("J", by("judge")),
            ("kept", over("kept")),
            ("none", over("none")),
            ("over", over("b")),
            ("optnone", over("none\nhuman_answer: none")),
            ("beside", over("a\nhuman_answer: b\ndelivery_answer: ")),
            ("agent", by("agent")),
            ("human", by("human")),
            ("legacy", "status: answered\nanswer: a\n".into()),
            (
                "hold",
                "status: answered\nanswered_by: hold\nanswer: done\n".into(),
            ),
            ("open", "status: pending\n".into()),
        ] {
            let text =
                format!("id: {id}\nquestion: q?\noptions: a|b\noption_notes: go|stop\n{state}");
            write(&root.join(format!("p/{id}.md")), &text);
        }
    }

    #[test]
    fn a_decision_is_only_the_humans_and_a_brief_names_who_answered() {
        let s = Scratch::new("ask-decision");
        let root = s.0.join("asks");
        answered_asks(&root);
        let plain = |id: &str| decision_in(&root, &args(&[id])).unwrap();
        let brief = |id: &str| decision_in(&root, &args(&[id, "--brief"])).unwrap();
        let told = |who: &str, id: &str, said: &str| {
            format!("{who} in ask {id}, so follow it: q? Answer: {said}\n")
        };
        let human = "The human already decided this";
        let judge = "The judge, not the human, answered this";
        for id in ["J", "kept", "none", "over", "beside", "agent", "open"] {
            assert_eq!(plain(id), "", "{id}: not the human's answer");
        }
        for id in ["human", "legacy"] {
            assert_eq!(plain(id), "q? Answer: a (go)\n");
            assert_eq!(brief(id), told(human, id, "a (go)"));
        }
        for id in ["J", "kept", "none"] {
            assert_eq!(brief(id), told(judge, id, "a (go)"));
        }
        assert_eq!(brief("optnone"), told(human, "optnone", "none"));
        for id in ["over", "beside"] {
            assert_eq!(brief(id), told(human, id, "b (stop)"));
        }
        let agent = "Another agent session, not the human, answered this";
        assert_eq!(brief("agent"), told(agent, "agent", "a (go)"));
        let hold = "The action it waited on is done, which answered this";
        assert_eq!(brief("hold"), told(hold, "hold", "done"));
        assert_eq!(brief("open"), "", "not answered");
        assert_eq!(
            decision_in(&root, &args(&["J", "--all"])).unwrap_err().0,
            EX_BAD_CALL
        );
    }

    fn run(a: &[&str]) -> Result<Out, String> {
        Call::parse(&args(a), SWITCHES).and_then(|c| dispatch(&c))
    }

    #[test]
    fn every_read_verb_is_one_main_serves_so_a_renamed_verb_cannot_linger() {
        const SELF_SERVED: &[&str] = &[
            "capability-keys",
            "live-sessions",
            "titles",
            "-h",
            "--help",
            "help",
        ];
        for v in READ_VERBS {
            assert!(
                STORE_VERBS.contains(v) || SELF_SERVED.contains(v),
                "not served: {v}"
            );
            assert!(
                !VERBS.iter().any(|(n, _)| n == v),
                "{v} is in VERBS, which never syncs"
            );
        }
        // NEGATIVE CONTROL: a write verb is served and is no read verb.
        assert!(STORE_VERBS.contains(&"post") && !READ_VERBS.contains(&"post"));
    }

    #[test]
    fn the_named_options_op_prints_each_named() {
        assert_eq!(
            run(&["named-options", "--", "a|b|c", "go with b"])
                .unwrap()
                .0,
            "b\n"
        );
        assert_eq!(
            run(&["named-options", "--", "a|b", "a new problem"])
                .unwrap()
                .0,
            ""
        );
        assert_eq!(
            run(&["named-options", "--", "a|b", "--b"]).unwrap().0,
            "b\n",
            "a text that opens with -- is a word"
        );
    }

    #[test]
    fn the_parked_and_drop_ops() {
        let s = Scratch::new("ask-store");
        let root = seed(&s);
        let r = root.to_string_lossy().into_owned();
        let b1 = format!("{r}/other/B1.md");
        assert_eq!(run(&["parked", "--", &b1]).unwrap().1, 0);
        assert_eq!(run(&["parked", &format!("{r}/demo/A1.md")]).unwrap().1, 1);
        assert_eq!(run(&["parked", "/no/such"]).unwrap().1, 1);
        let a2 = format!("{r}/demo/A2.md");
        assert_eq!(
            run(&["unset", "--", &a2, "answer", "answered_by"])
                .unwrap()
                .1,
            0
        );
        let left = std::fs::read_to_string(&a2).unwrap();
        assert!(
            !left.contains("answer:")
                && !left.contains("answered_by")
                && left.contains("option_notes: ship it|wait"),
            "{left}"
        );
        assert_eq!(
            run(&["unset", "--held", "--", &format!("{r}/demo/none.md"), "x"])
                .unwrap()
                .1,
            1
        );
        assert!(run(&["nope"]).is_err());
    }

    #[test]
    fn picks_keeps_the_answers_that_name_exactly_one_option() {
        let rows = "A\ta|b\tgo with b\nB\ta|b\ta or b\nC\tyes|no\tin session: No.\nD\tyes|no\tmaybe\nbad row\n";
        assert_eq!(picks(rows), "A\tb\nC\tno\n");
        assert_eq!(picks(""), "");
    }

    #[test]
    fn resumable_lists_answered_asks_whose_resume_has_not_run() {
        let s = Scratch::new("ask-resumable");
        let root = s.0.join("asks");
        let ask = |p: &str, body: &str| write(&root.join(p), body);
        ask(
            "alpha/R1.md",
            "id: R1\nproject: alpha\nstatus: answered\nresume: run: x\nanswer: go\n",
        );
        ask("alpha/R2.md", "id: R2\nproject: alpha\nstatus: answered\nresume: run: y\nresumed_at: 2026-12-08T00:00:00Z\n");
        ask(
            "alpha/R3.md",
            "id: R3\nproject: alpha\nstatus: pending\nresume: run: z\n",
        );
        ask(
            "alpha/R4.md",
            "id: R4\nproject: alpha\nstatus: answered\nanswer: go\n",
        );
        ask(
            "beta/R5.md",
            "id: R5\nproject: beta\nstatus: answered\nresume: run: w\nanswer: b\n",
        );
        let go = |a: &[&str]| resumable_in(&root, &args(a), || "alpha".into());
        assert_eq!(go(&["alpha"]), "R1\talpha\trun: x\tgo\n");
        assert_eq!(go(&[]), go(&["alpha"]), "no key: the caller's project");
        let mut all: Vec<_> = ids(&go(&["--all"])).iter().map(|s| s.to_string()).collect();
        all.sort();
        assert_eq!(all, ["R1", "R5"]);
        assert_eq!(go(&["nobody"]), "");
    }

    #[test]
    fn dropped_lists_cancelled_asks_newest_first_with_who_and_why() {
        let s = Scratch::new("ask-dropped");
        let root = s.0.join("asks");
        write(
            &root.join("alpha/D1.md"),
            "id: D1\nproject: alpha\nstatus: cancelled\nclosed_at: 2026-12-01T10:00:00+00:00\nclosed_reason: dup\nclosed_by: human\nquestion: old?\n",
        );
        write(
            &root.join("alpha/D2.md"),
            "id: D2\nproject: alpha\nstatus: cancelled\nclosed_at: 2026-12-02T10:00:00+00:00\nclosed_reason: stale\nquestion: new?\n",
        );
        write(
            &root.join("alpha/P1.md"),
            "id: P1\nproject: alpha\nstatus: pending\nquestion: open?\n",
        );
        write(
            &root.join("beta/D3.md"),
            "id: D3\nproject: beta\nstatus: cancelled\nclosed_at: 2026-12-03T10:00:00+00:00\nquestion: b?\n",
        );
        let go = |a: &[&str]| dropped_in(&root, &args(a), || "alpha".into());
        assert_eq!(
            go(&[]),
            "2026-12-02T10:00:00+00:00\t-\tstale\tD2\talpha\tnew?\n\
             2026-12-01T10:00:00+00:00\thuman\tdup\tD1\talpha\told?\n"
        );
        let all = go(&["--all"]);
        let order: Vec<_> = all.lines().filter_map(|l| l.split('\t').nth(3)).collect();
        assert_eq!(order, ["D3", "D2", "D1"]);
        // NEGATIVE CONTROL: a project with no dropped ask lists nothing.
        assert_eq!(go(&["nobody"]), "");
    }

    #[test]
    fn store_with_no_op_or_an_unknown_one_is_a_usage_error() {
        assert_eq!(store(&args(&[])), EX_USAGE);
        assert_eq!(store(&args(&["nope"])), EX_USAGE);
        assert_eq!(store(&args(&["parked"])), EX_USAGE, "needs a file");
    }
}
