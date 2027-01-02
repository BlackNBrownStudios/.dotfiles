//! Filing each drifted area's pass, and the night's verdict.
//!
//! Each drifted area is its own pass, so its own board row: the dispatch judge skipped the one row
//! that named every area as a bundle (ar-2163, 2026-11-18).

use super::{json_field, stdout_of, Night, PASS_SLUG};
use crate::queue::TOOL as QUEUE;
use std::collections::HashMap;
use std::process::Command;

/// The row file's board word for a pass the add sent to the outbox: its id is the pass's slug.
const OUTBOX_LINE: &str = "outbox";

/// An open board row an earlier night filed for an area: board, id, filed epoch, its state now. A
/// pass still waiting in an outbox or inbox is one too, `outbox`, its slug, state `open`.
struct Row {
    board: String,
    id: String,
    filed: i64,
    state: String,
}

/// What each area came to: filed (a new pass), open (a pass still waiting or working), held (the
/// board's own intake refused its row, a pause, so the next night files it again), gated (the
/// board's intake gate refused it: policy, no fault) or bad (a starved pass or a failed add). A bad
/// area does not stop the others, and the night reads FAILED.
#[derive(Default)]
struct Tally {
    filed: Vec<String>,
    open: Vec<String>,
    held: Vec<String>,
    gated: Vec<String>,
    bad: Vec<String>,
    /// The row file's lines to keep: `<board>\t<id>\t<filed epoch>\t<area>`, or
    /// `outbox\t<slug>\t<filed epoch>\t<area>` for a pass the outbox took.
    keep: Vec<String>,
    /// Each area's `outbox` line still waiting in an outbox or inbox, kept while the area drifts.
    waiting: HashMap<String, String>,
    /// The night each area's [`Sent::Gone`] pass was first sent, which a re-send keeps.
    sent: HashMap<String, i64>,
    /// Each pass sent again tonight after it went nowhere: its slug and first night.
    resent: Vec<(String, i64)>,
}

/// File each area in `said` that has no pass open, then report the night: the exit code, or Err for
/// a FAILED night.
pub(super) fn file(n: &Night, said: &[(&str, String)], summary: &str) -> Result<i32, String> {
    let mut t = Tally::default();
    let mut open_rows = HashMap::new();
    if let Some(rc) = read_rows(n, summary, &mut t, &mut open_rows)? {
        return Ok(rc);
    }
    // A pass queued before the split, under the bare slug, held every area: while it is active it
    // still does, so the first night after the split files nothing beside it.
    let legacy = json_field(
        &QUEUE.call(&["show", PASS_SLUG, "--json"]).run().out,
        "state",
    );
    if matches!(legacy.as_str(), "queued" | "running" | "review") {
        n.report(
            "NOOP",
            &format!("pass {PASS_SLUG} (every area) still {legacy} ({summary})"),
        );
        println!("docs-cleanup: pass {PASS_SLUG} (every area) still {legacy}, not queuing another ({summary})");
        return Ok(0);
    }
    // The skill is the one this runner's conf names, so a rename is one edit in the conf.
    let skill = stdout_of(Command::new("agentctl").args(["skill", &n.name]))
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("no SKILL= in the {0} conf (agentctl skill {0})", n.name))?;
    for (a, words) in said {
        t.keep.extend(t.waiting.remove(*a));
        area(n, a, words, &skill, open_rows.get(*a), &mut t);
    }
    for (slug, since) in std::mem::take(&mut t.resent) {
        if n.starved(since) {
            let day = fleet_base::clock::local_day(since);
            t.bad.push(format!("pass {slug} sent to the outbox every night since {day}, never filed as a board row or started"));
        }
    }
    verdict(n, t, summary)
}

/// The board rows the last adds filed (one row file line per area) are the open passes while the
/// board lists them: open is not started yet, starved past the starved age; doing is an item
/// working it. A row the board no longer lists closed or was dropped, so its line goes and tonight
/// files that area again. An `outbox` line ([`Sent`]) is followed by its area's title to the row
/// it became; one still waiting is kept only while its area drifts. A line with no area is from when one row was the whole pass: while the
/// board lists it, every area waits on it, as it did then, and the night ends there (`Some`).
fn read_rows(
    n: &Night,
    summary: &str,
    t: &mut Tally,
    open: &mut HashMap<String, Row>,
) -> Result<Option<i32>, String> {
    let rowf = n.inbox.join("row");
    let text = std::fs::read_to_string(&rowf).unwrap_or_default();
    if text.is_empty() {
        return Ok(None);
    }
    let board = stdout_of(Command::new("notes").args(["board", "--json"]))
        .filter(|b| !b.is_empty())
        .ok_or_else(|| {
            format!(
                "could not read the board for the pass rows in {} ({summary})",
                rowf.display()
            )
        })?;
    let board = fleet_base::json::parse(&board).unwrap_or_default();
    for line in text.lines() {
        let mut f = line.splitn(4, '\t');
        let (rboard, rid) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        let (filed_s, rarea) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        let filed = filed_s.trim().parse().unwrap_or(0);
        if rboard == OUTBOX_LINE && !rid.is_empty() && !rarea.is_empty() {
            match outboxed(&board, rid, filed, rarea) {
                Sent::Filed(row, kept) => {
                    t.keep.push(kept);
                    open.insert(rarea.to_string(), row);
                }
                Sent::Waiting(row, kept) => {
                    t.waiting.insert(rarea.to_string(), kept);
                    open.insert(rarea.to_string(), row);
                }
                Sent::Gone => {
                    t.sent.insert(rarea.to_string(), filed);
                }
                Sent::Closed => {}
            }
            continue;
        }
        let state = row_state(&board, rboard, rid);
        if rid.is_empty() || state.is_empty() {
            continue;
        }
        let row = Row {
            board: rboard.into(),
            id: rid.into(),
            filed,
            state,
        };
        if rarea.is_empty() {
            return legacy_row(n, &row, summary).map(Some);
        }
        t.keep.push(line.to_string());
        open.insert(rarea.to_string(), row);
    }
    Ok(None)
}

/// A row line with no area, the whole pass: starved when open past the starved age, else the
/// night is a NOOP that waits on it.
fn legacy_row(n: &Night, r: &Row, summary: &str) -> Result<i32, String> {
    if r.state == "open" && n.starved(r.filed) {
        return Err(format!(
            "pass {PASS_SLUG} starved: board row {} on {} filed {}, never started ({summary})",
            r.id,
            r.board,
            fleet_base::clock::local_day(r.filed)
        ));
    }
    let said = format!(
        "pass {PASS_SLUG} is board row {} on {}, {}",
        r.id, r.board, r.state
    );
    n.report("NOOP", &format!("{said} ({summary})"));
    println!("docs-cleanup: {said}, not filing another ({summary})");
    Ok(0)
}

/// Where a pass the add sent to the outbox is now, found by its area's title lead in the board feed.
enum Sent {
    /// The open or doing row inbox-triage filed for it, with that row's line: the board rules above
    /// follow it from here.
    Filed(Row, String),
    /// Still a line in an outbox or a project's inbox: unfiled, open since the night it was sent.
    Waiting(Row, String),
    /// Its row closed since that night: tonight files the area again.
    Closed,
    /// Neither (triage dropped the line, or the row was dropped or parked): tonight sends it again,
    /// still counted from that night so a pass that never starts starves.
    Gone,
}

/// Resolve an `outbox` row line, `slug` sent `filed` for area `a` (ar-13028).
fn outboxed(board: &fleet_base::json::Value, slug: &str, filed: i64, a: &str) -> Sent {
    use fleet_base::json::Value;
    let lead = lead(a);
    let names = |r: &&Value| {
        r.get("text")
            .and_then(Value::as_str)
            .is_some_and(|x| x.contains(&lead))
    };
    let list = |k: &str| board.get(k).map(Value::items).unwrap_or_default();
    if let Some(r) = list("rows").iter().find(names) {
        let str_at = |k: &str| r.at(k).as_str().unwrap_or("").to_string();
        let (project, id) = (str_at("project"), str_at("id"));
        let state = row_state(board, &project, &id);
        if !id.is_empty() && !state.is_empty() {
            let kept = format!("{project}\t{id}\t{filed}\t{a}");
            let row = Row {
                board: project,
                id,
                filed,
                state,
            };
            return Sent::Filed(row, kept);
        }
    }
    // A line still waiting wins over a closed row: that row may be an earlier pass of the area
    // that closed the day this one was sent.
    let lines = board
        .at("inbox")
        .get("lines")
        .map(Value::items)
        .unwrap_or_default();
    if lines.iter().any(|l| names(&l)) {
        let row = Row {
            board: OUTBOX_LINE.into(),
            id: slug.into(),
            filed,
            state: "open".into(),
        };
        return Sent::Waiting(row, format!("{OUTBOX_LINE}\t{slug}\t{filed}\t{a}"));
    }
    let day = fleet_base::clock::local_day(filed);
    let closed = |r: &Value| r.at("closed").as_str().is_some_and(|c| c >= day.as_str());
    match list("done").iter().filter(names).any(closed) {
        true => Sent::Closed,
        false => Sent::Gone,
    }
}

/// The words every pass's title starts with, which name its area: the row inbox-triage files from
/// the outbox line is found by them.
fn lead(a: &str) -> String {
    format!("Docs-cleanup area {a}:")
}

/// `first(.rows[]? | select(.project == $p and .id == $k) | .state) // empty`.
fn row_state(board: &fleet_base::json::Value, project: &str, id: &str) -> String {
    use fleet_base::json::Value;
    let row = board
        .get("rows")
        .map(Value::items)
        .unwrap_or_default()
        .iter()
        .find(|r| {
            r.get("project").and_then(Value::as_str) == Some(project)
                && r.get("id").and_then(Value::as_str) == Some(id)
        });
    match row.and_then(|r| r.get("state")) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(s) => s.text(),
    }
}

/// One drifted area: open, starved, or filed now.
fn area(n: &Night, a: &str, words: &str, skill: &str, row: Option<&Row>, t: &mut Tally) {
    let slug = format!("{PASS_SLUG}-{a}");
    // One pass at a time per area under its slug: agent-queue refuses a second active item with it,
    // and a finished one sits in done/ where `show` still finds it, so only an active state means
    // "open". Each night's pass is new work under that slug, so it is queued --repeat.
    let item = QUEUE.call(&["show", &slug, "--json"]).run().out;
    let state = json_field(&item, "state");
    // Starved: queued past the starved age with nothing holding it. Another hold (after, focus,
    // ask) is the queue's own choice, not starvation.
    if state == "queued" && json_field(&item, "hold").is_empty() {
        let queued = json_field(&item, "queued");
        match fleet_base::clock::epoch_of(&queued).filter(|_| !queued.is_empty()) {
            None => {
                return t.bad.push(format!(
                    "pass {slug} has no readable queued time ('{queued}'), cannot judge starvation"
                ))
            }
            Some(q) if n.starved(q) => {
                return t.bad.push(format!(
                    "pass {slug} starved: queued since {queued}, never started"
                ))
            }
            Some(_) => {}
        }
    }
    if crate::queue::store::ACTIVE.contains(&state.as_str()) {
        t.open.push(format!("{slug} {state}"));
        return println!("docs-cleanup: pass {slug} still {state}, not queuing another");
    }
    if let Some(r) = row {
        return on_row(n, &slug, r, t);
    }
    // The area leads the row's title, so notes' twin check (the first 80 characters) never links one
    // area's add to another area's open row, nor refuses it as a similar row.
    let task = format!("{} run the {skill} skill on that area of tonight's baseline in {}: {words}. Fix it by cause in one PR and write the pass report.", lead(a), tilde(&n.dir));
    if n.dry {
        return println!("docs-cleanup: would queue {slug}: {task}");
    }
    add(a, &slug, &task, t);
}

/// An area whose last pass has a row line: starved when unstarted past the starved age, else open.
fn on_row(n: &Night, slug: &str, r: &Row, t: &mut Tally) {
    let day = fleet_base::clock::local_day(r.filed);
    if r.board == OUTBOX_LINE {
        if n.starved(r.filed) {
            return t.bad.push(format!(
                "pass {slug} starved: sent to the outbox {day}, never filed as a board row or started"
            ));
        }
        t.open.push(format!("{slug} in the outbox since {day}"));
        return println!(
            "docs-cleanup: pass {slug} sent to the outbox {day}, not on the board yet, not filing another"
        );
    }
    if r.state == "open" && n.starved(r.filed) {
        return t.bad.push(format!(
            "pass {slug} starved: board row {} on {} filed {day}, never started",
            r.id, r.board
        ));
    }
    t.open.push(format!("{slug} row {} {}", r.id, r.state));
    println!(
        "docs-cleanup: pass {slug} is board row {} on {}, {}, not filing another",
        r.id, r.board, r.state
    );
}

/// `${dir/#$HOME/\~}`.
fn tilde(dir: &std::path::Path) -> String {
    let d = dir.display().to_string();
    let home = fleet_base::var("HOME");
    match d.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => d,
    }
}

/// An automated filer: the add files a board row and exits 5 (agent-queue/docs/admission.md "Admission"); exit 0 is a
/// pulled run (a dispatch caller), queued under the slug. High plus `cleanup` is where the queue
/// orders the fleet's own housekeeping (agent-queue's order, item-list --order); a row the add files
/// keeps the priority, not the tag, and an open twin row it lands on takes both, with this brief
/// (agent-queue file_story).
fn add(a: &str, slug: &str, task: &str, t: &mut Tally) {
    let ran = QUEUE
        .call(&[
            "add",
            "--project",
            "dotfiles",
            "--from",
            "auto:docs-cleanup",
            "--slug",
            slug,
            "--repeat",
            "--priority",
            "high",
            "--tags",
            "cleanup",
            task,
        ])
        .run_both();
    let out = ran.out.trim_end_matches('\n');
    eprintln!("{out}");
    match ran.rc {
        0 => t.filed.push(format!("queued {slug}")),
        5 => held_line(a, slug, out, t),
        // Exit 6 is the board's intake gate or the board's own refusal (agent-queue/docs/admission.md "The intake gate"), told
        // apart by the gate's notes-cli gate.rs wording. The gate says the board takes a session's
        // row only as an evidenced fault: that is the human's standing policy since 11-29
        // ("docs-cleanup passes included"), which a pass with no #why/ reason can never clear, so it
        // is no fault of this runner (ar-5131: FAILED every night since the outbox door closed).
        // Such a night is NOOP and the drift stays in the baseline and the KPIs. Any other exit 6 is
        // the board's own (a paused board): the pass is held and filed again next night, and a board
        // held for the starved age in a row reads FAILED (#3686).
        6 if out.contains("takes a session's row only as an evidenced fault") => t.gated.push(
            format!("{slug} refused by the board's intake gate, not filed"),
        ),
        6 => t.held.push(format!(
            "{slug} held by the board's intake, filed again next night"
        )),
        _ => t.bad.push(format!("could not file pass {slug}")),
    }
}

/// Exit 5: the board took the pass, and its `held <slug> -> <board>:<id>` line names the row.
fn held_line(a: &str, slug: &str, out: &str, t: &mut Tally) {
    let target = out.lines().find_map(|l| {
        let (_, rest) = l.strip_prefix("held ")?.split_once(' ')?;
        let to = rest.strip_prefix("-> ")?.split(' ').next()?;
        to.contains(':').then_some(to)
    });
    let Some((board, id)) = target.and_then(|to| to.split_once(':')) else {
        // A runner's row waits in the outbox (ar-7103 P5, #4300): the add prints `inboxed <slug> ->
        // inbox` and no row id, and inbox-triage files the board row. The row line names the pass by
        // its slug until then ([`Sent`]), so one that never becomes a started row starves.
        return match out.contains(&format!("inboxed {slug} -> ")) {
            true => {
                let first = t.sent.get(a).copied();
                let since = first.unwrap_or_else(agent_core::now);
                t.resent.extend(first.map(|f| (slug.to_string(), f)));
                t.keep.push(format!("{OUTBOX_LINE}\t{slug}\t{since}\t{a}"));
                t.filed.push(format!(
                    "sent {slug} to the outbox, inbox-triage files its board row"
                ))
            }
            false => t.bad.push(format!(
                "the board took pass {slug} but printed no held line"
            )),
        };
    };
    if id.is_empty() {
        return t.bad.push(format!(
            "the board took pass {slug} but printed no held line"
        ));
    }
    t.keep
        .push(format!("{board}\t{id}\t{}\t{a}", agent_core::now()));
    t.filed
        .push(format!("filed {slug} as board row {id} on {board}"));
}

/// Write the row file and the held streak, then the night's verdict.
fn verdict(n: &Night, mut t: Tally, summary: &str) -> Result<i32, String> {
    // The row file is rewritten once, before any verdict, so a night that files one area and finds
    // another starved still records the row it filed.
    let (rowf, heldf) = (n.inbox.join("row"), n.inbox.join("held"));
    if !n.dry {
        let _ = match t.keep.is_empty() {
            true => std::fs::remove_file(&rowf),
            false => std::fs::write(&rowf, t.keep.join("\n") + "\n"),
        };
    }
    // The held file holds the epoch of the first night in a row the board held a pass: a board held
    // every night for the starved age is a starved pass too, so the drift does not hide behind NOOP
    // nights.
    if !t.held.is_empty() && !n.dry {
        let since = std::fs::read_to_string(&heldf).unwrap_or_default();
        let since = match since.trim().parse::<i64>() {
            Ok(s) if !since.is_empty() => s,
            _ => {
                agent_core::files::report_write(
                    &heldf,
                    std::fs::write(&heldf, format!("{}\n", n.now)),
                );
                n.now
            }
        };
        if n.starved(since) {
            let day = fleet_base::clock::local_day(since);
            t.bad.push(format!(
                "passes held by the board's intake every night since {day}"
            ));
        }
    } else if !n.dry && t.gated.is_empty() {
        let _ = std::fs::remove_file(&heldf);
    }
    if !t.bad.is_empty() {
        return Err(failed(&t, summary));
    }
    if n.dry {
        return Ok(0);
    }
    for line in t.held.iter().chain(&t.gated) {
        println!("docs-cleanup: {line}");
    }
    let paused: Vec<String> = t.held.iter().chain(&t.gated).cloned().collect();
    let (verdict, words) = if !t.filed.is_empty() {
        ("WORKED", [t.filed.clone(), paused].concat().join("; "))
    } else if !paused.is_empty() {
        ("NOOP", [paused, t.open].concat().join("; "))
    } else {
        ("NOOP", format!("passes still open: {}", t.open.join("; ")))
    };
    n.report(verdict, &format!("{words} ({summary})"));
    Ok(0)
}

/// A FAILED night still names the passes it filed or held, which the verdict would otherwise hide.
fn failed(t: &Tally, summary: &str) -> String {
    let mut s = t.bad.join("; ");
    for part in [&t.filed, &t.held, &t.gated] {
        if !part.is_empty() {
            s.push_str(&format!("; also {}", part.join("; ")));
        }
    }
    format!("{s} ({summary})")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &str) -> fleet_base::json::Value {
        fleet_base::json::parse(s).unwrap()
    }

    const SLUG: &str = "docs-cleanup-pass-docs";

    #[test]
    fn an_inboxed_add_writes_a_row_line_naming_its_slug() {
        let mut t = Tally::default();
        held_line("docs", SLUG, &format!("inboxed {SLUG} -> inbox"), &mut t);
        assert!(t.bad.is_empty(), "{:?}", t.bad);
        assert_eq!(t.filed.len(), 1);
        assert!(t.resent.is_empty());
        let f: Vec<&str> = t.keep[0].split('\t').collect();
        assert_eq!((f[0], f[1], f[3]), (OUTBOX_LINE, SLUG, "docs"));
        assert!((agent_core::now() - f[2].parse::<i64>().unwrap()).abs() < 60);
    }

    #[test]
    fn a_pass_sent_again_after_it_went_nowhere_keeps_its_first_night() {
        let mut t = Tally::default();
        t.sent.insert("docs".into(), 1000);
        held_line("docs", SLUG, &format!("inboxed {SLUG} -> inbox"), &mut t);
        assert_eq!(t.keep, [format!("{OUTBOX_LINE}\t{SLUG}\t1000\tdocs")]);
        assert_eq!(t.resent, [(SLUG.to_string(), 1000)]);
    }

    #[test]
    fn an_outbox_line_still_in_an_inbox_is_an_open_pass_from_its_night() {
        let board = feed(
            r#"{"rows":[],"done":[],"inbox":{"lines":[{"text":"feat(agent-runtime): Docs-cleanup area docs: run it"}]}}"#,
        );
        let Sent::Waiting(r, kept) = outboxed(&board, SLUG, 1000, "docs") else {
            panic!("not waiting")
        };
        assert_eq!((r.board.as_str(), r.id.as_str()), (OUTBOX_LINE, SLUG));
        assert_eq!((r.filed, r.state.as_str()), (1000, "open"));
        assert_eq!(kept, format!("{OUTBOX_LINE}\t{SLUG}\t1000\tdocs"));
        assert!(matches!(
            outboxed(&feed(r#"{"rows":[]}"#), SLUG, 1000, "docs"),
            Sent::Gone
        ));
    }

    #[test]
    fn an_outbox_line_follows_the_board_row_triage_filed_for_it() {
        let board = feed(
            r#"{"rows":[{"project":"agent-runtime","id":"ar-7","state":"doing","text":"feat(agent-runtime): Docs-cleanup area docs: run it"},{"project":"agent-runtime","id":"ar-8","state":"open","text":"Docs-cleanup area docs-x: other"}]}"#,
        );
        let Sent::Filed(r, kept) = outboxed(&board, SLUG, 1000, "docs") else {
            panic!("not filed")
        };
        assert_eq!((r.board.as_str(), r.id.as_str()), ("agent-runtime", "ar-7"));
        assert_eq!((r.filed, r.state.as_str()), (1000, "doing"));
        assert_eq!(kept, "agent-runtime\tar-7\t1000\tdocs");
    }

    #[test]
    fn an_outbox_line_whose_row_closed_since_goes() {
        let sent = 1797768000; // 2026-12-20 12:00 UTC
        let closed = |day: &str| {
            feed(&format!(
                r#"{{"rows":[],"done":[{{"text":"Docs-cleanup area docs: run it","closed":"{day}"}}]}}"#
            ))
        };
        assert!(matches!(
            outboxed(&closed("2026-12-22"), SLUG, sent, "docs"),
            Sent::Closed
        ));
        // A row of an earlier pass, closed before this one was sent, is not this pass.
        assert!(matches!(
            outboxed(&closed("2026-12-01"), SLUG, sent, "docs"),
            Sent::Gone
        ));
        // An earlier pass closed that day, and this one still waits in the inbox: waiting.
        let both = feed(
            r#"{"rows":[],"done":[{"text":"Docs-cleanup area docs: run it","closed":"2026-12-20"}],"inbox":{"lines":[{"text":"Docs-cleanup area docs: run it"}]}}"#,
        );
        assert!(matches!(
            outboxed(&both, SLUG, sent, "docs"),
            Sent::Waiting(..)
        ));
    }
}
