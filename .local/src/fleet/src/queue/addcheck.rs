//! The checks an add runs against the queue before it writes (lib/add.sh's cause_owner,
//! board_row_owner, pr_twin, plan_phase_owner, story_owner, area_held, finished_ok, row_reopened and
//! named_row): one live item per red, PR, plan phase and board row, and no second item for work that
//! already finished ok. set and move ask some of them too. Each answer is the line the bash said,
//! word for word, and the exit it left with; addops.rs runs them as store ops.

use super::owners::{self, Ask, Item};
use super::store;
use crate::clock;
use std::path::Path;

/// An add refused for work that already finished ok (AQ_EX_FINISHED).
pub const EX_FINISHED: i32 = 4; // mechanism: the exit contract agent-queue add's callers read
/// An add refused for a board row another live item works (AQ_EX_OWNED).
pub const EX_OWNED: i32 = 8; // mechanism: the exit contract agent-queue add's callers read
/// die's exit: a refusal the caller reads as a failed command.
const EX_DIE: i32 = 1; // mechanism: lib/core.sh die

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

/// What a check says: its lines for stderr and the exit (0 goes on).
#[derive(Debug, PartialEq)]
pub struct Said {
    pub err: Vec<String>,
    pub rc: i32,
}

fn refuse(rc: i32, line: String) -> Said {
    Said {
        err: vec![format!("agent-queue: {line}")],
        rc,
    }
}

/// One owner check to run, in the order the bash ran them.
enum Step<'a> {
    Cause(&'a str),
    From { row: &'a str, id: &'a str },
    Pr(&'a str),
    Phase { file: String, ph: String },
    Story,
    Area,
}

/// `^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$`: one PR ref.
fn pr_ref(r: &str) -> bool {
    let Some((repo, n)) = r.rsplit_once('#') else {
        return false;
    };
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    let plain = |s: &str, bad: &[char]| {
        !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || bad.contains(&c))
    };
    plain(owner, &['/'])
        && plain(name, &['/', '#'])
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

impl<'a> Checks<'a> {
    /// The steps this call's values ask for. The plan phase comes from --plan, else from --line when
    /// no plan is being queued as a whole (add_plan checked that one).
    fn steps(&self) -> Vec<Step<'a>> {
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
        if pr_ref(self.pr) {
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

    /// Whether any check needs the queue read.
    pub fn any(&self) -> bool {
        !self.steps().is_empty()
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
            Step::Area => Said {
                err: vec![format!(
                    "agent-queue: could not check the queue for another item on area {}",
                    q.area
                )],
                rc: 0,
            },
        }
    }
}

/// live_owner: the items, `me` aside, that own the value.
fn first<'i>(
    items: &'i [Item],
    kind: &str,
    value: &str,
    me: &str,
    own_plan: &str,
) -> Result<Vec<&'i Item>, String> {
    owners::owners(
        items,
        &Ask {
            kind,
            value,
            me,
            own_plan,
        },
    )
}

/// The owner checks of one call over the active items: the first refusal, with its exit, or the
/// area warning (exit 0).
pub fn check(items: &[Item], q: &Checks) -> Result<Said, String> {
    let mut warn = Vec::new();
    for step in q.steps() {
        match step {
            Step::Cause(c) => {
                if let Some(own) = first(items, "cause", c, q.slug, q.own_plan)?.first() {
                    let own = &own.slug;
                    return Ok(refuse(EX_DIE, format!("{c} is already owned by {own}: work it there, or take it over with agent-queue claim {own}")));
                }
            }
            Step::From { row, id } => {
                if let Some(own) = first(items, "row", row, "", q.own_plan)?.first() {
                    return Ok(refuse(
                        EX_OWNED,
                        format!(
                            "row {id}: {} already works that row; its landing closes it",
                            own.slug
                        ),
                    ));
                }
            }
            Step::Pr(r) => {
                if let Some(own) = first(items, "pr", r, q.slug, q.own_plan)?.first() {
                    let own = &own.slug;
                    return Ok(refuse(EX_DIE, format!("{r} is already recorded by {own}: work it there, or take it over with agent-queue claim {own}")));
                }
            }
            Step::Phase { file, ph } => {
                let value = format!("{file}#{ph}");
                let held = first(items, "plan", &value, q.slug, q.own_plan)?;
                if let Some(own) = held.iter().find(|it| it.slug != q.me) {
                    let own = &own.slug;
                    return Ok(refuse(EX_DIE, format!("phase {ph} of {file} is already held by {own}: work it there, or take it over with agent-queue claim {own}")));
                }
            }
            Step::Story => {
                let value = format!("{}:{}", q.story_board, q.story_row);
                if let Some(own) = first(items, "row", &value, q.slug, q.own_plan)?.first() {
                    let own = &own.slug;
                    let hint = if q.running.is_empty() {
                        String::new()
                    } else {
                        format!(" (a session doing that work records itself on it: agent-queue claim {own})")
                    };
                    return Ok(refuse(
                        EX_OWNED,
                        format!(
                            "{} is not queued: row {}: {own} already works that row; its landing closes it{hint}",
                            q.slug, q.story_row
                        ),
                    ));
                }
            }
            Step::Area => {
                let value = format!("{}:{}", q.project, q.area);
                let held: Vec<String> = first(items, "area", &value, q.slug, q.own_plan)?
                    .iter()
                    .map(|it| {
                        if it.session.is_empty() {
                            format!("{} ({})", it.slug, it.state)
                        } else {
                            format!("{} ({} in {})", it.slug, it.state, it.session)
                        }
                    })
                    .collect();
                if !held.is_empty() {
                    warn.push(format!("agent-queue: area {} on {} is already held by {}; dispatch starts no second session there, so check this is not the same work", q.area, q.project, held.join(", ")));
                }
            }
        }
    }
    Ok(Said { err: warn, rc: 0 })
}

/// What the call says when the queue stayed locked: the first check's "could not check" line.
pub fn unread(q: &Checks) -> Said {
    q.steps().first().map_or(
        Said {
            err: Vec::new(),
            rc: 0,
        },
        |s| s.unread(q),
    )
}

/// The seconds of an ISO time a notes log event or an item header holds, fractional seconds cut.
pub fn ts_epoch(s: &str) -> Option<i64> {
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
fn log_times(out: &str) -> impl Iterator<Item = &str> {
    out.lines().filter_map(|l| {
        let at = l.find("\"ts\"")? + 4;
        let v = l[at..]
            .trim_start()
            .strip_prefix(':')?
            .trim_start()
            .strip_prefix('"')?;
        v.split_once('"').map(|(t, _)| t)
    })
}

/// row_reopened: 0 when the notes log shows `<board>:<key>` reopened at or after `finished`, 1 when it
/// shows none, 2 when `finished` is empty or unread or the log cannot be read. `log` runs `notes`
/// with its args and answers its exit and stdout. A `done` event is no proof of a close (ar-6517);
/// a row flipped open by hand in nvim writes no event, so it reads 1.
pub fn reopened(
    row: &str,
    finished: &str,
    profile: &str,
    now: i64,
    log: impl FnOnce(&[String]) -> (i32, String),
) -> i32 {
    let Some(since) = (!finished.is_empty())
        .then(|| clock::iso_epoch(finished))
        .flatten()
    else {
        return 2;
    };
    let days = (now - since) / 86400 + 2;
    let (board, key) = row.split_once(':').unwrap_or((row, row));
    let mut args: Vec<String> = Vec::new();
    if !profile.is_empty() {
        args.extend(["--profile".into(), profile.into()]);
    }
    args.extend(
        [
            "log",
            "--project",
            board,
            "--id",
            key,
            "--action",
            "reopened",
            "--days",
        ]
        .map(String::from),
    );
    args.extend([days.to_string(), "--json".into()]);
    let (rc, out) = log(&args);
    if rc != 0 {
        return 2;
    }
    if log_times(&out).any(|t| ts_epoch(t).unwrap_or(0) >= since) {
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
pub fn finished(
    dir: &Path,
    slug: &str,
    text: &str,
    from: &str,
    mut reopened: impl FnMut(&str, &str, &str) -> i32,
) -> Option<String> {
    let row = from.strip_prefix("board:").unwrap_or("");
    let h = |f: &Path, k: &str| store::header(f, k).unwrap_or_default();
    if let Some(f) = store::latest_done(dir, slug) {
        let same =
            text.is_empty() || super::hold::body(&f).split('\n').next() == text.split('\n').next();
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

/// named_row: the one board row id a title names, lower case: a line that opens with it (`ar-12:`,
/// `ar-12 fix`, `ar-12`), a phase line (`ar-12 p3: ...`) aside, or one it ends with in brackets
/// (`... (ar-12).`). `None` for no id or two different ones.
pub fn named_row(title: &str) -> Option<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in title.split('\n') {
        let s = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if let Some(n) = id_at(s) {
            let rest = &s[n..];
            let after = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            let phase = after.len() < rest.len()
                && after
                    .strip_prefix(['p', 'P'])
                    .and_then(|a| {
                        let d = a.bytes().take_while(u8::is_ascii_digit).count();
                        (d > 0).then(|| &a[d..])
                    })
                    .is_some_and(|a| a.starts_with(':'));
            let ends =
                rest.is_empty() || rest.starts_with(|c: char| c == ':' || c.is_ascii_whitespace());
            if !phase && ends {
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
    use crate::test_util::{write, Scratch};

    fn item(head: &str) -> Item {
        Item::parse("running", &format!("{head}\n---\ntask\n")).unwrap()
    }

    fn said(items: &[Item], q: &Checks) -> (i32, String) {
        let s = check(items, q).unwrap();
        (s.rc, s.err.join("\n"))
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
        assert_eq!(unread(&q).rc, 0);
        assert_eq!(
            unread(&Checks {
                tags: "cause:x",
                ..q
            })
            .rc,
            1,
            "the first check's line"
        );
    }

    #[test]
    fn reopened_reads_the_log_since_the_close() {
        let at = clock::iso_epoch("2026-12-01T00:00:00Z").unwrap();
        let log = |out: &'static str, rc: i32| {
            move |a: &[String]| {
                assert_eq!(
                    a[..3],
                    ["--profile".to_string(), "home".into(), "log".into()]
                );
                assert!(a.contains(&"ar-1".to_string()) && a.contains(&"4".to_string()));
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
        write(
            &d.join("done/2026-12-01/a.md"),
            "slug: landed\nstatus: ok\nfinished: 2026-12-01T00:00:00Z\npr: o/r#7\nrow: ar:ar-1\n---\nship it\n",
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
