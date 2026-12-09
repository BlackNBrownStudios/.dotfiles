//! `notes improve <project> -- "<text>"`: an agent's nice-to-have, kept where it can be pulled
//! from and never filed as a board row. The triager's `improvement` verdict (the priority rubric
//! in `agentctl-inbox-triage`) is the caller. The line goes to the project's `improvements.md`,
//! created from `templates/improvements.md` on the first write, and into the chain event log as
//! `improvement`, like every other write of intake.
//!
//! `ideas.md` is the person's own file: this writer targets `improvements.md` only
//! ([`IMPROVEMENTS`]) and refuses any other name ([`append`]), so no agent path can write it.
//! Promoting a line to work stays `notes ptask <project> --agent add`.

use crate::admission;
use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::logging::Logger;
use crate::md;
use crate::projects;
use anyhow::{bail, Context, Result};
use std::fs;
use std::io::Write;
use std::path::Path;

/// The one file this writer may touch, beside the person's `ideas.md`.
pub const IMPROVEMENTS: &str = "improvements.md";

/// A fresh `improvements.md`.
fn template(name: &str) -> String {
    include_str!("../templates/improvements.md").replace("{name}", name)
}

/// `text` on one line: whitespace runs collapsed, the intake bookkeeping tags (`#agent`,
/// `#from/<writer>`, priority, size, routing and plan words) dropped: the file is read by a
/// person, and a line copied from it into `ptask add` must not carry a stale route or plan.
fn one_line(text: &str) -> String {
    const WORDS: [&str; 4] = ["#agent", "#plan", "#go", "#requested"];
    const PREFIXES: [&str; 5] = ["#from/", "#size/", "#pts/", "#of/", "#p:"];
    text.split_whitespace()
        .filter(|w| {
            let w = w.to_ascii_lowercase();
            !(WORDS.contains(&w.as_str())
                || md::PRIORITIES.iter().any(|(_, tag, _)| w == *tag)
                || PREFIXES.iter().any(|p| w.starts_with(p)))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Exit code of a refusal: the text is board work (health work or a verify gap), which belongs on
/// the board.
const HEALTH_EXIT: i32 = 3;

/// Why `text` is health work, not a nice-to-have, or `None`. Health work closes a named
/// stage-standard criterion, adds a test for shipped behaviour that has none, fixes a CI, perf
/// or alerting fault backed by a number, or fixes a security fault or broken behaviour (no number
/// needed; ar-7912); the human wants all of it done, so it never goes to
/// `improvements.md` (2026-11-24: 100 such rows were moved there and restored by hand). A false
/// positive keeps one row on the board; a false negative loses the work, so the lists lean wide.
fn health(text: &str) -> Option<&'static str> {
    // Phrases of whole words, a plural counting as the word (`test` is `tests`): `to standardize`
    // and `testimonial` are no stage criterion and no test.
    const STAGE: [&str; 4] = [
        "stage standard",
        "to standard",
        "stage criterion",
        "stage criteria",
    ];
    const TEST: [&str; 12] = [
        "coverage",
        "untested",
        "no test",
        "missing test",
        "regression test",
        "add test",
        "add a test",
        "test for",
        "unit test",
        "integration test",
        "bats case",
        "cargo test",
    ];
    // A fault word as written or inflected (`performance`, `timeouts`, `flakiness`, `latencies`).
    const FAULT_STEMS: [&str; 7] = ["perf", "flak", "latenc", "slow", "alert", "timeout", "leak"];
    const FAULT_WORDS: [&str; 4] = ["ci", "oom", "fps", "memory"];
    // What follows a digit run to make it a measurement.
    const UNITS: [&str; 18] = [
        "s", "ms", "sec", "secs", "second", "seconds", "min", "mins", "minute", "minutes", "h",
        "hr", "hours", "x", "%", "times", "mb", "gb",
    ];
    let low = text.to_ascii_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |phrase: &str| has_phrase(&words, phrase);
    if STAGE.iter().any(|p| has(p)) {
        return Some("closes a stage-standard criterion");
    }
    if TEST.iter().any(|p| has(p)) {
        return Some("adds a test for shipped behaviour");
    }
    // A measured number is a digit run with a unit (`40s`, `200ms`, `12%`, `14 min`), not a bare
    // count, a date, or the digits in an id such as `ar-5401` or a `#c1124` tag.
    let toks: Vec<&str> = low
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '%'))
        .collect();
    let fault_word =
        |w: &str| FAULT_WORDS.contains(&w) || FAULT_STEMS.iter().any(|s| w.starts_with(s));
    // A bare count counts when a unit or a fault word follows it (`14 min`, `3 timeouts a day`).
    let measured = toks.iter().enumerate().any(|(i, t)| {
        let rest = t.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        rest.len() < t.len()
            && if rest.is_empty() {
                toks.get(i + 1)
                    .is_some_and(|n| UNITS.contains(n) || fault_word(n))
            } else {
                UNITS.contains(&rest)
            }
    });
    let fault = words.iter().any(|w| fault_word(w));
    if measured && fault {
        return Some("fixes a CI, perf or alerting fault with a number");
    }
    fault_now(&words)
}

/// `phrase` as whole words in `words`, a plural counting as the word (`test` is `tests`).
fn has_phrase(words: &[&str], phrase: &str) -> bool {
    let p: Vec<&str> = phrase.split(' ').collect();
    words.windows(p.len()).any(|w| {
        w.iter()
            .zip(&p)
            .all(|(a, b)| a == b || a.strip_suffix('s') == Some(*b))
    })
}

/// Why `words` name a security fault or broken behaviour, which needs no number, or `None`. A row
/// typed as new work ([`projects::NEW_WORK_TYPES`]) names no fault: `feat(sessions): a watch for
/// stuck panes` is a feature, and the intake gate admits what this returns.
fn fault_now(words: &[&str]) -> Option<&'static str> {
    if words
        .first()
        .is_some_and(|w| projects::NEW_WORK_TYPES.contains(w))
    {
        return None;
    }
    let any = |list: &[&str]| list.iter().any(|p| has_phrase(words, p));
    if any(&VULN) || (any(&SECRET) && any(&EXPOSED)) {
        return Some("fixes a security fault");
    }
    if any(&BROKEN) {
        return Some("fixes broken behaviour");
    }
    None
}

// A security fault needs no number: one leaked key is the fault (pmp-345, a Square bearer token
// logged to pmp-api.log on the prod path, sat in improvements.md on no board). A secret counts only
// next to the way it got out, so `a token count chip` stays a nicety. Every list is whole words
// (a plural counts as the word), so `broker` and `printer` are no fault.
const SECRET: [&str; 8] = [
    "token",
    "bearer",
    "credential",
    "password",
    "secret",
    "api key",
    "private key",
    "session cookie",
];
const EXPOSED: [&str; 17] = [
    "leak",
    "leaked",
    "leaking",
    "exposed",
    "exposure",
    "logged",
    "logging",
    "log",
    "plaintext",
    "unredacted",
    "unencrypted",
    "hardcoded",
    "committed",
    "print",
    "printed",
    "printing",
    "served",
];
const VULN: [&str; 12] = [
    "auth bypass",
    "bypasses auth",
    "authentication bypass",
    "unauthenticated",
    "sql injection",
    "command injection",
    "xss",
    "csrf",
    "ssrf",
    "path traversal",
    "privilege escalation",
    "cve",
];
// Behaviour broken now, said as such. `breaks`, `logs twice` and `restarts` are left out: the
// intake gate's negative controls are rows like those that block nobody.
const BROKEN: [&str; 31] = [
    "fail",
    "failed",
    "failing",
    "failure",
    "hang",
    "hung",
    "stuck",
    "broke",
    "broken",
    "crash",
    "crashes",
    "crashed",
    "crashing",
    "panic",
    "panicked",
    "exception",
    "corrupt",
    "corrupted",
    "corruption",
    "deadlock",
    "deadlocked",
    "regressed",
    "unusable",
    "data loss",
    "loses data",
    "does not work",
    "doesn t work",
    "not working",
    "isn t working",
    "no longer works",
    "is down",
];

/// Append `- <text>` to `file` in `dir`, the header first when the file is new. `Ok(false)`
/// when the line is already there, so a retried write adds nothing. Any `file` but
/// [`IMPROVEMENTS`] is refused: the person's `ideas.md` is never written from here.
fn append(dir: &Path, name: &str, file: &str, text: &str, day: &str) -> Result<bool> {
    if file != IMPROVEMENTS {
        bail!("{file} is not written by notes improve; only {IMPROVEMENTS} is");
    }
    let path = dir.join(file);
    // Only a missing file is empty: an unreadable one must not get a second header.
    let have = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let line = format!("- {text}");
    if have
        .lines()
        .any(|l| l == line || l.strip_prefix("- ").is_some_and(|r| strip_stamp(r) == text))
    {
        return Ok(false);
    }
    let mut out = if have.is_empty() {
        format!("{}\n", template(name).trim_end())
    } else if have.ends_with('\n') {
        String::new()
    } else {
        "\n".into()
    };
    if have.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!("{line} ({day})\n"));
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    // One write, so two sessions appending at once cannot interleave within a line.
    f.write_all(out.as_bytes())?;
    Ok(true)
}

/// A line's text without its trailing ` (YYYY-MM-DD)` stamp.
fn strip_stamp(line: &str) -> &str {
    match line.rsplit_once(" (") {
        Some((head, tail))
            if tail.len() == 11
                && tail.ends_with(')')
                && tail[..10].chars().all(|c| c.is_ascii_digit() || c == '-') =>
        {
            head
        }
        _ => line,
    }
}

/// `notes improve <project> [--why W] -- <text>`.
#[derive(clap::Args)]
pub struct Args {
    /// The project the line is about
    project: String,
    /// Why it is an improvement, kept on its `improvement` event (`notes log` shows it)
    #[arg(long, value_name = "WHY")]
    why: Option<String>,
    /// Write nothing: exit 3 when the text is board work, else 0 (a dry run asks this)
    #[arg(long)]
    check: bool,
    /// The session line the text came from (a backlog row's `was:` line), read only for the
    /// `#from/<item>` the row's own words may have lost: a verify gap under its epic is board work
    #[arg(long, value_name = "LINE")]
    line: Option<String>,
    #[arg(required = true, num_args = 1..)]
    text: Vec<String>,
}

/// `notes improve`: print `improved <project>: <text>` and record it. Exit 1 on an empty text,
/// exit 3 (nothing written) on board work, which stays on the board; a project that is not one
/// is an error naming it.
pub fn run(p: &Profile, log: &Logger, a: Args) -> Result<i32> {
    let text = a.text.join(" ");
    let line = a.line.as_deref();
    if a.check {
        // Classifies the text only: no project is read, so a typo'd project is `save`'s error.
        if one_line(&text).is_empty() {
            return Ok(1);
        }
        if names_plan(&text) {
            return Ok(refused_plan());
        }
        return Ok(board_work(p, &text, line).map_or(0, refused));
    }
    save(p, log, &a.project, a.why.as_deref(), &text, line)
}

/// Why `text` (a row or a line, its bookkeeping tags ignored) is health work, or `None`: what
/// `--check` answers, and what the intake gate (`gate.rs`) admits onto a gated board.
pub(crate) fn health_of(text: &str) -> Option<&'static str> {
    health(&one_line(text))
}

/// Why `text` belongs on the board and never in `improvements.md`: what the intake gate admits by
/// its admission row, so a line the gate refuses is always kept here (`gate::refusal`). Health work
/// while `notes-gate-health` is on, or a verify gap while `notes-gate-verify-gap` is
/// (`gate::verify_gap_of` on `text` or its session `line`, read before [`one_line`] drops `#from/`).
/// A verify gap shelved leaves its epic landed with its verify spent (ar-6520).
fn board_work(p: &Profile, text: &str, line: Option<&str>) -> Option<&'static str> {
    admission::exempt(admission::GATE_HEALTH)
        .then(|| health_of(text))
        .flatten()
        .or_else(|| {
            std::iter::once(text)
                .chain(line)
                .any(|t| crate::gate::verify_gap_of(p, t, text))
                .then_some("a gap a verify pass found in its epic")
        })
}

/// Whether `text` names a plan file: a `plans` directory inside a hidden one, as every plan store is
/// (`~/.claude/plans/`, `~/.claude-<account>/plans/`, the agent store's `plans/`). A plan is queued
/// work that needs its approval: parked in `improvements.md` it is read by nobody (2026-11-30: the
/// fleet-bench plan sat here and never ran). An unproposed `epic: new` plan is an ask, which
/// `agent-queue add --plan` posts.
fn names_plan(text: &str) -> bool {
    text.split_whitespace().any(|w| {
        let parts: Vec<&str> = w.split('/').collect();
        parts
            .windows(2)
            .any(|p| p[0].len() > 1 && p[0].starts_with('.') && p[0] != ".." && p[1] == "plans")
    })
}

/// The refusal exit, said on stderr, for board work.
fn refused(why: &str) -> i32 {
    eprintln!("board work, not an improvement ({why}): it stays on the board");
    HEALTH_EXIT
}

/// The refusal exit for a line that names a plan file: a plan is not a nice-to-have.
fn refused_plan() -> i32 {
    eprintln!(
        "not an improvement: the line names a plan file. A plan is queued with agent-queue add --plan, \
         which asks the human to approve an unproposed epic; a task of it goes to the outbox"
    );
    HEALTH_EXIT
}

fn save(
    p: &Profile,
    log: &Logger,
    project: &str,
    why: Option<&str>,
    text: &str,
    line: Option<&str>,
) -> Result<i32> {
    if one_line(text).is_empty() {
        eprintln!("nothing to keep: the text is empty");
        return Ok(1);
    }
    if names_plan(text) {
        return Ok(refused_plan());
    }
    if let Some(why) = board_work(p, text, line) {
        return Ok(refused(why));
    }
    let text = one_line(text);
    let dir = projects::project_dir(p, project)?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let added = append(&dir, project, IMPROVEMENTS, &text, &day)?;
    // A repeat (a retry after a failed removal) is no second improvement in the record.
    if added {
        let mut ev = Event::new("improvement", "", project, &text);
        ev.why = ingest::set(why);
        ingest::record(p, &ev);
        log.info("improve", &format!("{project}: kept in {IMPROVEMENTS}"));
    }
    println!(
        "{} {project}: {text}",
        if added {
            "improved"
        } else {
            "already in improvements.md,"
        }
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tag: &str) -> (std::path::PathBuf, Profile, Logger) {
        let root = std::env::temp_dir().join(format!("improve-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut p = crate::config::test_profile(&root.to_string_lossy());
        let projects = root.join("lab/projects/current");
        let dir = projects.join("demo");
        fs::create_dir_all(&dir).unwrap();
        let index = root.join("lab/projects/index.md");
        fs::write(
            &index,
            "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
        )
        .unwrap();
        fs::write(dir.join("summary.md"), "# demo\n").unwrap();
        fs::write(dir.join("README.md"), "# demo\n\n## Tasks\n- [ ] row\n").unwrap();
        fs::write(dir.join("ideas.md"), "# demo - ideas\n\nmine, by hand\n").unwrap();
        p.projects = Some(projects);
        p.project_index = Some(index);
        let log = Logger::new(root.join(".state/log"), false);
        (root, p, log)
    }

    #[test]
    fn a_line_naming_a_plan_file_is_refused_and_writes_nothing() {
        let (root, p, log) = project("plan");
        let dir = root.join("lab/projects/current/demo");
        let line = "feat(demo): move it to rust, plan ~/.claude-bnb/plans/x.md";
        assert_eq!(
            save(&p, &log, "demo", None, line, None).unwrap(),
            HEALTH_EXIT
        );
        assert!(!dir.join(IMPROVEMENTS).exists());
        assert!(names_plan(
            "see ~/.claude/plans/x.md and ~/.claude-max4/plans/p/y.md"
        ));
        // NEGATIVE CONTROL: the same words without the plan path are kept.
        assert!(!names_plan("a .claude-notes file, and plans/ elsewhere"));
        assert!(!names_plan("docs/plans/x.md and ./plans/y.md"));
        let ok = "feat(demo): move it to rust";
        assert_eq!(save(&p, &log, "demo", None, ok, None).unwrap(), 0);
        assert!(dir.join(IMPROVEMENTS).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_write_makes_the_file_from_the_template_and_ideas_md_is_untouched() {
        let (root, p, log) = project("first");
        let dir = root.join("lab/projects/current/demo");
        let before = fs::read(dir.join("ideas.md")).unwrap();
        assert_eq!(
            save(
                &p,
                &log,
                "demo",
                Some("polish"),
                "a nicer empty state #agent #from/sess1 #low #normal",
                None,
            )
            .unwrap(),
            0
        );
        let got = fs::read_to_string(dir.join(IMPROVEMENTS)).unwrap();
        assert!(
            got.starts_with("# demo - improvements\n\nNice-to-haves agents found"),
            "{got}"
        );
        assert!(got.contains("\n- a nicer empty state ("), "{got}");
        assert!(
            !got.contains("#from/") && !got.contains("#low") && !got.contains("#normal"),
            "{got}"
        );
        assert_eq!(
            fs::read(dir.join("ideas.md")).unwrap(),
            before,
            "ideas.md is the person's"
        );
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        assert!(
            rec.contains("\"action\":\"improvement\"")
                && rec.contains("\"to\":\"demo\"")
                && rec.contains("a nicer empty state"),
            "{rec}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn health_work_is_refused_for_each_kind_and_a_nicety_is_kept() {
        let (root, p, log) = project("health");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        for (text, kind) in [
            ("meet the prod stage standard", "stage"),
            ("add a bats case for the parser", "test"),
            ("coverage for the sweep", "test"),
            ("CI takes 14 min on the nightly #c1124", "ci"),
            ("alerting fires 3x a day on a clean run", "alert"),
            ("sweep is slow, 40s a pass", "perf"),
            ("build performance dropped 30% on the nightly", "stem"),
            ("3 timeouts a day in the sweep", "stem"),
            ("add tests for the parser", "plural"),
        ] {
            assert_eq!(
                save(&p, &log, "demo", None, text, None).unwrap(),
                HEALTH_EXIT,
                "{kind}: {text}"
            );
        }
        assert!(!f.exists(), "a refusal writes nothing");
        let rec = fs::read_to_string(ingest::path(&p)).unwrap_or_default();
        assert!(
            !rec.contains("improvement"),
            "a refusal records nothing: {rec}"
        );
        // NEGATIVE CONTROLS: polish, and a fault word with no measured number (an id is no number).
        for text in [
            "a nicer empty state",
            "the CI badge colour, row ar-5401",
            "slow fade on the menu",
            "add testimonial carousel, up to standardize labels",
            "memory icon for the 3 settings tabs",
            "alert dialog redesign (2026-11-24)",
        ] {
            assert_eq!(
                save(&p, &log, "demo", None, text, None).unwrap(),
                0,
                "{text}"
            );
        }
        assert_eq!(fs::read_to_string(&f).unwrap().matches("\n- ").count(), 6);
        let _ = fs::remove_dir_all(&root);
    }

    /// ar-7912: a security fault or broken behaviour is board work with no number (pmp-345 sat in
    /// improvements.md on no board), and a nicety that names a secret or a fault word is kept.
    #[test]
    fn a_security_fault_or_broken_behaviour_is_refused_with_no_number() {
        let (root, p, log) = project("fault-now");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        for (text, kind) in [
            (
                "Square bearer token logged to pmp-api.log on the prod path",
                "security",
            ),
            ("the api key is printed in the deploy output", "security"),
            ("an auth bypass on the admin route", "security"),
            (
                "fix(hub): the session cookie is hardcoded in the page",
                "security",
            ),
            ("the export crashes on an empty board", "broken"),
            ("saving a note fails and loses data", "broken"),
            ("the hub is down after a reload", "broken"),
            ("login failure on mobile Safari", "broken"),
        ] {
            assert_eq!(
                save(&p, &log, "demo", None, text, None).unwrap(),
                HEALTH_EXIT,
                "{kind}: {text}"
            );
        }
        assert!(!f.exists(), "a refusal writes nothing");
        // NEGATIVE CONTROLS: polish, a secret named with no way out, a fault word in no fault (the
        // intake gate's own negatives among them), whole words only, and a row typed as a feature.
        let kept = [
            "tidy the help text wording",
            "a token count chip on the usage tab",
            "a show password toggle on the login form",
            "the menu logs twice",
            "a reaped item restarts",
            "add a message broker adapter",
            "a token printer preview",
            "error message wording",
            "feat(sessions): a watch for stuck panes",
        ];
        for text in kept {
            assert_eq!(
                save(&p, &log, "demo", None, text, None).unwrap(),
                0,
                "{text}"
            );
        }
        let n = fs::read_to_string(&f).unwrap().matches("\n- ").count();
        assert_eq!(n, kept.len());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_verify_gap_under_its_epic_is_board_work_on_its_text_or_its_session_line() {
        let (root, p, log) = project("verify");
        let mut ev = Event::new(
            "item-added",
            "",
            "agent-runtime",
            "check(epics): verify ar-4819 the views epic",
        );
        ev.item = Some("verify-ar-4819-2".into());
        ingest::record(&p, &ev);
        let mut other = Event::new("item-added", "", "agent-runtime", "fix(views): a row");
        other.item = Some("ar-6520".into());
        ingest::record(&p, &other);
        let gap = "fix(views): the tab drops its filter #of/ar-4819 #agent #from/verify-ar-4819-2";
        assert!(board_work(&p, gap, None).is_some(), "the gap's own #from/");
        assert!(
            board_work(
                &p,
                "fix(views): the tab drops its filter #of/ar-4819",
                Some(gap)
            )
            .is_some(),
            "a backlog row's words, its #from/ on the was: line"
        );
        assert_eq!(
            save(&p, &log, "demo", None, gap, None).unwrap(),
            HEALTH_EXIT
        );
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        assert!(!f.exists(), "a refusal writes nothing");
        // NEGATIVE CONTROLS: a verify pass's follow-up under no epic it verifies (the gate refuses
        // it too, so it is kept here, never stranded), an item that is no verify, one in no record.
        for (text, line) in [
            ("a nicer tab #agent #from/verify-ar-4819-2", None),
            ("a nicer tab #of/ar-1 #agent #from/verify-ar-4819-2", None),
            ("a nicer tab #agent #from/ar-6520", None),
            ("a nicer tab #agent #from/verify-ar-9-9", None),
            ("a nicer tab", Some("a nicer tab #agent #from/ar-6520")),
            ("a nicer tab", None),
        ] {
            assert_eq!(board_work(&p, text, line), None, "{text} {line:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_asks_without_writing() {
        assert!(health_of("meet the prod stage standard #low #agent").is_some());
        assert_eq!(health_of("a nicer empty state"), None);
    }

    #[test]
    fn a_second_line_appends_and_a_repeat_adds_nothing() {
        let (root, p, log) = project("repeat");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        save(&p, &log, "demo", None, "first nicety", None).unwrap();
        save(&p, &log, "demo", None, "second nicety", None).unwrap();
        save(&p, &log, "demo", None, "first   nicety", None).unwrap();
        let got = fs::read_to_string(&f).unwrap();
        assert_eq!(got.matches("first nicety").count(), 1, "{got}");
        assert_eq!(got.matches("# demo - improvements").count(), 1, "{got}");
        assert!(got.contains("second nicety"), "{got}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_repeat_records_one_event_and_routing_tags_are_stripped() {
        let (root, p, log) = project("event");
        save(
            &p,
            &log,
            "demo",
            None,
            "nicety #size/s #pts/1 #p:demo #plan #go #of/x",
            None,
        )
        .unwrap();
        save(&p, &log, "demo", None, "nicety", None).unwrap();
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        assert_eq!(
            rec.matches("\"action\":\"improvement\"").count(),
            1,
            "{rec}"
        );
        let got =
            fs::read_to_string(root.join("lab/projects/current/demo").join(IMPROVEMENTS)).unwrap();
        assert!(got.contains("\n- nicety ("), "{got}");
        assert!(
            !got.contains("#size") && !got.contains("#plan") && !got.contains("#go"),
            "{got}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unreadable_file_is_an_error_not_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("improve-unread-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be: reading it fails with something but NotFound.
        fs::create_dir_all(dir.join(IMPROVEMENTS)).unwrap();
        assert!(append(&dir, "demo", IMPROVEMENTS, "x", "2026-11-19").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn any_file_but_improvements_md_is_refused() {
        let dir = std::env::temp_dir().join(format!("improve-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ideas.md"), "mine\n").unwrap();
        for f in ["ideas.md", "../ideas.md", "summary.md"] {
            assert!(append(&dir, "demo", f, "x", "2026-11-19").is_err(), "{f}");
        }
        assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "mine\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_text_and_an_unknown_project_write_nothing() {
        let (root, p, log) = project("bad");
        assert_eq!(
            save(&p, &log, "demo", None, "  #agent  #low ", None).unwrap(),
            1
        );
        assert!(save(&p, &log, "nosuch", None, "x", None).is_err());
        assert!(!root
            .join("lab/projects/current/demo")
            .join(IMPROVEMENTS)
            .exists());
        assert!(!ingest::path(&p).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
