//! The checks an add runs against the queue before it writes (once the bash cause owner,
//! board_row_owner, pr_twin, plan phase owner, story_owner, area_held, finished_ok, reopened and
//! named_row): one live item per red, PR, plan phase and board row, and no second item for work that
//! already finished ok. set and move ask some of them too. Each answer is the line the bash said,
//! word for word, and the exit it left with; addops.rs runs them as store ops.

use super::owners::{self, Ask, Item};
use super::{hold, store};
use fleet_base::{clock, json};
use std::path::{Path, PathBuf};

/// An add refused for a board row another live item works (AQ_EX_OWNED).
pub const EX_OWNED: i32 = 8; // mechanism: the exit contract agent-queue add's callers read
/// die's exit: a refusal the caller reads as a failed command.
const EX_DIE: i32 = 1; // mechanism: the exit of a refusal (die), every verb's

/// One call's owner checks; an empty value skips its check.
#[derive(Debug, Default)]
pub struct Checks<'a> {
    /// The item filing (`--self`): never its own owner.
    pub slug: &'a str,
    /// The calling session's own item (`AGENT_QUEUE_ITEM`): never an owner of a plan phase.
    pub me: &'a str,
    /// The plan an add --plan queues (`AQ_ITEM_PLAN`): its phases share a cause, and own their phases.
    pub own_plan: &'a str,
    /// The add's tags; each `cause:<id>` has one owner.
    pub tags: &'a str,
    /// A promote's `board:<board>:<id>`.
    pub from: &'a str,
    /// The one PR (`<owner>/<repo>#<N>`) the add names.
    pub pr: &'a str,
    /// The plan file and its phases (set's plan= and phases=).
    pub plan: &'a str,
    pub phases: &'a str,
    /// The first line of an add's task: the plan phase it names, unless `own_plan` is set.
    pub line: &'a str,
    /// The story row the add links.
    pub story_board: &'a str,
    pub story_row: &'a str,
    /// Non-empty for a --running add.
    pub running: &'a str,
    /// The project and area a running item holds: a warning only.
    pub project: &'a str,
    pub area: &'a str,
}

/// What a check says: its line for stderr and the exit (0 goes on).
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub err: Option<String>,
    pub rc: i32,
}

fn refuse(rc: i32, line: String) -> Said {
    Said {
        err: Some(format!("agent-queue: {line}")),
        rc,
    }
}

/// One owner check to run, in the order the bash ran them.
pub enum Step<'a> {
    Cause(&'a str),
    From { row: &'a str, id: &'a str },
    Pr(&'a str),
    Phase { file: String, ph: String },
    Story,
    Area,
}

impl<'a> Checks<'a> {
    /// The steps this call's values ask for, none when no check applies. The plan phase comes from
    /// --plan, else from --line when no plan is being queued as a whole (add_plan checked that one). A
    /// validate item reviews its author's PR and owns none.
    pub fn steps(&self) -> Vec<Step<'a>> {
        // gate: aq-cause-owner
        let mut out: Vec<Step> = self
            .tags
            .split_whitespace()
            .filter(|c| c.len() > "cause:".len() && c.starts_with("cause:"))
            .map(Step::Cause)
            .collect();
        // `board:?*:?*`: a board and an id, each one character or more.
        if let Some(row) = self.from.strip_prefix("board:") {
            if row.find(':').is_some_and(|i| i > 0 && i + 1 < row.len()) {
                let id = row.rsplit_once(':').map_or("", |(_, id)| id);
                out.push(Step::From { row, id });
            }
        }
        let validate = self.tags.split_whitespace().any(|t| t == "validate");
        if !validate && agent_core::forge::pr_ref(self.pr) {
            out.push(Step::Pr(self.pr));
        }
        let (file, phases) = if !self.plan.is_empty() {
            (self.plan.to_string(), self.phases.to_string())
        } else if self.own_plan.is_empty() {
            owners::task_plan_phase(self.line).unwrap_or_default()
        } else {
            Default::default()
        };
        if !file.is_empty() {
            for ph in phases
                .split_whitespace()
                .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
            {
                out.push(Step::Phase {
                    file: file.clone(),
                    ph: ph.to_string(),
                });
            }
        }
        if !self.story_row.is_empty() {
            out.push(Step::Story);
        }
        if !self.area.is_empty() {
            out.push(Step::Area);
        }
        out
    }
}

impl Step<'_> {
    /// What the bash said when it could not read the queue for this check.
    fn unread(&self, q: &Checks) -> Said {
        match self {
            Step::Cause(_) => refuse(
                EX_DIE,
                "could not check the queue for an item that owns a cause:".into(),
            ),
            Step::From { id, .. } => refuse(
                EX_DIE,
                format!("could not check the queue for an item on row {id}"),
            ),
            Step::Pr(r) => refuse(
                EX_DIE,
                format!("could not check the queue for an item on {r}"),
            ),
            Step::Phase { file, ph } => refuse(
                EX_DIE,
                format!("could not check the queue for an item on phase {ph} of {file}"),
            ),
            Step::Story => refuse(
                EX_DIE,
                format!(
                    "could not check the queue for an item on row {}",
                    q.story_row
                ),
            ),
            Step::Area => refuse(
                0,
                format!(
                    "could not check the queue for another item on area {}",
                    q.area
                ),
            ),
        }
    }

    /// The live_owner question this step asks: its kind, its value, the item not counted. A promote's
    /// row counts every item, the add's own slug too.
    fn ask(&self, q: &Checks) -> (&'static str, String, String) {
        let me = q.slug.to_string();
        match self {
            Step::Cause(c) => ("cause", c.to_string(), me),
            Step::From { row, .. } => ("row", row.to_string(), String::new()),
            Step::Pr(r) => ("pr", r.to_string(), me),
            Step::Phase { file, ph } => ("plan", format!("{file}#{ph}"), me),
            Step::Story => ("row", format!("{}:{}", q.story_board, q.story_row), me),
            Step::Area => ("area", format!("{}:{}", q.project, q.area), me),
        }
    }

    /// The refusal when `own` already holds what this step checks (Area never refuses).
    fn refused(&self, q: &Checks, own: &str) -> Said {
        let claim = format!("work it there, or take it over with agent-queue claim {own}");
        match self {
            Step::Cause(c) => refuse(EX_DIE, format!("{c} is already owned by {own}: {claim}")),
            Step::From { id, .. } => refuse(
                EX_OWNED,
                format!("row {id}: {own} already works that row; its landing closes it"),
            ),
            Step::Pr(r) => refuse(EX_DIE, format!("{r} is already recorded by {own}: {claim}")),
            Step::Phase { file, ph } => refuse(
                EX_DIE,
                format!("phase {ph} of {file} is already held by {own}: {claim}"),
            ),
            Step::Area => Said::default(),
            Step::Story => {
                let hint = if q.running.is_empty() {
                    String::new()
                } else {
                    format!(" (a session doing that work records itself on it: agent-queue claim {own})")
                };
                refuse(
                    EX_OWNED,
                    format!(
                        "{} is not queued: row {}: {own} already works that row; its landing closes it{hint}",
                        q.slug, q.story_row
                    ),
                )
            }
        }
    }
}

/// area_held's warning: who else holds the area, or nothing.
fn area_warning(q: &Checks, held: &[&Item]) -> Said {
    let names: Vec<String> = held
        .iter()
        .map(|it| match it.session.as_str() {
            "" => format!("{} ({})", it.slug, it.state),
            se => format!("{} ({} in {se})", it.slug, it.state),
        })
        .collect();
    if names.is_empty() {
        return Said::default();
    }
    refuse(
        0,
        format!(
            "area {} on {} is already held by {}; dispatch starts no second session there, so check this is not the same work",
            q.area,
            q.project,
            names.join(", ")
        ),
    )
}

/// check over `items` with all of `q`'s steps, for a verb run under the lock it holds: the line on stderr,
/// and Err its exit unless 0.
pub fn held(items: &[Item], q: &Checks) -> Result<(), i32> {
    let said = check(items, q, &q.steps()).map_err(super::addops::die)?;
    if let Some(l) = &said.err {
        eprintln!("{l}");
    }
    match said.rc {
        0 => Ok(()),
        rc => Err(rc),
    }
}

/// The owner checks of one call (`steps`, from `q.steps()`) over the active items: the first refusal,
/// with its exit, or the area warning (exit 0). A plan phase the calling session's own item holds is
/// no refusal.
pub fn check(items: &[Item], q: &Checks, steps: &[Step]) -> Result<Said, String> {
    for step in steps {
        let (kind, value, me) = step.ask(q);
        let ask = Ask {
            kind,
            value: &value,
            me: &me,
            own_plan: q.own_plan,
            ..Ask::default()
        };
        let held = owners::owners(items, &ask)?;
        if let Step::Area = step {
            return Ok(area_warning(q, &held));
        }
        let mine = |it: &&&Item| matches!(step, Step::Phase { .. }) && it.slug == q.me;
        if let Some(own) = held.iter().find(|it| !mine(it)) {
            return Ok(step.refused(q, &own.slug));
        }
    }
    Ok(Said::default())
}

/// What the call says when the queue stayed locked: the first check's "could not check" line.
pub fn unread(q: &Checks, steps: &[Step]) -> Said {
    steps.first().map_or_else(Said::default, |s| s.unread(q))
}

/// The seconds of an ISO time a notes log event or an item header holds, fractional seconds cut.
fn ts_epoch(s: &str) -> Option<i64> {
    let s = s.trim();
    match s.get(19..) {
        Some(rest) if rest.starts_with('.') => {
            let zone = rest[1..].trim_start_matches(|c: char| c.is_ascii_digit());
            clock::iso_epoch(&format!("{}{zone}", &s[..19]))
        }
        _ => clock::iso_epoch(s),
    }
}

/// The `ts` value of each JSON record in `out` (`jq -r .ts` over `notes log --json`'s lines).
fn log_times(out: &str) -> impl Iterator<Item = String> + '_ {
    out.lines()
        .filter_map(|l| Some(json::parse(l)?.get("ts")?.as_str()?.to_string()))
}

/// reopened: 0 when the notes log shows `<board>:<key>` reopened at or after `finished`, 1 when it
/// shows none, 2 when `finished` is empty or unread or the log cannot be read. `log` runs `notes`
/// with its args and answers its exit and stdout. A `done` event is no proof of a close (ar-6517);
/// a row flipped open by hand in nvim writes no event, so it reads 1.
pub fn reopened(
    row: &str,
    finished: &str,
    profile: &str,
    now: i64,
    log: impl FnOnce(&[&str]) -> (i32, String),
) -> i32 {
    let Some(since) = (!finished.is_empty())
        .then(|| clock::iso_epoch(finished))
        .flatten()
    else {
        return 2;
    };
    let days = (now - since) / 86400 + 2;
    let (board, key) = row.split_once(':').unwrap_or((row, row));
    let days = days.to_string();
    let mut args = Vec::new();
    if !profile.is_empty() {
        args.extend(["--profile", profile]);
    }
    args.extend([
        "log",
        "--project",
        board,
        "--id",
        key,
        "--action",
        "reopened",
        "--days",
        &days,
        "--json",
    ]);
    let (rc, out) = log(&args);
    if rc != 0 {
        return 2;
    }
    if log_times(&out).any(|t| ts_epoch(&t).unwrap_or(0) >= since) {
        0
    } else {
        1
    }
}

/// `, PR <pr>` for a recorded PR, else nothing.
fn pr_part(f: &Path) -> String {
    store::header(f, "pr")
        .filter(|p| !p.is_empty())
        .map_or(String::new(), |p| format!(", PR {p}"))
}

/// finished_ok: why an add of `slug` is refused as work that already finished ok, or `None`. The
/// slug's newest item closed ok (and, when `text` is given, its task opens with the same line), or a
/// promote's board row (`from` is `board:<board>:<key>`) has a newest item that closed ok; a row
/// reopened on the notes log since that close (`reopened`) is new work.
// gate: aq-finished-ok
pub fn finished(
    dir: &Path,
    slug: &str,
    text: &str,
    from: &str,
    mut reopened: impl FnMut(&str, &str, &str) -> i32,
) -> Option<String> {
    let row = from.strip_prefix("board:").unwrap_or("");
    let h = |f: &Path, k: &str| store::header(f, k).unwrap_or_default();
    let ran = |f: &PathBuf| matches!(h(f, "status").as_str(), "ok" | "failed");
    if let Some(f) =
        store::latest_done(dir, slug).filter(|f| super::admit::deploy_step(slug) && ran(f))
    {
        // An After deploy: step runs once a merge, whether it passed or failed: a failed run handed its work to its -fix
        // session, so a re-run of agent-land on the merged PR files none again. One cancelled or returned never ran
        // and goes in again. Why: #7619's step failed at 07:57 and the
        // landing's re-run at 07:59 filed and ran it a second time beside its -fix session (2026-12-30, ar-12442).
        return Some(format!(
            "{slug} already ran ({} {}): an After deploy: step runs once a merge, a failed one is its -fix session's; pass --repeat to run it again",
            h(&f, "status"),
            h(&f, "finished")
        ));
    }
    if let Some(f) = store::latest_done(dir, slug) {
        let same = text.is_empty() || hold::body(&f).split('\n').next() == text.split('\n').next();
        if h(&f, "status") == "ok"
            && same
            && (row.is_empty() || reopened(row, &h(&f, "finished"), &h(&f, "profile")) != 0)
        {
            return Some(format!(
                "{slug} already finished ok ({}{}): pass --repeat to queue it again as new work",
                h(&f, "finished"),
                pr_part(&f)
            ));
        }
    }
    if row.is_empty() {
        return None;
    }
    let f = owners::row_last_done(dir, row)?;
    if h(&f, "status") != "ok" || reopened(row, &h(&f, "finished"), &h(&f, "profile")) == 0 {
        return None;
    }
    Some(format!(
        "{row} already finished ok on its own item {} ({}{}): pass --repeat to queue it again as new work",
        h(&f, "slug"),
        h(&f, "finished"),
        pr_part(&f)
    ))
}

/// `[a-z]{2,4}-[0-9]+` at the start of `s`, any case: its length.
fn id_at(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let letters = b.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    if !(2..=4).contains(&letters) || b.get(letters) != Some(&b'-') {
        return None;
    }
    let digits = b[letters + 1..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    (digits > 0).then_some(letters + 1 + digits)
}

/// `p<digits>:` after the id and a space: a phase line (`ar-12 p3: ...`), which names no row.
fn phase_ref(rest: &str) -> bool {
    let after = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let Some(a) = after.strip_prefix(['p', 'P']) else {
        return false;
    };
    let d = a.bytes().take_while(u8::is_ascii_digit).count();
    after.len() < rest.len() && d > 0 && a[d..].starts_with(':')
}

/// named_row: the one board row id a title names, lower case: a line that opens with it (`ar-12:`,
/// `ar-12 fix`, `ar-12`), a phase line (`ar-12 p3: ...`) aside, or one it ends with in brackets
/// (`... (ar-12).`). `None` for no id or two different ones.
/// An id inside the sentence only mentions a row (ar-5461), and an add for a row already filed works
/// that row instead of filing a second one (ucp-134 stayed open after its epic shipped).
pub fn named_row(title: &str) -> Option<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in title.split('\n') {
        let s = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if let Some(n) = id_at(s) {
            let rest = &s[n..];
            let ends =
                rest.is_empty() || rest.starts_with(|c: char| c == ':' || c.is_ascii_whitespace());
            if ends && !phase_ref(rest) {
                ids.push(s[..n].to_ascii_lowercase());
            }
        }
        // `[([]<id>[])][[:space:].]*$`
        let tail = line.trim_end_matches(|c: char| c == '.' || c.is_ascii_whitespace());
        if let Some(inner) = tail.strip_suffix([')', ']']) {
            if let Some(open) = inner.rfind(['(', '[']) {
                let id = &inner[open + 1..];
                if id_at(id) == Some(id.len()) {
                    ids.push(id.to_ascii_lowercase());
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    (ids.len() == 1).then(|| ids.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    fn item(head: &str) -> Item {
        crate::queue::fixture::parsed("running", &format!("{head}\n"), "task\n")
    }

    fn said(items: &[Item], q: &Checks) -> (i32, String) {
        let s = check(items, q, &q.steps()).unwrap();
        (s.rc, s.err.unwrap_or_default())
    }

    #[test]
    fn a_cause_a_pr_and_a_promoted_row_have_one_owner() {
        let items = [item(
            "slug: fix-a\ntags: red cause:ci-1\npr: o/r#5\nrow: ar:ar-9",
        )];
        let q = Checks {
            slug: "new",
            tags: "red cause:ci-1",
            ..Default::default()
        };
        assert_eq!(said(&items, &q), (1, "agent-queue: cause:ci-1 is already owned by fix-a: work it there, or take it over with agent-queue claim fix-a".into()));
        let mine = Checks { slug: "fix-a", ..q };
        assert_eq!(said(&items, &mine).0, 0, "an item is never its own owner");
        let pr = Checks {
            slug: "new",
            pr: "o/r#5",
            ..Default::default()
        };
        assert_eq!(said(&items, &pr), (1, "agent-queue: o/r#5 is already recorded by fix-a: work it there, or take it over with agent-queue claim fix-a".into()));
        let validate = Checks {
            tags: "validate",
            ..pr
        };
        assert_eq!(said(&items, &validate).0, 0, "a validate item owns no PR");
        let two = Checks {
            pr: "o/r#5 o/r#6",
            ..pr
        };
        assert_eq!(
            said(&items, &two).0,
            0,
            "--pr is one ref, as pr_twin read its one argument"
        );
        let from = Checks {
            slug: "ar-9",
            from: "board:ar:ar-9",
            ..Default::default()
        };
        assert_eq!(
            said(&items, &from),
            (
                EX_OWNED,
                "agent-queue: row ar-9: fix-a already works that row; its landing closes it".into()
            )
        );
        let bare = Checks {
            from: "board:ar",
            ..from
        };
        assert_eq!(
            said(&items, &bare).0,
            0,
            "board:<board> with no id is no row"
        );
    }

    #[test]
    fn a_plan_phase_is_held_once_and_the_calling_session_owns_its_own() {
        let items = [item("slug: p4\nplan: /p/x.md\nphases: 4")];
        let line = Checks {
            slug: "new",
            line: "P4 of /p/x.md: build it",
            ..Default::default()
        };
        assert_eq!(said(&items, &line), (1, "agent-queue: phase 4 of /p/x.md is already held by p4: work it there, or take it over with agent-queue claim p4".into()));
        let mine = Checks { me: "p4", ..line };
        assert_eq!(said(&items, &mine).0, 0, "the session's own item holds it");
        let queued = Checks {
            slug: "new",
            line: "P4 of /p/x.md: build it",
            own_plan: "/p/x.md",
            ..Default::default()
        };
        assert_eq!(
            said(&items, &queued).0,
            0,
            "add --plan checked its phases as a whole"
        );
        let set = Checks {
            slug: "other",
            plan: "/p/x.md",
            phases: "3 4",
            ..Default::default()
        };
        assert_eq!(said(&items, &set).0, 1);
    }

    #[test]
    fn a_story_row_refusal_tells_a_running_add_to_claim() {
        let items = [item("slug: old\nrow: ar:ar-3")];
        let q = Checks {
            slug: "new",
            story_board: "ar",
            story_row: "ar-3",
            ..Default::default()
        };
        assert_eq!(said(&items, &q), (EX_OWNED, "agent-queue: new is not queued: row ar-3: old already works that row; its landing closes it".into()));
        let run = Checks { running: "1", ..q };
        assert!(said(&items, &run)
            .1
            .ends_with(" (a session doing that work records itself on it: agent-queue claim old)"));
    }

    #[test]
    fn a_held_area_warns_and_goes_on() {
        let items = [
            item("slug: a\nproject: game\narea: ui\nsession: s1"),
            item("slug: b\nproject: game\narea: ui"),
        ];
        let q = Checks {
            project: "game",
            area: "ui",
            ..Default::default()
        };
        assert_eq!(said(&items, &q), (0, "agent-queue: area ui on game is already held by a (running in s1), b (running); dispatch starts no second session there, so check this is not the same work".into()));
        assert_eq!(unread(&q, &q.steps()).rc, 0);
        let cause = Checks {
            tags: "cause:x",
            ..q
        };
        assert_eq!(
            unread(&cause, &cause.steps()).rc,
            1,
            "the first check's line"
        );
    }

    #[test]
    fn reopened_reads_the_log_since_the_close() {
        let at = clock::iso_epoch("2026-12-01T00:00:00Z").unwrap();
        let log = |out: &'static str, rc: i32| {
            move |a: &[&str]| {
                assert_eq!(a[..3], ["--profile", "home", "log"]);
                assert!(a.contains(&"ar-1") && a.contains(&"4"));
                (rc, out.to_string())
            }
        };
        let now = at + 2 * 86400;
        let after = "{\"ts\":\"2026-12-01T00:00:01.5Z\",\"action\":\"reopened\"}";
        assert_eq!(
            reopened(
                "ar:ar-1",
                "2026-12-01T00:00:00Z",
                "home",
                now,
                log(after, 0)
            ),
            0
        );
        let before = "{\"ts\": \"2026-11-30T23:59:59-00:00\"}\n{\"action\":\"reopened\"}";
        assert_eq!(
            reopened(
                "ar:ar-1",
                "2026-12-01T00:00:00Z",
                "home",
                now,
                log(before, 0)
            ),
            1
        );
        assert_eq!(
            reopened(
                "ar:ar-1",
                "2026-12-01T00:00:00Z",
                "home",
                now,
                log(after, 2)
            ),
            2
        );
        assert_eq!(reopened("ar:ar-1", "", "home", now, |_| unreachable!()), 2);
    }

    #[test]
    fn finished_refuses_a_slug_or_a_row_that_closed_ok() {
        let s = Scratch::new("addcheck-finished");
        let d = &s.0;
        crate::queue::fixture::item_file(
            &d.join("done/2026-12-01/20261201-000000-landed.md"),
            "landed",
            "status: ok\nfinished: 2026-12-01T00:00:00Z\npr: o/r#7\nrow: ar:ar-1\n",
            "ship it\n",
        );
        let none = |_: &str, _: &str, _: &str| 1;
        assert_eq!(
            finished(d, "landed", "", "", none).as_deref(),
            Some("landed already finished ok (2026-12-01T00:00:00Z, PR o/r#7): pass --repeat to queue it again as new work")
        );
        assert_eq!(
            finished(d, "landed", "other words", "", none),
            None,
            "a new task under the slug"
        );
        assert_eq!(
            finished(d, "new", "", "board:ar:ar-1", none).as_deref(),
            Some("ar:ar-1 already finished ok on its own item landed (2026-12-01T00:00:00Z, PR o/r#7): pass --repeat to queue it again as new work")
        );
        assert_eq!(
            finished(d, "new", "", "board:ar:ar-1", |_, _, _| 0),
            None,
            "reopened since: new work"
        );
        assert_eq!(finished(d, "new", "", "", none), None);
    }

    #[test]
    fn a_deploy_step_that_ran_is_finished_whatever_it_ended() {
        let s = Scratch::new("addcheck-deploy-step");
        let d = &s.0;
        let step = "after-deploy-7619-102672d-dotfiles";
        crate::queue::fixture::item_file(
            &d.join(format!("done/2026-12-30/20261230-075044-{step}.md")),
            step,
            "status: failed\nfinished: 2026-12-30T15:57:45Z\n",
            "check(deploy): x\n",
        );
        let none = |_: &str, _: &str, _: &str| 1;
        assert_eq!(
            finished(d, step, "check(deploy): edited", "item:ar-1", none).as_deref(),
            Some("after-deploy-7619-102672d-dotfiles already ran (failed 2026-12-30T15:57:45Z): an After deploy: step runs once a merge, a failed one is its -fix session's; pass --repeat to run it again")
        );
        let fix = "after-deploy-7619-102672d-dotfiles-fix";
        crate::queue::fixture::item_file(
            &d.join(format!("done/2026-12-30/20261230-075743-{fix}.md")),
            fix,
            "status: failed\nfinished: 2026-12-30T16:22:00Z\n",
            "fix it\n",
        );
        assert_eq!(
            finished(d, fix, "", "", none),
            None,
            "a failed -fix session is no step"
        );
        let dropped = "after-deploy-7620-aaaaaaa-dotfiles";
        crate::queue::fixture::item_file(
            &d.join(format!("done/2026-12-30/20261230-080000-{dropped}.md")),
            dropped,
            "status: cancelled\nfinished: 2026-12-30T16:00:00Z\n",
            "check(deploy): y\n",
        );
        assert_eq!(
            finished(d, dropped, "check(deploy): y", "", none),
            None,
            "a cancelled step never ran"
        );
        crate::queue::fixture::item_file(
            &d.join("done/2026-12-30/20261230-075044-plain.md"),
            "plain",
            "status: failed\nfinished: 2026-12-30T15:57:45Z\n",
            "x\n",
        );
        assert_eq!(
            finished(d, "plain", "", "", none),
            None,
            "any other failed item may go in again"
        );
    }

    #[test]
    fn named_row_reads_one_id_off_a_title() {
        assert_eq!(named_row("ar-12: fix the gate").as_deref(), Some("ar-12"));
        assert_eq!(named_row("  AR-12 fix it").as_deref(), Some("ar-12"));
        assert_eq!(named_row("fix the gate (ar-12).").as_deref(), Some("ar-12"));
        assert_eq!(named_row("ar-12: fix [AR-12]").as_deref(), Some("ar-12"));
        assert_eq!(named_row("ar-12 p3: a phase"), None);
        assert_eq!(named_row("ar-12: and (bar-3)"), None, "two ids");
        assert_eq!(named_row("arbitr-12 nope"), None);
        assert_eq!(named_row("ar-12x"), None);
        assert_eq!(named_row("fix ar-12 later"), None);
    }
}
