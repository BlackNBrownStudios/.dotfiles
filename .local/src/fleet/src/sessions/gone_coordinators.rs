//! `fleet-sessions gone-coordinators`, the coordinator-gone watch's probe: a coordinator follows
//! filed work until it lands, and once its claude is gone nothing watches that ledger (ar-10403). It
//! holds the sessions labelled `coordinator` against the state document. The clock is the session's
//! newest watch.log line, which must be its `gone`: a label file's mtime is not one, since a store
//! pull rewrites it.

use super::conf::{LedgerPaths, ENV};
use super::views::Shown;
use crate::defaults::whole;
use agent_core::seglog::{self, WATCH_STAMP};
use fleet_base::{clock, json};
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// The setting for how many minutes a coordinator may be gone (defaults.conf).
const GRACE_KEY: &str = "FLEET_COORDINATOR_GONE_MIN";
/// The label the coordinate skill sets at its start and removes before its own close.
const LABEL: &str = "coordinator"; // mechanism: the name the skill writes
/// The exit of a probe that could not check, apart from 1, a coordinator gone.
const UNREAD: i32 = 2; // mechanism: an exit code of the verb's contract

/// The probe over this machine's ledger and state document.
pub fn probe(now: i64) -> Shown {
    let state = agent_core::vocab::fleet_state_file();
    judge(&LedgerPaths::here(), &state, &ENV.value(GRACE_KEY), now)
}

/// Exit 0 when no labelled coordinator is gone past the grace, 1 naming each one that is, 2 with an
/// `unreadable: ` line when a source or the grace could not be read.
fn judge(l: &LedgerPaths, state: &Path, grace: &str, now: i64) -> Shown {
    let found = whole(GRACE_KEY, grace).and_then(|min| gone(l, state, min, now));
    let (code, err) = match found {
        Ok(out) if out.is_empty() => return Shown::default(),
        Ok(out) => (
            1,
            format!("coordinator gone with its ledger open: {}", out.join(", ")),
        ),
        Err(why) => (UNREAD, format!("unreadable: {why}")),
    };
    Shown {
        err: vec![err],
        code,
        ..Shown::default()
    }
}

fn gone(l: &LedgerPaths, state: &Path, grace_min: i64, now: i64) -> Result<Vec<String>, String> {
    let live = live(state)?;
    // Read on every call, so a log that moved is said at once and not when a coordinator dies.
    let log = seglog::watch_log(&l.dir)
        .read()
        .map_err(|e| format!("watch.log: {e}"))?;
    let mut out = vec![];
    for sid in labelled(&l.labels)?.iter().filter(|s| !live.contains(*s)) {
        let end = format!(" sid={sid}");
        // By stamp, since the log is in order only within one machine's lines.
        let lines = log.lines().filter(|t| t.ends_with(&end));
        let Some(last) = seglog::by_stamp(lines, WATCH_STAMP).pop() else {
            continue;
        };
        let Some(head) = last.strip_suffix(&format!("  gone{end}")) else {
            continue;
        };
        let (at, target) = head.split_once("  ").unwrap_or((head, "-"));
        let t = clock::local_epoch(at).ok_or_else(|| format!("watch.log: no stamp on {last:?}"))?;
        if now - t > grace_min * 60 {
            out.push(format!("{sid} ({target}, gone {at})"));
        }
    }
    Ok(out)
}

/// The session ids the state document lists.
fn live(state: &Path) -> Result<HashSet<String>, String> {
    let at = state.display();
    let text = fs::read_to_string(state).map_err(|e| format!("{at}: {e}"))?;
    let doc = json::parse(&text).ok_or_else(|| format!("{at}: not JSON"))?;
    let rows = doc
        .get("sessions")
        .filter(|s| s.kind() == "array")
        .ok_or_else(|| format!("{at}: no sessions list"))?;
    let sid = |r: &json::Value| r.at("session_id").as_str().map(String::from);
    Ok(rows.items().iter().filter_map(sid).collect())
}

/// The ids of the sessions labelled a coordinator, sorted; none before the first label is set.
fn labelled(labels: &Path) -> Result<Vec<String>, String> {
    let said = |e: std::io::Error| format!("{}: {e}", labels.display());
    let dir = match fs::read_dir(labels) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        d => d.map_err(said)?,
    };
    let mut out = vec![];
    for e in dir {
        let e = e.map_err(said)?;
        if !e.path().is_file() {
            continue;
        }
        match fs::read_to_string(e.path()) {
            // Its label was cleared since the listing.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            text => {
                if text.map_err(said)?.lines().any(|t| t == LABEL) {
                    out.push(e.file_name().to_string_lossy().into_owned());
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const T: i64 = 1_796_731_200;
    const GRACE: &str = "30";

    /// A ledger with coordinators `a`, `b` and `c` labelled, `w` labelled something else, and `live`
    /// in the state document.
    fn fix(name: &str, live: &[&str]) -> Scratch {
        let s = Scratch::new(name);
        for sid in ["a", "b", "c"] {
            write(
                &s.join(&format!("shepherd/labels/{sid}")),
                "stay\ncoordinator\n",
            );
        }
        write(&s.join("shepherd/labels/w"), "not-a-coordinator\n");
        let rows: Vec<String> = live
            .iter()
            .map(|i| format!(r#"{{"session_id":"{i}"}}"#))
            .collect();
        let doc = format!(
            r#"{{"sessions":[{{"session_id":null}}{}{}]}}"#,
            if rows.is_empty() { "" } else { "," },
            rows.join(",")
        );
        write(&s.join("state.json"), &doc);
        s
    }

    /// One watch.log line, `min` minutes before T.
    fn line(min: i64, text: &str) -> String {
        let at = clock::local_minute(T - min * 60).replace('T', " ");
        format!("{at}  {text}\n")
    }

    fn segment(s: &Scratch, name: &str, text: &str) {
        write(&s.join(&format!("shepherd/watch.d/{name}.log")), text);
    }

    fn judged(s: &Scratch) -> Shown {
        let l = LedgerPaths::under(s.join("shepherd"));
        judge(&l, &s.join("state.json"), GRACE, T)
    }

    #[test]
    fn live_coordinators_pass_on_a_log_kept_as_segments() {
        let s = fix("gone-coord-live", &["a", "b", "c"]);
        segment(&s, "0000000000-adopted", &line(90, "x:1  gone sid=a"));
        segment(&s, "live-h1", &line(80, "x:2  new: WORKING (-) sid=a"));
        assert!(!s.join("shepherd/watch.log").exists());
        assert_eq!(judged(&s), Shown::default());
    }

    #[test]
    fn a_coordinator_gone_past_the_grace_is_named_from_any_segment() {
        let s = fix("gone-coord-gone", &["c"]);
        segment(&s, "0000000000-adopted", &line(90, "hub/x:1  gone sid=a"));
        segment(
            &s,
            "live-h1",
            // b is inside the grace; w is no coordinator.
            &(line(10, "x:2  gone sid=b") + &line(90, "x:3  gone sid=w")),
        );
        let at = clock::local_minute(T - 90 * 60).replace('T', " ");
        let said = judged(&s);
        assert_eq!(said.code, 1);
        assert_eq!(
            said.err,
            [format!(
                "coordinator gone with its ledger open: a (hub/x:1, gone {at})"
            )]
        );
    }

    #[test]
    fn the_newest_line_is_by_its_stamp_not_its_place_in_the_segments() {
        // h2's segment is read after h1's, and its gone line is older than h1's new one.
        let s = fix("gone-coord-order", &["b", "c"]);
        segment(&s, "live-h1", &line(40, "x:1  new: WORKING (-) sid=a"));
        segment(&s, "live-h2", &line(90, "x:1  gone sid=a"));
        assert_eq!(judged(&s), Shown::default());
        // NEGATIVE CONTROL: the same two lines the other way round in time are a coordinator gone.
        segment(&s, "live-h1", &line(40, "x:1  gone sid=a"));
        segment(&s, "live-h2", &line(90, "x:1  new: WORKING (-) sid=a"));
        assert_eq!(judged(&s).code, 1);
    }

    #[test]
    fn a_source_that_cannot_be_read_is_unreadable_never_a_pass() {
        let unread = |s: &Scratch, what: &str| {
            let said = judged(s);
            assert_eq!(said.code, UNREAD, "{what}");
            assert!(said.err[0].starts_with("unreadable: "), "{:?}", said.err);
            assert!(said.err[0].contains(what), "{:?}", said.err);
        };
        // No log at all, though every coordinator is live: a log that moved is said at once.
        let s = fix("gone-coord-unread", &["a", "b", "c"]);
        unread(&s, "watch.log");
        segment(&s, "live-h1", &line(5, "x:1  new: WORKING (-) sid=a"));
        assert_eq!(judged(&s), Shown::default());
        // A grace that is no number checked nothing, so it is never exit 1, a coordinator gone.
        let l = LedgerPaths::under(s.join("shepherd"));
        let said = judge(&l, &s.join("state.json"), "soon", T);
        assert_eq!(said.code, UNREAD);
        assert!(said.err[0].starts_with("unreadable: FLEET_COORDINATOR_GONE_MIN"));
        for doc in ["{}", "not json"] {
            write(&s.join("state.json"), doc);
            unread(&s, "state.json");
        }
        fs::remove_file(s.join("state.json")).unwrap();
        unread(&s, "state.json");
    }
}
