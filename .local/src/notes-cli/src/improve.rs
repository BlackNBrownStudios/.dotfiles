//! `notes improve <project> -- "<text>"`: an agent's nice-to-have, kept where it can be pulled
//! from and never filed as a board row. The triager's `improvement` verdict (the priority rubric
//! in `notes inbox-triage`) is the caller. The line goes to the project's `improvements.md`,
//! created from `templates/improvements.md` on the first write, and into the chain event log as
//! `improvement`, like every other write of intake.
//!
//! `ideas.md` is the person's own file: this writer targets `improvements.md` only
//! ([`IMPROVEMENTS`]) and refuses any other name ([`append`]), so no agent path can write it.
//! Promoting a line to work stays `notes ptask <project> --owner agent add`, which leaves the line in
//! place; `--close "<text>" --proof <ref>` ([`close`]) is the one way a line leaves the file, and
//! past [`CAP`] lines a write closes the oldest one without a human `#want/` tag the same way ([`evict`]),
//! sending it to the outbox first when the gate calls it board work.

use crate::admission;
use crate::config::Profile;
use crate::ingest::{self, Event};
use crate::md;
use crate::projects;
use agent_core::cli::Logger;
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

/// What [`health`] calls a missing test: test work, which the intake gate refuses from an agent
/// whatever it names ([`kind_work`]).
const ADDS_TEST: &str = "adds a test for shipped behaviour";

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
    let low = own_words(text);
    let words: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |phrase: &str| has_phrase(&words, phrase);
    if STAGE.iter().any(|p| has(p)) {
        return Some("closes a stage-standard criterion");
    }
    if TEST.iter().any(|p| has(p)) {
        return Some(ADDS_TEST);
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

/// Why `text` is the step a merged PR left for after its deploy, as agent-land titles it
/// (`merge_step_add`: `check(deploy): <step> (left by <pr>)`), or `None`. It is owed work of that
/// PR: the one home-config#2622 left was shelved, and what the merge had cut went unseen
/// (ar-11375). Only that title counts, so `chore(deploy): ...` or prose about a deploy check stays
/// a nicety.
fn after_deploy(text: &str) -> Option<&'static str> {
    let low = own_words(text);
    low.strip_prefix("- [ ] ")
        .unwrap_or(&low)
        .starts_with("check(deploy):")
        .then_some("checks a merged change once it is live")
}

/// Whether `text` is owed work of a pull request: the step a merged PR left for after its deploy
/// ([`after_deploy`]) or the landing of a named PR ([`land_pr`]). It is no agent's new work, so the
/// intake kind check passes it (`gate::kind_refusal`), a `check(deploy):` step included.
pub(crate) fn owed(text: &str) -> bool {
    let text = one_line(text);
    after_deploy(&text).or_else(|| land_pr(&text)).is_some()
}

/// Why `text` asks to land a named pull request (`land PR #42`, `fix(x): land o/r#42 ...`), or
/// `None`. An open PR with no live owner is owed work: kept in `improvements.md` it is read by
/// nobody, and every PR behind it waits (2026-12-31: land-7829 went there and stranded #7731 and
/// #7780; ar-12799). Only `land` as the first word after an optional `type(scope):`, followed by a
/// PR reference, counts, so `land the branch` or prose about landing stays a nicety.
fn land_pr(text: &str) -> Option<&'static str> {
    let low = own_words(text);
    let mut words = low
        .strip_prefix("- [ ] ")
        .unwrap_or(&low)
        .split_whitespace();
    let mut first = words.next()?;
    // A conventional-commit type, scoped or not (`fix:`, `chore(ci):`).
    if first.ends_with(':') {
        first = words.next()?;
    }
    if first != "land" {
        return None;
    }
    // Words that may stand between `land` and the reference: `land the open PR #42`.
    const FILLER: [&str; 5] = ["the", "open", "green", "pr", "prs"];
    let mut keyword = false;
    for w in words {
        let w = w.trim_matches(['(', ')', ',', '.', ':', ';']);
        if FILLER.contains(&w) {
            keyword |= w.starts_with("pr");
            continue;
        }
        let pr = pr_ref(w) || (keyword && digits(w));
        return pr.then_some("lands an open pull request");
    }
    None
}

/// Whether `w`, trailing punctuation aside, is all ASCII digits.
fn digits(w: &str) -> bool {
    let w = w.trim_end_matches([',', '.', ':', ';', ')']);
    !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `w` names a pull request: `#42`, `repo#42`, `owner/repo#42` or a `/pull/42` URL.
fn pr_ref(w: &str) -> bool {
    if let Some((_, n)) = w.split_once("/pull/") {
        return digits(n.split(['/', '#', '?']).next().unwrap_or(""));
    }
    w.rsplit_once('#').is_some_and(|(repo, n)| {
        digits(n)
            && repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    })
}

/// `text` lower-cased without its slug tags: a slug tag is bookkeeping, so `#plan/agent-stuck-fix`
/// names no fault and no stage (ar-10733). A bare topic tag (`#ci`, `#perf`) is the row's own word.
fn own_words(text: &str) -> String {
    text.to_ascii_lowercase()
        .split_whitespace()
        .filter(|w| !(w.starts_with('#') && w.contains('/')))
        .collect::<Vec<_>>()
        .join(" ")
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
/// typed as new work ([`md::NEW_WORK_TYPES`]) names no fault: `feat(sessions): a watch for
/// stuck panes` is a feature, and the intake gate admits what this returns.
fn fault_now(words: &[&str]) -> Option<&'static str> {
    if words
        .first()
        .is_some_and(|w| md::NEW_WORK_TYPES.contains(w))
    {
        return None;
    }
    let any = |list: &[&str]| list.iter().any(|p| has_phrase(words, p));
    if any(&VULN) || (any(&SECRET) && any(&EXPOSED)) {
        return Some("fixes a security fault");
    }
    any(&BROKEN).then_some("fixes broken behaviour")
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
    let have = md::read_or_empty(&path)?;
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
    /// The session line the text came from (a board row's `was:` line), read only for the
    /// `#from/<item>` the row's own words may have lost: a verify gap under its epic is board work
    #[arg(long, value_name = "LINE")]
    line: Option<String>,
    /// Close the one line with this text (its `(YYYY-MM-DD)` stamp ignored): remove it from
    /// `improvements.md` and log `improvement-closed` with `--proof`. Exit 1, nothing written,
    /// when no line or more than one matches, or the proof is not one of the four kinds
    #[arg(long, value_name = "TEXT", requires = "proof", conflicts_with_all = ["why", "check", "line", "text"])]
    close: Option<String>,
    /// What closes the line: `pr:<owner/repo#N>`, `row:<id>`, `commit:<sha>` or `note:<why stale>`
    // clap skips a missing `requires` target that conflicts with a present arg (`close` conflicts
    // with `text`), so `--proof` names `text` itself
    #[arg(long, value_name = "REF", requires = "close", conflicts_with = "text")]
    proof: Option<String>,
    #[arg(required_unless_present = "close", num_args = 1..)]
    text: Vec<String>,
}

/// `notes improve`: print `improved <project>: <text>` and record it (`--close` removes a line
/// instead, [`close`]). Exit 1 on an empty text, exit 3 (nothing written) on board work, which
/// stays on the board; a project that is not one is an error naming it.
pub fn run(p: &Profile, log: &Logger, a: Args) -> Result<i32> {
    if let (Some(text), Some(proof)) = (a.close.as_deref(), a.proof.as_deref()) {
        return close(p, log, &a.project, text, proof);
    }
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
        return Ok(board_work(p, &text, line)?.map_or(0, refused));
    }
    save(p, log, &a.project, a.why.as_deref(), &text, line)
}

/// Why `text` (a row or a line, its bookkeeping tags ignored) is health work ([`health`]), a
/// merged PR's after-deploy check ([`after_deploy`]) or an open PR to land ([`land_pr`]), or `None`: what `--check` answers, and what
/// the intake gate (`gate.rs`) admits onto a gated board.
pub(crate) fn health_of(text: &str) -> Option<&'static str> {
    let text = one_line(text);
    if let Some(why) = after_deploy(&text).or_else(|| land_pr(&text)) {
        return Some(why);
    }
    if alarm_row(&text) {
        return None;
    }
    health(&text)
}

/// Whether `text`, a line or a `- [ ]` row, is an alert's or watch's own row. Its words are the
/// alarm's name and rule (`intake-stuck`, `expected: no failed run`), no evidence of a fault, so
/// only its `#why/` level says whether it is a live red (ar-10988).
fn alarm_row(text: &str) -> bool {
    text.split_whitespace()
        .find(|w| !w.starts_with('#') && w.contains(|c: char| c.is_alphanumeric()))
        .is_some_and(|w| ["check(alert):", "check(watch):"].contains(&w))
}

/// Whether `text`, a line or a row, is CI, test, build, deploy or marketing work, which the intake
/// gate refuses from an agent whatever it names (`gate::kind_refusal`): by the gate's own words
/// ([`crate::gate::human_only`]), or as a line triage would title `test(...)` or `ci(...)`: a
/// missing test, or a measured fault of `ci`. Such a line is never board work, so this list keeps
/// the line the gate refused; owed work of a PR ([`owed`]) is not such a line.
fn kind_work(text: &str) -> bool {
    if owed(text) {
        return false;
    }
    let health = health_of(text);
    crate::gate::human_only(None, text).is_some()
        || health == Some(ADDS_TEST)
        || (health.is_some()
            && own_words(&one_line(text))
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| w == "ci"))
}

/// Why `text` belongs on the board and never in `improvements.md`: what the intake gate admits by
/// its admission row, so a line the gate refuses is always kept here (`gate::refusal`). Health work
/// while `notes-gate-health` is on, a critical `#why/` reason while `notes-gate-why` is
/// (`gate::evidenced`; ar-9020), or a verify gap while `notes-gate-verify-gap` is
/// (`gate::verify_gap_of` on `text` or its session `line`, read before [`one_line`] drops `#from/`).
/// A verify gap shelved leaves its epic landed with its verify spent (ar-6520). A line carrying the
/// person's want (`gate::carried_want`, while `notes-gate-want` is on) is their ask, which the gate
/// never refuses: shelved here it sat unread though the human had asked for it (ar-12979). CI,
/// test, build, deploy and marketing work an agent thought of never is ([`kind_work`]).
fn board_work(p: &Profile, text: &str, line: Option<&str>) -> Result<Option<&'static str>> {
    if std::iter::once(text)
        .chain(line)
        .any(|t| crate::gate::carried_want(t).is_some())
    {
        return Ok(Some("it carries the person's #want/, their ask"));
    }
    // A verify gap passes the kind check too (gate::pass_admits), so it is read first.
    if std::iter::once(text)
        .chain(line)
        .any(|t| crate::gate::verify_gap_of(p, t, text))
    {
        return Ok(Some("a gap a verify pass found in its epic"));
    }
    if kind_work(text) {
        return Ok(None);
    }
    if let Some(why) = admission::exempt(admission::GATE_HEALTH)
        .then(|| health_of(text))
        .flatten()
    {
        return Ok(Some(why));
    }
    for t in std::iter::once(text).chain(line) {
        if crate::gate::evidenced(t)? {
            return Ok(Some("its #why/ reason is urgent or high"));
        }
    }
    Ok(None)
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
    if let Some(why) = board_work(p, text, line)? {
        return Ok(refused(why));
    }
    let text = one_line(text);
    let dir = projects::project_dir(p, project)?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let _lock = md::lock_file(&p.state_dir.join("improvements.lock"))?;
    let added = append(&dir, project, IMPROVEMENTS, &text, &day)?;
    // A repeat (a retry after a failed removal) is no second improvement in the record.
    if added {
        let mut ev = Event::new("improvement", "", project, &text);
        ev.why = ingest::set(why);
        ingest::record(p, &ev);
        log.info("improve", &format!("{project}: kept in {IMPROVEMENTS}"));
        evict(p, log, project, &dir.join(IMPROVEMENTS))?;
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

/// A `--proof` value normalized to `kind:value`, or why it is not one. `pr:` takes `owner/repo#N`
/// (a bare number is no PR across repos), `commit:` a hex sha, `row:` and `note:` any words.
fn check_proof(proof: &str) -> Result<String, &'static str> {
    let Some((kind, val)) = proof.trim().split_once(':') else {
        return Err("the proof is not <kind>:<value>");
    };
    let (kind, val) = (kind.trim(), val.trim());
    if val.is_empty() {
        return Err("the proof has no value after the colon");
    }
    match kind {
        "row" | "note" => {}
        "pr" => {
            if !md::is_pr_ref(val) {
                return Err("a pr proof is owner/repo#N");
            }
        }
        "commit" => {
            if val.len() < 7 || !val.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("a commit proof is a hex sha of 7 or more digits");
            }
        }
        _ => return Err("the proof kind is not pr, row, commit or note"),
    }
    Ok(format!("{kind}:{val}"))
}

/// The index of the one line of `have` that `want` names, else why none does. A line is `- text`
/// with an optional ` (YYYY-MM-DD)` stamp, which never counts. Whole-text matches come first, so a
/// line whose words contain another's is still closed by its own; with no whole match, a text
/// found inside exactly one line names it. Two lines either way is ambiguous.
fn pick_line(have: &str, want: &str) -> Result<usize, String> {
    // A line copied from the file keeps its `- ` and stamp; neither counts.
    let want = want.trim();
    let want = strip_stamp(want.strip_prefix("- ").unwrap_or(want)).to_lowercase();
    let texts: Vec<(usize, String)> = have
        .lines()
        .enumerate()
        .filter_map(|(i, l)| {
            l.strip_prefix("- ")
                .map(|r| (i, strip_stamp(r.trim_end()).to_lowercase()))
        })
        .collect();
    let whole: Vec<usize> = texts
        .iter()
        .filter(|(_, t)| *t == want)
        .map(|(i, _)| *i)
        .collect();
    let hits = if whole.is_empty() {
        texts
            .iter()
            .filter(|(_, t)| t.contains(&want))
            .map(|(i, _)| *i)
            .collect()
    } else {
        whole
    };
    match hits.as_slice() {
        [i] => Ok(*i),
        [] => Err("no line matches".into()),
        many => Err(format!("{} lines match; give more of the text", many.len())),
    }
}

/// `--close`: remove the one line `text` names from the project's `improvements.md` and log
/// `improvement-closed` with the proof. Exit 1 with nothing written when the proof is malformed,
/// or no line or more than one matches.
fn close(p: &Profile, log: &Logger, project: &str, text: &str, proof: &str) -> Result<i32> {
    let text = one_line(text);
    if text.is_empty() {
        eprintln!("nothing to close: the text is empty");
        return Ok(1);
    }
    let proof = match check_proof(proof) {
        Ok(v) => v,
        Err(why) => {
            eprintln!("not closed: {why}");
            return Ok(1);
        }
    };
    let dir = projects::project_dir(p, project)?;
    let path = dir.join(IMPROVEMENTS);
    let _lock = md::lock_file(&p.state_dir.join("improvements.lock"))?;
    let have = md::read_or_empty(&path)?;
    let i = match pick_line(&have, &text) {
        Ok(i) => i,
        Err(why) => {
            eprintln!("not closed: {why} in {project}'s {IMPROVEMENTS}");
            return Ok(1);
        }
    };
    let words = remove_line(p, log, project, &path, &have, i, &proof)?;
    println!("closed {project}: {words} ({proof})");
    Ok(0)
}

/// Remove line `i` of `have` from `path` and log `improvement-closed` with `proof` (already
/// checked); the caller holds the improvements lock. Returns the line's words, stamp dropped.
fn remove_line(
    p: &Profile,
    log: &Logger,
    project: &str,
    path: &Path,
    have: &str,
    i: usize,
    proof: &str,
) -> Result<String> {
    let mut kept = String::new();
    let mut closed = "";
    for (n, l) in have.split_inclusive('\n').enumerate() {
        if n == i {
            closed = l.trim_end();
        } else {
            kept.push_str(l);
        }
    }
    md::write_atomic(path, &kept)?;
    let words = strip_stamp(closed.strip_prefix("- ").unwrap_or(closed)).to_string();
    let mut ev = Event::new("improvement-closed", "", project, &words);
    // Only a pr or commit proof names a delivery; a row or note stays in `why`.
    if proof.starts_with("pr:") || proof.starts_with("commit:") {
        ev = ev.proof(proof);
    }
    ev.why = Some(proof.to_string());
    ingest::record(p, &ev);
    log.info(
        "improve",
        &format!("{project}: closed a line of {IMPROVEMENTS} ({proof})"),
    );
    Ok(words)
}

/// The most `- ` lines one project's `improvements.md` keeps, so the list stays readable (the
/// human's answer to ask EEjIa8: a cap, no age limit).
// limit(size): bounds one file a person reads; no work waits on it
const CAP: usize = 100;
/// Does `line` carry the person's own want (`#want/<channel>`, a human channel)? The cap never
/// closes one. [`board_work`] refuses a new one, so only lines kept before it did carry it.
fn human_want(line: &str) -> bool {
    md::find_hashtags(line)
        .iter()
        .filter_map(|t| t.strip_prefix("want/"))
        .any(|w| projects::want_channel(w).is_ok_and(projects::human_channel))
}

/// The words of an evicted line as the outbox takes them: no marker comment, no tag only notes
/// writes (`#origin/`, `#want/`), which would pass triage's gate as a vouched writer's, and no
/// stale route ([`one_line`]).
fn follow_up_words(text: &str) -> String {
    one_line(&crate::project_tasks::without_carried_tags(
        &md::without_comments(text),
    ))
}

/// The proof an eviction is logged with.
const EVICTED: &str = "note:evicted at cap";

/// While `path` holds more than [`CAP`] lines, close its oldest line that is no [`human_want`]
/// through [`remove_line`]. Lines are appended in order, so the first is the oldest and the last
/// is the one just written, which is never evicted: when every older line is kept, the file stays
/// over the cap. A line [`board_work`] or [`names_plan`] refuses (written before its gate, or by
/// hand) is work, not a nicety: it goes to the outbox as an agent follow-up first, so a failed
/// second write leaves it in both places, never in neither (ar-12977: the first cap run dropped
/// 114 such lines). The caller holds the improvements lock.
fn evict(p: &Profile, log: &Logger, project: &str, path: &Path) -> Result<()> {
    loop {
        let have =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let lines: Vec<(usize, &str)> = have
            .lines()
            .enumerate()
            .filter(|(_, l)| l.starts_with("- "))
            .collect();
        if lines.len() <= CAP {
            return Ok(());
        }
        // The last line is the one just written: it is never its own eviction.
        let Some(&(i, l)) = lines[..lines.len() - 1]
            .iter()
            .find(|(_, l)| !human_want(l))
        else {
            return Ok(());
        };
        let text = strip_stamp(&l[2..]);
        let work = if names_plan(text) {
            Some("it names a plan file")
        } else {
            board_work(p, text, None)?
        };
        let proof = match work {
            Some(why) => {
                let line = format!(
                    "- [ ] #agent #p:{project} #from/{} {}",
                    ingest::writer(),
                    follow_up_words(text)
                );
                crate::outbox::append(p, log, std::slice::from_ref(&line))?;
                format!("note:to the outbox at cap, board work ({why})")
            }
            None => EVICTED.to_string(),
        };
        let words = remove_line(p, log, project, path, &have, i, &proof)?;
        println!("closed {project}: {words} ({proof})");
    }
}

#[cfg(test)]
mod cap_tests;

#[cfg(test)]
mod tests;
