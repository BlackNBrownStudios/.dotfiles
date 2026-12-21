//! The locked part of a tick: what a source could not read keeps its last good cells, what moved
//! since the last tick goes to watch.log, the ledger is pruned and the cells become watch.state.
//! The state file is shared and locked, so two ticks log each change once.

use super::super::ledger::Ledger;
use super::super::tick;
use super::{lease_held, now};
use std::io::Write;
use std::path::Path;

/// The sweep a tick makes once it holds `watch.lock` and the lease, under this minute's stamp: a
/// pass takes up to two minutes, and a holder whose lease lapsed in it must not write over the next
/// holder's ledger (ar-3439). Ok(false) is that refusal, which ends the tick.
pub(super) fn sweep(l: &Ledger, cur: &Path, blind: &Path, grace_h: i64) -> Result<bool, String> {
    let said = |e: std::io::Error| format!("{}: {e}", l.dir.display());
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
        return Ok(false);
    }
    let t = now();
    let stamp = crate::clock::local_minute(t).replace('T', " ");
    section(l, cur, blind, &stamp, |cells| {
        let keep_d = super::super::ledger::keep_d()
            .map_err(|why| {
                crate::call::say(
                    "fleet-sessions",
                    &format!("{why}; no nudge entry or claim pruned"),
                )
            })
            .ok();
        l.prune_ledger(cells, grace_h, keep_d, t);
    })
    .map_err(|e| e.to_string())?;
    Ok(true)
}

/// A first tick (no `watch.state`) only records the cells. A step that fails is said and the rest
/// still runs; the result is the last step's, the copy.
fn section(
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
            (Ok(p), Ok(c)) => log(l, p, &c, stamp),
            _ => eprintln!(
                "fleet-sessions: watch.state or the cells could not be read, so nothing was logged"
            ),
        }
        prune(cur);
    }
    std::fs::copy(cur, &watch).map(|_| ())
}

/// One stamped watch.log line per session that appeared, left or changed a stage cell.
fn log(l: &Ledger, prev: &str, cur: &str, stamp: &str) {
    let moved: String = tick::transitions(prev, cur)
        .into_iter()
        .map(|t| format!("{stamp}  {t}\n"))
        .collect();
    if moved.is_empty() {
        return;
    }
    let logged = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(l.dir.join("watch.log"))
        .and_then(|mut f| f.write_all(moved.as_bytes()));
    if let Err(e) = logged {
        eprintln!("fleet-sessions: watch.log: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::section;
    use crate::sessions::ledger::Ledger;
    use crate::test_util::Scratch;
    use std::cell::Cell;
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
        section(&l, &cur, &blind, "2026-12-21 08:00", |_| pruned.set(true)).unwrap();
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
        section(&l, &cur, &blind, "2026-12-21 08:00", |p| {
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
        section(&l, &cur, &blind, "2026-12-21 08:01", |_| ()).unwrap();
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
        section(&l, &cur, &blind, "now", |_| ()).unwrap();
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
        section(&l, &cur2, &blind2, "later", |_| ()).unwrap();
        let log = std::fs::read_to_string(l.dir.join("watch.log")).unwrap();
        assert!(log.contains("later  t:1"), "{log:?}");
    }
}
