//! A row's stop and edit probes: the API Error stop a row reads from it (api_error_stop), the
//! STALLED reason a stopped turn gives a row's bucket (stopped_bucket), the unlanded work a session
//! left in other repositories it edited (edited_work_blockers), and a red item's held close
//! reworded as the watch it waits on (watch_wait_text).

use super::bucket::{self, Facts, Rule};
use super::gitfacts::{self, Checkout};
use super::health::{self, Rules};
use super::pass::Pass;
use super::{git, tasks};
use crate::claude_end::claude_end;
use crate::queue::redclose::{self, Progs};
use fleet_base::ere;
use fleet_base::json;
use std::io::Write;
use std::path::Path;

/// `read -r` of `n` fields from the first line of `s`, split on the `sep` characters as bash splits
/// on IFS whitespace: runs of them fold, the last field takes the rest with its trailing ones
/// trimmed, and a field past the line's end is empty.
fn read_fields(s: &str, n: usize, sep: &[char]) -> Vec<String> {
    let mut rest = s.lines().next().unwrap_or("").trim_matches(sep);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        if i + 1 == n {
            out.push(rest.to_string());
            break;
        }
        let (field, tail) = rest.split_once(sep).unwrap_or((rest, ""));
        out.push(field.to_string());
        rest = tail.trim_start_matches(sep);
    }
    out
}

/// api_error_stop: `<code>\t<minute>` when a turn ended on a provider's API Error, read from
/// `end` (a worker's row carries its claude_end line, read there, since its transcript is not
/// here) or else from transcript text `tx`; None for any other end. A turn that ends on one sits
/// at an idle prompt whose last tool may read as a wait, so a row has to say it stopped.
pub fn api_error_stop(tx: Option<&str>, end: &str) -> Option<String> {
    let (why, code, at) = if end.is_empty() {
        let e = claude_end(tx?)?;
        let code = if e.code.is_empty() {
            "-".into()
        } else {
            e.code
        };
        (e.reason.to_string(), code, e.at)
    } else {
        let f = read_fields(end, 3, &['\t']);
        (f[0].clone(), f[1].clone(), f[2].clone())
    };
    (why == "provider").then(|| format!("{code}\t{at}"))
}

/// stopped_bucket: `<STALLED reason>\t<minute>` when a row whose bucket reads WORKING, or STALLED,
/// LANDED or UNCLEAR on a clean checkout, ended its turn on an API Error (api_error_stop); else,
/// for WORKING or a STALLED with no CI red (`red` is `-`) other than a conflicting or red PR, when
/// its resume killed a background gate before it finished (tasks::resume_killed_gate, over the
/// time-use conf `conf` reads). None otherwise, and for a worker's row (no transcript), which
/// carries only the API Error stop. `tx` reads the transcript, called only for a bucket that can
/// stop, so a row whose bucket cannot costs no read.
pub fn stopped_bucket(
    tx: impl FnOnce() -> Option<String>,
    bucket: &str,
    red: &str,
    end: &str,
    conf: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let clean = |p: &str| {
        bucket
            .strip_prefix(p)
            .is_some_and(|r| r.contains("clean, nothing on the branch"))
    };
    let api =
        bucket.starts_with("WORKING") || ["STALLED", "LANDED", "UNCLEAR"].into_iter().any(clean);
    let pr_fault = |suffix: &str| {
        bucket
            .strip_prefix("STALLED PR #")
            .is_some_and(|r| r.ends_with(suffix))
    };
    let resumes = bucket.starts_with("WORKING")
        || (bucket.starts_with("STALLED")
            && !pr_fault(" conflicts with the default branch")
            && !pr_fault(" CI red")
            && red == "-");
    if !api && !resumes {
        return None;
    }
    let tx = tx();
    if api {
        if let Some(s) = api_error_stop(tx.as_deref(), end) {
            return Some(format!("STALLED turn ended on API Error {s}"));
        }
    }
    if !resumes {
        return None;
    }
    let (k, at) = tasks::resume_killed_gate(tx.as_deref()?, &conf()?)?;
    let (kind, what) = k.split_once(' ').unwrap_or((k.as_str(), k.as_str()));
    Some(format!(
        "STALLED resume killed its background {kind} ({what}) before it finished\t{at}"
    ))
}

/// The checkout a row edits from and what it edited, for edited_work_blockers.
pub struct Edits<'a> {
    /// The row's working directory.
    pub cwd: &'a str,
    /// The paths it edited, one per line.
    pub edited: &'a str,
    /// Its session id, the owner a merge that turned main red is filed under.
    pub sid: &'a str,
    /// The stores' roots (":<root>:<root>:"), which store-sync lands on its own (#2719, ar-3883).
    pub tops: &'a str,
}

/// The toplevels of the absolute `edited` paths, sorted and unique: each path's nearest directory
/// that still exists.
fn edited_tops(edited: &str) -> Vec<String> {
    let mut dirs: Vec<&Path> = edited
        .lines()
        .filter(|l| l.starts_with('/'))
        .map(|l| {
            let mut d = Path::new(l).parent().unwrap_or(Path::new("/"));
            while !d.is_dir() {
                match d.parent() {
                    Some(up) => d = up,
                    None => break,
                }
            }
            d
        })
        .collect();
    dirs.sort();
    dirs.dedup();
    let mut tops: Vec<String> = dirs
        .iter()
        .filter_map(|d| crate::sessions::waits::top_of(&d.to_string_lossy()))
        .filter(|t| !t.is_empty())
        .collect();
    tops.sort_by(|a, b| ere::collate(a, b));
    tops.dedup();
    tops
}

/// edited_work_blockers: `<WORKING|STALLED> unlanded work in <dir>: <why>; ...` for the other
/// repositories this session edited that hold work it has not landed, empty when none. It never
/// scans an unrelated sibling worktree or counts its work as ours, nor a store store-sync lands,
/// nor a submodule pointer there it did not move (git facts' foreign pin). A merged PR that main's
/// red names (health::main_blame) is a blocker too, and its repo's owner is filed under the
/// session in the pass's `owners`. The kind is STALLED when any such repo's own bucket would be.
pub fn edited_work_blockers(p: &Pass, rules: &Rules, rule: &Rule, e: &Edits) -> String {
    edited_with(rule, e, &mut |dir| {
        let checkout = Checkout {
            dir,
            edited: e.edited,
            foreign: "1",
            own: "",
            tops: e.tops,
        };
        let f = read_fields(&gitfacts::git_facts(p, &checkout), 15, &[' ', '\t', '\n']);
        let red = if f[4] == "MERGED" {
            merged_red(p, rules, e, dir, &f[3])
        } else {
            None
        };
        (f, red.unwrap_or_else(|| "-".into()))
    })
}

/// The red workflows of `dir`'s main whose suspects name merged PR `pr`, None when main is not red
/// or none names it; a blamed one files the repo's owner under the session in the pass's `owners`.
fn merged_red(p: &Pass, rules: &Rules, e: &Edits, dir: &str, pr: &str) -> Option<String> {
    let health = health::main_health(p, dir, rules);
    if health.split('\t').next() != Some("RED") {
        return None;
    }
    let workflows = health::main_blame(p, dir, pr, rules)?;
    if !e.sid.is_empty() && !p.cache.is_empty() {
        let slug = git::repo_slug(dir, p.cache).unwrap_or_default();
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p.file("owners"))
            .and_then(|mut o| writeln!(o, "{slug}\t{}", e.sid));
    }
    Some(workflows)
}

/// edited_work_blockers' rule over each edited repository but the cwd's and the stores':
/// `read` gives a repository's 15 git facts and its main red (`-` for none).
fn edited_with(
    rule: &Rule,
    e: &Edits,
    read: &mut dyn FnMut(&str) -> (Vec<String>, String),
) -> String {
    if e.edited.is_empty() {
        return String::new();
    }
    let top = crate::sessions::waits::top_of(e.cwd).unwrap_or_default();
    let mut kind = "WORKING";
    let mut out: Vec<String> = Vec::new();
    for dir in edited_tops(e.edited) {
        if dir == top || e.tops.contains(&format!(":{dir}:")) {
            continue;
        }
        let (f, red) = read(&dir);
        let facts = |idle: &str| {
            let head: [&str; 18] = [
                "idle", "0", "0", "0", idle, &f[0], &f[1], &f[2], &f[3], &f[4], &f[5], &f[6], &red,
                "1/1", "-", &f[9], "-", &f[14],
            ];
            // Positions 19 to 27 are unknown here; 28 is the PR's draft flag.
            let mut words = head.map(str::to_string).to_vec();
            words.resize(27, String::new());
            words.push(f[12].clone());
            Facts::new(&words)
        };
        let why = bucket::work_blockers("", &facts("30"), rule);
        if why.is_empty() {
            continue;
        }
        let b = bucket::session_bucket(&facts(&rule.idle_min.to_string()), rule);
        if b.split(' ').next() == Some("STALLED") {
            kind = "STALLED";
        }
        out.push(format!("{dir}: {why}"));
    }
    if out.is_empty() {
        return String::new();
    }
    format!("{kind} unlanded work in {}", out.join("; "))
}

/// watch_wait_text: the blocker text `text` with each "its item <slug> is still open with every
/// phase done or queued" reworded to "waits until watch <w> reads OK" ("runs again" for a watch's ERROR row) when that item of the row's
/// own (`item_of` reads `own:<slug>,...`) is a red item for Sentinel watch `w` (its running JSON
/// line in `items` with a PR) whose close the watch still holds (redclose::watch_close_held, the
/// state under `st`). Its fix merged, so the item waits on the watch, not on the session.
pub(crate) fn watch_wait_text(
    item_of: &str,
    text: &str,
    items: &str,
    progs: &dyn Progs,
    st: &Path,
) -> String {
    let own = item_of.strip_prefix("own:").unwrap_or("");
    let mut text = text.to_string();
    for s in own.split([',', ' ', '\t', '\n']).filter(|s| !s.is_empty()) {
        let held = format!("its item {s} is still open with every phase done or queued");
        if !text.contains(&held) {
            continue;
        }
        let running = items.lines().filter_map(json::parse).find(|v| {
            let pr = v.at("pr");
            v.at("slug").as_str() == Some(s)
                && v.at("state").as_str() == Some("running")
                && pr.truthy()
                && pr.as_str() != Some("")
        });
        let Some(w) = running
            .as_ref()
            .and_then(redclose::json_watch)
            .filter(|w| !w.is_empty())
        else {
            continue;
        };
        let error_row = running.as_ref().is_some_and(redclose::json_error_row);
        if !redclose::watch_close_held(progs, st, &w, "", error_row) {
            continue;
        }
        let until = if error_row { "runs again" } else { "reads OK" };
        let waits =
            format!("its item {s} waits until watch {w} {until}, every phase done or queued");
        text = text.replace(&held, &waits);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude_end::End;
    use std::process::Command;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stops-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn error_line(text: &str) -> String {
        format!(
            r#"{{"type":"assistant","isApiErrorMessage":true,"timestamp":"2026-12-18T09:41:12.000Z","message":{{"content":[{{"type":"text","text":"{text}"}}]}}}}"#
        )
    }

    const USER: &str =
        r#"{"type":"user","timestamp":"2026-12-18T09:50:00.000Z","message":{"content":"go on"}}"#;

    #[test]
    fn claude_end_reads_a_provider_or_limit_line_that_is_last() {
        let tx = format!(
            "cut line}}\n{USER}\nnot json\n{}\n",
            error_line("API Error: 529 overloaded")
        );
        assert_eq!(
            claude_end(&tx),
            Some(End {
                reason: "provider",
                code: "529".into(),
                at: "2026-12-18T09:41".into()
            })
        );
        let limit = error_line("You've hit your weekly limit");
        assert_eq!(
            claude_end(&limit).map(|e| (e.reason, e.code)),
            Some(("limit", String::new()))
        );
        assert_eq!(
            claude_end(&format!("{}\n{USER}\n", error_line("API Error: 500"))),
            None
        );
        assert_eq!(claude_end(&error_line("Prompt is too long")), None);
        assert_eq!(claude_end(""), None);
    }

    #[test]
    fn claude_end_reads_a_network_api_error_with_no_http_code_as_a_provider_stop() {
        let eai = error_line(
            "API Error: Can't reach the API server - check your internet or DNS (EAI_AGAIN)",
        );
        assert_eq!(
            claude_end(&eai).map(|e| (e.reason, e.code)),
            Some(("provider", "EAI_AGAIN".into()))
        );
        assert_eq!(
            stopped_bucket(|| Some(eai.clone()), "WORKING idle", "-", "", || None),
            Some("STALLED turn ended on API Error EAI_AGAIN\t2026-12-18T09:41".into())
        );
        let code = |t: &str| claude_end(&error_line(t)).map(|e| e.code);
        assert_eq!(
            code("API Error: Request rejected (429) - Budget has been exceeded!"),
            Some("429".into())
        );
        assert_eq!(
            code("API Error: Connection lost mid-response."),
            Some(String::new())
        );
        assert_eq!(
            code("API Error: Claude's response exceeded the 32000 output token maximum."),
            None
        );
        assert_eq!(
            api_error_stop(
                Some(&error_line("API Error: Connection lost mid-response.")),
                ""
            ),
            Some("-\t2026-12-18T09:41".into())
        );
    }

    #[test]
    fn claude_end_reads_only_the_last_hundred_lines() {
        let tail = |n: usize| {
            format!(
                "{}\n{}",
                error_line("API Error: 500"),
                "{\"type\":\"system\"}\n".repeat(n)
            )
        };
        assert!(claude_end(&tail(99)).is_some());
        assert_eq!(claude_end(&tail(100)), None);
    }

    #[test]
    fn api_error_stop_reads_a_workers_end_line_or_the_transcript() {
        assert_eq!(
            api_error_stop(None, "provider\t529\t2026-12-18T09:41"),
            Some("529\t2026-12-18T09:41".into())
        );
        assert_eq!(api_error_stop(None, "limit\t-\t2026-12-18T09:41"), None);
        assert_eq!(api_error_stop(None, ""), None);
        let tx = error_line("API Error: 500 boom");
        assert_eq!(
            api_error_stop(Some(&tx), ""),
            Some("500\t2026-12-18T09:41".into())
        );
    }

    const GATE_CONF: &str = "gate gh pr checks\n";

    #[test]
    fn stopped_bucket_names_the_api_error_on_working_and_clean_buckets_only() {
        let tx = error_line("API Error: 529");
        let said = |b: &str| stopped_bucket(|| Some(tx.clone()), b, "-", "", || None);
        assert_eq!(
            said("WORKING editing"),
            Some("STALLED turn ended on API Error 529\t2026-12-18T09:41".into())
        );
        assert!(said("LANDED x; clean, nothing on the branch").is_some());
        assert!(said("UNCLEAR clean, nothing on the branch").is_some());
        assert_eq!(said("LANDED PR #4 merged"), None);
        assert_eq!(said("DONE"), None);
        assert_eq!(
            stopped_bucket(|| None, "WORKING", "-", "provider\t500\tT", || None),
            Some("STALLED turn ended on API Error 500\tT".into())
        );
    }

    #[test]
    fn stopped_bucket_reads_no_transcript_for_a_bucket_that_cannot_stop() {
        let read = std::cell::Cell::new(false);
        for b in [
            "DONE PR #3 merged",
            "STALLED PR #3 CI red",
            "LANDED PR #3 merged",
            "CHAT",
        ] {
            let tx = || {
                read.set(true);
                Some(USER.to_string())
            };
            assert_eq!(stopped_bucket(tx, b, "-", "", || None), None, "{b}");
        }
        assert!(!read.get());
    }

    #[test]
    fn stopped_bucket_skips_a_red_or_conflicting_pr_and_a_worker_row() {
        let called = std::cell::Cell::new(false);
        let conf = || {
            called.set(true);
            Some(GATE_CONF.to_string())
        };
        assert_eq!(
            stopped_bucket(|| Some(USER.into()), "STALLED PR #3 CI red", "-", "", conf),
            None
        );
        assert_eq!(
            stopped_bucket(
                || Some(USER.into()),
                "STALLED PR #3 conflicts with the default branch",
                "-",
                "",
                || {
                    called.set(true);
                    None
                }
            ),
            None
        );
        assert_eq!(
            stopped_bucket(
                || Some(USER.into()),
                "STALLED idle",
                "ci",
                "",
                || {
                    called.set(true);
                    None
                }
            ),
            None
        );
        assert_eq!(
            stopped_bucket(
                || None,
                "WORKING",
                "-",
                "",
                || {
                    called.set(true);
                    None
                }
            ),
            None
        );
        assert!(!called.get(), "no conf read where no resume is asked");
    }

    /// A transcript whose resume killed the gate `gh pr checks 9 --watch` at 2026-11-12T07:43.
    const KILLED_GATE: &str = concat!(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"gh pr checks 9 --watch"}}]}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-11-12T07:43:10.000Z","message":{"content":"<task-notification><tool-use-id>t1</tool-use-id><status>stopped</status>Background shell command didn't finish before the previous session ended</task-notification>"}}"#,
        "\n"
    );

    #[test]
    fn stopped_bucket_names_a_gate_the_resume_killed() {
        let tx = KILLED_GATE;
        let conf = || Some(GATE_CONF.to_string());
        assert_eq!(
            stopped_bucket(|| Some(tx.into()), "STALLED idle 40m", "-", "", conf),
            Some("STALLED resume killed its background gate (gh pr checks) before it finished\t2026-11-12T07:43".into())
        );
        assert_eq!(
            stopped_bucket(|| Some(tx.into()), "WORKING", "-", "", || None),
            None
        );
    }

    // ar-1902: a nightly-red suspect, a PR conflict and a red CI run keep their own row; another
    // STALLED row reads the gate its resume killed.
    #[test]
    fn a_nightly_red_a_conflict_and_a_red_ci_keep_their_row_over_a_killed_gate() {
        let said = |b: &str, red: &str| {
            stopped_bucket(
                || Some(KILLED_GATE.into()),
                b,
                red,
                "",
                || Some(GATE_CONF.into()),
            )
        };
        let red = "STALLED nightly red after PR #12: Tests (all)";
        assert_eq!(said(red, "Tests (all)"), None);
        let conflict = "STALLED PR #12 conflicts with the default branch";
        assert_eq!(said(conflict, "-"), None);
        assert_eq!(said("STALLED PR #12 CI red", "-"), None);
        assert_eq!(
            said("STALLED 2 dirty file(s), no PR", "-"),
            Some("STALLED resume killed its background gate (gh pr checks) before it finished\t2026-11-12T07:43".into())
        );
    }

    #[test]
    fn read_fields_folds_runs_and_keeps_the_rest_in_the_last() {
        assert_eq!(read_fields("a  b c d", 3, &[' ']), ["a", "b", "c d"]);
        assert_eq!(read_fields("\ta\t\tb\t", 3, &['\t']), ["a", "b", ""]);
        assert_eq!(read_fields("x\ny", 2, &[' ']), ["x", ""]);
    }

    #[test]
    fn edited_tops_walks_up_to_a_directory_that_exists() {
        let d = tmp("tops");
        let repo = d.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        let root = git_init(&repo);
        let edited = format!(
            "{0}/sub/a.rs\n{0}/gone/deeper/b.rs\nrelative/c.rs\n{0}/sub/d.rs\n",
            repo.display()
        );
        assert_eq!(edited_tops(&edited), vec![root]);
        assert!(edited_tops("relative/x\n").is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// `git init` of `dir`, its toplevel as git prints it.
    fn git_init(dir: &Path) -> String {
        std::fs::create_dir_all(dir).unwrap();
        let ok = fleet_base::status(Command::new("git").args(["init", "-q"]).arg(dir))
            .is_ok_and(|s| s.success());
        assert!(ok, "git init {}", dir.display());
        crate::sessions::waits::top_of(&dir.to_string_lossy()).unwrap()
    }

    fn bucket_rule() -> Rule {
        Rule {
            idle_min: 10,
            stale_min: 120,
            hung: "HUNG".into(),
            ended: "ENDED".into(),
        }
    }

    fn edits<'a>(cwd: &'a str, edited: &'a str, tops: &'a str) -> Edits<'a> {
        Edits {
            cwd,
            edited,
            sid: "",
            tops,
        }
    }

    /// A reader that gives every repository the same facts and red, and logs each it read.
    fn reader<'a>(
        facts: &'a str,
        red: &'a str,
        seen: &'a mut Vec<String>,
    ) -> impl FnMut(&str) -> (Vec<String>, String) + 'a {
        move |dir| {
            seen.push(dir.to_string());
            (read_fields(facts, 15, &[' ']), red.to_string())
        }
    }

    const DIRTY: &str = "1 1 0 - - - 1 branch 0 no - - 0 - changed.txt";

    #[test]
    fn a_merged_pr_main_red_blames_stalls_the_edited_repo() {
        let d = tmp("merged");
        let other = git_init(&d.join("other"));
        let cwd = git_init(&d.join("cwd"));
        let edited = format!("{other}/file");
        let merged = "1 0 0 9 MERGED PASS 1 branch 0 no - - 0 - -";
        let mut seen = Vec::new();
        let out = edited_with(
            &bucket_rule(),
            &edits(&cwd, &edited, ""),
            &mut reader(merged, "Tests (#9)", &mut seen),
        );
        assert!(out.starts_with("STALLED unlanded work in "), "{out}");
        assert!(out.contains("nightly red after PR #9: Tests (#9)"), "{out}");
        // Negative control: a red that names no merged PR here blames nothing on it (ar-3985).
        let out = edited_with(
            &bucket_rule(),
            &edits(&cwd, &edited, ""),
            &mut reader(merged, "-", &mut seen),
        );
        assert!(!out.contains("nightly red"), "{out}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn edited_work_waiting_on_ci_is_working_and_a_stalled_sibling_wins() {
        let d = tmp("ci");
        let (a, b, cwd) = (
            git_init(&d.join("a")),
            git_init(&d.join("b")),
            git_init(&d.join("cwd")),
        );
        let pending = "1 0 1 9 OPEN PENDING 1 branch 0 no - - 0 - -";
        let mut read = |dir: &str| {
            let f = if dir == a { pending } else { DIRTY };
            (read_fields(f, 15, &[' ']), "-".to_string())
        };
        let one = format!("{a}/file");
        assert_eq!(
            edited_with(&bucket_rule(), &edits(&cwd, &one, ""), &mut read),
            format!("WORKING unlanded work in {a}: PR #9 open, CI PENDING")
        );
        let both = format!("{a}/file\n{b}/file");
        let out = edited_with(&bucket_rule(), &edits(&cwd, &both, ""), &mut read);
        assert!(out.starts_with("STALLED unlanded work in "), "{out}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn each_edited_repo_is_read_once_skipping_the_cwd_and_missing_trees() {
        let d = tmp("once");
        let (a, b, cwd) = (
            git_init(&d.join("a")),
            git_init(&d.join("b")),
            git_init(&d.join("cwd")),
        );
        std::fs::create_dir_all(Path::new(&a).join("sub")).unwrap();
        let edited = format!(
            "{a}/sub/one\n{a}/sub/two\n{b}/deleted/sub/file\n{cwd}/ours\n{}/gone/file",
            d.display()
        );
        let mut seen = Vec::new();
        let out = edited_with(
            &bucket_rule(),
            &edits(&cwd, &edited, ""),
            &mut reader(DIRTY, "-", &mut seen),
        );
        assert!(
            out.contains(&format!("{a}: 1 dirty file(s) (changed.txt), no PR")),
            "{out}"
        );
        assert!(
            out.contains(&format!("{b}: 1 dirty file(s) (changed.txt), no PR")),
            "{out}"
        );
        assert_eq!(seen, vec![a, b]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_store_store_sync_lands_is_never_read() {
        let d = tmp("stores");
        let (a, store, cwd) = (
            git_init(&d.join("a")),
            git_init(&d.join("store")),
            git_init(&d.join("cwd")),
        );
        let edited = format!("{store}/lessons/x.md\n{a}/file");
        let tops = format!(":{store}:{}:", d.join("notes").display());
        let mut seen = Vec::new();
        let out = edited_with(
            &bucket_rule(),
            &edits(&cwd, &edited, &tops),
            &mut reader(DIRTY, "-", &mut seen),
        );
        assert!(out.contains(&format!("{a}: 1 dirty file(s)")), "{out}");
        assert!(!out.contains(&store), "{out}");
        assert_eq!(seen, vec![a]);
        // Negative control: with the stores elsewhere, the same dirt is unlanded work.
        let mut seen = Vec::new();
        let only = format!("{store}/lessons/x.md");
        let out = edited_with(
            &bucket_rule(),
            &edits(&cwd, &only, ":/elsewhere:"),
            &mut reader(DIRTY, "-", &mut seen),
        );
        assert!(out.contains(&format!("{store}: 1 dirty file(s)")), "{out}");
        std::fs::remove_dir_all(d).unwrap();
    }

    /// git in `dir` as a test user, file-protocol submodules allowed.
    fn sh(dir: &Path, args: &[&str]) {
        let ok = fleet_base::status(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "protocol.file.allow=always",
                ])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        )
        .is_ok_and(|s| s.success());
        assert!(ok, "git {args:?} in {}", dir.display());
    }

    /// A worktree under a scratch `$HOME/.worktrees` (dirty_paths reads such a tree as a worktree)
    /// whose submodule pin another writer staged and whose `tracked` file is edited, and a lib dir
    /// whose panel lib sources the real one under that HOME without touching this process's HOME: (lib, tree,
    /// submodule).
    fn foreign_pin_worktree(
        s: &fleet_base::test_util::Scratch,
    ) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let home = s.0.join("home");
        let (sub, bare, d) = (
            s.0.join("fsub"),
            s.0.join("other.git"),
            home.join(".worktrees/other"),
        );
        std::fs::create_dir_all(home.join(".worktrees")).unwrap();
        sh(&s.0, &["init", "-q", sub.to_str().unwrap()]);
        sh(&sub, &["commit", "-q", "--allow-empty", "-m", "one"]);
        sh(&s.0, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        sh(
            &s.0,
            &["clone", "-q", bare.to_str().unwrap(), d.to_str().unwrap()],
        );
        sh(
            &d,
            &["submodule", "add", "-q", sub.to_str().unwrap(), "module"],
        );
        std::fs::write(d.join("tracked"), "original\n").unwrap();
        sh(&d, &["add", "tracked"]);
        sh(&d, &["commit", "-qm", "init"]);
        sh(&d, &["push", "-q", "origin", "HEAD:main"]);
        sh(&d, &["fetch", "-q", "origin"]);
        // Another writer stages a pin bump.
        sh(&sub, &["commit", "-q", "--allow-empty", "-m", "two"]);
        let module = d.join("module");
        sh(&module, &["fetch", "-q", "origin"]);
        sh(&module, &["checkout", "-q", "--detach", "origin/HEAD"]);
        sh(&d, &["add", "module"]);
        std::fs::write(d.join("tracked"), "x\n").unwrap();
        (home.join(".worktrees"), d, module)
    }

    // ar-5937: a submodule pin another writer staged in a worktree the session edited, not its
    // own, is not its dirt; the edited file beside it, or an edit inside the submodule, is.
    #[test]
    fn edited_work_skips_a_foreign_submodule_pin_but_not_an_edit_beside_or_inside_it() {
        let s = fleet_base::test_util::Scratch::new("stops-foreign-pin");
        let (worktrees, d, module) = foreign_pin_worktree(&s);
        let (pass_dir, main) = (s.0.join("pass"), s.0.join("main"));
        std::fs::create_dir_all(&pass_dir).unwrap();
        let (cache, main) = (pass_dir.to_str().unwrap(), main.to_str().unwrap());
        let sync = super::super::fills::tests::sync(&s.0, "exit 3");
        let p = Pass {
            main_cache: main,
            worktrees: worktrees.to_str().unwrap(),
            ..super::super::fills::tests::pass(cache, &sync)
        };
        let ds = d.to_str().unwrap();
        for dir in [ds, module.to_str().unwrap()] {
            std::fs::write(super::super::runs::prs_key(dir, cache).unwrap(), "").unwrap();
        }
        let rules = Rules {
            partial: r"\(named\)$",
            stale_hours: 72.0,
            deploy_probes: "",
        };
        let own = git_init(&s.0.join("own"));
        let edited =
            |paths: &str| edited_work_blockers(&p, &rules, &bucket_rule(), &edits(&own, paths, ""));
        let tracked = format!("{ds}/tracked");
        let out = edited(&tracked);
        let beside = format!("unlanded work in {ds}: 1 dirty file(s) (tracked)");
        assert!(out.contains(&beside), "{out}");
        sh(&d, &["checkout", "-q", "tracked"]);
        assert_eq!(edited(&tracked), "", "the pin alone holds nothing");
        let out = edited(&format!("{tracked}\n{ds}/module/inside"));
        let inside = format!("unlanded work in {ds}: 1 dirty file(s) (module)");
        assert!(out.contains(&inside), "{out}");
    }

    struct NoProgs;

    impl Progs for NoProgs {
        fn on_path(&self, _: &str) -> bool {
            false
        }
        fn run(&self, _: &str, _: &[&str], _: bool) -> (i32, String) {
            (1, String::new())
        }
    }

    fn item(slug: &str, tags: &str, pr: &str) -> String {
        format!(
            r#"{{"slug":"{slug}","state":"running","pr":"{pr}","tags":"{tags}","title":"check(watch): queue-starved tripped since 2026-12-06"}}"#
        )
    }

    fn held(s: &str) -> String {
        format!("its item {s} is still open with every phase done or queued")
    }

    #[test]
    fn a_held_red_item_waits_on_its_tripped_watch() {
        let st = tmp("watch");
        std::fs::write(st.join("queue-starved.state"), "TRIP\n").unwrap();
        let items = [
            item("ar-1", "red watch", "o/r#1"),
            item("ar-2", "fix", "o/r#2"),
            item("ar-3", "red watch", ""),
        ]
        .join("\n");
        let text = format!("{}; {}; {}", held("ar-1"), held("ar-2"), held("ar-3"));
        let got = watch_wait_text("own:ar-1,ar-2,ar-3", &text, &items, &NoProgs, &st);
        assert_eq!(
            got,
            format!(
                "its item ar-1 waits until watch queue-starved reads OK, every phase done or queued; {}; {}",
                held("ar-2"),
                held("ar-3")
            )
        );
        assert_eq!(
            watch_wait_text("item:ar-1", &text, &items, &NoProgs, &st),
            text
        );
        std::fs::write(st.join("queue-starved.state"), "OK\n").unwrap();
        assert_eq!(
            watch_wait_text("own:ar-1", &text, &items, &NoProgs, &st),
            text
        );
        std::fs::remove_dir_all(st).unwrap();
    }

    /// fleet-triage routes every watch's red to alert.
    struct Routed;

    impl Progs for Routed {
        fn on_path(&self, _: &str) -> bool {
            true
        }
        fn run(&self, prog: &str, _: &[&str], _: bool) -> (i32, String) {
            match prog {
                "fleet-triage" => (0, "watch queue-starved\talert".into()),
                _ => (1, String::new()),
            }
        }
    }

    // ar-7901: an ERROR probe refuses the close like a TRIP, the reworded clause keeps the text
    // around it, and a watch routed to alert closes ok while it trips.
    #[test]
    fn an_erroring_watch_waits_too_and_an_alert_routed_one_keeps_the_reason() {
        let st = tmp("watch-error");
        std::fs::write(st.join("queue-starved.state"), "ERROR\n").unwrap();
        let items = item("ar-1", "red watch", "o/r#1");
        let waits =
            "its item ar-1 waits until watch queue-starved reads OK, every phase done or queued";
        assert_eq!(
            watch_wait_text("own:ar-1", &held("ar-1"), &items, &NoProgs, &st),
            waits
        );
        let merged = format!("STALLED PR #1 merged, {}", held("ar-1"));
        assert_eq!(
            watch_wait_text("own:ar-1", &merged, &items, &NoProgs, &st),
            format!("STALLED PR #1 merged, {waits}")
        );
        assert_eq!(
            watch_wait_text("own:ar-1", &held("ar-1"), &items, &Routed, &st),
            held("ar-1")
        );
        std::fs::remove_dir_all(st).unwrap();
    }
}
