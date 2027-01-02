//! `fleet-dispatch rollup [--dry]`: one fix row for each recurring cause of a run that did not land,
//! so the fleet stops paying for the same failure night after night (why-are-more-trainees-twinkling
//! P4, widened by are-teher-nay-acount-effervescent-thompson P11). The causes (rollup.rs) over the
//! last DISPATCH_ROLLUP_DAYS: a cause seen DISPATCH_ROLLUP_MIN times or more (a model-lane demote or
//! retire, which already cleared its own bar, once) files one row on the DISPATCH_ROLLUP_BOARD agent
//! board with its cause id, or joins the open row there with that cause, whichever pair it names. Each
//! cause filed or joined is stamped in $DIR/rollup.tsv (cause TAB UTC time; a stamp older than the
//! window is dropped), so the next night counts only newer events. Once every input reads, a cause
//! with no event left in the window has its row retired. The row waits in the outbox (notes exit 4,
//! said as filed) until inbox-triage files it. nightly-measure runs it, so each pass declares its
//! outcome: WORKED when it filed or joined a row, NOOP when no cause cleared the bar or the board's
//! daily cap held every row (notes exit 6: not stamped, so filed again next night), FAILED.

use super::rollup;
use super::sys::{self, TOOL};
use crate::ask::sys::{run, Opt};
use crate::board_keys::{NOTES_ADD_GATED, NOTES_ADD_OUTBOX, NOTES_ADD_TWIN};
use crate::dispatch_constants::{
    DISPATCH_ROLLUP_BOARD, DISPATCH_ROLLUP_DAYS, DISPATCH_ROLLUP_MIN, DISPATCH_ROLLUP_TAGS,
};
use fleet_base::call::{emit, say};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::io::ErrorKind;

struct Pass {
    dry: bool,
    days: i64,
    min: i64,
    board: String,
    tags: String,
    lane_runs: String,
    lane_events: String,
    now: String,
    since: String,
    /// The stamps file, `$DIR/rollup.tsv`.
    stamps: std::path::PathBuf,
}

impl Pass {
    fn day(&self) -> &str {
        json::head(&self.since, 10)
    }
}

pub fn rollup_verb(args: &[String]) -> i32 {
    let t = clock::now();
    let p = Pass {
        dry: args.first().map(String::as_str) == Some("--dry"),
        days: DISPATCH_ROLLUP_DAYS,
        min: DISPATCH_ROLLUP_MIN,
        board: DISPATCH_ROLLUP_BOARD.into(),
        tags: DISPATCH_ROLLUP_TAGS.into(),
        lane_runs: sys::lane_log("DISPATCH_LANE_RUNS", "runs.jsonl"),
        lane_events: sys::lane_log("DISPATCH_LANE_EVENTS", "demotions.jsonl"),
        now: json::head(&clock::utc_iso(t), 19).to_string(),
        since: json::head(&clock::utc_iso(t - DISPATCH_ROLLUP_DAYS * 86400), 19).to_string(),
        stamps: sys::dir().join("rollup.tsv"),
    };
    pass(&p)
}

/// The stamps file as an object, cause -> time: a line with no tab stamps null, a later line of a
/// cause wins, and a file that cannot be read is none.
fn stamps_of(text: &str) -> Value {
    let mut o = Value::Obj(vec![]);
    for l in text.split('\n').filter(|l| !l.is_empty()) {
        let mut f = l.split('\t');
        let k = f.next().unwrap_or("");
        o.put(
            k,
            f.next().map_or(Value::Null, |v| Value::Str(v.to_string())),
        );
    }
    o
}

/// One input's cause lines; Err when it cannot be read, said on stderr.
fn part(p: &Pass, which: &str, since: &str, stamps: &Value) -> Result<Vec<String>, ()> {
    let got = match which {
        "causes" => crate::lane_runs::read(&p.lane_runs)
            .map_err(|e| format!("lane runs: {e}"))
            .and_then(|log| rollup::trainee(&log, since, stamps)),
        "ends" => {
            let day = json::head(since, 10);
            let r = sys::queue_read(&["list", "--json", "--state", "done", "--since", day]);
            if !r.ok() {
                return Err(());
            }
            rollup::ends(&r.out, since, stamps, super::jobs::fails_to_session)
        }
        _ => match std::fs::read(&p.lane_events) {
            Ok(b) => rollup::events(&String::from_utf8_lossy(&b), since, stamps),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => {
                Ok(vec![])
            }
            Err(e) => Err(format!("lane events: {e}")),
        },
    };
    got.map_err(|e| say(TOOL, &format!("rollup: {which}: {e}")))
}

/// A rollup pass's outcome under agentctl, which reads a step that declares none as STALLED; a dry
/// pass declares nothing. 1 for FAILED, else 0.
fn done(dry: bool, verdict: &str, words: &str) -> i32 {
    if !dry {
        let env = crate::proof::Env::from_env();
        // outside agentctl there is no runner to report for
        if !env.name.is_empty() {
            crate::proof::outcome(&env, &env.name.clone(), verdict, words, &[]);
        }
    }
    i32::from(verdict == "FAILED")
}

/// bash's `IFS=$'\t' read -r` into `n` names: a tab is IFS whitespace, so a run of tabs is one
/// break and an empty cell between two is lost, the ends are trimmed, and the last name takes the
/// rest. The pass read its lines this way, so a cause with no harness list moves its example up.
fn read_fields(line: &str, n: usize) -> Vec<String> {
    let mut rest = line.trim_matches('\t');
    let mut out = vec![];
    while out.len() + 1 < n && !rest.is_empty() {
        match rest.split_once('\t') {
            Some((a, b)) => {
                out.push(a.to_string());
                rest = b.trim_start_matches('\t');
            }
            None => {
                out.push(rest.to_string());
                rest = "";
            }
        }
    }
    out.push(rest.to_string());
    out.resize(n, String::new());
    out
}

/// `${s% *}`: the text before its last blank, all of it with none.
fn before_last_blank(s: &str) -> &str {
    s.rfind(' ').map_or(s, |i| &s[..i])
}

/// What a filed row says of its kind: the events, the command that lists them, and where to fix it.
fn kind_text(p: &Pass, kind: &str, title: &str, pairs: &str, hs: &str) -> (String, String, String) {
    let many = format!("the harness or source ({hs}): more than one model hits it");
    let pair = before_last_blank(pairs);
    match kind {
        "trainee" => (
            "trainee rejects".into(),
            format!("agent-core seglog read {} | jq -c 'select(.lane == \"trainee\" and (.outcome == \"redo\" or .outcome == \"failed\"))'", p.lane_runs),
            if title.starts_with("fix(trainee): trainee runs ") { many } else { format!("how {pair} runs, or drop the pair (model-lane): no other model hits it") },
        ),
        "runs" => (
            "runs that did not land".into(),
            format!("agent-queue list --json --state done --since {}d | jq -c 'select(.outcome == \"failed\" or .outcome == \"no-pr\")'", p.days),
            if title.starts_with("fix(runs): fleet runs ") { many } else { format!("why {pair} ends this way, in its brief, its harness or its source") },
        ),
        _ => (
            "model-lane demote or retire".into(),
            "model-lane demoted".into(),
            "why the pair failed its bar: read `model-lane report 7d`, then undo it only once that is fixed".into(),
        ),
    }
}

/// The reason the conf's priority tag names (priority-reasons.tsv); a priority with no fit files untagged.
fn reason(tags: &str) -> Option<&'static str> {
    match agent_core::md::task_priority(tags)? {
        "#low" => Some("minor-fault"),
        "#normal" => Some("fault"),
        "#high" => Some("runtime-fault"),
        _ => None,
    }
}

/// Every input's causes, in order; false when one could not be read (the others still count).
fn all_lines(p: &Pass, stamps: &Value) -> (Vec<String>, bool) {
    let mut lines = vec![];
    let mut ok = true;
    for which in ["causes", "ends", "events"] {
        match part(p, which, &p.since, stamps) {
            Ok(l) => lines.extend(l),
            Err(()) => {
                say(TOOL, &format!("rollup: {which} could not read its input"));
                ok = false;
            }
        }
    }
    (lines, ok)
}

/// Each open rollup row whose cause has no event in the window closes: every input read again with no
/// stamps, so a cause filed earlier still counts its old events, and the lane events over all time,
/// so a pair stays live while its demote stands. False, closing nothing, when an input cannot be read.
fn retire(p: &Pass) -> bool {
    let none = Value::Obj(vec![]);
    let read = [
        part(p, "causes", &p.since, &none),
        part(p, "ends", &p.since, &none),
        part(p, "events", "0000-01-01T00:00:00", &none),
    ];
    if read.iter().any(Result::is_err) {
        say(
            TOOL,
            "rollup: an input could not be read, so no row retires",
        );
        return false;
    }
    let keep: Vec<String> = read
        .into_iter()
        .flatten()
        .flatten()
        .map(|l| read_fields(&l, 3))
        .filter(|f| !f[0].is_empty())
        .map(|f| f[1].clone())
        .collect();
    if sys::shown(&sys::retire_words(&p.board, "rollup:", &keep, p.dry)) != 0 {
        say(
            TOOL,
            &format!(
                "rollup: the {} board did not retire every cleared row",
                p.board
            ),
        );
    }
    true
}

fn pass(p: &Pass) -> i32 {
    let f = &p.stamps;
    // Written back below, so an unread file ends the pass; a dry run moves no file aside.
    let read = if p.dry {
        crate::store::read_back(f)
    } else {
        crate::store::read_or_set_aside(f)
    };
    let Some(text) = read else {
        return done(
            p.dry,
            "FAILED",
            &format!("{} could not be read", f.display()),
        );
    };
    let mut stamps = stamps_of(&text);
    let (lines, read_all) = all_lines(p, &stamps);
    // the rows retire only once every input read
    let failed = !read_all || !retire(p);
    if lines.is_empty() {
        emit(format!("rollup: no new cause since {}", p.day()));
        return if failed {
            done(p.dry, "FAILED", "an input could not be read")
        } else {
            done(p.dry, "NOOP", "no new cause")
        };
    }
    let open = match open_rows(p, &lines) {
        Ok(open) => open,
        Err(code) => return code,
    };
    let t = act(p, &lines, &open, &mut stamps);
    let mut failed = failed || t.failed;
    if p.dry {
        return i32::from(failed);
    }
    if write_stamps(f, &stamps, &p.since).is_err() {
        say(TOOL, &format!("rollup: could not write {}", f.display()));
        failed = true;
    }
    if failed {
        let why = format!(
            "the {} board refused a row, or {} was not written",
            p.board,
            f.display()
        );
        return done(false, "FAILED", &why);
    }
    let (verdict, why) = t.said(p.min);
    done(false, verdict, &why)
}

/// The open rows of the board that carry one of the lines' causes, `(cause, row text)`; Err the
/// pass's exit when the board cannot be read.
fn open_rows(p: &Pass, lines: &[String]) -> Result<Vec<(String, String)>, i32> {
    let board = sys::read(
        &["notes", "ptask", &p.board, "--owner", "agent", "list"],
        None,
    );
    if !board.ok() {
        let b = &p.board;
        say(
            TOOL,
            &format!("rollup: cannot read the {b} board, so no row is filed"),
        );
        return Err(done(p.dry, "FAILED", &format!("cannot read the {b} board")));
    }
    let cids: Vec<String> = lines
        .iter()
        .map(|l| l.split('\t').nth(1).unwrap_or(l).to_string())
        .collect();
    Ok(rollup::open(&board.out, &cids)
        .iter()
        .map(|l| read_fields(l, 2))
        .filter(|f| !f[0].is_empty())
        .map(|f| (f[0].clone(), f[1].clone()))
        .collect())
}

/// What the pass did with its causes: filed or joined, held by the daily cap, and a refusal.
struct Tally {
    acted: usize,
    held: usize,
    failed: bool,
}

impl Tally {
    /// The verdict of a pass no refusal failed, and its words.
    fn said(&self, min: i64) -> (&'static str, String) {
        let (acted, held) = (self.acted, self.held);
        if acted > 0 {
            let cap = if held == 0 {
                String::new()
            } else {
                format!(", {held} held by the board's daily cap")
            };
            ("WORKED", format!("{acted} cause(s) filed or joined{cap}"))
        } else if held > 0 {
            (
                "NOOP",
                format!("{held} cause(s) held by the board's daily cap, filed again next night"),
            )
        } else {
            ("NOOP", format!("no cause reached {min} events"))
        }
    }
}

/// Each cause over its bar joins its open row or files one; a cause filed or joined is stamped now.
fn act(p: &Pass, lines: &[String], open: &[(String, String)], stamps: &mut Value) -> Tally {
    let mut t = Tally {
        acted: 0,
        held: 0,
        failed: false,
    };
    for l in lines {
        let f = read_fields(l, 8);
        let [kind, c, cause, title, n, pairs, hs, why] =
            [0, 1, 2, 3, 4, 5, 6, 7].map(|i| f[i].as_str());
        let min = if kind == "lane" { 1 } else { p.min };
        if n.parse::<i64>().is_ok_and(|n| n < min) {
            emit(format!("under the bar ({n} of {min}): {title} ({pairs})"));
            continue;
        }
        let tally = format!("{n} since {}: {pairs}", p.day());
        let hit = open
            .iter()
            .rev()
            .find(|(k, _)| k == c)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty());
        if let Some(hit) = hit {
            let id = agent_core::sheet_rows::row_id(hit).unwrap_or_else(|| "its open row".into());
            emit(format!("joined {id}: {title} ({tally})"));
        } else if p.dry {
            emit(format!("would file: {title} ({tally})"));
            continue;
        } else {
            match file(p, [kind, c, title, n, pairs, hs, why]) {
                Filed::Yes => {}
                Filed::Held => {
                    t.held += 1;
                    continue;
                }
                Filed::Refused => {
                    t.failed = true;
                    continue;
                }
            }
        }
        stamps.put(cause, Value::Str(p.now.clone()));
        t.acted += 1;
    }
    t
}

enum Filed {
    Yes,
    Held,
    Refused,
}

/// One cause's row added to the board (notes ptask add), and what came of it said.
fn file(p: &Pass, [kind, c, title, n, pairs, hs, why]: [&str; 7]) -> Filed {
    let (what, evidence, at) = kind_text(p, kind, title, pairs, hs);
    let head = format!("{title} {}", p.tags);
    let d1 = format!("{n} {what} since {}: {pairs}. Fix it in {at}.", p.day());
    let d2 = format!("e.g. {why}");
    let d3 = format!("evidence: {evidence}; filed by fleet-dispatch rollup");
    let mut words = vec!["notes", "ptask", &p.board, "--owner", "agent", "add"];
    if let Some(r) = reason(&p.tags) {
        words.extend(["--why", r]);
    }
    words.extend([
        head.as_str(),
        "--origin",
        "fleet-dispatch",
        "--cause",
        c,
        "--detail",
        &d1,
        "--detail",
        &d2,
        "--detail",
        &d3,
    ]);
    let rc = run(&words, &Opt::silent()).code;
    match rc {
        0 | NOTES_ADD_OUTBOX => {
            emit(format!("filed: {title} ({n} since {}: {pairs})", p.day()));
            sys::logline(&format!("rollup: filed {title} ({n}: {pairs})"));
            Filed::Yes
        }
        NOTES_ADD_TWIN => {
            emit(format!("joined its twin, which notes refused it as (or the item that owns its cause holds it): {title}"));
            Filed::Yes
        }
        NOTES_ADD_GATED => {
            emit(format!(
                "held by the {} board's daily cap, filed again next night: {title}",
                p.board
            ));
            sys::logline(&format!(
                "rollup: held by the daily cap {title} ({n}: {pairs})"
            ));
            Filed::Held
        }
        _ => {
            say(
                TOOL,
                &format!(
                    "rollup: the {} board refused {title} (notes exit {rc})",
                    p.board
                ),
            );
            Filed::Refused
        }
    }
}

/// The stamps still in the window, as `cause TAB time` lines (@tsv), renamed into place.
fn write_stamps(f: &std::path::Path, stamps: &Value, since: &str) -> std::io::Result<()> {
    let Value::Obj(kv) = stamps else {
        return Ok(());
    };
    let mut out = String::new();
    for (k, v) in kv {
        if let Value::Str(t) = v {
            if t.as_str() >= since {
                out.push_str(&format!(
                    "{}\t{}\n",
                    json::tsv_escape(k),
                    json::tsv_escape(t)
                ));
            }
        }
    }
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    agent_core::files::replace(f, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_split_as_bash_read_splits_them_on_tabs() {
        assert_eq!(read_fields("a\tb\tc", 3), ["a", "b", "c"]);
        // the last name takes the rest
        assert_eq!(read_fields("a\tb\tc\td", 3), ["a", "b", "c\td"]);
        // a run of tabs is one break, so an empty cell moves the next one up
        assert_eq!(read_fields("a\t\tb\tc", 3), ["a", "b", "c"]);
        assert_eq!(read_fields("\ta\tb\t", 3), ["a", "b", ""]);
        // NEGATIVE CONTROL: too few cells leave the rest empty
        assert_eq!(read_fields("a", 3), ["a", "", ""]);
        assert_eq!(read_fields("", 2), ["", ""]);
    }

    #[test]
    fn stamps_read_last_wins_and_write_only_the_window() {
        let s = stamps_of(
            "c1\t2026-12-01T00:00:00\nc2\t2026-11-01T00:00:00\nc1\t2026-12-02T00:00:00\nbare\n",
        );
        assert_eq!(s.at("c1").as_str(), Some("2026-12-02T00:00:00"));
        assert_eq!(s.at("bare"), &Value::Null);
        let d = fleet_base::test_util::Scratch::new("rollup-stamps");
        let f = d.0.join("sub/rollup.tsv");
        write_stamps(&f, &s, "2026-11-15T00:00:00").unwrap();
        // NEGATIVE CONTROL: the stamp older than the window and the null one are dropped
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "c1\t2026-12-02T00:00:00\n"
        );
    }

    #[test]
    fn a_rows_id_reason_and_pair_read_as_the_bash_did() {
        assert_eq!(
            agent_core::sheet_rows::row_id("- [ ] fix x <!-- id:ar-12 origin:fleet-dispatch -->"),
            Some("ar-12".into())
        );
        assert_eq!(before_last_blank("claude sonnet"), "claude");
        assert_eq!(before_last_blank("solo"), "solo");
        assert_eq!(reason("#size/s #low"), Some("minor-fault"));
        assert_eq!(reason("#high"), Some("runtime-fault"));
        // NEGATIVE CONTROL
        assert_eq!(
            agent_core::sheet_rows::row_id("- [ ] fix x <!-- origin:fleet-dispatch -->"),
            None
        );
        // a tag is a whole word in any case, and the most urgent one names the reason
        assert_eq!(reason("#High"), Some("runtime-fault"));
        assert_eq!(reason("#low #high"), Some("runtime-fault"));
        assert_eq!(reason("#urgent"), None);
        assert_eq!(reason("#size/s #lowish"), None);
        // a dry pass reports nothing, and only FAILED is a failed pass
        assert_eq!(done(true, "NOOP", "x"), 0);
        assert_eq!(done(true, "FAILED", "x"), 1);
    }

    const NO_DIFF: &str = "keep stopping with no diff or marker";

    /// A pass on 2026-12-08 over a scratch store: the log folds a run's copies by id, so each
    /// reject is given its own.
    struct Night {
        /// Held for its drop, which removes the store.
        _d: fleet_base::test_util::Scratch,
        s: fleet_base::test_util::calls::Script,
        runs: std::cell::Cell<usize>,
        p: Pass,
    }

    impl Night {
        fn new(name: &str) -> Night {
            let d = fleet_base::test_util::Scratch::new(name);
            let at = |f: &str| d.0.join(f).to_string_lossy().into_owned();
            let p = Pass {
                dry: false,
                days: 7,
                min: 3,
                board: "b".into(),
                tags: "#size/s #low".into(),
                lane_runs: at("runs.jsonl"),
                lane_events: at("demotions.jsonl"),
                now: "2026-12-08T00:00:00".into(),
                since: "2026-12-01T00:00:00".into(),
                stamps: d.0.join("rollup.tsv"),
            };
            std::fs::write(&p.lane_runs, "").unwrap();
            let s = fleet_base::test_util::calls::Script::new();
            s.ok("logger", "");
            s.ok("agent retire", "");
            Night {
                _d: d,
                s,
                runs: std::cell::Cell::new(0),
                p,
            }
        }

        fn reject(&self, pair: &str, day: u32, why: &str) {
            use std::io::Write;
            let n = self.runs.replace(self.runs.get() + 1);
            let (harness, ran) = pair.split_once(':').unwrap();
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.p.lane_runs)
                .unwrap();
            writeln!(f, r#"{{"id":"r{n}","ts":"2026-12-{day:02}T00:00:00+00:00","lane":"trainee","ran":"{ran}","harness":"{harness}","outcome":"redo","why":"{pair} {why}"}}"#).unwrap();
        }

        fn event(&self, pair: &str) {
            std::fs::write(&self.p.lane_events, format!(r#"{{"lane":"trainee","event":"retired","candidate":"{pair}","ts":"2026-12-07T00:00:00+00:00","why":"w"}}"#)).unwrap();
        }

        /// An open row of the board carrying the cause, as `notes ptask list` prints it.
        fn open_row(kind: &str, cause: &str) -> String {
            format!(
                "b\tagent\topen\t- [ ] a row #low <!-- id:ar-7 cause:{} origin:fleet-dispatch -->\n",
                rollup::cause_id(kind, cause)
            )
        }

        fn stamped(&self) -> String {
            std::fs::read_to_string(&self.p.stamps).unwrap_or_default()
        }

        fn line(&self, needle: &str) -> String {
            let log = self.s.log();
            log.iter()
                .find(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("no {needle} in {log:?}"))
                .clone()
        }
    }

    #[test]
    fn a_cause_at_the_bar_files_once_and_its_stamp_keeps_the_next_night_quiet() {
        let mut n = Night::new("rollup-bar");
        n.s.ok("agent-queue", "")
            .ok("agent list", "")
            .ok("agent add", "");
        for _ in 0..2 {
            n.reject("nim:glm", 7, "left no diff");
        }
        // NEGATIVE CONTROL: two of three is under the bar, so nothing is filed or stamped
        assert_eq!(pass(&n.p), 0);
        assert_eq!((n.s.count("agent add"), n.stamped()), (0, String::new()));
        n.reject("nim:glm", 7, "left no diff");
        // a dry pass over the bar files and stamps nothing either
        n.p.dry = true;
        assert_eq!(pass(&n.p), 0);
        assert_eq!((n.s.count("agent add"), n.stamped()), (0, String::new()));
        n.p.dry = false;
        assert_eq!(pass(&n.p), 0);
        let add = n.line("agent add");
        for part in [
            "--why minor-fault",
            "fix(trainee): nim:glm runs keep stopping with no diff or marker #size/s #low",
            &format!("--cause {}", rollup::cause_id("trainee", NO_DIFF)),
            "3 trainee rejects since 2026-12-01: nim:glm 3. Fix it in how nim:glm runs, or drop the pair",
        ] {
            assert!(add.contains(part), "no {part} in {add}");
        }
        assert_eq!(n.stamped(), format!("{NO_DIFF}\t2026-12-08T00:00:00\n"));
        assert_eq!(pass(&n.p), 0);
        assert_eq!(n.s.count("agent add"), 1);
    }

    #[test]
    fn a_cause_whose_rejects_span_the_logs_segments_is_counted_over_all_of_them() {
        let n = Night::new("rollup-segments");
        n.s.ok("agent-queue", "")
            .ok("agent list", "")
            .ok("agent add", "");
        for _ in 0..2 {
            n.reject("nim:glm", 7, "left no diff");
        }
        let log = agent_core::seglog::Log::at(std::path::Path::new(&n.p.lane_runs)).unwrap();
        assert!(log.adopt("one").unwrap());
        // NEGATIVE CONTROL: the sealed segment alone is under the bar
        assert_eq!(pass(&n.p), 0);
        assert_eq!(n.s.count("agent add"), 0);
        n.reject("nim:glm", 7, "left no diff");
        assert_eq!(pass(&n.p), 0);
        assert!(n.line("agent add").contains("3 trainee rejects since"));
    }

    #[test]
    fn a_cause_with_an_open_row_joins_it_whichever_pair_the_row_names() {
        let n = Night::new("rollup-join");
        n.s.ok("agent-queue", "").ok("agent add", "");
        n.s.ok("agent list", &Night::open_row("trainee", NO_DIFF));
        for pair in ["nim:glm", "nim:glm", "ocfree:beam"] {
            n.reject(pair, 7, "left no diff");
        }
        assert_eq!(pass(&n.p), 0);
        assert_eq!(n.s.count("agent add"), 0);
        assert!(n.stamped().starts_with(NO_DIFF));
    }

    #[test]
    fn a_cause_two_harnesses_hit_is_fixed_in_the_harness_not_the_pair() {
        let n = Night::new("rollup-spread");
        n.s.ok("agent-queue", "").ok("agent add", "");
        // NEGATIVE CONTROL: the open row of another cause is not joined
        n.s.ok("agent list", &Night::open_row("trainee", "keep stopping"));
        for pair in ["nim:glm", "nim:glm", "ocfree:beam"] {
            n.reject(pair, 7, "left no diff");
        }
        assert_eq!(pass(&n.p), 0);
        let add = n.line("agent add");
        assert!(add.contains("fix(trainee): trainee runs keep"), "{add}");
        assert!(
            add.contains(
                "Fix it in the harness or source (nim, ocfree): more than one model hits it."
            ),
            "{add}"
        );
    }

    #[test]
    fn a_row_the_daily_cap_holds_is_not_stamped_and_files_the_next_night() {
        let n = Night::new("rollup-cap");
        n.s.ok("agent-queue", "").ok("agent list", "");
        n.s.on("agent add", NOTES_ADD_GATED, "", "")
            .on("agent add", 1, "", "")
            .on("agent add", NOTES_ADD_TWIN, "", "");
        for _ in 0..3 {
            n.reject("nim:glm", 7, "left no diff");
        }
        assert_eq!(pass(&n.p), 0);
        assert_eq!(n.stamped(), "");
        // NEGATIVE CONTROL: any other refusal fails the pass, and is not stamped either
        assert_eq!(pass(&n.p), 1);
        assert_eq!(n.stamped(), "");
        // a twin notes refused it as counts as filed
        assert_eq!(pass(&n.p), 0);
        assert!(n.stamped().starts_with(NO_DIFF));
        assert_eq!(n.s.count("agent add"), 3);
    }

    #[test]
    fn a_pass_that_cannot_read_the_board_files_nothing_and_fails() {
        let n = Night::new("rollup-board");
        n.s.ok("agent-queue", "").on("agent list", 1, "", "");
        for _ in 0..3 {
            n.reject("nim:glm", 7, "left no diff");
        }
        assert_eq!(pass(&n.p), 1);
        assert_eq!((n.s.count("agent add"), n.stamped()), (0, String::new()));
    }

    #[test]
    fn a_lane_retire_files_on_its_first_night_under_the_bar_of_three() {
        let n = Night::new("rollup-lane");
        n.s.ok("agent-queue", "")
            .ok("agent list", "")
            .ok("agent add", "");
        n.event("nim:glm");
        assert_eq!(pass(&n.p), 0);
        let add = n.line("agent add");
        assert!(
            add.contains("fix(model-lane): nim:glm left the trainee roster"),
            "{add}"
        );
        assert!(
            add.contains("Undo: model-lane promote trainee --class - --candidate nim:glm"),
            "{add}"
        );
    }

    #[test]
    fn rows_retire_but_for_the_causes_still_in_the_window_once_every_input_reads() {
        let n = Night::new("rollup-retire");
        n.s.ok("agent-queue", "");
        n.reject("nim:glm", 7, "left no diff");
        n.event("nim:old");
        // both causes are stamped as counted, and still keep their rows
        let lane = "nim:old left the trainee roster";
        std::fs::write(
            &n.p.stamps,
            format!("{NO_DIFF}\t2026-12-08T00:00:00\n{lane}\t2026-12-08T00:00:00\n"),
        )
        .unwrap();
        assert_eq!(pass(&n.p), 0);
        let retire = n.line("agent retire");
        assert!(retire.contains("--within rollup:"), "{retire}");
        for (kind, cause) in [("trainee", NO_DIFF), ("lane", lane)] {
            assert!(
                retire.contains(&rollup::cause_id(kind, cause)),
                "no {cause} in {retire}"
            );
        }
        // NEGATIVE CONTROL: a cause with no event in the window is not kept
        assert!(!retire.contains(&rollup::cause_id("trainee", "keep stopping")));
    }

    #[test]
    fn a_pass_with_an_input_it_cannot_read_retires_nothing_and_fails() {
        let n = Night::new("rollup-unread");
        n.s.on("agent-queue", 1, "", "");
        assert_eq!(pass(&n.p), 1);
        assert_eq!(n.s.count("agent retire"), 0);
    }

    #[test]
    fn a_runs_cause_on_one_pair_is_fixed_in_why_that_pair_ends_so() {
        let p = Night::new("rollup-kind").p;
        let at = |title| kind_text(&p, "runs", title, "claude:opus 3", "claude").2;
        assert_eq!(
            at("fix(runs): claude:opus runs end on stopped"),
            "why claude:opus ends this way, in its brief, its harness or its source"
        );
        // NEGATIVE CONTROL: a fleet-wide one names the harness
        assert!(at("fix(runs): fleet runs end on stopped").starts_with("the harness or source"));
    }

    #[test]
    fn a_pass_worked_only_when_a_cause_was_filed_and_says_what_the_cap_held() {
        let said = |acted, held| {
            let tally = Tally {
                acted,
                held,
                failed: false,
            };
            let (verdict, words) = tally.said(5);
            format!("{verdict}: {words}")
        };
        assert_eq!(said(2, 0), "WORKED: 2 cause(s) filed or joined");
        assert_eq!(
            said(1, 3),
            "WORKED: 1 cause(s) filed or joined, 3 held by the board's daily cap"
        );
        assert_eq!(
            said(0, 3),
            "NOOP: 3 cause(s) held by the board's daily cap, filed again next night"
        );
        assert_eq!(said(0, 0), "NOOP: no cause reached 5 events");
    }
}
