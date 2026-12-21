//! The state document `--write` and a tick replace. It is built beside the target and renamed into
//! place, so a reader never sees half of one, and under `<dir>/.lock` a pass that started before the
//! one already written (a slow 10-minute pass finishing after an ask-event pass) leaves the newer
//! document alone. Each session carries its eta cell and its overdue verdict.

use super::super::tick::{self, Doc};
use super::{json_rows, print_lines, publish, read_some, unreadable, Cfg, Eta};
use crate::ask::{list, sys};
use crate::dispatch::{self, live, reads};
use crate::{clock, proof};
use agent_core::asks::{self, Scope};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// How long a write waits for another pass's before it gives up.
const LOCK_WAIT: Duration = Duration::from_secs(30); // mechanism: the `flock -w 30` the bash write took; a rename holds it for milliseconds

/// Write the document of this pass's rows, then publish it; `print` also prints the rows as
/// `--json` does. The exit code: 1, said on stderr, when nothing could be written.
pub(super) fn state(
    cfg: &Cfg,
    scratch: &Path,
    started: i64,
    rows: &str,
    eta: &Eta,
    print: bool,
) -> i32 {
    let json = if rows.is_empty() {
        String::new()
    } else {
        json_rows(cfg, scratch, rows)
    };
    if print {
        print_lines(&json);
    }
    match replace(cfg, scratch, started, &json, eta) {
        Ok(true) => publish::all(cfg.ledger.state),
        Ok(false) => (),
        Err(why) => {
            eprintln!("fleet-sessions: {why}");
            return 1;
        }
    }
    0
}

/// Put the new document in place; false when a newer pass's is there already.
fn replace(cfg: &Cfg, scratch: &Path, started: i64, json: &str, eta: &Eta) -> Result<bool, String> {
    let file = cfg.ledger.state;
    let dir = file
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = document(cfg, scratch, started, json, eta)
        .map_err(|e| format!("could not build {}: {e}", file.display()))?;
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".state.{}.{ns}", std::process::id()));
    let done = write_new(&tmp, &text)
        .map_err(|e| format!("could not build {}: {e}", file.display()))
        .and_then(|()| swap(dir, &tmp, file, started));
    if !matches!(done, Ok(true)) {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// A new file only its owner reads, holding all of `text`: a write cut short is an error, so half a
/// document is never renamed into place.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

/// The document (schema 2, its keys and their whys: tick.rs state_doc), from the pass's files, the
/// pending asks, the dispatch hold and the overdue verdicts.
fn document(
    cfg: &Cfg,
    scratch: &Path,
    started: i64,
    json: &str,
    eta: &Eta,
) -> Result<String, String> {
    let pending = list::Filter {
        want: list::Want::Pending,
        ..list::Filter::default()
    };
    let asks = list::rows(&asks::root(), Scope::All, &pending, started.max(0) as u64).join("\n");
    let stopped = stopped().unwrap_or_else(|| {
        unreadable(scratch, "dispatch stopped");
        String::new()
    });
    let overdue = tick::overdue(started as f64, &cfg.overdue_floor, json, &eta.raw)
        .map(|v| v.to_json() + "\n")
        .unwrap_or_else(|why| {
            eprintln!("fleet-sessions: overdue: {why}");
            unreadable(scratch, "overdue verdicts");
            "{}\n".into()
        });
    let (unread, silent) = (
        read_some(&scratch.join("unreadable")),
        read_some(&scratch.join("silent")),
    );
    let host = std::env::var("FLEET_HOST").unwrap_or_default();
    let d = Doc {
        now: started,
        host: &host,
        order: cfg.order,
        finished: cfg.finished,
        progress: cfg.progress,
        idle_min: cfg.idle_min,
        unreadable: &unread,
        silent: &silent,
        asks: &asks,
        rows: json,
        stopped: &stopped,
        eta: &eta.cells,
        overdue: &overdue,
    };
    Ok(tick::state_doc(&d)?.to_pretty() + "\n")
}

/// The dispatch hold that has stopped every pass for DISPATCH_STARVED_MIN (hub Home's Stopped row):
/// its JSON, empty with none, None when that age cannot be read.
fn stopped() -> Option<String> {
    let conf = dispatch::sys::conf(&["DISPATCH_STARVED_MIN"]).ok()?;
    let min = conf.first()?.parse().ok()?;
    let held = proof::held(&proof::Env::from_env(), "fleet-dispatch");
    Some(reads::stopped(held.as_deref(), clock::now(), min, true).unwrap_or_default())
}

/// Take `<dir>/.lock`, waiting at most `LOCK_WAIT`; the lock goes with the file returned.
fn lock(dir: &Path) -> Result<File, String> {
    let path = dir.join(".lock");
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .map_err(said)?;
    let waiter = file.try_clone().map_err(said)?;
    let (tx, rx) = mpsc::channel();
    // std has no timed lock: the wait blocks on its own thread and the timeout bounds it. A thread
    // still waiting when this gives up holds only a clone, so what it takes is released with it.
    std::thread::spawn(move || {
        let _ = tx.send(waiter.lock());
    });
    match rx.recv_timeout(LOCK_WAIT) {
        Ok(Ok(())) => Ok(file),
        _ => Err(format!("{} busy", path.display())),
    }
}

/// Rename `tmp` over `file` unless a later pass wrote it, and wake a dispatch kick when the live
/// count fell.
fn swap(dir: &Path, tmp: &Path, file: &Path, started: i64) -> Result<bool, String> {
    let _held = lock(dir)?;
    if generated(file) > started as f64 {
        return Ok(false);
    }
    // The document counts a session as live until a write drops it, so the wake an item's close
    // writes (agent-queue) can reach a kick that still sees it live and starts nothing. The write
    // that lowers the count is the event: wake a kick once the new document is in place, so it reads
    // the lower count (ar-5046). Here, not in the tick, so a hand or shepherd --write that lowers
    // the count wakes it too. A stale old document can add one harmless extra kick.
    let was = live_count(file);
    fs::rename(tmp, file).map_err(|e| format!("{}: {e}", file.display()))?;
    match (was, live_count(file)) {
        (Some(was), Some(now)) if now < was => wake(was, now),
        (_, Some(_)) => (),
        (_, None) => eprintln!(
            "fleet-sessions: could not read the live count from {}, so no kick is woken for a drop",
            file.display()
        ),
    }
    Ok(true)
}

/// The `generated_epoch` of the document on disk, or 0.
fn generated(file: &Path) -> f64 {
    crate::json::parse(&read_some(file))
        .and_then(|d| d.at("generated_epoch").as_f64())
        .unwrap_or(0.0)
}

/// The live sessions of a document, by the rule fleet-dispatch's pace target counts by (its
/// live.rs); None when it is missing or unreadable.
fn live_count(file: &Path) -> Option<usize> {
    live::document(file, None).and_then(|d| live::live(&d).map(|l| l.len()))
}

fn wake(was: usize, now: usize) {
    sys::dispatch_wake(&format!("fleet-sessions: live sessions {was} -> {now}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn the_document_on_disk_says_when_its_pass_started() {
        let s = Scratch::new("state-generated");
        let f = s.0.join("state.json");
        assert_eq!(generated(&f), 0.0);
        fs::write(&f, "{\"generated_epoch\": 1798000000}\n").unwrap();
        assert_eq!(generated(&f), 1798000000.0);
        // negative control: a file that is no document dates nothing
        fs::write(&f, "{\"generated_epoch\": ").unwrap();
        assert_eq!(generated(&f), 0.0);
    }

    #[test]
    fn a_new_document_is_the_owners_alone_and_never_overwrites() {
        use std::os::unix::fs::PermissionsExt;
        let s = Scratch::new("state-new");
        let f = s.0.join(".state.1");
        write_new(&f, "{}\n").unwrap();
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(write_new(&f, "other\n").is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "{}\n");
    }
}
