//! The verbs of a trainee run after it ends, and of the batch review that reads its diff.
//!
//! `fleet-dispatch trainee-review <slug>`: the tail of a trainee's run (gateway.rs), outside its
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

use super::direct::{git, git_out, linked_base, restore};
use super::key_text;
use super::sys::{self, EndPaths, TOOL};
use super::trainee_gate::{file_ok, manifests};
use crate::ask::sys::{run, Opt};
use crate::queue::moveverbs::Ends;
use crate::runtypes::RunTypes;
use fleet_base::call::say;
use fleet_base::clock;
use fleet_base::json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `judged_by` of the run type a trainee's run is (run-types.json).
const JUDGE: &str = "trainee-review";

/// The end a provider refusal records (END_REASONS), the one whose reject stamps ladder_provider_end:.
const PROVIDER_END: &str = "provider";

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

/// The row back on the normal queue on claude, the note saying why. The reject is the trainee run's
/// rating, so its approval record goes (review_fix, trainee_run): the row Claude lands next is no
/// approved diff, and its close rates no trainee run ok (agent-queue move, trainee_outcome; ar-11913).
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
        "trainee_run=",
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
    let ends = match sys::end_lists() {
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

/// The staged diff against `base` into `patch`, byte for byte.
fn save_diff(base: &str, patch: &Path) -> bool {
    let Ok(out) = std::fs::File::create(patch) else {
        return false;
    };
    let mut cmd = Command::new("git");
    cmd.args(["diff", "--cached", "--binary", base])
        .stdout(Stdio::from(out));
    fleet_base::status(&mut cmd).is_ok_and(|s| s.success())
}

/// The first file the staged diff against `base` touches that the sandbox could not build. The
/// row's words need not name its files, so the diff is where that limit (no cargo or npm build) is
/// held. A deleted file, or a rename's source, is judged by its path alone.
fn unbuildable(repo: &str, base: &str) -> Option<String> {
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
fn reject_empty(slug: &str, it: &Value, nodiff: &str) -> i32 {
    let trainee = key_text(it, "trainee");
    let ends = match sys::end_lists() {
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

/// The lanes.yaml `trainee:` block's reviewer, empty with none or no answer.
fn reviewer() -> String {
    let r = run(&["model-lane", "trainee"], &Opt::quiet());
    fleet_base::json::parse(r.out.trim())
        .map(|v| key_text(&v, "reviewer_model"))
        .unwrap_or_default()
}

/// The item a review takes, a trainee's and still running, and the base of the linked worktree it
/// runs in; else why not, with the exit.
fn reviewable(slug: &str) -> Result<(Value, String), (String, i32)> {
    let Some(it) = sys::show(slug) else {
        return Err((format!("no queue item {slug}"), 1));
    };
    if key_text(&it, "trainee").is_empty() {
        return Err((format!("no trainee ran {slug}"), 2));
    }
    let state = key_text(&it, "state");
    if state != "running" {
        return Err((format!("{slug} is {state}, not running"), 2));
    }
    // The reset after a review discards what the diff saved, so it runs only in a linked worktree.
    let Some(base) = linked_base() else {
        let here = std::env::current_dir().unwrap_or_default();
        return Err((format!("{} is no linked worktree", here.display()), 1));
    };
    Ok((it, base))
}

/// The diff the run left against `base`, and that base, saved for the batch review: the patch.
fn save_run(slug: &str, trainee: &str, base: &str) -> Result<PathBuf, String> {
    let dir = sys::trainee_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return Err(format!("no {dir}"));
    }
    let patch = saved(slug, "patch");
    let kept = git(&["add", "-A"]) == 0
        && save_diff(base, &patch)
        && std::fs::write(saved(slug, "base"), format!("{base}\n")).is_ok();
    kept.then_some(patch)
        .ok_or_else(|| format!("could not save the diff {trainee} left on {slug}"))
}

/// The row to review, where the next batch review reads its diff.
fn park(slug: &str, trainee: &str, patch: &Path) -> Result<(), String> {
    let note = format!(
        "note=trainee {trainee} left a diff; the next trainee batch review lands it or sends the row back"
    );
    let parked = sys::queue_quiet(sys::queue(&["set", slug, &note])) == 0
        && sys::queue_quiet(sys::queue(&["move", slug, "review"])) == 0;
    let patch = patch.display();
    if !parked {
        let here = std::env::current_dir().unwrap_or_default();
        return Err(format!(
            "could not move {slug} to review; it stays running, its diff in {patch} and in {}",
            here.display()
        ));
    }
    say(
        TOOL,
        &format!("trainee-review: {slug}'s diff is {patch}; it waits for the next batch review"),
    );
    Ok(())
}

pub fn review_verb(args: &[String]) -> i32 {
    let refuse = |msg: String, rc: i32| {
        say(TOOL, &format!("trainee-review: {msg}"));
        rc
    };
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        return refuse("needs a slug".into(), 1);
    };
    let (it, base) = match reviewable(slug) {
        Ok(r) => r,
        Err((msg, rc)) => return refuse(msg, rc),
    };
    let trainee = key_text(&it, "trainee");
    // Read and removed before the diff is saved, so it never counts as the run's diff.
    let nodiff = take_no_diff(Path::new(".no-diff"));
    let patch = match save_run(slug, &trainee, &base) {
        Ok(p) => p,
        Err(msg) => return refuse(msg, 1),
    };
    if std::fs::metadata(&patch).map_or(true, |m| m.len() == 0) {
        return reject_empty(slug, &it, nodiff);
    }
    let repo = git_out(&["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let why = match unbuildable(&repo, &base) {
        Some(f) => Some(format!(
            "its diff touches {f}, which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it"
        )),
        None => reviewer()
            .is_empty()
            .then(|| "lanes.yaml names no trainee reviewer".to_string()),
    };
    // The worktree goes back to its base only once the row is rejected or waits in review: until
    // then it holds the diff too.
    let rc = match why {
        Some(why) => reject(slug, None, "", &why),
        None => park(slug, &trainee, &patch).map_or_else(|msg| refuse(msg, 1), |()| 0),
    };
    if rc == 0 {
        restore("trainee-review", &base);
    }
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(
                git(&[&["-C", repo][..], words].concat()),
                0,
                "git {words:?}"
            )
        };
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
