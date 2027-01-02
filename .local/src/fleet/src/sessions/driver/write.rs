//! The state document `--write` and a tick replace. It is built beside the target and renamed into
//! place, so a reader never sees half of one, and under `<dir>/.lock` a pass that started before the
//! one already written (a slow 10-minute pass finishing after an ask-event pass) leaves the newer
//! document alone. Each session carries its eta cell and its overdue verdict.

use super::super::collect::text_of;
use super::super::tick::{self, Doc};
use super::{json_rows, print_lines, publish, unreadable, Cfg, Eta};
use crate::ask::list;
use crate::dispatch_constants::DISPATCH_STARVED_MIN;
use crate::live_sessions;
use crate::proof;
use crate::stopped_line;
use agent_core::asks::{self, Scope};
use agent_core::files;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_base::signals;
use std::fs::{self, File};
use std::path::Path;

/// How long a write waits for another pass's before it gives up.
const LOCK_WAIT_S: u64 = 30; // mechanism: a hung holder fails a write after this; a rename and a publish end well inside it

/// Write the document of this pass's rows, then publish it; `print` also prints the rows as
/// `--json` does. The exit code: 1, said on stderr, when nothing could be written.
pub(super) fn state(
    cfg: &Cfg,
    scratch: &Path,
    started: i64,
    rows: &str,
    eta: &Eta,
    roster: &str,
    print: bool,
) -> i32 {
    let Some(json) = json_rows(cfg, scratch, rows) else {
        return 1;
    };
    if print {
        print_lines(&json);
    }
    match replace(cfg, scratch, started, &json, eta) {
        // The lock is held through the publish, so two passes never publish over each other.
        Ok(Some(_held)) => publish::all(cfg.ledger.state, roster),
        Ok(None) => (),
        Err(why) => {
            eprintln!("fleet-sessions: {why}");
            return 1;
        }
    }
    0
}

/// Put the new document in place and return the lock it went in under; None when a newer pass's is
/// there already.
fn replace(
    cfg: &Cfg,
    scratch: &Path,
    started: i64,
    json: &str,
    eta: &Eta,
) -> Result<Option<File>, String> {
    let file = cfg.ledger.state;
    let dir = file
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = document(cfg, scratch, started, json, eta)
        .map_err(|e| format!("could not build {}: {e}", file.display()))?;
    // A signal killed whatever child was running, so what was just built is not the fleet.
    if signals::caught().is_some() {
        return Ok(None);
    }
    swap(dir, file, &text, started)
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
    let stopped = stopped();
    let overdue = cfg
        .overdue_floor
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|floor| tick::overdue(started as f64, floor, json, &eta.raw))
        .map(|v| v.to_json() + "\n")
        .unwrap_or_else(|why| {
            eprintln!("fleet-sessions: overdue: {why}");
            unreadable(scratch, "overdue verdicts");
            "{}\n".into()
        });
    let (unread, silent) = (
        text_of(&scratch.join("unreadable")),
        text_of(&scratch.join("silent")),
    );
    let host = crate::hosts::this_host();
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
/// its JSON, empty with none.
fn stopped() -> String {
    let held = proof::held(&proof::Env::from_env(), "fleet-dispatch");
    stopped_line::stopped(held.as_deref(), clock::now(), DISPATCH_STARVED_MIN, true)
        .unwrap_or_default()
}

/// Take `<dir>/.lock`, waiting at most `LOCK_WAIT_S`; the lock goes with the file returned.
fn lock(dir: &Path) -> Result<File, String> {
    let path = dir.join(".lock");
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .map_err(said)?;
    files::flock_within(file, files::Mode::Exclusive, LOCK_WAIT_S)
        .map_err(said)?
        .ok_or_else(|| format!("{} busy", path.display()))
}

/// Rename a document of `text`, which only its owner reads, over `file` unless a later pass wrote
/// it, and wake a dispatch kick when the live count fell.
fn swap(dir: &Path, file: &Path, text: &str, started: i64) -> Result<Option<File>, String> {
    let held = lock(dir)?;
    let old = live_sessions::document(file, None);
    let generated = old.as_ref().and_then(|d| d.at("generated_epoch").as_f64());
    if generated.unwrap_or(0.0) > started as f64 {
        return Ok(None);
    }
    // The document counts a session as live until a write drops it, so the wake an item's close
    // writes (agent-queue) can reach a kick that still sees it live and starts nothing. The write
    // that lowers the count is the event: wake a kick once the new document is in place, so it reads
    // the lower count (ar-5046). Here, not in the tick, so a hand or shepherd --write that lowers
    // the count wakes it too. A stale old document can add one harmless extra kick.
    let was = old.as_ref().and_then(live_count);
    agent_core::files::replace_private(file, text.as_bytes())
        .map_err(|e| format!("could not build {}: {e}", file.display()))?;
    match (was, json::parse(text).as_ref().and_then(live_count)) {
        (Some(was), Some(now)) if now < was => wake(was, now),
        (_, Some(_)) => (),
        (_, None) => eprintln!(
            "fleet-sessions: could not read the live count from {}, so no kick is woken for a drop",
            file.display()
        ),
    }
    Ok(Some(held))
}

/// The live sessions of a document (live_sessions.rs); None when it lists no sessions.
fn live_count(doc: &Value) -> Option<usize> {
    live_sessions::live(doc).map(|l| l.len())
}

fn wake(was: usize, now: usize) {
    crate::wake_signal::wake(&format!("fleet-sessions: live sessions {was} -> {now}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn an_older_pass_leaves_the_newer_document_and_only_the_owner_reads_it() {
        use std::os::unix::fs::PermissionsExt;
        let s = Scratch::new("state-swap");
        let f = s.0.join("state.json");
        let newer = "{\"generated_epoch\": 1798000000, \"sessions\": []}\n";
        assert!(swap(&s.0, &f, newer, 1_798_000_000).unwrap().is_some());
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let older = "{\"generated_epoch\": 1797999999, \"sessions\": []}\n";
        assert!(swap(&s.0, &f, older, 1_797_999_999).unwrap().is_none());
        assert_eq!(fs::read_to_string(&f).unwrap(), newer);
        // a pass that started in the second the document was generated is not an older one
        let same = "{\"generated_epoch\": 1798000000, \"sessions\": [], \"n\": 2}\n";
        assert!(swap(&s.0, &f, same, 1_798_000_000).unwrap().is_some());
        assert_eq!(fs::read_to_string(&f).unwrap(), same);
        // negative control: a file that is no document dates nothing, so the same pass replaces it
        fs::write(&f, "{\"generated_epoch\": ").unwrap();
        assert!(swap(&s.0, &f, older, 1_797_999_999).unwrap().is_some());
        assert_eq!(fs::read_to_string(&f).unwrap(), older);
    }
}
