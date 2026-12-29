//! The handoff notes' retention (ar-10961). A note is read by the session its item starts next and by
//! nothing after, and 451 sat in the handoffs store on 2026-12-21. Each handoff whose note is in that
//! store (agent-land's checks-wait handoff writes it there) then removes the store's notes older than
//! HANDOFF_KEEP_D days (`AGENT_HANDOFF_KEEP_D` wins) that no queued, running or review item names;
//! an item records its note's path in `handoff:`. A note anywhere else (a plan file) is never judged, and
//! the prune never fails the handoff: an unreadable keep prunes nothing and says why on stderr.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

// mechanism: two weeks bounds the handoffs store's age; a note is read by the next start, never two weeks on
const HANDOFF_KEEP_D: u64 = 14;

/// The queue states whose items may still read their note.
const OPEN: [&str; 3] = ["queued", "running", "review"];

/// The keep in days, from the env or HANDOFF_KEEP_D; Err says why.
fn keep_days() -> Result<u64, String> {
    let v = match std::env::var("AGENT_HANDOFF_KEEP_D") {
        Ok(v) if !v.is_empty() => v,
        _ => return Ok(HANDOFF_KEEP_D),
    };
    v.trim().parse().ok().filter(|n| *n > 0).ok_or(format!(
        "AGENT_HANDOFF_KEEP_D {v:?} is not a whole number above 0"
    ))
}

/// Every open item's text, one string per item file.
fn open_items(queue: &Path) -> Vec<String> {
    let mut texts = Vec::new();
    let mut dirs: Vec<PathBuf> = OPEN.iter().map(|s| queue.join(s)).collect();
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if let Ok(t) = fs::read_to_string(&p) {
                texts.push(t);
            }
        }
    }
    texts
}

/// The notes in NOTES last modified before CUT that no item in TEXTS names, by file name.
fn stale(notes: &Path, cut: SystemTime, texts: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(notes).into_iter().flatten().flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .is_some_and(|t| t < cut);
        if old && name.ends_with(".md") && !texts.iter().any(|t| t.contains(name)) {
            out.push(p);
        }
    }
    out
}

/// After a handoff with NOTE (its real path) in the queue at QUEUE: when NOTE is in the handoffs store,
/// remove that store's stale notes.
pub fn prune(note: &str, queue: &Path) {
    let Ok(notes) = fs::canonicalize(agent_core::store::path("handoffs")) else {
        return;
    };
    if Path::new(note).parent() != Some(notes.as_path()) {
        return;
    }
    let keep = match keep_days() {
        Ok(k) => k,
        Err(why) => {
            crate::call::say("agent-queue", &format!("{why}; no handoff note pruned"));
            return;
        }
    };
    let cut = SystemTime::now() - Duration::from_secs(keep * 86_400);
    for p in stale(&notes, cut, &open_items(queue)) {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn aged(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 86_400);
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn a_note_past_the_keep_that_no_open_item_names_is_stale_and_a_named_or_fresh_one_is_not() {
        let s = Scratch::new("handoff-prune");
        let (notes, queue) = (s.0.join("handoffs"), s.0.join("queue"));
        for (n, d) in [
            ("gone-land-o-r-1.md", 20),
            ("open-land-o-r-2.md", 20),
            ("fresh-land-o-r-3.md", 2),
        ] {
            write(&notes.join(n), "x\n");
            aged(&notes.join(n), d);
        }
        write(&notes.join("old.txt"), "x\n");
        aged(&notes.join("old.txt"), 20);
        let named = format!("handoff: {}\n", notes.join("open-land-o-r-2.md").display());
        write(&queue.join("review/open.md"), &named);
        write(&queue.join("done/gone.md"), "handoff: gone-land-o-r-1.md\n");
        let cut = SystemTime::now() - Duration::from_secs(14 * 86_400);
        let got = stale(&notes, cut, &open_items(&queue));
        assert_eq!(
            got,
            vec![notes.join("gone-land-o-r-1.md")],
            "a done item does not keep its note"
        );
        // NEGATIVE CONTROL: a keep longer than the oldest note keeps every one.
        let cut = SystemTime::now() - Duration::from_secs(30 * 86_400);
        assert!(stale(&notes, cut, &open_items(&queue)).is_empty());
        assert!(stale(&s.0.join("missing"), cut, &[]).is_empty());
    }
}
