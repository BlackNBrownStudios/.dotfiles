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
//! past [`CAP`] lines a write closes the oldest one not tagged `#want/human` the same way ([`evict`]).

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

/// Why `text` is health work, not a nice-to-have, or `None`. Health work closes a named
/// stage-standard criterion, adds a test for shipped behaviour that has none, fixes a CI, perf
/// or alerting fault backed by a number, or fixes a security fault or broken behaviour (no number
/// needed; ar-7912); the human wants all of it done, so it never goes to
/// `improvements.md` (2026-11-24: 100 such rows were moved there and restored by hand). A false
/// positive keeps one row on the board; a false negative loses the work, so the lists lean wide.
/// What [`health`] calls a missing test: test work, which the intake gate refuses from an agent
/// whatever it names ([`kind_work`]).
const ADDS_TEST: &str = "adds a test for shipped behaviour";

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
/// The tag of a line the human wants kept: the cap never closes one. [`board_work`] refuses a new
/// one, so only lines kept before it did carry it.
const KEEP_TAG: &str = "#want/human";
/// The proof an eviction is logged with.
const EVICTED: &str = "note:evicted at cap";

/// While `path` holds more than [`CAP`] lines, close its oldest line without [`KEEP_TAG`] that is
/// not board work ([`board_work`] on its stored words, what `--check` answers for them; a verify
/// gap needs the `#from/` that [`one_line`] dropped, so that leg cannot fire here) through
/// [`remove_line`]. A board-work
/// line got here before the gate refused its kind: evicted, it is lost unfiled (2026-12-30: the cap
/// closed 117 such lines across three projects, ar-12978), so it stays until it is filed and
/// closed. Lines are appended in order, so the first is the oldest and the last is the one just
/// written, which is never evicted: when every older line is kept, the file stays over the cap.
/// The caller holds the improvements lock.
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
        let mut oldest = None;
        for &(i, l) in &lines[..lines.len() - 1] {
            if !l
                .split_whitespace()
                .any(|w| w.eq_ignore_ascii_case(KEEP_TAG))
                && board_work(p, &l[2..], None)?.is_none()
            {
                oldest = Some(i);
                break;
            }
        }
        let Some(i) = oldest else {
            return Ok(());
        };
        let words = remove_line(p, log, project, path, &have, i, EVICTED)?;
        println!("closed {project}: {words} ({EVICTED})");
    }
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
            ("alerting fires 3x a day on a clean run", "alert"),
            ("sweep is slow, 40s a pass", "perf"),
            ("build performance dropped 30% on the nightly", "stem"),
            ("3 timeouts a day in the sweep", "stem"),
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
        // Test and CI work is health work, yet an agent's is refused at the board whatever it
        // names (gate::kind_refusal, the human 2026-12-31), so this list keeps it.
        for text in [
            "add a bats case for the parser",
            "coverage for the sweep",
            "CI takes 14 min on the nightly #c1124",
            "add tests for the parser",
        ] {
            assert!(health_of(text).is_some(), "{text}");
            assert_eq!(
                save(&p, &log, "demo", None, text, None).unwrap(),
                0,
                "{text}"
            );
        }
        assert_eq!(fs::read_to_string(&f).unwrap().matches("\n- ").count(), 10);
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

    /// ar-10733: a slug tag's words are bookkeeping, not the row's own, so a plan slug with `stuck` in
    /// it names no broken behaviour; the same words in the prose still do.
    #[test]
    fn a_fault_word_in_a_tag_slug_is_kept_and_in_the_prose_is_refused() {
        let (root, p, log) = project("tag-slug");
        let tagged = "tidy the panel wording #plan/agent-stuck-fix #size/s";
        assert_eq!(health_of(tagged), None, "{tagged}");
        assert_eq!(save(&p, &log, "demo", None, tagged, None).unwrap(), 0);
        let prose = "tidy the panel wording, the agent is stuck";
        assert_eq!(health_of(prose), Some("fixes broken behaviour"), "{prose}");
        assert_eq!(
            save(&p, &log, "demo", None, prose, None).unwrap(),
            HEALTH_EXIT
        );
        // A bare topic tag is the row's own word: `#ci` with a measured number is still health work.
        let topic = "the nightly build takes 14 min #ci";
        assert!(health_of(topic).is_some(), "{topic}");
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
        assert!(
            board_work(&p, gap, None).unwrap().is_some(),
            "the gap's own #from/"
        );
        assert!(
            board_work(
                &p,
                "fix(views): the tab drops its filter #of/ar-4819",
                Some(gap)
            )
            .unwrap()
            .is_some(),
            "a board row's words, its #from/ on the was: line"
        );
        assert_eq!(
            save(&p, &log, "demo", None, gap, None).unwrap(),
            HEALTH_EXIT
        );
        // A gap that is test work too: the gate admits it as a verify gap, so it is board work.
        let tested =
            "test(views): no test covers the tab filter #of/ar-4819 #agent #from/verify-ar-4819-2";
        assert!(board_work(&p, tested, None).unwrap().is_some(), "{tested}");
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
            assert_eq!(board_work(&p, text, line).unwrap(), None, "{text} {line:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_asks_without_writing() {
        assert!(health_of("meet the prod stage standard #low #agent").is_some());
        assert_eq!(health_of("a nicer empty state"), None);
    }

    /// ar-10988: a watch named for the fault it looks for is no evidence of one.
    #[test]
    fn an_alarm_rows_own_words_are_no_health_work() {
        for text in [
            "check(watch): intake-stuck tripped since 2026-12-20 #normal #why/fault",
            "- [ ] #agent #from/fleet-bench check(watch): x tripped, expected: no failed run",
            "#red check(alert): JobFailed gc firing, 3 timeouts a day #low #why/minor-fault",
        ] {
            assert_eq!(health_of(text), None, "{text}");
        }
        // NEGATIVE CONTROL: another row that names an alarm is judged by its words.
        let fix = "fix(triage): check(watch): intake-stuck is broken";
        assert_eq!(health_of(fix), Some("fixes broken behaviour"));
    }

    #[test]
    fn a_line_carrying_the_persons_want_is_refused_and_a_machine_want_is_kept() {
        let (root, p, log) = project("want");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        // The gate never refuses the person's ask (admission row notes-gate-want), so a shelved one
        // is their words lost (ar-12979): on the text, or on the session line it came from.
        let text = "fix(notes): rename the sync flag #normal #why/fault";
        for (t, line) in [
            (format!("#want/human {text}"), None),
            (format!("{text} #want/voice"), None),
            (
                text.to_string(),
                Some(format!("#from/abc12345 #want/human {text}")),
            ),
        ] {
            assert!(
                board_work(&p, &t, line.as_deref()).unwrap().is_some(),
                "{t}"
            );
        }
        let want = format!("#from/abc12345 #want/human {text}");
        assert_eq!(
            save(&p, &log, "demo", None, &want, None).unwrap(),
            HEALTH_EXIT
        );
        assert!(!f.exists(), "a refused want writes nothing");
        // NEGATIVE CONTROLS: a machine channel (`outbox`, `ask`) is no ask, and no want is no ask.
        for t in [
            format!("#want/outbox {text}"),
            format!("#want/ask {text}"),
            text.to_string(),
        ] {
            assert_eq!(board_work(&p, &t, None).unwrap(), None, "{t}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_critical_reason_is_refused_and_a_plain_fault_is_kept() {
        let (root, p, _) = project("reason");
        // The gate admits each of these (gate::refusal_in), so a shelved one is lost work (ar-9020).
        for text in [
            "check(alert): NodeLoadHigh raspberrypi firing #high #why/firing-alert",
            "check(watch): disk-free tripped since 12-08 #high #why/runtime-fault",
            "fix(notes): rename the sync flag #high #why/runtime-fault",
            "fix(hub): the board is down #urgent #why/outage",
        ] {
            assert!(board_work(&p, text, None).unwrap().is_some(), "{text}");
        }
        // CI work is no board work whatever its reason (gate::kind_refusal refuses it there).
        let red = "fix(ci): main is red on the bats job #why/red-main";
        assert_eq!(board_work(&p, red, None).unwrap(), None, "{red}");
        let plain = "fix(notes): rename the sync flag";
        let was = "fix(notes): rename the sync flag #high #why/runtime-fault #agent";
        assert!(
            board_work(&p, plain, Some(was)).unwrap().is_some(),
            "the reason on its was: line"
        );
        // NEGATIVE CONTROLS: a reason below high, or one the gate never admits on its own, stays an
        // improvement, as does no reason at all. A firing alert or tripped watch is no exception:
        // its row's level says whether it is a live red (ar-10988).
        for text in [
            plain,
            "check(alert): NodeLoadHigh raspberrypi firing #normal #why/fault",
            "check(watch): disk-free tripped since 12-08 #low #why/minor-fault",
            "check(probe): ssh-razer firing since 12-10",
            "fix(ui): a nicer toast when an alert fires",
            "fix(dispatch): a log line says start twice #normal #why/fault",
            "fix(ui): a typo in the footer #why/quick-fault",
            "chore(ui): a nicer empty state #why/requested",
            "chore(notes): tidy the help text #low #why/upkeep",
            "an alert dialog redesign",
            "feat(game): weapon firing feedback",
            "feat(alerts): a probe that fires on stuck panes",
        ] {
            assert_eq!(board_work(&p, text, None).unwrap(), None, "{text}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_merged_prs_after_deploy_check_is_board_work_and_other_deploy_lines_are_kept() {
        for text in [
            // as triage hands over a held step, then as a queue add with an origin, then the row filed
            "#agent #from/ar-10700 check(deploy): read rust jobs created_at to started_at over the \
             #high #at/2026-12-21/2200 #needs/cluster #owner/agent",
            "#agent #from/ar-9669 #origin/agent-queue check(deploy): recheck the hub page #high",
            "- [ ] check(deploy): read the menu page (left by o/r#42) #low #why/upkeep",
        ] {
            assert_eq!(
                health_of(text),
                Some("checks a merged change once it is live"),
                "{text}"
            );
        }
        // NEGATIVE CONTROLS: deploy work that is no merged PR's step.
        for text in [
            "chore(deploy): tidy the help text",
            "feat(deploy): a nicer progress line",
            "check(docs): read the deploy page",
            "a nicer check(deploy): title",
        ] {
            assert_eq!(health_of(text), None, "{text}");
        }
    }

    #[test]
    fn a_line_that_lands_a_named_pr_is_board_work_and_other_land_lines_are_kept() {
        for text in [
            // land-7829 as its session wrote it (ar-12799), then the plain forms
            "#agent #from/ar-12550 fix(agent-runtime): land BlackNBrownStudios/.dotfiles#7829 \
             (ar-12678's fix: overlay gate refuses a #high #owner/agent",
            "land PR #7829",
            "chore(dotfiles): land pr 7829, it is green",
            "- [ ] land #42: merge main first #normal #why/upkeep",
            "land dotfiles#42",
            "land https://github.com/o/r/pull/42",
            "land PRs #41 and #42",
            "fix: land #42",
            "chore: land PR #42",
            "land the PR #42",
            "land the open PR #42",
            "land (#42)",
            "land https://github.com/o/r/pull/42#issuecomment-1",
        ] {
            assert_eq!(
                health_of(text),
                Some("lands an open pull request"),
                "{text}"
            );
        }
        // NEGATIVE CONTROLS: landing that names no PR, or a PR named past the first word.
        for text in [
            "land the committed branch forgejo-ops-worker-logs",
            "chore(deploy): land the PRs the human approved: platform 1833",
            "feat(ui): a landing page for #42",
            "fix(land): the gate reads #42 wrong when main moves",
            "land the page",
            "land pr later",
            "land the open branch 42",
        ] {
            assert_eq!(land_pr(&one_line(text)), None, "{text}");
        }
        // What inbox-triage's `notes improve` call does with the session's line: the land line is
        // refused (exit 3, so triage files it as a row) and writes nothing; the branch is kept.
        let (root, p, log) = project("land-pr");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        let land =
            "#agent #from/ar-12550 fix(demo): land o/.dotfiles#7829, the gate fix #owner/agent";
        assert_eq!(
            save(&p, &log, "demo", None, land, None).unwrap(),
            HEALTH_EXIT
        );
        assert!(!f.exists(), "a refused land line was written: {land}");
        let branch = "#agent #from/ar-12552 chore(deploy): land the committed branch lobby-x";
        assert_eq!(save(&p, &log, "demo", None, branch, None).unwrap(), 0);
        let kept = fs::read_to_string(&f).unwrap();
        assert!(
            kept.contains("lobby-x") && !kept.contains("#7829"),
            "{kept}"
        );
        let _ = fs::remove_dir_all(&root);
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

    #[test]
    fn close_removes_the_one_line_and_logs_the_proof() {
        let (root, p, log) = project("close");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        for t in [
            "a nicer empty state",
            "a nicer empty state for the inbox",
            "dark mode",
        ] {
            assert_eq!(save(&p, &log, "demo", None, t, None).unwrap(), 0);
        }
        // Whole-text match wins over a longer line that contains it.
        assert_eq!(
            close(&p, &log, "demo", "a nicer empty state", "row:ar-1234").unwrap(),
            0
        );
        let got = fs::read_to_string(&f).unwrap();
        assert!(
            !got.contains("\n- a nicer empty state (")
                && got.contains("- a nicer empty state for the inbox (")
                && got.contains("- dark mode ("),
            "{got}"
        );
        assert!(got.starts_with("# demo - improvements\n"), "{got}");
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        let ev = rec
            .lines()
            .find(|l| l.contains("\"action\":\"improvement-closed\""))
            .unwrap();
        assert!(
            ev.contains("\"why\":\"row:ar-1234\"")
                && ev.contains("\"text\":\"a nicer empty state\""),
            "{ev}"
        );
        // A pr proof lands on the event's pr field.
        assert_eq!(
            close(&p, &log, "demo", "dark mode", "pr:owner/repo#12").unwrap(),
            0
        );
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        assert!(rec.contains("\"pr\":\"owner/repo#12\""), "{rec}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_ambiguous_missing_or_unproved_close_writes_nothing_and_exits_1() {
        let (root, p, log) = project("close-bad");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        for t in ["polish the inbox page", "polish the board page"] {
            assert_eq!(save(&p, &log, "demo", None, t, None).unwrap(), 0);
        }
        let before = fs::read_to_string(&f).unwrap();
        let events = fs::read_to_string(ingest::path(&p)).unwrap();
        for (text, proof) in [
            ("polish", "row:ar-1"),
            ("nothing like it", "row:ar-1"),
            ("polish the inbox page", "pr:12"),
            ("polish the inbox page", "whatever"),
            ("polish the inbox page", "commit:xyz"),
            ("polish the inbox page", "note:"),
            ("polish the inbox page", "pr: owner/repo"),
        ] {
            assert_eq!(
                close(&p, &log, "demo", text, proof).unwrap(),
                1,
                "{text} {proof}"
            );
        }
        assert_eq!(fs::read_to_string(&f).unwrap(), before);
        assert_eq!(fs::read_to_string(ingest::path(&p)).unwrap(), events);
        assert_eq!(
            check_proof("commit:0123abc").as_deref(),
            Ok("commit:0123abc")
        );
        assert_eq!(
            check_proof(" note:stale, shipped ").as_deref(),
            Ok("note:stale, shipped")
        );
        assert_eq!(
            check_proof("pr: owner/repo#12").as_deref(),
            Ok("pr:owner/repo#12")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_101st_line_closes_the_oldest_line_but_a_human_want() {
        let (root, p, log) = project("cap");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        // `notes improve` refuses a want (board_work), so the kept line is one written before it did.
        let want = "keep this one #want/human";
        assert_eq!(save(&p, &log, "demo", None, "seed", None).unwrap(), 0);
        let seeded = fs::read_to_string(&f)
            .unwrap()
            .replace("- seed (", &format!("- {want} ("));
        fs::write(&f, seeded).unwrap();
        for n in 1..=CAP {
            assert_eq!(
                save(&p, &log, "demo", None, &format!("nicety {n}"), None).unwrap(),
                0
            );
        }
        let got = fs::read_to_string(&f).unwrap();
        assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
        assert!(got.contains(&format!("- {want} (")), "{got}");
        assert!(
            !got.contains("- nicety 1 (") && got.contains("- nicety 2 ("),
            "{got}"
        );
        assert!(got.contains(&format!("- nicety {CAP} (")), "{got}");
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        let closed: Vec<&str> = rec
            .lines()
            .filter(|l| l.contains("\"action\":\"improvement-closed\""))
            .collect();
        assert_eq!(closed.len(), 1, "{rec}");
        assert!(
            closed[0].contains("\"why\":\"note:evicted at cap\"")
                && closed[0].contains("\"text\":\"nicety 1\""),
            "{}",
            closed[0]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cap_never_closes_a_line_the_gate_calls_board_work() {
        let (root, p, log) = project("cap-board");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        assert_eq!(save(&p, &log, "demo", None, "a nicety", None).unwrap(), 0);
        // Written before the gate refused its kind: `save` would refuse it now.
        let board = "sweep is slow, 40s a pass";
        let have = fs::read_to_string(&f).unwrap();
        fs::write(
            &f,
            have.replace(
                "- a nicety (",
                &format!("- {board} (2026-11-25)\n- a nicety ("),
            ),
        )
        .unwrap();
        for n in 1..=CAP {
            assert_eq!(
                save(&p, &log, "demo", None, &format!("nicety {n}"), None).unwrap(),
                0
            );
        }
        let got = fs::read_to_string(&f).unwrap();
        assert!(got.contains(&format!("- {board} (")), "{got}");
        assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
        // NEGATIVE CONTROL: the niceties around it are the ones the cap closed.
        assert!(
            !got.contains("- a nicety (")
                && !got.contains("- nicety 1 (")
                && got.contains("- nicety 2 ("),
            "{got}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_line_past_a_full_file_of_human_wants_is_kept() {
        let (root, p, log) = project("cap-wants");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        for n in 1..=CAP {
            assert_eq!(
                save(&p, &log, "demo", None, &format!("want {n}"), None).unwrap(),
                0
            );
        }
        // Lines kept before `notes improve` refused a want (board_work): it writes none today.
        let mut have = fs::read_to_string(&f).unwrap();
        for n in 1..=CAP {
            have = have.replace(
                &format!("- want {n} ("),
                &format!("- want {n} #want/human ("),
            );
        }
        fs::write(&f, have).unwrap();
        assert_eq!(save(&p, &log, "demo", None, "a nicety", None).unwrap(), 0);
        let got = fs::read_to_string(&f).unwrap();
        assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP + 1);
        assert!(got.contains("- a nicety ("), "{got}");
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        assert!(!rec.contains("improvement-closed"), "{rec}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_line_copied_with_its_stamp_closes_and_a_note_proof_fills_no_pr_or_sha() {
        let (root, p, log) = project("close-copy");
        let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
        assert_eq!(save(&p, &log, "demo", None, "dark mode", None).unwrap(), 0);
        let stamped = fs::read_to_string(&f)
            .unwrap()
            .lines()
            .find(|l| l.starts_with("- dark mode"))
            .unwrap()
            .to_string();
        let proof = "note:stale, fixed in commit:abc1234 earlier";
        assert_eq!(close(&p, &log, "demo", &stamped, proof).unwrap(), 0);
        assert!(!fs::read_to_string(&f).unwrap().contains("dark mode"));
        let rec = fs::read_to_string(ingest::path(&p)).unwrap();
        let ev = rec
            .lines()
            .find(|l| l.contains("improvement-closed"))
            .unwrap();
        assert!(!ev.contains("\"sha\"") && !ev.contains("\"pr\""), "{ev}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_close_flags_parse_together_and_alone_they_do_not() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            a: Args,
        }
        let ok = Cli::try_parse_from(["x", "demo", "--close", "dark mode", "--proof", "row:ar-1"]);
        assert!(ok.is_ok());
        for bad in [
            vec!["x", "demo", "--close", "dark mode"],
            vec!["x", "demo", "--proof", "row:ar-1", "polish"],
            vec!["x", "demo", "--close", "a", "--proof", "row:1", "extra"],
            vec!["x", "demo", "--close", "a", "--proof", "row:1", "--check"],
        ] {
            assert!(Cli::try_parse_from(bad.clone()).is_err(), "{bad:?}");
        }
        assert!(Cli::try_parse_from(["x", "demo", "--", "a nicety"]).is_ok());
    }
}
