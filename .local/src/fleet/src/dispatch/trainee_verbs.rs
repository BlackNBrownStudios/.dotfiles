//! The verbs of a trainee run after it ends, outside its sandbox: direct-land (direct.rs) opens
//! the PR of a diff it left, and sends the row back here when it left none or touched a file the
//! sandbox could not build.
//!
//! `fleet-dispatch trainee-reject <slug> [--cause <c> | --end <e>] --why <text>`: the row goes back
//! to the normal queue on claude, the reason its note and its run's outcome; its `trainee:` stays,
//! so no trainee takes it again.

use super::direct::git_out;
use super::key_text;
use super::sys::{self, EndPaths, TOOL};
use super::trainee_gate::{file_ok, manifests};
use crate::child::{run, Opt};
use crate::queue::moveverbs::Ends;
use crate::runtypes::RunTypes;
use fleet_base::call::say;
use fleet_base::clock;
use fleet_base::json::Value;

/// The end a provider refusal records (END_REASONS), the one whose reject stamps ladder_provider_end:.
const PROVIDER_END: &str = "provider";

/// Why the run's session ended (item_end), read where the run ran: direct-land runs there, so the
/// item's host is dropped.
fn ended(it: &Value) -> String {
    let mut here = it.clone();
    if let Value::Obj(kv) = &mut here {
        kv.retain(|(k, _)| k != "host");
    }
    super::runend::item_end(&here, &EndPaths::from_env(), "").unwrap_or_default()
}

/// The reject reason for a run that left no diff: what ended its session when that was not the
/// model finishing its turn, else that it stopped with no diff and no .no-diff it could read, with
/// the end it had. The rollup counts "stopped with no diff and" as one cause (ar-4265, PR #3989).
/// A turn ended on a test still running is the model's miss, rated as one.
fn empty_why(trainee: &str, nodiff: &str, end: &str, ends: &Ends) -> String {
    let did = match (nodiff, ends.said(end)) {
        ("already-fixed", _) => {
            " found the task already fixed in the code (already-fixed)".to_string()
        }
        ("blocked", _) => {
            " could not do the task without a human decision or access it lacks (blocked)"
                .to_string()
        }
        (_, Some(said)) => format!("'s {said}"),
        _ => {
            let marker = if nodiff == "other" {
                "a .no-diff the review cannot read: its first word is neither already-fixed nor blocked"
            } else {
                "no .no-diff marker"
            };
            let end = if end.is_empty() { "not found" } else { end };
            return format!("{trainee} stopped with no diff and {marker} (session end: {end})");
        }
    };
    format!("{trainee}{did}, with no diff")
}

/// File the outcome on the trainee's model-lane run. The item can name a run (lane_run) that
/// model-lane's log lacks: 8 items of 12-16..12-18 do (ar-10328), and every `model-lane outcome` on
/// one fails "no run". The item is the evidence the run happened (its `trainee:` pair, its
/// lane_run), so such a run is logged again under its id and the outcome filed on that, for a redo
/// or failed outcome only (an unrated one needs no run to count); the log line names the lost id.
fn file_outcome(id: &str, it: &Value, outcome: &str, why: &str, cause: &str) -> bool {
    let words = [
        "model-lane",
        "outcome",
        id,
        outcome,
        "--why",
        why,
        "--cause",
        cause,
    ];
    let o = Opt {
        capture_err: true,
        ..Opt::default()
    };
    let r = run(&words, &o);
    if r.ok() {
        return true;
    }
    if !r.err.contains(&format!("no run {id}")) || !matches!(outcome, "redo" | "failed") {
        return false;
    }
    let pair = key_text(it, "trainee");
    let (harness, model) = pair.split_once(':').unwrap_or((&pair, &pair));
    if harness.is_empty() || model.is_empty() {
        return false;
    }
    let slug = key_text(it, "slug");
    sys::logline(&format!(
        "model-lane has no run {id} for {slug}; logging it again as trainee {harness}:{model}, then filing the outcome"
    ));
    let headline = crate::queue::store::headline(it);
    let mut log = vec![
        "model-lane",
        "log",
        "--id",
        id,
        "--item",
        &slug,
        "--task",
        &headline,
        "--lane",
        "trainee",
        "--by",
        "rule",
        "--picked",
        model,
        "--ran",
        model,
        "--harness",
        harness,
    ];
    let class = format!("{}/{}", key_text(it, "type"), key_text(it, "size"));
    if !class.starts_with('/') && !class.ends_with('/') {
        log.extend(["--class", &class]);
    }
    run(&log, &Opt::silent()).ok() && run(&words, &Opt::silent()).ok()
}

/// The row back on the normal queue on claude, the note saying why. Its review_fix goes, which
/// fleet-bench counts as an approved diff: the one Claude lands next is not that diff.
/// A provider end also stamps ladder_provider_end:, which outlives the end_reason: the next start clears:
/// provider_hold_scan holds the trainee's source from it, even once a kick has started the row on claude
/// before any pass read it queued (ar-10063 restarted 3 minutes after its end and held nothing, ar-11966).
fn requeue(slug: &str, note: &str, cause: &str, end: &str) -> bool {
    let note = format!("note={note}");
    let stamp = format!("ladder_provider_end={}", clock::utc_z(clock::now()));
    let mut set = vec![
        "set",
        slug,
        "agent=claude",
        "model=",
        "pin=",
        "routed=",
        "review_fix=",
        &note,
    ];
    if end == PROVIDER_END {
        set.push(&stamp);
    }
    let mut moved = vec!["move", slug, "queued"];
    if !cause.is_empty() {
        moved.extend(["--cause", cause]);
    }
    if !end.is_empty() {
        moved.extend(["--end", end]);
    }
    sys::queue_quiet(sys::queue(&set)) == 0 && sys::queue_quiet(sys::queue(&moved)) == 0
}

/// The cause a reject files and its outcome, or why its flags are refused, with the exit.
/// `--cause` is the requeue's cause (MOVE_CAUSES, reject when absent); an UNRATED_CAUSES one
/// (already-fixed, blocked: a no-diff run that says why) files the run unrated, so it is no reject
/// for first-attempt approval or the rollup. `--end` (the trainee profile's outside_ends) is a run
/// that ended outside the model: filed unrated with that end as the cause, never a redo.
fn cause_of(
    cause: Option<&str>,
    end: &str,
    ends: &Ends,
) -> Result<(String, &'static str), (String, i32)> {
    let (cause, outcome) = if end.is_empty() {
        let cause = cause.unwrap_or("reject");
        if !ends.causes().iter().any(|c| c == cause) {
            let all = ends.causes().join(" ");
            return Err((format!("--cause is one of {all}, not {cause}"), 2));
        }
        (cause, "redo")
    } else {
        if cause.is_some() {
            return Err(("--end and --cause name the same thing: give one".into(), 2));
        }
        let types = RunTypes::load(&sys::run_types()).map_err(|e| (e, 1))?;
        let outside = types.outside_ends("trainee");
        if !outside.contains(&end) {
            let all = outside.join(" ");
            return Err((format!("--end is one of {all}, not {end}"), 2));
        }
        (end, "unrated")
    };
    let outcome = if ends.unrated_cause(cause) {
        "unrated"
    } else {
        outcome
    };
    Ok((cause.to_string(), outcome))
}

fn reject(slug: &str, cause: Option<&str>, end: &str, why: &str) -> i32 {
    let refuse = |msg: String, rc: i32| {
        say(TOOL, &format!("trainee-reject: {msg}"));
        rc
    };
    let ends = match crate::queue::moveverbs::Ends::local() {
        Ok(e) => e,
        Err(e) => return refuse(e, 1),
    };
    let (cause, outcome) = match cause_of(cause, end, &ends) {
        Ok(c) => c,
        Err((msg, rc)) => return refuse(msg, rc),
    };
    // the move files an UNRATED_ENDS end unrated by itself, and takes no cause for it
    let back = if ends.unrated_end(end) { "" } else { &cause };
    let Some(it) = sys::show(slug) else {
        return refuse(format!("no queue item {slug}"), 1);
    };
    let trainee = key_text(&it, "trainee");
    if trainee.is_empty() {
        return refuse(format!("no trainee ran {slug}"), 2);
    }
    // The why goes on the trainee's run, the reject reason `model-lane score` prints per pair; the
    // requeue below files the same redo again, which model-lane checks no bar for twice.
    let id = key_text(&it, "lane_run");
    if !id.is_empty() && !file_outcome(&id, &it, outcome, why, &cause) {
        sys::logline(&format!(
            "model-lane outcome {id} {outcome} failed; {slug}'s reject reason is in its note only"
        ));
    }
    let note = format!("trainee {trainee} rejected: {why}");
    if !requeue(slug, &note, back, end) {
        return refuse(format!("could not send {slug} back to the queue"), 1);
    }
    say(
        TOOL,
        &format!("trainee-reject: {slug} is back in the queue, on claude: {why}"),
    );
    0
}

pub fn reject_verb(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        say(TOOL, "trainee-reject: needs a slug");
        return 1;
    };
    let (mut cause, mut end) = (None, "");
    let mut rest = args[1..].iter().map(String::as_str);
    let mut word = rest.next();
    while let Some(flag @ ("--cause" | "--end")) = word {
        let value = rest.next().unwrap_or("");
        if flag == "--cause" {
            cause = Some(value);
        } else {
            end = value;
        }
        word = rest.next();
    }
    let why = rest
        .next()
        .filter(|w| word == Some("--why") && !w.is_empty());
    let Some(why) = why else {
        say(TOOL, "trainee-reject: needs --why \"<one line>\"");
        return 2;
    };
    reject(slug, cause, end, why)
}

/// The first file the staged diff against `base` touches that the sandbox could not build. The
/// row's words need not name its files, so the diff is where that limit (no cargo or npm build) is
/// held. A deleted file, or a rename's source, is judged by its path alone.
pub(super) fn unbuildable(repo: &str, base: &str) -> Option<String> {
    let trees = manifests(repo);
    // --no-renames lists a rename's source too, and -z keeps a path with non-ASCII bytes unquoted.
    let names = git_out(&[
        "-C",
        repo,
        "diff",
        "--cached",
        "--name-only",
        "--no-renames",
        "-z",
        base,
    ])
    .unwrap_or_default();
    names
        .split('\0')
        .find(|f| !f.is_empty() && !file_ok(repo, f, &trees))
        .map(String::from)
}

/// The reject of a run that left no diff, by what it declared or how its session ended.
pub(super) fn reject_empty(slug: &str, it: &Value, nodiff: &str) -> i32 {
    let trainee = key_text(it, "trainee");
    let ends = match crate::queue::moveverbs::Ends::local() {
        Ok(e) => e,
        Err(e) => {
            say(TOOL, &e);
            return 1;
        }
    };
    if matches!(nodiff, "already-fixed" | "blocked") {
        let why = empty_why(&trainee, nodiff, "", &ends);
        return reject(slug, Some(nodiff), "", &why);
    }
    let end = ended(it);
    let types = match RunTypes::load(&sys::run_types()) {
        Ok(t) => t,
        Err(e) => {
            say(TOOL, &e);
            return 1;
        }
    };
    let why = empty_why(&trainee, nodiff, &end, &ends);
    // A run that ended outside the model is queued again unrated, never filed as the trainee's redo.
    let outside = types.item_outside_end(&it.to_json(), &end);
    reject(slug, None, if outside { &end } else { "" }, &why)
}

/// The reject of a run whose staged diff touches `file`, which the sandbox could not build.
pub(super) fn reject_unbuildable(slug: &str, file: &str) -> i32 {
    let why = format!(
        "its diff touches {file}, which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it"
    );
    reject(slug, None, "", &why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn an_empty_run_names_what_ended_it() {
        // the real lists: the words for an end have one copy
        let ends = Ends::parse(include_str!("../../../../lib/end-reasons.conf"));
        assert_eq!(
            empty_why("h:m", "blocked", "", &ends),
            "h:m could not do the task without a human decision or access it lacks (blocked), with no diff"
        );
        assert_eq!(
            empty_why("h:m", "", "cut", &ends),
            "h:m's session was cut off mid-work (end cut), with no diff"
        );
        assert_eq!(
            empty_why("h:m", "", "", &ends),
            "h:m stopped with no diff and no .no-diff marker (session end: not found)"
        );
    }

    #[test]
    fn a_cause_is_a_listed_one_and_an_unrated_one_scores_nothing() {
        let ends = Ends::parse("MOVE_CAUSES='reject blocked'\nUNRATED_CAUSES='blocked'\n");
        assert_eq!(cause_of(None, "", &ends), Ok(("reject".into(), "redo")));
        assert_eq!(
            cause_of(Some("blocked"), "", &ends),
            Ok(("blocked".into(), "unrated"))
        );
        assert_eq!(cause_of(Some("nope"), "", &ends).map_err(|e| e.1), Err(2));
        assert_eq!(
            cause_of(Some("reject"), "cut", &ends).map_err(|e| e.1),
            Err(2)
        );
    }

    #[test]
    fn a_diff_is_held_to_what_the_sandbox_builds() {
        let dir = std::env::temp_dir().join(format!("fleet-unbuildable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crate/src")).expect("repo");
        std::fs::create_dir_all(dir.join("web")).expect("repo");
        let repo = dir.to_str().expect("utf-8 temp dir");
        let write = |f: &str, t: &str| std::fs::write(dir.join(f), t).expect("write");
        let run = |words: &[&str]| {
            agent_core::git_fixture::git(repo, words);
        };
        write("setup", "#!/bin/sh\n");
        write("crate/Cargo.toml", "[package]\n");
        write("crate/src/main.rs", "fn main() {}\n");
        run(&["init", "-q"]);
        run(&["add", "-A"]);
        run(&["commit", "-qm", "base"]);
        write("setup", "#!/bin/sh\necho there\n");
        write("crate/README.md", "crate\n");
        run(&["add", "-A"]);
        assert_eq!(unbuildable(repo, "HEAD"), None);
        write("crate/src/main.rs", "fn main() {} // x\n");
        run(&["add", "-A"]);
        assert_eq!(
            unbuildable(repo, "HEAD").as_deref(),
            Some("crate/src/main.rs")
        );
        // A manifest the diff adds puts its own tree out of reach too.
        run(&["reset", "-q", "--hard"]);
        write("web/build.sh", "#!/bin/sh\n");
        run(&["add", "-A"]);
        assert_eq!(unbuildable(repo, "HEAD"), None);
        write("web/package.json", "{}\n");
        run(&["add", "-A"]);
        assert_eq!(unbuildable(repo, "HEAD").as_deref(), Some("web/build.sh"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reject_with_no_slug_or_no_reason_moves_nothing() {
        // Any queue call is one this script does not answer.
        let _s = Script::new();
        let rc = |a: &[&str]| reject_verb(&a.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!((rc(&[]), rc(&[""])), (1, 1));
        for bad in [
            &["s"][..],
            &["s", "--why"],
            &["s", "--why", ""],
            &["s", "--cause", "x"],
            &["s", "--because", "x"],
            &["s", "--cause", "x", "--end", "y", "--because", "z"],
        ] {
            assert_eq!(rc(bad), 2, "{bad:?}");
        }
    }

    #[test]
    fn a_rejected_run_goes_back_to_queued_on_claude_with_its_cause_and_end() {
        let s = Script::new();
        s.ok("agent-queue", "");
        assert!(requeue("s", "why", "reject", "stopped"));
        let log = s.log();
        assert_eq!(
            log,
            [
                "agent-queue set s agent=claude model= pin= routed= review_fix= note=why",
                "agent-queue move s queued --cause reject --end stopped"
            ]
        );
        drop(s);
        // A provider's refusal is stamped, so the ladder skips that source; an empty cause or end is no flag.
        let s = Script::new();
        s.ok("agent-queue", "");
        assert!(requeue("s", "why", "", PROVIDER_END));
        assert_eq!(s.count("ladder_provider_end="), 1, "{:?}", s.log());
        assert_eq!(s.count("--cause"), 0);
        drop(s);
        let s = Script::new();
        s.ok("agent-queue", "");
        assert!(requeue("s", "why", "", ""));
        assert_eq!(s.log()[1], "agent-queue move s queued");
    }

    #[test]
    fn a_requeue_the_queue_refuses_is_no_requeue() {
        let s = Script::new();
        s.on("agent-queue set", 1, "", "locked");
        // The move is not asked for: the item would start again on the harness that failed it.
        assert!(!requeue("s", "why", "reject", ""));
        assert_eq!(s.count("agent-queue move"), 0);
        drop(s);
        let s = Script::new();
        s.ok("agent-queue set", "")
            .on("agent-queue move", 1, "", "no");
        assert!(!requeue("s", "why", "reject", ""));
    }
}
