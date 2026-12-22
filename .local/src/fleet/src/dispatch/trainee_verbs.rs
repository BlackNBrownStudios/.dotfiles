//! The verbs of a trainee run after it ends, and of the batch review that reads its diff.
//!
//! `fleet-dispatch trainee-review <slug>`: the tail of a trainee's run (gateway_launch), outside its
//! sandbox, in its worktree. The diff it left becomes TRAINEE_DIR/<slug>.patch beside its base
//! (<slug>.base), the worktree goes back to that base so wt reaps it, and the row waits in review,
//! where reap leaves an item with a note, for the next batch review (trainee_batch_start). No diff,
//! a diff the sandbox could not build, or no reviewer lane (lanes.yaml trainee:) is a reject.
//!
//! `fleet-dispatch trainee-reject <slug> [--cause <c> | --end <e>] --why <text>`: the row goes back
//! to the normal queue on claude, the reason its note and its run's outcome; its `trainee:` stays,
//! so no trainee takes it again.
//!
//! `fleet-dispatch trainee-patch <slug>`: the base commit, then the diff, of a run that waits for
//! review here; the dispatching machine reads a fleet worker's run through it (trainee_fetch).

use super::sys::{self, EndPaths, TOOL};
use super::trainee_gate::{file_ok, manifests};
use crate::ask::sys::{run, Opt};
use crate::call::say;
use crate::json::Value;
use crate::queue::moveverbs::Ends;
use crate::runtypes::RunTypes;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `judged_by` of the run type a trainee's run is (run-types.json).
const JUDGE: &str = "trainee-review";

fn text(it: &Value, key: &str) -> String {
    super::key_text(it, key)
}

fn saved(slug: &str, ext: &str) -> PathBuf {
    Path::new(&sys::trainee_dir()).join(format!("{slug}.{ext}"))
}

pub fn patch_verb(args: &[String]) -> i32 {
    let slug = args.first().map_or("", String::as_str);
    let word = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
    if slug.is_empty() || !slug.bytes().all(word) {
        say(TOOL, "trainee-patch: no slug");
        return 2;
    }
    let read = |ext| {
        std::fs::read(saved(slug, ext))
            .ok()
            .filter(|b| !b.is_empty())
    };
    let (Some(patch), Some(base)) = (read("patch"), read("base")) else {
        return 1;
    };
    let mut out = std::io::stdout();
    let first = base.split(|b| *b == b'\n').next().unwrap_or_default();
    let done = out
        .write_all(first)
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.write_all(&patch))
        .and_then(|()| out.flush());
    i32::from(done.is_err())
}

/// The kind of no-diff the run declared in `file`'s first line, the file then removed so it never
/// counts as the run's diff; empty with no file.
fn take_no_diff(file: &Path) -> &'static str {
    if !file.is_file() {
        return "";
    }
    let text = std::fs::read(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    super::trainee::no_diff_kind(text.split(|b| *b == b'\n').next().unwrap_or_default())
}

/// Why the run's session ended (item_end), read where the run ran: the review runs there, so the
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
fn empty_why(trainee: &str, nodiff: &str, end: &str) -> String {
    let did = match (nodiff, end) {
        ("already-fixed", _) => " found the task already fixed in the code (already-fixed)",
        ("blocked", _) => " could not do the task without a human decision or access it lacks (blocked)",
        (_, "provider") => "'s session ended on a provider refusal or error (end provider: a rate limit, budget or provider fault)",
        (_, "refused") => "'s session ended on the provider refusing its key (end refused)",
        (_, "limit") => "'s session ended on a usage limit (end limit)",
        (_, "timeout") => "'s session ran out its harness timeout (end timeout)",
        (_, "cut") => "'s session was cut off mid-work (end cut)",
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
    let pair = text(it, "trainee");
    let (harness, model) = pair.split_once(':').unwrap_or((&pair, &pair));
    if harness.is_empty() || model.is_empty() {
        return false;
    }
    let slug = text(it, "slug");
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
    let class = format!("{}/{}", text(it, "type"), text(it, "size"));
    if !class.starts_with('/') && !class.ends_with('/') {
        log.extend(["--class", &class]);
    }
    run(&log, &Opt::silent()).ok() && run(&words, &Opt::silent()).ok()
}

/// The row back on the normal queue on claude, the note saying why.
fn requeue(slug: &str, note: &str, cause: &str, end: &str) -> bool {
    let note = format!("note={note}");
    let set = [
        "set",
        slug,
        "agent=claude",
        "model=",
        "pin=",
        "routed=",
        &note,
    ];
    let mut moved = vec!["move", slug, "queued"];
    if !cause.is_empty() {
        moved.extend(["--cause", cause]);
    }
    if !end.is_empty() {
        moved.extend(["--end", end]);
    }
    sys::queue_quiet(sys::queue(&set)) == 0 && sys::queue_quiet(sys::queue(&moved)) == 0
}

/// lib/end-reasons.conf, the one copy of the end lists, beside this checkout's bash.
fn end_lists() -> Result<Ends, String> {
    let p = crate::front::local()?.join("lib/end-reasons.conf");
    std::fs::read_to_string(&p)
        .map(|t| Ends::parse(&t))
        .map_err(|e| format!("cannot read {}: {e}", p.display()))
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
        let Some(kind) = types.by_judge(JUDGE) else {
            return Err((format!("no run type is judged by '{JUDGE}'"), 1));
        };
        let outside = types.outside_ends(kind);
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
    let ends = match end_lists() {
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
    let trainee = text(&it, "trainee");
    if trainee.is_empty() {
        return refuse(format!("no trainee ran {slug}"), 2);
    }
    // The why goes on the trainee's run, the reject reason `model-lane score` prints per pair; the
    // requeue below files the same redo again, which model-lane checks no bar for twice.
    let id = text(&it, "lane_run");
    if !id.is_empty() && !file_outcome(&id, &it, outcome, why, &cause) {
        sys::logline(&format!(
            "model-lane outcome {id} {outcome} failed; {slug}'s reject reason is in its note only"
        ));
    }
    let note = format!("trainee {trainee} rejected: {why}");
    if !requeue(slug, &note, back, end) {
        return refuse(format!("could not send {slug} back to the queue"), 1);
    }
    let _ = std::fs::remove_file(saved(slug, "patch"));
    let _ = std::fs::remove_file(saved(slug, "base"));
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

/// git, what it prints shown in the pane.
fn git(words: &[&str]) -> bool {
    let mut w = vec!["git"];
    w.extend_from_slice(words);
    sys::shown(&w) == 0
}

fn git_line(words: &[&str]) -> String {
    let mut w = vec!["git"];
    w.extend_from_slice(words);
    sys::read(&w, None).out
}

/// Put the worktree back at its base, saying so when it cannot.
fn restore(base: &str) {
    if git(&["reset", "-q", "--hard", base]) && git(&["clean", "-fdq"]) {
        return;
    }
    let here = std::env::current_dir().unwrap_or_default();
    say(
        TOOL,
        &format!(
            "trainee-review: could not put {} back at {base}, so wt reap leaves it",
            here.display()
        ),
    );
}

/// The staged diff against `base` into `patch`, byte for byte.
fn save_diff(base: &str, patch: &Path) -> bool {
    let Ok(out) = std::fs::File::create(patch) else {
        return false;
    };
    let mut cmd = Command::new("git");
    cmd.args(["diff", "--cached", "--binary", base])
        .stdout(Stdio::from(out));
    crate::status(&mut cmd).is_ok_and(|s| s.success())
}

/// The first file the staged diff against `base` touches that the sandbox could not build. The
/// row's words need not name its files, so the diff is where that limit (no cargo or npm build) is
/// held. A deleted file, or a rename's source, is judged by its path alone.
fn unbuildable(repo: &str, base: &str) -> Option<String> {
    let trees = manifests(repo);
    // --no-renames lists a rename's source too, and -z keeps a path with non-ASCII bytes unquoted.
    let names = git_line(&[
        "-C",
        repo,
        "diff",
        "--cached",
        "--name-only",
        "--no-renames",
        "-z",
        base,
    ]);
    names
        .split('\0')
        .find(|f| !f.is_empty() && !file_ok(repo, f, &trees))
        .map(String::from)
}

/// The reject of a run that left no diff, by what it declared or how its session ended.
fn reject_empty(slug: &str, it: &Value, nodiff: &str) -> i32 {
    let trainee = text(it, "trainee");
    if matches!(nodiff, "already-fixed" | "blocked") {
        return reject(slug, Some(nodiff), "", &empty_why(&trainee, nodiff, ""));
    }
    let end = ended(it);
    let types = match RunTypes::load(&sys::run_types()) {
        Ok(t) => t,
        Err(e) => {
            say(TOOL, &e);
            return 1;
        }
    };
    let why = empty_why(&trainee, nodiff, &end);
    // A run that ended outside the model is queued again unrated, never filed as the trainee's redo.
    if types.item_outside_end(&it.to_json(), &end) {
        reject(slug, None, &end, &why)
    } else {
        reject(slug, None, "", &why)
    }
}

/// The lanes.yaml `trainee:` block's reviewer, empty with none or no answer.
fn reviewer() -> String {
    let r = run(&["model-lane", "trainee"], &Opt::quiet());
    crate::json::parse(r.out.trim())
        .map(|v| text(&v, "reviewer_model"))
        .unwrap_or_default()
}

pub fn review_verb(args: &[String]) -> i32 {
    let refuse = |msg: String, rc: i32| {
        say(TOOL, &format!("trainee-review: {msg}"));
        rc
    };
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return refuse("needs a slug".into(), 1);
    };
    let Some(it) = sys::show(slug) else {
        return refuse(format!("no queue item {slug}"), 1);
    };
    let trainee = text(&it, "trainee");
    if trainee.is_empty() {
        return refuse(format!("no trainee ran {slug}"), 2);
    }
    let state = text(&it, "state");
    if state != "running" {
        return refuse(format!("{slug} is {state}, not running"), 2);
    }
    // The reset below discards what the diff saved, so it runs only in a linked worktree.
    let Some(base) = super::direct::linked_base() else {
        let here = std::env::current_dir().unwrap_or_default();
        return refuse(format!("{} is no linked worktree", here.display()), 1);
    };
    // Read and removed before the diff is saved, so it never counts as the run's diff.
    let nodiff = take_no_diff(Path::new(".no-diff"));
    let dir = sys::trainee_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return refuse(format!("no {dir}"), 1);
    }
    let patch = saved(slug, "patch");
    if !(git(&["add", "-A"])
        && save_diff(&base, &patch)
        && std::fs::write(saved(slug, "base"), format!("{base}\n")).is_ok())
    {
        return refuse(
            format!("could not save the diff {trainee} left on {slug}"),
            1,
        );
    }
    if std::fs::metadata(&patch).map_or(true, |m| m.len() == 0) {
        return reject_empty(slug, &it, nodiff);
    }
    let repo = git_line(&["rev-parse", "--show-toplevel"]);
    if let Some(f) = unbuildable(&repo, &base) {
        let why = format!(
            "its diff touches {f}, which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it"
        );
        // A reject that fails leaves the item running, and the worktree keeps the diff.
        let rc = reject(slug, None, "", &why);
        if rc == 0 {
            restore(&base);
        }
        return rc;
    }
    // The worktree goes back to its base only once the row waits in review: until then it holds the
    // diff too.
    if reviewer().is_empty() {
        let rc = reject(slug, None, "", "lanes.yaml names no trainee reviewer");
        if rc != 0 {
            return rc;
        }
    } else {
        let note = format!(
            "note=trainee {trainee} left a diff; the next trainee batch review lands it or sends the row back"
        );
        let parked = sys::queue_quiet(sys::queue(&["set", slug, &note])) == 0
            && sys::queue_quiet(sys::queue(&["move", slug, "review"])) == 0;
        let patch = patch.display();
        if !parked {
            let here = std::env::current_dir().unwrap_or_default();
            return refuse(
                format!(
                    "could not move {slug} to review; it stays running, its diff in {patch} and in {}",
                    here.display()
                ),
                1,
            );
        }
        say(
            TOOL,
            &format!(
                "trainee-review: {slug}'s diff is {patch}; it waits for the next batch review"
            ),
        );
    }
    restore(&base);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_run_names_what_ended_it() {
        assert_eq!(
            empty_why("h:m", "blocked", ""),
            "h:m could not do the task without a human decision or access it lacks (blocked), with no diff"
        );
        assert_eq!(
            empty_why("h:m", "", "cut"),
            "h:m's session was cut off mid-work (end cut), with no diff"
        );
        assert_eq!(
            empty_why("h:m", "", ""),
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
        let run =
            |words: &[&str]| assert!(git(&[&["-C", repo][..], words].concat()), "git {words:?}");
        write("setup", "#!/bin/sh\n");
        write("crate/Cargo.toml", "[package]\n");
        write("crate/src/main.rs", "fn main() {}\n");
        run(&["init", "-q"]);
        run(&["add", "-A"]);
        run(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "base",
        ]);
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
}
