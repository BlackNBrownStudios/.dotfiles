//! fleet-triage's `triage` verb and its entry: one pass reads each source once (retire.rs Snap), builds
//! the rows of what is red (holds, runners, units, watches, logs, reds), routes them, and lists them
//! (`--dry-run`), prints their causes (`--causes`), or files, queues and retires them. The pass's
//! pieces are promote_run.rs's and upsert_run.rs's; this file is the order they run in.

use super::asks::{self, Set};
use super::promote_run::{self, Pass};
use super::retire::{self, Snap};
use super::upsert::State;
use super::{family, upsert_run, WRITER};
use crate::bench::native::reds::{self, live, Ledger};
use crate::bench::native::{self, conf};
use crate::triage_files::tab_read;
use fleet_base::call::{put, say};
use fleet_base::json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

const TRIAGE_USAGE: &str = "usage: fleet-triage triage [--dry-run|--causes|--coverage|--route <key>...|--backs <cause> <before epoch> [<watch> | <alert key>]]";
const BACKS_USAGE: &str =
    "usage: fleet-triage triage --backs <cause> <before epoch> [<watch> | <alert key>]";

/// fleet-triage's `main`: `store` is its own board ops and fleet-bench's, which its bash callers use; the rest are verbs.
pub fn cli(args: &[String]) -> i32 {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("store") => crate::bench::cli::run_with(rest, super::op),
        Some("improve") => super::verb(rest),
        Some("retro") => super::retro(rest),
        Some("triage") => triage(rest),
        Some("-h" | "--help") => {
            put(include_str!("usage.txt"));
            0
        }
        _ => {
            eprint!("{}", include_str!("usage.txt"));
            2
        }
    }
}

/// The `triage` verb.
fn triage(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.first().copied().unwrap_or("") {
        "" => run(false, false),
        "--dry-run" => run(true, false),
        "--causes" => run(true, true),
        "--route" => route(&a[1..]),
        "--backs" => backs(&a[1..]),
        "--coverage" => coverage(),
        _ => {
            say(WRITER, TRIAGE_USAGE);
            2
        }
    }
}

/// The route table as a query, one row key an argument: the Schedules tab's triage column. An
/// unreadable table is a failed read, not a table with no route for any key.
fn route(keys: &[&str]) -> i32 {
    let mut set = match Set::read() {
        Ok(s) => s,
        Err(e) => {
            say(WRITER, &e);
            return 1;
        }
    };
    if set.routes.load_table().is_err() {
        say(
            WRITER,
            &format!("triage --route: cannot read {}", set.routes.routes),
        );
        return 2;
    }
    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    put(&set.routes.triage_lookup(&keys));
    0
}

/// A cause item's earlier fixes, read from the queue at its start (fleet-dispatch item_brief): the
/// record, never a copy carried on the item. Given its watch, a last `probe TAB <file>` line names the
/// watch's probe output now, when it has one; given a firing alert's key, the closes are its alert's on
/// every host.
fn backs(a: &[&str]) -> i32 {
    let cause = a.first().copied().unwrap_or("");
    let before = a.get(1).copied().unwrap_or("");
    if cause.is_empty() || before.is_empty() || !before.bytes().all(|b| b.is_ascii_digit()) {
        say(WRITER, BACKS_USAGE);
        return 2;
    }
    let Ok(before) = before.parse::<i64>() else {
        say(WRITER, BACKS_USAGE);
        return 2;
    };
    let key = a.get(2).copied().unwrap_or("");
    match promote_run::backs_of(cause, before, key) {
        Ok((0, text)) => put(&text),
        Ok(_) => return 1,
        Err(e) => {
            say(WRITER, &e);
            return 1;
        }
    }
    if !key.is_empty() && !key.starts_with("check(alert): ") {
        let state =
            crate::triage_files::setting("TRIAGE_WATCH_STATE", &crate::triage_files::process_env)
                .unwrap_or_default();
        let out = format!("{state}/{key}.out");
        if std::fs::metadata(&out).is_ok_and(|m| m.len() > 0) {
            put(&format!("probe\t{out}\n"));
        }
    }
    0
}

/// Each standing watch, runner and the hold row no route line resolves, and so on (routes.rs
/// coverage): exits 1 with the lines when there are any.
fn coverage() -> i32 {
    let lines = match Set::read() {
        Ok(mut s) => s
            .routes
            .coverage(&conf::get("LEDGER_CONF_DIR"), &conf::get("BENCH_SKILL_CMD")),
        Err(_) => "routes: the coverage read failed\n".to_string(),
    };
    if lines.is_empty() {
        return 0;
    }
    put(&format!("{}\n", lines.trim_end_matches('\n')));
    1
}

/// What a pass does with its rows, the two flags named so a call cannot swap them.
struct Mode {
    dry: bool,
    causes: bool,
}

/// Where a pass's time goes (ar-13231): each step's seconds, said as `triage: timing ...` when a real pass
/// (`arm`ed) ends by any exit, so dispatch's log names the step behind its `triage` line, slow failures too.
struct Laps {
    steps: Vec<(&'static str, f64)>,
    at: Instant,
    armed: bool,
}

impl Laps {
    fn new() -> Self {
        Self {
            steps: Vec::new(),
            at: Instant::now(),
            armed: false,
        }
    }

    /// The step `name` ended now: its seconds since the last lap.
    fn lap(&mut self, name: &'static str) {
        self.steps.push((name, self.at.elapsed().as_secs_f64()));
        self.at = Instant::now();
    }

    /// A pass that files says its timing when this drops.
    fn arm(&mut self) {
        self.armed = true;
    }
}

impl Drop for Laps {
    fn drop(&mut self) {
        if self.armed {
            self.lap("end");
            let steps: Vec<String> = self
                .steps
                .iter()
                .map(|(n, s)| format!("{n} {s:.1}s"))
                .collect();
            say(WRITER, &format!("triage: timing {}", steps.join(", ")));
        }
    }
}

/// one pass. The board is read only when retire will run (not for --causes), and before
/// the queue: a row dispatch starts between the two reads then shows its item, so family::in_hand never
/// reads a just-started row as one no item holds.
fn run(dry: bool, causes: bool) -> i32 {
    let mut laps = Laps::new();
    let mut p = match Pass::read(None) {
        Ok(p) => p,
        Err(e) => {
            say(WRITER, &e);
            return 1;
        }
    };
    let gone = promote_run::reset_gone(dry);
    laps.lap("reset");
    let mut s = Snap::new(0);
    if !causes && Path::new(&p.set.watch_state).is_dir() {
        read_board(&p.set.board, dry, &mut s);
    }
    laps.lap("board");
    s.t = native::now();
    let t = s.t;
    match reds::queue(t) {
        Ok(v) => s.items = Value::Arr(v),
        Err(e) => {
            s.items_read = false;
            say(WRITER, &format!("triage: the queue is unreadable: {e}"));
        }
    }
    laps.lap("queue");
    s.watch = live::watch_reds();
    if let Err(e) = &s.watch {
        say(WRITER, e);
    }
    if s.items_read {
        let (holds, unread) = reds::hold_reds(t, &s.items, s.watch.as_ref().ok(), &Ledger::read());
        s.holds = holds;
        s.holds_read = !unread;
    }
    laps.lap("holds");
    let log = live::log_lines(t, &None).map(|b| {
        let t = String::from_utf8_lossy(&b).into_owned();
        match t.trim_end_matches('\n') {
            "" => String::new(),
            k => format!("{k}\n"),
        }
    });
    let red = live::red_cmd(t);
    s.red_read = red.is_some();
    p.snap = Some(log.clone());
    laps.lap("log and reds");
    act(
        &mut p,
        &s,
        Mode { dry, causes },
        &gone,
        log.as_deref(),
        Some(red),
        &mut laps,
    )
}

/// The agent board's rows and the human sheet's, with their group members, into the snapshot.
fn read_board(board: &str, dry: bool, s: &mut Snap) {
    if let Some(rows) = upsert_run::key_rows(board, false) {
        s.board_read = true;
        s.board = rows.into_iter().map(|r| ("agent".to_string(), r)).collect();
        // The human sheet too: a row an earlier triage wrote there (a spent cause, a tripped watch)
        // is closed the same way once its red is gone. An unreadable sheet is skipped.
        if let Some(h) = upsert_run::key_rows(board, true) {
            s.board.extend(h.into_iter().map(|r| ("-".to_string(), r)));
        }
        retire::backfill(board, dry, &mut s.board);
        let plain: Vec<_> = s.board.iter().map(|(_, r)| r.clone()).collect();
        match upsert_run::members_of(&plain) {
            Ok(m) => s.members = retire::members_unowned(&m, &s.board),
            Err(_) => {
                s.members_read = false;
                say(
                    WRITER,
                    &format!(
                        "retire: the group members of {board}'s rows are unreadable, so no row retires this pass"
                    ),
                );
            }
        }
    }
}

/// A hold's row per red that counts against a cleanup merge, naming each merge: none when the queue was
/// unreadable, and the ones read when a repo's runs were not. A ci- hold whose key a landed item's title
/// starts with gets no row, and is said: its red is a run at one sha that a fix cannot turn green, so it
/// stays in the holds until main's next run of that workflow, and each pass until then reopened or
/// filed its row again (ar-8889). Left out of the pass's keys, an open twin of it is closed by retire. A
/// liveness hold is a live trip, so a landed fix that left it red files again; its row names the watch's
/// own row as its fault (a 4th column), so the trip and its suspects are one board row.
fn hold_rows(s: &Snap) -> String {
    const CI: &str = "fix(hold): ci-";
    if !s.items_read || s.holds.is_empty() {
        return String::new();
    }
    let landed: Vec<String> = s
        .items
        .items()
        .iter()
        .filter(|i| crate::bench::items::landed(i))
        .map(|i| match i.at("title") {
            Value::Null | Value::Bool(false) => String::new(),
            v => v.text().to_ascii_lowercase(),
        })
        .filter(|t| t.starts_with(CI))
        .collect();
    let mut out = String::new();
    for rec in &s.holds {
        let key = match crate::bench::chain_view::hold_key(rec) {
            Ok(k) => k,
            Err(e) => {
                say(WRITER, &format!("triage: {e}"));
                continue;
            }
        };
        let lower = key.to_ascii_lowercase();
        if lower.starts_with(CI) && landed.iter().any(|t| t.starts_with(&lower)) {
            say(WRITER, &format!("triage: {key} has a landed fix: no row"));
            continue;
        }
        let merges = rec.at("merges").items();
        let named = merges
            .iter()
            .map(|m| {
                let sha: String = m.at("sha").text().chars().take(8).collect();
                format!("{} (PR {} at {sha})", m.at("slug").text(), m.at("n").text())
            })
            .collect::<Vec<_>>()
            .join(", ");
        let plural = agent_core::fmt::noun(merges.len(), "", "s");
        out += &format!(
            "{key}\t{key} after cleanup merge{plural} {named}: {}\t#high",
            rec.at("what").text()
        );
        if rec.at("watch").truthy() {
            out += &format!("\tcheck(watch): {} tripped since", rec.at("watch").text());
        }
        out.push('\n');
    }
    out
}

/// Each further symptom of a cause group's board row: its text after the first record separator.
fn symptoms(more: &str) -> Vec<String> {
    more.split('\u{1f}')
        .map(|seg| match seg.split_once('\u{1e}') {
            Some((_, rest)) => format!("  symptom: {rest}"),
            None => seg.to_string(),
        })
        .collect()
}

/// The pass's rows, routed, and their keys one a line: a cause group's first row leads its board row.
fn build_rows(
    p: &mut Pass,
    s: &Snap,
    dry: bool,
    gone: &str,
    log: Option<&str>,
    red: &live::Snap,
) -> (String, String) {
    let t = s.t;
    // A cause group's first row leads its board row: a hold first, as it is its watch's trip with the
    // merges that broke it named, then faults before their symptoms (runners, units, watches, logs, reds).
    let log_snap: live::Snap = Some(log.map(str::to_string));
    let chunks = [
        hold_rows(s),
        live::triage_rows(t, gone, s.watch.as_ref().ok()),
        String::from_utf8_lossy(&live::log_rows(t, &log_snap)).into_owned(),
        live::red_rows(t, !dry, red),
    ];
    let rows: Vec<&str> = chunks
        .iter()
        .flat_map(|c| c.lines())
        .filter(|l| !l.is_empty())
        .collect();
    let keys: String = rows
        .iter()
        .map(|l| format!("{}\n", l.split('\t').next().unwrap_or("")))
        .collect();
    let joined = rows.join("\n");
    let rows = if joined.is_empty() {
        joined
    } else {
        p.set
            .routes
            .triage_route(&joined)
            .trim_end_matches('\n')
            .to_string()
    };
    (rows, keys)
}

/// The tags the pass files each red it queues with, once per cause, less its retry: tag.
fn print_causes(p: &Pass, rows: &str) {
    let mut seen = HashSet::new();
    for l in rows.lines() {
        let f = tab_read(l, 6);
        let (key, route, cause, tags) = (&f[0], &f[3], &f[4], &f[5]);
        if !p.queues(key, route) || !seen.insert(cause.clone()) {
            continue;
        }
        let tags = if tags.is_empty() {
            String::new()
        } else {
            format!(" {tags}")
        };
        put(&format!("red{} cause:{cause}{tags}\t{key}\n", p.kind(key)));
    }
}

/// One line a board row, as board_upsert files it, each further symptom of its cause under it.
fn list_rows(rows: &str) {
    if !rows.is_empty() {
        for l in family::group(rows).lines() {
            let f = tab_read(l, 5);
            let route = if f[3] == "-" {
                String::new()
            } else {
                format!(" ({})", f[3])
            };
            put(&format!("{} {}{route}\n", f[1], f[2]));
            if !f[4].is_empty() {
                for sy in symptoms(&f[4]) {
                    put(&format!("{sy}\n"));
                }
            }
        }
    }
}

/// builds the pass's rows from the snapshot, then lists them (dry), prints their causes, or
/// files, queues and retires them.
fn act(
    p: &mut Pass,
    s: &Snap,
    Mode { dry, causes }: Mode,
    gone: &str,
    log: Option<&str>,
    red: live::Snap,
    laps: &mut Laps,
) -> i32 {
    let gone_n = gone.lines().filter(|l| !l.is_empty()).count();
    let (rows, keys) = build_rows(p, s, dry, gone, log, &red);
    laps.lap("rows");
    if causes {
        print_causes(p, &rows);
        return 0;
    }
    let ctx = retire::Ctx {
        dry,
        board: &p.set.board,
        watch_state: &p.set.watch_state,
        routes: &p.set.routes,
        log,
        keys: keys.trim_end_matches('\n'),
    };
    if dry {
        list_rows(&rows);
        retire::retire(&ctx, s);
        return 0;
    }
    laps.arm();
    let retired = retire::retire(&ctx, s);
    laps.lap("retire");
    let mut did = String::new();
    if retired > 0 {
        did += &format!("{retired} recovered rows closed");
    }
    if gone_n > 0 {
        did += &format!(" {gone_n} failed units reset");
    }
    let did = did.strip_prefix(' ').unwrap_or(&did).to_string();
    if rows.is_empty() {
        asks::spent_write(&p.set, "", "");
        let none = "no runner, unit, watch or log error at fault";
        say(WRITER, none);
        if did.is_empty() {
            native::outcome("NOOP", none);
        } else {
            native::outcome("WORKED", &did);
        }
        return 0;
    }
    file(p, s, &rows, &did, laps)
}

/// The filing half of a real pass: the agent board's rows, the human sheet's, the twins, the red fixes,
/// then the one report line.
fn file(p: &Pass, s: &Snap, rows: &str, did: &str, laps: &mut Laps) -> i32 {
    let filed = promote_run::filed(p, rows);
    laps.lap("filed");
    let members = format!(
        "{}{}",
        s.members,
        family::joins(&s.board, &s.members, &filed)
    );
    // A held lock fails this pass's filing (the report says so) but not the human sheet, twins or red
    // fixes after it.
    let state = if filed.is_empty() {
        State::default()
    } else {
        let ctx = match upsert_run::Ctx::from_env(members.clone()) {
            Ok(c) => c,
            Err(e) => {
                say(WRITER, &e);
                return 1;
            }
        };
        match upsert_run::upsert_rows(&ctx, &family::group(&filed)) {
            Ok(st) => st,
            Err((2, st)) => st.unwrap_or_default(),
            Err(_) => return 1,
        }
    };
    laps.lap("board rows");
    // A failed human sheet fails the pass but not the steps after it; the report says it last, in the
    // pass's one outcome (ar-12814). filed and promote read the Pass this pass already holds, so cannot fail.
    let mut failed = String::new();
    let h = promote_run::human(p, rows).unwrap_or_else(|e| {
        say(WRITER, &e);
        failed = format!("triage-human failed ({e})");
        0
    });
    laps.lap("human");
    let filed_keys: String = filed
        .lines()
        .map(|l| format!("{}\n", l.split('\t').next().unwrap_or("")))
        .collect();
    promote_run::twins(p, rows, filed_keys.trim_end_matches('\n'));
    laps.lap("twins");
    let q = promote_run::promote(p, rows, state.clone(), members);
    laps.lap("promote");
    let mut extra = String::new();
    if q > 0 {
        extra += &format!("{q} queued as red fixes");
    }
    if h > 0 {
        extra += &format!(" {h} for the human");
    }
    if !did.is_empty() {
        extra += &format!(" {did}");
    }
    let extra = extra.strip_prefix(' ').unwrap_or(&extra);
    upsert_run::report_rows(&state, rows, extra, "", &failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    fn snap_with(items: &str, holds: &[&str]) -> Snap {
        let mut s = Snap::new(0);
        s.items = json::parse(items).unwrap();
        s.holds = holds.iter().map(|h| json::parse(h).unwrap()).collect();
        s
    }

    #[test]
    fn a_hold_row_names_its_merges_and_its_watch() {
        let s = snap_with(
            "[]",
            &[
                r#"{"name":"liveness","what":"red","watch":"runners","merges":[{"slug":"a","n":7,"sha":"0123456789abcdef"},{"slug":"b","n":8,"sha":"fedcba9876543210"}]}"#,
            ],
        );
        assert_eq!(
            hold_rows(&s),
            "fix(hold): liveness went red\tfix(hold): liveness went red after cleanup merges a (PR 7 at 01234567), b (PR 8 at fedcba98): red\t#high\tcheck(watch): runners tripped since\n"
        );
    }

    #[test]
    fn a_ci_hold_with_a_landed_fix_gets_no_row() {
        let s = snap_with(
            r#"[{"title":"fix(hold): ci-abc went red","outcome":"landed"}]"#,
            &[r#"{"name":"ci-abc","what":"red","merges":[{"slug":"a","n":1,"sha":"0123456789"}]}"#],
        );
        assert_eq!(hold_rows(&s), "");
    }

    #[test]
    fn no_holds_read_when_the_queue_did_not() {
        let mut s = snap_with("[]", &[r#"{"name":"x","what":"w","merges":[]}"#]);
        s.items_read = false;
        assert_eq!(hold_rows(&s), "");
    }

    #[test]
    fn a_symptom_line_drops_its_key() {
        assert_eq!(
            symptoms("k1\u{1e}text one\u{1f}k2\u{1e}text two"),
            ["  symptom: text one", "  symptom: text two"]
        );
    }

    #[test]
    fn an_unknown_verb_is_usage_rc_2() {
        assert_eq!(triage(&["--nonsense".to_string()]), 2);
        assert_eq!(cli(&["nonsense".to_string()]), 2);
    }
}
