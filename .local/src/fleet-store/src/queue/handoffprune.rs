//! The handoff notes' retention (ar-10961, ar-11664). A note is read by the session its item starts next
//! and by nothing after, and 451 sat in the handoffs store on 2026-12-21. `agent-queue handoff-prune`, a
//! step of the nightly gc runner, removes the store's notes older than HANDOFF_KEEP_D days
//! (`AGENT_HANDOFF_KEEP_D` wins) that no queued, running or review item names; an item records its note's
//! path in `handoff:`. It ran inside each store-note handoff until ar-11664, so a week with no such handoff
//! pruned nothing (127 of 128 notes stale on 2026-12-28). Only the store is judged, never a plan file.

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

/// Every open item's text, one string per item file; Err when a state dir that is there, or an item in
/// it, cannot be read, since a short list would judge a named note stale.
fn open_items(queue: &Path) -> Result<Vec<String>, String> {
    let mut texts = Vec::new();
    let mut dirs: Vec<PathBuf> = OPEN.iter().map(|s| queue.join(s)).collect();
    while let Some(d) = dirs.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}; no handoff note pruned", d.display())),
        };
        for e in entries {
            let p = e
                .map_err(|e| format!("{}: {e}; no handoff note pruned", d.display()))?
                .path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            match fs::read_to_string(&p) {
                Ok(t) => texts.push(t),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}; no handoff note pruned", p.display())),
            }
        }
    }
    Ok(texts)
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

/// Remove the handoffs store's stale notes for the queue at QUEUE; the count removed, Err when the keep is
/// unreadable or a note would not go.
fn prune(queue: &Path) -> Result<usize, String> {
    let notes = agent_core::store::path("handoffs");
    if !notes.is_dir() {
        return Ok(0);
    }
    let cut = SystemTime::now() - Duration::from_secs(keep_days()? * 86_400);
    let (mut n, mut bad) = (0, Vec::new());
    let texts = open_items(queue)?;
    for p in stale(&notes, cut, &texts) {
        match fs::remove_file(&p) {
            Ok(()) => n += 1,
            Err(e) => bad.push(format!("{}: {e}", p.display())),
        }
    }
    if bad.is_empty() {
        return Ok(n);
    }
    Err(format!(
        "removed {n}, kept {} it could not remove: {}",
        bad.len(),
        bad.join("; ")
    ))
}

/// `agent-queue handoff-prune`: the store's stale notes removed, the count on stdout. Under a runner
/// (AGENTCTL_NAME, the gc runner's handoff-prune step) it declares WORKED, NOOP or FAILED; exit 1 on FAILED.
pub fn verb(args: &[String]) -> i32 {
    if !args.is_empty() {
        return super::addops::die("handoff-prune takes no arguments");
    }
    super::setverbs::synced(|s| {
        let (verdict, words) = match prune(&s.dir) {
            Ok(0) => ("NOOP", "handoff-prune: no stale handoff note".to_string()),
            Ok(n) => (
                "WORKED",
                format!("handoff-prune: removed {n} stale handoff note(s)"),
            ),
            Err(why) => ("FAILED", format!("handoff-prune: {why}")),
        };
        let env = crate::proof::Env::from_env();
        if !env.name.is_empty() {
            crate::proof::outcome(&env, &env.name, verdict, &words, &[]);
        }
        if verdict == "FAILED" {
            fleet_base::call::say("agent-queue", &words);
            return 1;
        }
        println!("{words}");
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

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
        let got = stale(&notes, cut, &open_items(&queue).unwrap());
        assert_eq!(
            got,
            vec![notes.join("gone-land-o-r-1.md")],
            "a done item does not keep its note"
        );
        // NEGATIVE CONTROL: a keep longer than the oldest note keeps every one.
        let cut = SystemTime::now() - Duration::from_secs(30 * 86_400);
        assert!(stale(&notes, cut, &open_items(&queue).unwrap()).is_empty());
        assert!(stale(&s.0.join("missing"), cut, &[]).is_empty());
        assert_eq!(
            open_items(&s.0.join("missing")),
            Ok(vec![]),
            "no queue, no open item"
        );
        std::os::unix::fs::symlink(s.0.join("nowhere"), queue.join("running")).unwrap();
        assert_eq!(
            open_items(&queue).map(|t| t.len()),
            Ok(1),
            "a dangling state dir reads as none"
        );
        // A state dir that is there and cannot be listed is an error, never a shorter list.
        write(&queue.join("queued"), "x\n");
        assert!(
            open_items(&queue).is_err(),
            "an unlistable queued/ judged notes"
        );
    }
}
