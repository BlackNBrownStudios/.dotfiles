//! The tick ops (`super::super::tick`, `super::super::board`): the board's cells and the `--json`
//! rows of a pass, what moved since the last tick, the rows a blind source keeps, the eta cells,
//! the overdue verdicts and the state document.
//!
//! `board-cells --order WORDS [--eta FILE]` (collect's rows on stdin, one line a session out),
//! `json-rows --closed DIR [--blind FILE] [--takeovers FILE] [--unreadable FILE]` (the rows on stdin,
//! one object a row out, before the close verdict), `close-verdict --idle-close MIN --chat-close-h H
//! [--keep-hand-open true|false] [--self SID]` (those objects on stdin, each out with its `pct` and
//! `close`), `tick-log LEDGER_FLAGS -- CUR BLIND STAMP` (the
//! locked part of a tick: exit 3 when the fleet lease moved), `transitions -- PREV CUR`,
//! `keep-blind -- PREV CUR BLIND` (the cell files), `eta-cells`
//! (fleet-bench's `eta --json` lines on stdin), `overdue --now T --floor N -- ROWS ETA` (one
//! compact line) and `state-doc --now T --host H --order O --finished F --progress P --idle-min N
//! -- UNREADABLE SILENT ASKS ROWS STOPPED ETA OVERDUE` (the state document, pretty; a missing
//! UNREADABLE or SILENT file is empty).

use super::super::board::{self, Joins};
use super::super::close;
use super::super::tick::{self, Doc};
use super::{now, only, put, whole, words};
use crate::call::Call;
use crate::clock;
use crate::json;
use crate::shepherd::marks::Ledger;
use std::io::Write;
use std::path::Path;

/// Output written to the file write_state renames into place: unlike `put`, a failed write is an
/// error, so a full disk exits non-zero as jq's redirect did and never ships a truncated document.
fn put_whole(c: &Call, text: &str) -> Result<(), String> {
    write_whole(&mut std::io::stdout().lock(), text).map_err(|e| format!("{}: stdout: {e}", c.op))
}

fn write_whole(out: &mut impl std::io::Write, text: &str) -> std::io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// A file the op reads, which must be there.
fn read(c: &Call, path: &str) -> Result<String, String> {
    c.read_file(path, path)
}

/// A file a pass writes only when it has a line for it: missing is empty.
fn read_some(c: &Call, path: &str) -> Result<String, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        _ => read(c, path),
    }
}

fn lines(out: Vec<String>) {
    put(&out.into_iter().map(|l| l + "\n").collect::<String>());
}

/// A flag's JSON number (an `--argjson` of jq's).
fn number(c: &Call, name: &str) -> Result<json::Value, String> {
    let v = super::need(c, name)?;
    json::number(v).ok_or(format!("{}: {name} {v:?} is not a number", c.op))
}

/// The rows' board cells, one line a session (board.rs). An eta file that cannot be read is no eta.
fn board_cells(c: &Call) -> Result<(), String> {
    only(c, &["--order", "--eta"])?;
    words::<0>(c)?;
    let eta = c
        .flag("--eta")
        .filter(|p| !p.is_empty())
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    lines(board::board_cells(
        &c.stdin_text()?,
        super::need(c, "--order")?,
        &eta,
    ));
    Ok(())
}

/// The rows as `--json` objects (board.rs); a row that fails is said on stderr and left out, and the
/// exit is 5 (jq's) once the rest are out. A takeover
/// ledger that cannot be read is named in the `--unreadable` file and read as none.
fn json_rows(c: &Call) -> Result<i32, String> {
    only(c, &["--closed", "--blind", "--takeovers", "--unreadable"])?;
    words::<0>(c)?;
    let mut joins = Joins::default();
    joins.read_closed(Path::new(super::need(c, "--closed")?));
    if let Some(p) = c.flag("--blind").filter(|p| !p.is_empty()) {
        joins.read_blind(Path::new(p));
    }
    if let Some(p) = c.flag("--takeovers").filter(|p| !p.is_empty()) {
        if joins.read_pages(Path::new(p)).is_err() {
            if let Some(u) = c.flag("--unreadable").filter(|u| !u.is_empty()) {
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(u)
                    .and_then(|mut f| writeln!(f, "takeover ledger {p}"));
            }
        }
    }
    let (rows, failed) = board::json_rows(&c.stdin_text()?, &joins);
    Ok(rows_out(c, rows, &failed))
}

/// jq's exit when an input failed (`man jq`): what the `--json` build exited with a bad row.
const JQ_ERROR: i32 = 5; // mechanism: the exit code jq gave, which callers still read

/// The rows on stdout, a line on stderr per input that failed, and the exit that says so.
fn rows_out(c: &Call, rows: Vec<String>, failed: &[String]) -> i32 {
    lines(rows);
    for why in failed {
        eprintln!("fleet-sessions: {}: {why}", c.op);
    }
    if failed.is_empty() {
        0
    } else {
        JQ_ERROR
    }
}

/// This machine holds the fleet lease, as it last read it (no network): `fleet-lease held` exits 0.
fn lease_held() -> bool {
    let lease = std::env::var("FLEET_LEASE")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "fleet-lease".into());
    crate::ask::sys::run(&[&lease, "held"], &crate::ask::sys::Opt::silent()).ok()
}

/// The sweep a tick makes once it holds `watch.lock` and the lease: what a source could not read
/// keeps its last good cells in `cur`, what moved since `watch.state` is logged to `watch.log`
/// under `stamp`, the ledger is pruned against `cur`, and `cur` becomes `watch.state`. A first tick
/// (no `watch.state`) only records it. A step that fails is said and the rest still runs, as the
/// subshell this replaces ran without `set -e`; the result is the last step's, the copy.
fn watch_section(
    l: &Ledger,
    cur: &Path,
    blind: &Path,
    stamp: &str,
    prune: impl FnOnce(&Path),
) -> std::io::Result<()> {
    let watch = l.dir.join("watch.state");
    if watch.is_file() {
        let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
        let prev = read(&watch);
        // keep_blind failing keeps the whole last state: a blink must never become the baseline.
        if std::fs::metadata(blind).is_ok_and(|m| m.len() > 0) {
            let kept = match (&prev, read(cur), read(blind)) {
                (Ok(p), Ok(c), Ok(b)) => {
                    let out: String = tick::keep_blind(p, &c, &b)
                        .into_iter()
                        .map(|l| l + "\n")
                        .collect();
                    let tmp = cur.with_extension("kept");
                    std::fs::write(&tmp, out).and_then(|()| std::fs::rename(&tmp, cur))
                }
                _ => Err(std::io::Error::other("a cells file could not be read")),
            };
            if kept.is_err() {
                std::fs::copy(&watch, cur)?;
            }
        }
        match (&prev, read(cur)) {
            (Ok(p), Ok(c)) => {
                let moved: String = tick::transitions(p, &c)
                    .into_iter()
                    .map(|t| format!("{stamp}  {t}\n"))
                    .collect();
                if !moved.is_empty() {
                    let logged = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(l.dir.join("watch.log"))
                        .and_then(|mut f| f.write_all(moved.as_bytes()));
                    if let Err(e) = logged {
                        eprintln!("fleet-sessions: watch.log: {e}");
                    }
                }
            }
            _ => eprintln!(
                "fleet-sessions: watch.state or the cells could not be read, so nothing was logged"
            ),
        }
        prune(cur);
    }
    std::fs::copy(cur, &watch).map(|_| ())
}

/// The locked part of a tick (`watch_section`), taken under `<ledger>/watch.lock` and only while this
/// machine still holds the fleet lease: a pass takes up to two minutes, and a holder whose lease
/// lapsed in it must not write over the next holder's ledger (ar-3439). Exit 3 is that refusal.
fn tick_log(c: &Call) -> Result<i32, String> {
    only(c, super::LEDGER_FLAGS)?;
    let [cur, blind, stamp] = words::<3>(c)?;
    let l = super::ledger_of(c)?;
    let grace_h = whole(c, "--grace-h")?;
    let said = |e: std::io::Error| format!("{}: {}: {e}", c.op, l.dir.display());
    std::fs::create_dir_all(l.dir).map_err(said)?;
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(l.dir.join("watch.lock"))
        .map_err(said)?;
    lock.lock().map_err(said)?;
    if !lease_held() {
        eprintln!("fleet-sessions: tick skipped: the fleet lease moved during this pass");
        return Ok(3);
    }
    let t = now();
    watch_section(&l, Path::new(cur), Path::new(blind), stamp, |cells| {
        let keep_d = super::ledger_keep_d()
            .map_err(|why| {
                crate::call::say(
                    "fleet-sessions",
                    &format!("{why}; no nudge entry or claim pruned"),
                )
            })
            .ok();
        l.prune_ledger(cells, grace_h, keep_d, t);
    })
    .map_err(|e| format!("{}: {e}", c.op))?;
    Ok(0)
}

fn state_doc(c: &Call) -> Result<(), String> {
    only(
        c,
        &[
            "--now",
            "--host",
            "--order",
            "--finished",
            "--progress",
            "--idle-min",
        ],
    )?;
    let [unread, silent, asks, rows, stopped, eta, od] = words::<7>(c)?;
    let (unread, silent) = (read_some(c, unread)?, read_some(c, silent)?);
    let (asks, rows, stopped) = (read(c, asks)?, read(c, rows)?, read(c, stopped)?);
    let (eta, od) = (read(c, eta)?, read(c, od)?);
    let need = |name| super::need(c, name);
    let d = Doc {
        now: whole(c, "--now")?,
        host: need("--host")?,
        order: need("--order")?,
        finished: need("--finished")?,
        progress: need("--progress")?,
        idle_min: need("--idle-min")?,
        unreadable: &unread,
        silent: &silent,
        asks: &asks,
        rows: &rows,
        stopped: &stopped,
        eta: &eta,
        overdue: &od,
    };
    let doc = tick::state_doc(&d).map_err(|e| format!("{}: {e}", c.op))?;
    put_whole(c, &(doc.to_pretty() + "\n"))
}

/// `close-verdict`: each JSON row on stdin with its `pct` and `close` (close.rs), one compact object
/// a line. Keep-hand-open is off unless the flag says other than `false`. Text that stops being
/// JSON exits 5, as jq did, after the rows before it.
fn close_verdict(c: &Call) -> Result<i32, String> {
    only(
        c,
        &[
            "--idle-close",
            "--chat-close-h",
            "--keep-hand-open",
            "--self",
        ],
    )?;
    words::<0>(c)?;
    let cfg = close::Cfg {
        idle_close: number(c, "--idle-close")?,
        chat_close_h: number(c, "--chat-close-h")?,
        keep_hand_open: c.flag("--keep-hand-open").is_some_and(|v| v != "false"),
        asker: c.flag("--self").unwrap_or("").to_string(),
    };
    let (rows, failed) = close::add_all(&c.stdin_text()?, &cfg);
    Ok(rows_out(c, rows, failed.as_slice()))
}

/// The tick ops: board-cells, json-rows, close-verdict, tick-log, transitions, keep-blind, eta-cells, overdue, state-doc.
pub(super) fn op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "board-cells" => board_cells(c)?,
        "json-rows" => return json_rows(c),
        "close-verdict" => return close_verdict(c),
        "tick-log" => return tick_log(c),
        "transitions" => {
            only(c, &[])?;
            let [prev, cur] = words::<2>(c)?;
            lines(tick::transitions(&read(c, prev)?, &read(c, cur)?));
        }
        "keep-blind" => {
            only(c, &[])?;
            let [prev, cur, blind] = words::<3>(c)?;
            let (prev, cur, blind) = (read(c, prev)?, read(c, cur)?, read(c, blind)?);
            lines(tick::keep_blind(&prev, &cur, &blind));
        }
        "eta-cells" => {
            only(c, &[])?;
            words::<0>(c)?;
            lines(tick::eta_cells(&c.stdin_text()?, &clock::local_day(now())));
        }
        "overdue" => {
            only(c, &["--now", "--floor"])?;
            let [rows, eta] = words::<2>(c)?;
            let (now, floor) = (number(c, "--now")?, number(c, "--floor")?);
            let (rows, eta) = (read(c, rows)?, read(c, eta)?);
            let v = tick::overdue(now.f(), &floor, &rows, &eta)
                .map_err(|e| format!("{}: {e}", c.op))?;
            put_whole(c, &(v.to_json() + "\n"))?;
        }
        "state-doc" => state_doc(c)?,
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::{watch_section, write_whole};
    use crate::shepherd::marks::Ledger;
    use crate::test_util::Scratch;
    use std::cell::Cell;
    use std::io::{Error, ErrorKind, Write};
    use std::path::Path;

    /// One board line: sid, target, then the stage and the cells around it.
    fn line(sid: &str, target: &str, stage: &str) -> String {
        let mut c = vec!["-"; 21];
        (c[0], c[1], c[9]) = (sid, target, stage);
        c.join("\t") + "\n"
    }

    /// A ledger over `<s>/ledger`, with `cur` and `blind` as files beside it.
    fn ledger(s: &Scratch) -> Ledger<'_> {
        let dir = s.0.join("ledger");
        std::fs::create_dir_all(&dir).unwrap();
        // the borrowed paths live as long as the scratch dir's own: leak four tiny paths for the test
        let leak = |n: &str| -> &'static Path { Box::leak(s.0.join(n).into_boxed_path()) };
        Ledger {
            dir: Box::leak(dir.into_boxed_path()),
            closed: leak("closed"),
            nudges: leak("nudges"),
            labels: leak("labels"),
            state: leak("state"),
        }
    }

    #[test]
    fn a_first_tick_only_records_the_cells_and_prunes_nothing() {
        let s = Scratch::new("tick-first");
        let l = ledger(&s);
        let (cur, blind) = (s.0.join("cells"), s.0.join("blind"));
        std::fs::write(&cur, line("a", "t:1", "WORKING")).unwrap();
        let pruned = Cell::new(false);
        watch_section(&l, &cur, &blind, "2026-12-21 08:00", |_| pruned.set(true)).unwrap();
        assert_eq!(
            std::fs::read_to_string(l.dir.join("watch.state")).unwrap(),
            line("a", "t:1", "WORKING")
        );
        assert!(!l.dir.join("watch.log").exists() && !pruned.get());
    }

    #[test]
    fn a_stage_that_moved_is_logged_under_the_stamp_and_the_cells_become_the_state() {
        let s = Scratch::new("tick-moved");
        let l = ledger(&s);
        let (cur, blind) = (s.0.join("cells"), s.0.join("blind"));
        std::fs::write(l.dir.join("watch.state"), line("a", "t:1", "WORKING")).unwrap();
        std::fs::write(&cur, line("a", "t:1", "NEEDS")).unwrap();
        let pruned = Cell::new(false);
        watch_section(&l, &cur, &blind, "2026-12-21 08:00", |p| {
            assert_eq!(p, cur);
            pruned.set(true)
        })
        .unwrap();
        let log = std::fs::read_to_string(l.dir.join("watch.log")).unwrap();
        assert!(log.starts_with("2026-12-21 08:00  t:1"), "{log:?}");
        assert!(pruned.get());
        assert_eq!(
            std::fs::read_to_string(l.dir.join("watch.state")).unwrap(),
            line("a", "t:1", "NEEDS")
        );
        // a second tick with nothing moved logs nothing more
        watch_section(&l, &cur, &blind, "2026-12-21 08:01", |_| ()).unwrap();
        assert_eq!(
            std::fs::read_to_string(l.dir.join("watch.log")).unwrap(),
            log
        );
    }

    #[test]
    fn a_row_a_blind_source_fed_keeps_its_last_cells_so_no_blink_is_logged() {
        let s = Scratch::new("tick-blind");
        let l = ledger(&s);
        let (cur, blind) = (s.0.join("cells"), s.0.join("blind"));
        std::fs::write(
            l.dir.join("watch.state"),
            line("a", "t:1", "WORKING") + &line("b", "t:2", "WORKING"),
        )
        .unwrap();
        std::fs::write(&cur, line("a", "t:1", "NEEDS") + &line("b", "t:2", "NEEDS")).unwrap();
        std::fs::write(&blind, "a\n").unwrap();
        watch_section(&l, &cur, &blind, "now", |_| ()).unwrap();
        let log = std::fs::read_to_string(l.dir.join("watch.log")).unwrap();
        assert!(log.contains("t:2") && !log.contains("t:1"), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(l.dir.join("watch.state")).unwrap(),
            line("a", "t:1", "WORKING") + &line("b", "t:2", "NEEDS")
        );
        // negative control: an empty blind file keeps nothing
        let (cur2, blind2) = (s.0.join("cells2"), s.0.join("blind2"));
        std::fs::write(
            &cur2,
            line("a", "t:1", "NEEDS") + &line("b", "t:2", "NEEDS"),
        )
        .unwrap();
        std::fs::write(&blind2, "").unwrap();
        watch_section(&l, &cur2, &blind2, "later", |_| ()).unwrap();
        let log = std::fs::read_to_string(l.dir.join("watch.log")).unwrap();
        assert!(log.contains("later  t:1"), "{log:?}");
    }

    /// A disk that takes `room` bytes, then reports itself full.
    struct Full {
        room: usize,
    }
    impl Write for Full {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.room == 0 {
                return Err(Error::new(
                    ErrorKind::StorageFull,
                    "no space left on device",
                ));
            }
            let n = b.len().min(self.room);
            self.room -= n;
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_write_cut_short_is_an_error_so_write_state_never_renames_half_a_document() {
        assert!(write_whole(&mut Full { room: 4 }, "{\"schema\": 2}\n").is_err());
        // negative control: a write with room for the whole text succeeds
        assert!(write_whole(&mut Full { room: 64 }, "{\"schema\": 2}\n").is_ok());
    }
}
